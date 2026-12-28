# Services

Some formulae come with a service, a program that keeps running in the
background, such as a database. heimr can keep a list of the services that
should run, and of launch agents you wrote yourself:

```toml
[services]
brew = ["redis", "postgresql@17"]
agents = ["com.example.backup"]
```

`brew` takes the names of formulae, `agents` the labels of launch agents. All of
them run in your own account and start when you log in. Needs heimr 0.4.0.
An older heimr reports the section as unknown and applies nothing until it is
updated.

## Add a service

```console
$ heimr add redis
✓ Added formula redis to shared in heimr.toml.

$ heimr services add redis
added service redis to shared

✓ Listed 1 service in heimr.toml.

$ heimr apply
AREA      ENTRY          CHANGE
packages  formula redis  install from Homebrew
services  service redis  start it now and at every login; the formula redis is not in…

~ Apply 2 changes? y yes, n no (no) y
```

heimr installs the formula first and starts the service after it. `add` finds
out by itself whether a name belongs to a formula or to a launch agent. If it is
both, `--brew` or `--agent` decides. Without `--to`, the line goes to the layer
that has the formula or the property list.

A formula that has an alias may be on the list under either name. Once it is
installed, `remove`, `start`, `stop` and `restart` take both. If the formula and
its service are listed under two names, a new Mac starts the service in a second
run, and the first one names the command for it.

The lists of all layers are combined, as those of the
[packages](packages.md#install-something-on-one-mac-only) are. `"-redis"` in the
section of a Mac takes the service off the list there.

## Your own launch agents

A launch agent is a property list in `~/Library/LaunchAgents` that names a
program and when it runs. heimr copies the file with your
[dotfiles](dotfiles.md) and loads it with `[services]`:

```bash
heimr files add ~/Library/LaunchAgents/com.example.backup.plist
heimr services add com.example.backup
```

The label is the name of the file without `.plist`, and the file has to name the
same `Label`. heimr doesn't load it otherwise, and it doesn't follow a symbolic
link there either. The agents of heimr itself and those that Homebrew writes
can't be on the list.

A launch agent runs a program every time you log in. `heimr plan` therefore shows
which one, with the path from `Program` or `ProgramArguments`. If the property list
in the repository names another program than the one on this Mac, the plan shows
both. Look at it before you apply a repository that isn't yours.

macOS reads a property list only when it loads the agent. If `heimr apply` writes
a new version of the file and the agent is loaded, heimr loads it again right
after. `heimr plan` announces that. If the agent doesn't load with the new file, it
stays down, and the run ends with an error. If something else changed the file, heimr
compares the program and its arguments with what is loaded and shows the entry as
`apply` when they differ. launchd doesn't tell whether another key changed, such as
the times in `StartCalendarInterval`. After such a change by hand, run
`heimr services restart com.example.backup`.

## See what runs

```console
$ heimr services list
SERVICE             KIND   LISTED IN        THIS MAC  ABOUT
redis               brew   shared           running   runs /opt/homebrew/opt/redis/bin/redis-server with 1 argument
com.example.backup  agent  shared           loaded    runs /usr/local/bin/backup
nginx               brew   not in the repo  running   runs /opt/homebrew/opt/nginx/bin/nginx with 2 arguments

✓ 2 services listed for this Mac, 1 running without being listed.
```

`--json` prints the same for a script. Launch agents of other programs aren't on
this list, [`heimr login-items`](settings.md#login-items) shows them.

In `heimr status`, a service on the list that has stopped is `apply`, and the
next `heimr apply` starts it. A service you typed into `heimr.toml` yourself is
`new` if it isn't running yet. Start it with `heimr apply services redis`. One
that runs without being listed is `unmanaged`. If a service fails, `status`
shows the exit code, and `heimr apply` tries to start it again. A service that
was started with `brew services run` ends when you log out. heimr shows it as
`running until logout only`, and `apply` registers it for the login.

As long as the repository lists no service of Homebrew, heimr finds only those
that start at login. For the others, `heimr status services` and
`heimr capture services` say how many run, and `heimr services list` shows them.

## Start and stop by hand

```bash
heimr services restart redis
heimr services stop redis
heimr services start redis
```

These act on this Mac right away and don't touch the repository. `stop` also
keeps the service from starting at the next login. If it is on the list, the next
`heimr apply` starts it again. To be rid of it, take it off the list:

```bash
heimr services remove redis --stop
```

Without `--stop`, the service keeps running. `heimr remove redis` takes the
service off the list together with the formula. With `--to`, it does so only in
that layer if other Macs keep the formula. [`heimr prune`](packages.md#remove-a-program)
stops it before it uninstalls the formula.

`heimr capture` adds services that run to the list. It takes a stopped one off
only if you name it, as in `heimr capture services redis`, or use `--all`,
because a service may also have stopped by accident. A failing service stays on
the list in any case.

[`heimr undo`](undo.md) stops what an apply started. It doesn't take back
`start`, `stop` and `restart`. `heimr undo files` takes away a property list that
the run wrote, but the agent goes on running until the next logout. `heimr undo`
or `heimr services stop` ends it.

## What heimr leaves alone

These entries stay as they are, and `heimr status` gives the reason:

- a service that root runs for the whole Mac, started with `sudo brew services`
- a formula that isn't installed and isn't on the list of packages
- a launch agent without a property list, or with one that names another label
- everything, while nobody is logged in to your account at the screen

The [agent](agent.md) never starts or stops services. Another Mac can ask for it
only in mode [`manage`](fleet.md#choose-what-others-may-do).
