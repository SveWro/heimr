# heimr.toml

`heimr.toml` has layers. The shared layer applies to every Mac and is the
lowest, and its sections carry no prefix, as in `[packages]` or `[dock]`.
Profiles (`[profile.<p>]`) sit above it in the order the machine lists them,
and the machine's own section (`[machine.<m>]`) is the highest. A higher
layer adds to the ones below it or overrides them, and `"-name"` removes an
entry from a lower layer. A profile that a machine lists twice counts where
it is listed last, and `check` reports it.
[examples/heimr.toml](../examples/heimr.toml) shows every section, and
[Example configurations](examples.md) has small files to start from.

## Keys

Every layer (the shared layer, `[profile.<p>]`, `[machine.<m>]`) takes these:

| Key | Meaning |
|---|---|
| `packages` | `taps` (names; `trusted` on a tap has no effect, Homebrew asks on each Mac), `formulae`, `casks` (names or `{ name, appdir }`), `appstore` (`{ name, id }`), `vscode`, `cargo`, `go`, `npm`, `uv`, `ignore` (installed by hand on purpose, kept by `prune`) |
| `defaults."<domain>"`, `defaults_host."<domain>"` | preference keys, per user or `-currentHost` |
| `defaults_reset."<domain>"` | keys that must be absent |
| `defaults_whole."<domain>"` | a plist file in the repo that is the whole domain |
| `apps.<name>` | `domain`, `process` (restarted after a change), `launch` (start it when it is not running), `values` |
| `appearance` | `dark`, `auto_switch` (booleans), `accent` (`multicolor`, `graphite`, `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `pink`), `highlight` (a color name or `default`), `icon_theme`, `icon_tint`, `scrollbars` (`WhenScrolling`, `Automatic`, `Always`, or `default`) |
| `menubar` | `hide_extras`, `show_extras` (plain names such as `TimeMachine`; a path is refused) |
| `dock` | `left`, `right`: paths, `~/…`, `spacer`, `spacer:small`, `spacer:flex`, `other:<type>` ([The Dock](dock.md)) |
| `wallpaper` | `{ source = "url", url, sha256 }`, `{ source = "file", path }` (in the repo), `{ source = "system", path }`, `{ source = "path", path }`, each with an optional `title` |
| `terminal` | `plist`, a file in the repo |
| `sudo` | `touch_id = true`; `false` leaves the setting as it is |
| `headless` | `sleep`, `display_sleep`, `disk_sleep` (minutes, 0 never), `wake_on_network`, `restart_after_power_loss`, `remote_login`, `screen_sharing`, `bluetooth_assistant` (booleans), `updates` (`install`, `download`, `notify` or `off`), `auto_login` (an account, or `false`) |
| `files` | `dir` (default `files/home`), `early`, `mode` (`{ ".ssh/config" = "600" }`; no setuid, setgid or sticky bit, and no write permission for group or others) |
| `manage` | `{ <area> = false }` takes an area out completely on every Mac that uses the layer |

`[machine.<m>]` also takes `profiles = [...]` and `ssh = "user@host"`, the
address that `fleet add`, `fleet unlock`, `fleet restart` and the `--ssh`
forms of the other fleet commands use. Those `--ssh` forms and
`fleet restart` connect only to a host already in `known_hosts`. `fleet add`
lets `ssh` ask about an unknown host, and so does the unlock session of
`fleet unlock`, which keeps its host keys in
`~/.ssh/known_hosts.heimr-unlock` ([headless.md](headless.md)).
`[profile.<p>]` takes `ssh` too, as a pattern for every machine of that
profile: with `ssh = "admin@{machine}.local"`, the machine `node-03` is
reached at `admin@node-03.local`. A machine's own `ssh` comes first, and if
several profiles give an address, the one listed last applies.

These sections apply to the whole repository and cannot go inside a profile
or a machine:

| Section | Keys |
|---|---|
| `[tap]` | `name` (the repository as a Homebrew tap, e.g. `me/mac`), `url` (optional; without it the origin remote is used and trusted) |
| `[heimr]` | `requires` (the oldest heimr version this repository works with; [upgrading.md](upgrading.md#a-minimum-version-for-a-config-repository) explains it) |
| `[settings]` | `noise` (domains `record` ignores), `wallpaper_dir` (inside your home, outside `~/Library`, hidden folders and the repository), `wallpaper_max_repo_size` (bytes, default 5242880), `catalog` (default `docs/catalog.md`), `account` (the user name `doctor` expects), `advice` (`false` leaves out the hints after the last line) |
| `[automation]` | `auto_apply` (areas the agent may apply, narrowed by each Mac's policy), `notify` (`ntfy` or `webhook` = URL), `require_signed`, `interval` (seconds), `remote` (the highest mode any Mac takes requests in: `off`, `read`, `settings` or `manage`) |
| `[capture]` | `default` and one key per area: `origin`, `machine` or `shared` |

heimr never overwrites a picture of yours in `wallpaper_dir`. From that
folder it moves only its own older copies, named with their hash, to the
Trash, once no screen or Space shows them.

## Package sources

`[packages]` takes packages from nine sources. Each source has a list in
`heimr.toml` and a kind that the command line, `heimr status` and the entry
ids use, such as `cask/firefox` or `mas/497799835`.

| Source | List in `heimr.toml` | Kind | Read from | `upgrade` | `search` shows it as |
|---|---|---|---|---|---|
| Homebrew taps | `taps` | `tap` | `brew tap` | no | not searched |
| Homebrew formulae | `formulae` | `formula` | `brew info --json` | yes | `Homebrew tool`, or `Homebrew tap` |
| Homebrew casks | `casks` | `cask` | `brew info --json` | yes | `Homebrew app`, `Homebrew font`, `Homebrew tap` or `your repo` |
| App Store | `appstore` | `mas` | `mas list` | yes | `Apple App Store` |
| VS Code extensions | `vscode` | `vscode` | `code --list-extensions` | no | not searched |
| Cargo | `cargo` | `cargo` | `.crates2.json` in Cargo's home folder | yes | not searched |
| Go | `go` | `go` | `go version -m` | no | not searched |
| npm | `npm` | `npm` | `npm ls -g` | no | not searched |
| uv | `uv` | `uv` | `uv tool list` | no | not searched |

The App Store list is the one place where the two names differ. In
`heimr.toml` it is `appstore`, and each entry has a name and an id. On the
command line and in the entry ids the kind is `mas`, after the tool heimr
drives, and the id stands in for the name. `heimr add Xcode --mas 497799835`
adds an app by its id, with the name as its display name, and `heimr remove`
takes an App Store app by name or by id.

In tables and messages a cask appears as `Homebrew app iterm2`, or as
`Homebrew font` when its name starts with `font-`. In `heimr.toml` and on the
command line it stays a cask, as in `heimr status packages cask/iterm2`.

`heimr apply` installs Homebrew packages, VS Code extensions, cargo crates
and the Go, npm and uv tools through a generated Brewfile and
`brew bundle install`. App Store apps go through `sudo mas install`, or
`sudo mas get` for a free app that is not yet among the Apple Account's
purchases, and only in a terminal. `heimr upgrade` updates Homebrew packages,
App Store apps and cargo crates, together with the rustup toolchains and
heimr itself. heimr installs and removes VS Code extensions, Go, npm and uv
tools, but leaves their updates to `code`, `go`, `npm` and `uv`.

`heimr search` reads Homebrew's index, the taps on this Mac, the
repository's own casks and the App Store. In a terminal, each name from
Homebrew itself or the App Store links to its page there. `Homebrew tool`
also covers the few casks that only bring a command, `Homebrew app` those
that run an installer package, and what fits none of these, such as a screen
saver, shows plain `Homebrew`. `Homebrew tap` is a repository outside Homebrew itself, named in
front of the package, and `your repo` is a cask from your own `Casks/`.

The publisher of an App Store app is the developer the store names. Homebrew
records no publisher, so for its packages heimr shows where the homepage is:
the domain, or the account on a site such as GitHub, as in
`github.com/BurntSushi`. With `--offline`, App Store apps have no publisher.

A package from another source is added by its name and kind, as in
`heimr add ripgrep --type cargo`.

`heimr prune` removes the Homebrew packages that the repository does not
list. From the App Store, VS Code, Go, npm and uv it removes what is not
listed as soon as the repository lists at least one package from that source.
Without one, it leaves the source alone and says so. Cargo crates always stay;
`cargo uninstall` removes them. An app installed by hand goes only when you
name it, and then to the Trash. `heimr prune <name>` works for every source
except Cargo.

`prune` keeps the entries under `ignore`, heimr itself, `mas`, and the tools
the listed packages need: Rust for cargo, Go, Node for npm, uv, and Visual
Studio Code for its extensions. `brew cleanup` also runs, which deletes old
versions and the download cache.

## For this Mac or for all of them

Every command that adds to the repo takes `--to`: `here` (this Mac's
`[machine.<name>]`), `shared` (the layer every Mac uses), `profile:<p>`, and
for the editing commands also `machine:<other>`. `capture` and `record` only
accept layers that apply to the Mac they run on, because they take their
values from that Mac. `unset` removes the key from every layer this Mac uses,
or only from the layer that `--to` names.

Without `--to`, `capture` writes where the entry is defined: a key that
lives in `[machine.Laptop]` stays there, a shared key stays shared, new
entries go to the shared layer. In a terminal, with more than one machine in
the repo, it first lists every entry with its target and asks once: as
shown, everything for this Mac only, everything shared, or cancel.
`heimr diff` shows the layer of each differing entry. `[capture]` sets a
standing target per area, such as `dock = "machine"`, and
`default = "shared"` covers every area without a key of its own. In
`[capture]`, `"machine"` means the same as `--to here`. Where neither the
area's key nor `default` is set, the target is `"origin"`, as described
above.

| | `--to here` | `--to shared` |
|---|---|---|
| preference, app value, appearance | override in the machine layer, the shared value stays | shared value, this Mac's override is removed |
| key deleted on the Mac | `defaults_reset` in the machine layer only | removed from the repo |
| package installed | listed in the machine layer | listed for every Mac |
| package uninstalled | `"-name"` in the machine layer, other Macs keep it | removed from the shared list; another Mac's own list is never touched |
| Dock | that side of the Dock for this Mac, the other side is inherited | shared list; apps this Mac does not have keep their place |
| menu bar extra | shown or hidden for this Mac | for every Mac |
| wallpaper | this Mac | every Mac without its own |
| dotfile | `files/machines/<name>/`, which shadows `files/home/` | `files/home/`, this Mac's copy is removed |
| Terminal, whole domains | a separate file, `name.<machine>.plist` | the shared file, which gets this Mac's whole Terminal set |

Writing to a lower layer also clears the same entry from the layers above it
for this Mac where that is safe for the other Macs, so that the captured value
applies and `status` is in sync afterwards; their own values are left alone
and reported. A layer above the target is cleared only when every other Mac
then keeps its value or gets the captured one, with each Mac's resets and
`"-name"` markers taken into account. If such a layer is kept, a layer above
it on this Mac is cleared when that gives this Mac the captured value, and
left in place otherwise. heimr names each layer it keeps and whether one of
them still decides this Mac's value; when one does, `--to here` changes what
this Mac uses.

Before anything is saved, heimr resolves every captured entry for every Mac
once more. The capture is refused and nothing is written, not even a new
`[machine]` section, when a Mac that does not use the target would get a
different value, when one that uses it would get a value that is neither
this Mac's nor the target's, or when a `--move` would change this Mac's own
value. For this check, heimr ignores a leading `./` in a path, expands `~`
in a home path and judges a file's mode by the layer the file is written to.
Where this Mac has no value, another Mac that ends up without one matches
it, whether the key is reset there or no longer managed. A key missing on
this Mac is recorded as a reset whenever a Mac that uses the target would
otherwise fall back to a lower layer's value. The target gets an app's
domain only when one of its Macs has no domain for that app from any other
layer, and a capture that would move another Mac's app to a different domain
is refused.

A wallpaper file another layer uses is never overwritten. When a capture
gives a layer its first Terminal file, every other Mac that would switch to
that file must already use the file it is built from, or the capture is
refused. heimr writes a capture's files into the repository only after
the new configuration has been parsed and resolved. A file the capture no
longer needs is removed, but not while any layer still points to it. If two
layers name the same Terminal or whole-domain plist, the layer being written
gets a separate file.

`heimr capture dock --to shared --move` moves entries that are already in
sync, for example a Dock that was captured for one Mac and should now be
everyone's. For packages, a move takes them off the layers they came from,
so Macs that do not use the target lose them, and heimr names those Macs.
A plain `--to shared` on an entry that is in sync elsewhere changes nothing
and tells you to add `--move`.

When capture chooses the target, even with `capture --all`, a Mac that is new
to the repo and lacks something (a preference key not set, a package not
installed) records that only for itself, as a reset or an exclusion in its own
`[machine]` layer, and leaves the shared layer as it is. An explicit
`--to shared` or `--to profile:<p>`, or the answer "everything shared",
applies to these entries too and removes them from that layer.

`capture --all` leaves out a file that is new in the repo and lies in a folder
for keys and logins: `.ssh/`, `.gnupg/`, `.aws/`, `.config/gh/`, `.docker/`,
`.kube/` and `Library/Keychains/`. Naming the file captures it. A file that
holds a private key, a login file such as `.netrc` or a token in a known
format is never captured, `files add` refuses it, and `heimr check` reports
it when it is already in the repo.
Without a `[machine]` section, a Mac uses the shared layer and says so, and
`heimr capture --to here` creates its section. A name given with `--machine`
or `HEIMR_MACHINE` has to exist in the repo, except with
`heimr capture --to here`. If you install the agent with such a name, its
LaunchAgent keeps the name.

An area the repo does not describe yet (no `[dock]`, `[appearance]`,
`[menubar]`, `[terminal]` or `wallpaper`) is listed in `status` as unmanaged,
and `heimr capture <area>` adopts what this Mac has; the desktop picture
appears there only when the `wallpaper` formula is installed. Once the repo
describes part of the Dock or the appearance, `status` no longer mentions the
rest. `heimr capture dock` and `heimr capture appearance` still offer it in a
terminal when nothing else is left to capture.

heimr compares a dotfile's mode as well. A changed mode shows up in
`status`; running `apply --all` or naming the file restores it, and
`capture` records it. Files without a declared mode follow the executable
bit of their repo copy: `apply` sets or removes the bit, `capture` takes it
from the Mac, and `status` shows a file whose bit differs from the repo
copy's.

Inside the repository, heimr does not follow a folder that is a symbolic
link, and that includes a layer folder such as `files/machines/Air`. It
skips the files in such a folder with a warning and writes and removes
nothing through the link. When the deciding copy of a file lies behind such
a link, the file shows as not readable, so a copy from a lower layer does
not take its place.

Domains that heimr cannot read show as `unreadable` in `status`, `diff` and
`--json` and are neither compared nor remembered. That includes apps such as
Safari whose settings macOS keeps from a terminal without Full Disk Access. The
same holds for the entries of a package tool that is installed but returns
no list, for example a `mas` that does not answer within a minute; `apply`
and `capture` leave them out until the tool answers. If a package tool is
not installed at all, its list counts as empty, so a first `apply --all`
installs VS Code and then its extensions.

When you name an entry by its full id, the command you run decides it,
whichever side changed. The same goes for a conflict, where both sides
changed: `heimr apply defaults com.apple.dock/tilesize` takes the repo's
value, `heimr capture defaults com.apple.dock/tilesize` this Mac's. A domain
or a folder as the filter (`com.apple.dock`, `.ssh`) only narrows the
command and does not decide an entry for either side. `capture` does not
update the last-synced value; the next `status` does, so a capture you throw
away with `git checkout` keeps the Mac's change pending. Editing another
Mac's layer (`--to machine:Mini`) never touches this Mac's last-synced
values, so a conflict stays visible until it is decided.

## Syncing several Macs

Each Mac commits and pushes with `heimr commit --push` and takes the others'
changes with `heimr sync`. When both sides have new commits, heimr puts this
Mac's commits on top of the others' and combines `heimr.toml` entry by
entry. Two packages added to the same list, a key changed here and another
one there, and a Dock entry added on each of two Macs all end up in the
file. The catalog is generated again instead of being merged. When the same
value changed differently on both sides, or a list was reordered on one side
while the other changed it, heimr changes nothing. It names the key, both
values and the commands to settle it, and your commits stay as they were.
`--prefer remote` or `--prefer local` settles such values for one run. Lists
of packages, Dock entries and menu extras are combined entry by entry,
comments included; a list that is a preference value (under `[defaults]` or
an app's `values`) counts as one value, so two different changes to it are a
conflict. Spacers added at different places all stay, and an entry added on
both sides is kept once. The same reordering on both sides is not a
conflict, even when one side also added entries, but moving an entry the
other side removed or changed is one. Comment lines are compared without
their surrounding whitespace, so re-indenting one or a missing final newline
is not a change. Repeated lines, such as the dividers of a comment banner,
are matched by position, the same line added on both sides appears once, a
line one side deleted stays deleted even when the other side only moved it,
and a comment on a Dock spacer stays with that spacer. With `--prefer`,
`sync` says how many entries it decided. Uncommitted changes are never
rebased, so commit them first.

heimr combines `heimr.toml` itself only while it runs the rebase: it hands
Git a merge driver for that one file on the command line and writes nothing
to `.git/config` or `.gitattributes`, so a `git pull` by hand uses Git's own
merge. If this Mac's commits conflict with the new ones when replayed one at
a time but not when taken together, heimr puts them on top as a single
commit. A push that loses a race against another Mac is combined again and
retried, and a combined configuration that does not load is rolled back.
