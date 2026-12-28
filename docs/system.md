# System values

The name of a Mac, the firewall, the login shell, the time zone and the battery
settings belong to macOS itself and not to an app. heimr keeps them in the area
`system`. It needs heimr 0.4.0 or newer.

## Set the values

```bash
heimr set system firewall true
heimr set system timezone Europe/Berlin
heimr set system local_hostname mac-mini
```

These commands only write to `heimr.toml`:

```toml
[system]
firewall = true
timezone = "Europe/Berlin"

[machine."Mac mini".system]
local_hostname = "mac-mini"
```

Then apply it in a terminal. macOS lets only administrators change these values,
so heimr asks for your password once:

```bash
heimr apply system
```

heimr reads every value again after writing it. An entry counts as applied only
when the Mac reports the new value; for the time zone that can take a few
seconds. `heimr capture system` goes the other way and stores what this Mac has.
`heimr undo system` puts back the values from before the last run, also in a
terminal and with your password.

The agent and requests from other Macs never change this area. The first time a
Mac gets one of these values, log in to it and run `heimr sync` and
`heimr apply system --all`. When a value changes later, another Mac can apply it
with `heimr fleet apply --ssh --sudo each --yes`, which asks for the password of
each Mac.
[heimr.toml](config.md#system-values) lists all keys.

## Names

`computer_name` is the name in System Settings under General, About.
`local_hostname` is the Bonjour name, under which other devices in the network
find the Mac as `mac-mini.local`. Every Mac needs names of its own, so both go
only into a `[machine.…]` section, and `heimr check` refuses them elsewhere.

heimr finds the section of a Mac by its computer name. `computer_name` therefore
has to be the name of the section it stands in. That way a run can never leave a
Mac without its section. To give a Mac another name, rename both at once:

```bash
heimr machine rename Studio Atelier
heimr --machine Atelier apply system computer_name
```

The first command changes the section and a `computer_name` in it. If the
section has that key, the second one changes the Mac. Without it,
`heimr machine rename` shows the command that does. The key also helps when you
set up a Mac that still has the name from the factory:
`heimr --machine Atelier apply system computer_name` names it. heimr refuses
that on a Mac whose present name has a section of its own, because it could be
the wrong Mac.

If other Macs reach this one at its old `.local` address, heimr says so after a
new `local_hostname`, and you change `ssh` in the section.

## Firewall

`firewall` switches the firewall of macOS on, and `firewall_stealth` keeps the
Mac from answering a ping. When a run would switch one of them off, the plan and
the question before it say so in a line of their own.

## Login shell

`shell` is the program that new terminal windows and SSH sessions of your account
start. With a shell that doesn't start you could lock yourself out. heimr
therefore changes it only when the program exists, can be run and is listed in
`/etc/shells`.

A shell from Homebrew is not in that list. heimr asks before it adds the line:

```toml
[packages]
formulae = ["fish"]

[system]
shell = "/opt/homebrew/bin/fish"
```

`heimr apply --yes` doesn't ask and leaves such a shell out. With `--add-shell`
it adds the line without a question. heimr adds only programs that lie in the
folder of Homebrew. The line stays in `/etc/shells` when you change the shell
again.

Homebrew has another folder on Macs with an Intel processor, `/usr/local`. Write
a different path for them into their sections or a profile.

`heimr prune` and `heimr undo --packages` keep the formula of your login shell,
because no new terminal window starts without it. To remove it, switch to
another shell first with `chsh -s /bin/zsh`. When one `undo` takes back the
shell and its formula, the formula goes once the shell has changed. If the shell
is gone already, `heimr doctor` names the problem, as long as `shell` is in
`heimr.toml` for this Mac.

## Time zone

`timezone` takes the names macOS itself takes, such as `Europe/Berlin`. The only
one without a place is `GMT`, and it is what macOS wants for UTC. Other names that
work on Linux, such as `US/Pacific` or `Asia/Kolkata`, are refused, and
`heimr set` and `heimr check` name the right one. To see all of them, run
`sudo systemsetup -listtimezones`. A check on Linux has no macOS to ask, so it
finds only some of the wrong names.

If macOS sets the time zone by location on this Mac, it can change the value
again, and heimr says so in the plan. You switch that off in System Settings under
General, Date & Time. heimr can't switch it on, so `timezone = "auto"` is refused.
For a Mac that travels, leave the key out.

## Battery

`battery_sleep` and `battery_display_sleep` are the minutes until the Mac or its
display sleeps on battery. `low_power` says when Low Power Mode is on: `never`,
`always`, `battery` or `adapter`. A Mac without a battery leaves the first two
out, and there `battery` means the same as `never`, and `adapter` the same as
`always`.

Some Macs also have High Power Mode. heimr doesn't set it and leaves it on where
Low Power Mode is to be off. Where `low_power` switches Low Power Mode on
instead, the plan says that High Power Mode goes off.

The settings for the power adapter are in [`[headless]`](headless.md). `sleep`
and `display_sleep` there apply on battery too. If the `[headless]` that holds
them is in a more specific section than `battery_sleep` or
`battery_display_sleep`, heimr leaves the battery value out for that Mac. That
way all Macs can share `battery_sleep`, and `heimr headless on` still works on
a Mac mini. In the same section, or with the battery value in the more specific
one, they can't stand together. `heimr check` names the Mac where they meet.

## Values heimr leaves alone

A configuration profile can set the firewall, the time zone or the battery times
on a Mac. If its value differs from the one in `heimr.toml`, heimr shows the
entry as `unreadable` with that reason and doesn't write it. The same goes for
anything the Mac doesn't have, such as Low Power Mode on an older model.
