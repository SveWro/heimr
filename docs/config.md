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
comes before the profiles and the profiles before the shared part. Lists of
packages and other names add up, a single value replaces the one below it, and
`"-name"` takes an entry from a lower layer away. Each side of the Dock counts
as a single value, and so does a list under
`[defaults]`. If a Mac lists several profiles, a later one wins over an earlier
one.

A repository can also have a `base.toml` below the shared part. It is a copy of
the settings that several repositories have in common, and
`heimr projects update-base` writes it. Every layer of `heimr.toml` overrides it,
and `"-name"` in the shared part leaves out one of its packages. See
[Share settings between projects](projects.md#share-settings-between-projects).

`heimr config` counts what each area has for this Mac after all layers.
`heimr status --all` names every entry and shows the values where the repository
and the Mac differ. Which layer a command writes to follows
[a few rules](layers.md).

The sections below work in every layer. They are written for the shared one, and
`[profile.travel.dock]` or `[machine.Studio.dock]` take the same keys as
`[dock]`.

## Packages

See also [Packages](packages.md) and [Package sources](package-sources.md).

| Key in `[packages]` | Value |
|---|---|
| `formulae` | names of Homebrew formulae |
| `casks` | names of casks, or `{ name = "element", appdir = "/Applications/Chat" }` for another folder |
| `appstore` | `{ name = "Keynote", id = 361285480 }`; `"-Keynote"` or `"-361285480"` leaves out an app from a lower layer |
| `cargo`, `go`, `npm`, `uv`, `vscode` | names of the tools or extensions |
| `taps` | names of taps, or `{ name = "me/tools", url = "https://git.example/me/tools.git" }` for one that isn't on GitHub; `trusted` on a tap has no effect, because Homebrew asks on each Mac |
| `ignore` | programs installed by hand on purpose, which `status` hides and `prune` keeps |

## Services

See also [Services](services.md). Needs heimr 0.4.0.

| Key in `[services]` | Value |
|---|---|
| `brew` | names of formulae whose service runs and starts at login, without the name of a tap |
| `agents` | labels of launch agents, whose property lists lie in `~/Library/LaunchAgents/<label>.plist` |

The lists of all layers are combined, and `"-redis"` takes a name out again.

## Default apps

See also [Default apps](default-apps.md). Needs heimr 0.4.0.

| Key in `[default_apps]` | Value |
|---|---|
| `browser`, `mail` | the app for web pages or mail, by its bundle id or its name |
| `".md"` | the app for files with this extension |
| `"ssh:"` | the app for links with this scheme |
| `"public.plain-text"` | the app for files of this type |

A path isn't allowed as a value. Kinds are written in lower case, and `http:`,
`https:` and `mailto:` are `browser` and `mail` here.

## Settings

See also [Settings](settings.md).

| Section | Value |
|---|---|
| `[defaults."<domain>"]` | preference keys and their values, also [dates and binary data](settings.md#dates-and-binary-data) such as `2026-12-24T08:30:00Z` and `{ base64 = "AP8Q" }` |
| `[defaults_host."<domain>"]` | the same for values macOS keeps per computer, as `defaults -currentHost` does |
| `[defaults_reset]` | `"<domain>" = ["<key>"]`, keys that must not be set; `"-<key>"` takes a reset from a lower layer back |
| `[defaults_host_reset]` | the same for the keys macOS keeps per computer. Needs heimr 0.4.0 |
| `[defaults_whole]` | `"<domain>" = "<file>"`, a plist file in the repository that is the whole domain |

| Key in `[apps.<name>]` | Value |
|---|---|
| `domain` | the app's preference domain |
| `process` | the process heimr restarts after a change, the name of the section unless you change it |
| `launch` | `true` starts the app when it isn't running |
| `values` | a table with the keys and their values |

## Appearance and desktop

See also [Appearance and desktop](appearance.md).

| Key in `[appearance]` | Value |
|---|---|
| `dark` | `true` or `false` |
| `auto_switch` | `true` switches between light and dark by the time of day |
| `accent` | `multicolor`, `graphite`, `red`, `orange`, `yellow`, `green`, `blue`, `purple` or `pink` |
| `highlight` | `graphite`, `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `pink`, `default`, or the raw value macOS stores |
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
| `"url"` | `url`, which starts with `https://` and ends in the name of a picture, and `sha256`, 64 hex digits |
| `"system"` | `path`, a picture that comes with macOS |
| `"path"` | `path`, a picture on this Mac |

Each form also takes a `title`.

## Dock

See also [The Dock](dock.md).

| Key in `[dock]` | Value |
|---|---|
| `left`, `right` | paths, also with `~`, and `spacer`, `spacer:small` or `spacer:flex`; `other:<type>` stands for a tile heimr can't create |

## Dotfiles

See also [Dotfiles](dotfiles.md).

| Key in `[files]` | Value |
|---|---|
| `dir` | the folder with the copies, `files/home` unless you change it. Set it once, under `[files]`: a profile or a machine with its own `dir` looks for the shared files there too |
| `mode` | file modes, such as `{ ".ssh/config" = "600" }`, without special bits and without write permission for the group or others |
| `early` | files that are written before all others |
| `secrets` | files whose copies hold [references](dotfiles.md#files-with-a-secret-in-them) such as `{{secret op://Private/npm/token}}` in place of secrets. `"-.npmrc"` takes a file off the list again. Needs heimr 0.4.0 |
| `not_secret` | references whose value may stand [in other places too](dotfiles.md#the-same-value-in-another-place), such as `op://Private/artifactory/username` for a login name. `"-op://…"` takes one off the list again. Needs heimr 0.4.0 |

## Touch ID for sudo

`touch_id = true` in `[sudo]` turns [Touch ID](touch-id.md) on, and `false`
leaves the Mac as it is.

## Macs without a display

See also [Macs without a display](headless.md).

| Key in `[headless]` | Value |
|---|---|
| `sleep`, `display_sleep`, `disk_sleep` | minutes up to 1440, `0` for never |
| `wake_on_network`, `restart_after_power_loss` | `true` or `false` |
| `remote_login`, `screen_sharing` | `true` or `false` |
| `bluetooth_assistant` | `false` keeps macOS from looking for a keyboard at startup |
| `updates` | `install`, `download`, `notify` or `off` |
| `auto_login` | the name of an account, or `false` |

## System values

Needs heimr 0.4.0. See also [System values](system.md).

| Key in `[system]` | Value |
|---|---|
| `computer_name` | the name of the `[machine.…]` section it stands in, and only there |
| `local_hostname` | the Bonjour name without `.local`, only in a `[machine.…]` section |
| `firewall`, `firewall_stealth` | `true` or `false` |
| `shell` | the path of the login shell of your account; it has to be in `/etc/shells` |
| `timezone` | a name macOS takes, such as `Europe/Berlin` or `GMT` |
| `battery_sleep`, `battery_display_sleep` | minutes on battery up to 1440, `0` for never |
| `low_power` | `never`, `always`, `battery` or `adapter` |

## Leave an area out

```toml
[manage]
terminal = false
```

heimr then neither compares nor changes that area on any Mac that uses the
layer. For one Mac, write `manage = { terminal = false }` in its section.

The areas are `files`, `sudo`, `packages`, `services`, `default_apps`,
`defaults`, `apps`, `appearance`, `menubar`, `terminal`, `dock`, `wallpaper`,
`headless` and `system`. `defaults` covers all five `[defaults…]` sections.

## Keys of a machine or profile

| Key | Where | Value |
|---|---|---|
| `profiles` | machine | the profiles this Mac uses |
| `control` | machine | `true` for a Mac that [only controls the others](projects.md#keep-your-own-mac-out-of-it) and takes nothing from this repository |
| `ssh` | machine, profile | the address for `fleet add`, `fleet unlock`, `fleet restart` and every fleet command with `--ssh` or `--direct` |

In a profile, `{machine}` stands for the name of the Mac. With
`ssh = "admin@{machine}.local"`, heimr reaches `node-03` at
`admin@node-03.local`. An address in the machine's own section comes first.

## Sections for the whole repository

These can't go into a profile or a machine.

| Section | Keys |
|---|---|
| `[heimr]` | `requires`, the [oldest version](upgrading.md#a-minimum-version-for-a-config-repository) this repository works with |
| `[tap]` | `name`, which makes the repository a Homebrew tap such as `me/mac`, and `url` when the casks live in another repository; without `url`, Homebrew fetches the tap from the copy of this repository on each Mac |
| `[capture]` | `default` and one key per area with `origin`, `machine` or `shared`, the [layer `capture` writes to](layers.md#a-standing-answer) |

| Key in `[automation]` | Value |
|---|---|
| `auto_apply` | areas the [agent](agent.md) may apply, as far as each Mac allows it too: `defaults`, `apps`, `appearance`, `menubar`, `dock` and `wallpaper` |
| `interval` | seconds between two runs, at least 60, 900 unless you change it; a Mac takes it over at its next `heimr agent install` |
| `notify` | `{ ntfy = "<url>" }` or `{ webhook = "<url>" }` |
| `require_signed` | `true` makes every agent insist on [signed commits](agent-security.md#signed-commits) |
| `remote` | the highest [mode](fleet.md#choose-what-others-may-do) in which any Mac takes requests: `off`, `read`, `settings` or `manage` |

| Key in `[settings]` | Value |
|---|---|
| `account` | the user name `heimr doctor` expects |
| `advice` | `false` leaves out the hints below the last line |
| `catalog` | the Markdown file in the repository that `heimr docs` writes, `docs/catalog.md` unless you change it |
| `noise` | what `heimr record` ignores besides what it always leaves out: domains, or single keys as `<domain>/<key>`, both with `*` |
| `wallpaper_dir` | where heimr keeps pictures, `~/Pictures/heimr` unless you change it; it has to be in your home folder, outside `~/Library`, hidden folders and the repository |
| `wallpaper_max_repo_size` | the largest picture `capture` copies into the repository, in bytes, 5242880 unless you change it |
