# Appearance and desktop

Dark mode, colors, icons, the menu bar, the desktop picture and the profiles of
Terminal each have a section of their own in `heimr.toml`. You can take over
what the Mac has or write the values yourself. A line you added by hand is `new`,
and `heimr apply` takes it
[when you name it](everyday.md#edit-heimrtoml-by-hand).

## Dark mode and colors

```bash
heimr capture appearance
```

On a Mac nobody has changed yet, that gives you:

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

You can leave out lines you don't care about. To write one of them, name the
area in place of a domain:

```bash
heimr set appearance dark true
```

heimr refuses a value the key doesn't take and lists the ones it does.
`heimr unset appearance dark` takes the line out again and leaves the Mac as it
is. `--to` picks the [layer](layers.md) for both.

Here `dark` was set to `true` and `accent` to `"purple"`:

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

Dark mode goes through a part of macOS called System Events. The first time,
macOS asks whether your terminal may control it:

![A macOS window saying that Terminal wants access to control System Events, with the buttons Don't Allow and Allow](images/system-events.png)

Without that permission heimr writes the value anyway, and dark mode starts with
the next login. The page in System Settings afterwards:

![The Appearance page of System Settings in dark mode with the color purple](images/appearance-dark.png)

[heimr.toml](config.md#appearance-and-desktop) lists the values for each key.
With `auto_switch = true`, macOS changes between light and dark by itself, so
leave `dark` out in that case. If only the [base](projects.md) sets `dark`,
heimr leaves it out for you.

## Desktop picture

Each Mac usually has its own picture. `heimr capture wallpaper --to here` writes
it into the section of this Mac. A picture of your own is copied into the repository:

```toml
[machine.Laptop]
wallpaper = { source = "file", path = "files/wallpaper/harbor.jpg" }
```

You can also name the picture yourself. The first word after `wallpaper` is one of
the four sources in [heimr.toml](config.md#appearance-and-desktop):

```bash
heimr set wallpaper file ~/Pictures/harbor.jpg --to here
heimr set wallpaper system "Solid Colors/Teal.png" --to here
```

The first one copies the picture into the repository. `heimr apply wallpaper
--all` then shows it, and `heimr unset wallpaper` takes the line out. The copy in
the repository stays.

macOS may ask whether your terminal may control System Events, because that is
how heimr reads the picture. With the `wallpaper` formula from Homebrew
installed, heimr uses that tool instead, and `--yes` works as well.

Without `--to here`, a new picture goes into the shared part and applies to every
Mac. If two Macs capture pictures with the same file name there, the later one
replaces the earlier one in the repository. A fixed target for all captures is
`wallpaper = "machine"` under [`[capture]`](layers.md#a-standing-answer).

A picture that comes with macOS is only named:

```toml
[machine.Laptop]
wallpaper = { source = "system", path = "/System/Library/Desktop Pictures/Solid Colors/Teal.png" }
```

A large picture is better fetched from the web. heimr downloads it and checks
that it is the file you meant. `shasum -a 256 picture.jpg` prints the checksum:

```toml
[machine.Laptop]
wallpaper = { source = "url", url = "https://example.com/picture.jpg", sha256 = "9977…" }
```

`heimr set wallpaper url <address> --sha256 <sum>` writes that line. The address
has to start with `https://` and end in the name of a picture, such as
`harbor.jpg`. What follows a `?` doesn't count. heimr stops a download at 500
MB.

Pictures over 5 MB stay out of the repository when you capture them, and heimr
notes only where they are. `wallpaper_max_repo_size` under `[settings]` changes
that limit.

heimr sets the picture on all screens, but only on the Spaces you can see. Turn
on "Show on all Spaces" in System Settings if every Space should have it. The
moving wallpapers of macOS have no file heimr could name. Choose any picture
once before you use heimr for this.

heimr keeps its copies in `~/Pictures/heimr`. It moves an old one to the Trash
at a later change of the picture, once no screen shows it and
[`heimr undo`](undo.md) no longer needs it.

## Menu bar

`[menubar]` covers the older extras, such as the one for Time Machine:

```toml
[menubar]
show_extras = ["TimeMachine"]
hide_extras = ["VPN"]
```

`heimr set menubar TimeMachine show` writes the first line, and `hide` in place of
`show` moves the name to the other list. The names are those of the files in
`/System/Library/CoreServices/Menu Extras`, without `.menu`. Wi-Fi, sound and the
other items of Control Center aren't part of it. [`heimr record`](settings.md#find-the-key-behind-a-switch) finds the keys
for some of them.

heimr can't set the order of the items. On macOS 27 a part of the system called
MenuBarAgent keeps it in a folder that other programs can't open. The keys named
`NSStatusItem Preferred Position` that you may find in preferences come from
older versions of macOS and cover only a few of the items, so `heimr record`
leaves them out. To move an item yourself, hold Cmd and drag it.

## Terminal profiles

```bash
heimr capture terminal
```

heimr lists the profiles of Apple's Terminal and the settings for new windows.
The ones you choose go into a plist file in the repository:

```toml
[terminal]
plist = "files/defaults/com.apple.Terminal.plist"
```

When you pick another default profile later, `status` shows it:

```console
$ heimr status terminal
AREA      ENTRY                             STATUS   DETAIL
terminal  Terminal Default Window Settings  capture  mac "Pro", repo "Clear Dark"
```

On another Mac, `heimr apply terminal` adds the profiles and keeps those that
are only there. Terminal reads its profiles when it starts. Quit it with
Cmd+Q afterwards. A profile can contain a command that runs in every new window,
and heimr shows that command before you apply.

Other terminals keep their settings in files or preferences. Use
[dotfiles](dotfiles.md) or [settings](settings.md) for them.

## Hide an area

If you don't want heimr to mention an area, switch it off:

```toml
[manage]
appearance = false
terminal = false
```

`heimr set manage terminal false` writes such a line.
