# Services

Some formulae contain a service, that is, a program that runs continuously in
the background, such as a database. heimr manages a list of the services that
should run, and of user-defined launch agents:

```toml
[services]
brew = ["redis", "postgresql@17"]
agents = ["com.example.backup"]
```

`brew` contains the names of formulae, and `agents` contains the labels of
launch agents. All of them run in the account of the user and start at login.
This section requires heimr 0.4.0. An older version reports the section as
unknown and applies nothing until it has been updated.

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

heimr installs the formula first and starts the service afterwards. `add`
determines whether a name refers to a formula or to a launch agent. If both
exist, `--brew` or `--agent` has to be given. Without `--to`, the entry is
written to the layer that contains the formula or the property list.

A formula with an alias can be listed under either name. Once it is installed,
`remove`, `start`, `stop` and `restart` accept both. If the formula and its
service are listed under different names, a new Mac starts the service only in
a second run, and the first run shows the command for it.

The lists of all layers are combined in the same way as those of the
[packages](packages.md#install-something-on-one-mac-only). `"-redis"` in the
section of a Mac excludes the service there.

## User-defined launch agents

A launch agent is described by a property list in `~/Library/LaunchAgents`,
which specifies a program and the conditions under which it runs. heimr copies
this file together with the [dotfiles](dotfiles.md) and loads it according to
`[services]`:

```bash
heimr files add ~/Library/LaunchAgents/com.example.backup.plist
heimr services add com.example.backup
```

The label is the name of the file without `.plist`. heimr loads the agent only
if the file contains the same `Label` and is not a symbolic link. The agents
of heimr itself and those written by Homebrew cannot be listed.

Since a launch agent runs a program at every login, `heimr plan` shows this
program with the path from `Program` or `ProgramArguments`. If the property
list in the repository specifies a different program than the one on this Mac,
both are shown. This output should be examined before a repository of another
person is applied.

macOS reads a property list only when the agent is loaded. If `heimr apply`
writes a new version of the file while the agent is loaded, heimr therefore
loads it again immediately afterwards, and `heimr plan` announces this. If the
agent cannot be loaded with the new file, it remains stopped, and the run ends
with an error.

If the file was changed by other means, heimr compares the program and its
arguments with the loaded ones and shows the entry as `apply` if they differ.
Changes to other keys, such as the times in `StartCalendarInterval`, cannot be
detected, because launchd does not report them. After such a change, `heimr
services restart com.example.backup` is required.

## List the services

```console
$ heimr services list
SERVICE             KIND   LISTED IN        THIS MAC  ABOUT
redis               brew   shared           running   runs /opt/homebrew/opt/redis/bin/redis-server with 1 argument
com.example.backup  agent  shared           loaded    runs /usr/local/bin/backup
nginx               brew   not in the repo  running   runs /opt/homebrew/opt/nginx/bin/nginx with 2 arguments

✓ 2 services listed for this Mac, 1 running without being listed.
```

With `--json` the same information is printed for use in scripts. Launch
agents of other programs are not included. They are listed by [`heimr
login-items`](settings.md#login-items).

In `heimr status`, a listed service that has stopped is shown as `apply` and
is started by the next `heimr apply`. A service that was entered in
`heimr.toml` by hand is `new` if it does not run yet, and is started with
`heimr apply services redis`. A service that runs without being listed is
`unmanaged`. If a service fails, `status` shows the exit code, and `heimr
apply` attempts to start it again. A service that was started with `brew
services run` ends at logout. It is shown as `running until logout only`, and
`apply` registers it for the login.

As long as the repository lists no service of Homebrew, heimr detects only
those that start at login. For the others, `heimr status services` and `heimr
capture services` report how many are running, and `heimr services list` shows
them.

## Start and stop by hand

```bash
heimr services restart redis
heimr services stop redis
heimr services start redis
```

These commands take effect on this Mac immediately and do not change the
repository. `stop` also prevents the service from starting at the next login.
However, a listed service is started again by the next `heimr apply`. A service
is stopped permanently by removing it from the list as well:

```bash
heimr services remove redis --stop
```

Without `--stop`, the service continues to run. `heimr remove redis` removes
the formula together with its service from the list. If `--to` is given and
other Macs keep the formula, the service is removed in that layer only.
[`heimr prune`](packages.md#remove-a-program) stops the service before it
uninstalls the formula.

`heimr capture` adds running services to the list. A stopped service is
removed from the list only if it is named, as in `heimr capture services
redis`, or if `--all` is given, because a service may also have stopped
unintentionally. A failing service always remains on the list.

[`heimr undo`](undo.md) stops the services that were started by an apply. It
does not revert `start`, `stop` and `restart`. `heimr undo files` removes a
property list that was written by the run, but the agent continues to run
until the next logout, unless it is stopped with `heimr undo` or `heimr
services stop`.

## What heimr leaves alone

The following entries are not changed, and `heimr status` shows the reason:

- a service that root runs for the whole Mac, started with `sudo brew services`
- a formula that is neither installed nor on the list of packages
- a launch agent without a property list, or with one that contains a different
  label
- all entries, while the account is not logged in at the screen

The [agent](agent.md) never starts or stops services. Another Mac can request
this only in mode [`manage`](fleet.md#choose-what-others-may-do).
