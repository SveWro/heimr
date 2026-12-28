# The agent

The agent runs heimr in the background. It fetches the repository, applies what
you allow without asking and leaves the rest for you. Without an agent, nothing
happens on a Mac until you run a command there.

## Turn it on

Two sides decide what the agent may apply. The first is the repository:

```toml
[automation]
auto_apply = ["defaults", "dock"]
```

The second is each Mac. Run this on every Mac that should have an agent:

```bash
heimr agent install --allow defaults,dock
```

Only areas that both sides name are applied. With no `--allow` at all, the agent
plans and reports but changes nothing. macOS shows a notice that heimr can run
in the background, and lists it in System Settings under General, Login Items.
The agent stops when someone switches it off there. `heimr agent install` starts
it again, but as long as that switch is off, macOS does not start it at the next
login:

![heimr under Background App Activity in System Settings, switched on](images/agent-login-items.png)

The agent has to reach your Git host without asking for anything. If your SSH
key needs Touch ID or a passphrase, give the agent a key of its own:

```bash
heimr agent key
heimr agent install --git-key <file>
```

The first command prints the public key and says where to add it, and the second
gets the file it names. Git in your terminal keeps using your own key.
`heimr agent run` uses the key of the agent there too, unless you have set
`GIT_SSH_COMMAND` yourself.

## See what it did

```console
$ heimr agent status
policy     ~/Library/Application Support/heimr/agent-1c9f04e7.json
kept       on this Mac only and never in the repo
allowed    defaults, dock
domains    com.apple.*, NSGlobalDomain (default)
repo asks  defaults, dock
applies    defaults, dock; never files, sudo, packages, services, default_apps,
           terminal, headless, system, whole domains, Terminal,
           anything that needs root, new entries or conflicts
git        with the keys of your SSH setup
signed     not required

waiting for a person, new or in conflict: formula jq

LAST RUN
when     2026-12-17 07:14
machine  Laptop
commit   e8ccb65
entries  8 in sync, 0 to apply, 0 to capture, 0 conflicts, 1 new, 0 unmanaged
applied  1; root skipped 0, held for a person 0
remote   off

✓ Last run 2026-12-17 07:14 went through.
```

`heimr agent run` starts a run right away, and with `--no-apply` it only plans.
If the run could not fetch new commits, the last line of `heimr agent status` says
so.
The log with the last 2000 lines and the report of the last run are in
`~/Library/Logs/heimr`. Each repository on a Mac has a report of its own.

If somebody changes the computer name of the Mac, or another Mac gets its files, the
agent holds back until it is clear which section counts. `heimr agent status`,
`heimr status` and `heimr doctor --remote` show the commands for that, and [Macs and
profiles](machines.md#settle-a-new-computer-name) explains them.

A Mac has one agent, and it works for one repository. `heimr agent install` in
another repository takes the agent over and names the repository that loses it.

## What it applies, and what waits for you

| Applied when allowed | Always left to you |
|---|---|
| settings in `com.apple.*` and `NSGlobalDomain` | packages, services, default apps, dotfiles, Terminal profiles |
| app settings, as far as their domain is allowed | everything that needs administrator rights |
| appearance, menu bar, Dock, desktop picture | new entries and conflicts |
| | whole domains, the login window and the screen saver |

If `wallpaper_dir` names another folder than `~/Pictures/heimr`, pictures from
the repository or the web are left to you as well.

An entry is applied only if this Mac still has the value both sides last agreed
on. Whatever you changed on the Mac stays.

The agent applies nothing while the repository on this Mac has uncommitted files
or a rebase, merge, cherry-pick, revert or bisect that isn't finished, or while
`heimr check` finds a problem. `heimr fleet status` on the Mac that controls this
one gives the reason. If this Mac has commits of its own, the agent can't take the
new ones. `heimr sync` combines them.

If the agent's policy or state file is damaged, it applies nothing either and
leaves the file as it is. Its report gives the reason, and `heimr fleet status`
shows it on the Mac that controls this one.

A Mac whose section is missing in the last commit gets nothing applied. The agent
still looks for newer commits and goes on once one of them has the section again.

## Allow settings of other apps

Some apps keep commands in their preferences, terminals and launchers for
example. The agent therefore writes to Apple's domains only, until you name
others:

```bash
heimr agent install --domains 'com.apple.*,NSGlobalDomain,eu.exelban.Stats'
```

The list replaces the old one. Name the two Apple patterns again.
`heimr agent status` names the settings that wait only because their domain
isn't on the list, and prints this command with their domains added.

## Change how often it runs

The agent runs every 15 minutes. `interval` under `[automation]` sets another
time for all Macs, and `heimr agent install --interval 3600` makes it an hour on
this one. A Mac takes over a new `interval` from the repository at its next
`heimr agent install`, and that value then replaces an earlier `--interval`, so
name the option again each time. heimr turns anything below 60 into 60 seconds,
and `heimr check` says so for the value in `heimr.toml`.

`heimr agent install` keeps the other options you don't name from the last time.
`--reset` starts over and forgets the interval too.

## Get a message

The agent can post its report to ntfy or to a webhook when something changed:

```toml
[automation]
notify = { ntfy = "https://ntfy.example/macs" }
```

Each Mac has to agree to the address. `heimr agent install` shows it and asks,
and when someone changes it in the repository or takes it out, the agent stops
sending until you install it again. If the server needs a login, put the header
into a file only you can read and pass it with `--notify-headers`. It is sent to
https addresses only.

A message that didn't get through is sent again with the next runs, for up to a
day. One that the server refuses because of its content, for example because it
is too long, is dropped.

## Run without anyone logged in

After a restart nobody may be logged in, for example on a Mac in a rack.
`heimr agent install --background` adds a second agent for that time. It can do
[less than the usual one](headless.md#the-agent-without-a-login).

## Turn it off

```bash
heimr agent uninstall
```

If the agent works for another repository, it stays, and heimr prints the
command that removes it. An agent whose repository is no longer there is removed
from any repository, together with the [permission](remote-security.md#who-can-switch-it-on)
that repository had. The lines for
[direct requests](remote-security.md#direct-requests-over-ssh) in
`~/.ssh/authorized_keys` are removed along with the agent.

Anyone who can push to the repository can change the allowed settings on a Mac
with an agent. You can make it accept
[signed commits only](agent-security.md#signed-commits).
