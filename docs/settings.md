# Settings

macOS and its apps keep most settings as keys in preference files. heimr manages
the keys you put into `heimr.toml` and writes them on every Mac.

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

Without `--domain`, heimr
[watches all preferences](getting-started.md#record-a-setting), which helps when
you don't know where a setting belongs. `--wait 30` takes the second look after
30 seconds instead of waiting for Return. `--no-prompt` only lists the changes,
and `--to here` writes them for this Mac only.

In `heimr.toml` the key then looks like this:

```toml
[defaults."com.apple.finder"]
ShowPathbar = true
```

The path bar is the line at the bottom of a Finder window:

![A Finder window whose bottom line shows the path from Macintosh HD to the folder Website](images/finder-path-bar.png)

The part in quotes is the domain, usually the name macOS uses for the app. Keys
that apply everywhere are in `NSGlobalDomain`.

## Set a key you know

This makes the Finder show the extensions of all file names:

```console
$ heimr set NSGlobalDomain AppleShowAllExtensions true --type bool
the Mac does not have the key yet

✓ Set NSGlobalDomain AppleShowAllExtensions = true (bool) in shared.
  ("heimr apply" writes it to this Mac)

$ heimr apply
AREA      ENTRY                                  CHANGE
defaults  NSGlobalDomain AppleShowAllExtensions  defaults write NSGlobalDomain AppleShowAllExtensio…

heimr apply restarts Finder, SystemUIServer and Control Center, so that these
  values take effect

~ Apply 1 change? y yes, n no (no) y
```

`set` changes only the repository. heimr uses the type the Mac already has for
the key. When the Mac has none, it uses the type of the value in `heimr.toml`.
`--type` names another one: `bool`, `int`, `float`, `string`, [`date` or
`data`](#dates-and-binary-data), [`list` or `dict`](#lists-and-tables). Some
programs only read a value with the right type.

With `--to here`, the value applies to this Mac alone.

## After a change on the Mac

When someone changes a managed setting, `status` shows it:

```console
$ heimr status defaults
AREA      ENTRY                         STATUS   DETAIL
defaults  com.apple.finder ShowPathbar  capture  mac false, repo true

2 of 3 entries in sync; 1 to capture.
  ("heimr capture defaults" takes this Mac's side where the Mac changed)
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

A key can't have both a reset and a value under `[apps.<name>.values]`. `reset`
takes the value out of the layer it writes to, and when another layer holds one
it changes nothing and names the `heimr unset` command for it.

The same goes for the keys behind [`[appearance]`](appearance.md#dark-mode-and-colors).
If another layer sets the color or the scroll bars, `reset` names the
`heimr set appearance` command that stores the factory setting instead.

## Apps that keep settings in memory

Some apps read their settings only when they start and write them back when they
quit. A value written in between is lost. The keys of such an app belong in an
`[apps]` section, and `--app` puts them there:

```bash
heimr set Stats CPU_state true --app Stats --type bool
```

The first time, this also creates the section. heimr looks for the app in
`/Applications`, `~/Applications` and `/System/Applications`, reads its identifier
and takes it as the domain:

```toml
[apps.Stats]
domain = "eu.exelban.Stats"

[apps.Stats.values]
CPU_state = true
```

If the app runs under another name, heimr adds a line `process` with it. When two
apps have the same name, heimr asks which one you mean, and without a terminal it
stops and names both. `--domain` gives the domain yourself, for an app that isn't
installed here or one that keeps its settings somewhere else. Add `launch = true`
by hand if heimr should also start the app when it isn't running.

```console
$ heimr apply apps
AREA  ENTRY            CHANGE
apps  Stats CPU_state  defaults write eu.exelban.Stats CPU_state -bool true, then restart Stats
```

heimr writes the values and restarts the app right away, so that it reads them.
Some apps save their old values when they quit. Between the end and the new
start heimr therefore writes the values once more, also those of earlier runs
that were still in place. With `launch = true`, heimr finds the app to start by
the name of the process or by the domain, which for most apps is also the
identifier of the app. Terminals are never restarted.

A reset in the domain of such an app restarts it as well. An app that is still
running after ten seconds isn't opened again, and heimr tells you so.

With `--no-quit`, and when the [agent](agent.md) applies the change, the app
keeps running. If it saves its old values when you quit it yourself,
`heimr status` shows them as changed on this Mac, and `heimr apply --all` writes
yours again.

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
`heimr check` and `heimr commit` stop when the file holds a private key or a
token heimr recognizes. Then take the domain out of `[defaults_whole]` and keep
the settings you need under `[defaults]`.

`heimr apply` imports the file and then deletes the keys that are on this Mac
and not in the file. `heimr plan` names them, and so does `apply` before it asks.
When the file is empty, `apply` changes nothing in the domain.

A Mac that has no settings in the domain leaves the file alone when you capture.
`--to here` or `--to shared` records that the domain is empty. If the file isn't
in the repository yet either, heimr doesn't write one. An app has to run once
before its domain has any settings.

Single keys of such a domain can't be tracked beside the file. `heimr set`,
`heimr reset` and `heimr record` refuse them.

## Settings per computer

macOS keeps a few settings separately for each computer, such as some of the
trackpad. `defaults` reads them with `-currentHost`, and heimr with `--host`:

```bash
heimr set NSGlobalDomain com.apple.trackpad.scrollBehavior 2 --host --type int
```

They are in `[defaults_host."NSGlobalDomain"]`. `heimr unset` and `heimr reset`
take `--host` as well. Such a reset goes to `[defaults_host_reset]`, which heimr
knows since 0.4.0, so the command also raises
[`requires`](config.md#sections-for-the-whole-repository) in `heimr.toml`.

When `heimr status`, `capture` or `apply` should take only such a key, put `host:`
before its name:

```bash
heimr capture defaults host:NSGlobalDomain/com.apple.trackpad.scrollBehavior
```

## Lists and tables

A list or a table is given as JSON, in single quotes so that the shell leaves it
alone:

```bash
heimr set com.example.editor recentColors '["red", "blue"]' --type list
heimr set com.example.editor window '{"width": 800, "zoom": 1.5}' --type dict
```

heimr writes them as TOML. The new value replaces the whole list or table, and
comments stay beside the entries that stay. `1` is a whole number and `1.0` a
decimal one. JSON has no dates and no binary data, so inside the value they are
written as `{"date": "2026-12-24T08:30:00Z"}` and `{"base64": "AP8Q"}`. heimr
refuses `null` and numbers above 9223372036854775807, because `heimr.toml` can't
hold them. When the Mac already has a list or a table for the key, you can leave
out `--type`.

To take over what the Mac has, add an empty one by hand and let heimr fill it
in:

```toml
[defaults."com.example.editor"]
recentColors = []
```

```bash
heimr capture defaults com.example.editor/recentColors
```

For the value of an app, the empty line goes under `[apps.<name>.values]`, and
`heimr capture apps <name>/<key>` fills it in.

## Dates and binary data

A date has a time and ends in `Z`, which stands for UTC. Binary data is a small
table with the bytes in Base64:

```toml
[defaults."com.example.editor"]
trialStart = 2026-12-24T08:30:00Z
accentColor = { base64 = "AP8Q" }
```

Both work in `[defaults]`, `[defaults_host]` and the values of an app, also
inside lists and tables. `heimr capture` writes them in this form, and
`heimr set` takes them with a type:

```bash
heimr set com.example.editor trialStart 2026-12-24T08:30:00Z --type date
heimr set com.example.editor accentColor AP8Q --type data
```

A date with an offset, such as `2026-12-24T09:30:00+01:00`, is the same moment
and works too. `heimr check` refuses a date without a time, a time without a time
zone, fractions of a second and a leap second such as `23:59:60`, because a Mac
would have to guess or round them.

Tables show binary data by its size. Up to eight bytes appear as digits, as in
`<3 bytes 00ff10>`. Anything longer gets the start of its checksum, so that two
values of the same length can be told apart.

One value can hold up to 64 KiB of binary data. A larger one belongs in a
[whole domain](#take-over-a-whole-domain). The same goes for whole numbers above
9223372036854775807 and for a table whose only key is `base64` and holds a text,
since heimr would read that as binary data.

A lot of the binary data in preferences isn't a setting. Apps keep bookmarks of
opened folders there, places of windows and caches. `heimr record` leaves out
what looks like one of these, binary data over 4 KiB and a date within an hour of
now, which is usually the time of the last run.

heimr can read dates and binary data since version 0.4.0. An older one stops at a
date and writes binary data to the Mac as a table. That is why `heimr set`,
`heimr capture` and `heimr record` also name the version in the repository when
they store one of these values:

```toml
[heimr]
requires = "0.4.0"
```

An older heimr then applies nothing until it is updated. Add these lines
yourself if you write such a value into `heimr.toml` by hand.

## When a change takes effect

`heimr apply` restarts the Dock, the Finder or the menu bar when one of their
settings changes. The background agent restarts only the Dock, also for a
request from another Mac. Other apps often notice a new value the next time they
open. A few settings need a new login.

System Settings also has switches that aren't preferences, such as those for the
network, users or Privacy & Security. heimr doesn't change these.

The size and behavior of the Dock are described under [The
Dock](dock.md#size-position-and-hiding), and dark mode and colors under
[Appearance and desktop](appearance.md).

## Login items

`heimr login-items` shows which apps open at login and which programs macOS lets
run in the background, with the developer and whether each is switched on:

```console
$ heimr login-items
NAME        DEVELOPER    RUNS        STATE  IDENTIFIER
Harbor      Harbor Labs  at login    on     com.example.harbor
HarborMenu  Harbor Labs  background  off    com.example.harbor.menu
```

macOS gives this list only to an administrator, so heimr asks for your password
or Touch ID first. In a script or in the background agent nobody can answer, and
heimr stops with exit code 2. `--json` prints the list for a script that you
start in a terminal.

heimr only shows login items, and nothing about them goes into `heimr.toml`.
Switch them on or off in System Settings under General, Login Items & Extensions.
The list comes from `sfltool`, a tool of macOS whose output Apple doesn't
document. When heimr doesn't recognize it, it says so and shows nothing.

Every program chooses its own name, and `sfltool` prints it as it is. heimr
refuses a list in which a name breaks the usual order of the lines, but a name
made with care can still hide an entry or show a wrong developer. If an entry
looks odd, compare it with System Settings.
