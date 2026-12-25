# Updating heimr

`heimr upgrade` updates heimr together with your packages. Whether it can do
that depends on how heimr was installed. `heimr doctor --interfaces` tells you.

| Installed with | `heimr upgrade` updates heimr |
|---|---|
| Homebrew | yes, like any other formula |
| `cargo install --locked heimr` | yes, from crates.io and without a signature check |
| `cargo install --git` | yes, once you trust the release key |
| the installer script | no; run the script again |
| an archive you unpacked | no; unpack the new one |
| `heimr fleet add` from another Mac | no; run `heimr fleet upgrade --ssh --yes` there |

## Homebrew and the installer script

Both use the programs of the GitHub release. They are built from a tag, and the
build starts only if that tag is signed with the release key in
`.github/release-signer.pub`.

## crates.io

crates.io stores no signatures from the authors of a crate. Cargo compares the
download with the checksum in the index of crates.io, which shows that the file
arrived unchanged but not who uploaded it. `heimr upgrade` treats a heimr from
there like every other crate and builds the newest version, even if you named a
release key.

If you want the signature checked, install heimr with `cargo install --git`
from its repository on GitHub instead. The new copy replaces the old one.

## Cargo with the repository

A copy from `cargo install --git` builds each new version on your Mac, and only
from a release signed with a key you trust. Name that key once:

```bash
heimr release trust ~/.ssh/heimr-release.pub
```

heimr keeps it next to its state and outside your repository. For every new
release it checks

- the signature,
- that the signed tag has the name it was fetched under, so that an old release
  can't come back under a new name, and
- that it continues the history of the installed release.

If the newest release fails a check, heimr tries up to four older ones that are
still newer than yours and tells you why it skipped the first. Without a trusted
key it leaves itself out and explains why.

Which releases it follows depends on how you installed it. Without options it
takes the newest release tag. With `--branch main` it follows the signed commits
of that branch, and with `--rev` it stays where it is. A copy built from a local
folder can't be updated.

Cargo builds without your Git configuration, so that no rule in it can lead the
build elsewhere. If Cargo needs a proxy or a login, put that into Cargo's own
configuration.

## Copied from another Mac

When you add a Mac with `heimr fleet add`, heimr can copy itself there, to
`~/.local/bin`. `heimr upgrade` on that Mac leaves the copy alone. Run
`heimr fleet upgrade --ssh --yes` from a Mac with a newer heimr and the same
kind of processor, and it is replaced.

## A minimum version for a config repository

When `heimr.toml` uses something new, an older heimr on another Mac wouldn't
understand it. The repository can name the oldest version it works with:

```toml
[heimr]
requires = "0.3.0"
```

An older heimr then stops at `apply`, `capture`, `prune`, `record` and
`headless` and says how to update. The agent reports it and changes nothing.
Everything else keeps working, `heimr upgrade` included.
