# heimr.toml

Everything heimr knows about your Macs is in one file, `heimr.toml`, at the top
of your repository. [Example configurations](examples.md) has small files to
start from, and [examples/heimr.toml](../examples/heimr.toml) uses every section
once.

You can edit the file by hand. heimr keeps your comments and the order of the
entries, and `heimr check` finds unknown keys, wrong values and missing files.

## Layers

A section without a prefix, such as `[packages]`, applies to every Mac. A
profile applies to the Macs that list it, and a machine section to one Mac:

```toml
[machine.Laptop]
profiles = ["travel"]

[machine.Studio]

[packages]
formulae = ["jq", "tree"]

[profile.travel.packages]
casks = ["hiddenbar"]

[machine.Studio.packages]
formulae = ["-tree"]
```

Laptop gets jq, tree and Hidden Bar, and Studio only jq. The machine section
comes before the profiles and the profiles before the shared part. Lists add up,
a single value replaces the one below it, and `"-name"` takes an entry from a
lower layer away. If a Mac lists several profiles, a later one wins over an
earlier one.

`heimr config` shows the result for this Mac. [Layers and capture](layers.md)
explains which layer a command writes to.

The sections below work in every layer. They are written for the shared one, and
`[profile.travel.dock]` or `[machine.Studio.dock]` take the same keys as
`[dock]`.

## Packages

| Key in `[packages]` | Value |
|---|---|
| `formulae` | names of Homebrew formulae |
| `casks` | names of casks, or `{ name = "element", appdir = "/Applications/Chat" }` for another folder |
| `appstore` | `{ name = "Keynote", id = 361285480 }` |
| `cargo`, `go`, `npm`, `uv`, `vscode` | names of the tools or extensions |
| `taps` | names of taps; `trusted` on a tap has no effect, because Homebrew asks on each Mac |
| `ignore` | programs installed by hand on purpose, which `status` hides and `prune` keeps |

[Packages](packages.md) shows how to use them, and [Package
sources](package-sources.md) what each source can do.

## Settings

| Section | Value |
|---|---|
| `[defaults."<domain>"]` | preference keys and their values |
| `[defaults_host."<domain>"]` | the same for values macOS keeps per computer, as `defaults -currentHost` does |
| `[defaults_reset]` | `"<domain>" = ["<key>"]`, keys that must not be set |
| `[defaults_whole]` | `"<domain>" = "<file>"`, a plist file in the repository that is the whole domain |

| Key in `[apps.<name>]` | Value |
|---|---|
| `domain` | the app's preference domain |
| `process` | the process heimr restarts after a change |
| `launch` | `true` starts the app when it isn't running |
| `values` | a table with the keys and their values |

More in [Settings](settings.md).

## Appearance and desktop

| Key in `[appearance]` | Value |
|---|---|
| `dark` | `true` or `false` |
| `auto_switch` | `true` switches between light and dark by the time of day |
| `accent` | `multicolor`, `graphite`, `red`, `orange`, `yellow`, `green`, `blue`, `purple` or `pink` |
| `highlight` | one of the colors, or `default` |
| `icon_theme`, `icon_tint` | the style and tint of icons, as macOS names them, or `default` |
| `scrollbars` | `WhenScrolling`, `Automatic`, `Always` or `default` |

| Key | Value |
|---|---|
| `[menubar] hide_extras`, `show_extras` | names of menu extras such as `TimeMachine`, without a path |
| `[terminal] plist` | a file in the repository with Terminal profiles |
| `wallpaper` | a picture, in one of four forms |

| `wallpaper` with `source` | Further keys |
|---|---|
| `"file"` | `path`, a picture in the repository |
| `"url"` | `url` and `sha256` |
| `"system"` | `path`, a picture that comes with macOS |
| `"path"` | `path`, a picture on this Mac |

Each form also takes a `title`. More in [Appearance and desktop](appearance.md).

## Dock

| Key in `[dock]` | Value |
|---|---|
| `left`, `right` | paths, also with `~`, and `spacer`, `spacer:small` or `spacer:flex`; `other:<type>` stands for a tile heimr can't create |

More in [The Dock](dock.md).

## Dotfiles

| Key in `[files]` | Value |
|---|---|
| `dir` | the folder with the copies, `files/home` unless you change it |
| `mode` | file modes, such as `{ ".ssh/config" = "600" }`, without special bits and without write permission for others |
| `early` | files that are written before all others |

More in [Dotfiles](dotfiles.md).

## Touch ID for sudo

`touch_id = true` in `[sudo]` turns it on, and `false` leaves the Mac as it is.
More in [Touch ID for sudo](touch-id.md).

## Macs without a display

| Key in `[headless]` | Value |
|---|---|
| `sleep`, `display_sleep`, `disk_sleep` | minutes, `0` for never |
| `wake_on_network`, `restart_after_power_loss` | `true` or `false` |
| `remote_login`, `screen_sharing` | `true` or `false` |
| `bluetooth_assistant` | `false` keeps macOS from looking for a keyboard at startup |
| `updates` | `install`, `download`, `notify` or `off` |
| `auto_login` | the name of an account, or `false` |

More in [Macs without a display](headless.md).

## Leave an area out

```toml
[manage]
terminal = false
```

heimr then neither compares nor changes that area on any Mac that uses the
layer. For one Mac, write `manage = { terminal = false }` in its section.

## Keys of a machine or profile

| Key | Where | Value |
|---|---|---|
| `profiles` | machine | the profiles this Mac uses |
| `ssh` | machine, profile | the address for `fleet add`, `fleet unlock`, `fleet restart` and every fleet command with `--ssh` |

In a profile, `{machine}` stands for the name of the Mac. With
`ssh = "admin@{machine}.local"`, heimr reaches `node-03` at
`admin@node-03.local`. An address in the machine's own section comes first.

## Sections for the whole repository

These can't go into a profile or a machine.

| Section | Keys |
|---|---|
| `[heimr]` | `requires`, the [oldest version](upgrading.md#a-minimum-version-for-a-config-repository) this repository works with |
| `[tap]` | `name`, which makes the repository a Homebrew tap such as `me/mac`, and `url` when the tap isn't fetched from the repository's own remote |
| `[capture]` | `default` and one key per area with `origin`, `machine` or `shared`, the [layer `capture` writes to](layers.md#a-standing-answer) |

| Key in `[automation]` | Value |
|---|---|
| `auto_apply` | areas the [agent](agent.md) may apply, as far as each Mac allows it too |
| `interval` | seconds between two runs |
| `notify` | `{ ntfy = "<url>" }` or `{ webhook = "<url>" }` |
| `require_signed` | `true` makes every agent insist on [signed commits](agent-security.md#signed-commits) |
| `remote` | the highest [mode](fleet.md#choose-what-others-may-do) in which any Mac takes requests: `off`, `read`, `settings` or `manage` |

| Key in `[settings]` | Value |
|---|---|
| `account` | the user name `heimr doctor` expects |
| `advice` | `false` leaves out the hints below the last line |
| `catalog` | the file `heimr docs` writes, `docs/catalog.md` unless you change it |
| `noise` | domains `heimr record` ignores |
| `wallpaper_dir` | where heimr keeps pictures, `~/Pictures/heimr` unless you change it; it has to be in your home folder, outside `~/Library`, hidden folders and the repository |
| `wallpaper_max_repo_size` | the largest picture `capture` copies into the repository, in bytes, 5242880 unless you change it |
