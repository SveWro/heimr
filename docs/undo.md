# Undo an apply

Before heimr writes to your Mac, it notes what was there. `heimr undo` puts the
earlier values back:

```console
$ heimr undo
AREA      ENTRY                    NOW                 BACK TO
files     ~/.zshrc                 11 bytes, mode 644  24 bytes, mode 644
defaults  com.apple.dock tilesize  48                  33
from the run of 2026-12-24 09:12, started by: terminal

~ Undo 2 changes? y yes, p pick, n no (no) y
```

It takes back the newest run that still has something to take back. Run it again
to go back one run further. If heimr skips a newer run, because it only installed
packages for example, it says so. With an area or a name, only that part goes
back, and the rest of the run stays recorded:

```bash
heimr undo dock
heimr undo files .zshrc
```

A name is what the table shows under `ENTRY`, or one word of it.

Without a terminal, heimr changes nothing unless you add `--yes`. On a Mac that
[only controls others](projects.md#keep-your-own-mac-out-of-it), only
`heimr undo --list` works.

If an undo was interrupted, run it again and heimr finishes it. When this Mac
already has every earlier value of that run, `heimr undo --yes` says so and
stops there. The next call goes on with the run before it. The same happens
after you put the values back by hand.

Runs of the agent and runs another Mac asked for are recorded as well.
`heimr undo --list` shows all of them, with the time, who started them and how
many changes they made. A run marked `cut off` was stopped before it finished.
You can undo what it had written by then.

## What happens afterwards

The repository keeps its value, so `heimr status` shows the entry as `capture`:
this Mac has something else now. The agent and a plain `heimr apply` leave it
alone. Then decide which side you want to keep. `heimr capture` records the
value your Mac has again, and `heimr apply` with the name of the entry writes
the one from the repository. If the copy of a file in the repository is not
committed yet, run `heimr commit` before `heimr capture`, because heimr does not
replace a copy that Git doesn't have.

If the repository has changed the entry since that run, `heimr status` shows a
`conflict` instead. It also waits until you
[settle it](everyday.md#settle-a-conflict). This also holds after several
undos in a row. A setting that has moved to another section since may show up as
`new` and waits as well. Once this Mac and the repository have the same value
again, heimr applies later changes to it as usual.

## What heimr leaves alone

heimr only undoes an entry that still has exactly what that run wrote. If you or
an app changed it since, it stays, and heimr names it with the reason. In the
Dock, heimr compares the entries and their order. An entry that is still there
keeps the view you chose for it since.

An area that `[manage]` has [switched off](config.md#leave-an-area-out) since that run stays as it
is too, and heimr names its entries. They remain in the record, so after
`heimr set manage services true`, for example, `heimr undo` takes them back.

If `apply` put a file in place of a link, `heimr undo` makes the link again. The
file it leads to was never changed.

If neither the repository nor its last commit has a dotfile the way that run
wrote it, `heimr undo` keeps that version in the Trash and says so.

Some things don't come back:

- Touch ID for sudo and the settings of a Mac without a display need
  administrator rights. `heimr sudo off` takes back the first,
  `heimr headless off` the second.
- [System values](system.md) come back only in a terminal, because they need
  your password. The computer name stays, since heimr finds the section of this
  Mac by it. So does a value a configuration profile sets by now, and one this
  Mac didn't have before the run.
- Files that look like they hold a secret, files with
  [references](dotfiles.md#files-with-a-secret-in-them), and files over 1 MB.
  heimr keeps no copy of them and says so during `heimr apply`. If there was no
  such file before the run, `heimr undo` removes the one heimr wrote.
- App settings that contained a value heimr had filled in for a reference.
- Whatever goes beyond about 3 MB of earlier contents in one run. `heimr apply`
  names those entries too.
- A desktop picture whose file is gone, or different pictures on several
  displays or spaces. heimr's own copies stay while a recorded run needs them.
- A Terminal profile that Terminal uses by now as one of its window settings.
- A Terminal setting that named a profile you deleted since. Terminal keeps the
  profile it uses now.
- A Dock entry whose app is no longer on this Mac. The others return.
- A [default app](default-apps.md) for something that no app opened before the run,
  or whose earlier app is no longer installed.
- A menu bar item that this version of macOS no longer has.
- Upgrades of packages.
- What `heimr services start`, `stop` and `restart` did.

[Services](services.md) that the run started are stopped, and they no longer start
at login. If macOS refuses to keep an agent from starting then, heimr says so and
returns exit code 1. For the browser and kinds of files macOS asks at the screen again.
Without a terminal, and over SSH, heimr leaves those and takes back the rest. A
folder that heimr created for a dotfile stays, and a menu bar item may return in
another place.

## Packages

Packages a run installed stay unless you ask for them, by name or with
`--packages`:

```bash
heimr undo --packages
```

heimr offers those that run installed and that nothing else needs, Cargo crates
and taps included. It removes them the way [`heimr prune`](packages.md) does. A
Rust toolchain stays, and heimr names the command that removes it. An app that
is open stays, from Homebrew or from the App Store, and the other packages go.
The formula of your [login shell](system.md#login-shell) stays as well, unless
the same `undo` gives you back the shell you had before.
A tool listed with a version, as in `typescript@5.8`, goes only if it wasn't there
before the run. An earlier version of it doesn't come back.
If you removed a package yourself and installed it again, heimr still offers it,
unless `heimr undo` found it missing in between. Settings and data of an app are
not taken back. Dependencies stay until Homebrew cleans them up.

## On another Mac

`heimr fleet undo Studio` takes back the last run on Studio from here, within what
[remote control](fleet.md#take-an-apply-back) allows there.

## Where the record is kept

The record lies in a folder next to heimr's state file, under
`~/Library/Application Support/heimr`, and only your user can read it. It holds
earlier contents of your dotfiles and settings. heimr keeps the newest ten runs,
or fewer when they take up more than 32 MB. You can delete the folder at any
time. The runs in it can then no longer be undone.

If heimr can't write the record, it says so and applies anyway.

`heimr undo` also works while `heimr.toml` doesn't load, and on a Mac whose
section was removed or renamed. Only packages have to wait until the file loads
and has a section for this Mac. If the file loads and
[requires a newer heimr](upgrading.md#a-minimum-version-for-a-config-repository),
`undo` stops until you have updated.
