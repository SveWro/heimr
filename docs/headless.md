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

`heimr headless off` brings the previous values back and removes the section.
With `--to profile:build`, the settings go to every Mac with that profile. You
can also write the section yourself and run `heimr apply headless`.
[heimr.toml](config.md#macs-without-a-display) lists all keys.

A setting the Mac doesn't have, such as `restart_after_power_loss` on a MacBook,
shows as `unreadable` and is left out. The agent and requests from other Macs
never change this area.

## Remote Login and Screen Sharing

Switching Remote Login on needs Full Disk Access for your terminal. If it is
missing, heimr says where to allow it. `remote_login = false` isn't applied over
SSH, because it would cut the connection you are using.

## Log in without a password

`auto_login = "admin"` logs that account in when the Mac starts, so the agent
runs without anyone there. macOS allows this only while FileVault is off, and
heimr leaves the setting out as long as FileVault is on. `heimr apply headless`
asks for the password of the account in a terminal.

## Unlock FileVault over SSH

With FileVault on, a restarted Mac waits for a password before it starts up. On
a Mac with Apple silicon and macOS 26 or later, you can give it over SSH when
Remote Login is on:

```bash
heimr fleet unlock --machines node-03
```

heimr first checks whether the Mac is running already. If it isn't, `ssh` asks
for the password, and heimr never sees it. Then heimr waits until the Mac is up
and says whether someone is logged in.

The first time, `ssh` asks whether you trust the host. heimr shows the address
before that and keeps the key in `~/.ssh/known_hosts.heimr-unlock`, separate
from your other hosts. If the address later leads to a different Mac, `ssh`
refuses the connection.

## The agent without a login

After unlocking, the Mac shows the login window, and the usual agent doesn't run
there. A second one does:

```bash
heimr agent install --background
```

It needs administrator rights once. While nobody is logged in, it looks for
requests every minute and runs at the usual interval. It can handle packages,
dotfiles, `plan`, `doctor` and `upgrade`. Settings, the Dock, the appearance and
everything else that belongs to a login wait until someone logs in, and the
report says so. From then on the usual agent takes over.

`heimr fleet add --background` sets this up together with [remote
control](fleet.md), and `heimr agent uninstall` removes both agents.

## Restart

```bash
heimr fleet restart --machines node-03 --yes
```

The Macs restart one after the other. With FileVault on, heimr asks for the
password before the restart, so that the Mac comes back without waiting for it,
as long as the Mac supports that. heimr waits until it can be reached again. If
that takes too long, try `heimr fleet unlock`.

## Change several Macs at once

Settings in `[headless]` need the administrator password on every Mac:

```bash
heimr fleet apply --ssh --sudo each --yes
```

`each` asks for the password of each Mac in turn. `--sudo once` asks here and
uses the same one everywhere, which works only if the account has the same
password on all of them. heimr sends it through the SSH connection and doesn't
store it.
