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
yet, use `heimr record`, as [Settings](settings.md) shows.

## Undo a change made in System Settings

Name the entry, and `apply` puts the value from the repository back:

```console
$ heimr apply defaults com.apple.dock/show-recents
AREA      ENTRY                        CHANGE
defaults  com.apple.dock show-recents  defaults write com.apple.dock show-recents -bool false

~ Apply 1 change? y yes, n no (no) y
```

## Carry changes to the other Mac

Send them from the Mac where you made them:

```bash
heimr commit --push
```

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
combines them entry by entry, as [Syncing several Macs](sync.md) describes.

An entry this Mac has never had, such as a program added on Studio, shows as
`new`. A plain `heimr apply` leaves it out and waits for you to name it:

```console
$ heimr status
AREA      ENTRY       STATUS  DETAIL
packages  formula jq  new     repo present, mac absent

$ heimr apply packages jq
```

`heimr apply --all` takes everything from the repository at once, but it also
overwrites what you changed on this Mac and haven't captured.

## Keep something on one Mac

Every command that writes to the repository takes `--to here`:

```console
$ heimr add stats --to here
✓ Added Homebrew app stats to machine:Studio in heimr.toml.
```

The entry goes into Studio's own section, and Laptop never sees it:

```toml
[machine.Studio.packages]
casks = ["stats"]
```

It works the other way round as well. If all Macs get Rectangle except
Studio, put `casks = ["-rectangle"]` there. For a group of Macs, such as
those used for work, write a [profile](config.md#layers).

## Settle a conflict

A conflict means that a value changed in the repository and on this Mac since
the two were last in sync. Here Studio made the Dock smaller for all Macs,
while on Laptop it was made bigger by hand:

![heimr sync reports com.apple.dock tilesize as a conflict, 44 in the repository and 72 on the Mac](images/conflict.png)

`apply` and `capture` both leave a conflict alone until you name it. One of
these three settles it:

```bash
heimr apply defaults com.apple.dock/tilesize              # the repository is right
heimr capture defaults com.apple.dock/tilesize            # this Mac is right, for all Macs
heimr capture defaults com.apple.dock/tilesize --to here  # both are right, each on its own Mac
```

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

Other Macs keep the program after `heimr sync` until you run `heimr prune`
there too. Without a name, `prune` covers everything the repository doesn't
list. Without `--yes`, it only shows what it would remove.
[Packages](packages.md) covers programs for one Mac, taps and other sources.

To keep a program that shouldn't be in the repository, add its name to
`ignore` under `[packages]`.

## Update programs

```bash
heimr upgrade
```

This updates Homebrew packages, App Store apps, Cargo crates, Rust toolchains
and heimr itself. It shows the list first, and `p` lets you pick.
`heimr status --outdated` only shows what is behind.

## Manage dotfiles

```bash
heimr files add ~/.zshrc
heimr files add ~/.config/git/ignore
```

heimr puts a copy into `files/home/` in the repository. If you edit the file
in your home folder, `status` shows `capture`. If you edit the copy in the
repository, it shows `apply`. heimr doesn't use links, so a program that
replaces its settings file does no harm.

heimr refuses private keys, tokens and login files such as `.netrc`.
[Dotfiles](dotfiles.md) covers permissions, a file of its own for one Mac and more.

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

Only what both sides name is applied. macOS announces that heimr can run in
the background. `heimr agent status` shows the last run and what is waiting
for you:

```console
$ heimr agent status
applies    defaults, dock; never files, sudo, packages, terminal, headless,
           whole domains, Terminal, anything that needs root,
           new entries or conflicts

waiting for a person, new or in conflict: formula jq

LAST RUN
when     2026-12-17 07:14
machine  Laptop
commit   e8ccb65
entries  8 in sync, 0 to apply, 0 to capture, 0 conflicts, 1 new, 0 unmanaged
applied  1; root skipped 0, held for a person 0
```

In this run the agent changed the size of the Dock and left the new program
for you. The agent changes only values this Mac has already had in sync, and
it never installs anything. `heimr agent uninstall` removes it.

Anyone who can push to the repository can change settings on a Mac with an
agent. [Agent security](agent-security.md) explains the checks and how to accept
signed commits only.
