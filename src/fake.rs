use crate::plistutil;
use crate::system::{Lock, Output, System};
use anyhow::Result;
use plist::{Dictionary, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

type FileMap = BTreeMap<PathBuf, (PathBuf, Vec<u8>, Option<u32>)>;
type DirLinks = BTreeMap<PathBuf, (PathBuf, PathBuf)>;
type FileChanges = HashMap<String, Vec<(PathBuf, Vec<u8>)>>;
type Environments = Vec<(String, Vec<(String, String)>)>;

pub struct FakeSystem {
    outputs: Mutex<HashMap<String, Output>>,
    sequences: Mutex<HashMap<String, VecDeque<Output>>>,
    cargo_dir: Mutex<Option<PathBuf>>,
    unreadable: Mutex<HashSet<PathBuf>>,
    afterwards: Mutex<HashMap<String, Vec<(String, Output)>>>,
    prefixes: Mutex<Vec<(String, Output)>>,
    files_after: Mutex<FileChanges>,
    files: Mutex<FileMap>,
    dirs: Mutex<BTreeMap<PathBuf, PathBuf>>,
    calls: Mutex<Vec<String>>,
    environments: Mutex<Environments>,
    inputs: Mutex<Vec<(String, Vec<u8>)>>,
    downloads: Mutex<HashMap<String, Vec<u8>>>,
    removed: Mutex<FileMap>,
    removed_log: Mutex<Vec<(PathBuf, Vec<u8>)>>,
    symlinks: Mutex<HashSet<PathBuf>>,
    dir_links: Mutex<DirLinks>,
    links: Mutex<HashMap<PathBuf, PathBuf>>,
    attributes: Mutex<HashMap<PathBuf, (u32, u32)>>,
    hanging: Mutex<HashSet<String>>,
    failing: Mutex<HashSet<String>>,
    missing: Mutex<HashSet<String>>,
    held_locks: Mutex<HashSet<PathBuf>>,
    answers: Mutex<VecDeque<String>>,
    questions: Mutex<Vec<String>>,
    rows: Mutex<Vec<String>>,
    variables: Mutex<HashMap<String, String>>,
    pub home_dir: PathBuf,
    pub name: String,
}

fn key(cmd: &str, args: &[&str]) -> String {
    let mut k = cmd.to_string();
    for a in args {
        k.push(' ');
        k.push_str(a);
    }
    k
}

fn fold(path: &Path) -> PathBuf {
    path.components()
        .map(|c| match c {
            Component::Normal(n) => {
                OsString::from(n.to_string_lossy().to_uppercase().to_lowercase())
            }
            other => other.as_os_str().to_os_string(),
        })
        .collect()
}

impl FakeSystem {
    pub fn new(name: &str) -> Self {
        let fake = FakeSystem {
            outputs: Mutex::new(HashMap::new()),
            sequences: Mutex::new(HashMap::new()),
            cargo_dir: Mutex::new(None),
            unreadable: Mutex::new(HashSet::new()),
            afterwards: Mutex::new(HashMap::new()),
            prefixes: Mutex::new(Vec::new()),
            files_after: Mutex::new(HashMap::new()),
            files: Mutex::new(BTreeMap::new()),
            dirs: Mutex::new(BTreeMap::new()),
            calls: Mutex::new(Vec::new()),
            environments: Mutex::new(Vec::new()),
            inputs: Mutex::new(Vec::new()),
            downloads: Mutex::new(HashMap::new()),
            removed: Mutex::new(BTreeMap::new()),
            removed_log: Mutex::new(Vec::new()),
            symlinks: Mutex::new(HashSet::new()),
            dir_links: Mutex::new(BTreeMap::new()),
            links: Mutex::new(HashMap::new()),
            attributes: Mutex::new(HashMap::new()),
            hanging: Mutex::new(HashSet::new()),
            failing: Mutex::new(HashSet::new()),
            missing: Mutex::new(HashSet::new()),
            held_locks: Mutex::new(HashSet::new()),
            answers: Mutex::new(VecDeque::new()),
            questions: Mutex::new(Vec::new()),
            rows: Mutex::new(Vec::new()),
            variables: Mutex::new(HashMap::new()),
            home_dir: PathBuf::from("/Users/test"),
            name: name.to_string(),
        };
        fake.put(
            Path::new(crate::runner::MAS_PLACES[0]),
            Vec::new(),
            Some(0o755),
        );
        fake
    }

    pub fn set_answers(&self, answers: &[&str]) {
        *self.answers.lock().unwrap() = answers.iter().map(|a| a.to_string()).collect();
    }

    pub fn questions(&self) -> Vec<String> {
        self.questions.lock().unwrap().clone()
    }

    pub fn last_rows(&self) -> Vec<String> {
        self.rows.lock().unwrap().clone()
    }

    pub fn set_variable(&self, name: &str, value: &str) {
        self.variables
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
    }

    fn next_answer(&self, question: String) -> Option<String> {
        self.questions.lock().unwrap().push(question);
        self.answers.lock().unwrap().pop_front()
    }

    pub fn set_output(&self, cmdline: &str, code: i32, stdout: impl Into<Vec<u8>>) {
        self.outputs.lock().unwrap().insert(
            cmdline.to_string(),
            Output {
                code,
                stdout: stdout.into(),
                stderr: String::new(),
            },
        );
    }

    pub fn set_output_after(
        &self,
        trigger: &str,
        cmdline: &str,
        code: i32,
        stdout: impl Into<Vec<u8>>,
    ) {
        self.afterwards
            .lock()
            .unwrap()
            .entry(trigger.to_string())
            .or_default()
            .push((
                cmdline.to_string(),
                Output {
                    code,
                    stdout: stdout.into(),
                    stderr: String::new(),
                },
            ));
    }

    pub fn set_output_prefix(&self, prefix: &str, code: i32, stdout: impl Into<Vec<u8>>) {
        self.prefixes.lock().unwrap().push((
            prefix.to_string(),
            Output {
                code,
                stdout: stdout.into(),
                stderr: String::new(),
            },
        ));
    }

    fn scripted(&self, k: &str) -> Option<Output> {
        self.next_in_sequence(k)
            .or_else(|| self.outputs.lock().unwrap().get(k).cloned())
            .or_else(|| {
                self.prefixes
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(p, _)| k.starts_with(p.as_str()))
                    .map(|(_, o)| o.clone())
            })
    }

    pub fn set_output_after_full(&self, trigger: &str, cmdline: &str, output: Output) {
        self.afterwards
            .lock()
            .unwrap()
            .entry(trigger.to_string())
            .or_default()
            .push((cmdline.to_string(), output));
    }

    pub fn set_file_after(&self, trigger: &str, path: &Path, data: &[u8]) {
        self.files_after
            .lock()
            .unwrap()
            .entry(trigger.to_string())
            .or_default()
            .push((path.to_path_buf(), data.to_vec()));
    }

    fn fire(&self, k: &str) {
        let after = self.files_after.lock().unwrap().remove(k);
        for (path, data) in after.unwrap_or_default() {
            self.put(&self.spot(&path), data, None);
        }
        let Some(changes) = self.afterwards.lock().unwrap().remove(k) else {
            return;
        };
        let mut outputs = self.outputs.lock().unwrap();
        for (cmdline, o) in changes {
            outputs.insert(cmdline, o);
        }
    }

    pub fn set_output_full(&self, cmdline: &str, code: i32, stdout: &str, stderr: &str) {
        self.outputs.lock().unwrap().insert(
            cmdline.to_string(),
            Output {
                code,
                stdout: stdout.as_bytes().to_vec(),
                stderr: stderr.to_string(),
            },
        );
    }

    pub fn set_unreadable(&self, path: &Path) {
        self.unreadable.lock().unwrap().insert(fold(path));
    }

    pub fn set_cargo_home(&self, dir: &Path) {
        *self.cargo_dir.lock().unwrap() = Some(dir.to_path_buf());
    }

    pub fn set_outputs_in_order(&self, cmdline: &str, outputs: &[(i32, Vec<u8>)]) {
        self.sequences.lock().unwrap().insert(
            cmdline.to_string(),
            outputs
                .iter()
                .map(|(code, stdout)| Output {
                    code: *code,
                    stdout: stdout.clone(),
                    stderr: String::new(),
                })
                .collect(),
        );
    }

    pub fn set_output_sequence(&self, cmdline: &str, codes: &[i32]) {
        let outputs: Vec<(i32, Vec<u8>)> = codes.iter().map(|c| (*c, Vec::new())).collect();
        self.set_outputs_in_order(cmdline, &outputs);
    }

    fn next_in_sequence(&self, k: &str) -> Option<Output> {
        let mut all = self.sequences.lock().unwrap();
        let queue = all.get_mut(k)?;
        if queue.len() > 1 {
            queue.pop_front()
        } else {
            queue.front().cloned()
        }
    }

    pub fn set_plist(&self, cmdline: &str, value: &plist::Value) {
        let mut out = Vec::new();
        value.to_writer_xml(&mut out).expect("plist");
        self.set_output(cmdline, 0, out);
    }

    pub fn set_download(&self, url: &str, data: &[u8]) {
        self.downloads
            .lock()
            .unwrap()
            .insert(url.to_string(), data.to_vec());
    }

    pub fn add_file(&self, path: &Path, data: &[u8]) {
        self.put(&self.spot(path), data.to_vec(), None);
    }

    pub fn add_file_mode(&self, path: &Path, data: &[u8], mode: u32) {
        self.put(&self.spot(path), data.to_vec(), Some(mode));
    }

    pub fn add_symlink(&self, path: &Path, data: &[u8]) {
        let at = self.spot(path);
        self.put(&at, data.to_vec(), None);
        self.symlinks.lock().unwrap().insert(fold(&at));
    }

    pub fn add_dir_link(&self, path: &Path, target: &Path) {
        let at = self.named(path);
        let key = fold(&at);
        let depth = key.components().count();
        let below = |k: &PathBuf| k.starts_with(&key) && *k != key;
        let mut files = self.files.lock().unwrap();
        let moved: Vec<PathBuf> = files.keys().filter(|k| below(k)).cloned().collect();
        for k in moved {
            let (old, data, mode) = files.remove(&k).expect("listed");
            let to = target.join(old.components().skip(depth).collect::<PathBuf>());
            files.insert(fold(&to), (to, data, mode));
        }
        drop(files);
        let mut dirs = self.dirs.lock().unwrap();
        let moved: Vec<PathBuf> = dirs.keys().filter(|k| below(k)).cloned().collect();
        for k in moved {
            let old = dirs.remove(&k).expect("listed");
            let to = target.join(old.components().skip(depth).collect::<PathBuf>());
            dirs.insert(fold(&to), to);
        }
        dirs.remove(&key);
        drop(dirs);
        self.dir_links
            .lock()
            .unwrap()
            .insert(key, (at, target.to_path_buf()));
    }

    fn real(&self, path: &Path) -> PathBuf {
        let links = self.dir_links.lock().unwrap();
        let mut out = PathBuf::new();
        for c in path.components() {
            out.push(c);
            for _ in 0..32 {
                match links.get(&fold(&out)) {
                    Some((_, target)) => out = target.clone(),
                    None => break,
                }
            }
        }
        out
    }

    fn spot(&self, path: &Path) -> PathBuf {
        match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => self.real(parent).join(name),
            _ => path.to_path_buf(),
        }
    }

    fn named(&self, path: &Path) -> PathBuf {
        match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => self.spelled(&self.real(parent)).join(name),
            _ => path.to_path_buf(),
        }
    }

    fn spelled(&self, at: &Path) -> PathBuf {
        let parts: Vec<Component> = at.components().collect();
        let files = self.files.lock().unwrap();
        let dirs = self.dirs.lock().unwrap();
        let links = self.dir_links.lock().unwrap();
        for n in (1..=parts.len()).rev() {
            let key = fold(&parts[..n].iter().collect::<PathBuf>());
            let known = files
                .iter()
                .map(|(k, (p, _, _))| (k, p))
                .chain(dirs.iter())
                .chain(links.iter().map(|(k, (p, _))| (k, p)))
                .find(|(k, _)| k.starts_with(&key));
            if let Some((_, p)) = known {
                let mut out: PathBuf = p.components().take(n).collect();
                out.extend(&parts[n..]);
                return out;
            }
        }
        at.to_path_buf()
    }

    fn put(&self, at: &Path, data: Vec<u8>, mode: Option<u32>) {
        let name = self.spelled(at);
        let mut files = self.files.lock().unwrap();
        let mode = mode.or_else(|| files.get(&fold(at)).and_then(|(_, _, m)| *m));
        files.insert(fold(at), (name, data, mode));
    }

    fn holds(&self, key: &Path) -> bool {
        let files = self.files.lock().unwrap();
        let dirs = self.dirs.lock().unwrap();
        let links = self.dir_links.lock().unwrap();
        dirs.keys().any(|d| d.starts_with(key))
            || files.keys().any(|k| k.starts_with(key) && k != key)
            || links.keys().any(|l| l.starts_with(key) && l != key)
    }

    fn linked(&self, key: &Path) -> bool {
        self.dir_links.lock().unwrap().contains_key(key)
            || self.symlinks.lock().unwrap().contains(key)
    }

    pub fn hang(&self, cmdline: &str) {
        self.hanging.lock().unwrap().insert(cmdline.to_string());
    }

    pub fn fail_once(&self, cmdline: &str) {
        self.failing.lock().unwrap().insert(cmdline.to_string());
    }

    pub fn without_tool(&self, cmd: &str) {
        self.missing.lock().unwrap().insert(cmd.to_string());
    }

    pub fn add_tool(&self, cmd: &str) {
        self.missing.lock().unwrap().remove(cmd);
    }

    fn absent(&self, cmd: &str) -> Result<()> {
        if self.missing.lock().unwrap().contains(cmd) {
            return Err(
                anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotFound))
                    .context(format!("cannot run {cmd}")),
            );
        }
        Ok(())
    }

    pub fn add_link(&self, path: &Path, target: &Path) {
        self.links
            .lock()
            .unwrap()
            .insert(fold(path), target.to_path_buf());
    }

    pub fn set_attributes(&self, path: &Path, mode: u32, group: u32) {
        self.attributes
            .lock()
            .unwrap()
            .insert(fold(path), (mode, group));
    }

    pub fn add_dir(&self, path: &Path) {
        let at = self.spelled(&self.real(path));
        self.dirs.lock().unwrap().entry(fold(&at)).or_insert(at);
    }

    pub fn hold_lock(&self, path: &Path) {
        self.held_locks.lock().unwrap().insert(path.to_path_buf());
    }

    pub fn release_lock(&self, path: &Path) {
        self.held_locks.lock().unwrap().remove(path);
    }

    pub fn file(&self, path: &Path) -> Option<Vec<u8>> {
        let key = fold(&self.real(path));
        self.files
            .lock()
            .unwrap()
            .get(&key)
            .map(|(_, d, _)| d.clone())
    }

    pub fn file_text(&self, path: &Path) -> Option<String> {
        self.file(path)
            .map(|d| String::from_utf8_lossy(&d).into_owned())
    }

    pub fn removed_texts(&self, path: &Path) -> Vec<String> {
        let key = fold(&self.spot(path));
        self.removed_log
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .collect()
    }

    pub fn removed_file(&self, path: &Path) -> Option<Vec<u8>> {
        let key = fold(&self.spot(path));
        self.removed
            .lock()
            .unwrap()
            .get(&key)
            .map(|(_, d, _)| d.clone())
    }

    pub fn removed_text(&self, path: &Path) -> Option<String> {
        self.removed_file(path)
            .map(|d| String::from_utf8_lossy(&d).into_owned())
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    pub fn called(&self, prefix: &str) -> bool {
        self.calls().iter().any(|c| c.starts_with(prefix))
    }

    pub fn environment_of(&self, cmdline: &str) -> Option<Vec<(String, String)>> {
        self.environments
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(k, _)| k == cmdline)
            .map(|(_, env)| env.clone())
    }

    pub fn environments_of(&self, cmdline: &str) -> Vec<Vec<(String, String)>> {
        self.environments
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| k == cmdline)
            .map(|(_, env)| env.clone())
            .collect()
    }

    pub fn input_of(&self, cmdline: &str) -> Option<Vec<u8>> {
        self.inputs
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(k, _)| k == cmdline)
            .map(|(_, input)| input.clone())
    }

    fn hung(&self, cmd: &str, args: &[&str], secs: u64) -> Result<()> {
        if self.hanging.lock().unwrap().contains(&key(cmd, args)) {
            anyhow::bail!("{cmd} {} did not answer within {secs} s", args.join(" "));
        }
        Ok(())
    }

    fn remember_environment(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) {
        self.environments.lock().unwrap().push((
            key(cmd, args),
            env.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ));
    }
}

impl FakeSystem {
    fn export_dict(&self, export_key: &str) -> Dictionary {
        self.outputs
            .lock()
            .unwrap()
            .get(export_key)
            .map(|o| plistutil::parse_dict(&o.stdout))
            .unwrap_or_default()
    }

    fn simulate_defaults(&self, args: &[&str]) -> bool {
        let (host, rest) = match args.first() {
            Some(&"-currentHost") => (true, &args[1..]),
            _ => (false, args),
        };
        if rest.len() < 3 {
            return false;
        }
        let domain = rest[1];
        let export_key = if host {
            format!("defaults -currentHost export {domain} -")
        } else {
            format!("defaults export {domain} -")
        };
        match rest[0] {
            "write" => match written_value(rest) {
                Some(v) => {
                    let mut d = self.export_dict(&export_key);
                    d.insert(rest[2].to_string(), v);
                    self.set_plist(&export_key, &Value::Dictionary(d));
                    true
                }
                None => false,
            },
            "delete" => {
                let mut d = self.export_dict(&export_key);
                d.remove(rest[2]);
                self.set_plist(&export_key, &Value::Dictionary(d));
                true
            }
            "import" => self.import_domain(&export_key, domain, rest[2]),
            _ => false,
        }
    }

    fn import_domain(&self, export_key: &str, domain: &str, file: &str) -> bool {
        let Some(data) = self.file(Path::new(file)) else {
            return false;
        };
        if domain == "com.apple.dock" {
            let mut d = plistutil::parse_dict(&data);
            label_file_tiles(&mut d);
            self.set_plist(export_key, &Value::Dictionary(d));
        } else {
            self.set_output(export_key, 0, data);
        }
        true
    }

    fn fake_curl(&self, args: &[&str]) -> Option<Output> {
        let url = args.last().map(|s| s.to_string()).unwrap_or_default();
        let data = self.downloads.lock().unwrap().get(&url).cloned()?;
        if let Some(i) = args.iter().position(|a| *a == "-o") {
            if let Some(path) = args.get(i + 1) {
                self.put(&self.spot(Path::new(path)), data, None);
                return Some(quiet_ok());
            }
        }
        Some(Output {
            code: 0,
            stdout: data,
            stderr: String::new(),
        })
    }

    fn fake_trash(&self, k: &str, args: &[&str]) -> Output {
        if let Some(o) = self.scripted(k) {
            return o;
        }
        let gone: Vec<PathBuf> = args
            .iter()
            .map(|a| fold(&self.spot(Path::new(a))))
            .collect();
        let kept = |p: &PathBuf| !gone.iter().any(|g| p.starts_with(g));
        self.files.lock().unwrap().retain(|p, _| kept(p));
        self.dirs.lock().unwrap().retain(|p, _| kept(p));
        self.dir_links.lock().unwrap().retain(|p, _| kept(p));
        self.symlinks.lock().unwrap().retain(kept);
        quiet_ok()
    }
}

fn quiet_ok() -> Output {
    Output {
        code: 0,
        stdout: Vec::new(),
        stderr: String::new(),
    }
}

fn written_value(rest: &[&str]) -> Option<Value> {
    if rest.len() == 4 && rest[3].starts_with('<') {
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\">{}</plist>",
            rest[3]
        );
        return plistutil::parse(xml.as_bytes());
    }
    if rest.len() >= 4 && rest[3] == "-array" {
        return Some(Value::Array(
            rest[4..]
                .iter()
                .map(|s| Value::String(s.to_string()))
                .collect(),
        ));
    }
    if rest.len() < 5 {
        return None;
    }
    let (flag, val) = (rest[3], rest[4]);
    match flag {
        "-int" => val.parse::<i64>().ok().map(|i| Value::Integer(i.into())),
        "-float" => val.parse::<f64>().ok().map(Value::Real),
        "-bool" => Some(Value::Boolean(matches!(val, "true" | "YES" | "1" | "yes"))),
        "-string" => Some(Value::String(val.to_string())),
        _ => None,
    }
}

fn label_file_tiles(d: &mut plist::Dictionary) {
    for k in ["persistent-apps", "persistent-others"] {
        let Some(Value::Array(tiles)) = d.get_mut(k) else {
            continue;
        };
        for t in tiles.iter_mut() {
            let Some(td) = t.as_dictionary_mut() else {
                continue;
            };
            if td.get("tile-type").and_then(Value::as_string) != Some("file-tile") {
                continue;
            }
            if let Some(Value::Dictionary(inner)) = td.get_mut("tile-data") {
                inner.insert("file-label".into(), Value::String("label".into()));
            }
        }
    }
}

impl System for FakeSystem {
    fn pause(&self, millis: u64) {
        self.calls.lock().unwrap().push(format!("pause {millis}"));
    }

    fn run(&self, cmd: &str, args: &[&str]) -> Result<Output> {
        let k = key(cmd, args);
        self.calls.lock().unwrap().push(k.clone());
        self.fire(&k);
        self.absent(cmd)?;
        if self.failing.lock().unwrap().remove(&k) {
            anyhow::bail!("{k} could not be started");
        }
        let scripted_failure = self
            .outputs
            .lock()
            .unwrap()
            .get(&k)
            .is_some_and(|o| o.code != 0);
        if cmd == "defaults" && !scripted_failure && self.simulate_defaults(args) {
            return Ok(quiet_ok());
        }
        if cmd == "curl" {
            if let Some(o) = self.fake_curl(args) {
                return Ok(o);
            }
        }
        if cmd == "/usr/bin/trash" {
            return Ok(self.fake_trash(&k, args));
        }
        if cmd == "killall" {
            if let Some(p) = args.first() {
                self.outputs
                    .lock()
                    .unwrap()
                    .remove(&format!("pgrep -x {p}"));
            }
            return Ok(quiet_ok());
        }
        if cmd == "wallpaper" && args.first() == Some(&"set") {
            if let Some(path) = args.last() {
                self.set_output("wallpaper get", 0, format!("{path}\n"));
            }
            return Ok(quiet_ok());
        }
        Ok(self.scripted(&k).unwrap_or(Output {
            code: 1,
            stdout: Vec::new(),
            stderr: match (cmd, args.first()) {
                ("brew", Some(&"trust")) => "Error: Unknown command: brew trust".into(),
                _ => format!("fake: no output scripted for `{k}`"),
            },
        }))
    }

    fn run_timeout(&self, cmd: &str, args: &[&str], secs: u64) -> Result<Output> {
        let out = self.run(cmd, args)?;
        self.hung(cmd, args, secs)?;
        Ok(out)
    }

    fn run_env_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        secs: u64,
    ) -> Result<Output> {
        self.remember_environment(cmd, args, env);
        let out = self.run(cmd, args)?;
        self.hung(cmd, args, secs)?;
        Ok(out)
    }

    fn run_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
        self.remember_environment(cmd, args, env);
        self.run(cmd, args)
    }

    fn run_lines(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        each: &mut dyn FnMut(Option<&str>),
    ) -> Result<i32> {
        self.remember_environment(cmd, args, env);
        let k = key(cmd, args);
        self.calls.lock().unwrap().push(k.clone());
        self.fire(&k);
        self.absent(cmd)?;
        let Some(o) = self.scripted(&k) else {
            each(Some(&format!("fake: no output scripted for `{k}`")));
            return Ok(1);
        };
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        for l in text.lines().chain(o.stderr.lines()) {
            each(Some(l));
        }
        each(None);
        Ok(o.code)
    }

    fn run_input(&self, cmd: &str, args: &[&str], input: &[u8]) -> Result<Output> {
        self.inputs
            .lock()
            .unwrap()
            .push((key(cmd, args), input.to_vec()));
        self.run(cmd, args)
    }

    fn run_input_env(
        &self,
        cmd: &str,
        args: &[&str],
        input: &[u8],
        env: &[(&str, &str)],
    ) -> Result<Output> {
        self.remember_environment(cmd, args, env);
        self.run_input(cmd, args, input)
    }

    fn env_var(&self, name: &str) -> Option<String> {
        self.variables.lock().unwrap().get(name).cloned()
    }

    fn person(&self, _interactive: bool) -> bool {
        !self.answers.lock().unwrap().is_empty()
    }

    fn ask_secret(&self, question: &str) -> Result<Option<String>> {
        Ok(self.next_answer(question.to_string()))
    }

    fn ask(&self, question: &str, default: &str) -> Result<Option<String>> {
        Ok(self.next_answer(question.to_string()).map(|a| {
            if a.is_empty() {
                default.to_string()
            } else {
                a
            }
        }))
    }

    fn pick_one(&self, question: &str, items: &[crate::ui::PickItem]) -> Result<Option<usize>> {
        *self.rows.lock().unwrap() = items.iter().map(|i| i.label.clone()).collect();
        let answer = self.next_answer(question.to_string());
        Ok(answer.and_then(|a| items.iter().position(|i| i.label.contains(&a))))
    }

    fn pick_some(
        &self,
        question: &str,
        items: &[crate::ui::PickItem],
    ) -> Result<Option<Vec<bool>>> {
        let answer = self.next_answer(question.to_string());
        Ok(answer.map(|a| {
            items
                .iter()
                .map(|i| a.split(',').any(|w| w == i.label))
                .collect()
        }))
    }

    fn run_inherit_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<i32> {
        self.remember_environment(cmd, args, env);
        self.run_inherit(cmd, args)
    }

    fn run_inherit(&self, cmd: &str, args: &[&str]) -> Result<i32> {
        let k = key(cmd, args);
        self.calls.lock().unwrap().push(k.clone());
        self.fire(&k);
        self.absent(cmd)?;
        if let Some(o) = self.next_in_sequence(&k) {
            return Ok(o.code);
        }
        Ok(self
            .outputs
            .lock()
            .unwrap()
            .get(&k)
            .map(|o| o.code)
            .unwrap_or(1))
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        let at = fold(&self.real(path));
        let refused = {
            let unreadable = self.unreadable.lock().unwrap();
            unreadable.contains(&fold(path)) || unreadable.contains(&at)
        };
        if refused {
            anyhow::bail!("cannot read {}: permission denied", path.display());
        }
        Ok(self.file(path))
    }

    fn overwrite(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("overwrite {}", path.display()));
        self.write(path, data, None)
    }

    fn write(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("write {}", path.display()));
        let at = self.spot(path);
        if self.linked(&fold(&at)) {
            anyhow::bail!(
                "{} is a symbolic link, and heimr writes only regular files; remove the link or manage its target",
                path.display()
            );
        }
        self.put(&at, data.to_vec(), mode);
        Ok(())
    }

    fn append(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("append {}", path.display()));
        let at = self.spot(path);
        let mut old = self.file(&at).unwrap_or_default();
        old.extend_from_slice(data);
        let mode = self.mode_of(&at);
        self.put(&at, old, mode);
        Ok(())
    }

    fn remove(&self, path: &Path) -> Result<bool> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("remove {}", path.display()));
        let key = fold(&self.spot(path));
        if self.dir_links.lock().unwrap().remove(&key).is_some() {
            return Ok(true);
        }
        self.symlinks.lock().unwrap().remove(&key);
        let gone = self.files.lock().unwrap().remove(&key);
        match gone {
            Some(entry) => {
                self.removed_log
                    .lock()
                    .unwrap()
                    .push((key.clone(), entry.1.clone()));
                self.removed.lock().unwrap().insert(key, entry);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn try_lock(&self, path: &Path) -> Result<Option<Lock>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("lock {}", path.display()));
        let held = self.held_locks.lock().unwrap().contains(path);
        Ok((!held).then(|| Lock::new(None)))
    }

    fn temp_file(&self, name: &str, data: &[u8], mode: u32) -> Result<PathBuf> {
        let path = self.temp_dir().join(format!("heimr-{name}"));
        self.write(&path, data, Some(mode))?;
        Ok(path)
    }

    fn private_dir(&self, base: &Path, name: &str) -> Result<PathBuf> {
        let path = base.join(format!("heimr-{name}"));
        self.calls
            .lock()
            .unwrap()
            .push(format!("private dir {}", path.display()));
        self.add_dir(&path);
        Ok(path)
    }

    fn remove_private_dir(&self, path: &Path) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("remove private dir {}", path.display()));
        let key = fold(&self.real(path));
        self.dirs
            .lock()
            .unwrap()
            .retain(|d, _| !d.starts_with(&key));
        self.files
            .lock()
            .unwrap()
            .retain(|f, _| !f.starts_with(&key));
        Ok(())
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        let mapped = self.links.lock().unwrap().get(&fold(path)).cloned();
        if let Some(target) = mapped {
            return target;
        }
        if !self.exists(path) {
            return path.to_path_buf();
        }
        self.spelled(&self.real(path))
    }

    fn mode_of(&self, path: &Path) -> Option<u32> {
        let key = fold(&self.real(path));
        let file = self
            .files
            .lock()
            .unwrap()
            .get(&key)
            .and_then(|(_, _, m)| *m);
        file.or_else(|| self.attributes.lock().unwrap().get(&key).map(|a| a.0))
    }

    fn group_of(&self, path: &Path) -> Option<u32> {
        let key = fold(&self.real(path));
        self.attributes.lock().unwrap().get(&key).map(|a| a.1)
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("rename {} {}", from.display(), to.display()));
        let from = self.spot(from);
        let to = self.named(to);
        let key = fold(&from);
        let depth = key.components().count();
        let moved = |old: &Path| -> PathBuf {
            let rest: PathBuf = old.components().skip(depth).collect();
            if rest.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(rest)
            }
        };
        let mut files = self.files.lock().unwrap();
        let mut dirs = self.dirs.lock().unwrap();
        let moved_files: Vec<PathBuf> = files
            .keys()
            .filter(|k| k.starts_with(&key))
            .cloned()
            .collect();
        let moved_dirs: Vec<PathBuf> = dirs
            .keys()
            .filter(|k| k.starts_with(&key))
            .cloned()
            .collect();
        if moved_files.is_empty() && moved_dirs.is_empty() {
            anyhow::bail!("fake: {} does not exist", from.display());
        }
        let taken: Vec<_> = moved_files
            .iter()
            .map(|k| files.remove(k).expect("listed"))
            .collect();
        for (old, data, mode) in taken {
            let p = moved(&old);
            files.insert(fold(&p), (p, data, mode));
        }
        let taken: Vec<PathBuf> = moved_dirs
            .iter()
            .map(|k| dirs.remove(k).expect("listed"))
            .collect();
        for old in taken {
            let p = moved(&old);
            dirs.insert(fold(&p), p);
        }
        Ok(())
    }

    fn exists(&self, path: &Path) -> bool {
        let key = fold(&self.real(path));
        let file = self.files.lock().unwrap().contains_key(&key);
        file || self.holds(&key)
    }

    fn is_symlink(&self, path: &Path) -> bool {
        self.linked(&fold(&self.spot(path)))
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.holds(&fold(&self.real(path)))
    }

    fn list_files(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        let key = fold(&self.real(dir));
        let depth = key.components().count();
        let files = self.files.lock().unwrap();
        let mut out: Vec<PathBuf> = files
            .iter()
            .filter(|(k, _)| k.starts_with(&key) && **k != key)
            .map(|(_, (p, _, _))| p.components().skip(depth).collect())
            .collect();
        out.sort();
        Ok(out)
    }

    fn list_dir(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        let key = fold(&self.real(dir));
        if self.unreadable.lock().unwrap().contains(&key) {
            anyhow::bail!("cannot list {}", dir.display());
        }
        let depth = key.components().count();
        let mut names: BTreeMap<PathBuf, OsString> = BTreeMap::new();
        let files = self.files.lock().unwrap();
        let dirs = self.dirs.lock().unwrap();
        let links = self.dir_links.lock().unwrap();
        let known = files
            .iter()
            .map(|(k, (p, _, _))| (k, p))
            .chain(dirs.iter())
            .chain(links.iter().map(|(k, (p, _))| (k, p)));
        for (k, p) in known {
            if !k.starts_with(&key) || *k == key {
                continue;
            }
            if let (Some(folded), Some(name)) =
                (k.components().nth(depth), p.components().nth(depth))
            {
                names
                    .entry(PathBuf::from(folded.as_os_str()))
                    .or_insert_with(|| name.as_os_str().to_os_string());
            }
        }
        let mut v: Vec<PathBuf> = names.into_values().map(|n| dir.join(n)).collect();
        v.sort();
        Ok(v)
    }

    fn home(&self) -> PathBuf {
        self.home_dir.clone()
    }

    fn cargo_home(&self) -> PathBuf {
        self.cargo_dir
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| self.home_dir.join(".cargo"))
    }

    fn computer_name(&self) -> Result<String> {
        Ok(self.name.clone())
    }

    fn temp_dir(&self) -> PathBuf {
        PathBuf::from("/tmp")
    }
}
