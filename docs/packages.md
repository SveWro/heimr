# Packages

heimr installs software through Homebrew and keeps the list of packages in
`heimr.toml`. Besides formulae and casks, the list can contain App Store apps
and tools from Cargo, Go, npm and uv.

## Take over what is installed

On a Mac that is already in use, `heimr capture packages` lists the installed
packages that the repository does not contain:

```console
$ heimr capture packages
> on   packages  formula jq              shared  installed but not in the repo
  on   packages  formula tree            shared  installed but not in the repo
  on   packages  Homebrew app rectangle  shared  installed but not in the repo
  on   packages  Homebrew app stats      shared  installed by hand and not in the repo
```

The space bar deselects entries that are not wanted, and Return confirms the
selection. The remaining entries are written to the repository:

```toml
[packages]
formulae = ["jq", "tree"]
casks = ["rectangle", "stats"]
```

A formula is a command-line tool or a library, and a cask is an app or a font.

In this example Stats had been downloaded from its website. With the next
`heimr apply packages`, Homebrew takes over this copy, which is then updated
in the same way as the other packages. For this purpose the terminal requires
a permission in System Settings under Privacy & Security, App Management.
Without it, heimr [leaves the app
unchanged](troubleshooting.md#homebrew-cannot-take-over-an-app).

## Take over a Brewfile

`heimr import` reads a Brewfile and writes its entries to `heimr.toml`:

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
         heimr trusts no tap automatically, so check the contents first

~ Write 6 entries to shared? y yes, n no (no) y
```

If no file is given, `Brewfile` in the current folder, `~/.homebrew/Brewfile`,
`~/.Brewfile` or `~/.config/homebrew/Brewfile` is used, and the name of the
file is shown. A file that is configured for Homebrew with
`HOMEBREW_BUNDLE_FILE`, `HOMEBREW_BUNDLE_FILE_GLOBAL` or `XDG_CONFIG_HOME`
takes precedence over those in the home folder. With `--to here` the entries
are written to the section of this Mac instead of the list for all Macs.
Nothing is installed until `apply` is run.

On a Mac without a Brewfile, one can be generated and imported in a single
step:

```bash
brew bundle dump --file=- | heimr import - --yes
```

A Brewfile is a Ruby program, which heimr does not execute. Only plain lines
with `tap`, `brew`, `cask`, `mas`, `vscode`, `go`, `cargo`, `uv` and `npm` are
read. Lines in a condition or a loop, lines that construct a name from a
variable, and entries that heimr does not manage, such as `flatpak`, are
listed with their number and omitted. `restart_service` and `start_service`
add the formula to the list under [`[services]`](services.md). The version of
a Go or npm entry is discarded, because heimr installs the current one.

Existing entries of the list are not changed. If the Brewfile gives a
different folder for an app or a different address for a tap, heimr reports
the difference and keeps the existing value. An address that contains a login
is stored without the login. The transfer of dotfiles is covered in [Coming
from another tool](coming-from.md).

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

`add` changes only the list. The program is installed when `apply` is run, on
this Mac or on another one after `heimr sync`. A program that was entered in
`heimr.toml` by hand is `new` and is applied by naming it, as in `heimr apply
packages ripgrep`.

With `--appdir`, an app is installed in a folder other than `/Applications`, as
in `heimr add nova --type cask --appdir '~/Applications'`.

An App Store app is added with its id, which is shown by `heimr search`, as in
`heimr add Keynote --mas 361285480`. If no user is signed in to the App Store
when `apply` installs the app, macOS opens the following window, and heimr
waits:

![A macOS window titled Sign in to download from the App Store, with a field for the Apple Account](images/app-store-sign-in.png)

If the window is cancelled, the App Store apps are omitted. The other packages
are installed nevertheless.

## Install something on one Mac only

```bash
heimr add firefox --to here
```

Conversely, a program can be listed for all Macs and be excluded on one. For
this purpose it has to be uninstalled there, and the change has to be captured:

```console
$ brew uninstall tree
$ heimr capture packages tree --to here
formula tree: still listed in a lower layer, excluded in machine:Studio with
  "-tree"

✓ 1 entry written to ~/.config/heimr/repo.
```

Both changes are written to the section of this Mac:

```toml
[machine.Studio.packages]
casks = ["firefox"]
formulae = ["-tree"]
```

## Remove a program

```console
$ heimr remove jq
what is installed remains installed; heimr status shows it as not in the repo
  from now on

✓ Removed formula jq from shared in heimr.toml.

$ heimr prune
formulae  oniguruma, jq

Preview only; nothing was removed.
```

`heimr prune --yes` uninstalls the packages listed in the preview. These
include libraries that were installed only as a dependency of a removed
program, in this example oniguruma. If a name is given, as in `heimr prune jq
--yes`, only this package is removed. Apps that were installed by hand are not
removed unless they are named.

If a formula runs as a [service](services.md), because it was started with
`brew services start`, `prune` stops the service and removes its start at
login before it uninstalls the formula. These services are listed in the
preview. If one of them does not stop, nothing is removed.

A service of root, which was started with `sudo`, is never stopped by heimr.
The command that stops it is shown, and nothing is removed until the service
has been stopped. Homebrew may still be unable to remove the formula
afterwards, because `sudo brew services` assigns some of its files to root. In
this case heimr shows the command that Homebrew suggests.

A program that should be kept without being listed is added to the ignore
list. It is then no longer reported, and `prune` keeps it:

```console
$ heimr ignore rectangle
✓ shared now ignores cask rectangle: heimr status leaves that out, and heimr
  prune keeps it.
```

In `heimr.toml` these names are stored in the list `ignore`:

```toml
[packages]
ignore = ["rectangle"]
```

This applies to every kind of package that `heimr status` shows. An App Store
app can be given by its name or its id, and heimr stores the id. With `--to
here` the program is ignored on this Mac only. Since the list contains names
without a type, `docker` covers both the formula and the cask. A package that
is also listed for a Mac remains managed there.

`heimr unignore rectangle` removes the name from the list. If the name
originates from a layer below, for example when all Macs ignore it and `heimr
unignore rectangle --to here` is run, heimr writes `"-rectangle"`, which
removes it for this Mac. If another entry still covers the package, such as
the id of an app that was given by its title, heimr reports this entry.

## Update everything

`heimr upgrade` queries the newest versions, lists the packages with an update
and asks for confirmation:

```console
$ heimr upgrade
ENTRY                     INSTALLED  AVAILABLE
formula svewro/tap/heimr  0.3.0      0.3.1

~ Upgrade 1 package? y yes, n no (no) y
```

The command covers every source in the table [below](#all-sources) and Rust
toolchains. `heimr upgrade --except docker-desktop` excludes one package, and
`heimr upgrade npm` updates [one source](package-sources.md) only. `heimr
status --outdated` uses the data that Homebrew last fetched, and can therefore
miss a version that was released on the same day.

A crate keeps the features, the profile and the target with which it was
installed. A program that was excluded with `cargo install --bin` remains
excluded as long as Cargo still has the source of the installed version. If a
selected program requires an additional feature in the new version, heimr
enables this feature and reports it. If a crate contains a new program, its
name is shown together with the command that removes it.

VS Code does not report in advance whether a newer version of an extension
exists. heimr lists these extensions below the table, lets VS Code search for
updates after confirmation, and then shows which of them have changed.

A tool from Go, npm or uv, or an extension, is kept at its version if the
repository specifies one, as in `typescript@5.8`. However, heimr compares
names and not versions, so that such an entry is never recognized as
installed. As a consequence, `heimr apply` offers it every time and installs
that version, and `heimr status` shows `typescript` as missing from the
repository, while `heimr prune` keeps it.

For uv this can be avoided by installing the tool once with `uv tool install
'ruff==0.6.9'` and listing it as `ruff`, since `heimr upgrade` respects this
pin. The version of an extension should be pinned in VS Code itself.

## Intel Macs

Homebrew no longer provides prebuilt packages for Intel. An older prebuilt
version is still available for many packages, and the others are compiled on
the Mac, so that `heimr upgrade` can take a long time. Single programs can be
updated by name, as in `heimr upgrade jq`, or selected by answering the
question with `p`. Apps are not affected. Homebrew plans to end support for
Intel Macs in September 2027 or later.

The installer from brew.sh has rejected Intel Macs since September 2026, while
an existing installation of Homebrew continues to work. On an Intel Mac without
Homebrew, `heimr bootstrap` therefore omits it. Settings, the Dock, dotfiles
and other areas that do not depend on Homebrew can still be managed. heimr
itself is installed with the [installer script](upgrading.md). The packages
have to be switched off in the section of that Mac:

```toml
[machine.Laptop]
manage = { packages = false }
```

The last version of the installer that supports Intel is still available in
the repository of Homebrew, although it is no longer maintained. It can be run
as follows:

```bash
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/7a133dcc74051ee4efc79467ed215dfedf45aea2/install.sh)"
```

## Use a tap

Some programs are distributed in a repository outside Homebrew, which is
called a tap. They are added with their full name and with the type formula or
cask:

```console
$ heimr add hashicorp/tap/terraform --type formula
also listed the tap hashicorp/tap in shared, so every Mac receives
  hashicorp/tap/terraform from the same place

✓ Added formula hashicorp/tap/terraform to shared in heimr.toml.
```

If the tap is not hosted on GitHub, heimr also stores its address, without any
login or token it contains. If the address still contains a value that heimr
knows as a secret, `heimr add` and `heimr capture` list neither the tap nor
the package, and report the reason.

Homebrew installs nothing from a tap until the tap has been trusted, which is
required once on each Mac. The contents of the tap should be examined first.
The following commands then trust it and install the program:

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

If a tool on the list requires Go, Node, Rust or uv, Homebrew installs it. The
differences between the sources are described under [Package
sources](package-sources.md).
