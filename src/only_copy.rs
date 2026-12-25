use crate::areas::files::sha256;
use crate::copies::{self, Copy};
use crate::ctx::Ctx;
use crate::model::{EntryId, Val};
use crate::repo;
use crate::state::State;

fn blob(ctx: &Ctx, args: &[&str]) -> Option<String> {
    let folder = ctx.repo.to_string_lossy();
    let mut all = vec!["-C", &folder];
    all.extend(args);
    let out = ctx.sys.run("git", &all).ok().filter(|o| o.ok())?;
    let id = out.stdout_str().trim().to_string();
    (!id.is_empty()).then_some(id)
}

fn in_last_commit(ctx: &Ctx, file: &str) -> bool {
    let spec = format!("HEAD:./{file}");
    let kept = blob(ctx, &["rev-parse", "--verify", "--quiet", &spec]);
    kept.is_some() && kept == blob(ctx, &["hash-object", "--", file])
}

fn came_from_here(state: &State, rel: &str, held: &[u8]) -> bool {
    let hash = Val::Hash(sha256(held)).canon();
    let last = state.get(&EntryId::File(rel.to_string()).key());
    last.is_some_and(|last| last.starts_with(&hash))
}

pub fn only_there(ctx: &Ctx, state: &State, rel: &str, copy: &Copy) -> bool {
    let read = |path| ctx.sys.read(path).ok().flatten();
    let Some(held) = read(&copy.path) else {
        return false;
    };
    let file = format!("{}/{rel}", copies::layer_rel(ctx, &copy.layer));
    read(&ctx.home.join(rel)).as_ref() != Some(&held)
        && !came_from_here(state, rel, &held)
        && !in_last_commit(ctx, &file)
}

pub fn way_out(ctx: &Ctx) -> &'static str {
    if repo::is_git(ctx.sys, &ctx.repo) {
        "commit it with `heimr commit` or move it away"
    } else {
        "this folder is no Git repository, so move it away"
    }
}
