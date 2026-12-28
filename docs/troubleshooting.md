# Troubleshooting

Start with these three. None of them changes settings or programs:

```bash
heimr doctor
heimr check
heimr status
```

`doctor` looks at the tools, the permissions and Git on this Mac, and it also
works before you have a repository. `check` finds wrong keys, package names and
missing files in `heimr.toml`. `status` lists what differs and names the command
that settles it.

heimr keeps the full output of Homebrew and the other tools in
`~/Library/Logs/heimr`, with one file per run. With `--verbose`, the output
appears while the command runs.

## `apply` says there is nothing to apply, but `status` lists entries

`apply` takes only what changed in the repository since this Mac was last in
sync. Entries marked `new` or `conflict` wait for you. Name one, as in
`heimr apply packages jq`, answer `p` to pick from them, or take all of them
with `heimr apply --all`. `--all` also overwrites what you changed on this
Mac.

## `status` is full of `unmanaged` lines

These are things the Mac has and the repository doesn't mention. They do no
harm. `heimr capture <area>` takes them over. To hide an area on every Mac,
switch it off in `heimr.toml`:

```toml
[manage]
terminal = false
```

For a single Mac, write `manage = { terminal = false }` in its `[machine]`
section.

## `status` with two areas finds nothing

The commands take one area at a time. In `heimr status packages defaults`, the
second word is a filter, and heimr looks for a package called defaults.

## `another heimr run is active`

Only one command at a time may change something. heimr names the other one and
its process number. Often it is a `heimr record` or a question still waiting in
another window. Finish it there and run your command again. `status`, `diff` and
`plan` work in the meantime.

## `no [machine.…] section in heimr.toml`

heimr finds the section by the computer name. On a new Mac,
`heimr capture --to here` adds one. If another Mac renamed the section, see [Rename
a Mac](machines.md#rename-a-mac). If the Mac was renamed in System Settings, see
[Settle a new computer name](machines.md#settle-a-new-computer-name).

## `this repository needs heimr … or newer`

`heimr.toml` names a
[minimum version](upgrading.md#a-minimum-version-for-a-config-repository).
`heimr upgrade heimr` updates a heimr from Homebrew on this Mac.
[Updating heimr](upgrading.md) shows what to do for the other ways to install
it.

## `record` lists dozens of keys

System Settings writes many values of its own when a page opens for the first
time. Answer `none`, leave the page open, set the option back and run
`heimr record` again. `heimr record --domain com.apple.dock` watches a single
domain, if you know which one it is.

## macOS reports "Data Access Blocked" during `record`

`record` reads the preferences of all apps, and macOS doesn't let Terminal
into the data of some of them. The settings in System Settings are not
affected, and you can dismiss the message.

## `the repository has no remote to push to`

heimr doesn't know your Git host yet. Name it once:

```bash
git -C ~/.config/heimr/repo remote add origin git@git.example:me/mac-config.git
```

If heimr then says that origin already has commits, the repository on the host
isn't empty, for example because the host created a README. Use an empty
repository, or clone the existing one with `heimr init <url>`.

## `git leaves managed files out of the commit`

heimr names the files and the reason. If a rule in a `.gitignore` covers them,
change the rule, or stop managing the files with `heimr files remove`. If a
folder has a `.git` of its own, Git doesn't take its files. Move that `.git` out
of the repository. Then commit again.

## A commit is stopped

`heimr init` installs a hook that runs `heimr check` before each commit, also
from a Git client. The message names the line or the file. Correct it and commit
again.
[The check before every commit](agent-security.md#the-check-before-every-commit)
says what it looks for and how to remove it.

## `commit` asks for a name and an address

Git needs both for every commit:

```bash
git config --global user.name "Alex Example"
git config --global user.email alex@example.com
```

## `bootstrap` waits for the Command Line Tools

Apple's installer opens a window of its own, and heimr brings it to the front.
Click Install and accept the license. If you close the window, heimr stops
within about 15 seconds, and `heimr bootstrap` opens it again.

## Homebrew installs nothing from a tap

Homebrew loads formulae and casks from outside its own repositories only after
you have trusted their tap on that Mac. heimr names the command, for example
`brew trust --tap hashicorp/tap`. Look at what the tap offers first, then run
it and apply again. heimr doesn't do this for you, since whoever can change
your repository could otherwise add a tap.

## A cask of your own isn't found

Homebrew reads the casks in `Casks/` from the commits in your repository, so
it doesn't see a file that isn't committed yet. `heimr commit` takes a new or
changed one, and `heimr apply` then has Homebrew fetch it. With a `url` under
`[tap]`, Homebrew reads that repository instead, and `heimr commit --push` has
to send the cask there first.

## The App Store asks for a login

`apply` installs App Store apps through `mas`, which Homebrew adds when it is
missing. If nobody is signed in to the App Store, macOS opens a window for it
and heimr waits. Cancel the window to leave these apps out. The rest of the
run goes on.

## An app's settings are `unreadable`

macOS keeps the settings of some apps, Safari and Mail among them, from other
programs. A `[headless]` or `[system]` setting this Mac doesn't have shows up the
same way.
For the apps, allow your terminal under System Settings, Privacy & Security,
Full Disk Access, and open it again. Until then heimr leaves these entries alone
in both directions.

## macOS asks whether Terminal may administer the computer

This comes up the first time heimr turns on Touch ID for `sudo`. Choose Allow.
After Don't Allow, macOS doesn't ask again until you run
`tccutil reset SystemPolicySysAdminFiles com.apple.Terminal`. If the file is
locked instead, heimr says so and names the `chflags` command that unlocks it.
The question whether Terminal may control System Events belongs to dark mode
and the desktop picture. There are pictures of [the first](touch-id.md) and
[the second](appearance.md#dark-mode-and-colors) window.

## The agent runs but applies nothing

`heimr agent status` has a line `applies`. If it says `nothing`, compare two
others. `allowed` is what this Mac permits through `heimr agent install --allow`,
and `repo asks` is `auto_apply` under `[automation]` in `heimr.toml`. An area has
to be in both.

The agent also applies nothing while the repository on this Mac has uncommitted
changes; `heimr commit --push` commits them. It waits for a rebase, merge,
cherry-pick, revert or bisect that isn't finished, too. If this Mac has commits of its own
and others have pushed as well, the agent can't take the new commits and keeps
working with what is here. `heimr sync` combines them.

If you require [signed commits](agent-security.md#signed-commits), the newest commit
needs a signature as well.

It never applies an entry that is new on this Mac or in conflict.
`heimr agent status` names those after `waiting for a person`, and one
`heimr apply --all` in a terminal brings a new Mac in sync. For `defaults` and
`apps` the line `domains` counts as well. Unless you change it, the agent writes
only to Apple's domains, and
[`--domains`](agent.md#allow-settings-of-other-apps) names others.
`heimr agent status` lists the entries that wait for that.

## Another Mac refuses a request

`heimr fleet status` shows the reason. Most often something is uncommitted in the
repository on that Mac, or it has commits that were never pushed.
`heimr commit --push` on that Mac settles both, and `heimr sync` on yours then
fetches them. If others have pushed as well, that Mac needs `heimr sync` first.
`heimr doctor --remote` there checks the rest.

## Homebrew can't take over an app

If you installed an app by hand before it was in the repository, `apply` lets
Homebrew take it over. Homebrew does that only for the same version or for an
app that updates itself. Otherwise it leaves your copy alone, and
`heimr apply packages --replace` moves that copy to the Trash and installs
Homebrew's.

While Homebrew's copy is on its way, yours waits beside it as
`Name.app.heimr-old`. If the Mac loses power in that moment, the name stays.
`heimr apply` and `heimr doctor` then name the copy, with the command that puts
it back when the app itself is missing. After several such interruptions, only
the newest copy comes with a command.

Your terminal needs permission to change apps, under System Settings, Privacy &
Security, App Management. While it is missing, heimr leaves the app out and says
so, because Homebrew would remove the app if the takeover failed. Open the
terminal again after you allowed it. `heimr doctor` checks the permission as soon
as Homebrew has installed a first app.

## Stop using heimr

`heimr uninstall` takes heimr off a Mac. It first shows the whole list and
asks before it changes anything, and `--dry-run` stops after the list:

```bash
heimr uninstall --dry-run
heimr uninstall
```

The permission for other Macs goes first, then the background agent and the
agent, the lines in `~/.ssh/authorized_keys` and at last the Git hook. The hook
stays while heimr looks after another worktree of that repository. If the
Mac published reports, the last one in the repository says that remote control
is off. The last-synced values, the journal of `heimr undo`, the policies, the
trusted keys, the list of projects and the logs move to the Trash. Deleted for
good are what heimr noted about secrets in dotfiles, its host keys for
`heimr fleet unlock` and its lock files.

The settings stay as they are, and so do packages, dotfiles, login items and
[Touch ID for sudo](touch-id.md). Services heimr started go on running and
start again at the next login. The repository stays too. heimr prints its path
at the end and warns if something in it is not committed or not pushed.

Three things are easier before than after:

- `heimr fleet remove <Mac>` for every Mac this one controls, because the
  others go on taking requests signed with its key.
- `heimr headless off`, if the values from before `heimr headless on` should
  come back.
- `heimr undo`, if you want to take back a run.

heimr asks about the SSH keys it made with a question of their own. `--keys`
deletes them without that question, and `--yes` alone keeps them. If the key of
the agent still opens the repository, heimr says so. Delete the deploy key at
the Git host then, too. For the key of a repository heimr doesn't know on this
Mac, it names the title and the fingerprint. heimr leaves a key alone when it can't tell that it
made it, or when Git signs commits with it. It never writes to `~/.ssh/config`,
so the lines that `heimr bootstrap` told you to add there are yours to remove,
and so is the key they name.

With several repositories, `heimr --project work uninstall` takes out one of
them, and `heimr uninstall --all-projects` all. With `--repo` or `HEIMR_REPO`,
the notes and keys of repositories heimr doesn't know on this Mac stay too. If heimr can't remove the
agent, or the run breaks off, the same command goes on where it stopped. The
background agent needs administrator rights, so run it in a terminal.

With `--state` or `HEIMR_STATE`, heimr takes the notes from there. It refuses if
they belong to another repository it knows, and warns you when it can't tell. In
a folder of your own, it takes only files it recognises as its own and names the
others that stay.

The program itself goes only with `--program`, the way it was installed:
`brew uninstall heimr`, `cargo uninstall heimr`, or by deleting the file that
the installer or `heimr fleet add` put there. Without the option, heimr prints
that command.
