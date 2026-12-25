# Troubleshooting

Start with these three. None of them changes settings or programs:

```bash
heimr doctor   # is this Mac ready: tools, permissions, Git
heimr check    # is heimr.toml right: keys, package names, missing files
heimr status   # what differs, and which command settles it
```

`heimr doctor` also works before you have a repository.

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
second word is a filter, so heimr looks for a package called defaults.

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

## `commit` asks for a name and an address

Git needs both for every commit:

```bash
git config --global user.name "Alex Example"
git config --global user.email alex@example.com
```

## `bootstrap` waits for the Command Line Tools

Apple's installer opens a window of its own, and heimr brings it to the front.
Click Install and accept the license. If you close the window, heimr stops
after a few seconds, and `heimr bootstrap` opens it again.

## Homebrew installs nothing from a tap

Homebrew loads formulae and casks from outside its own repositories only after
you have trusted their tap on that Mac. heimr names the command, for example
`brew trust --tap hashicorp/tap`. Look at what the tap offers first, then run
it and apply again. heimr doesn't do this for you, since whoever can change
your repository could otherwise add a tap.

## A cask of your own isn't found

Homebrew reads the casks in `Casks/` from the pushed repository, so it
doesn't see a file that is only on this Mac. `heimr commit --push` sends a new or
changed one, and `heimr apply` then has Homebrew fetch it.

## The App Store asks for a login

`apply` installs App Store apps through `mas`, which Homebrew adds when it is
missing. If nobody is signed in to the App Store, macOS opens a window for it
and heimr waits. Cancel the window to leave these apps out. The rest of the
run goes on.

## An app's settings are `unreadable`

macOS keeps the settings of some apps, Safari and Mail among them, from other
programs, and a setting the Mac doesn't have shows up the same way. Allow your
terminal under System Settings, Privacy & Security, Full Disk Access, and open
it again. Until then heimr leaves these entries alone in both directions.

## macOS asks whether Terminal may administer the computer

This comes up the first time heimr turns on Touch ID for `sudo`. Choose Allow.
The question whether Terminal may control System Events belongs to dark mode
and the desktop picture. [Touch ID for sudo](touch-id.md) and
[Appearance and desktop](appearance.md) show both windows.

## The agent runs but applies nothing

`heimr agent status` has a line `applies`. If it says `nothing`, the
repository doesn't allow anything yet: `[automation] auto_apply` in
`heimr.toml` has to name the same areas as `heimr agent install --allow`.
The agent also stops while the repository on this Mac has uncommitted changes
or commits of its own. `heimr commit --push` clears both.

If you require [signed commits](agent-security.md#signed-commits), the newest commit
needs a signature as well.

## Another Mac refuses a request

`heimr fleet status` shows the reason. Most often something is uncommitted in the
repository on that Mac, or it needs `heimr sync` in a terminal because it has
commits of its own. `heimr doctor --remote` on that Mac checks the rest.

## Homebrew can't take over an app

If you installed an app by hand before it was in the repository, `apply` lets
Homebrew take it over. Homebrew does that only for the same version or for an
app that updates itself. Otherwise it leaves your copy alone, and
`heimr apply packages --replace` moves that copy to the Trash and installs
Homebrew's.

Allow your terminal under System Settings, Privacy & Security, App Management
before you try. Without that permission, a failed takeover removes the app.
`heimr doctor` checks it as soon as Homebrew has installed a first app.

## Stop using heimr

The settings and programs on the Mac stay as they are:

```bash
heimr agent uninstall
brew uninstall heimr
```

What remains is the repository in `~/.config/heimr/repo`, the last-synced
values and policies in `~/Library/Application Support/heimr` and the logs in
`~/Library/Logs/heimr`. If nothing in the repository is left to push, you can
delete all three folders.
