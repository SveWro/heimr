use super::{git_file, only_path, prefix, Entries};
use crate::base::BASE_FILE;
use crate::ctx::Ctx;
use crate::ctx::CONFIG_FILE;
use crate::system::{Output, System};
use anyhow::{bail, Result};
use std::path::Path;

const FILE: &str = ".gitattributes";
const ENCODING: &str = "working-tree-encoding";
const START: &str = "\n# heimr needs these lines while it combines commits\n";
const END: &str = "# end of the lines of heimr\n";

pub(super) fn with_own_merge<T>(ctx: &Ctx, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let Some(file) = git_file(ctx.sys, &ctx.repo, "info/attributes") else {
        return work();
    };
    let at = prefix(ctx);
    let own = format!(
        "{START}{} merge=heimr\n{} -merge\n{END}",
        only_path(&format!("{at}{CONFIG_FILE}")),
        only_path(&format!("{at}{BASE_FILE}"))
    );
    put(ctx.sys, &file, own.as_bytes())?;
    let result = work();
    let cleared = put(ctx.sys, &file, b"");
    result.and_then(|done| cleared.map(|()| done))
}

fn put(sys: &dyn System, file: &Path, own: &[u8]) -> Result<()> {
    let before = sys.read(file)?;
    let text = [&without_own(before.as_deref().unwrap_or_default()), own].concat();
    if text.is_empty() {
        return sys.remove(file).map(|_| ());
    }
    match before {
        Some(before) if before == text => Ok(()),
        Some(_) => sys.overwrite(file, &text),
        None => sys.write(file, &text, None),
    }
}

fn without_own(text: &[u8]) -> Vec<u8> {
    let find = |text: &[u8], part: &str| {
        let part = part.as_bytes();
        text.windows(part.len()).position(|some| some == part)
    };
    let mut rest = text.to_vec();
    while let Some(start) = find(&rest, START) {
        let Some(end) = find(&rest[start..], END) else {
            break;
        };
        rest.drain(start..start + end + END.len());
    }
    rest
}

pub(super) fn other_encoding(
    (sys, repo): (&dyn System, &Path),
    rev: &str,
    entries: &Entries,
) -> Result<Option<String>> {
    let place = repo.to_string_lossy();
    let git = |args: &[&str], env: &[(&str, &str)]| {
        sys.run_env("git", &[&["-C", place.as_ref()], args].concat(), env)
    };
    let sets_it = |path: &&str| -> Result<bool> {
        let text = git(&["cat-file", "blob", &format!("{rev}:{path}")], &[])?;
        Ok(text.stdout_str().contains(ENCODING))
    };
    let mut found = false;
    for path in entries.above_config(FILE) {
        if !sets_it(&path)? {
            continue;
        }
        if !path.ends_with(FILE) {
            let shown = crate::ui::sanitize(path);
            return Ok(Some(format!(
                "the file {shown} has to be called {FILE}, in the same letters"
            )));
        }
        found = true;
    }
    if !found {
        return Ok(None);
    }
    if rev.is_empty() {
        return asked(&|args| git(args, &[]));
    }
    let dir = sys.private_dir(&sys.temp_dir(), "attributes")?;
    let index = dir.join("index");
    let env = [("GIT_INDEX_FILE", index.to_string_lossy())];
    let env = env.each_ref().map(|(name, value)| (*name, value.as_ref()));
    let said = match git(&["read-tree", rev], &env) {
        Ok(read) if read.ok() => asked(&|args| git(args, &env)),
        Ok(read) => Err(unread(&read)),
        Err(e) => Err(e),
    };
    let _ = sys.remove_private_dir(&dir);
    said
}

fn unread(o: &Output) -> anyhow::Error {
    anyhow::anyhow!(
        "Git does not report what {FILE} means there: {}",
        super::said(o)
    )
}

type Git<'g> = &'g dyn Fn(&[&str]) -> Result<Output>;

fn set_encodings(git: Git, how: &[&str]) -> Result<Vec<(String, String)>> {
    let files = [CONFIG_FILE, BASE_FILE];
    let args = [&["check-attr", "-z"], how, &[ENCODING, "--"], &files].concat();
    let said = git(&args)?;
    let text = said.stdout_str();
    let values: Vec<&str> = text.split('\0').skip(2).step_by(3).collect();
    if !said.ok() || values.len() != files.len() {
        bail!(unread(&said));
    }
    let plain = ["unspecified", "", "utf-8", "utf8"];
    let set = files.iter().zip(values);
    let set = set.filter(|(_, value)| !plain.contains(&value.to_lowercase().as_str()));
    Ok(set.map(|(f, v)| (f.to_string(), v.to_string())).collect())
}

pub(super) fn encoded(git: Git) -> Result<Vec<String>> {
    let set = set_encodings(git, &[])?;
    Ok(set.into_iter().map(|(file, _)| file).collect())
}

fn asked(git: Git) -> Result<Option<String>> {
    let set = set_encodings(git, &["--cached"])?;
    Ok(set.first().map(|(file, value)| {
        format!(
            "{FILE} sets {ENCODING} of {file} to {}, and heimr reads that file only as UTF-8",
            crate::ui::sanitize(value)
        )
    }))
}
