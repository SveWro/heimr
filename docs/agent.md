# The agent

The agent runs heimr in the background. It fetches the repository, applies
without confirmation the changes that were allowed in advance, and leaves all
other changes to the user. Without an agent, a Mac changes only when a command
is run on it.

## Turn it on

The changes that the agent may apply are determined by two sides. The first is
the repository:

```toml
[automation]
auto_apply = ["defaults", "dock"]
```

The second is each Mac. The following command is run on every Mac that should
have an agent:

```bash
heimr agent install --allow defaults,dock
```

Only areas that are named by both sides are applied. If `--allow` is omitted
entirely, the agent plans and reports but changes nothing. macOS shows a
notice that heimr can run in the background and lists it in System Settings
under General, Login Items. The agent stops if it is switched off there.
`heimr agent install` starts it again, but macOS does not start it at the next
login as long as this switch is off:

![heimr under Background App Activity in System Settings, switched on](images/agent-login-items.png)

The agent has to connect to the Git host without user interaction. If the SSH
key of the user requires Touch ID or a passphrase, the agent therefore needs a
separate key:

```bash
heimr agent key
heimr agent install --git-key <file>
```

The first command prints the public key, states where it has to be added, and
shows the name of the file that the second command requires. Git in the
terminal continues to use the key of the user. `heimr agent run` uses the key
of the agent in the terminal as well, unless `GIT_SSH_COMMAND` is set.

## Results of the last run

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
git        with the keys of the SSH setup
signed     not required

waiting for a user, new or in conflict: formula jq

LAST RUN
when     2026-12-17 07:14
machine  Laptop
commit   e8ccb65
entries  8 in sync, 0 to apply, 0 to capture, 0 conflicts, 1 new, 0 unmanaged
applied  1; root skipped 0, held for a user 0
remote   off

✓ Last run 2026-12-17 07:14 was completed.
```

`heimr agent run` starts a run immediately, and with `--no-apply` it only
plans. If the run could not fetch new commits, this is stated in the last line
of `heimr agent status`. The last 2000 lines of the log and the report of the
last run are stored in `~/Library/Logs/heimr`, with a separate report for each
repository on a Mac.

If the computer name of the Mac is changed, or if another Mac receives a copy
of its files, the agent applies nothing until it is clear which section is
valid. The required commands are shown by `heimr agent status`, `heimr status`
and `heimr doctor --remote` and are described under [Macs and
profiles](machines.md#settle-a-new-computer-name).

A Mac has one agent, which works for one repository. If `heimr agent install`
is run in another repository, heimr transfers the agent to it and names the
repository that loses it.

## Changes the agent applies

| Applied if allowed | Never applied by the agent |
|---|---|
| settings in `com.apple.*` and `NSGlobalDomain` | packages, services, default apps, dotfiles, Terminal profiles |
| app settings, as far as their domain is allowed | everything that requires administrator rights |
| appearance, menu bar, Dock, desktop picture | new entries and conflicts |
| | whole domains, the login window and the screen saver |

If `wallpaper_dir` specifies a folder other than `~/Pictures/heimr`, pictures
from the repository or the web are not applied by the agent either.

An entry is applied only if this Mac still has the value on which both sides
last agreed. Changes that were made on the Mac are therefore never
overwritten.

The agent applies nothing while the repository on this Mac has uncommitted
files, while a rebase, merge, cherry-pick, revert or bisect is unfinished, or
while `heimr check` finds a problem. The reason is shown by `heimr fleet
status` on the Mac that controls this one. If this Mac has commits of its own,
the agent cannot take the new ones, and the two have to be combined with
`heimr sync`.

If the policy file or the state file of the agent is damaged, nothing is
applied either, and the file is not modified. The reason is contained in the
report and is shown by `heimr fleet status` on the Mac that controls this one.

On a Mac whose section is missing in the last commit, nothing is applied. The
agent continues to fetch newer commits and resumes once one of them contains
the section again.

## Allow settings of other apps

Some apps, for example terminals and launchers, store commands in their
preferences. The agent therefore writes only to the domains of Apple until
others are named:

```bash
heimr agent install --domains 'com.apple.*,NSGlobalDomain,eu.exelban.Stats'
```

The list replaces the previous one, and the two patterns for Apple have to be
repeated. `heimr agent status` lists the settings that are not applied only
because their domain is not on the list, and prints this command with their
domains added.

## Change how often it runs

The agent runs every 15 minutes. `interval` under `[automation]` sets a
different time for all Macs, and `heimr agent install --interval 3600` sets
one hour for this Mac. A new `interval` in the repository takes effect at the
next `heimr agent install` and then replaces an earlier `--interval`, so that
the option has to be repeated each time. Values below 60 are raised to 60
seconds, which `heimr check` reports for the value in `heimr.toml`.

Options that are not given to `heimr agent install` keep their previous
values. With `--reset`, all options return to their defaults, including the
interval.

## Notifications

The agent can send its report to ntfy or to a webhook if something has
changed:

```toml
[automation]
notify = { ntfy = "https://ntfy.example/macs" }
```

Each Mac has to confirm the address. `heimr agent install` shows it and asks
for confirmation. If the address is changed in the repository or removed, the
agent sends nothing until it is installed again. If the server requires a
login, the header has to be stored in a file that only the user can read, and
this file is given with `--notify-headers`. It is sent only to https addresses.

If a message could not be delivered, it is sent again during the next runs,
for up to one day. A message that the server rejects because of its content,
for example because it is too long, is discarded.

## Run without anyone logged in

After a restart it is possible that no user is logged in, for example on a Mac
in a rack. `heimr agent install --background` adds a second agent for this
case. It [does less than the usual one](headless.md#the-agent-without-a-login).

## Turn it off

```bash
heimr agent uninstall
```

If the agent works for another repository, it is kept, and heimr prints the
command that removes it. An agent whose repository no longer exists is removed
from any repository, together with the
[permission](remote-security.md#who-can-switch-it-on) of that repository. The
lines for [direct requests](remote-security.md#direct-requests-over-ssh) in
`~/.ssh/authorized_keys` are removed along with the agent.

Anyone who can push to the repository can change the allowed settings on a Mac
with an agent. This can be restricted to [signed
commits](agent-security.md#signed-commits).
