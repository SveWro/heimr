# Macs without a display

A Mac in a rack has neither a display nor a keyboard. It has to remain awake
so that it can be reached over the network, and it should start automatically
after a power failure. This page describes the corresponding settings.

## Switch it on

The following command can be run at the Mac or in an SSH session:

```bash
heimr headless on
```

heimr writes the settings below to the section of this Mac, saves the previous
values and asks for the password once, because macOS allows only
administrators to change them:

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

If one of the previous values cannot be read, `headless on` reports it and
continues. A value that may be needed later should be written down in this
case.

The section can also be written by hand and applied with `heimr apply headless
--all`. `heimr set headless sleep 0 --to here` changes a single line, and only
in the repository. The Mac is then changed by `heimr apply headless` in a
terminal. All keys are listed in
[heimr.toml](config.md#macs-without-a-display).

A setting that the Mac does not have, such as `restart_after_power_loss` on a
MacBook, is shown as `unreadable` and omitted. This area is never changed by
the agent or by requests from other Macs.

With `--to profile:build`, the settings are written for every Mac with this
profile, which this Mac has to use as well. Afterwards `heimr commit --push`
has to be run here, and `heimr sync` and `heimr apply headless --all` on each
of the other Macs. If the profile already specifies a different account for
`auto_login` and another Mac uses it too, `heimr headless on --to profile:build
--auto-login admin` changes nothing and shows both accounts.

## Switch it off

`heimr headless off` restores the previous values and removes the section. A
key that was in the section before `headless on` receives its earlier value
again, unless it has been removed since. A key that has been set to another
value since is not changed, and neither is a setting whose previous value could
not be read. Both are reported. If `headless on` was run for two layers,
`headless off --to` removes one of them, and the previous values are restored
when the last one is removed.

If `[headless]` was written by hand, no previous values exist, and heimr does
not assume any. The factory settings depend on the Mac, and switching off
Remote Login could make the Mac unreachable. `heimr headless off --forget`
therefore shows the current values, removes the section of this Mac from
`heimr.toml` and deletes saved values, if there are any. The Mac itself is not
changed, and its settings have to be adjusted in System Settings. For a
section that several Macs share, `--to shared` or `--to profile:build` has to
be added.

If the profile was renamed on another Mac, heimr finds the new name in the
history of the repository. The saved values are kept as long as heimr cannot
determine to which section they belong, for example after the section was moved
to another layer. heimr reports this.

After `headless off`, `launchctl print-disabled system` may list
`com.apple.screensharing` as disabled although it had no such line before.
Both states mean that Screen Sharing is off.

## Remote Login and Screen Sharing

To switch on Remote Login, the terminal requires Full Disk Access. If this
permission is missing, heimr shows where it is granted. `remote_login = false`
is not applied over SSH, because it would terminate the connection that is
being used.

For Screen Sharing, heimr also checks whether the service is running. If it
still runs although macOS has switched it off, or vice versa, `heimr status`
continues to show the difference, and `heimr capture` omits the setting.

On a Mac on which Screen Sharing has never been switched on before, it is not
sufficient to switch it on with heimr. The service runs, but macOS refuses
every connection with the message "Screen Sharing is not permitted". It
therefore has to be switched off and on again once in System Settings under
General, Sharing, before the display is removed. heimr cannot perform this step
and shows a reminder when it switches Screen Sharing on. Afterwards the service
can be switched off and on by heimr.

## Log in without a password

`auto_login = "admin"` logs in this account when the Mac starts, so that the
agent runs without a person at the Mac. `heimr headless on --auto-login admin`
writes this line together with the others. macOS allows automatic login only
while FileVault is off. As long as FileVault is on, heimr omits the setting,
which is stated by `heimr status`.

`heimr apply headless --all` asks for the password of the account. It has to
be entered in a terminal on the screen of that Mac, outside tmux. Over SSH,
macOS does not store the password. In tmux, heimr cannot distinguish the
session from one over SSH, and therefore omits the setting in both cases.

macOS stores the entered password without verifying it. heimr therefore checks
it against the account afterwards and switches automatic login off again if it
was wrong. If another account was logged in automatically before, this has
ended as well, and heimr reports the account. For this account, automatic login
has to be switched on again at the Mac, in System Settings under Users &
Groups. heimr does not switch automatic login off if macOS stored nothing and
still has the earlier account, if the password cannot be checked, or if the
account that macOS now uses cannot be read. These cases are reported.

## Unlock FileVault over SSH

If FileVault is on, a restarted Mac requires a password before it starts
macOS. On a Mac with Apple silicon and macOS 26 or later, this password can be
given over SSH if Remote Login is on:

```bash
heimr fleet unlock --machines node-03
```

heimr first checks whether the Mac is already running. If this is not the
case, `ssh` itself asks for the password, which is not accessible to heimr.
heimr then waits until the Mac has started and reports whether a user is
logged in. For several Macs, all passwords are requested first, and heimr then
waits for all of them together. The waiting time is five minutes, and `--wait`
sets a different number of seconds. The command requires a terminal.

If `ssh` gives up, for example after several wrong passwords, heimr does not
ask again. It stops waiting once the Mac has refused the login for 60 seconds
without interruption, since another person may be unlocking it.

On the first connection, `ssh` asks whether the host is trusted. heimr shows
the address beforehand and stores the key in
`~/.ssh/known_hosts.heimr-unlock`, separately from other hosts. If the address
later leads to a different Mac, `ssh` refuses the connection.

A Mac can refuse the SSH key of this Mac because it is locked, or because it
is running and does not know the key. Since heimr cannot always distinguish
these cases, it asks for the password in both. On a locked Mac the password
unlocks it. On a running one it results only in a login, and heimr then
reports that the Mac is running and how the key is added, which is done with
`ssh-copy-id`.

The remaining reasons and their remedies are as follows:

- If a Mac does not accept passwords over SSH either, no question is asked, and
  heimr does not wait for it. If it is running, the key has to be added to
  `~/.ssh/authorized_keys` at the Mac itself. A locked Mac accepts no passwords
  for some time after several wrong ones, and the command should be repeated
  after a few minutes.
- A Mac may terminate the login because `ssh` offered too many keys. In this
  case the correct one has to be set with `IdentityFile` and `IdentitiesOnly
  yes` for that host in `~/.ssh/config`.
- After several refused logins, a Mac closes new connections before the login
  for some time. The command should be repeated after one minute.

A Mac that does not answer at its address is reported and omitted. If one of
the Macs has not started when the waiting time ends, the exit code is 1.

## The agent without a login

After the Mac has been unlocked, it shows the login window, where the usual
agent does not run. A second agent is available for this state:

```bash
heimr agent install --background
```

Its installation requires administrator rights once. While no user is logged
in, it checks for requests every minute and runs at the usual interval. If
remote control was set up with `--poll 0`, it checks for requests only when it
runs. It supports packages, dotfiles, `plan`, `doctor` and `upgrade`.
Settings, services, default apps, the Dock, the appearance and everything else
that belongs to a login session are postponed until a user logs in, after
which the usual agent takes over. If the repository contains such settings for
that Mac, this is stated by `heimr fleet status`, `fleet plan` and `fleet
apply`. A request to apply does not wait for the login and has to be sent
again afterwards.

`heimr fleet add --background` installs this agent together with [remote
control](fleet.md), and `heimr agent uninstall` removes both agents. A Mac has
only one background agent. If it was installed by another account, heimr does
not change it.

## Restart

If FileVault is on, a Mac that cannot pass the unlock screen during a restart
stops there. It can then be reached only with `heimr fleet unlock`, which
requires Apple silicon and macOS 26. Any other Mac remains unreachable until
the password is entered at the Mac itself. `fdesetup supportsauthrestart`
prints `true` if the Mac can pass the unlock screen.

```bash
heimr fleet restart --machines node-03 --yes
```

The Macs are restarted one after the other, and `sudo` on each of them asks
for its password. A Mac that can pass the unlock screen then also asks for a
FileVault password. heimr waits until the Mac can be reached again, up to ten
minutes for each one. If this takes longer, `heimr fleet unlock` can be tried.

With `--wait 0` heimr does not wait. If the connection then ends before the Mac
has confirmed the restart, heimr cannot determine whether it takes place and
returns exit code 1. A Mac that does not accept any login over SSH is not
restarted, and the reason is shown. `heimr fleet restart` and `heimr fleet
unlock` require `ssh` in the section of the Mac and omit a Mac without it, with
a warning.

## Change several Macs at once

When a Mac receives `[headless]` for the first time, `heimr sync` and `heimr
apply headless --all` have to be run on the Mac itself. Later changes can be
applied to several Macs at once. They require the administrator password on
every Mac:

```bash
heimr fleet apply --ssh --sudo each --yes
```

`each` asks for the password of each Mac in turn. `--sudo once` asks once on
this Mac and uses the same password everywhere, which requires that the
account has the same password on all of them. In a script it can be given
through a pipe. heimr sends the password over the SSH connection and does not
store it.

An account under `auto_login` cannot be set in this way. This has to be done
on the screen of each Mac. In contrast, `auto_login = false` also switches it
off over SSH.
