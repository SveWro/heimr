# Getting started

This page sets up two Macs from scratch. The first is called Laptop. It gets
two programs, a Dock, two settings and a dotfile, and heimr writes all of that
into a new Git repository. The second, Studio, is then built from the
repository.

Everything below ran on two fresh installations of macOS 27.3 with nothing
added beforehand, and the output and pictures come from there. You need an
administrator account on each Mac and an empty private repository on a Git
host. It is called `git@git.example:me/mac-config.git` here.

If your Mac has been in use for years, the steps are the same. `heimr status`
then lists more, and nothing on the Mac changes until you run `apply`.
[Coming from another tool](coming-from.md) shows how to take over a Brewfile or
the files of another dotfile manager.

## The first Mac

### Install Homebrew and heimr

heimr installs software through [Homebrew](https://brew.sh). Open Terminal and
run the command from its website:

```bash
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
```

On a Mac with an Intel processor this command stops, and
[Intel Macs](packages.md#intel-macs) says what to do there.

It asks for your password and also installs Apple's Command Line Tools, which
bring Git. You can skip the "Next steps" it prints at the end, because heimr
takes care of them below. Only a new Terminal window finds `brew`. Open one and
install heimr:

```bash
brew install SveWro/tap/heimr
```

Homebrew asks once whether it should trust this formula. Answer `y`.

### Prepare Git

```bash
heimr bootstrap --ssh-key id_ed25519
```

`bootstrap` checks that the Command Line Tools and Homebrew are there, offers
to load Homebrew in every new terminal and creates an SSH key for your Git
host, unless `~/.ssh/id_ed25519` exists already. Near the end it prints the
public key:

```text
run heimr init <url> after adding this public key to your Git host:
  ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFG3jKgiFypDm5rc55SFmeHvMeg5xwYjU5EgzEbCBM0A Laptop
```

SSH tries a key with this name on its own. If you choose another name,
`bootstrap` also prints the lines `~/.ssh/config` needs for it.

Add the public key to the SSH keys of your account on the Git host. Git also
wants to know who you are, since every commit carries a name and an address:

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

The name Laptop is the computer name from System Settings, General, About.
Later, heimr uses it to find the settings meant for this Mac alone.

### Add programs

`capture packages` records what Homebrew has installed so far, which is only
heimr:

```console
$ heimr capture packages
AREA      ENTRY                     TARGET
packages  formula svewro/tap/heimr  shared all Macs
added formula svewro/tap/heimr to shared

✓ 1 entry written to ~/.config/heimr/repo.
```

`search` looks in Homebrew and the App Store, and `add` puts a program on the
list:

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

So far only the repository has changed. Next, hand heimr a dotfile. `bootstrap`
has just written `~/.zprofile`, and the second Mac needs the same one:

```console
$ heimr files add ~/.zprofile
✓ ~/.zprofile is now managed (files/home/.zprofile).
```

Skip this if one Mac has an Intel processor and the other Apple silicon.
Homebrew is in `/usr/local` on Intel and in `/opt/homebrew` on Apple silicon, so
`bootstrap` writes a different line on each.

`apply` brings the Mac in line with the repository. It shows what it is going
to do and waits for your answer:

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

You don't need to know what macOS calls a setting. `heimr record` notes every
preference, waits while you change something and shows what moved.

Open System Settings on the page you want, here Desktop & Dock, before you
start recording. On a new Mac, System Settings writes a few dozen values of its
own the first time a page opens, and they would all end up in the list.

Then run `heimr record`, and when it asks, turn off "Show suggested and recent
apps in Dock":

![Terminal waiting in heimr record next to the Desktop & Dock page of System Settings](images/record-setting.png)

Go back to Terminal and press Return:

```text
#  DOMAIN          KEY           OLD           NEW        TYPE
1  com.apple.dock  recent-apps   [1 items]  →  [0 items]  array
2  com.apple.dock  show-recents  —          →  false      bool

3 noisy keys ignored
```

Two keys changed. `show-recents` is the switch, and `recent-apps` is the list
of recent apps, which the Dock emptied as a result. Type `2` to keep only the
switch:

```text
~ Track which? 1-2, all or none (none) 2
✓ Tracked 1 key in shared (all Macs).
```

When you do know the key, `set` is quicker. While the Mac has no value of its
own yet, heimr guesses the type from what you write, and `48` would become an
integer. `--type float` names the one the Dock uses:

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

Arrange the Dock as you like it. On Laptop, Notes, TV and Music were dragged
out. Then capture it:

```console
$ heimr capture dock
~ Capture which? 2 of 2
> on   dock  Dock, left (apps)      shared  on this Mac but not in the repo
  on   dock  Dock, right (folders)  shared  on this Mac but not in the repo
↑↓ move · space on/off · ctrl-a all · ↵ confirm · esc cancel
```

Both halves are already selected. Press Return.

### Look at the result

`~/.config/heimr/repo/heimr.toml` now describes this Mac:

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

The file is yours to edit. heimr keeps your comments and the order of the
entries. All keys are listed in [heimr.toml](config.md).

`heimr status` compares the repository with the Mac. On a new Mac it also
lists the parts you haven't decided about, as `unmanaged`: the appearance and
the profiles of Terminal. `heimr capture appearance` would take the first
over. To hide both for now, add this to `heimr.toml`:

```toml
[manage]
appearance = false
terminal = false
```

After that, `status` has nothing left to report:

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

`heimr commit` checks the configuration first and writes the message itself.
It also mentions that heimr comes from a tap the file doesn't list. That is
fine, since Homebrew finds the tap on its own.

Tell the new repository once where your Git host is, then push:

```bash
git -C ~/.config/heimr/repo remote add origin git@git.example:me/mac-config.git
heimr commit --push
```

SSH asks whether you trust the host the first time. Compare the fingerprint
with the one your Git host publishes, then answer `yes`.

## The second Mac

Studio is just as new as Laptop was. Install Homebrew and heimr and prepare
Git as above, up to the two `git config` lines. `heimr bootstrap` prints a
different key here, and your Git host needs that one too.

Now clone the repository instead of starting one:

```bash
heimr init git@git.example:me/mac-config.git
```

heimr adds an empty `[machine.Studio]` section for this Mac. It has never
compared Studio with the repository, so it doesn't know which side is right
and treats every difference as new. `plan --all` shows what would happen if
the repository wins everywhere. It changes nothing:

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

The dotfile is missing from the list because both Macs have Apple silicon, so
`bootstrap` wrote the same `~/.zprofile` on both. If you agree with the plan,
carry it out:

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

The Dock on Studio before and after:

![The Dock of a new Mac with Notes, TV and Music](images/dock-before.png)

![The same Dock without the three apps and without the section for recent apps](images/dock-after.png)

On a Mac you already use, look at the plan more closely. `--all` also replaces
settings you changed on that Mac. Answer `p` to choose, or name one area at a
time, as in `heimr apply packages --all`.

Last, push the new section. Laptop then knows about Studio:

```console
$ heimr commit --push
committed: b95b4b1 heimr: machine.Studio

✓ Pushed 1 commit to origin/main.
```

## Where to go next

[Everyday use](everyday.md) continues with the same two Macs: carrying a change
across, keeping something on one Mac only, settling a conflict and letting
heimr run in the background. [Example configurations](examples.md) has ready
files for a developer's Mac, a Mac mini without a display and others. If
something doesn't behave as described here, see
[Troubleshooting](troubleshooting.md).
