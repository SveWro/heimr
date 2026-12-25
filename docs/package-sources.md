# Package sources

heimr takes packages from nine sources, and they differ in what `search`,
`upgrade` and `prune` can do with them. [Packages](packages.md) shows the
everyday commands.

## Names in the file and on the command line

Every source has a list in `heimr.toml` and a kind. The kind is what you write
after `--type`, and it is also part of an entry's id, such as `cask/firefox` or
`mas/497799835`.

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

## How packages are installed

`heimr apply` writes a Brewfile and hands it to `brew bundle install`. That
covers Homebrew, VS Code, Cargo, Go, npm and uv. heimr adds Go, Node, Rust, uv
or Visual Studio Code first when something on the list needs it.

App Store apps go through `mas` with administrator rights, so heimr installs
them only in a terminal. A free app that isn't among the purchases of your Apple
Account yet is added to them.

## How they are updated

`heimr upgrade` covers Homebrew, the App Store and Cargo, as well as Rust
toolchains and heimr itself. VS Code extensions and the tools from Go, npm and
uv are updated by their own programs.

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

## What prune removes

`heimr prune` removes the Homebrew packages your repository doesn't list. For
the App Store, VS Code, Go, npm and uv it does the same once the repository
lists at least one package from that source, and otherwise it leaves the source
alone and says so. Cargo crates always stay, and `cargo uninstall` removes them.

These are kept as well:

- everything under `ignore`
- heimr itself and `mas`
- the tools a listed package needs, such as Rust for a crate or Node for npm
- apps you installed by hand, unless you name one, which then goes to the Trash

`heimr prune <name>` removes a single package from any source except Cargo. A
`prune` also runs `brew cleanup`, which deletes old versions and the download
cache.

## Taps and trust

Homebrew asks you to trust a tap on each Mac before you install from it. Until
then, `heimr apply` and `heimr upgrade` leave its packages out and name the
command that trusts it, `brew trust --tap <tap>`. heimr never trusts a tap on
its own. The only exception is the tap that is your own repository, as long as
it comes from the repository's own remote. A tap with a `url` under `[tap]`
needs your trust as well.

`heimr apply` adds only the taps it needs for the packages it installs. A tap
you removed on this Mac stays away until you apply it by name.

## Casks of your own

A folder `Casks` in your repository can hold casks that Homebrew doesn't have,
or an older version of one. `[tap] name = "me/mac"` makes the repository a tap,
and `heimr cask pin` writes a cask with a fixed version from the official one:

```bash
heimr cask pin nova 12.4
heimr cask list
```

That helps with an app whose license covers only one major version. Homebrew
reads the casks from the pushed repository, so run `heimr commit --push` before
you apply.
