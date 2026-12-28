use std::ops::Range;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rollout {
    pub parallel: usize,
    pub canary: usize,
    pub max_failures: Option<usize>,
}

pub const PARALLEL: usize = 4;

impl Rollout {
    pub fn flags(&self) -> String {
        let mut out = String::new();
        if self.parallel != PARALLEL {
            out.push_str(&format!(" --parallel {}", self.parallel));
        }
        if self.canary > 0 {
            out.push_str(&format!(" --canary {}", self.canary));
        }
        if let Some(m) = self.max_failures {
            out.push_str(&format!(" --max-failures {m}"));
        }
        out
    }

    fn turns(&self, count: usize) -> Vec<Range<usize>> {
        let canary = self.canary.min(count);
        let at_once = match self.max_failures {
            Some(_) => self.parallel.max(1),
            None => count.max(1),
        };
        let mut turns = Vec::new();
        for part in [0..canary, canary..count] {
            for from in part.clone().step_by(at_once) {
                turns.push(from..part.end.min(from.saturating_add(at_once)));
            }
        }
        turns
    }
}

impl Default for Rollout {
    fn default() -> Self {
        Rollout {
            parallel: PARALLEL,
            canary: 0,
            max_failures: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    Canary,
    Failures(usize),
}

pub struct Finished<T> {
    pub results: Vec<Option<T>>,
    pub halted: Option<Halt>,
}

struct Stage<'a, J, T> {
    jobs: &'a [J],
    from: usize,
    to: usize,
    work: &'a (dyn Fn(&J) -> T + Sync),
}

struct Tally<'a, T> {
    results: Vec<Option<T>>,
    shown: usize,
    failures: usize,
    failed: &'a dyn Fn(&T) -> bool,
    done: &'a mut dyn FnMut(usize, &T),
}

impl<T> Tally<'_, T> {
    fn take(&mut self, i: usize, out: T) {
        if (self.failed)(&out) {
            self.failures += 1;
        }
        self.results[i] = Some(out);
        while let Some(Some(ready)) = self.results.get(self.shown) {
            (self.done)(self.shown, ready);
            self.shown += 1;
        }
    }
}

fn stage<J: Sync, T: Send>(
    stage: &Stage<J, T>,
    workers: usize,
    limit: Option<usize>,
    tally: &mut Tally<T>,
) -> bool {
    let mut stopped = false;
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let (mut next, mut running) = (stage.from, 0);
        loop {
            while !stopped && running < workers && next < stage.to {
                let (tx, i) = (tx.clone(), next);
                scope.spawn(move || {
                    let out = catch_unwind(AssertUnwindSafe(|| (stage.work)(&stage.jobs[i])));
                    let _ = tx.send((i, out));
                });
                next += 1;
                running += 1;
            }
            if running == 0 {
                break;
            }
            let Ok((i, out)) = rx.recv() else {
                break;
            };
            running -= 1;
            match out {
                Ok(out) => tally.take(i, out),
                Err(panic) => resume_unwind(panic),
            }
            stopped = stopped || limit.is_some_and(|m| tally.failures >= m);
        }
    });
    stopped
}

pub fn run<J: Sync, T: Send>(
    jobs: &[J],
    rollout: Rollout,
    work: &(dyn Fn(&J) -> T + Sync),
    failed: &dyn Fn(&T) -> bool,
    done: &mut dyn FnMut(usize, &T),
) -> Finished<T> {
    let mut tally = Tally {
        results: jobs.iter().map(|_| None).collect(),
        shown: 0,
        failures: 0,
        failed,
        done,
    };
    let canary = rollout.canary.min(jobs.len());
    let mut halted = None;
    for (from, to) in [(0, canary), (canary, jobs.len())] {
        if from == to || halted.is_some() {
            continue;
        }
        let workers = rollout.parallel.max(1).min(to - from);
        let part = Stage {
            jobs,
            from,
            to,
            work,
        };
        if stage(&part, workers, rollout.max_failures, &mut tally) {
            halted = Some(Halt::Failures(tally.failures));
        }
        if to == canary && tally.failures > 0 {
            halted = Some(Halt::Canary);
        }
    }
    Finished {
        results: tally.results,
        halted,
    }
}

pub fn by_turns(
    count: usize,
    rollout: Rollout,
    turn: &mut dyn FnMut(Range<usize>) -> Option<usize>,
) -> Option<Halt> {
    let canary = rollout.canary.min(count);
    let mut failures = 0;
    for range in rollout.turns(count) {
        let end = range.end;
        failures += turn(range)?;
        let enough = rollout.max_failures.is_some_and(|m| failures >= m);
        if end <= canary && (enough || end == canary && failures > 0) {
            return Some(Halt::Canary);
        }
        if enough {
            return Some(Halt::Failures(failures));
        }
    }
    None
}
