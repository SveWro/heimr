# heimr.toml

The configuration of all Macs is stored in a single file, `heimr.toml`, at the
top level of the repository. [Example configurations](examples.md) contains
small files that can be used as a starting point, and
[examples/heimr.toml](../examples/heimr.toml) uses every section once.

The file can be edited by hand, since heimr preserves comments and the order
of the entries. `heimr check` detects unknown keys, wrong values and missing
files.

## Layers

A section without a prefix, such as `[packages]`, applies to every Mac. A
profile applies to the Macs that list it, and a machine section applies to one
Mac:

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

With this file, Laptop receives jq, tree and Hidden Bar, and Studio receives
only jq. The machine section takes precedence over the profiles, and the
profiles take precedence over the shared part. Lists of packages and other
names are combined, a single value replaces the one below it, and `"-name"`
removes an entry of a lower layer. Each side of the Dock is treated as a
single value, as is a list under `[defaults]`. If a Mac lists several
profiles, a later one takes precedence over an earlier one.

A repository can also contain a `base.toml` below the shared part. It is a
copy of settings that several repositories have in common, and is written by
`heimr projects update-base`. Every layer of `heimr.toml` overrides it, and
`"-name"` in the shared part excludes one of its packages. Further details are
given under [Share settings between
projects](projects.md#share-settings-between-projects).

`heimr config` shows the number of entries in each area for this Mac after all
layers have been combined. `heimr status --all` lists every entry and shows
the values where the repository and the Mac differ. The layer to which a
command writes is determined by the rules in [Layers and capture](layers.md).

The sections below are available in every layer. They are written here for the
shared one, and `[profile.travel.dock]` or `[machine.Studio.dock]` accept the
same keys as `[dock]`.

## Packages

See also [Packages](packages.md) and [Package sources](package-sources.md).

| Key in `[packages]` | Value |
|---|---|
| `formulae` | names of Homebrew formulae |
| `casks` | names of casks, or `{ name = "element", appdir = "/Applications/Chat" }` for another folder |
| `appstore` | `{ name = "Keynote", id = 361285480 }`; `"-Keynote"` or `"-361285480"` excludes an app of a lower layer |
| `cargo`, `go`, `npm`, `uv`, `vscode` | names of the tools or extensions |
| `taps` | names of taps, or `{ name = "me/tools", url = "https://git.example/me/tools.git" }` for one that is not on GitHub; `trusted` on a tap has no effect, because Homebrew asks on each Mac |
| `ignore` | programs installed by hand on purpose, which `status` hides and `prune` keeps |

## Services

This section requires heimr 0.4.0. The services are described in
[Services](services.md).

| Key in `[services]` | Value |
|---|---|
| `brew` | names of formulae whose service runs and starts at login, without the name of a tap |
| `agents` | labels of launch agents, whose property lists are stored in `~/Library/LaunchAgents/<label>.plist` |

The lists of all layers are combined, and `"-redis"` removes a name.

## Default apps

This section requires heimr 0.4.0. See also [Default apps](default-apps.md).

| Key in `[default_apps]` | Value |
|---|---|
| `browser`, `mail` | the app for web pages or mail, by its bundle id or its name |
| `".md"` | the app for files with this extension |
| `"ssh:"` | the app for links with this scheme |
| `"public.plain-text"` | the app for files of this type |

A path is not allowed as a value. Kinds are written in lower case. `http:`,
`https:` and `mailto:` are represented by `browser` and `mail`.

## Settings

[Settings](settings.md) describes how values are recorded and applied.

| Section | Value |
|---|---|
| `[defaults."<domain>"]` | preference keys and their values, also [dates and binary data](settings.md#dates-and-binary-data) such as `2026-12-24T08:30:00Z` and `{ base64 = "AP8Q" }` |
| `[defaults_host."<domain>"]` | the same for values that macOS stores per computer, as with `defaults -currentHost` |
| `[defaults_reset]` | `"<domain>" = ["<key>"]`, keys that must not be set; `"-<key>"` cancels a reset of a lower layer |
| `[defaults_host_reset]` | the same for the keys that macOS stores per computer; requires heimr 0.4.0 |
| `[defaults_whole]` | `"<domain>" = "<file>"`, a plist file in the repository that contains the whole domain |

| Key in `[apps.<name>]` | Value |
|---|---|
| `domain` | the preference domain of the app |
| `process` | the process that heimr restarts after a change; the default is the name of the section |
| `launch` | `true` starts the app if it is not running |
| `values` | a table with the keys and their values |

## Appearance and desktop

See also [Appearance and desktop](appearance.md).

| Key in `[appearance]` | Value |
|---|---|
| `dark` | `true` or `false` |
| `auto_switch` | `true` switches between light and dark by the time of day |
| `accent` | `multicolor`, `graphite`, `red`, `orange`, `yellow`, `green`, `blue`, `purple` or `pink` |
| `highlight` | `graphite`, `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `pink`, `default`, or the raw value stored by macOS |
| `icon_theme`, `icon_tint` | the style and tint of icons, as named by macOS, or `default` |
| `scrollbars` | `WhenScrolling`, `Automatic`, `Always` or `default` |

| Key | Value |
|---|---|
| `[menubar] hide_extras`, `show_extras` | names of menu extras such as `TimeMachine`, without a path |
| `[terminal] plist` | a file in the repository with Terminal profiles |
| `wallpaper` | a picture, in one of four forms |

| `wallpaper` with `source` | Further keys |
|---|---|
| `"file"` | `path`, a picture in the repository |
| `"url"` | `url`, which starts with `https://` and ends in the name of a picture, and `sha256`, 64 hex digits |
| `"system"` | `path`, a picture that comes with macOS |
| `"path"` | `path`, a picture on this Mac |

Each form also accepts a `title`.

## Dock

See also [The Dock](dock.md).

| Key in `[dock]` | Value |
|---|---|
| `left`, `right` | paths, also with `~`, and `spacer`, `spacer:small` or `spacer:flex`; `other:<type>` denotes a tile that heimr cannot create |

## Dotfiles

See also [Dotfiles](dotfiles.md).

| Key in `[files]` | Value |
|---|---|
| `dir` | the folder with the copies; the default is `files/home`. It should be set once, under `[files]`, since a profile or a machine with a separate `dir` looks for the shared files in that folder instead of the common one |
| `mode` | file modes, such as `{ ".ssh/config" = "600" }`, without special bits and without write permission for the group or others |
| `early` | files that are written before all others |
| `secrets` | files whose copies contain [references](dotfiles.md#files-with-a-secret-in-them) such as `{{secret op://Private/npm/token}}` in place of secrets. `"-.npmrc"` removes a file from the list. Requires heimr 0.4.0 |
| `not_secret` | references whose value may also appear [in other places](dotfiles.md#the-same-value-in-another-place), such as `op://Private/artifactory/username` for a login name. `"-op://…"` removes one from the list. Requires heimr 0.4.0 |

## Touch ID for sudo

`touch_id = true` in `[sudo]` enables [Touch ID](touch-id.md), and `false`
leaves the Mac unchanged.

## Macs without a display

See also [Macs without a display](headless.md).

| Key in `[headless]` | Value |
|---|---|
| `sleep`, `display_sleep`, `disk_sleep` | minutes up to 1440, `0` for never |
| `wake_on_network`, `restart_after_power_loss` | `true` or `false` |
| `remote_login`, `screen_sharing` | `true` or `false` |
| `bluetooth_assistant` | `false` prevents macOS from searching for a keyboard at startup |
| `updates` | `install`, `download`, `notify` or `off` |
| `auto_login` | the name of an account, or `false` |

## System values

This section requires heimr 0.4.0. See also [System values](system.md).

| Key in `[system]` | Value |
|---|---|
| `computer_name` | the name of the `[machine.…]` section that contains it, and only there |
| `local_hostname` | the Bonjour name without `.local`, only in a `[machine.…]` section |
| `firewall`, `firewall_stealth` | `true` or `false` |
| `shell` | the path of the login shell of the account; it has to be listed in `/etc/shells` |
| `timezone` | a name that macOS accepts, such as `Europe/Berlin` or `GMT` |
| `battery_sleep`, `battery_display_sleep` | minutes on battery up to 1440, `0` for never |
| `low_power` | `never`, `always`, `battery` or `adapter` |

## Leave an area out

```toml
[manage]
terminal = false
```

In this case heimr neither compares nor changes the area on any Mac that uses
the layer. For a single Mac, `manage = { terminal = false }` belongs in its
section.

The areas are `files`, `sudo`, `packages`, `services`, `default_apps`,
`defaults`, `apps`, `appearance`, `menubar`, `terminal`, `dock`, `wallpaper`,
`headless` and `system`. `defaults` covers all five `[defaults…]` sections.

## Keys of a machine or profile

| Key | Location | Value |
|---|---|---|
| `profiles` | machine | the profiles that this Mac uses |
| `control` | machine | `true` for a Mac that [only controls the others](projects.md#exclude-the-controlling-mac) and takes nothing from this repository |
| `ssh` | machine, profile | the address for `fleet add`, `fleet unlock`, `fleet restart` and every fleet command with `--ssh` or `--direct` |

In a profile, `{machine}` stands for the name of the Mac. With `ssh =
"admin@{machine}.local"`, heimr connects to `node-03` at
`admin@node-03.local`. An address in the section of the machine itself takes
precedence.

## Sections for the whole repository

The following sections are not allowed in a profile or a machine.

| Section | Keys |
|---|---|
| `[heimr]` | `requires`, the [oldest version](upgrading.md#a-minimum-version-for-a-config-repository) with which this repository can be used |
| `[tap]` | `name`, which makes the repository a Homebrew tap such as `me/mac`, and `url` if the casks are stored in another repository; without `url`, Homebrew fetches the tap from the copy of this repository on each Mac |
| `[capture]` | `default` and one key per area with `origin`, `machine` or `shared`, the [layer to which `capture` writes](layers.md#a-standing-answer) |

| Key in `[automation]` | Value |
|---|---|
| `auto_apply` | areas that the [agent](agent.md) may apply on a Mac, provided that this Mac allows them too: `defaults`, `apps`, `appearance`, `menubar`, `dock` and `wallpaper` |
| `interval` | seconds between two runs, at least 60; the default is 900; it takes effect on a Mac at the next `heimr agent install` |
| `notify` | `{ ntfy = "<url>" }` or `{ webhook = "<url>" }` |
| `require_signed` | `true` requires [signed commits](agent-security.md#signed-commits) for every agent |
| `remote` | the highest [mode](fleet.md#choose-what-others-may-do) in which any Mac accepts requests: `off`, `read`, `settings` or `manage` |

| Key in `[settings]` | Value |
|---|---|
| `account` | the user name that `heimr doctor` expects |
| `advice` | `false` omits the hints below the last line |
| `catalog` | the Markdown file in the repository that `heimr docs` writes; the default is `docs/catalog.md` |
| `noise` | entries that `heimr record` ignores in addition to those it always omits: domains, or single keys as `<domain>/<key>`, both with `*` |
| `wallpaper_dir` | the folder in which heimr stores pictures; the default is `~/Pictures/heimr`; it has to be in the home folder, outside `~/Library`, hidden folders and the repository |
| `wallpaper_max_repo_size` | the largest picture that `capture` copies into the repository, in bytes; the default is 5242880 |
