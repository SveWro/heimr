use crate::system::{Output, System};
use anyhow::Result;
use std::path::{Path, PathBuf};

const LOOKS: u32 = 5;

pub(crate) fn fetching(
    sys: &dyn System,
    repo: &Path,
    fetch: impl FnOnce() -> Result<Output>,
) -> Result<Output> {
    let store = super::git_file(sys, repo, "objects");
    let before = store.as_deref().map(|store| unfinished(sys, store));
    let fetched = fetch();
    if let (Some(store), Some(before), false) =
        (&store, before, fetched.as_ref().is_ok_and(Output::ok))
    {
        let mut left = unfinished(sys, store);
        left.retain(|file| !before.contains(file));
        if !left.is_empty() && alone(sys, &[repo, store], &left) {
            left.iter().for_each(|file| {
                let _ = sys.remove(file);
            });
        }
    }
    fetched
}

fn unfinished(sys: &dyn System, store: &Path) -> Vec<PathBuf> {
    [store.to_path_buf(), store.join("pack")]
        .iter()
        .flat_map(|dir| sys.list_dir(dir).unwrap_or_default())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default();
            name.to_string_lossy().starts_with("tmp_") && !sys.is_dir(path)
        })
        .collect()
}

fn alone(sys: &dyn System, places: &[&Path], files: &[PathBuf]) -> bool {
    let mut places: Vec<PathBuf> = places.iter().map(|place| sys.resolve(place)).collect();
    places.extend(places[1].parent().map(Path::to_path_buf));
    let shown: Vec<_> = files.iter().map(|file| file.to_string_lossy()).collect();
    let mut args = vec!["-w", "-n", "-P", "-Fn", "-c", "git", "--"];
    args.extend(shown.iter().map(AsRef::as_ref));
    for look in 0..LOOKS {
        if look > 0 {
            sys.pause(1000);
        }
        let Ok(open) = sys.run_timeout("/usr/sbin/lsof", &args, 30) else {
            return false;
        };
        if !(0..=1).contains(&open.code) || !open.stderr.trim().is_empty() {
            return false;
        }
        let used = open.stdout_str().lines().any(|line| {
            let path = line.strip_prefix('n').map(Path::new);
            path.is_some_and(|path| places.iter().any(|place| path.starts_with(place)))
        });
        if !used {
            return true;
        }
    }
    false
}
