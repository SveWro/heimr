use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

const TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];
const NOTICES: &str = "THIRD-PARTY-NOTICES";
const TEXTS: [&str; 7] = [
    "LICENSE-MIT",
    "LICENSE-MIT.md",
    "LICENSE-MIT.txt",
    "LICENSE",
    "LICENCE",
    "LICENSE.md",
    "LICENSE.txt",
];
const MIT_GRANT: &str = "Permission is hereby granted, free of charge";
const RULE: &str =
    "--------------------------------------------------------------------------------";
const HEADER: &str = "Third-party notices for heimr

heimr is licensed under the GNU General Public License, version 3 only (see
LICENSE). The heimr program also contains the Rust crates listed below. Each of
them is available under the MIT license, and heimr uses them on those terms.
Their license texts follow in the order of the list.
";

fn metadata(target: &str) -> Value {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked"])
        .args(["--filter-platform", target])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn is_proc_macro(package: &Value) -> bool {
    package["targets"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|target| target["kind"].as_array().unwrap())
        .any(|kind| kind == "proc-macro")
}

fn at_runtime(dep: &Value) -> bool {
    dep["dep_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|kind| kind["kind"].is_null())
}

fn shipped(meta: &Value) -> Vec<Value> {
    let by_id = |list: &Value| -> BTreeMap<String, Value> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|item| (item["id"].as_str().unwrap().to_string(), item.clone()))
            .collect()
    };
    let packages = by_id(&meta["packages"]);
    let nodes = by_id(&meta["resolve"]["nodes"]);
    let root = meta["resolve"]["root"].as_str().unwrap().to_string();
    let mut seen = BTreeSet::new();
    let mut todo = vec![root.clone()];
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        for dep in nodes[&id]["deps"].as_array().unwrap() {
            let next = dep["pkg"].as_str().unwrap();
            if at_runtime(dep) && !is_proc_macro(&packages[next]) {
                todo.push(next.to_string());
            }
        }
    }
    seen.remove(&root);
    seen.iter().map(|id| packages[id].clone()).collect()
}

fn offers_mit(license: &str) -> bool {
    license
        .split(" OR ")
        .flat_map(|part| part.split('/'))
        .any(|part| part.trim() == "MIT")
}

fn mit_text(dir: &Path) -> Option<String> {
    TEXTS
        .iter()
        .filter_map(|name| std::fs::read_to_string(dir.join(name)).ok())
        .map(|text| text.replace("\r\n", "\n").trim().to_string())
        .find(|text| text.contains(MIT_GRANT))
}

fn section(package: &Value) -> Result<String, String> {
    let name = package["name"].as_str().unwrap();
    let license = package["license"]
        .as_str()
        .unwrap_or("no license expression");
    if !offers_mit(license) {
        return Err(format!(
            "{name} is under {license}, and {NOTICES} only covers crates that offer MIT"
        ));
    }
    let dir = Path::new(package["manifest_path"].as_str().unwrap())
        .parent()
        .unwrap();
    let text = mit_text(dir)
        .ok_or_else(|| format!("{name} has no MIT license text in {}", dir.display()))?;
    let authors: Vec<&str> = package["authors"]
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut out = format!("{RULE}\n{name}\nLicense: {license}, used under MIT\n");
    if !authors.is_empty() {
        out.push_str(&format!("Authors: {}\n", authors.join(", ")));
    }
    if let Some(repository) = package["repository"].as_str() {
        out.push_str(&format!("Source: {repository}\n"));
    }
    out.push_str(&format!("\n{text}\n"));
    Ok(out)
}

fn expected() -> Result<String, Vec<String>> {
    let mut names = BTreeSet::new();
    let mut sections = BTreeSet::new();
    let mut problems = Vec::new();
    for target in TARGETS {
        for package in shipped(&metadata(target)) {
            let name = package["name"].as_str().unwrap().to_string();
            match section(&package) {
                Ok(text) => {
                    sections.insert((name.clone(), text));
                    names.insert(name);
                }
                Err(problem) => problems.push(problem),
            }
        }
    }
    if !problems.is_empty() {
        problems.sort();
        problems.dedup();
        return Err(problems);
    }
    let mut out = format!("{HEADER}\n");
    for name in &names {
        out.push_str(&format!("  {name}\n"));
    }
    for (_, text) in &sections {
        out.push_str(&format!("\n{text}"));
    }
    Ok(out)
}

#[test]
fn notices_hold_the_license_of_every_crate_in_the_program() {
    let expected = expected().unwrap_or_else(|problems| panic!("{}", problems.join("\n")));
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(NOTICES);
    if std::env::var("HEIMR_WRITE_NOTICES").as_deref() == Ok("1") {
        std::fs::write(&path, &expected).unwrap();
        return;
    }
    let found = std::fs::read_to_string(&path).unwrap_or_default();
    if found != expected {
        let line = found
            .lines()
            .zip(expected.lines())
            .position(|(have, want)| have != want)
            .unwrap_or_else(|| found.lines().count().min(expected.lines().count()));
        panic!(
            "{NOTICES} differs from the crates in Cargo.lock from line {} on; \
             HEIMR_WRITE_NOTICES=1 cargo test --test third_party writes it anew",
            line + 1
        );
    }
}

#[test]
fn only_licenses_with_an_mit_option_count() {
    for license in [
        "MIT",
        "MIT OR Apache-2.0",
        "Apache-2.0 OR MIT",
        "MIT/Apache-2.0",
        "Unlicense OR MIT",
        "MIT OR Apache-2.0 WITH LLVM-exception",
    ] {
        assert!(offers_mit(license), "{license}");
    }
    for license in [
        "Apache-2.0",
        "MPL-2.0",
        "GPL-2.0-only OR MIT-0",
        "(MIT OR Apache-2.0) AND Unicode-3.0",
        "MIT AND BSD-3-Clause",
        "MIT WITH LLVM-exception",
    ] {
        assert!(!offers_mit(license), "{license}");
    }
}
