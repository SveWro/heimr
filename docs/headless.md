# Macs without a display

A Mac in a rack has no display, keyboard or mouse, and it should come back by
itself after a power failure. `[headless]` describes that like any other area,
in any layer:

```toml
[profile.build.headless]
sleep = 0
disk_sleep = 0
wake_on_network = true
restart_after_power_loss = true
remote_login = true
screen_sharing = true
bluetooth_assistant = false
updates = "download"
```

`heimr headless on` writes exactly these settings into this Mac's section,
or with `--to` into another layer, saves the Mac's previous values next to the
state file and applies the new settings. `heimr headless off` restores the
saved values and takes the settings out of the layer again. A second `on`
keeps the values from the first.

heimr reads all of it without administrator rights: `pmset -g custom` (the
power adapter's settings), `launchctl print-disabled system` for Remote Login
and Screen Sharing, and the files in `/Library/Preferences` for the Bluetooth
assistant, Software Update and the login window. Writing needs root, so
`heimr apply headless` runs in a terminal and asks once, and the agent and
requests from other Macs never apply this area. A setting this Mac does not
have, such as `restart_after_power_loss` on a MacBook, shows as unreadable
and is left out. `remote_login = false` is never applied over SSH, because
it would end the connection it runs in.

`auto_login` logs an account in automatically at startup, so LaunchAgents such
as heimr's own agent run without anyone at the Mac. macOS allows this only
while FileVault is off, and heimr leaves the setting out whenever `fdesetup`
reports FileVault as on or gives no answer. Applying it runs `sysadminctl`,
which asks for the account's password in a terminal.

When FileVault and Remote Login are on, a Mac with Apple silicon running
macOS 26 can be unlocked over SSH after a restart.
`heimr fleet unlock --machines node-03` does that. It first checks whether the
Mac answers at all and opens an unlock session only when it does not. That
session logs in only with a password, which `ssh` itself asks for, so heimr
never sees it. The host key you accept there goes into
`~/.ssh/known_hosts.heimr-unlock`, separate from your usual `known_hosts`,
and under the name of the machine rather than its address. When the `ssh`
address in `heimr.toml` changes to a host with another key, `ssh` refuses the
connection instead of asking for the password. heimr shows the address before
`ssh` asks.
Afterwards heimr waits for the Mac to come up and says whether anyone is
logged in at the console.

After the unlock the Mac sits at the login window, where no LaunchAgent runs.
`heimr agent install --background` adds a LaunchDaemon that runs as this
account, checks once a minute and, while nobody is logged in at the console,
starts the agent when the interval has passed or a signed request is waiting.
Without a login, heimr reads and applies only what needs no session:
packages, files and requests for them, plan, doctor and upgrade. Preferences,
apps, appearance, the menu bar, Terminal, the Dock and the wallpaper wait for
the next login, and the report says so. As soon as someone logs in, the
LaunchAgent takes over and the background agent stays idle. Installing it
needs administrator rights once; `heimr agent uninstall` removes it again.
`heimr fleet add --background` and `heimr remote setup --background` set it up
together with remote control. Over SSH, without a console login, launchd loads
the LaunchAgent only at the next login, and heimr notes this instead of
failing.

`heimr fleet restart --machines node-03 --yes` restarts Macs one after the
other over `ssh -t`. If FileVault is on and the Mac supports it, heimr uses
`fdesetup authrestart`, which asks for the password once and lets the Mac come
back without waiting for an unlock. Otherwise it uses `shutdown -r now`. heimr
waits until the Mac has gone offline and is reachable again, and suggests
`heimr fleet unlock` when it does not return in time.

`heimr fleet apply --ssh --sudo each --yes` goes through the Macs one by one
in a terminal session, so each Mac's sudo asks for its password.
`--sudo once --yes` asks once on this Mac instead, without showing what you
type, and hands the password to every Mac on stdin; heimr on each Mac passes
it to `sudo -S -v` and does not store it. That only helps when the account has
the same password on all of them.

Turning Remote Login on through `systemsetup` needs Full Disk Access for the
terminal, and when that is missing, heimr says where in System Settings to
grant it. Screen Sharing is switched through `launchctl`, since macOS 12.1 no
longer lets `kickstart` do it.
