# Macs without a display

A Mac in a rack has no display and no keyboard. It has to stay awake so that you
can reach it over the network, and it should start again by itself after a power
failure.

## Switch it on

At the Mac or in an SSH session, run:

```bash
heimr headless on
```

heimr writes these settings into the section of this Mac, saves the previous
values and asks for your password once, because macOS lets only administrators
change them:

```toml
[machine.Mini.headless]
sleep = 0
disk_sleep = 0
wake_on_network = true
restart_after_power_loss = true
remote_login = true
screen_sharing = true
bluetooth_assistant = false
updates = "download"
```

If heimr can't read one of the previous values, `headless on` names it and goes on.
Note that value yourself if you need it later.

You can also write the section yourself and run `heimr apply headless --all`.
`heimr set headless sleep 0 --to here` changes a single line and only writes it to
the repository. `heimr apply headless` in a terminal then changes the Mac.
[heimr.toml](config.md#macs-without-a-display) lists all keys.

A setting the Mac doesn't have, such as `restart_after_power_loss` on a MacBook,
shows as `unreadable` and is left out. The agent and requests from other Macs never
change this area.

With `--to profile:build`, heimr writes the settings for every Mac with that
profile, and this Mac has to list it too. Run `heimr commit --push` afterwards, then
`heimr sync` and `heimr apply headless --all` on each of the others. If the profile
already names another account for `auto_login` and another Mac has it too,
`heimr headless on --to profile:build --auto-login admin` changes nothing and names
both accounts.

## Switch it off

`heimr headless off` brings the previous values back and removes the section. A key
the section had before `headless on` gets its earlier value again, unless somebody
has taken it out since. A key that somebody set to another value since stays as it
is, and so does a setting whose previous value heimr couldn't read. heimr names
both. If you ran `headless on` for two layers, `headless off --to` clears one of
them, and the previous values return with the last.

If you wrote `[headless]` yourself, there are no previous values, and heimr doesn't
guess them. What macOS starts with depends on the Mac, and switching Remote Login
off could lock you out. `heimr headless off --forget` shows what the Mac has now,
takes the section of this Mac out of `heimr.toml` and drops saved values if there
are any. The Mac stays as it is, and you change it in System Settings. For a section
that several Macs share, add `--to shared` or `--to profile:build`.

If another Mac renamed the profile, heimr finds the new name in the history of the
repository. The saved values stay as long as heimr can't tell which section they
belong to, for example after somebody moved the section to another layer, and heimr
says so.

After `headless off`, `launchctl print-disabled system` can list
`com.apple.screensharing` as disabled where it had no line before. Both mean that
Screen Sharing is off.

## Remote Login and Screen Sharing

Switching Remote Login on needs Full Disk Access for your terminal. If it is
missing, heimr says where to allow it. `remote_login = false` isn't applied over
SSH, because it would cut the connection you are using.

For Screen Sharing, heimr also checks whether the service is running. If macOS
switched it off but it still runs, or the other way round, `heimr status` keeps
showing the difference, and `heimr capture` leaves the setting alone.

On a Mac where Screen Sharing was never on before, that isn't enough. The service
runs, but macOS refuses every connection with the message "Screen Sharing is not
permitted". Switch it off and on again once in System Settings, under General,
Sharing, before the Mac loses its display. heimr reminds you of that when it
switches Screen Sharing on. It can't do that step for you, but after it heimr can
switch the service off and on by itself.

## Log in without a password

`auto_login = "admin"` logs that account in when the Mac starts, so the agent runs
without anyone there. `heimr headless on --auto-login admin` writes that line along
with the others. macOS allows this only while FileVault is off. As long as it is on,
heimr leaves the setting out, and `heimr status` says so.

`heimr apply headless --all` asks for the password of the account. Type it in a
terminal at the screen of that Mac, outside tmux. Over SSH macOS doesn't store it,
and in tmux heimr can't tell the session from one over SSH, so it leaves the setting
out in both.

macOS stores what you type without checking it. heimr compares it with the account
afterwards and switches automatic login off again if it was wrong. If another
account was logged in automatically before, that has ended too, and heimr names it.
Switch it on again at the Mac, in System Settings under Users & Groups. Automatic
login stays as it is if macOS stored nothing and still has the earlier account, and
also if heimr can't check the password or read which account macOS has now. heimr
says so.

## Unlock FileVault over SSH

With FileVault on, a restarted Mac waits for a password before it starts up. On
a Mac with Apple silicon and macOS 26 or later, you can give it over SSH when
Remote Login is on:

```bash
heimr fleet unlock --machines node-03
```

heimr first checks whether the Mac is running already. If it isn't, `ssh` asks for
the password, and heimr never sees it. Then heimr waits until the Mac is up and says
whether someone is logged in. With several Macs it asks for all passwords first and
then waits for all of them together. It waits five minutes, and `--wait` takes
another number of seconds. The command needs a terminal.

If `ssh` gives up, for example after several wrong passwords, heimr doesn't ask
again. It stops waiting once the Mac has refused the login for 60 seconds without a
break, because somebody else may be unlocking it.

The first time, `ssh` asks whether you trust the host. heimr shows the address
before that and keeps the key in `~/.ssh/known_hosts.heimr-unlock`, separate from
your other hosts. If the address later leads to a different Mac, `ssh` refuses the
connection.

A Mac can refuse the SSH key of this Mac because it is locked, or because it is
running and doesn't have the key. heimr can't always tell the two apart, so it asks
for the password in both cases. That unlocks a locked Mac. On a running one it only
logs in, and heimr then says that the Mac is running and how to let the key in.
`ssh-copy-id` puts it there.

If heimr names one of these reasons, it helps to do this:

- A Mac that takes no passwords over SSH either gets no question, and heimr doesn't
  wait for it. If it is running, add the key to `~/.ssh/authorized_keys` at the Mac
  itself. A locked Mac takes no passwords for a while after several wrong ones, so
  try again in a few minutes.
- A Mac may end the login because `ssh` offered it too many keys. Name the right one
  with `IdentityFile` and `IdentitiesOnly yes` for that host in `~/.ssh/config`.
- A Mac that ends the connection before the login does that for a while after
  several refused logins. Try again after a minute.

A Mac that doesn't answer at its address is named and left out. If one of the Macs
isn't up in the end, the command returns exit code 1.

## The agent without a login

After unlocking, the Mac shows the login window, and the usual agent doesn't run
there. A second one does:

```bash
heimr agent install --background
```

It needs administrator rights once. While nobody is logged in, it looks for requests
every minute and runs at the usual interval. If remote control is set up with
`--poll 0`, it looks for requests only when it runs. It can handle packages,
dotfiles, `plan`, `doctor` and `upgrade`. Settings, services, default apps, the
Dock, the appearance and everything else that belongs to a login wait until someone
logs in. The usual agent then takes over. If the repository has any such settings
for that Mac, `heimr fleet status`, `fleet plan` and `fleet apply` say so. A request
to apply doesn't wait for the login, so send it again afterwards.

`heimr fleet add --background` sets this up together with [remote
control](fleet.md), and `heimr agent uninstall` removes both agents. A Mac has
only one background agent. If another account installed it, heimr leaves it
alone.

## Restart

With FileVault on, a Mac that can't restart past the unlock screen stops there. From
here only `heimr fleet unlock` gets it out again, which needs Apple silicon and
macOS 26. Any other Mac stays unreachable until somebody types the password at it.
`fdesetup supportsauthrestart` on the Mac says `true` if it can pass the unlock
screen.

```bash
heimr fleet restart --machines node-03 --yes
```

The Macs restart one after the other, and `sudo` on each of them asks for its
password. A Mac that can pass the unlock screen then asks for a FileVault password
as well. heimr waits until the Mac can be reached again, up to ten minutes for each
one. If that takes too long, try `heimr fleet unlock`. With `--wait 0` heimr doesn't
wait. If the connection then ends before the Mac has said that it restarts, heimr
can't tell whether it does and ends with exit code 1. A Mac that lets nobody in over
SSH is left alone, and heimr says why. Restart and unlock both need `ssh` in the
section of the Mac and leave out one without it, with a warning.

## Change several Macs at once

The first time a Mac gets `[headless]`, log in to it and run `heimr sync` and
`heimr apply headless --all`. Later changes can go to several Macs at once. They
need the administrator password on every Mac:

```bash
heimr fleet apply --ssh --sudo each --yes
```

`each` asks for the password of each Mac in turn. `--sudo once` asks here and
uses the same one everywhere, which works only if the account has the same
password on all of them. A script can pass it through a pipe. heimr sends it
through the SSH connection and doesn't store it.

An account under `auto_login` can't be set this way. Do that at the screen of each
Mac. `auto_login = false` switches it off over SSH too.
