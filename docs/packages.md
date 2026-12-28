# Packages

heimr installs software through Homebrew and keeps the list in `heimr.toml`.
App Store apps and tools from Cargo, Go, npm and uv can be on it too.

## Take over what is installed

On a Mac you already use, `heimr capture packages` shows everything it finds:

```console
$ heimr capture packages
> on   packages  formula jq              shared  installed but not in the repo
  on   packages  formula tree            shared  installed but not in the repo
  on   packages  Homebrew app rectangle  shared  installed but not in the repo
  on   packages  Homebrew app stats      shared  installed by hand and not in the repo
```

Switch off what you don't want with the space bar and press Return. The rest is
now in the repository:

```toml
[packages]
formulae = ["jq", "tree"]
casks = ["rectangle", "stats"]
```

A formula is a command-line tool or library, and a cask is an app or a font.

Stats was downloaded from its website. The next `heimr apply packages` lets
Homebrew take that copy over, and it gets updates like the others from then on.
Your terminal needs a permission for this, under System Settings, Privacy &
Security, App Management. Without it, heimr
[leaves the app alone](troubleshooting.md#homebrew-cant-take-over-an-app).

## Take over a Brewfile

`heimr import` reads a Brewfile and writes what it lists to `heimr.toml`:

```console
$ heimr import ~/Brewfile
LINE  TYPE     NAME        DETAIL               THIS MAC
   1  tap      acme/tools  —                    not installed
   3  formula  redis       —                    installed
   3  service  redis       starts at login
   4  cask     rectangle   —                    installed
   5  cask     stats       into ~/Applications  not installed
   6  mas      Keynote     App Store 361285480  installed

already in the repo for shared: jq
line 7 is left out: brew "mysql" if OS.linux?
  it only counts under a condition, and heimr runs no Ruby to find out
warning: Homebrew runs code from the tap acme/tools when it installs from there;
         heimr trusts no tap for you, so look at what they offer first

~ Write 6 entries to shared? y yes, n no (no) y
```

Without a name it takes `Brewfile` in the current folder,
`~/.homebrew/Brewfile`, `~/.Brewfile` or `~/.config/homebrew/Brewfile`, and says
which one it reads. A file that `HOMEBREW_BUNDLE_FILE`,
`HOMEBREW_BUNDLE_FILE_GLOBAL` or `XDG_CONFIG_HOME` points Homebrew to counts
before the ones in your home folder. `--to here` writes to this Mac's section
instead of the list for all Macs. Nothing is installed until you run `apply`.

A Mac without a Brewfile can write one and hand it over at once:

```bash
brew bundle dump --file=- | heimr import - --yes
```

A Brewfile is a Ruby program, and heimr never runs it. It reads the plain
lines with `tap`, `brew`, `cask`, `mas`, `vscode`, `go`, `cargo`, `uv` and `npm`. Lines
in a condition or a loop and lines that put a name together from a variable are
listed with their number and left out, and so are entries heimr does not manage,
such as `flatpak`. `restart_service` and `start_service` put the formula on the
list under [`[services]`](services.md). The version of a Go or npm entry is
dropped, because heimr installs the current one.

What the list already has stays as it is. When the Brewfile names another
folder for an app or another address for a tap, heimr says so and changes
nothing. An address with a login in it is stored without the login.
[Coming from another tool](coming-from.md) also covers dotfiles.

## Find and add a program

```console
$ heimr search ripgrep
SOURCE         NAME         VERSION  PUBLISHER              DESCRIPTION                STATE  NOTES
Homebrew tool  ripgrep      16.0.0   github.com/BurntSushi  Search tool like grep an…  —      rg
Homebrew tool  ripgrep-all  0.10.10  github.com/phiresky    Wrapper around ripgrep t…  —      rga +3

$ heimr add ripgrep
✓ Added formula ripgrep to shared in heimr.toml.

$ heimr apply packages
AREA      ENTRY            CHANGE
packages  formula ripgrep  install from Homebrew

~ Apply 1 change? y yes, n no (no) y
```

`add` changes only the list. Nothing is installed until you run `apply`, on
this Mac or on another one after `heimr sync`. A program you typed into
`heimr.toml` yourself is `new`, and `apply` takes it when you name it, as in
`heimr apply packages ripgrep`.

`heimr add nova --type cask --appdir '~/Applications'` installs the app in that
folder instead of `/Applications`.

An App Store app is added with its id, which `heimr search` shows:
`heimr add Keynote --mas 361285480`. If nobody is signed in to the App Store when
`apply` installs it, macOS opens this window and heimr waits:

![A macOS window titled Sign in to download from the App Store, with a field for the Apple Account](images/app-store-sign-in.png)

Cancel it to leave the App Store apps out. The other packages are installed
anyway.

## Install something on one Mac only

```bash
heimr add firefox --to here
```

The other way round, a program can be on the list for all Macs and missing on
one. Uninstall it there and capture that:

```console
$ brew uninstall tree
$ heimr capture packages tree --to here
formula tree: still listed in a lower layer, excluded in machine:Studio with
  "-tree"

✓ 1 entry written to ~/.config/heimr/repo.
```

Both end up in the section of this Mac:

```toml
[machine.Studio.packages]
casks = ["firefox"]
formulae = ["-tree"]
```

## Remove a program

```console
$ heimr remove jq
what is installed stays installed; heimr status shows it as not in the repo
  from now on

✓ Removed formula jq from shared in heimr.toml.

$ heimr prune
formulae  oniguruma, jq

Preview only; nothing was removed.
```

`heimr prune --yes` uninstalls what the preview lists. It includes libraries
that only came along with a removed program, here oniguruma. With a name, as in
`heimr prune jq --yes`, it removes only that package. Apps you installed by
hand are left alone unless you name them.

If a formula runs as a [service](services.md), because you started it with
`brew services start`, `prune` stops the service and removes its start at login
before it uninstalls the formula. The preview names these services. If one does
not stop, nothing is removed. heimr never stops a service of root, which was
started with `sudo`. It shows you the command for it and removes nothing until
the service is stopped. Homebrew may then still be unable to remove the formula,
because `sudo brew services` gave some of its files to root. heimr shows the
command that Homebrew names for this.

To keep a program without listing it, put it on the ignore list. heimr then no
longer mentions it, and `prune` keeps it:

```console
$ heimr ignore rectangle
✓ shared now ignores cask rectangle: heimr status leaves that out, and heimr
  prune keeps it.
```

In `heimr.toml` this is the list `ignore`:

```toml
[packages]
ignore = ["rectangle"]
```

This works for every kind of package `heimr status` shows. An App Store app goes
by its name or its id, and heimr writes the id. `--to here` ignores the program on
this Mac only. The list holds bare names, so `docker` covers the formula and the
cask. A package that is also listed for a Mac stays managed there.

`heimr unignore rectangle` takes it off again. If the name comes from a layer
below, for example with `heimr unignore rectangle --to here` when all Macs ignore
it, heimr writes `"-rectangle"`, which takes the name off the list for this Mac.
When another entry still covers the package, such as the id of an app you named by
its title, heimr tells you which one.

## Update everything

`heimr upgrade` fetches the newest versions, shows what is behind and asks:

```console
$ heimr upgrade
ENTRY                     INSTALLED  AVAILABLE
formula svewro/tap/heimr  0.3.0      0.3.1

~ Upgrade 1 package? y yes, n no (no) y
```

This covers every source in the table [below](#all-sources) and Rust toolchains.
`heimr upgrade --except docker-desktop` leaves one out, and `heimr upgrade npm`
updates [one source](package-sources.md) only.
A crate keeps the features, profile and target it was installed with. A program
you left out with `cargo install --bin` stays out as long as Cargo still has the
source of the installed version. If a program you chose needs another feature in
the new version, heimr turns that feature on and says so. If a new program
arrives with a crate, heimr names it and the command that removes it.
`heimr status --outdated` goes by what Homebrew last fetched and can miss a
version that came out today.

VS Code doesn't say beforehand whether an extension has a newer version. heimr
lists such extensions under the table, has VS Code look once you agree, and then
shows which ones changed.

A tool from Go, npm or uv, or an extension, stays at its version when the
repository names one, as in `typescript@5.8`. heimr compares names and not
versions, so the entry never counts as installed: `heimr apply` offers it again
each time and installs that version. `heimr status` also shows `typescript` as
not in the repo, and `heimr prune` keeps it. For uv there is a better way:
install the tool once with `uv tool install 'ruff==0.6.9'` and list it as
`ruff`. `heimr upgrade` respects that pin. In VS Code, pin the version of an
extension in the editor.

## Intel Macs

Homebrew no longer makes ready-built packages for Intel. Many still have an older
one, and the others are built on your Mac. `heimr upgrade` can then take a long
time. Update single programs by name, as in `heimr upgrade jq`, or answer `p`
to pick a few. Apps aren't affected. Homebrew plans to stop working on Intel Macs
in September 2027 or later.

The installer from brew.sh has refused Intel Macs since September 2026. A
Homebrew that is already there keeps working. On an Intel Mac without one,
`heimr bootstrap` leaves Homebrew out, and heimr still looks after settings, the
Dock and dotfiles. The [installer script](upgrading.md) brings heimr itself.
Switch the packages off in the section of that Mac:

```toml
[machine.Laptop]
manage = { packages = false }
```

If you want Homebrew there anyway, the last version of its installer that knows
Intel is still in Homebrew's repository. Homebrew doesn't maintain it anymore:

```bash
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/7a133dcc74051ee4efc79467ed215dfedf45aea2/install.sh)"
```

## Use a tap

Some programs live in a repository outside Homebrew, called a tap. Add them
with their full name and say whether they are a formula or a cask:

```console
$ heimr add hashicorp/tap/terraform --type formula
also listed the tap hashicorp/tap in shared, so every Mac gets
  hashicorp/tap/terraform from the same place

✓ Added formula hashicorp/tap/terraform to shared in heimr.toml.
```

When the tap isn't on GitHub, heimr also writes its address, without a login or
token in it. If the address still holds a value heimr knows as a secret,
`heimr add` and `heimr capture` list neither the tap nor the package and say
why.

Homebrew installs nothing from a tap until you trust it, and that happens
once on each Mac. Look at what the tap offers, then run:

```bash
brew trust --tap hashicorp/tap
heimr apply packages
```

## All sources

| Source | List | Add with | Updated by `heimr upgrade` |
|---|---|---|---|
| Homebrew tools | `formulae` | `heimr add jq` | yes |
| Homebrew apps and fonts | `casks` | `heimr add firefox` | yes |
| App Store | `appstore` | `heimr add Keynote --mas 361285480` | yes |
| Cargo | `cargo` | `heimr add hexyl --type cargo` | yes |
| VS Code extensions | `vscode` | `heimr add editorconfig.editorconfig --type vscode` | yes |
| Go | `go` | `heimr add github.com/rakyll/hey --type go` | yes |
| npm | `npm` | `heimr add cowsay --type npm` | yes |
| uv | `uv` | `heimr add pycowsay --type uv` | yes |

Homebrew installs Go, Node, Rust or uv when a tool on the list needs it. The
sources [differ in a few details](package-sources.md).
