# heimr

heimr keeps the setup of your Macs in a Git repository and makes every Mac
match it, while you continue to change settings in the GUI.

The repository describes the state of a Mac: packages, settings, Dock, menu
bar, appearance, wallpaper and dotfiles. When you adjust an option in System
Settings, in an app's preferences window or in TinkerTool, or rearrange the
Dock by dragging, heimr carries the change back into the repository.

heimr is still young. [What heimr does](#what-heimr-does) lists what works
today, and [Not built yet](#not-built-yet) lists what is planned.

## Why another tool

On macOS the same state can be changed in the GUI and in the shell. Existing
tools work in one direction only.

| Tool | Direction | A change made in the GUI is… |
|---|---|---|
| nix-darwin, Ansible, dotfile scripts | repo to Mac | drift, overwritten on the next run |
| `brew bundle dump`, Mackup, `defaults read` scripts | Mac to repo | dumped wholesale, window positions and counters included |
| Time Machine, Migration Assistant | copy | not selectable, no history, identical on every Mac |

heimr works in both directions and remembers what was last synced. That way
it can tell a change in the repo from a change on this Mac. Only an entry that
changed on both sides, or whose two sides differ before its first sync, waits
for your decision.

## The model

heimr compares three values for every entry: the repo (what you want), the
Mac (what is there) and the last-synced value, which stays on the Mac and is
never committed.

| Repo vs last-synced | Mac vs last-synced | Meaning | `status` shows |
|---|---|---|---|
| same | same | in sync | nothing |
| differs | same | changed in the repo | `apply` |
| same | differs | changed in the GUI | `capture` |
| differs | differs | both sides | `conflict`, both values |
| no last-synced value yet | no last-synced value yet | first contact | `new`, both values |

When the repo and the Mac hold the same value, the entry is in sync whatever
the last-synced value was.

Automation never overwrites a local change. Unattended runs apply only
entries whose Mac value still matches the last-synced value, and nothing that
needs root.

## Principles

heimr touches only what the repository describes. The exceptions are
`heimr upgrade`, `heimr bootstrap`, which prepares a new Mac, `heimr prune`,
which removes packages the repository doesn't list, and `heimr services start`,
`stop` and `restart`, which act on any service you name. Nothing is deleted
without an explicit command. Before an interactive run writes to the Mac, heimr
shows what it will do. Every write to the repo is reported so that you can
review it with `git diff`. The repository is one TOML file plus the files next
to it; Git carries it between Macs, so heimr needs no server of its own. To do
the work, heimr calls `brew`, `mas`, `defaults`, `osascript`, `killall` and
similar tools and decides what runs in which order.

Passwords, private keys and other secrets don't belong in the repository, and
neither do machine identities. `heimr check`, and with it `heimr commit`,
refuses dotfiles and settings with a private key, a login or a token it
recognizes, and `heimr capture` leaves them out. It can't recognize every
secret, so look through the changes before you commit. A dotfile can hold a
reference to 1Password or the macOS keychain instead, and `heimr apply` fills in
the value on each Mac.

## What heimr does

heimr covers these areas.

| Area | Repo side | Mac side | Apply |
|---|---|---|---|
| `packages` | taps, formulae, casks (with `appdir`), App Store, VS Code, Cargo, Go, npm, uv | `brew info --json`, `mas list`, `code --list-extensions`, `.crates2.json`, `go version -m`, `npm ls -g`, `uv tool list` | generated Brewfile through `brew bundle install` (adopt; only the repository's own tap is marked trusted); App Store through `sudo mas install`, or `mas get` for a free app that is not yet among the Apple Account's purchases, in a terminal |
| `services` | names of formulae whose service should run, labels of launch agents | `brew services list`, `launchctl print` | `brew services start`, or `launchctl bootstrap` for a launch agent; only in your own account and only while you are logged in, never by the agent |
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

Casks of your own with a fixed version, such as one for an app whose license
covers only one major version, live under `Casks/` in the repository.
`[tap] name = "me/mac"` turns the repository into a Homebrew tap,
`heimr cask pin nova 12.4` writes such a cask from the official one, and
`brew bundle` installs it through the generated Brewfile.

The nine [package sources](docs/package-sources.md) differ in what `upgrade`,
`search` and `prune` can do with them.

## Commands

| Command | What it does |
|---|---|
| `heimr status` | repo, Mac and last-synced value per entry, with a suggestion |
| `heimr diff` | the differing values in full |
| `heimr apply` | makes the Mac match the repo where the repo changed |
| `heimr undo` | takes back what an apply changed on this Mac |
| `heimr capture` | writes this Mac's side into the repo where the Mac changed |
| `heimr record` | snapshots every preference domain while you flip a switch and shows the key that moved |
| `heimr add`, `remove`, `set`, `dock`, `files` | change the repository from the command line |
| `heimr import` | takes over the packages and services of a Brewfile |
| `heimr services` | lists services in the repository, and starts or stops them on this Mac |
| `heimr default-app` | lists and changes which app opens web pages, mail, links and kinds of files |
| `heimr upgrade` | updates Homebrew packages, App Store apps, tools from cargo, Go, npm and uv, VS Code extensions, rustup toolchains and heimr itself |
| `heimr prune` | removes packages the repo does not list, with a preview first |
| `heimr commit`, `sync` | commit with a generated message, and combine with the other Macs' commits |
| `heimr agent` | unattended runs on this Mac |
| `heimr fleet`, `remote` | other Macs, through signed requests in the repository or over SSH |
| `heimr uninstall` | takes heimr off a Mac and leaves its settings and packages as they are |

Most commands take an area and a filter. The filter can be an entry id
(`com.apple.dock/tilesize`), a domain or folder above it, a word from the
entry's label or a package's own name. With `heimr capture dock` you work on
the `dock` area alone, and with `heimr apply com.apple.dock/tilesize` on a
single key. `heimr --help` lists every command, and `heimr <command> --help`
explains one.

## Install

heimr is tested on macOS 26 and 27 with Apple silicon and on macOS 15 and 26
with Intel. On an Intel Mac,
[Homebrew may have to build packages itself](docs/packages.md#intel-macs), and
its installer refuses to run there.

```bash
brew install SveWro/tap/heimr
```

Homebrew asks once whether to trust the formula and installs the release
binary for Apple silicon or Intel. From then on `heimr upgrade` updates heimr
like every other formula. Without Homebrew, the installer script fetches the
same release binary:

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/SveWro/heimr/releases/latest/download/heimr-installer.sh | sh
```

The script puts heimr into Cargo's `bin` folder, `~/.cargo/bin` unless
`CARGO_HOME` says otherwise. `heimr upgrade` cannot update a copy installed
this way, so run the line again for a newer release; `heimr doctor
--interfaces` points this out.

You can also build it with your own Rust toolchain, from crates.io or from the
repository:

```bash
cargo install --locked heimr
cargo install --git https://github.com/SveWro/heimr --locked heimr
```

crates.io has no signatures, so a copy from there updates like any other crate.
A copy built with `--git` updates itself only to a release or commit signed by a
key that `heimr release trust` named [on this Mac](docs/upgrading.md).

## First steps

```bash
heimr init --new
heimr status
heimr capture packages
heimr record
heimr commit
```

`init --new` starts a repository in `~/.config/heimr/repo`, and `status` compares
it with this Mac. `capture packages` takes over what Homebrew has installed.
`record` finds the key behind a switch in System Settings, and `commit` checks
the configuration and commits it.

[Getting started](docs/getting-started.md) goes through this on two new Macs,
with the output of every step, and [Everyday use](docs/everyday.md) covers what
comes after. If you already have a config repository, `heimr init <git url>`
clones it, and `heimr plan --all` shows what it would change on this Mac.

`status`, `diff` and `plan` only read the Mac and update the local state
file, and `search`, `check` and `config` change nothing. `capture`, `record`
and `docs` write into the repo. `apply` asks before it writes to the Mac and
never runs `sudo` outside a terminal. If you want to look around first, use a
throwaway repo and pass `--state ~/heimr-test/state.json`; keep the state file
in a folder only you can write to. `apply` still changes the real Mac.

heimr reads `HEIMR_REPO` (repository path), `HEIMR_MACHINE` (machine name
instead of the computer name), `HEIMR_STATE` (state file) and `HEIMR_HOME`.
`HEIMR_HOME` replaces your home folder wherever heimr builds a path, which
covers the `files` area, the state file, the agent's logs, policy and
LaunchAgent, the wallpaper folder, the Homebrew index and every `~`.
`defaults`, the Dock, the menu bar, the desktop picture and Homebrew still act
on the real Mac, so `HEIMR_HOME` is meant for tests and is dangerous for
anything else.

## Documentation

The same pages are on [heimr.sh/docs](https://heimr.sh/docs/), with a search.

| Page | Content |
|---|---|
| [Getting started](docs/getting-started.md) | two new Macs from the first command to the same setup, with pictures |
| [Everyday use](docs/everyday.md) | changes in both directions, conflicts, removing and updating programs |
| [Coming from another tool](docs/coming-from.md) | taking over a Brewfile and the files of stow, chezmoi or a bare repository |
| [heimr next to other tools](docs/other-tools.md) | using Ansible, pyinfra, chezmoi or home-manager alongside heimr |
| [Undo an apply](docs/undo.md) | getting back what a file, setting or the Dock was before |
| [Example configurations](docs/examples.md) | six small files for typical Macs, each tried on a new Mac |
| [Troubleshooting](docs/troubleshooting.md) | what common messages mean and how to go on |

What heimr manages:

| Page | Content |
|---|---|
| [Packages](docs/packages.md) | installing programs, also on one Mac only, and keeping them up to date |
| [Services](docs/services.md) | services of Homebrew formulae and your own launch agents, which run in the background |
| [Default apps](docs/default-apps.md) | which app opens web pages, mail, links and kinds of files |
| [Settings](docs/settings.md) | finding, changing and resetting the settings of macOS and of apps |
| [Dotfiles](docs/dotfiles.md) | files from your home folder, their permissions, references to secrets, and what heimr refuses |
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
| [The agent](docs/agent.md) | letting heimr run in the background |
| [Remote control](docs/fleet.md) | one Mac asking others to apply the repository, also many at once |
| [Macs of several owners](docs/projects.md) | one repository for each owner, picked by name, and what all of them share |
| [Macs without a display](docs/headless.md) | racks, FileVault over SSH, restarts |
| [Agent security](docs/agent-security.md) | the checks before an unattended run, and signed commits |
| [Remote control security](docs/remote-security.md) | the keys, and what a Mac checks before it obeys |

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

[SECURITY.md](SECURITY.md) says how to report a vulnerability.

## Not built yet

heimr does not yet check signed commits beyond `git verify-commit`. The order of
Control Center items is missing because macOS keeps it where other programs
can't reach it. `heimr login-items` shows the login items, and heimr doesn't
change them.

Remote control through the repository is built (see
[docs/fleet.md](docs/fleet.md)), and the `--ssh` forms of the fleet commands
reach other Macs through an ordinary login with a full shell. With `--direct`,
a request goes to the other Mac at once, over an SSH key that can start nothing
but heimr there. A push through ntfy that makes the agent fetch new requests
right away is not built. Without `--direct`, heimr polls for them once a minute.

## Name

The name is Old Norse *heimr*, which means home or world, as in Álfheimr and
Jötunheimr.

## License

Copyright (C) 2026 Sven Wroblewski

heimr is free software under the GNU General Public License, version 3 only.
You may use, study, change and share it, and a changed version you pass on
stays under the same license. See [LICENSE](LICENSE).

heimr comes without any warranty. It installs and removes software, changes
settings and writes files on your Macs, as your repository and your commands
tell it to, and you use it at your own risk. Keep a current backup of each Mac
and read what heimr is about to do before you let it go ahead. As far as the
applicable law allows, sections 15 and 16 of the license exclude any warranty
and any liability for damage from using heimr, lost data included.

The heimr program also contains Rust crates by other authors. Each of them is
available under the MIT license, and heimr uses them on those terms.
[THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES) holds their copyright lines and
license texts and is part of every release archive.
