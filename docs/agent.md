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
in the background.

The agent has to reach your Git host without asking for anything. If your SSH
key needs Touch ID or a passphrase, give the agent a key of its own:

```bash
heimr agent key
heimr agent install --git-key <file>
```

The first command prints the public key and says where to add it, and the second
gets the file it names. Git in your terminal keeps using your own key.

## See what it did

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

`heimr agent run` starts a run right away, and with `--no-apply` it only plans.
The log with the last 2000 lines and the report of the last run are in
`~/Library/Logs/heimr`.

## What it applies, and what waits for you

| Applied when allowed | Always left to you |
|---|---|
| settings in `com.apple.*` and `NSGlobalDomain` | packages, dotfiles, Terminal profiles |
| app settings, as far as their domain is allowed | everything that needs administrator rights |
| appearance, menu bar, Dock, desktop picture | new entries and conflicts |
| | whole domains, the login window and the screen saver |

An entry is applied only if this Mac still has the value both sides last agreed
on. Whatever you changed on the Mac stays.

The agent applies nothing while the repository on this Mac has uncommitted files
or while `heimr check` finds a problem. If this Mac has commits of its own, the
agent can't take the new ones. `heimr sync` combines them.

## Allow settings of other apps

Some apps keep commands in their preferences, terminals and launchers for
example. The agent therefore writes to Apple's domains only, until you name
others:

```bash
heimr agent install --domains com.apple.*,NSGlobalDomain,eu.exelban.Stats
```

The list replaces the old one, so the two Apple patterns have to be in it again.

## Change how often it runs

The agent runs every 15 minutes. `--interval 3600` makes that an hour on this
Mac, and `interval` under `[automation]` sets it for all Macs that don't have a
value of their own. Less than a minute isn't possible.

`heimr agent install` keeps everything you don't name from the last time.
`--reset` starts over.

## Get a message

The agent can post its report to ntfy or to a webhook when something changed:

```toml
[automation]
notify = { ntfy = "https://ntfy.example/macs" }
```

Each Mac has to agree to the address. `heimr agent install` shows it and asks,
and when someone changes it in the repository, the agent stops sending until you
install it again. If the server needs a login, put the header into a file only
you can read and pass it with `--notify-headers`. It is sent to https addresses
only.

## Run without anyone logged in

After a restart nobody may be logged in, for example on a Mac in a rack.
`heimr agent install --background` adds a second agent for that time. [Macs
without a display](headless.md#the-agent-without-a-login) describes what it can
do.

## Turn it off

```bash
heimr agent uninstall
```

Anyone who can push to the repository can change the allowed settings on a Mac
with an agent. [Agent security](agent-security.md) explains the checks and how
to accept signed commits only.
