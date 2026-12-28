# Development

```bash
cargo build --release
cargo test --locked
```

`cargo test` runs against a fake system and changes nothing on the Mac.
[CONTRIBUTING.md](../CONTRIBUTING.md) describes what a pull request needs.

`heimr doctor --interfaces` checks that the tools heimr drives still answer
the way it expects. For Homebrew, it looks at the fields of
`brew info --json=v2`, the index, the options of `brew bundle`, `upgrade` and
`update`, and whether Homebrew asks for the sudo password through `SUDO_ASKPASS`
and keeps the rights heimr holds. For the App Store, it looks at
`mas outdated --json`.

The same command reads cargo's install records. It says how this heimr was
installed, whether `heimr upgrade` can update it and, for a cargo install from a
Git repository, whether a key is trusted to sign its releases. The agent runs
all of these checks once a day and reports any that fail.

`tests/upstream.rs` holds them as contract tests against the real Homebrew,
together with a test that runs the progress parser on the output of a real
Homebrew install. These tests only run as
`HEIMR_UPSTREAM=1 cargo test --test upstream -- --ignored`. The weekly
`.github/workflows/upstream.yml` runs them that way on a fresh macOS runner after
`brew update`, and a change in Homebrew shows up there before it reaches a Mac.

`tests/third_party.rs` asks `cargo metadata` which crates end up in the heimr
program on both Mac targets and checks that `THIRD-PARTY-NOTICES` holds
exactly their MIT license texts. A crate whose license offers no MIT option
fails the test. After `cargo update`,
`HEIMR_WRITE_NOTICES=1 cargo test --test third_party` regenerates the file.

`tests/command_reference.rs` compares `docs/commands.md` with the help pages
of the program and fails when they differ. After a change to a command, a flag
or its help text,
`HEIMR_WRITE_COMMANDS=1 cargo test --test command_reference` writes the page
again.

## Releasing

`scripts/release.sh X.Y.Z` checks that the tree is clean, that the tag `vX.Y.Z`
does not exist yet and that `CHANGELOG.md` has something under `[Unreleased]`.
It runs fmt, clippy, the tests and, when dist is installed, `dist generate
--check`. Then it sets the version, dates the changelog section, commits
`Cargo.toml`, `Cargo.lock` and `CHANGELOG.md` as "Release X.Y.Z" and tags
`vX.Y.Z`, signed with Git's SSH signing key (`gpg.format = ssh`,
`user.signingkey`). Without such a key it stops before it changes anything. If
signing the tag fails, run the script again with the same version; it then only
adds the tag. At the end it prints the command that pushes the commit and the
tag. Pushing the tag starts `.github/workflows/release.yml`, which `dist`
generated. It checks the tag's signature against `.github/release-signer.pub`,
builds both Mac binaries, publishes the GitHub release with the changelog
section as its notes, a shell installer, checksums and build attestations, and
pushes the formula to the tap. When the repository variable `CRATES_IO` is
`true`, it also uploads the crate.

The upload uses Trusted Publishing: crates.io accepts the workflow
`release.yml` with the environment `release` and hands it a token that expires
after a short time, so no token is stored on GitHub. crates.io allows this only
for a crate that exists already, which is why the first version has to be
uploaded by hand. The crate holds `src` and the texts named under `include` in
`Cargo.toml`.

A fork puts the public half of its own release key into
`.github/release-signer.pub`. The token that may push to the tap,
`HOMEBREW_TAP_TOKEN`, belongs in a GitHub environment named `release` that only
tags `v*` may use, because a repository secret would be open to every workflow;
in the workflow, only the job that pushes the formula sees it. A tag ruleset
should let only you create, move or delete those tags. The workflow's actions
are pinned to commits, and it installs dist from crates.io with `--locked`. The
signature check, the `release` environment, the pinned actions, the locked
install and the upload to crates.io were added by hand to the workflow that dist
generated. `dist-workspace.toml` therefore sets `allow-dirty = ["ci"]`, which
makes `dist generate` leave the workflow alone. When a change to the dist
settings calls for a different workflow, edit `release.yml` to match.
