# The Dock

heimr represents the Dock as two lists, one for the apps on the left and one
for the folders on the right. The Dock can be arranged with the mouse, and the
result is then recorded with `heimr capture dock`. Alternatively the lists are
edited, and heimr rebuilds the Dock accordingly.

## Take over an existing Dock

```console
$ heimr capture dock
> on   dock  Dock, left (apps)      shared  on this Mac but not in the repo
  on   dock  Dock, right (folders)  shared  on this Mac but not in the repo
```

After the selection has been confirmed with Return, both sides are stored in
`heimr.toml`. On a new Mac the left side begins as follows:

```toml
[dock]
left = [
  "/System/Applications/Apps.app",
  "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
  "/System/Applications/Messages.app",
  "/System/Applications/Mail.app",
]
right = ["~/Downloads"]
```

The long path belongs to Safari, which macOS stores outside the usual
Applications folder. The entries can be reordered or deleted, and a whole side
can be removed. heimr does not change a side that the file does not list.

## Change it with the mouse

An icon is moved or removed by dragging it. Since macOS saves the new order
only after a few seconds, `status` should be run after a short delay:

```console
$ heimr status dock
AREA  ENTRY              STATUS   DETAIL
dock  Dock, left (apps)  capture  mac 14 entries, repo 15 entries; first difference at 13: repo /Sy…

1 of 2 entries in sync; 1 to capture.
  ("heimr capture dock" takes this Mac's side where the Mac changed)
```

In this example the icon of Games was removed. `heimr diff dock` lists both
sides position by position, and `heimr capture dock` records the change.

## Change it from the command line

Each of the following commands edits the list in the repository. The Dock
itself is changed by `heimr apply dock`:

```bash
heimr dock remove Notes
heimr dock add /System/Applications/Utilities/Terminal.app --after Safari
heimr dock spacer --small --after Terminal
heimr apply dock
```

`heimr dock move Mail --before Notes` changes the order. `--after`, `--first`
and `--last` are supported as well. An entry always remains on its side.

An app that is already in the list can be given by its name alone. Without
`--after` or `--before`, a new entry is added at the end. The following
picture shows the resulting Dock, with the gap behind Terminal:

![A Dock with Terminal behind Safari, a small gap after it and the Downloads folder on the right](images/dock-spacer.png)

`heimr dock list` shows both sides position by position and compares the
repository with this Mac.

`heimr dock spacer` without `--small` creates a gap of the width of an icon.
In `heimr.toml` the gaps are represented by the entries `spacer`,
`spacer:small` and `spacer:flex`.

## Put folders on the right

```bash
heimr dock add ~/Documents --right
heimr apply dock
```

Paths in the home folder are written with `~` and are therefore valid on every
Mac. heimr does not record whether a folder opens as a fan, a grid or a list.
However, a folder that is already in the Dock keeps this setting when the Dock
is rebuilt.

## Add an app that is not installed yet

An app and its position in the Dock can be listed at the same time, as in the
following example on a Mac without Rectangle:

```console
$ heimr add rectangle
✓ Added Homebrew app rectangle to shared in heimr.toml.

$ heimr dock add /Applications/Rectangle.app --after Mail
/Applications/Rectangle.app does not exist on this Mac; the entry is skipped
  here until it does

✓ Added /Applications/Rectangle.app at position 7 of the left side in shared.

$ heimr plan --all AREA      ENTRY                   CHANGE packages  Homebrew
app rectangle  install from Homebrew /Applications/Rectangle.app is added to
the Dock as soon as it is installed

1 change to apply.
```

`heimr apply --all` then installs the app and adds it to the Dock in the same
run.

On a Mac on which the app is not installed, the entry is skipped. It also
remains in the shared list when the Dock is captured there.

## Use a different Dock on one Mac

With `--to here`, this Mac receives a separate list:

```console
$ heimr dock remove "iPhone Mirroring" --to here
✓ Removed iPhone Mirroring from the Dock list in machine:Studio.
```

heimr copies the whole left side to `[machine.Studio.dock]` and removes the app
there. Afterwards this side no longer follows the shared list, and an app that
is added for all Macs has to be added here as well. The right side is still
taken from the shared list. To return to the shared list on both sides, delete
the section from `heimr.toml` and run `heimr apply dock`.

## Size, position and hiding

The size of the Dock, its position and its behavior are preferences of
`com.apple.dock` and have a separate section in `heimr.toml`:

```toml
[defaults."com.apple.dock"]
tilesize = 48.0
autohide = true
orientation = "left"
show-recents = false
```

| Key | Meaning |
|---|---|
| `tilesize` | size of the icons |
| `magnification`, `largesize` | whether icons grow under the pointer, and to what size |
| `autohide` | hide the Dock until the pointer reaches the edge |
| `orientation` | `left`, `bottom` or `right` |
| `show-recents` | the section with suggested and recent apps |
| `minimize-to-application` | minimize windows into the icon of their app |
| `mineffect` | `genie` or `scale` |

These keys do not have to be entered by hand, since [`heimr
record`](getting-started.md#record-a-setting) determines the key when the
setting is changed. A key that is entered by hand has to be named once, as in
`heimr apply defaults com.apple.dock/autohide`, because a new line [is not
applied automatically](everyday.md#edit-heimrtoml-by-hand).

`heimr reset com.apple.dock tilesize` restores the factory setting in the
layer that currently sets the key. For a shared size this affects every Mac,
and for a size set by this Mac only this one. heimr restarts the Dock after
such a change, during which the Dock disappears for a moment.

## What heimr leaves out

The Finder, the Trash and the section for recent apps are not part of the
lists. A web link on the right side is shown as `other:url-tile`. heimr keeps
its position but cannot create it on another Mac, where it has to be added by
hand.

All commands are listed by `heimr dock --help`, and their options are
described under [Commands](commands.md#heimr-dock).
