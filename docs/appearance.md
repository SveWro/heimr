# Appearance and desktop

Dark mode, colors, icons, the menu bar, the desktop picture and the profiles
of Terminal each have a separate section in `heimr.toml`. The values can be
recorded from the Mac or entered by hand. A line that was entered by hand is
`new`, and `heimr apply` includes it [if it is
named](everyday.md#edit-heimrtoml-by-hand).

## Dark mode and colors

```bash
heimr capture appearance
```

On a Mac with unchanged settings, this command yields the following section:

```toml
[appearance]
dark = false
auto_switch = false
accent = "multicolor"
highlight = "default"
icon_theme = "default"
icon_tint = "default"
scrollbars = "default"
```

Lines that are not relevant can be omitted. A single value is written with
`set`, where the name of the area takes the place of the domain:

```bash
heimr set appearance dark true
```

heimr refuses a value that the key does not accept and lists the accepted
ones. `heimr unset appearance dark` removes the line and leaves the Mac
unchanged. For both commands the [layer](layers.md) is selected with `--to`.

In the following example `dark` was set to `true` and `accent` to `"purple"`:

```console
$ heimr apply appearance
AREA        ENTRY              CHANGE
appearance  appearance accent  defaults write NSGlobalDomain AppleAccentColor -int 5
appearance  appearance dark    System Events: set dark mode to true AppleInterfaceStyle

heimr apply restarts Finder, SystemUIServer and Control Center, so that these
  values take effect

~ Apply 2 changes? y yes, p pick, n no (no) y
Apps opened from now on use the new appearance; log out and back in to apply
  it to every app.

✓ Applied 2 of 2.
```

Dark mode is switched through System Events, a component of macOS. On first
use, macOS asks whether the terminal may control it:

![A macOS window saying that Terminal wants access to control System Events, with the buttons Don't Allow and Allow](images/system-events.png)

Without this permission heimr writes the value nevertheless, and dark mode
takes effect at the next login. The following picture shows the page in System
Settings afterwards:

![The Appearance page of System Settings in dark mode with the color purple](images/appearance-dark.png)

The values of each key are listed in
[heimr.toml](config.md#appearance-and-desktop). With `auto_switch = true`,
macOS changes between light and dark automatically, and `dark` should
therefore be omitted. If only the [base](projects.md) sets `dark`, heimr omits
it automatically.

## Desktop picture

In most cases each Mac has a different picture, and `heimr capture wallpaper
--to here` writes it to the section of this Mac. A picture that does not come
with macOS is copied into the repository:

```toml
[machine.Laptop]
wallpaper = { source = "file", path = "files/wallpaper/harbor.jpg" }
```

The picture can also be given explicitly. The first word after `wallpaper` is
one of the four sources described in
[heimr.toml](config.md#appearance-and-desktop):

```bash
heimr set wallpaper file ~/Pictures/harbor.jpg --to here
heimr set wallpaper system "Solid Colors/Teal.png" --to here
```

The first command copies the picture into the repository. It is then displayed
by `heimr apply wallpaper --all`. `heimr unset wallpaper` removes the line,
while the copy in the repository is kept.

macOS may ask whether the terminal may control System Events, because heimr
reads the current picture through it. If the `wallpaper` formula from Homebrew
is installed, heimr uses this tool instead, and `--yes` is supported as well.

Without `--to here`, a new picture is written to the shared part and applies
to every Mac. If two Macs capture pictures with the same file name there, the
later one replaces the earlier one in the repository. A fixed target for all
captures is set with `wallpaper = "machine"` under
[`[capture]`](layers.md#a-standing-answer).

For a picture that comes with macOS, only the path is stored:

```toml
[machine.Laptop]
wallpaper = { source = "system", path = "/System/Library/Desktop Pictures/Solid Colors/Teal.png" }
```

A large picture should be downloaded from a web server. heimr verifies the
downloaded file by its checksum, which is printed by `shasum -a 256
picture.jpg`:

```toml
[machine.Laptop]
wallpaper = { source = "url", url = "https://example.com/picture.jpg", sha256 = "9977…" }
```

`heimr set wallpaper url <address> --sha256 <sum>` writes this line. The
address has to start with `https://` and end in the name of a picture, such as
`harbor.jpg`, where the part after a `?` is ignored. A download is stopped at
500 MB.

Pictures larger than 5 MB are not copied into the repository by `capture`, and
only their location is stored. This limit is changed with
`wallpaper_max_repo_size` under `[settings]`.

heimr sets the picture on all displays, but only on the visible Spaces. If it
should appear on every Space, "Show on all Spaces" has to be turned on in
System Settings. The moving wallpapers of macOS are not stored as a file that
heimr could refer to. If one of them is active, another picture has to be
selected once before heimr can set the desktop picture.

The copies made by heimr are stored in `~/Pictures/heimr`. An old copy is
moved to the Trash at a later change of the picture, once no display shows it
and [`heimr undo`](undo.md) no longer requires it.

## Menu bar

`[menubar]` covers the older menu extras, such as the one for Time Machine:

```toml
[menubar]
show_extras = ["TimeMachine"]
hide_extras = ["VPN"]
```

`heimr set menubar TimeMachine show` writes the first line, and with `hide`
instead of `show` the name is moved to the other list. The names are those of
the files in `/System/Library/CoreServices/Menu Extras`, without `.menu`.
Wi-Fi, sound and the other items of Control Center are not included. For some
of them the keys can be determined with [`heimr
record`](settings.md#find-the-key-behind-a-switch).

heimr cannot set the order of the items. On macOS 27 this order is stored by a
system component called MenuBarAgent in a folder that other programs cannot
open. The keys named `NSStatusItem Preferred Position`, which may still be
present in the preferences, originate from older versions of macOS and cover
only a few of the items. `heimr record` therefore omits them. To move an item
by hand, hold Cmd and drag it.

## Terminal profiles

```bash
heimr capture terminal
```

heimr lists the profiles of the Terminal app of Apple and the settings for new
windows. The selected ones are stored in a plist file in the repository:

```toml
[terminal]
plist = "files/defaults/com.apple.Terminal.plist"
```

If another default profile is selected later, `status` reports it:

```console
$ heimr status terminal
AREA      ENTRY                             STATUS   DETAIL
terminal  Terminal Default Window Settings  capture  mac "Pro", repo "Clear Dark"
```

On another Mac, `heimr apply terminal` adds the profiles and keeps those that
exist only there. Since Terminal reads its profiles when it starts, it has to
be quit with Cmd+Q afterwards. A profile can contain a command that is run in
every new window, and heimr shows this command before the profile is applied.

Other terminals store their settings in files or in preferences. The files can
be managed as [dotfiles](dotfiles.md) and the preferences as
[settings](settings.md).

## Hide an area

An area that should not be reported by heimr is switched off:

```toml
[manage]
appearance = false
terminal = false
```

`heimr set manage terminal false` writes such a line.
