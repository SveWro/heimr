# Appearance and desktop

Dark mode, colors, icons, the menu bar, the desktop picture and the profiles of
Terminal each have a section of their own in `heimr.toml`. You can take over
what the Mac has or write the values yourself.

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

You can leave out lines you don't care about. Here `dark` was set to `true` and
`accent` to `"purple"`:

```console
$ heimr apply appearance
AREA        ENTRY              CHANGE
appearance  appearance accent  defaults write NSGlobalDomain AppleAccentColor -int 5 AppleAccentCol…
appearance  appearance dark    System Events: set dark mode to true AppleInterfaceStyle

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
leave `dark` out in that case.

## Desktop picture

Each Mac usually has its own picture, so `heimr capture wallpaper` writes it
into the section of this Mac. A picture of your own is copied into the
repository:

```toml
[machine.Laptop]
wallpaper = { source = "file", path = "files/wallpaper/harbor.jpg" }
```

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

Pictures over 5 MB stay out of the repository when you capture them, and heimr
notes only where they are. `wallpaper_max_repo_size` under `[settings]` changes
that limit.

heimr sets the picture on all screens, but only on the Spaces you can see. Turn
on "Show on all Spaces" in System Settings if every Space should have it. The
moving wallpapers of macOS have no file heimr could name. Choose any picture
once before you use heimr for this.

heimr keeps its copies in `~/Pictures/heimr` and moves an old one to the Trash
once no screen shows it.

## Menu bar

`[menubar]` covers the older extras, such as the one for Time Machine:

```toml
[menubar]
show_extras = ["TimeMachine"]
hide_extras = ["VPN"]
```

The names are those of the files in `/System/Library/CoreServices/Menu Extras`,
without `.menu`. Wi-Fi, sound and the other items of Control Center aren't part
of it. [`heimr record`](settings.md#find-the-key-behind-a-switch) finds the keys
for some of them, but not for their order.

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
are only there. Terminal reads its profiles when it starts, so quit it with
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
