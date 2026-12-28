# Package sources

heimr takes packages from nine sources, and they differ in what `search`,
`upgrade` and `prune` can do with them. [Packages](packages.md) shows the
everyday commands.

## Names in the file and on the command line

Every source has a list in `heimr.toml` and a kind. The kind is what you write
after `--type`, and it is also part of an entry's id, such as `cask/firefox` or
`mas/497799835`. `heimr add` takes an App Store app with `--mas` and its id
instead.

| Source | List | Kind | heimr reads it with |
|---|---|---|---|
| Homebrew taps | `taps` | `tap` | `brew tap` |
| Homebrew formulae | `formulae` | `formula` | `brew info --json` |
| Homebrew casks | `casks` | `cask` | `brew info --json` |
| App Store | `appstore` | `mas` | `mas list` |
| VS Code extensions | `vscode` | `vscode` | `code --list-extensions` |
| Cargo | `cargo` | `cargo` | `.crates2.json` in Cargo's home folder |
| Go | `go` | `go` | `go version -m` |
| npm | `npm` | `npm` | `npm ls -g` |
| uv | `uv` | `uv` | `uv tool list` |

Only the App Store has two names. Its list is `appstore`, where each entry has a
name and an id, and its kind is `mas`, after the tool heimr uses for it. The id
then stands in for the name. `heimr add Xcode --mas 497799835` adds an app, and
`heimr remove` takes the name or the id.

In tables a cask appears as `Homebrew app iterm2`, or as `Homebrew font` when
its name starts with `font-`.

When Homebrew renames a listed package or a tap moves it elsewhere, the entry
still counts as installed, and `prune` keeps the package.
`heimr status packages --all` shows the new name and the commands that change
the list. The same goes for another name of a package, such as `node@25` for
`node`, that Homebrew moves on to a newer version, once heimr has seen it in
sync on that Mac.

## How packages are installed

`heimr apply` writes a Brewfile and hands it to `brew bundle install`. That
covers Homebrew, VS Code, Cargo, Go, npm and uv. Homebrew adds Go, Node, Rust,
uv or Visual Studio Code first when something on the list needs it. A Go tool
listed with a version, as in `example.com/hey@v0.1.4`, is the exception: put the
formula `go` on the list too, and the same run installs Go before the tool.
Homebrew leaves a versioned formula from a Brewfile unlinked, so `go@1.24` needs
`brew link go@1.24` once before heimr can use it.

App Store apps go through `mas` with administrator rights, so heimr installs
them only in a terminal. Updating and removing them needs these rights too. A
free app that isn't among the purchases of your Apple Account yet is added to
them.

## How they are updated

`heimr upgrade` covers all of these sources, as well as Rust toolchains and heimr
itself. It takes every installed package, whether the repository lists it or not,
and leaves out what is under `ignore`.

| Source | heimr asks for newer versions with | and updates with |
|---|---|---|
| Homebrew | `brew update` | `brew upgrade` |
| App Store | `mas outdated` | `mas update`, with administrator rights |
| Cargo | the index of crates.io | `cargo install --locked <name>@<version>` |
| Go | `go list -m -json <module>@latest` | `go install <path>@<version>` |
| npm | `npm outdated -g` | `npm install -g <name>@<version>` |
| uv | `uv tool list --outdated` | `uv tool upgrade <name>` |
| VS Code | nothing, since VS Code can't tell | `code --update-extensions`, or `code --install-extension <id> --force` for single ones |
| Rust toolchains | `rustup check` | `rustup update` |

heimr waits up to a minute for a source, depending on which one it is. One that
doesn't answer is left out with a warning, and the others go on. The same
happens when a tool such as npm is installed but doesn't start. The exit code is
then 1, unless the upgrade of the tool itself repairs it and nothing newer turns
up there. If only one npm package or Go module can't be reached, heimr leaves
out that one and updates the rest.

Some packages stay as they are. `heimr upgrade` and `heimr status --outdated`
name them with the reason:

- a Go program built from a folder on this Mac, or one whose file was renamed
- a uv tool that came from a folder, a file or Git
- a linked npm folder, an npm package installed under another name, and one whose
  installed version npm doesn't find in the registry, because it was withdrawn or
  the registry wants a login
- an extension installed from a file, or pinned in the editor
- a Go, npm or uv tool or an extension the repository lists with a version

heimr doesn't look for newer versions of a crate that came from Git or another
registry, except for [heimr itself](upgrading.md#cargo-with-the-repository), and
leaves a crate built from a folder on this Mac alone. It says so only when you
name the crate, as in `heimr upgrade mytool`.

npm doesn't record where a global package came from. heimr therefore asks the
registry for the version you have. A package from Git or a file whose name and
version are also in the registry looks like the published one and is updated. If
the installed version is missing there and a newer one is out, heimr names that
one and the command that installs it.

A Go program keeps the build tags it was built with. A uv tool installed with a
range such as `ruff<0.8` is updated within that range, and heimr can't name the
version beforehand. The same goes for a uv too old to know `--outdated`. An
extension that follows pre-releases could fall back to the stable version when
it is updated alone, so heimr updates it only together with all others.

The name of a source stands for everything from there. `heimr upgrade npm` updates
all npm packages, and `heimr upgrade rustup` all Rust toolchains. The words are
`formula`, `cask`, `mas`, `cargo`, `go`, `npm`, `uv`, `vscode` and `rustup`. A
package of the same name is updated along with them, such as the formula `go` when
Homebrew installed Go. `heimr upgrade formula/go` updates that one alone.
`--except` takes the same words.

## What search covers

`heimr search` looks in Homebrew, in the taps on this Mac, in the casks of your
repository and in the App Store. The first column says where a package comes
from:

| Source | Meaning |
|---|---|
| `Homebrew tool` | a formula, or a cask that only brings a command |
| `Homebrew app` | a cask with an app or an installer |
| `Homebrew font` | a font |
| `Homebrew` | a cask of another kind, such as a screen saver |
| `Homebrew tap` | a package from a tap, with the tap in front of its name |
| `your repo` | a cask from the `Casks` folder of your repository |
| `Apple App Store` | an app from the App Store |

For App Store apps, the publisher is the developer the store names. Homebrew
doesn't record one, so heimr shows where the homepage is, as a domain or an
account such as `github.com/BurntSushi`. With `--offline`, App Store apps have
no publisher.

Packages from Cargo, Go, npm, uv and VS Code aren't searched. Add them with
their name and kind, as in `heimr add hexyl --type cargo`.

heimr shows up to 15 matches from Homebrew and 15 from the App Store.
`--limit 40` shows more, `--formula` only command-line tools and libraries, and
`--cask` only apps, fonts and other casks.

## What prune removes

`heimr prune` removes the Homebrew packages your repository doesn't list. For
the App Store, VS Code, Go, npm and uv it does the same once the repository
lists at least one package from that source, and otherwise it leaves the source
alone and says so. Cargo crates go only by name. A tap you don't list and use
nothing from goes too, although `heimr status` doesn't show it.

These are kept as well:

- everything under `ignore`
- the formula of your [login shell](system.md#login-shell), until you switch to
  another one
- heimr itself and `mas`
- the tools a listed package needs, such as Rust or rustup for a crate, Node in
  any version for npm, or the editor that holds the VS Code extensions
- apps you installed by hand, unless you name one, which then goes to the Trash

`heimr prune <name>` removes a single package from any source, a Cargo crate
with `cargo uninstall` and a tap with `brew untap`. A tap stays as long as the
repository lists a package from it or one is installed, because Homebrew would
uninstall that package together with the tap. You can name the packages and
their tap in one call. The tap then goes last, and only once the packages are
gone. heimr refuses a formula that another installed package needs and names
that package. A `prune` without a name also runs `brew cleanup`, which deletes
old versions and the download cache.

With `--zap`, the leftovers of an app you installed by hand go to the Trash as
well, as far as they are in your home folder. Files that heimr manages stay
there, and so does what another app on this Mac or in its list uses too. For a
cask, Homebrew deletes the leftovers itself, and heimr warns when they include
such files.

## Taps and trust

Homebrew installs nothing from a tap until someone has trusted it on that Mac.
`heimr check` points out which taps are missing that and prints the command
that settles it, usually `brew trust --tap <tap>`. If the address of a tap
holds a login, heimr doesn't print it and has you add the tap first. Until then
`heimr apply` and `heimr upgrade` leave their formulae and casks alone. heimr
never does this on its own. The only exception is the tap that is your own
repository, as long as `[tap]` has no `url`. Homebrew then fetches it from the
copy of the repository on that Mac, which moves only after heimr has checked
the new commits, so signed commits protect your casks as well. The agent,
`heimr sync`, `heimr upgrade` and `heimr apply` for packages set the tap to
that copy, unless you edited files in the tap by hand. A tap with a `url` under
`[tap]` needs your trust, and its casks are outside heimr's checks.

While Homebrew removes packages for `heimr prune`, it forgets what you trusted,
and heimr puts that back at the end. If you interrupt the run, the next heimr
command that changes something does it.

A formula from a tap that lost your trust still counts as installed. Homebrew
doesn't read it any more, though, so `heimr upgrade` and
`heimr status --outdated` name it as not checked, along with the command that
trusts it again. The same goes for an installed cask from such a tap.
`heimr prune` without a name leaves such a formula alone, and with it the
formulae it needs and its tap.

With `HOMEBREW_NO_REQUIRE_TAP_TRUST` set in your shell, Homebrew doesn't ask for
trust, and heimr leaves nothing out because of it. heimr looks for the variable
only there and doesn't read Homebrew's `brew.env`.

`heimr apply` adds only the taps it needs for the packages it installs. A tap
you removed on this Mac stays away until you apply it by name.

## Casks of your own

A folder `Casks` at the top of your repository can hold casks that Homebrew
doesn't have, or an older version of one. `[tap] name = "me/mac"` makes the
repository a tap, and `heimr cask pin` writes a cask with a fixed version from
the official one:

```bash
heimr cask pin nova 12.4
heimr cask list
```

That helps with an app whose license covers only one major version. Homebrew
reads the casks from the commits in your repository, so run `heimr commit`
before you apply.

Macs that already have the cask get a new version you pin with `heimr upgrade`,
since `heimr apply` only installs what is missing. When you move on to the next
major version, take the old cask out with `heimr remove` and uninstall it first.
Both bring the same app, so Homebrew can't install one next to the other.
