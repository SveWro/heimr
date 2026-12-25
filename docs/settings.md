# Settings

Almost everything you set in System Settings ends up as a key in a preference
file. You pick the keys you care about, and heimr keeps them in `heimr.toml` and
writes them on every Mac.

## Find the key behind a switch

`heimr record` watches while you change something. Here the path bar of the
Finder was switched on during the recording:

```console
$ heimr record --domain com.apple.finder
#  DOMAIN            KEY          OLD     NEW   TYPE
1  com.apple.finder  ShowPathbar  —    →  true  bool

~ Track which? 1-1, all or none (none) 1
✓ Tracked 1 key in shared (all Macs).
```

Without `--domain`, heimr watches all preferences, which helps when you don't
know where a setting belongs. [Getting
started](getting-started.md#record-a-setting) shows that with System Settings
open.

In `heimr.toml` the key then looks like this:

```toml
[defaults."com.apple.finder"]
ShowPathbar = true
```

The part in quotes is the domain, usually the name macOS uses for the app. Keys
that apply everywhere are in `NSGlobalDomain`.

## Set a key you know

This makes the Finder show the extensions of all file names:

```console
$ heimr set NSGlobalDomain AppleShowAllExtensions true --type bool
the Mac does not have the key yet

✓ Set NSGlobalDomain AppleShowAllExtensions = true (bool) in shared.

$ heimr apply
AREA      ENTRY                                  CHANGE
defaults  NSGlobalDomain AppleShowAllExtensions  defaults write NSGlobalDomain AppleShowAllExtensio…

heimr apply restarts Finder, SystemUIServer and Control Center when it runs in
  a terminal, so that these values take effect

~ Apply 1 change? y yes, n no (no) y
```

`set` changes only the repository. heimr uses the type the Mac already has for
the key, and `--type` names it when the Mac has none: `bool`, `int`, `float` or
`string`. Some programs only read a value with the right type.

With `--to here`, the value applies to this Mac alone.

## After a change on the Mac

When someone changes a managed setting, `status` shows it:

```console
$ heimr status defaults
AREA      ENTRY                         STATUS   DETAIL
defaults  com.apple.finder ShowPathbar  capture  mac false, repo true

2 of 3 entries in sync; 1 to capture.
```

Keep the change or put the old value back:

```bash
heimr capture defaults com.apple.finder/ShowPathbar
heimr apply defaults com.apple.finder/ShowPathbar
```

## Go back to the factory setting

Two commands end the management of a key, and they differ in what happens to the
value:

| Command | In the repository | On the Mac |
|---|---|---|
| `heimr unset com.apple.finder ShowStatusBar` | the key is gone | the value stays |
| `heimr reset com.apple.finder ShowStatusBar` | the key must be absent | `heimr apply` deletes it, and the factory setting applies |

A reset is a line of its own:

```toml
[defaults_reset]
"com.apple.finder" = ["ShowStatusBar"]
```

## Apps that keep settings in memory

Some apps read their settings only when they start and write them back when they
quit. A value written in between is lost. The keys of such an app belong in an
`[apps]` section:

```toml
[apps.Stats]
domain = "eu.exelban.Stats"
process = "Stats"
launch = true
```

Then set its keys with `--app`:

```console
$ heimr set Stats CPU_state true --app Stats --type bool
$ heimr apply apps
AREA  ENTRY            CHANGE
apps  Stats CPU_state  defaults write eu.exelban.Stats CPU_state -bool true, then restart Stats
```

heimr writes the values and restarts the app right away, so that it reads them.
With `launch = true` it also starts the app when it wasn't running. Terminals
are never restarted.

`defaults domains` in a terminal lists the domains of all apps.

## Take over a whole domain

The keyboard shortcuts of macOS are one large nested value, so picking single
keys is hard. heimr can keep such a domain as a file. Add a line for it and
capture it:

```toml
[defaults_whole]
"com.apple.symbolichotkeys" = "files/defaults/com.apple.symbolichotkeys.plist"
```

```bash
heimr capture defaults com.apple.symbolichotkeys
```

From then on every change to the domain shows up in `status`, also one a program
made for itself. Use this only for domains that hold nothing but settings.

## Settings per computer

macOS keeps a few settings separately for each computer, such as some of the
trackpad. `defaults` reads them with `-currentHost`, and heimr with `--host`:

```bash
heimr set NSGlobalDomain com.apple.trackpad.scrollBehavior 2 --host --type int
```

They are in `[defaults_host."NSGlobalDomain"]`.

## Lists and tables

`heimr set` writes single values only. For a key that holds a list or a table,
add an empty one by hand and let heimr fill it in:

```toml
[defaults."com.example.editor"]
recentColors = []
```

```bash
heimr capture defaults com.example.editor/recentColors
```

Dates and binary data can't be stored this way. A whole domain can contain them.

## When a change takes effect

heimr restarts the Dock, the Finder or the menu bar when one of their settings
changes, but only when you run it in a terminal. Other apps often notice a new
value the next time they open. A few settings need a new login.

System Settings also has switches that aren't preferences, such as those for the
network, users or Privacy & Security. heimr doesn't change these.

The size and behavior of the Dock are described under [The
Dock](dock.md#size-position-and-hiding), and dark mode and colors under
[Appearance and desktop](appearance.md).
