# Everyday use

The examples continue with Laptop and Studio from
[Getting started](getting-started.md). Two directions cover most of it:
`capture` writes what you changed on the Mac into the repository, and `apply`
writes what changed in the repository to the Mac. `heimr status` says which of
the two an entry needs. Between the Macs, the repository travels with
`heimr commit --push` and `heimr sync`.

## Keep a change made in System Settings

On Studio, someone drags the slider for the size of the Dock. heimr manages
that key already, so `status` notices:

```console
$ heimr status defaults
AREA      ENTRY                    STATUS   DETAIL
defaults  com.apple.dock tilesize  capture  mac 76.0, repo 48.0

1 of 2 entries in sync; 1 to capture.
```

`capture` takes the new value over. With more than one Mac in the repository,
it asks who the change is for:

```console
$ heimr capture
AREA      ENTRY                    TARGET
defaults  com.apple.dock tilesize  shared all Macs

~ Write as shown? y yes, h all to this Mac, s all to shared, n no (y)
```

Return accepts what the table shows, so the value goes to both Macs. With `h`
it would apply to Studio alone.

heimr watches only the keys in `heimr.toml`. For a setting that isn't in there
yet, use [`heimr record`](settings.md#find-the-key-behind-a-switch).

## Undo a change made in System Settings

Name the entry, and `apply` puts the value from the repository back:

```console
$ heimr apply defaults com.apple.dock/show-recents
AREA      ENTRY                        CHANGE
defaults  com.apple.dock show-recents  defaults write com.apple.dock show-recents -bool false

~ Apply 1 change? y yes, n no (no) y
```

To take back something `heimr apply` itself changed, use
[`heimr undo`](undo.md).

## Carry changes to the other Mac

Send them from the Mac where you made them:

```bash
heimr commit --push
```

`heimr commit` takes `heimr.toml` and the files heimr manages. Anything else in
the repository, such as a README of your own, you commit with git. heimr writes
the message itself, and `heimr commit -m "Bigger Dock"` uses yours.

On the other Mac, `sync` fetches the new commits and shows what they mean
there. `apply` then makes the changes:

```console
$ heimr sync
Took 2 new commits from origin/main.

AREA      ENTRY                    STATUS  DETAIL
defaults  com.apple.dock tilesize  apply   repo 76.0, mac 48.0

$ heimr apply
```

`sync` itself changes nothing on the Mac. If both Macs have new commits, it
[combines them entry by entry](sync.md).

An entry this Mac has never had, such as a program added on Studio, shows as
`new`. A plain `heimr apply` leaves it out and waits for you to name it:

```console
$ heimr status
AREA      ENTRY       STATUS  DETAIL
packages  formula jq  new     repo present, mac absent

$ heimr apply packages jq
```

`heimr apply --all` takes everything from the repository at once, but it also
overwrites what you changed on this Mac and haven't captured. Answer its
question with `p` to pick single entries.

## Edit heimr.toml by hand

A line you type into `heimr.toml` yourself is `new` on this Mac too, because
heimr has never compared it there. Name the entry to apply it:

```bash
heimr apply defaults com.apple.dock/autohide
```

A changed value of an entry that was in sync before shows as `apply`, and a
plain `heimr apply` takes it.

## Keep something on one Mac

The commands that add, change or capture an entry take `--to here`:

```console
$ heimr add stats --to here
✓ Added Homebrew app stats to machine:Studio in heimr.toml.
```

The entry goes into Studio's own section, and Laptop never sees it:

```toml
[machine.Studio.packages]
casks = ["stats"]
```

It works the other way round as well. If all Macs get Rectangle except Studio,
add `"-rectangle"` to the list, so that it reads
`casks = ["stats", "-rectangle"]`. A Rectangle that is already on Studio stays
until you run `heimr prune rectangle --yes` there. For a group of Macs, such as those
used for work, write a [profile](config.md#layers).

## Settle a conflict

A conflict means that a value changed in the repository and on this Mac since
the two were last in sync. Here Studio made the Dock smaller for all Macs,
while on Laptop it was made bigger by hand:

```text
AREA      ENTRY                    STATUS    DETAIL
defaults  com.apple.dock tilesize  conflict  repo 44.0, mac 72.0
```

`apply` and `capture` both leave a conflict alone until you name it. One of
these three settles it:

```bash
heimr apply defaults com.apple.dock/tilesize
heimr capture defaults com.apple.dock/tilesize
heimr capture defaults com.apple.dock/tilesize --to here
```

The first takes the repository's value, the second takes the one from this Mac
for all Macs. With `--to here` both stay, each on its own Mac.

`heimr diff` shows both values in full and the section of `heimr.toml` the
entry comes from.

## Remove a program

Taking it off the list and deleting it from the Mac are separate steps:

```console
$ heimr remove ripgrep
shared listed it, so it leaves the list of every Mac
what is installed stays installed; heimr status shows it as not in the repo
  from now on

✓ Removed formula ripgrep from shared in heimr.toml.

$ heimr prune ripgrep --yes
ripgrep removed

✓ Removed 1 package.
```

Other Macs keep the program after `heimr sync` until you run
`heimr prune ripgrep --yes` there too. Without a name, `prune` covers what the
repository doesn't list, except apps you installed by hand and
[sources it lists nothing from](package-sources.md#what-prune-removes). Without
`--yes`, it only shows what it would remove.

To keep a program that shouldn't be in the repository, run `heimr ignore` with
its name, for example `heimr ignore docker-desktop`.

## Update programs

```bash
heimr upgrade
```

This updates Homebrew packages, App Store apps, tools from Cargo, Go, npm and
uv, VS Code extensions, Rust toolchains and heimr itself. It shows the list first, and `p` lets you pick.
`heimr status --outdated` only shows what is behind.

## Manage dotfiles

```bash
heimr files add ~/.zshrc
heimr files add ~/.config/git/ignore
heimr files add ~/.config/nvim
```

heimr puts a copy into `files/home/` in the repository. If you edit the file
in your home folder, `status` shows `capture`. If you edit the copy in the
repository, it shows `apply`. [Permissions](dotfiles.md#permissions) and
[a different file on one Mac](dotfiles.md#a-different-file-on-one-mac) need one
option each.

heimr refuses private keys, tokens and login files such as `.netrc`. For a file
that needs a token, the repository can hold [a
reference](dotfiles.md#files-with-a-secret-in-them) to 1Password or the
keychain.

## Let heimr run in the background

The agent fetches the repository every 15 minutes and applies changes without
asking, within limits that two sides set. The repository says what may happen
unattended at all:

```toml
[automation]
auto_apply = ["defaults", "dock"]
```

Each Mac then decides for itself how much of that it allows:

```bash
heimr agent install --allow defaults,dock
```

Only what both sides name is applied, and only to values this Mac has already
had in sync. For settings, that means Apple's own domains until you
[name others](agent.md#allow-settings-of-other-apps). The agent never installs
anything. `heimr agent status` shows the [last run](agent.md#see-what-it-did)
and what is waiting for you, and `heimr agent uninstall` removes the agent.

Anyone who can push to the repository can change settings on a Mac with an
agent. You can limit that to [signed commits](agent-security.md#signed-commits).

## A page that lists everything

`heimr docs` writes `docs/catalog.md`, a page with the machines, packages,
settings and files from `heimr.toml`, which you can read on your Git host. Once
it is there, `heimr commit` keeps it up to date. `heimr docs --check` changes
nothing and returns exit code 2 when the page is out of date.
