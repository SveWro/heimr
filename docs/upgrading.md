# Updating heimr

Installed with cargo from the repository, heimr follows its releases.
`heimr upgrade` looks for a newer release tag and builds it, and while the
repository has no release yet, it follows its default branch. Installed with
`--branch main`, it follows every commit of that branch, and with `--rev` it
stays where it is. `heimr doctor --interfaces` says which of these applies. A
heimr built from a local folder, such as an unpacked source archive, cannot
follow anything and says so.

For a cargo install, heimr builds a new version of itself only from a tag or
commit signed with a key this Mac trusts. This command sets that key:

```bash
heimr release trust ~/.ssh/heimr-release.pub
```

heimr keeps the list of trusted keys next to the state file, outside any
repository. `heimr upgrade` then fetches the new release tag into a folder of
its own and checks three things there: the signature; that the signed tag
carries the name it was fetched under, so an older release cannot come back
under a newer name; and that it descends from the installed release. cargo then
builds exactly that copy without your Git configuration, so no Git rule can
send it elsewhere. Any proxy and credentials that cargo needs to fetch
crates.io or a mirror through Git therefore have to be in cargo's own
configuration. When heimr follows a branch, it takes only a signed commit that
descends from the installed one. Without a trusted key, or when a check fails,
`heimr upgrade` leaves heimr itself out and explains why. The answer to
another Mac that asked for the upgrade gives the same reason, and
`heimr doctor --interfaces` names the missing key. If the newest release fails
a check, heimr tries the next older release that is still newer than the
installed one, up to five in all, takes the first that passes and reports why
the newest one was skipped. heimr is not published on crates.io, so a crate
called heimr on that registry does not come from this repository.
`heimr upgrade` never looks there for heimr and leaves a copy installed from
crates.io alone.

A Homebrew install and a copy from the installer script both come from the
GitHub release that `.github/workflows/release.yml` builds from each tag. The
workflow first checks that the tag is signed by the key in
`.github/release-signer.pub` and builds nothing from a tag that is not.
`heimr upgrade` updates a Homebrew install like any other formula. It cannot
update a copy from the installer script or a binary unpacked by hand from a
release archive, so install a newer release the same way again.

When another Mac has no heimr yet, `heimr fleet add` can copy its own
program to `~/.local/bin` there. `heimr upgrade` on that Mac leaves the copy
alone. `heimr fleet upgrade --ssh --yes`, run from a Mac with the same kind
of processor and a newer heimr, replaces the copy with that newer heimr
before it runs `heimr upgrade` there.

## A minimum version for a config repository

A config repository can ask for a minimum version:

```toml
[heimr]
requires = "0.2.0"
```

An older heimr then stops at `apply`, `capture`, `prune`, `record` and
`headless`, says which version is needed and how to update, and the agent
reports it instead of acting. Everything else keeps working, `upgrade`
included, so the older heimr can still update itself. Raise `requires` when
`heimr.toml` starts using a setting or section that earlier versions do not
understand.
