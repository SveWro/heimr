# Updating heimr

`heimr upgrade` updates heimr together with the other packages. Whether this
is possible depends on how heimr was installed, which is shown by `heimr
doctor --interfaces`. If it is not possible, `heimr upgrade heimr` stops and
shows the reason.

| Installed with | Updated by `heimr upgrade` |
|---|---|
| Homebrew | yes, like any other formula, unless packages are switched off on this Mac |
| `cargo install --locked heimr` | yes, from crates.io and without a signature check |
| `cargo install --git` | yes, once the release key has been trusted |
| the installer script | no; the script has to be run again |
| an unpacked archive | no; the new archive has to be unpacked |
| `heimr fleet add` from another Mac | no; the update is made from that Mac, see [below](#copied-from-another-mac) |

## Homebrew and the installer script

Both use the programs of the GitHub release. These are built from a tag, and
the build starts only if this tag is signed with the release key in
`.github/release-signer.pub`.

With `packages = false` under `[manage]`, heimr does not change Homebrew,
including its own formula. In this case, heimr has to be updated with `brew
update` and `brew upgrade heimr`.

## crates.io

crates.io stores no signatures from the authors of a crate. Cargo compares the
download with the checksum in the index of crates.io. This shows that the file
was not modified in transit, but not who uploaded it. `heimr upgrade` treats a
heimr from there like every other crate and builds the newest version, even if
a release key has been configured.

If the signature should be verified, heimr has to be installed from its
repository on GitHub with `cargo install --git`. The new copy replaces the old
one.

## Cargo with the repository

For a copy installed with `cargo install --git`, each new version is compiled
on the Mac, and only from a release that is signed with a trusted key. This key
has to be specified once:

```bash
heimr release trust ~/.ssh/heimr-release.pub
```

`heimr release trust --list` shows the keys, and `--remove` with a
fingerprint, a name or a `.pub` file removes one of them. Since `heimr release
trust` replaces the whole list, two keys have to be given in one call, as in
`heimr release trust ~/keys/laptop.pub ~/keys/build.pub`. Keys that are no
longer on the list are reported. If no key remains, `heimr upgrade` omits
heimr itself.

The list is stored next to the state of heimr and outside the repository. For
every new release, heimr verifies the signature and checks that the release
continues the history of the installed one. It also checks that the name in
the signed tag is equal to the name under which the tag was fetched, so that
an old release cannot be offered under a new name.

If the newest release fails a check, heimr tries up to four older ones that
are still newer than the installed version, and reports why the first was
skipped. Without a trusted key, heimr omits itself and shows the reason.

The releases that are considered depend on the options of the installation.
Without options, the newest release tag is used. With `--branch main` heimr
follows the signed commits of this branch, and with `--rev` the version is
fixed. A copy that was built from a local folder cannot be updated.

Cargo builds without the Git configuration of the user, so that no rule in it
can redirect the build to another source. If Cargo requires a proxy or a
login, it has to be set in the configuration of Cargo itself.

## Copied from another Mac

When a Mac is added with `heimr fleet add`, heimr can copy itself to
`~/.local/bin` on that Mac. This copy is not updated by `heimr upgrade` there.
The following command replaces it. It is run on a Mac with a newer version of
heimr and the same type of processor:

```bash
heimr fleet upgrade --ssh --machines Studio --yes
```

The command upgrades all outdated packages on Studio together with heimr.
Without `--machines`, the command is applied to every other Mac.

## A minimum version for a config repository

If `heimr.toml` uses a new function, an older version of heimr on another Mac
cannot interpret it. The repository can therefore specify the oldest version
with which it can be used:

```toml
[heimr]
requires = "0.4.0"
```

An older heimr then stops at `apply`, `undo`, `capture`, `prune`, `record`,
`headless`, `sudo`, `files refresh`, `services start`, `services stop`,
`services restart` and `services remove --stop` and shows how it is updated.
The agent reports this and changes nothing. All other commands remain
available, including `heimr upgrade`.

In some cases heimr writes this line automatically. `heimr projects
update-base` writes it for
[`base.toml`](projects.md#share-settings-between-projects), and `heimr files
add` for a [reference](dotfiles.md#files-with-a-secret-in-them). `heimr files
add` and `heimr capture` also write it for a login file whose password is only
a variable. `heimr set`, `capture` and `record` write it for a [date or binary
data](settings.md#dates-and-binary-data), and `heimr reset --host` and `record`
write it for a [reset per computer](settings.md#settings-per-computer). For
`[services]`, `[default_apps]` and `[system]` it is not written. Since an older
version does not support these sections and applies nothing, the other Macs
should be updated before such a section is added.

## From 0.3 to 0.4.0

heimr should be updated on every Mac before new functions are used in the
repository.

heimr 0.4.0 recognizes a token in `heimr.toml` by its form, regardless of the
name of its key. If the file already contains one, `heimr check`, `heimr
commit` and `heimr apply` stop and show the line, and the agent changes
nothing until it has been removed. The token should then be removed and
replaced by a new one at its source, because the old one remains in the
history of the repository.

If the line contains no secret, `# heimr: not a secret` is added at its end.
For a text over several lines the comment is placed after the closing
quotation marks and covers only this text. heimr 0.3 recognizes it only inside
the text and still stops there. Therefore every Mac should be updated before
the comment is moved, or `requires = "0.4.0"` should be set.

The files under `[defaults_whole]` and the Terminal profile in the repository
are also searched for private keys and tokens, including inside binary data. A
false positive cannot be marked there. Either the secret has to be removed
from the Terminal profile, or the domain has to be removed from
`[defaults_whole]` and its file from the repository.

A login file whose password is only a variable, such as
`_authToken=${NPM_TOKEN}` in `~/.npmrc`, requires 0.4.0 on every Mac. heimr
0.3 interprets the variable as a token and applies nothing while such a file
is in the repository.

heimr 0.4.0 records the deploy key of every Mac that is added with `heimr fleet
add`. heimr on the controlling Mac should not be downgraded to 0.3.2, because
this version discards these records as soon as it writes `fleet.json`, and
`heimr fleet remove` then leaves the keys at the Git host.

heimr 0.4.0 detects a change of the computer name of a Mac, provided that it
has been run there under the old name. If the name had already been changed
when heimr 0.4.0 first ran there, the controlling Mac does not learn the new
one. In this case `heimr status` on the renamed Mac shows the [commands that
settle it](machines.md#settle-a-new-computer-name). An agent that was installed
by 0.3 also keeps the old name until `heimr agent install` is run there once
more or the new name is settled on that Mac. Until then the controlling Mac
does not detect the change.

heimr 0.3 writes the complete line of its last command to the lock file next
to its state, including every value in it. The next command of 0.4.0 that
changes something, such as `heimr docs`, replaces this line with the name of
the command.
