# Getting started

This page describes the setup of two Macs with heimr. The first Mac, called
Laptop, receives two programs, a configured Dock, two settings and a dotfile,
and heimr records this state in a new Git repository. The second Mac, called
Studio, is then configured from the repository alone.

The procedure was carried out on two fresh installations of macOS 27.3 without
additional software, and the output and the pictures were taken from these
runs. It requires an administrator account on each Mac and an empty private
repository on a Git host, which is called `git@git.example:me/mac-config.git`
in the following.

The same steps apply to a Mac that has been in use for some time. In this case
`heimr status` lists more entries, and nothing on the Mac changes until
`apply` is run. The transfer of an existing Brewfile, or of the files of
another dotfile manager, is described in [Coming from another
tool](coming-from.md).

## The first Mac

### Install Homebrew and heimr

heimr installs software through [Homebrew](https://brew.sh), which is
therefore installed first. The following command is taken from the website of
Homebrew and is run in Terminal:

```bash
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
```

On a Mac with an Intel processor this command stops, since the installer no
longer supports these Macs. The alternative is described under [Intel
Macs](packages.md#intel-macs).

The installer asks for the password of the account and also installs the
Command Line Tools of Apple, which contain Git. The "Next steps" that it
prints at the end can be skipped, because `heimr bootstrap` performs them
below. Since the command `brew` is only found in a new Terminal window, a new
window is opened before heimr is installed:

```bash
brew install SveWro/tap/heimr
```

Homebrew asks once whether this formula should be trusted. Answer `y`.

### Prepare Git

```bash
heimr bootstrap --ssh-key id_ed25519
```

`bootstrap` checks that the Command Line Tools and Homebrew are present and
offers to load Homebrew in every new terminal. It also creates an SSH key for
the Git host, unless `~/.ssh/id_ed25519` already exists. The public key is
printed near the end of the output:

```text
run heimr init <url> after adding this public key to the Git host:
  ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFG3jKgiFypDm5rc55SFmeHvMeg5xwYjU5EgzEbCBM0A Laptop
```

SSH tries a key with this name automatically. If another name is chosen,
`bootstrap` also prints the lines that `~/.ssh/config` requires for it.

The public key is added to the SSH keys of the account on the Git host. Since
every commit carries a name and an address, both have to be configured in Git
as well:

```bash
git config --global user.name "Alex Example"
git config --global user.email alex@example.com
```

### Start the repository

```bash
heimr init --new
```

```text
started a Git repository at /Users/me/.config/heimr/repo
wrote a first heimr.toml with an empty [machine.Laptop] section; nothing is
  managed yet
installed a pre-commit hook
  (/Users/me/.config/heimr/repo/.git/hooks/pre-commit): heimr check runs before
  every commit in this clone
```

Laptop is the computer name as shown in System Settings under General, About.
heimr uses this name to select the settings that apply to this Mac alone.

### Add programs

The command `capture packages` records the packages that Homebrew has
installed so far. At this point, heimr is the only one:

```console
$ heimr capture packages
AREA      ENTRY                     TARGET
packages  formula svewro/tap/heimr  shared all Macs
added formula svewro/tap/heimr to shared

✓ 1 entry written to ~/.config/heimr/repo.
```

The command `search` searches Homebrew and the App Store, and `add` adds a
program to the list in the repository:

```console
$ heimr search rectangle
SOURCE        NAME           VERSION  PUBLISHER         DESCRIPTION             STATE  NOTES
Homebrew app  rectangle      2.0.6    rectangleapp.com  Move and resize windo…  —      Rectangle.app
Homebrew app  rectangle-pro  3.107    rectangleapp.com  Window snapping tool    —      Rectangle Pr…

✓ 2 matches for "rectangle".

$ heimr add rectangle
✓ Added Homebrew app rectangle to shared in heimr.toml.

$ heimr add ripgrep
✓ Added formula ripgrep to shared in heimr.toml.
```

So far, these commands have changed only the repository. In the next step, a
dotfile is added to the repository. The file `~/.zprofile` was written by
`bootstrap`, and the second Mac requires the same file:

```console
$ heimr files add ~/.zprofile
✓ ~/.zprofile is now managed (files/home/.zprofile).
```

This step should be omitted if one Mac has an Intel processor and the other
Apple silicon. Homebrew is located in `/usr/local` on Intel and in
`/opt/homebrew` on Apple silicon, and therefore `bootstrap` writes a different
line on each of them.

The command `apply` brings the Mac into the state described by the repository.
It lists the intended changes and asks for confirmation before it carries them
out:

```console
$ heimr apply
AREA      ENTRY                   CHANGE
packages  formula ripgrep         install from Homebrew
packages  Homebrew app rectangle  install from Homebrew

~ Apply 2 changes? y yes, p pick, n no (no) y
packages: 2 changes
ripgrep
rectangle

✓ Applied 2 of 2.
```

### Record a setting

The internal name of a setting does not have to be known. `heimr record`
stores the current value of every preference, waits while a setting is
changed, and then lists the preferences whose values differ.

The page of System Settings on which the setting is located, in this case
Desktop & Dock, should be opened before the recording starts. On a new Mac,
System Settings writes several dozen values of its own when a page is opened
for the first time, and these values would otherwise appear in the list.

Next, start `heimr record`, and turn off "Show suggested and recent apps in
Dock" when it asks for the change:

![Terminal waiting in heimr record next to the Desktop & Dock page of System Settings](images/record-setting.png)

The recording ends when Return is pressed in Terminal:

```text
#  DOMAIN          KEY           OLD           NEW        TYPE
1  com.apple.dock  recent-apps   [1 items]  →  [0 items]  array
2  com.apple.dock  show-recents  —          →  false      bool

3 noisy keys ignored
```

Two keys have changed. `show-recents` is the setting itself, and `recent-apps`
is the list of recent apps, which the Dock emptied as a consequence. Therefore
only the second entry is selected, by entering `2`:

```text
~ Track which? 1-2, all or none (none) 2
✓ Tracked 1 key in shared (all Macs).
```

If the key is known, it can be entered directly with `set`. As long as the Mac
has no value for the key, heimr derives the type from the notation of the
value, so that `48` would be treated as an integer. The option `--type float`
selects the type that the Dock uses:

```console
$ heimr set com.apple.dock tilesize 48 --type float
the Mac does not have the key yet

✓ Set com.apple.dock tilesize = 48.0 (float) in shared.

$ heimr apply
AREA      ENTRY                    CHANGE
defaults  com.apple.dock tilesize  defaults write com.apple.dock tilesize '<real>48</real>'

heimr apply restarts the Dock, so that these values take effect

~ Apply 1 change? y yes, n no (no) y
```

### Take over the Dock

The Dock is first arranged by hand. On Laptop, Notes, TV and Music were
removed from it. The result is then captured:

```console
$ heimr capture dock
~ Capture which? 2 of 2
> on   dock  Dock, left (apps)      shared  on this Mac but not in the repo
  on   dock  Dock, right (folders)  shared  on this Mac but not in the repo
↑↓ move · space on/off · ctrl-a all · ↵ confirm · esc cancel
```

Both halves of the Dock are selected already, and the selection is confirmed
with Return.

### Look at the result

After these steps, `~/.config/heimr/repo/heimr.toml` describes the
configuration of this Mac:

```toml
[machine.Laptop]

[packages]
formulae = ["svewro/tap/heimr", "ripgrep"]
casks = ["rectangle"]

[defaults."com.apple.dock"]
show-recents = false
tilesize = 48.0

[dock]
left = [
  "/System/Applications/Apps.app",
  "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
  "/System/Applications/Messages.app",
  # and so on
]
right = ["~/Downloads"]
```

The file can also be edited by hand, since heimr preserves comments and the
order of the entries. All keys are listed in [heimr.toml](config.md).

`heimr status` compares the repository with the Mac. On a new Mac it also
lists as `unmanaged` the areas for which no decision has been made, here the
appearance and the profiles of Terminal. The appearance could be recorded with
`heimr capture appearance`. To exclude both areas for now, the following lines
are added to `heimr.toml`:

```toml
[manage]
appearance = false
terminal = false
```

With these lines, `status` reports no remaining difference:

```console
$ heimr status
✓ Everything in sync on Laptop (8 entries).
```

### Commit and push

```console
$ heimr commit
✓ heimr.toml parses; machine Laptop resolves with 0 profiles.

✓ Committed: 048d1ab heimr: defaults, dock, machine, manage, packages and 1 more
```

`heimr commit` checks the configuration before the commit and generates the
commit message. It also reports that heimr comes from a tap that the file does
not list. This has no consequence here, since Homebrew finds the tap by the
full name of the formula.

The address of the Git host has to be added to the new repository once.
Afterwards the commits can be pushed:

```bash
git -C ~/.config/heimr/repo remote add origin git@git.example:me/mac-config.git
heimr commit --push
```

On the first connection, SSH asks whether the host is trusted. The fingerprint
should be compared with the one published by the Git host before the question
is answered with `yes`.

## The second Mac

Studio is a fresh installation, as Laptop was at the beginning. Homebrew and
heimr are installed and Git is prepared as described above, up to and including
the two `git config` lines. `heimr bootstrap` generates a different key on this
Mac, which also has to be added to the Git host.

Instead of starting a new repository, the existing one is cloned:

```bash
heimr init git@git.example:me/mac-config.git
```

heimr adds an empty section `[machine.Studio]` for this Mac. Since Studio has
never been compared with the repository, heimr cannot determine which side has
changed, and therefore treats every difference as new. The command `plan --all`
shows the changes that would result if the repository took precedence in every
case. It does not change anything:

```console
$ heimr plan --all
AREA      ENTRY                        CHANGE
packages  formula ripgrep              install from Homebrew
packages  Homebrew app rectangle       install from Homebrew
defaults  com.apple.dock show-recents  defaults write com.apple.dock show-recents -bool false
defaults  com.apple.dock tilesize      defaults write com.apple.dock tilesize '<real>48</real>'
dock      Dock, left (apps)            rebuild Dock, left (apps) (18 to 15 entries; first differenc…

5 changes to apply.
```

The dotfile does not appear in the list. Both Macs have Apple silicon, and
therefore `bootstrap` has written the same `~/.zprofile` on both. The plan is
carried out with `apply --all`:

```console
$ heimr apply --all
~ Apply 5 changes? y yes, p pick, n no (no) y
packages: 2 changes
ripgrep
rectangle
defaults: 2 changes
dock: 1 change
restarting the Dock

✓ Applied 5 of 5.
```

The following pictures show the Dock on Studio before and after this step:

![The Dock of a new Mac with Notes, TV and Music](images/dock-before.png)

![The same Dock without the three apps and without the section for recent apps](images/dock-after.png)

On a Mac that is already in use, the plan should be examined more closely,
because `--all` also replaces settings that were changed on that Mac. Single
entries can be selected by answering `p`, and a single area can be applied by
naming it, as in `heimr apply packages --all`.

Finally the new section is pushed, so that Laptop receives it with the next
`heimr sync`:

```console
$ heimr commit --push
committed: b95b4b1 heimr: machine.Studio

✓ Pushed 1 commit to origin/main.
```

## Where to go next

[Everyday use](everyday.md) continues with the same two Macs. It covers the
transfer of a change, entries for a single Mac, the resolution of a conflict
and the operation in the background. [Example configurations](examples.md)
contains complete files for typical cases, such as the Mac of a developer or a
Mac mini without a display. Known problems and their causes are listed under
[Troubleshooting](troubleshooting.md).
