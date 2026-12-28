# The Dock

heimr keeps the Dock as two lists, the apps on the left and the folders on the
right. You can arrange it with the mouse as before and let heimr take the
result over, or edit the lists and let heimr rebuild the Dock.

## Take over the Dock you have

```console
$ heimr capture dock
> on   dock  Dock, left (apps)      shared  on this Mac but not in the repo
  on   dock  Dock, right (folders)  shared  on this Mac but not in the repo
```

Press Return, and both sides are in `heimr.toml`. On a new Mac the left side
starts like this:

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

The long path belongs to Safari, which macOS keeps outside the normal
Applications folder. You can shorten the lists, reorder them or delete a whole
side. heimr leaves a side alone when the file doesn't list it.

## Change it with the mouse

Drag an icon where you want it, or out of the Dock. macOS saves the new order
only after a few seconds. Wait a moment before you run `status`:

```console
$ heimr status dock
AREA  ENTRY              STATUS   DETAIL
dock  Dock, left (apps)  capture  mac 14 entries, repo 15 entries; first difference at 13: repo /Sy…

1 of 2 entries in sync; 1 to capture.
  ("heimr capture dock" takes this Mac's side where the Mac changed)
```

Here the icon of Games was dragged out. `heimr diff dock` lists both sides
position by position when you want to see what moved, and `heimr capture dock`
takes the change over.

## Change it from the command line

Each command edits the list in the repository, and the Dock itself changes with
`heimr apply dock`:

```bash
heimr dock remove Notes
heimr dock add /System/Applications/Utilities/Terminal.app --after Safari
heimr dock spacer --small --after Terminal
heimr apply dock
```

`heimr dock move Mail --before Notes` changes the order. `--after`, `--first` and
`--last` work as well, and an entry always stays on its side.

The name of an app is enough once it is in the list. Without `--after` or
`--before`, a new entry goes to the end. This is the Dock afterwards, with the
gap behind Terminal:

![A Dock with Terminal behind Safari, a small gap after it and the Downloads folder on the right](images/dock-spacer.png)

`heimr dock list` shows both sides position by position, the repository next to
this Mac.

`heimr dock spacer` without `--small` makes a gap as wide as an icon. In
`heimr.toml` the gaps are the entries `spacer`, `spacer:small` and `spacer:flex`.

## Put folders on the right

```bash
heimr dock add ~/Documents --right
heimr apply dock
```

Paths in your home folder are written with `~` and fit every Mac. heimr
doesn't record whether a folder opens as a fan, a grid or a list. A folder that
is in the Dock already keeps that setting when heimr rebuilds it.

## Add an app that isn't installed yet

List the app and its place in the Dock together, here on a Mac without
Rectangle:

```console
$ heimr add rectangle
✓ Added Homebrew app rectangle to shared in heimr.toml.

$ heimr dock add /Applications/Rectangle.app --after Mail
/Applications/Rectangle.app does not exist on this Mac; the entry is skipped
  here until it does

✓ Added /Applications/Rectangle.app at position 7 of the left side in shared.

$ heimr plan --all
AREA      ENTRY                   CHANGE
packages  Homebrew app rectangle  install from Homebrew
/Applications/Rectangle.app goes into the Dock as soon as it is installed

1 change to apply.
```

`heimr apply --all` then installs the app and puts it into the Dock in the same
run.

On a Mac that never gets the app, the entry is skipped. It also stays in the
shared list when you capture the Dock there.

## Use a different Dock on one Mac

`--to here` gives this Mac a list of its own:

```console
$ heimr dock remove "iPhone Mirroring" --to here
✓ Removed iPhone Mirroring from the Dock list in machine:Studio.
```

heimr copies the whole left side into `[machine.Studio.dock]` and removes the
app there. From then on this side no longer follows the shared list, so an app
you add for all Macs has to be added here as well. The right side still comes
from the shared list. To go back to it on both sides, delete the section from
`heimr.toml` and run `heimr apply dock`.

## Size, position and hiding

The size of the Dock, its position and how it behaves are preferences of
`com.apple.dock`. They have a section of their own in `heimr.toml`:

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

You don't have to type them in.
[`heimr record`](getting-started.md#record-a-setting) finds the key when you
change the setting. If you do type one in, name it once, as in
`heimr apply defaults com.apple.dock/autohide`, because a new line
[waits for you](everyday.md#edit-heimrtoml-by-hand).
`heimr reset com.apple.dock tilesize` goes back to the factory setting where the
key is set now, which is every Mac for a shared size and only this one if it has
a size of its own. heimr restarts the Dock after such a change, and it
disappears for a moment.

## What heimr leaves out

The Finder, the Trash and the section for recent apps aren't part of the lists.
A web link on the right side shows up as `other:url-tile`. heimr keeps it where
it is but can't create it on another Mac. Add it there by hand.

`heimr dock --help` lists all commands, and [Commands](commands.md#heimr-dock)
has their options.
