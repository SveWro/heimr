# Troubleshooting

The following commands give a first diagnosis. None of them changes settings
or programs:

```bash
heimr doctor
heimr check
heimr status
```

`doctor` examines the tools, the permissions and the Git configuration of this
Mac, and does not require a repository. `check` detects wrong keys, unknown
package names and missing files in `heimr.toml`. `status` lists the
differences between the repository and the Mac, together with the command that
resolves each of them.

The full output of Homebrew and of the other tools is stored in
`~/Library/Logs/heimr`, in one file per run. With `--verbose`, it is also
shown while the command runs.

## `apply` reports nothing to apply, but `status` lists entries

`apply` considers only the entries that have changed in the repository since
this Mac was last in sync. Entries marked `new` or `conflict` require a
decision. A single entry is applied by naming it, as in `heimr apply packages
jq`. Several entries can be selected by answering `p`, and `heimr apply --all`
applies all of them. The last of these also overwrites values that were
changed on this Mac.

## `status` is full of `unmanaged` lines

An entry is `unmanaged` if it exists on the Mac and is not mentioned in the
repository. Such entries require no action. `heimr capture <area>` adds these
entries to the repository. An area can be excluded on every Mac by switching it
off in `heimr.toml`:

```toml
[manage]
terminal = false
```

For a single Mac, `manage = { terminal = false }` belongs in its `[machine]`
section.

## `status` with two areas finds nothing

The commands accept one area at a time. In `heimr status packages defaults`
the second word is a filter, and therefore heimr searches for a package called
defaults.

## `another heimr run is active`

Only one command that changes something can run at a time. heimr shows the
other command and its process number. In many cases this is a `heimr record` in
another window, or a question there that has not been answered. It has to be
finished before the command is run again. `status`, `diff` and `plan` are
available in the meantime.

## `no [machine.…] section in heimr.toml`

heimr selects the section by the computer name. On a new Mac, `heimr capture
--to here` adds such a section. If the section was renamed from another Mac,
the procedure is described under [Rename a Mac](machines.md#rename-a-mac). If
the Mac was renamed in System Settings, it is described under [Settle a new
computer name](machines.md#settle-a-new-computer-name).

## `this repository needs heimr … or newer`

`heimr.toml` contains a [minimum
version](upgrading.md#a-minimum-version-for-a-config-repository) that is newer
than the installed one. If heimr was installed with Homebrew, it is updated
with `heimr upgrade heimr`. The other installation methods are covered in
[Updating heimr](upgrading.md).

## `record` lists dozens of keys

System Settings writes many values of its own when a page is opened for the
first time. In this case the question should be answered with `none`. Once the
setting has been changed back with the page still open, `heimr record` can be
run again. If the domain is known, the recording can be restricted to it, as in
`heimr record --domain com.apple.dock`.

## macOS reports "Data Access Blocked" during `record`

`record` reads the preferences of all apps, and macOS denies Terminal access
to the data of some of them. The settings in System Settings are not affected,
and the message can be dismissed.

## `the repository has no remote to push to`

The address of the Git host has not been configured yet. It has to be added
once:

```bash
git -C ~/.config/heimr/repo remote add origin git@git.example:me/mac-config.git
```

If heimr then reports that origin already has commits, the repository on the
host is not empty, for example because the host has created a README. In this
case an empty repository has to be used, or the existing one has to be cloned
with `heimr init <url>`.

## `git leaves managed files out of the commit`

heimr lists the files and the reason. If they match a rule in a `.gitignore`,
either the rule has to be changed, or the files have to be removed from heimr
with `heimr files remove`. If a folder contains a separate `.git`, Git does
not include its files, and this `.git` has to be moved out of the repository.
Afterwards the commit can be repeated.

## A commit is stopped

`heimr init` installs a hook that runs `heimr check` before each commit,
including commits from a Git client. The message contains the line or the
file, which has to be corrected before the commit is repeated. The checks and
the removal of the hook are described under [The check before every
commit](agent-security.md#the-check-before-every-commit).

## `commit` asks for a name and an address

Git requires both for every commit:

```bash
git config --global user.name "Alex Example"
git config --global user.email alex@example.com
```

## `bootstrap` waits for the Command Line Tools

The installer of Apple opens in a separate window, which heimr brings to the
front. To start the installation, click Install and accept the license. If the
window is closed, heimr stops within about 15 seconds. `heimr bootstrap` opens
it again.

## Homebrew installs nothing from a tap

Homebrew loads formulae and casks from outside its own repositories only if
their tap has been trusted on that Mac. heimr shows the required command, for
example `brew trust --tap hashicorp/tap`. The contents of the tap should be
examined before this command is run, after which `apply` can be repeated.
heimr does not trust a tap automatically, since otherwise anyone who can
change the repository could add one.

## A user-defined cask is not found

Homebrew reads the casks in `Casks/` from the commits in the repository and
therefore does not find a file that has not been committed. `heimr commit`
includes new and changed casks, and `heimr apply` then instructs Homebrew to
fetch them. If a `url` is given under `[tap]`, Homebrew reads that repository
instead, and the cask has to be sent there first with `heimr commit --push`.

## The App Store asks for a login

`apply` installs App Store apps with `mas`, which is installed through
Homebrew if it is missing. If no user is signed in to the App Store, macOS
opens a window for the login, and heimr waits. If the window is cancelled,
these apps are omitted and the run continues.

## The settings of an app are `unreadable`

macOS protects the settings of some apps, including Safari and Mail, from
other programs. To grant access, the terminal has to be allowed in System
Settings under Privacy & Security, Full Disk Access, and opened again. Until
then these entries are omitted in both directions. A setting under
`[headless]` or `[system]` that does not exist on this Mac is shown in the
same way.

## macOS asks whether Terminal may administer the computer

This question appears when heimr turns on Touch ID for `sudo` for the first
time, and is answered with Allow. After Don't Allow, macOS does not ask again
until `tccutil reset SystemPolicySysAdminFiles com.apple.Terminal` is run. If
the file is locked instead, heimr reports this and shows the `chflags` command
that unlocks it. The question whether Terminal may control System Events is a
different one and belongs to dark mode and the desktop picture. The first
window is shown under [Touch ID for sudo](touch-id.md), the second under [Dark
mode and colors](appearance.md#dark-mode-and-colors).

## The agent runs but applies nothing

The output of `heimr agent status` contains a line `applies`. If its value is
`nothing`, two other lines have to be compared. `allowed` lists the areas that
this Mac permits through `heimr agent install --allow`, and `repo asks` lists
the areas in `auto_apply` under `[automation]` in `heimr.toml`. An area is
applied only if it appears in both.

The agent also applies nothing while the repository on this Mac has
uncommitted changes, which are committed with `heimr commit --push`, or while
a rebase, merge, cherry-pick, revert or bisect is unfinished. If this Mac has
commits of its own and others have pushed as well, the agent cannot take over
the new commits and continues with the local state. The two are combined by
`heimr sync`.

If [signed commits](agent-security.md#signed-commits) are required, the newest
commit also needs a signature.

Entries that are new on this Mac or in conflict are never applied by the
agent. `heimr agent status` lists them after `waiting for a user`. A new Mac
is brought in sync by running `heimr apply --all` once in a terminal. For
`defaults` and `apps`, the line `domains` is relevant as well. By default the
agent writes only to the domains of Apple, and others have to be named with
[`--domains`](agent.md#allow-settings-of-other-apps). The entries for which
this is missing are also listed by `heimr agent status`.

## Another Mac refuses a request

The reason is shown by `heimr fleet status`. In most cases the repository on
that Mac contains changes that have not been committed, or commits that have
not been pushed. In both cases `heimr commit --push` has to be run on that Mac.
`heimr sync` then fetches the commits on the controlling Mac. If others have
pushed as well, that Mac requires `heimr sync` first. The remaining
requirements are checked there by `heimr doctor --remote`.

## Homebrew cannot take over an app

If an app was installed by hand before it was added to the repository, `apply`
lets Homebrew take it over. Homebrew does this only if the version is the same
or if the app updates itself. Otherwise the existing copy is left unchanged.
`heimr apply packages --replace` moves this copy to the Trash and installs the
one from Homebrew.

While the copy from Homebrew is being installed, the existing copy is kept next
to it as `Name.app.heimr-old`. If the Mac loses power at this point, the copy
keeps this name. `heimr apply` and `heimr doctor` then report the copy and, if
the app itself is missing, the command that restores it. After several such
interruptions, a command is shown for the newest copy only.

The terminal requires permission to change apps, which is granted in System
Settings under Privacy & Security, App Management. Without this permission
heimr omits the app and reports the reason, because Homebrew would remove the
app if the takeover failed. The terminal has to be opened again after the
permission has been granted. `heimr doctor` checks the permission as soon as
Homebrew has installed a first app.

## Stop using heimr

`heimr uninstall` removes heimr from a Mac. It lists all changes and asks for
confirmation before the first one is made. With `--dry-run` it stops after the
list:

```bash
heimr uninstall --dry-run
heimr uninstall
```

The parts are removed in a fixed order: first the permission for other Macs,
then the background agent and the agent, then the lines in
`~/.ssh/authorized_keys`, and last the Git hook. The hook is kept as long as
heimr manages another worktree of the same repository. If the Mac published
reports, the last one in the repository states that remote control is off.

The last-synced values, the journal of `heimr undo`, the policies, the trusted
keys, the list of projects and the logs are moved to the Trash. The notes
about secrets in dotfiles, the host keys for `heimr fleet unlock` and the lock
files are deleted permanently.

The settings, packages, dotfiles, login items and [Touch ID for
sudo](touch-id.md) remain unchanged. Services that were started by heimr
continue to run and start again at the next login. The repository is kept as
well. Its path is printed at the end, with a warning if it contains changes
that have not been committed or pushed.

The following steps are easier before the removal than afterwards:

- `heimr fleet remove <Mac>` for every Mac that is controlled from this one,
  because these Macs otherwise continue to accept requests signed with its
  key.
- `heimr headless off`, if the values from before `heimr headless on` should
  be restored.
- `heimr undo`, if a run should be reverted.

For the SSH keys it has created, heimr asks a separate question. With `--keys`
they are deleted without this question, and with `--yes` alone they are kept.
If the key of the agent still gives access to the repository, heimr reports
this, and the deploy key should also be deleted at the Git host. If the key
belongs to a repository whose folder heimr does not know, the title and the
fingerprint are shown.

A key is kept if heimr cannot determine that it created the key, or if Git
signs commits with it. heimr never writes to `~/.ssh/config`. The lines that
`heimr bootstrap` printed for this file therefore have to be removed by hand,
together with the key to which they refer.

With several repositories, `heimr --project work uninstall` removes one of them
and `heimr uninstall --all-projects` removes all. With `--repo` or
`HEIMR_REPO`, the notes and keys of repositories whose folders heimr does not
know are kept as well. If the agent cannot be removed, or if the run is
interrupted, the same command continues from that point. Since the removal of
the background agent requires administrator rights, the command should be run
in a terminal.

With `--state` or `HEIMR_STATE`, heimr removes the notes at the given location.
heimr refuses to continue if they belong to another repository on this Mac, and
prints a warning if this cannot be determined. In a folder that was chosen by
the user, only files that heimr recognizes as its own are removed, and the
remaining ones are listed.

The program itself is removed only with `--program`, in the way in which it
was installed. This is `brew uninstall heimr`, `cargo uninstall heimr`, or the
deletion of the file that was placed by the installer or by `heimr fleet add`.
Without this option, heimr prints the command.
