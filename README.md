# heimr

heimr is a command-line tool that synchronizes the configuration of one or more
Macs with a Git repository. Changes are propagated in both directions, since a
Mac is configured in the graphical interface as well as in files.

The repository describes the state of a Mac: packages, settings, Dock, menu
bar, appearance, wallpaper and dotfiles. heimr can also write changes made on
the Mac back into the repository, for example an option that was adjusted in
System Settings, in the preferences window of an app or in TinkerTool, or a
Dock that was rearranged by dragging.

[What heimr does](#what-heimr-does) lists the functions that are implemented,
and [Not built yet](#not-built-yet) lists known gaps.

## Why another tool

On macOS, the same state can be changed in the graphical interface and in the
shell. Existing tools propagate changes in one direction only.

| Tool | Direction | A change made in the GUI is… |
|---|---|---|
| nix-darwin, Ansible, dotfile scripts | repo to Mac | drift, overwritten on the next run |
| `brew bundle dump`, Mackup, `defaults read` scripts | Mac to repo | dumped wholesale, window positions and counters included |
| Time Machine, Migration Assistant | copy | not selectable, no history, identical on every Mac |

heimr works in both directions. To distinguish a change in the repository from a
change on the Mac, it records the value of each entry at the last
synchronization. A decision by the user is required only if an entry changed on
both sides, or if the two sides differ before the first synchronization.

## The model

For every entry, heimr compares three values: the value in the repository, which
is the desired state, the value on the Mac, which is the actual state, and the
last-synced value. The last-synced value is stored on the Mac and is not
committed.

| Repo vs last-synced | Mac vs last-synced | Meaning | `status` shows |
|---|---|---|---|
| same | same | in sync | nothing |
| differs | same | changed in the repo | `apply` |
| same | differs | changed in the GUI | `capture` |
| differs | differs | both sides | `conflict`, both values |
| no last-synced value yet | no last-synced value yet | first contact | `new`, both values |

If the repository and the Mac hold the same value, the entry is in sync
regardless of the last-synced value.

Unattended runs do not overwrite local changes. They apply an entry only if its
value on the Mac still equals the last-synced value, and they do not apply
entries that require root privileges.

## Principles

heimr modifies only what the repository describes. Four commands are exceptions:
`heimr upgrade`, `heimr bootstrap`, which prepares a new Mac, `heimr prune`,
which removes packages that the repository does not list, and `heimr services`
with `start`, `stop` and `restart`, which act on any service that is named.
Nothing is deleted without an explicit command. Before an interactive run writes
to the Mac, heimr shows the planned changes. Every write to the repository is
reported and can therefore be reviewed with `git diff`.

The repository consists of one TOML file and the files next to it. Since Git
transfers it between Macs, heimr does not need a server of its own. The changes
themselves are made by `brew`, `mas`, `defaults`, `osascript`, `killall` and
similar tools. heimr determines which of them are called and in which order.

Passwords, private keys and other secrets do not belong in the repository, and
neither do machine identities. `heimr check` and `heimr commit` refuse dotfiles
and settings in which they recognize a private key, a login or a token, and
`heimr capture` omits them. The recognition is not complete, so the changes
should be reviewed before a commit. Instead of a secret, a dotfile can contain
a reference to 1Password or to the macOS keychain. `heimr apply` then inserts
the value on each Mac.

## What heimr does

The configuration is divided into areas, which are listed in the following table.

| Area | Repo side | Mac side | Apply |
|---|---|---|---|
| `packages` | taps, formulae, casks (with `appdir`), App Store, VS Code, Cargo, Go, npm, uv | `brew info --json`, `mas list`, `code --list-extensions`, `.crates2.json`, `go version -m`, `npm ls -g`, `uv tool list` | generated Brewfile through `brew bundle install` (adopt; only the repository's own tap is marked trusted); App Store through `sudo mas install`, or `mas get` for a free app that is not yet among the Apple Account's purchases, in a terminal |
| `services` | names of formulae whose service should run, labels of launch agents | `brew services list`, `launchctl print` | `brew services start`, or `launchctl bootstrap` for a launch agent; only in the account of the user and only during a login session, never by the agent |
| `default_apps` | the app for the browser, mail, a file extension, a type or the scheme of a link | NSWorkspace, through `osascript` | NSWorkspace; macOS itself asks at the screen before it changes the browser or a kind of file, so these need a terminal; never by the agent |
| `defaults` | keys of every plist type, dates and binary data included, per user and per host, keys that must be absent, whole domains as plist files | `defaults export` | `defaults write` / `delete` / `import`, then `activateSettings -u` for Apple domains; when heimr runs in a terminal, Finder, the menu bar and Control Center reload after a change to a domain they read; the Dock restarts after a change to `com.apple.dock`, also in runs of the agent |
| `apps` | values an app reads only at launch | `defaults export` | `defaults write`, restart the app (never a terminal app), start it if `launch` is set |
| `appearance` | `dark`, `auto_switch`, `accent`, `highlight`, `icon_theme`, `icon_tint`, `scrollbars` by name | NSGlobalDomain | dark mode live through System Events (needs the Automation permission for the app heimr runs in; without it the value is written for the next login), the rest through defaults |
| `menubar` | legacy SystemUIServer menu extras to hide or show | `menuExtras` | rewrite the list, set each extra's `NSStatusItem VisibleCC` key, restart SystemUIServer |
| `terminal` | Terminal profiles and profile choices as a plist | `com.apple.Terminal` | merge and import; a profile choice such as `Default Window Settings` brings the profile it names when the other side lacks it; other profiles and window state stay |
| `dock` | each side on its own, with spacers; a side is managed only where a layer declares it | `persistent-apps`, `persistent-others` | rebuild the plist (a tile heimr cannot rebuild stays only where the list names it as `other:<type>`), restart the Dock |
| `wallpaper` | in any layer, usually per machine: a file in the repo, a URL with sha256, an Apple picture or a path | `wallpaper get` or System Events | download and verify, copy only what is a picture, set on all screens |
| `sudo` | Touch ID for sudo | `/etc/pam.d/sudo_local` | the edited file through `/usr/bin/sudo tee`, then owner root:wheel and mode 644, read back afterward, terminal only |
| `files` | `files/home/` mirrors `~`, modes in TOML | content hashes and the declared mode, without one the executable bit; in files with references the text around them | write with the declared mode or the repo copy's executable bit |
| `headless` | sleep, wake on network, restart after a power failure, Remote Login, Screen Sharing, the Bluetooth assistant, software updates, automatic login | `pmset -g custom`, `launchctl print-disabled system`, `/Library/Preferences` | in a terminal after one password prompt; never by the agent or a request from another Mac |
| `system` | computer name, Bonjour name, firewall, login shell, time zone, sleep and Low Power Mode on battery | `scutil`, `socketfilterfw`, `dscl`, `/etc/localtime`, `pmset -g custom` | in a terminal after one password prompt, each value read back; never by the agent or a request from another Mac |

A cask can be kept at a fixed version, for example if the license of an app
covers only one major version. Such casks are stored under `Casks/` in the
repository, and `[tap] name = "me/mac"` declares the repository as a Homebrew
tap. `heimr cask pin nova 12.4` derives a cask of this kind from the official
one, and `brew bundle` installs it through the generated Brewfile.

The nine [package sources](docs/package-sources.md) differ in the extent to which
`upgrade`, `search` and `prune` support them.

## Commands

| Command | What it does |
|---|---|
| `heimr status` | repo, Mac and last-synced value per entry, with a suggestion |
| `heimr diff` | the differing values in full |
| `heimr apply` | makes the Mac match the repo where the repo changed |
| `heimr undo` | reverts what an apply changed on this Mac |
| `heimr capture` | writes this Mac's side into the repo where the Mac changed |
| `heimr record` | compares all preference domains before and after a setting is changed and shows the affected key |
| `heimr add`, `remove`, `set`, `dock`, `files` | change the repository from the command line |
| `heimr import` | takes over the packages and services of a Brewfile |
| `heimr services` | lists services in the repository, and starts or stops them on this Mac |
| `heimr default-app` | lists and changes which app opens web pages, mail, links and kinds of files |
| `heimr upgrade` | updates Homebrew packages, App Store apps, tools from cargo, Go, npm and uv, VS Code extensions, rustup toolchains and heimr itself |
| `heimr prune` | removes packages the repo does not list, with a preview first |
| `heimr commit`, `sync` | commit with a generated message, and combine with the other Macs' commits |
| `heimr agent` | unattended runs on this Mac |
| `heimr fleet`, `remote` | other Macs, through signed requests in the repository or over SSH |
| `heimr uninstall` | removes heimr from a Mac and leaves its settings and packages unchanged |

Most commands accept an area and a filter. The filter is an entry id
(`com.apple.dock/tilesize`), a domain or folder above it, a word from the label
of the entry, or the name of a package. `heimr capture dock` is thus restricted
to the `dock` area, and `heimr apply com.apple.dock/tilesize` to a single key.
`heimr --help` lists all commands, and `heimr <command> --help` describes one of
them.

## Install

heimr is tested on macOS 26 and 27 with Apple silicon and on macOS 15 and 26
with Intel. On an Intel Mac, the installer of Homebrew refuses to run, and
[Homebrew may have to build packages from source](docs/packages.md#intel-macs).

```bash
brew install SveWro/tap/heimr
```

Homebrew asks once whether the formula is trusted and then installs the release
binary for Apple silicon or Intel. Afterwards, `heimr upgrade` updates heimr in
the same way as every other formula. Without Homebrew, the same binary can be
installed with the installer script:

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/SveWro/heimr/releases/latest/download/heimr-installer.sh | sh
```

The script installs heimr into the `bin` folder of Cargo, which is `~/.cargo/bin`
unless `CARGO_HOME` is set. A copy installed in this way is not updated by
`heimr upgrade`, so the script has to be run again for a newer release.
`heimr doctor --interfaces` reports such a copy.

With a Rust toolchain, heimr can also be built from crates.io or from the
repository:

```bash
cargo install --locked heimr
cargo install --git https://github.com/SveWro/heimr --locked heimr
```

Since crates.io does not provide signatures, a copy installed from there is
updated like any other crate. A copy built with `--git` is updated only to a
release or commit that was signed with a key named by `heimr release trust`
[on this Mac](docs/upgrading.md).

## First steps

```bash
heimr init --new
heimr status
heimr capture packages
heimr record
heimr commit
```

`init --new` creates a repository in `~/.config/heimr/repo`, and `status`
compares it with the Mac. `capture packages` adds the packages that Homebrew has
installed. `record` determines the key that belongs to a switch in System
Settings. `commit` checks the configuration before it is committed.

[Getting started](docs/getting-started.md) describes the procedure for two new
Macs with the output of every step, and [Everyday use](docs/everyday.md) covers
the subsequent use. An existing configuration repository is cloned with
`heimr init <git url>`, and `heimr plan --all` shows the changes that it would
cause on the Mac.

`status`, `diff` and `plan` read the Mac and update only the local state file,
and `search`, `check` and `config` change nothing. `capture`, `record` and
`docs` write to the repository. `apply` asks for confirmation before it writes to
the Mac, and it does not run `sudo` outside a terminal. For a first test, a
separate repository can be used together with `--state ~/heimr-test/state.json`.
The state file should be kept in a folder to which no other user can write. Note
that `apply` changes the real Mac in this case as well.

heimr reads the environment variables `HEIMR_REPO` (path of the repository),
`HEIMR_MACHINE` (name of the machine instead of the computer name), `HEIMR_STATE`
(state file) and `HEIMR_HOME`. `HEIMR_HOME` replaces the home folder in all paths
that heimr constructs, namely the `files` area, the state file, the logs, policy
and LaunchAgent of the agent, the wallpaper folder, the Homebrew index and every
`~`. Since `defaults`, the Dock, the menu bar, the desktop picture and Homebrew
still act on the real Mac, `HEIMR_HOME` is intended for tests only.

## Documentation

The pages are also available at [heimr.sh/docs](https://heimr.sh/docs/), together
with a search.

| Page | Content |
|---|---|
| [Getting started](docs/getting-started.md) | two new Macs from the first command to the same setup, with pictures |
| [Everyday use](docs/everyday.md) | changes in both directions, conflicts, removing and updating programs |
| [Coming from another tool](docs/coming-from.md) | taking over a Brewfile and the files of stow, chezmoi or a bare repository |
| [heimr next to other tools](docs/other-tools.md) | using Ansible, pyinfra, chezmoi or home-manager alongside heimr |
| [Undo an apply](docs/undo.md) | getting back what a file, setting or the Dock was before |
| [Example configurations](docs/examples.md) | six small files for typical Macs, each tried on a new Mac |
| [Troubleshooting](docs/troubleshooting.md) | common messages, their causes and their resolution |

What heimr manages:

| Page | Content |
|---|---|
| [Packages](docs/packages.md) | installing programs, also on one Mac only, and keeping them up to date |
| [Services](docs/services.md) | services of Homebrew formulae and user-defined launch agents |
| [Default apps](docs/default-apps.md) | which app opens web pages, mail, links and kinds of files |
| [Settings](docs/settings.md) | finding, changing and resetting the settings of macOS and of apps |
| [Dotfiles](docs/dotfiles.md) | files from the home folder, their permissions, references to secrets, and what heimr refuses |
| [The Dock](docs/dock.md) | arranging the Dock, and a different one on a single Mac |
| [Appearance and desktop](docs/appearance.md) | dark mode, colors, desktop picture, menu bar and Terminal profiles |
| [System values](docs/system.md) | names, firewall, login shell, time zone and battery settings |
| [Touch ID for sudo](docs/touch-id.md) | turning it on, and what happens over SSH and in tmux |

Several Macs:

| Page | Content |
|---|---|
| [Syncing several Macs](docs/sync.md) | how commits from two Macs are combined |
| [Layers and capture](docs/layers.md) | which layer a command writes to, and when heimr refuses |
| [Macs and profiles](docs/machines.md) | listing, adding, renaming and removing them |
| [The agent](docs/agent.md) | unattended runs in the background |
| [Remote control](docs/fleet.md) | requests from one Mac to one or more others to apply the repository |
| [Macs of several owners](docs/projects.md) | one repository for each owner, selected by name, and what all of them share |
| [Macs without a display](docs/headless.md) | racks, FileVault over SSH, restarts |
| [Agent security](docs/agent-security.md) | the checks before an unattended run, and signed commits |
| [Remote control security](docs/remote-security.md) | the keys, and the checks before a request is executed |

Reference:

| Page | Content |
|---|---|
| [heimr.toml](docs/config.md) | every section and key |
| [Commands](docs/commands.md) | every command and flag |
| [Package sources](docs/package-sources.md) | how the nine sources differ |
| [Reading the output](docs/output.md) | status words, scripts and exit codes |
| [Updating heimr](docs/upgrading.md) | how each way of installing gets new releases |
| [Development](docs/development.md) | building, testing and releasing |
| [Output rules](docs/output-design.md) | how heimr's own messages are written |

[SECURITY.md](SECURITY.md) describes how to report a vulnerability.

## Not built yet

Signed commits are checked with `git verify-commit` only. The order of the items
in Control Center is not managed, because macOS stores it in a place that other
programs cannot access. Login items are listed by `heimr login-items`, but they
cannot be changed.

Other Macs are controlled through requests in the repository (see
[docs/fleet.md](docs/fleet.md)), which are fetched once a minute. With
`--direct`, a request is sent to the other Mac immediately, over an SSH key that
is restricted to heimr. The `--ssh` forms of the fleet commands use an ordinary
login with a full shell. A notification through ntfy that would cause the agent
to fetch new requests immediately is not implemented.

## Name

The name is Old Norse *heimr*, which means home or world, as in Álfheimr and
Jötunheimr.

## License

Copyright (C) 2026 Sven Wroblewski

heimr is free software under the GNU General Public License, version 3 only. It
may be used, studied, changed and shared. A changed version that is passed on
remains under the same license. See [LICENSE](LICENSE).

heimr comes without any warranty. It installs and removes software, changes
settings and writes files as specified by the repository and by the commands
that are run, and it is used at the user's own risk. A current backup of each
Mac should be kept, and the planned changes should be read before they are
confirmed. As far as the applicable law allows, sections 15 and 16 of the
license exclude any warranty and any liability for damage from using heimr,
including lost data.

The heimr program also contains Rust crates by other authors. Each of them is
available under the MIT license, and heimr uses them on those terms.
[THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES) holds their copyright lines and
license texts and is part of every release archive.
