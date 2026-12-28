use crate::answers;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const F_SETNOSIGPIPE: libc::c_int = 73;

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    pub fn text(code: i32, stdout: &str, stderr: &str) -> Output {
        Output {
            code,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.to_string(),
        }
    }

    pub fn ok(&self) -> bool {
        self.code == 0
    }
    pub fn stdout_str(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

pub struct Lock {
    _file: Option<std::fs::File>,
}

impl Lock {
    pub fn new(file: Option<std::fs::File>) -> Lock {
        Lock { _file: file }
    }
}

pub trait System: Sync {
    fn run(&self, cmd: &str, args: &[&str]) -> Result<Output>;
    fn run_timeout(&self, cmd: &str, args: &[&str], secs: u64) -> Result<Output>;
    fn run_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output>;
    fn run_env_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        secs: u64,
    ) -> Result<Output>;
    fn run_inherit(&self, cmd: &str, args: &[&str]) -> Result<i32>;
    fn run_inherit_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<i32> {
        let _ = env;
        self.run_inherit(cmd, args)
    }
    fn run_heard(&self, cmd: &str, args: &[&str], words: &[&str]) -> Result<(i32, Option<usize>)> {
        let _ = words;
        Ok((self.run_inherit(cmd, args)?, None))
    }
    fn run_input(&self, cmd: &str, args: &[&str], input: &[u8]) -> Result<Output>;
    fn run_input_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        input: &[u8],
        secs: u64,
    ) -> Result<Output> {
        let _ = secs;
        self.run_input(cmd, args, input)
    }
    fn run_input_env(
        &self,
        cmd: &str,
        args: &[&str],
        input: &[u8],
        env: &[(&str, &str)],
    ) -> Result<Output> {
        let _ = env;
        self.run_input(cmd, args, input)
    }
    fn env_var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }
    fn set_env(&self, name: &str, value: &str) {
        std::env::set_var(name, value);
    }
    fn person(&self, interactive: bool) -> bool {
        interactive && crate::ui::out().tty
    }
    fn ask(&self, question: &str, default: &str) -> Result<Option<String>> {
        Ok(crate::ui::ask(question, default)?)
    }
    fn input(&self, most: usize) -> Result<Vec<u8>> {
        crate::ui::input(most)
    }
    fn ask_secret(&self, question: &str) -> Result<Option<String>> {
        Ok(crate::ui::secret(question)?)
    }
    fn pick_one(&self, question: &str, items: &[crate::ui::PickItem]) -> Result<Option<usize>> {
        Ok(crate::ui::pick_one(question, items)?)
    }
    fn pick_some(
        &self,
        question: &str,
        items: &[crate::ui::PickItem],
    ) -> Result<Option<Vec<bool>>> {
        Ok(crate::ui::pick(question, items)?)
    }
    fn run_lines(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        each: &mut dyn FnMut(Option<&str>),
    ) -> Result<i32>;
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>>;
    fn write(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()>;
    fn overwrite(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.write(path, data, None)
    }
    fn append(&self, path: &Path, data: &[u8]) -> Result<()>;
    fn remove(&self, path: &Path) -> Result<bool>;
    fn rename(&self, from: &Path, to: &Path) -> Result<()>;
    fn try_lock(&self, path: &Path) -> Result<Option<Lock>>;
    fn temp_file(&self, name: &str, data: &[u8], mode: u32) -> Result<PathBuf>;
    fn private_dir(&self, base: &Path, name: &str) -> Result<PathBuf>;
    fn remove_private_dir(&self, path: &Path) -> Result<()>;
    fn resolve(&self, path: &Path) -> PathBuf;
    fn mode_of(&self, path: &Path) -> Option<u32>;
    fn group_of(&self, path: &Path) -> Option<u32> {
        let _ = path;
        None
    }
    fn size_of(&self, path: &Path) -> Option<u64> {
        let _ = path;
        None
    }
    fn changed_at(&self, path: &Path) -> Option<u64> {
        let _ = path;
        None
    }
    fn link_count(&self, path: &Path) -> u64 {
        let _ = path;
        1
    }
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    fn is_symlink(&self, path: &Path) -> bool;
    fn is_odd(&self, path: &Path) -> bool {
        let _ = path;
        false
    }
    fn read_link(&self, path: &Path) -> Option<PathBuf> {
        let _ = path;
        None
    }
    fn over_link(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
        let _ = (data, mode);
        bail!("cannot put a file in place of the link {}", path.display())
    }
    fn link(&self, path: &Path, leads: &Path) -> Result<()> {
        let _ = leads;
        bail!("cannot link {}", path.display())
    }
    fn list_files(&self, dir: &Path) -> Result<Vec<PathBuf>>;
    fn list_dir(&self, dir: &Path) -> Result<Vec<PathBuf>>;
    fn home(&self) -> PathBuf;
    fn cargo_home(&self) -> PathBuf;
    fn computer_name(&self) -> Result<String>;
    fn hardware_id(&self) -> Option<String> {
        let asked = ["-rd1", "-c", "IOPlatformExpertDevice"];
        let found = self.run("ioreg", &asked).ok()?;
        let listed = found.stdout_str();
        let line = listed.lines().find(|l| l.contains("\"IOPlatformUUID\""))?;
        let id = line.split('"').nth(3)?.trim();
        let says_something = id.chars().any(|c| !['0', '-'].contains(&c));
        says_something.then(|| id.to_string())
    }
    fn temp_dir(&self) -> PathBuf;
    fn pause(&self, millis: u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
}

fn plain_path(text: &str) -> PathBuf {
    Path::new(text).components().collect()
}

pub struct RealSystem;

impl System for RealSystem {
    fn run(&self, cmd: &str, args: &[&str]) -> Result<Output> {
        self.run_env(cmd, args, &[])
    }

    fn run_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
        answers::remembered(cmd, args, || plain_run(cmd, args, env))
    }

    fn run_timeout(&self, cmd: &str, args: &[&str], secs: u64) -> Result<Output> {
        self.run_env_timeout(cmd, args, &[], secs)
    }

    fn run_env_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        secs: u64,
    ) -> Result<Output> {
        answers::remembered(cmd, args, || timed_run(cmd, args, env, (secs, None)))
    }

    fn run_input_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        input: &[u8],
        secs: u64,
    ) -> Result<Output> {
        answers::changing(cmd, args, || timed_run(cmd, args, &[], (secs, Some(input))))
    }

    fn run_inherit(&self, cmd: &str, args: &[&str]) -> Result<i32> {
        self.run_inherit_env(cmd, args, &[])
    }

    fn run_inherit_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<i32> {
        crate::ui::trace(cmd, args);
        let status = answers::changing(cmd, args, || {
            Command::new(cmd)
                .args(args)
                .envs(env.iter().copied())
                .status()
        })
        .with_context(|| format!("cannot run {cmd}"))?;
        Ok(status.code().unwrap_or(-1))
    }

    fn run_heard(&self, cmd: &str, args: &[&str], words: &[&str]) -> Result<(i32, Option<usize>)> {
        answers::changing(cmd, args, || heard_run(cmd, args, words))
    }

    fn run_input(&self, cmd: &str, args: &[&str], input: &[u8]) -> Result<Output> {
        self.run_input_env(cmd, args, input, &[])
    }

    fn run_input_env(
        &self,
        cmd: &str,
        args: &[&str],
        input: &[u8],
        env: &[(&str, &str)],
    ) -> Result<Output> {
        answers::changing(cmd, args, || fed_run(cmd, args, input, env))
    }

    fn run_lines(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        each: &mut dyn FnMut(Option<&str>),
    ) -> Result<i32> {
        answers::changing(cmd, args, || line_run(cmd, args, env, each))
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        let odd = std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir());
        if odd {
            bail!("cannot read {}: it is not a regular file", path.display());
        }
        match std::fs::read(path) {
            Ok(d) => Ok(Some(d)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    fn write(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        let old = std::fs::symlink_metadata(path).ok();
        let whole = old.as_ref().is_none_or(|m| {
            m.file_type().is_file() && m.nlink() == 1 && m.uid() == unsafe { libc::geteuid() }
        });
        if whole {
            let kept = old.as_ref().map(|m| m.permissions().mode() & 0o777);
            let group = old.as_ref().map(|m| m.gid());
            if replace(path, data, mode.or(kept), group)? {
                return Ok(());
            }
        }
        write_in_place(path, data, mode)
    }

    fn overwrite(&self, path: &Path, data: &[u8]) -> Result<()> {
        write_in_place(path, data, None)
    }

    fn append(&self, path: &Path, data: &[u8]) -> Result<()> {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .with_context(|| format!("cannot write {}", path.display()))?;
        f.write_all(data)
            .with_context(|| format!("cannot write {}", path.display()))
    }

    fn remove(&self, path: &Path) -> Result<bool> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).with_context(|| format!("cannot remove {}", path.display())),
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        std::fs::rename(from, to)
            .with_context(|| format!("cannot move {} to {}", from.display(), to.display()))
    }

    fn try_lock(&self, path: &Path) -> Result<Option<Lock>> {
        use std::os::unix::io::AsRawFd;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        Ok(taken.then(|| Lock::new(Some(file))))
    }

    fn pause(&self, millis: u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
        answers::forget();
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    fn mode_of(&self, path: &Path) -> Option<u32> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o7777)
    }

    fn group_of(&self, path: &Path) -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| m.gid())
    }

    fn size_of(&self, path: &Path) -> Option<u64> {
        std::fs::metadata(path).ok().map(|m| m.len())
    }

    fn changed_at(&self, path: &Path) -> Option<u64> {
        let changed = std::fs::metadata(path).ok()?.modified().ok()?;
        let since = changed.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(since.as_secs())
    }

    fn link_count(&self, path: &Path) -> u64 {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).map_or(1, |m| m.nlink())
    }

    fn temp_file(&self, name: &str, data: &[u8], mode: u32) -> Result<PathBuf> {
        create_temp(&self.temp_dir(), name, data, mode)
    }

    fn private_dir(&self, base: &Path, name: &str) -> Result<PathBuf> {
        create_private_dir(base, name)
    }

    fn remove_private_dir(&self, path: &Path) -> Result<()> {
        match std::fs::remove_dir_all(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("cannot remove {}", path.display())),
        }
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_symlink(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    }

    fn is_odd(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir())
    }

    fn read_link(&self, path: &Path) -> Option<PathBuf> {
        std::fs::read_link(path).ok()
    }

    fn over_link(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
        if self.is_symlink(path) && replace(path, data, mode, None)? {
            return Ok(());
        }
        bail!("cannot put a file in place of the link {}", path.display())
    }

    fn link(&self, path: &Path, leads: &Path) -> Result<()> {
        link_over(path, leads).with_context(|| format!("cannot link {}", path.display()))
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn list_files(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
            for entry in
                std::fs::read_dir(dir).with_context(|| format!("cannot list {}", dir.display()))?
            {
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name();
                if name == ".DS_Store" || unfinished(&name.to_string_lossy()).is_some() {
                    continue;
                }
                if entry.file_type()?.is_dir() {
                    walk(base, &path, out)?;
                } else if path.is_file() {
                    out.push(path.strip_prefix(base).unwrap_or(&path).to_path_buf());
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out)?;
        out.sort();
        Ok(out)
    }

    fn list_dir(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
            .with_context(|| format!("cannot list {}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.file_name().map(|n| n != ".DS_Store").unwrap_or(true))
            .collect();
        out.sort();
        Ok(out)
    }

    fn home(&self) -> PathBuf {
        if let Ok(h) = std::env::var("HEIMR_HOME") {
            if !h.is_empty() {
                return plain_path(&h);
            }
        }
        plain_path(&std::env::var("HOME").unwrap_or_else(|_| "/".into()))
    }

    fn cargo_home(&self) -> PathBuf {
        let own_home = std::env::var("HEIMR_HOME").is_ok_and(|h| !h.is_empty());
        match std::env::var("CARGO_HOME") {
            Ok(dir) if !dir.is_empty() && !own_home => {
                let dir = PathBuf::from(dir);
                if dir.is_relative() {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(&dir))
                        .unwrap_or(dir)
                } else {
                    dir
                }
            }
            _ => self.home().join(".cargo"),
        }
    }

    fn computer_name(&self) -> Result<String> {
        let out = self.run("scutil", &["--get", "ComputerName"])?;
        let name = out.stdout_str().trim().to_string();
        if !out.ok() || name.is_empty() {
            bail!("cannot read the computer name (scutil --get ComputerName); use --machine");
        }
        Ok(name)
    }

    fn temp_dir(&self) -> PathBuf {
        std::env::temp_dir()
    }
}

fn plain_run(cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
    crate::ui::trace(cmd, args);
    let out = Command::new(cmd)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("cannot run {cmd}"))?;
    Ok(Output {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

const MAX_ANSWER: usize = 16 * 1024 * 1024;

fn give_up(child: &mut std::process::Child) {
    if child.kill().is_ok() {
        let _ = child.wait();
    }
}

fn timed_run(
    cmd: &str,
    args: &[&str],
    env: &[(&str, &str)],
    (secs, input): (u64, Option<&[u8]>),
) -> Result<Output> {
    crate::ui::trace(cmd, args);
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};
    let mut child = match input {
        Some(data) => spawn_fed(cmd, args, env, data)?.0,
        None => spawn_piped(cmd, args, env)?,
    };
    let rx = chunk_readers(&mut child);
    let deadline = Instant::now() + Duration::from_secs(secs);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut open = 2;
    let mut exited: Option<(std::process::ExitStatus, Instant)> = None;
    loop {
        if exited.is_none() {
            if let Some(s) = child
                .try_wait()
                .with_context(|| format!("cannot wait for {cmd}"))?
            {
                exited = Some((s, Instant::now()));
            } else if Instant::now() >= deadline {
                give_up(&mut child);
                let line = crate::ui::command_line(cmd, args);
                bail!("{line} did not answer within {secs} s");
            }
        }
        if let Some((_, at)) = exited {
            if open == 0 || at.elapsed() >= Duration::from_secs(2) {
                break;
            }
        }
        if open == 0 {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((true, Some(b))) => stdout.extend(b),
            Ok((false, Some(b))) => stderr.extend(b),
            Ok((_, None)) => open -= 1,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open = 0,
        }
        if input.is_some() && stdout.len() + stderr.len() > MAX_ANSWER {
            give_up(&mut child);
            bail!("{cmd} sent more than heimr reads");
        }
    }
    let code = exited.map(|(s, _)| s.code().unwrap_or(-1)).unwrap_or(-1);
    Ok(Output {
        code,
        stdout,
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

fn pass_on(
    mut from: impl std::io::Read,
    mut to: impl std::io::Write,
    words: &[Vec<u8>],
    heard: &std::sync::mpsc::Sender<usize>,
) {
    let longest = words.iter().map(Vec::len).max().unwrap_or(0);
    let mut last = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let new = match from.read(&mut chunk) {
            Ok(0) => return,
            Ok(count) => &chunk[..count],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        let _ = to.write_all(new).and_then(|()| to.flush());
        last.extend_from_slice(new);
        for (which, word) in words.iter().enumerate() {
            if last.windows(word.len()).any(|w| w == word) {
                let _ = heard.send(which);
            }
        }
        last.drain(..last.len().saturating_sub(longest));
    }
}

fn heard_run(cmd: &str, args: &[&str], words: &[&str]) -> Result<(i32, Option<usize>)> {
    crate::ui::trace(cmd, args);
    let mut child = Command::new(cmd)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot run {cmd}"))?;
    let words: Vec<Vec<u8>> = words.iter().map(|w| w.as_bytes().to_vec()).collect();
    let (tell, hears) = std::sync::mpsc::channel();
    if let Some(said) = child.stdout.take() {
        let (words, tell) = (words.clone(), tell.clone());
        std::thread::spawn(move || pass_on(said, std::io::stdout(), &words, &tell));
    }
    if let Some(said) = child.stderr.take() {
        std::thread::spawn(move || pass_on(said, std::io::stderr(), &words, &tell));
    }
    let status = child
        .wait()
        .with_context(|| format!("cannot wait for {cmd}"))?;
    let ends = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut heard: Option<usize> = None;
    while let Ok(which) =
        hears.recv_timeout(ends.saturating_duration_since(std::time::Instant::now()))
    {
        heard = Some(heard.map_or(which, |first| first.min(which)));
    }
    Ok((status.code().unwrap_or(-1), heard))
}

fn fed_run(cmd: &str, args: &[&str], input: &[u8], env: &[(&str, &str)]) -> Result<Output> {
    crate::ui::trace(cmd, args);
    let (child, writer) = spawn_fed(cmd, args, env, input)?;
    let out = child
        .wait_with_output()
        .with_context(|| format!("cannot wait for {cmd}"))?;
    let _ = writer.join();
    Ok(Output {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn line_run(
    cmd: &str,
    args: &[&str],
    env: &[(&str, &str)],
    each: &mut dyn FnMut(Option<&str>),
) -> Result<i32> {
    use std::sync::mpsc::RecvTimeoutError;
    crate::ui::trace(cmd, args);
    let mut child = spawn_piped(cmd, args, env)?;
    let (rx, readers) = line_readers(&mut child);
    let mut ended: Option<(std::process::ExitStatus, std::time::Instant)> = None;
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(500)) {
            Ok(line) => each(Some(&line)),
            Err(RecvTimeoutError::Timeout) => each(None),
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if ended.is_none() {
            if let Ok(Some(status)) = child.try_wait() {
                ended = Some((status, std::time::Instant::now()));
            }
        }
        if ended.is_some_and(|(_, at)| at.elapsed() >= std::time::Duration::from_secs(2)) {
            break;
        }
    }
    let status = match ended {
        Some((status, _)) => status,
        None => {
            for r in readers {
                let _ = r.join();
            }
            child
                .wait()
                .with_context(|| format!("cannot wait for {cmd}"))?
        }
    };
    Ok(status.code().unwrap_or(-1))
}

pub fn create_temp(dir: &Path, name: &str, data: &[u8], mode: u32) -> Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    for _ in 0..100u32 {
        let path = dir.join(format!("heimr-{name}-{:016x}", unguessable()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(data)
                    .with_context(|| format!("cannot write {}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("cannot create {}", path.display())),
        }
    }
    bail!(
        "cannot find a free temporary name for {name} in {}",
        dir.display()
    )
}

pub fn create_private_dir(base: &Path, name: &str) -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    for _ in 0..100u32 {
        let path = base.join(format!("heimr-{name}-{:016x}", unguessable()));
        match std::fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => {
                let meta = std::fs::symlink_metadata(&path)
                    .with_context(|| format!("cannot read {}", path.display()))?;
                let mine = meta.uid() == unsafe { libc::getuid() };
                if !meta.is_dir() || !mine || meta.permissions().mode() & 0o077 != 0 {
                    bail!("{} is not a private folder of this user", path.display());
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("cannot create {}", path.display())),
        }
    }
    bail!(
        "cannot find a free name for a private folder in {}",
        base.display()
    )
}

fn unguessable() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

fn unfinished(name: &str) -> Option<(&str, i32)> {
    let (target, numbers) = name.strip_prefix('.')?.rsplit_once(".heimr-")?;
    let (pid, attempt) = numbers.split_once('-')?;
    attempt.parse::<u32>().ok()?;
    Some((target, pid.parse().ok().filter(|p| *p > 0)?))
}

pub fn is_unfinished(path: &str) -> bool {
    unfinished(path.rsplit('/').next().unwrap_or_default()).is_some()
}

pub fn is_abandoned(path: &str) -> bool {
    unfinished(path.rsplit('/').next().unwrap_or_default()).is_some_and(|(_, pid)| gone(pid))
}

fn gone(pid: i32) -> bool {
    let sent = unsafe { libc::kill(pid, 0) };
    sent != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

fn clear_unfinished(dir: &Path, target: &str) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let left = unfinished(name.to_str().unwrap_or_default());
        if left.is_some_and(|(t, pid)| t == target && gone(pid)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn replace(path: &Path, data: &[u8], mode: Option<u32>, group: Option<u32>) -> Result<bool> {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(false);
    };
    clear_unfinished(dir, &name.to_string_lossy());
    let pid = std::process::id();
    let mut made = None;
    for attempt in 0..100u32 {
        let tmp = dir.join(format!(".{}.heimr-{pid}-{attempt}", name.to_string_lossy()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode.unwrap_or(0o666))
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)
        {
            Ok(f) => {
                made = Some((tmp, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Ok(false),
            Err(e) => return Err(e).with_context(|| format!("cannot write {}", path.display())),
        }
    }
    let Some((tmp, mut f)) = made else {
        return Ok(false);
    };
    let same_group = group.is_none_or(|g| {
        f.metadata().is_ok_and(|m| m.gid() == g)
            || std::os::unix::fs::fchown(&f, None, Some(g)).is_ok()
    });
    if !same_group {
        let _ = std::fs::remove_file(&tmp);
        return Ok(false);
    }
    let done = (|| -> std::io::Result<()> {
        f.write_all(data)?;
        if let Some(m) = mode {
            f.set_permissions(std::fs::Permissions::from_mode(m))?;
        }
        keep_attributes(path, &f);
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

fn link_over(path: &Path, leads: &Path) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let pid = std::process::id();
    for attempt in 0..100u32 {
        let tmp = path.with_file_name(format!(".{name}.heimr-{pid}-{attempt}"));
        match std::os::unix::fs::symlink(leads, &tmp) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            made => made?,
        }
        let done = std::fs::rename(&tmp, path);
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return done;
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

fn keep_attributes(old: &Path, new: &std::fs::File) {
    use std::os::fd::AsRawFd;
    let Ok(old) = std::fs::File::open(old) else {
        return;
    };
    let flags = libc::COPYFILE_XATTR | libc::COPYFILE_ACL;
    unsafe {
        libc::fcopyfile(
            old.as_raw_fd(),
            new.as_raw_fd(),
            std::ptr::null_mut(),
            flags,
        );
    }
}

fn write_in_place(path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let locked = std::fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.file_type().is_file())
        .map(|m| m.permissions().mode() & 0o777)
        .filter(|m| m & 0o200 == 0);
    if let Some(old) = locked {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(old | 0o200))
            .with_context(|| format!("cannot chmod {}", path.display()))?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW);
    if let Some(m) = mode {
        opts.mode(m);
    }
    let written = write_open(path, data, &opts);
    if written.is_err() {
        if let Some(old) = locked {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(old));
        }
    }
    written?;
    if let Some(m) = mode.or(locked) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(m))
            .with_context(|| format!("cannot chmod {}", path.display()))?;
    }
    Ok(())
}

fn first_bytes(path: &Path, count: usize) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    let mut bytes = vec![0; count];
    let f = std::fs::File::open(path).ok()?;
    f.read_exact_at(&mut bytes, 0).ok()?;
    Some(bytes)
}

fn write_over(path: &Path, f: &std::fs::File, data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    let had = f.metadata()?.len();
    let shared = usize::try_from(had).map_or(data.len(), |n| n.min(data.len()));
    let old = first_bytes(path, shared);
    let (over, beyond) = data.split_at(shared);
    let done = f
        .write_all_at(beyond, had)
        .and_then(|()| f.write_all_at(over, 0))
        .and_then(|()| f.set_len(data.len() as u64));
    if done.is_err() {
        let _ = old.map(|bytes| f.write_all_at(&bytes, 0));
        let _ = f.set_len(had);
    }
    done
}

fn write_open(path: &Path, data: &[u8], opts: &std::fs::OpenOptions) -> Result<()> {
    let f = opts.open(path).map_err(|e| {
        if e.raw_os_error() == Some(libc::ELOOP) {
            anyhow::anyhow!(
                "{} is a symbolic link, and heimr writes only regular files; remove the link or manage its target",
                path.display()
            )
        } else {
            anyhow::Error::new(e).context(format!("cannot write {}", path.display()))
        }
    })?;
    write_over(path, &f, data).with_context(|| format!("cannot write {}", path.display()))
}

fn spawn_fed(
    cmd: &str,
    args: &[&str],
    env: &[(&str, &str)],
    input: &[u8],
) -> Result<(std::process::Child, std::thread::JoinHandle<()>)> {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let mut child = Command::new(cmd)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot run {cmd}"))?;
    let mut pipe = child.stdin.take().context("no stdin")?;
    unsafe { libc::fcntl(pipe.as_raw_fd(), F_SETNOSIGPIPE, 1) };
    let data = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&data);
    });
    Ok((child, writer))
}

fn spawn_piped(cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<std::process::Child> {
    Command::new(cmd)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot run {cmd}"))
}

type Chunk = (bool, Option<Vec<u8>>);

fn chunk_readers(child: &mut std::process::Child) -> std::sync::mpsc::Receiver<Chunk> {
    use std::io::Read;
    let (tx, rx) = std::sync::mpsc::channel::<Chunk>();
    let pipes: [(bool, Option<Box<dyn Read + Send>>); 2] = [
        (
            true,
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        ),
        (
            false,
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        ),
    ];
    for (is_out, pipe) in pipes {
        let tx = tx.clone();
        std::thread::spawn(move || {
            if let Some(mut p) = pipe {
                let mut buf = [0u8; 8192];
                loop {
                    match p.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if tx.send((is_out, Some(buf[..n].to_vec()))).is_err() {
                                return;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            }
            let _ = tx.send((is_out, None));
        });
    }
    rx
}

type LineReaders = (
    std::sync::mpsc::Receiver<String>,
    Vec<std::thread::JoinHandle<()>>,
);

fn line_readers(child: &mut std::process::Child) -> LineReaders {
    use std::io::{BufRead, BufReader, Read};
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let streams: Vec<Box<dyn Read + Send>> = [
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    let readers = streams
        .into_iter()
        .map(|stream| {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let text = String::from_utf8_lossy(&buf);
                            for part in text.split(['\n', '\r']) {
                                if !part.trim().is_empty() && tx.send(part.to_string()).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            })
        })
        .collect();
    (rx, readers)
}
