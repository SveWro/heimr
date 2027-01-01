# Undo an apply

Before heimr writes to the Mac, it records the values that will be replaced.
`heimr undo` restores these earlier values:

```console
$ heimr undo
AREA      ENTRY                    NOW                 BACK TO
files     ~/.zshrc                 11 bytes, mode 644  24 bytes, mode 644
defaults  com.apple.dock tilesize  48                  33
from the run of 2026-12-24 09:12, started by: terminal

~ Undo 2 changes? y yes, p pick, n no (no) y
```

The command reverts the newest run that still contains a change to revert. If
it is called again, it reverts the run before that one. If a newer run is
skipped, for example because it only installed packages, this is reported. If
an area or a name is given, only the corresponding part is reverted, and the
rest of the run remains recorded:

```bash
heimr undo dock
heimr undo files .zshrc
```

A name is the text shown under `ENTRY` in the table, or one word of it.

Without a terminal, nothing is changed unless `--yes` is given. On a Mac that
[only controls others](projects.md#exclude-the-controlling-mac), only `heimr
undo --list` is available.

An interrupted undo is completed by running the command again. If this Mac
already has every earlier value of the run, `heimr undo --yes` reports this
and stops, and the next call continues with the run before it. The same
applies if the values were restored by hand.

Runs of the agent and runs requested by another Mac are recorded as well.
`heimr undo --list` lists all runs with their time, their origin and the
number of changes. A run marked `cut off` was stopped before it was complete.
The changes it had made up to that point can be reverted.

## What happens afterwards

`heimr undo` does not change the repository. `heimr status` therefore shows the
entry as `capture`, since this Mac now has a different value, and neither the
agent nor `heimr apply` without arguments changes it. The user then has to
decide which value to keep. `heimr capture` records the restored value, and
`heimr apply` with the name of the entry writes the value from the repository
again. If the copy of a file in the repository has not been committed yet,
`heimr commit` has to be run before `heimr capture`, because heimr does not
replace a copy that is unknown to Git.

If the repository has changed the entry since that run, `heimr status` shows a
`conflict` instead, which has to be [resolved](everyday.md#settle-a-conflict).
This also holds after several consecutive undos. A setting that has been moved
to another section in the meantime may be shown as `new`, and is not applied
automatically either. Once this Mac and the repository have the same value
again, later changes are applied as usual.

## What heimr leaves alone

An entry is reverted only if it still has exactly the value that the run
wrote. If it was changed afterwards by the user or by an app, it is left
unchanged and listed with the reason. For the Dock, the entries and their
order are compared. An entry that is still present keeps the view that was
chosen for it in the meantime.

An area that `[manage]` has [switched off](config.md#leave-an-area-out) since
the run is not reverted either, and its entries are listed. They remain in the
record. Therefore `heimr undo` can revert them later, for example after `heimr
set manage services true`.

If `apply` replaced a link with a file, `heimr undo` restores the link. The
file to which it leads was not changed by the run.

If the version of a dotfile that the run wrote is found neither in the
repository nor in its last commit, `heimr undo` moves this version to the
Trash and reports it.

`heimr undo` does not revert the following changes, or only under the
conditions given:

- Touch ID for sudo and the settings of a Mac without a display, since they
  require administrator rights. `heimr sudo off` and `heimr headless off`
  revert them.
- [System values](system.md) are restored only in a terminal, because the
  password is required. The computer name is not restored, since heimr uses it
  to find the section of this Mac. The same holds for a value that is now set
  by a configuration profile, and for a value that did not exist on this Mac
  before the run.
- Files that appear to contain a secret, files with
  [references](dotfiles.md#files-with-a-secret-in-them), and files larger than
  1 MB. heimr keeps no copy of them and reports this during `heimr apply`. If
  the file did not exist before the run, `heimr undo` removes the one that
  heimr wrote.
- App settings with a value that heimr had inserted for a reference.
- Earlier contents beyond about 3 MB in one run. The entries concerned are also
  listed by `heimr apply`.
- A desktop picture whose file no longer exists, or different pictures on
  several displays or spaces. The copies made by heimr are kept as long as a
  recorded run requires them.
- A Terminal profile that Terminal now uses as one of its window settings.
- A Terminal setting that referred to a profile which has since been deleted.
  Terminal keeps the profile that it uses now.
- A Dock entry whose app is no longer present on this Mac. The other entries
  are restored.
- A [default app](default-apps.md) for a kind that no app opened before the
  run, or whose earlier app is no longer installed.
- A menu bar item that does not exist in this version of macOS.
- Upgrades of packages.
- The effect of `heimr services start`, `stop` and `restart`.

[Services](services.md) that were started by the run are stopped and no longer
start at login. If macOS refuses to disable the start of an agent at login,
heimr reports this and returns exit code 1. For the browser and for kinds of
files, macOS asks for confirmation on the screen again. Without a terminal, and
over SSH, these entries are therefore omitted while the others are reverted. A
folder that heimr created for a dotfile is kept, and a menu bar item may return
in a different position.

## Packages

Packages that were installed by a run are kept unless their removal is
requested, either by name or with `--packages`:

```bash
heimr undo --packages
```

heimr offers the packages that the run installed and that nothing else
requires, including Cargo crates and taps, and removes them in the same way as
[`heimr prune`](packages.md). A Rust toolchain is kept, and the command that
removes it is shown. An app from Homebrew or from the App Store that is
currently open is kept as well, while the other packages are removed.

The formula of the [login shell](system.md#login-shell) is kept unless the
same `undo` restores the previous shell. A tool listed with a version, as in
`typescript@5.8`, is removed only if it was not present before the run. An
earlier version of it is not restored. A package that was removed and
installed again by the user is still offered, unless `heimr undo` found it
missing in between. The settings and data of an app are not reverted.
Dependencies remain until Homebrew removes them.

## On another Mac

`heimr fleet undo Studio` reverts the last run on Studio from another Mac,
within the limits that [remote control](fleet.md#take-an-apply-back) allows
there.

## Where the record is kept

The record is stored in a folder next to the state file of heimr, under
`~/Library/Application Support/heimr`, and can be read only by the user. It
contains earlier contents of dotfiles and settings. The newest ten runs are
kept, or fewer if they occupy more than 32 MB. The folder can be deleted at
any time, after which the runs it contained can no longer be reverted.

If the record cannot be written, heimr reports this and applies the changes
nevertheless.

`heimr undo` also works if `heimr.toml` cannot be loaded, and on a Mac whose
section was removed or renamed. Packages are an exception, since they require
a file that can be loaded and that has a section for this Mac. If the file can
be loaded and [requires a newer
heimr](upgrading.md#a-minimum-version-for-a-config-repository), `undo` stops
until heimr has been updated.
