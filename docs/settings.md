# Settings

macOS and its apps store most settings as keys in preference files. heimr
manages the keys that are listed in `heimr.toml` and writes them on every Mac.

## Find the key behind a switch

`heimr record` determines which keys change when a setting is changed. In the
following example, the path bar of the Finder was switched on during the
recording:

```console
$ heimr record --domain com.apple.finder
#  DOMAIN            KEY          OLD     NEW   TYPE
1  com.apple.finder  ShowPathbar  —    →  true  bool

~ Track which? 1-1, all or none (none) 1
✓ Tracked 1 key in shared (all Macs).
```

Without `--domain`, heimr [observes all
preferences](getting-started.md#record-a-setting), which is useful if the
domain of a setting is not known. With `--wait 30` the preferences are read for
the second time after 30 seconds instead of after Return. `--no-prompt` only
lists the changes, and `--to here` writes them for this Mac only.

In `heimr.toml` the key is stored as follows:

```toml
[defaults."com.apple.finder"]
ShowPathbar = true
```

The path bar is the line at the bottom of a Finder window:

![A Finder window whose bottom line shows the path from Macintosh HD to the folder Website](images/finder-path-bar.png)

The part in quotation marks is the domain, which is usually the identifier
that macOS uses for the app. Keys that apply to all apps are stored in
`NSGlobalDomain`.

## Set a known key

The following command makes the Finder show the extensions of all file names:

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

`set` changes only the repository. heimr uses the type that the key already
has on the Mac or, if the key does not exist there, the type of the value in
`heimr.toml`. Another type is selected with `--type`, which accepts `bool`,
`int`, `float`, `string`, [`date` or `data`](#dates-and-binary-data), and
[`list` or `dict`](#lists-and-tables). The type is relevant because some
programs only read a value of the expected type.

With `--to here`, the value applies to this Mac alone.

## After a change on the Mac

If a managed setting is changed on the Mac, `status` reports it:

```console
$ heimr status defaults
AREA      ENTRY                         STATUS   DETAIL
defaults  com.apple.finder ShowPathbar  capture  mac false, repo true

2 of 3 entries in sync; 1 to capture.
  ("heimr capture defaults" takes this Mac's side where the Mac changed)
```

The change is either written to the repository or reverted:

```bash
heimr capture defaults com.apple.finder/ShowPathbar
heimr apply defaults com.apple.finder/ShowPathbar
```

## Go back to the factory setting

Two commands end the management of a key. They differ in their effect on the
value:

| Command | In the repository | On the Mac |
|---|---|---|
| `heimr unset com.apple.finder ShowStatusBar` | the key is removed | the value is kept |
| `heimr reset com.apple.finder ShowStatusBar` | the key is required to be absent | `heimr apply` deletes the key, and the factory setting applies |

A reset is stored as a separate line:

```toml
[defaults_reset]
"com.apple.finder" = ["ShowStatusBar"]
```

A key cannot have both a reset and a value under `[apps.<name>.values]`.
`reset` removes the value from the layer to which it writes. If another layer
contains a value, nothing is changed, and the `heimr unset` command for that
layer is shown.

The same restriction applies to the keys behind
[`[appearance]`](appearance.md#dark-mode-and-colors). If another layer sets
the color or the scroll bars, `reset` shows the `heimr set appearance` command
that stores the factory setting instead.

## Apps that keep settings in memory

Some apps read their settings only when they start and write them back when
they quit, so that a value written in the meantime is lost. The keys of such
an app are therefore stored in an `[apps]` section, which is selected with
`--app`:

```bash
heimr set Stats CPU_state true --app Stats --type bool
```

On first use, this command also creates the section. heimr searches for the
app in `/Applications`, `~/Applications` and `/System/Applications`, reads its
identifier and uses it as the domain:

```toml
[apps.Stats]
domain = "eu.exelban.Stats"

[apps.Stats.values]
CPU_state = true
```

If the process of the app has a different name, heimr adds a line `process`
with this name. If two apps have the same name, heimr asks which one is meant,
and without a terminal it stops and lists both. The domain can be given
explicitly with `--domain`, for example if the app is not installed on this
Mac or stores its settings elsewhere. If heimr should also start the app when
it is not running, `launch = true` has to be added by hand.

```console
$ heimr apply apps
AREA  ENTRY            CHANGE
apps  Stats CPU_state  defaults write eu.exelban.Stats CPU_state -bool true, then restart Stats
```

heimr writes the values and restarts the app immediately so that it reads them.
Since some apps save their old values when they quit, heimr writes the values
once more after the app has quit and before it is started again, including
those of earlier runs that were still in place. With `launch = true`, the app
to start is found by the name of the process or by the domain, which for most
apps is also the identifier. Terminals are never restarted.

A reset in the domain of such an app restarts it as well. An app that is still
running after ten seconds is not opened again, and heimr reports this.

With `--no-quit`, and when the [agent](agent.md) applies the change, the app
continues to run. If it saves its old values when it is quit later, `heimr
status` shows them as changed on this Mac, and `heimr apply --all` writes the
values of the repository again.

The domains of all apps are listed by running `defaults domains` in a
terminal.

## Take over a whole domain

The keyboard shortcuts of macOS are stored as one large nested value, so it is
not practical to manage its keys individually. heimr can manage such a domain
as a file. This requires a line for the domain, which has to be added by hand,
and a first `heimr capture`:

```toml
[defaults_whole]
"com.apple.symbolichotkeys" = "files/defaults/com.apple.symbolichotkeys.plist"
```

```bash
heimr capture defaults com.apple.symbolichotkeys
```

Afterwards every change to the domain is shown by `status`, including changes
that a program makes for its own purposes. This method is therefore suitable
only for domains that contain nothing but settings. `heimr check` and `heimr
commit` stop if the file contains a private key or a token that heimr
recognizes. In this case the domain has to be removed from `[defaults_whole]`,
and the required settings have to be listed individually under `[defaults]`.

`heimr apply` imports the file and then deletes the keys that exist on this
Mac but not in the file. These keys are listed by `heimr plan`, and by `apply`
before it asks for confirmation. If the file is empty, `apply` changes nothing
in the domain.

If a Mac has no settings in the domain, `capture` does not change the file,
unless the domain is recorded as empty with `--to here` or `--to shared`. If
the file does not exist in the repository either, none is written. The domain
of an app contains settings only after the app has been run once.

Single keys of such a domain cannot be managed in addition to the file, and
are refused by `heimr set`, `heimr reset` and `heimr record`.

## Settings per computer

macOS stores a few settings separately for each computer, for example some of
the trackpad settings. `defaults` reads and writes them with the option
`-currentHost`, and heimr with `--host`:

```bash
heimr set NSGlobalDomain com.apple.trackpad.scrollBehavior 2 --host --type int
```

These keys are stored in `[defaults_host."NSGlobalDomain"]`. `heimr unset` and
`heimr reset` accept `--host` as well. Such a reset is stored in
`[defaults_host_reset]`, which has been supported since heimr 0.4.0, and
therefore the command also raises
[`requires`](config.md#sections-for-the-whole-repository) in `heimr.toml`.

To restrict `heimr status`, `capture` or `apply` to such a key, its name is
prefixed with `host:`:

```bash
heimr capture defaults host:NSGlobalDomain/com.apple.trackpad.scrollBehavior
```

## Lists and tables

A list or a table is given as JSON. It has to be enclosed in single quotation
marks, so that the shell does not interpret it:

```bash
heimr set com.example.editor recentColors '["red", "blue"]' --type list
heimr set com.example.editor window '{"width": 800, "zoom": 1.5}' --type dict
```

heimr stores them as TOML. The new value replaces the whole list or table,
while the comments next to retained entries are kept. `1` is an integer and
`1.0` a floating-point number. Since JSON has neither dates nor binary data,
these are written as `{"date": "2026-12-24T08:30:00Z"}` and `{"base64":
"AP8Q"}`. `null` and numbers above 9223372036854775807 are refused, because
`heimr.toml` cannot represent them. If the Mac already has a list or a table
for the key, `--type` can be omitted.

To take over the existing value of the Mac, an empty one is added by hand,
which heimr then fills in:

```toml
[defaults."com.example.editor"]
recentColors = []
```

```bash
heimr capture defaults com.example.editor/recentColors
```

For the value of an app, the empty line belongs under `[apps.<name>.values]`,
and `heimr capture apps <name>/<key>` fills it in.

## Dates and binary data

A date contains a time and ends in `Z`, which denotes UTC. Binary data is
represented by a table with the bytes in Base64:

```toml
[defaults."com.example.editor"]
trialStart = 2026-12-24T08:30:00Z
accentColor = { base64 = "AP8Q" }
```

Both are supported in `[defaults]`, in `[defaults_host]` and in the values of
an app, including inside lists and tables. `heimr capture` writes them in this
form, and `heimr set` accepts them together with a type:

```bash
heimr set com.example.editor trialStart 2026-12-24T08:30:00Z --type date
heimr set com.example.editor accentColor AP8Q --type data
```

A date with an offset, such as `2026-12-24T09:30:00+01:00`, denotes the same
moment and is accepted as well. `heimr check` refuses a date without a time, a
time without a time zone, fractions of a second, and a leap second such as
`23:59:60`, because these values would have to be guessed or rounded.

In the output of heimr, binary data is represented by its size. Values of up to
eight bytes are also shown in hexadecimal digits, as in `<3 bytes 00ff10>`. For
longer values the beginning of the checksum is shown, so that two values of the
same length can be distinguished.

A single value can contain up to 64 KiB of binary data. A larger one has to be
stored in a [whole domain](#take-over-a-whole-domain). The same applies to
integers above 9223372036854775807, and to a table that has `base64` as its
only key and a text as its value, since heimr would interpret such a table as
binary data.

Much of the binary data in preferences is not a setting. Apps use it for
bookmarks of opened folders, positions of windows and caches. `heimr record`
therefore omits values that appear to be of this kind, binary data above 4
KiB, and dates within one hour of the present, which usually denote the time
of the last run.

Dates and binary data have been supported since heimr 0.4.0. An older version
stops at a date and writes binary data to the Mac as a table. For this reason
`heimr set`, `heimr capture` and `heimr record` also store the required
version in the repository when they write such a value:

```toml
[heimr]
requires = "0.4.0"
```

An older version then applies nothing until it has been updated. If such a
value is entered in `heimr.toml` by hand, these lines have to be added by hand
as well.

## When a change takes effect

`heimr apply` restarts the Dock, the Finder or the menu bar if one of their
settings has changed. The background agent restarts only the Dock, even when it
carries out a request from another Mac. Other apps often read a new value only
when they are next opened. A few settings require a new login.

System Settings also contains switches that are not preferences, such as those
for the network, for users, or under Privacy & Security. heimr does not change
them.

The size and the behavior of the Dock are described in [The
Dock](dock.md#size-position-and-hiding), and dark mode and colors in
[Appearance and desktop](appearance.md).

## Login items

`heimr login-items` lists the apps that open at login and the programs that
macOS allows to run in the background, together with the developer and the
state of each entry:

```console
$ heimr login-items
NAME        DEVELOPER    RUNS        STATE  IDENTIFIER
Harbor      Harbor Labs  at login    on     com.example.harbor
HarborMenu  Harbor Labs  background  off    com.example.harbor.menu
```

macOS provides this list only to an administrator, and heimr therefore asks
for the password or Touch ID first. In a script or in the background agent
this question cannot be answered, and heimr stops with exit code 2. `--json`
prints the list for a script that is started in a terminal.

Login items are only displayed, and nothing about them is stored in
`heimr.toml`. They are switched on or off in System Settings under General,
Login Items & Extensions. The list originates from `sfltool`, a tool of macOS
whose output format is not documented by Apple. If heimr does not recognize
the format, it reports this and shows no list.

Every program chooses its own name, which `sfltool` prints without
modification. heimr refuses a list in which a name breaks the usual order of
the lines. However, a carefully constructed name could still hide an entry or
show a wrong developer. An unusual entry should therefore be compared with
System Settings.
