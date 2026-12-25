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
Homebrew take that copy over, so that it gets updates like the others.
[Troubleshooting](troubleshooting.md#homebrew-cant-take-over-an-app) explains
what to do when that fails.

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
this Mac or on another one after `heimr sync`.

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

$ heimr prune
formulae  oniguruma, jq

Preview only; nothing was removed.
```

`heimr prune --yes` uninstalls what the preview lists. It includes libraries
that only came along with a removed program, here oniguruma. With a name, as in
`heimr prune jq --yes`, it removes only that package. Apps you installed by
hand are left alone unless you name them.

To keep a program on this Mac without listing it for the others, put it under
`ignore`. heimr then no longer mentions it, and `prune` keeps it:

```toml
[packages]
ignore = ["rectangle"]
```

## Update everything

`heimr upgrade` fetches the newest versions, shows what is behind and asks:

```console
$ heimr upgrade
ENTRY                     INSTALLED  AVAILABLE
formula svewro/tap/heimr  0.3.0      0.3.1

~ Upgrade 1 package? y yes, n no (no) y
```

This covers Homebrew, the App Store, Cargo crates and Rust toolchains.
`heimr upgrade --except docker-desktop` leaves one out.
`heimr status --outdated` goes by what Homebrew last fetched, so it can miss a
version that came out today.

## Intel Macs

Homebrew no longer makes ready-built packages for Intel. Many still have an older
one, and the others are built on your Mac. `heimr upgrade` can then take a long
time, so update single programs by name, as in `heimr upgrade jq`, or answer `p`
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

Homebrew installs nothing from a tap until you trust it, and that happens once
on each Mac. Look at what the tap offers, then run:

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
| VS Code extensions | `vscode` | `heimr add editorconfig.editorconfig --type vscode` | no |
| Go | `go` | `heimr add github.com/rakyll/hey --type go` | no |
| npm | `npm` | `heimr add cowsay --type npm` | no |
| uv | `uv` | `heimr add pycowsay --type uv` | no |

heimr installs Go, Node, Rust or uv when a tool on the list needs it.
[Package sources](package-sources.md) has the details for each source.
