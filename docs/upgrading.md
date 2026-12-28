# Updating heimr

`heimr upgrade` updates heimr together with your packages. Whether it can do
that depends on how heimr was installed. `heimr doctor --interfaces` tells you,
and `heimr upgrade heimr` stops with the reason if it can't.

| Installed with | `heimr upgrade` updates heimr |
|---|---|
| Homebrew | yes, like any other formula, unless packages are off on this Mac |
| `cargo install --locked heimr` | yes, from crates.io and without a signature check |
| `cargo install --git` | yes, once you trust the release key |
| the installer script | no; run the script again |
| an archive you unpacked | no; unpack the new one |
| `heimr fleet add` from another Mac | no; the Mac that added it does that, see [below](#copied-from-another-mac) |

## Homebrew and the installer script

Both use the programs of the GitHub release. They are built from a tag, and the
build starts only if that tag is signed with the release key in
`.github/release-signer.pub`.

With `packages = false` under `[manage]`, heimr leaves Homebrew alone, its own
formula included. Update it with `brew update` and `brew upgrade heimr`.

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

`heimr release trust --list` shows the keys, and `--remove` with a fingerprint,
a name or a `.pub` file takes one off the list. `heimr release trust` replaces
the whole list, so to trust a second key, name both in one call, as in
`heimr release trust ~/keys/laptop.pub ~/keys/build.pub`. heimr names the keys
that are no longer on it. Without any key left, `heimr upgrade` leaves heimr
itself out.

heimr keeps the list next to its state and outside your repository. For every new
release it checks the signature, that the signed tag has the name it was
fetched under, so that an old release can't come back under a new name, and that
it continues the history of the installed release.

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
`~/.local/bin`. `heimr upgrade` on that Mac leaves the copy alone. A Mac with a
newer heimr and the same kind of processor replaces it with this command:

```bash
heimr fleet upgrade --ssh --machines Studio --yes
```

It upgrades all outdated packages on Studio along with heimr. Without `--machines`
it does that on every other Mac.

## A minimum version for a config repository

When `heimr.toml` uses something new, an older heimr on another Mac wouldn't
understand it. The repository can name the oldest version it works with:

```toml
[heimr]
requires = "0.4.0"
```

An older heimr then stops at `apply`, `undo`, `capture`, `prune`, `record`,
`headless`, `sudo`, `files refresh`, `services start`, `services stop`,
`services restart` and `services remove --stop` and says how to update. The
agent reports it and changes nothing.
Everything else keeps working, `heimr upgrade` included.

heimr writes this line itself in a few cases. `heimr projects update-base` does it
for [`base.toml`](projects.md#share-settings-between-projects), and
`heimr files add` for a [reference](dotfiles.md#files-with-a-secret-in-them) and,
like `heimr capture`, for a login file whose password is only a variable. So do
`heimr set`, `capture` and `record` for a [date or binary
data](settings.md#dates-and-binary-data), and `heimr reset --host` and `record` for
a [reset per computer](settings.md#settings-per-computer). For `[services]`,
`[default_apps]` and `[system]` it doesn't. An older heimr doesn't know these
sections and applies nothing, so update the other Macs before you add one.

## From 0.3 to 0.4.0

Update heimr on every Mac before you use anything new in the repository.

heimr 0.4.0 recognizes a token in `heimr.toml` by its form, whatever its key is
called. If one is in there already, `heimr check`, `heimr commit` and `heimr apply`
stop and name the line, and the agent changes nothing until it is gone. Take the
token out and make a new one where it came from, because the old one stays in the
history of the repository. If the line holds no secret, end it with
`# heimr: not a secret`. In a text over several lines the comment goes after the
closing quotes and covers this one text. heimr 0.3 reads it only inside the text and
still stops there, so update every Mac before you move the comment, or set
`requires = "0.4.0"`.

The files under `[defaults_whole]` and the Terminal profile in the repository are
searched for private keys and tokens too, also inside binary data. No comment marks
a false alarm there. Take the secret out of the Terminal profile, or take the domain
out of `[defaults_whole]` and its file out of the repository.

A login file whose password is only a variable, such as `_authToken=${NPM_TOKEN}` in
`~/.npmrc`, needs 0.4.0 on every Mac. heimr 0.3 takes the variable for a token and
applies nothing while such a file is in the repository.

heimr 0.4.0 notes the deploy key of every Mac you add with `heimr fleet add`. Don't
go back to 0.3.2 on the controlling Mac, because it drops these notes as soon as it
writes `fleet.json`, and `heimr fleet remove` then leaves the keys on your Git host.

heimr 0.4.0 notices when the computer name of a Mac changes, once it ran there under
the old name. If the name changed before that, the Mac that controls it doesn't see
the new one. Run `heimr status` on the renamed Mac to get the [commands that settle
it](machines.md#settle-a-new-computer-name). An agent installed by 0.3 also keeps the
old name for itself until you run `heimr agent install` there once more or settle the
new name on that Mac, and until then the controlling Mac doesn't see the change.

heimr 0.3 writes the whole line of its last command into the lock file next to its
state, with every value in it. The next command of 0.4.0 that changes something,
such as `heimr docs`, leaves only its name there.
