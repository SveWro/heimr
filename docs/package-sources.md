# Package sources

heimr supports nine package sources, which differ in the extent to which
`search`, `upgrade` and `prune` support them. The common commands are described
in [Packages](packages.md).

## Names in the file and on the command line

Every source has a list in `heimr.toml` and a kind. The kind is given with
`--type` and is also part of the id of an entry, such as `cask/firefox` or
`mas/497799835`. For an App Store app, `heimr add` uses `--mas` with the id of
the app instead.

| Source | List | Kind | Read with |
|---|---|---|---|
| Homebrew taps | `taps` | `tap` | `brew tap` |
| Homebrew formulae | `formulae` | `formula` | `brew info --json` |
| Homebrew casks | `casks` | `cask` | `brew info --json` |
| App Store | `appstore` | `mas` | `mas list` |
| VS Code extensions | `vscode` | `vscode` | `code --list-extensions` |
| Cargo | `cargo` | `cargo` | `.crates2.json` in the home folder of Cargo |
| Go | `go` | `go` | `go version -m` |
| npm | `npm` | `npm` | `npm ls -g` |
| uv | `uv` | `uv` | `uv tool list` |

Apart from singular and plural, the two names differ only for the App Store.
Its list is `appstore`, in which each entry has a name and an id, and its kind
is `mas`, after the tool that heimr uses for it. In this case the id takes the
place of the name. `heimr add Xcode --mas 497799835` adds an app, and `heimr
remove` accepts the name or the id.

In tables a cask is shown as `Homebrew app iterm2`, or as `Homebrew font` if
its name starts with `font-`.

If Homebrew renames a listed package, or if a tap moves it elsewhere, the entry
still counts as installed, and `prune` keeps the package. `heimr status
packages --all` shows the new name and the commands that change the list. The
same applies if the list contains an alias such as `node@25` for `node`, and
Homebrew no longer uses it for that package after a newer version has appeared.
heimr has to have seen the entry in sync on that Mac before.

## How packages are installed

`heimr apply` generates a Brewfile and passes it to `brew bundle install`,
which covers Homebrew, VS Code, Cargo, Go, npm and uv. If an entry on the list
requires Go, Node, Rust, uv or Visual Studio Code, Homebrew installs it first.
A Go tool that is listed with a version, as in `example.com/hey@v0.1.4`, is an
exception. In this case the formula `go` has to be listed as well, and the
same run installs Go before the tool. Homebrew does not link a versioned
formula from a Brewfile, so that `go@1.24` requires `brew link go@1.24` once
before heimr can use it.

App Store apps are installed by `mas` with administrator rights, and therefore
only in a terminal. Their update and removal require these rights as well. A
free app that is not among the purchases of the Apple Account yet is added to
them.

## How they are updated

`heimr upgrade` covers all of these sources, as well as Rust toolchains and
heimr itself. It includes every installed package, whether or not it is listed
in the repository, except those under `ignore`.

| Source | Newer versions are determined with | Updates are installed with |
|---|---|---|
| Homebrew | `brew update` | `brew upgrade` |
| App Store | `mas outdated` | `mas update`, with administrator rights |
| Cargo | the index of crates.io | `cargo install --locked <name>@<version>` |
| Go | `go list -m -json <module>@latest` | `go install <path>@<version>` |
| npm | `npm outdated -g` | `npm install -g <name>@<version>` |
| uv | `uv tool list --outdated` | `uv tool upgrade <name>` |
| VS Code | not available, since VS Code does not report them | `code --update-extensions`, or `code --install-extension <id> --force` for single ones |
| Rust toolchains | `rustup check` | `rustup update` |

heimr waits up to one minute for a source, depending on its type. A source that
does not respond is omitted with a warning, and the others are processed. The
same applies if a tool such as npm is installed but does not start. In these
cases the exit code is 1, unless the upgrade of the tool itself repairs it and
no newer versions are found there afterwards. If a single npm package or Go
module cannot be reached, heimr omits it and updates the others.

Some packages are not updated. `heimr upgrade` and `heimr status --outdated`
list them with the reason:

- a Go program that was built from a folder on this Mac, or whose file was
  renamed
- a uv tool that was installed from a folder, a file or Git
- a linked npm folder, an npm package installed under another name, and one
  whose installed version is not found in the registry, because it was
  withdrawn or because the registry requires a login
- an extension that was installed from a file or is pinned in the editor
- a Go, npm or uv tool or an extension that the repository lists with a
  version

For a crate from Git or from another registry, heimr does not search for newer
versions, except for [heimr itself](upgrading.md#cargo-with-the-repository). A
crate that was built from a folder on this Mac is not updated either. In both
cases this is reported only if the crate is named, as in `heimr upgrade
mytool`.

npm does not record the origin of a global package. heimr therefore queries the
registry for the installed version. If the name and version of a package from
Git or from a file also exist in the registry, the package cannot be
distinguished from the published one and is updated. If the installed version
is missing there and a newer one is available, heimr shows the newer one and
the command that installs it.

A Go program keeps the build tags with which it was built. A uv tool that was
installed with a range such as `ruff<0.8` is updated within this range, and the
resulting version is not known in advance. The new version is also unknown in
advance if the installed uv is too old to support `--outdated`. An extension
that follows pre-releases could be replaced by the stable version if it were
updated individually, and is therefore updated only together with all others.

The name of a source denotes all packages from this source. `heimr upgrade npm`
updates all npm packages, and `heimr upgrade rustup` all Rust toolchains. The
accepted names are `formula`, `cask`, `mas`, `cargo`, `go`, `npm`, `uv`,
`vscode` and `rustup`. A package with the same name is updated as well, for
example the formula `go` if Go was installed by Homebrew. `heimr upgrade
formula/go` updates only this formula. `--except` accepts the same names.

## What search covers

`heimr search` searches Homebrew, the taps on this Mac, the casks of the
repository and the App Store. The first column shows the origin of a package:

| Source | Meaning |
|---|---|
| `Homebrew tool` | a formula, or a cask that contains only a command |
| `Homebrew app` | a cask with an app or an installer |
| `Homebrew font` | a font |
| `Homebrew` | a cask of another kind, such as a screen saver |
| `Homebrew tap` | a package from a tap, with the tap in front of its name |
| `repository` | a cask from the `Casks` folder of the repository |
| `Apple App Store` | an app from the App Store |

For App Store apps, the publisher is the developer given by the store.
Homebrew does not record a publisher, and heimr therefore shows the location
of the homepage, as a domain or as an account such as `github.com/BurntSushi`.
With `--offline`, App Store apps have no publisher.

Packages from Cargo, Go, npm, uv and VS Code are not included in the search.
They are added with their name and kind, as in `heimr add hexyl --type cargo`.

Up to 15 results from Homebrew and 15 from the App Store are shown. `--limit
40` raises this number, `--formula` restricts the search to command-line tools
and libraries, and `--cask` to apps, fonts and other casks.

## What prune removes

`heimr prune` removes the Homebrew packages that the repository does not list.
For the App Store, VS Code, Go, npm and uv this applies only if the repository
lists at least one package from the source. Otherwise the source is not
changed, which is reported. Cargo crates are removed only by name. A tap that
is not listed and from which nothing is used is removed as well, although
`heimr status` does not show it.

The following packages are kept in addition:

- everything under `ignore`
- the formula of the [login shell](system.md#login-shell), until another shell
  is selected
- heimr itself and `mas`
- the tools that a listed package requires, such as Rust or rustup for a
  crate, Node in any version for npm, or the editor that contains the VS Code
  extensions
- apps that were installed by hand, unless they are named, in which case they
  are moved to the Trash

`heimr prune <name>` removes a single package from any source, a Cargo crate
with `cargo uninstall` and a tap with `brew untap`. A tap is kept as long as
the repository lists a package from it or one is installed, because Homebrew
would uninstall this package together with the tap. The packages and their tap
can be named in one call. The tap is then removed last, and only if none of its
packages is still installed. A formula that is required by another installed
package is refused, and the message names the package that requires it. Without
a name, `prune` also runs `brew cleanup`, which deletes old versions and the
download cache.

With `--zap`, the remaining files of an app that was installed by hand are
moved to the Trash as well, provided that they are located in the home folder.
Files that heimr manages are kept, as are files that another app on this Mac
or on its list also uses. For a cask, Homebrew deletes the remaining files
itself, and heimr prints a warning if they include such files.

## Taps and trust

Homebrew installs nothing from a tap until it has been trusted on that Mac.
`heimr check` reports the taps for which this is missing and prints the
required command, which is usually `brew trust --tap <tap>`. If the address of
a tap contains a login, heimr does not print it, and the tap has to be added
first. Until the tap is trusted, `heimr apply` and `heimr upgrade` omit its
formulae and casks. heimr never grants this trust automatically.

The only exception is the tap that is the repository itself, provided that
`[tap]` has no `url`. Homebrew then fetches it from the copy of the repository
on that Mac. Since this copy is advanced only after heimr has checked the new
commits, the casks are covered by signed commits as well. The agent, `heimr
sync`, `heimr upgrade` and `heimr apply` for packages set the tap to this
copy, unless files in the tap were edited by hand. A tap with a `url` under
`[tap]` has to be trusted by the user, and its casks are not covered by the
checks of heimr.

While Homebrew removes packages for `heimr prune`, it discards the stored
trust, which heimr restores at the end. If the run is interrupted, the trust
is restored by the next heimr command that changes something.

A formula from a tap that is no longer trusted still counts as installed.
However, Homebrew does not read it any longer, and `heimr upgrade` and `heimr
status --outdated` therefore list it as not checked, together with the command
that restores the trust. The same applies to an installed cask from such a
tap. Without a name, `heimr prune` keeps such a formula, the formulae it
requires and its tap.

If `HOMEBREW_NO_REQUIRE_TAP_TRUST` is set in the shell, Homebrew does not
require trust, and heimr omits nothing for this reason. Only the environment
of the shell is considered, and the `brew.env` of Homebrew is not read.

`heimr apply` adds only the taps that are required for the packages to be
installed. A tap that was removed on this Mac is not added again until it is
applied by name.

## User-defined casks

A folder `Casks` at the top level of the repository can contain casks that are
not available from Homebrew, or an older version of an existing one. `[tap]
name = "me/mac"` makes the repository a tap, and `heimr cask pin` derives a
cask with a fixed version from the official one:

```bash
heimr cask pin nova 12.4
heimr cask list
```

This is useful for an app whose license covers only one major version. Since
Homebrew reads the casks from the commits in the repository, `heimr commit`
has to be run before `heimr apply`.

Macs on which the cask is already installed receive a newly pinned version
with `heimr upgrade`, since `heimr apply` only installs missing packages.
Before the next major version is used, the old cask has to be removed with
`heimr remove` and uninstalled. Both casks contain the same app, and Homebrew
cannot install them next to each other.
