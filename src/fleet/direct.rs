use super::*;
use crate::output::{named_command, shell_quote};
use crate::power;
use crate::remote::direct::{Letter, Reply};
use crate::rollout::Finished;

pub struct How {
    pub wait: u64,
    pub rollout: Rollout,
    pub again: String,
}

const SPARE_SECS: u64 = 600;

type Got = Result<Box<Report>, Silent>;

struct Silent {
    why: String,
    may_run: bool,
}

impl Silent {
    fn over(why: impl Into<String>) -> Silent {
        Silent {
            why: why.into(),
            may_run: false,
        }
    }

    fn open(why: impl Into<String>) -> Silent {
        Silent {
            may_run: true,
            ..Silent::over(why)
        }
    }
}

fn ssh_args<'a>(target: &'a str, key: &'a str) -> Vec<&'a str> {
    let mut args = vec!["-T", "-i", key];
    for option in [
        "BatchMode=yes",
        "ConnectTimeout=5",
        "ServerAliveInterval=15",
        "StrictHostKeyChecking=yes",
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "PreferredAuthentications=publickey",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "RemoteCommand=none",
        "ControlMaster=no",
        "ControlPath=none",
    ] {
        args.extend(["-o", option]);
    }
    args.extend([target, "--", WORD]);
    args
}

const WORD: &str = "heimr-direct-request";
const SHELL_TEXT: usize = 80;
const NEVER_STARTED: [i32; 2] = [126, 127];

fn shell_talks(said: &Output) -> bool {
    let started = !NEVER_STARTED.contains(&said.code) && !said.stderr.contains(WORD);
    started && !said.stdout.trim_ascii().is_empty()
}

fn waited_there(said: &Output) -> bool {
    said.stdout.starts_with(b"\n") || said.stdout.windows(2).any(|w| w == b"\n\n")
}

fn unusable(target: &str, said: &Output) -> String {
    let refused = said.stderr.contains("Permission denied") && !power::is_locked(&said.stderr);
    if said.code == 255 && refused {
        return format!(
            "{target} does not take the key for direct requests; heimr fleet add with --direct sets that up, unless a --from there leaves out the address of this Mac; {UNLOCKS}"
        );
    }
    if said.code == 255 {
        return unreachable_why(target, &said.stderr);
    }
    let shell = said.stderr.contains(WORD);
    if shell {
        return format!(
            "{target} opened an ordinary shell, so another key let this Mac in; heimr fleet add with --direct sets the key for direct requests up"
        );
    }
    if shell_talks(said) {
        return format!(
            "{target} printed {:?} and no answer heimr understands; a file such as ~/.zshenv there may print that, and the request may have run",
            ui::foreign(said.stdout_str().trim(), SHELL_TEXT)
        );
    }
    "it gave no answer heimr understands; is the heimr there up to date?".into()
}

fn ask_one(ctx: &Ctx, job: &Job, letter: &Letter, wait: u64) -> Got {
    let key = remote::direct::key_path(ctx).to_string_lossy().into_owned();
    let args = ssh_args(&job.target, &key);
    let said = ctx
        .sys
        .run_input_timeout("ssh", &args, &letter.message, wait)
        .map_err(|e| {
            let text = format!("{e:#}");
            if text.contains("did not answer within") {
                return Silent::open(format!("no answer within {wait} s; if it is still at work, heimr fleet status shows its answer later"));
            }
            Silent::over(format!("ssh failed: {text}"))
        })?;
    let Some(reply) = Reply::from_bytes(&said.stdout) else {
        return Err(Silent {
            why: unusable(&job.target, &said),
            may_run: waited_there(&said) || shell_talks(&said),
        });
    };
    remote::direct::read(ctx, &job.machine, letter, &reply).map_err(|why| Silent {
        why,
        may_run: !matches!(reply, Reply::Refused(_)),
    })
}

fn failed(got: &Got) -> bool {
    !got.as_ref()
        .is_ok_and(|r| r.answer.as_ref().is_some_and(|a| a.outcome == "done"))
}

fn addressed(ctx: &Ctx, only: Option<&str>) -> (Vec<Job>, usize) {
    let (mut jobs, mut left_out) = (Vec::new(), 0);
    let others = targets(ctx, only)
        .into_iter()
        .filter(|(machine, _)| *machine != ctx.machine);
    for (machine, ssh) in others {
        let without = |why: &str| {
            let text = format!("{machine} receives no direct request: {why}");
            ui::mark(Mark::Warn, &text);
            machine_readable::not_asked(&machine, &text);
        };
        let Some(target) = ssh else {
            without("no ssh = \"user@host\" in its [machine] section");
            left_out += usize::from(only.is_some());
            continue;
        };
        if let Err(why) = check_target(&target) {
            without(&why);
            left_out += 1;
            continue;
        }
        jobs.push(Job { machine, target });
    }
    (jobs, left_out)
}

pub(super) struct Asked {
    pub(super) machines: Vec<String>,
    pub(super) sent: Vec<Sent>,
    got: BTreeMap<String, Got>,
    left_out: usize,
}

fn halted(halt: Option<Halt>) -> String {
    let why = match halt {
        Some(Halt::Failures(k)) => format!("{} failed before it", machines(k)),
        _ => "the first machines failed".into(),
    };
    format!("received no request, because {why}")
}

fn send(ctx: &Ctx, jobs: &[Job], letter: &Letter, how: &How) -> BTreeMap<String, Got> {
    let spinner = ui::Spinner::start(&format!(
        "Waiting for {}",
        n(jobs.len(), "answer", "answers")
    ));
    let mut finished = 0;
    let mut done = |_: usize, _: &Got| {
        finished += 1;
        spinner.detail(&format!("{finished} of {}", jobs.len()));
    };
    let work = |job: &Job| ask_one(ctx, job, letter, how.wait);
    let everyone = Rollout {
        parallel: how.rollout.parallel,
        ..Default::default()
    };
    let Finished { results, .. } = rollout::run(jobs, everyone, &work, &failed, &mut done);
    spinner.stop();
    jobs.iter()
        .zip(results)
        .filter_map(|(job, got)| Some((job.machine.clone(), got?)))
        .collect()
}

fn lifetime(macs: usize, how: &How) -> u64 {
    let rounds = macs.div_ceil(how.rollout.parallel.max(1)) as u64;
    how.wait
        .saturating_mul(rounds)
        .saturating_add(SPARE_SECS)
        .min(remote::MAX_LIFETIME)
}

fn in_turns(ctx: &Ctx, jobs: &[Job], ask: &mut Ask, how: &How) -> Result<Asked> {
    let commit = match &ask.at {
        Some(at) => Some(at.clone()),
        None => remote::direct::commit_to_name(ctx, ask.command)?,
    };
    let (mut sent, mut got) = (Vec::new(), BTreeMap::new());
    let mut unsigned = None;
    let halt = rollout::by_turns(jobs.len(), how.rollout, &mut |turn| {
        let jobs = &jobs[turn];
        let named: Vec<String> = jobs.iter().map(|j| j.machine.clone()).collect();
        ask.expires = lifetime(jobs.len(), how);
        let letter = remote::direct::write(ctx, &named, ask, commit.clone())
            .map_err(|e| unsigned = Some(e))
            .ok()?;
        let text = format!("Asked {} for {} over SSH.", named.join(", "), ask.command);
        ui::mark(Mark::Step, &text);
        let answers = send(ctx, jobs, &letter, how);
        let trusted = answers
            .iter()
            .filter_map(|(m, got)| Some((m, got.as_ref().ok()?.as_ref())));
        remote::direct::remember_answers(ctx, &letter, &trusted.collect::<Vec<_>>());
        let failures = answers.values().filter(|got| failed(got)).count();
        sent.push(letter.sent);
        got.extend(answers);
        Some(failures)
    });
    let why = match unsigned {
        Some(e) if sent.is_empty() => return Err(e),
        Some(e) => format!("received no request, because heimr could not sign one: {e:#}"),
        None => halted(halt),
    };
    for job in jobs {
        got.entry(job.machine.clone())
            .or_insert_with(|| Err(Silent::over(why.clone())));
    }
    Ok(Asked {
        machines: jobs.iter().map(|j| j.machine.clone()).collect(),
        sent,
        got,
        left_out: 0,
    })
}

pub(super) fn asked(
    ctx: &Ctx,
    only: Option<&str>,
    ask: &mut Ask,
    how: &How,
) -> Result<Result<Asked, i32>> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(Err(code));
    }
    let command = ask.command;
    let (jobs, left_out) = addressed(ctx, only);
    if others(ctx, only).is_empty() {
        let text = format!("No other machine to ask; heimr {command} runs on this Mac.");
        ui::done(Mark::Skip, &text);
        return Ok(Err(0));
    }
    if jobs.is_empty() {
        return Ok(Err(not_sent(command, "no Mac asked can receive one")));
    }
    if !ctx.sys.exists(&remote::direct::key_path(ctx)) {
        ui::failure(&ui::Failure {
            what: format!("No {command} request sent"),
            why: vec!["this Mac has no key for direct requests yet".into()],
            commands: vec![named_command(
                "heimr fleet add",
                &[&jobs[0].machine],
                " --direct",
            )],
        });
        return Ok(Err(1));
    }
    let asked = in_turns(ctx, &jobs, ask, how)?;
    Ok(Ok(Asked { left_out, ..asked }))
}

impl Asked {
    fn silent(&self) -> BTreeMap<String, String> {
        self.got
            .iter()
            .filter_map(|(m, got)| Some((m.clone(), got.as_ref().err()?.why.clone())))
            .collect()
    }

    pub(super) fn never_ran(&self, m: &str) -> Option<&str> {
        let silent = self.got.get(m)?.as_ref().err()?;
        (!silent.may_run).then_some(silent.why.as_str())
    }

    pub(super) fn look(&self) -> remote::Look {
        let seen = self.got.iter().map(|(m, got)| {
            let seen = match got {
                Ok(report) => Seen::Trusted(report.clone()),
                Err(silent) => Seen::Untrusted(silent.why.clone()),
            };
            (m.clone(), seen)
        });
        remote::Look {
            seen: seen.collect(),
            ..Default::default()
        }
    }

    fn name_the_ordinary_way(&self, command: &str, how: &How) {
        let got_one = |m: &String| self.sent.iter().any(|s| s.req.machines.contains(m));
        let silent: Vec<String> = self.silent().into_keys().filter(got_one).collect();
        if silent.is_empty() {
            return;
        }
        let again = if command == "status" { "" } else { &how.again };
        let yes = if remote::lasting(command) {
            " --yes"
        } else {
            ""
        };
        ui::hint(
            &format!(
                "heimr fleet {command} --machines {}{yes}{again}",
                shell_quote(&silent.join(","))
            ),
            if command == "status" {
                "shows the last reports in the repository instead"
            } else {
                "sends the request through the repository instead"
            },
        );
    }
}

pub(super) fn reports(
    ctx: &Ctx,
    only: Option<&str>,
    mut request: Ask,
    how: &How,
) -> Result<Result<remote::Look, i32>> {
    let asked = asked(ctx, only, &mut request, how)?;
    Ok(asked.map(|asked| asked.look()))
}

pub fn ask(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    mut request: Ask,
    how: How,
) -> Result<i32> {
    let asked = match asked(ctx, only, &mut request, &how)? {
        Ok(asked) => asked,
        Err(code) => return Ok(code),
    };
    asked.name_the_ordinary_way(request.command, &how);
    let look = asked.look();
    let replies = Replies {
        machines: &asked.machines,
        look: &look,
        sent: &asked.sent,
        gone: &remote::Instead::new(),
        wait: how.wait,
        left_out: asked.left_out,
        direct: true,
    };
    if request.command == "plan" {
        return show_plan(ctx, state, only, &replies);
    }
    Ok(show_answers(&replies))
}

pub fn status(
    ctx: &Ctx,
    state: &mut State,
    only: Option<&str>,
    mut request: Ask,
    how: How,
) -> Result<i32> {
    if refuse_unknown(ctx, only).is_none() && others(ctx, only).is_empty() {
        return status_pull(ctx, state, only);
    }
    let asked = match asked(ctx, only, &mut request, &how)? {
        Ok(asked) => asked,
        Err(code) => return Ok(code),
    };
    asked.name_the_ordinary_way("status", &how);
    let shown = Shown {
        machines: &asked.machines,
        look: &asked.look(),
        silent: &asked.silent(),
    };
    let code = show_reports(ctx, state, only, &shown)?;
    Ok(code.max(i32::from(asked.left_out > 0)))
}

pub(super) fn without_answer(silent: usize, asked: usize) -> i32 {
    ui::done(
        Mark::Warn,
        &format!(
            "{silent} of {} gave no answer that counts; the reason is next to the name.",
            machines(asked)
        ),
    );
    1
}
