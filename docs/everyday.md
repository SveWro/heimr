# Everyday use

The examples on this page continue with the Macs Laptop and Studio from
[Getting started](getting-started.md). Changes are transferred in two
directions. `capture` writes a change made on the Mac into the repository, and
`apply` writes a change made in the repository to the Mac. `heimr status` shows
for every entry which of the two is required. Changes are exchanged between the
Macs with `heimr commit --push` and `heimr sync`.

## Keep a change made in System Settings

On Studio, the size of the Dock is changed with the slider in System Settings.
Since heimr already manages this key, the change appears in `status`:

```console
$ heimr status defaults
AREA      ENTRY                    STATUS   DETAIL
defaults  com.apple.dock tilesize  capture  mac 76.0, repo 48.0

1 of 2 entries in sync; 1 to capture.
```

The new value is written to the repository with `capture`. If the repository
describes more than one Mac, the command asks to which Macs the value should
apply:

```console
$ heimr capture
AREA      ENTRY                    TARGET
defaults  com.apple.dock tilesize  shared all Macs

~ Write as shown? y yes, h all to this Mac, s all to shared, n no (y)
```

Return accepts the target shown in the table, in this case all Macs. With `h`
the value applies to Studio alone.

Only the keys listed in `heimr.toml` are observed. A setting that is not
listed yet can be found with [`heimr
record`](settings.md#find-the-key-behind-a-switch).

## Undo a change made in System Settings

If the entry is named, `apply` restores the value from the repository:

```console
$ heimr apply defaults com.apple.dock/show-recents
AREA      ENTRY                        CHANGE
defaults  com.apple.dock show-recents  defaults write com.apple.dock show-recents -bool false

~ Apply 1 change? y yes, n no (no) y
```

A change that was made by `heimr apply` itself can be reverted with [`heimr
undo`](undo.md).

## Carry changes to the other Mac

The changes are sent from the Mac on which they were made:

```bash
heimr commit --push
```

`heimr commit` includes `heimr.toml` and the files that heimr manages. All
other files in the repository, for example a README, have to be committed with
git. The commit message is generated, and another one can be given with `-m`,
as in `heimr commit -m "Bigger Dock"`.

On the other Mac, `sync` fetches the new commits and shows their effect on
this Mac. The changes are then made with `apply`:

```console
$ heimr sync
Took 2 new commits from origin/main.

AREA      ENTRY                    STATUS  DETAIL
defaults  com.apple.dock tilesize  apply   repo 76.0, mac 48.0

$ heimr apply
```

Apart from the local copy of the repository and the values stored for the
comparison, `sync` changes nothing on the Mac. If both Macs have new commits,
they are [combined entry by entry](sync.md).

An entry that this Mac has never had, such as a program added on Studio, is
shown as `new`. Since heimr cannot determine whether it is wanted here, `heimr
apply` without arguments omits it, and the entry has to be named:

```console
$ heimr status
AREA      ENTRY       STATUS  DETAIL
packages  formula jq  new     repo present, mac absent

$ heimr apply packages jq
```

`heimr apply --all` takes every entry from the repository at once. This
includes entries that were changed on this Mac and have not been captured,
which are then overwritten. Single entries can be selected by answering the
question with `p`.

## Edit heimr.toml by hand

A line that is added to `heimr.toml` by hand is also `new` on this Mac,
because its value has not been compared there before. It is applied by naming
the entry:

```bash
heimr apply defaults com.apple.dock/autohide
```

If a new value is entered for an entry that was in sync before, the entry is
shown as `apply` and is included in `heimr apply` without arguments.

## Keep something on one Mac

The commands that add, change or capture an entry accept the option `--to
here`:

```console
$ heimr add stats --to here
✓ Added Homebrew app stats to machine:Studio in heimr.toml.
```

The entry is written to the section of Studio and has no effect on Laptop:

```toml
[machine.Studio.packages]
casks = ["stats"]
```

An entry can also be excluded on one Mac. If all Macs except Studio should
have Rectangle, `"-rectangle"` is added to the list, which then reads `casks =
["stats", "-rectangle"]`. A copy of Rectangle that is already installed on
Studio remains until `heimr prune rectangle --yes` is run there. For a group
of Macs, such as those used for work, a [profile](config.md#layers) can be
defined.

## Settle a conflict

A conflict occurs when a value has changed both in the repository and on this
Mac since the two were last in sync. In the following example, the size of the
Dock was reduced for all Macs on Studio, while it was increased by hand on
Laptop:

```text
AREA      ENTRY                    STATUS    DETAIL
defaults  com.apple.dock tilesize  conflict  repo 44.0, mac 72.0
```

Since either value may be the intended one, `apply` and `capture` skip a
conflict until the entry is named. It is resolved with one of the following
commands:

```bash
heimr apply defaults com.apple.dock/tilesize
heimr capture defaults com.apple.dock/tilesize
heimr capture defaults com.apple.dock/tilesize --to here
```

The first command takes the value of the repository. The second writes the
value of this Mac into the repository, where it is valid for all Macs. With
`--to here` both values are kept, and the value of this Mac applies to this Mac
alone.

`heimr diff` shows both values in full, together with the section of
`heimr.toml` from which the entry originates.

## Remove a program

The removal of a program consists of two steps. The first removes it from the
list in the repository, and the second removes it from the Mac:

```console
$ heimr remove ripgrep
shared listed it, so it leaves the list of every Mac
what is installed remains installed; heimr status shows it as not in the repo
  from now on

✓ Removed formula ripgrep from shared in heimr.toml.

$ heimr prune ripgrep --yes
ripgrep removed

✓ Removed 1 package.
```

On other Macs the program remains installed after `heimr sync`, until `heimr
prune ripgrep --yes` is run there as well. Without a name, `prune` covers all
packages that the repository does not list. Apps that were installed by hand
are excluded, as are [sources from which the repository lists
nothing](package-sources.md#what-prune-removes). Without `--yes`, the command
only lists the packages it would remove.

A program that should remain installed without being managed is added to the
ignore list, for example with `heimr ignore docker-desktop`.

## Update programs

```bash
heimr upgrade
```

This command updates Homebrew packages, App Store apps, tools from Cargo, Go,
npm and uv, VS Code extensions, Rust toolchains and heimr itself. The list is
shown before the update, and single entries can be selected with `p`. `heimr
status --outdated` lists the available updates without installing them.

## Manage dotfiles

```bash
heimr files add ~/.zshrc
heimr files add ~/.config/git/ignore
heimr files add ~/.config/nvim
```

heimr stores a copy of each file in `files/home/` in the repository. If the
file in the home folder is edited, `status` shows `capture`, and if the copy
in the repository is edited, it shows `apply`. Different
[permissions](dotfiles.md#permissions) and [a different file on one
Mac](dotfiles.md#a-different-file-on-one-mac) each require one option.

Private keys, tokens and login files such as `.netrc` are refused. If a file
requires a token, the repository can contain [a
reference](dotfiles.md#files-with-a-secret-in-them) to 1Password or to the
keychain instead of the value.

## Let heimr run in the background

The agent fetches the repository every 15 minutes and applies changes without
confirmation. Since no user examines these changes, they are subject to limits
that are set both in the repository and on the Mac. The repository specifies
the areas that may be applied unattended:

```toml
[automation]
auto_apply = ["defaults", "dock"]
```

Each Mac specifies independently which of these areas it allows:

```bash
heimr agent install --allow defaults,dock
```

A change is applied only if both sides name its area, and only if the value was
in sync on this Mac before. For settings, only the domains of Apple are allowed
unless [others are named](agent.md#allow-settings-of-other-apps). The agent
never installs software. `heimr agent status` shows the [last
run](agent.md#results-of-the-last-run) and the changes that require a decision.
The agent is removed with `heimr agent uninstall`.

It follows that anyone who can push to the repository can change settings on a
Mac with an agent. This can be restricted to [signed
commits](agent-security.md#signed-commits).

## A page that lists everything

`heimr docs` generates `docs/catalog.md`, a page that lists the machines,
packages, settings and files from `heimr.toml` and that can be read on the Git
host. Once the page exists, `heimr commit` updates it. `heimr docs --check`
changes nothing and returns exit code 2 if the page is out of date.
