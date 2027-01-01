# System values

The name of a Mac, the firewall, the login shell, the time zone and the
battery settings belong to macOS itself and not to an app. heimr manages them
in the area `system`, which requires version 0.4.0 or later.

## Set the values

```bash
heimr set system firewall true
heimr set system timezone Europe/Berlin
heimr set system local_hostname mac-mini
```

These commands write only to `heimr.toml`:

```toml
[system]
firewall = true
timezone = "Europe/Berlin"

[machine."Mac mini".system]
local_hostname = "mac-mini"
```

The values are then applied in a terminal. Since macOS allows only
administrators to change them, heimr asks for the password once:

```bash
heimr apply system
```

After writing a value, heimr reads it again. An entry counts as applied only if
the Mac reports the new value, which can take a few seconds for the time zone.
`heimr capture system` stores the values of this Mac in the repository. `heimr
undo system` restores the values from before the last run. It requires a
terminal and the password as well.

This area is never changed by the agent or by requests from other Macs. When a
Mac receives one of these values for the first time, `heimr sync` and `heimr
apply system --all` have to be run on the Mac itself. Later changes of the
value can be applied from another Mac with `heimr fleet apply --ssh --sudo
each --yes`, which asks for the password of each Mac. All keys are listed in
[heimr.toml](config.md#system-values).

## Names

`computer_name` is the name shown in System Settings under General, About.
`local_hostname` is the Bonjour name, under which other devices in the network
find the Mac, for example as `mac-mini.local`. Both names have to be unique.
They are therefore allowed only in a `[machine.…]` section, and `heimr check`
refuses them elsewhere.

heimr finds the section of a Mac by its computer name. `computer_name`
therefore has to match the name of the section that contains it, so that no run
can leave a Mac without its section. To change the name of a Mac, both are
renamed together:

```bash
heimr machine rename Studio Atelier
heimr --machine Atelier apply system computer_name
```

The first command changes the section and a `computer_name` in it. If the
section contains this key, the second command changes the name of the Mac.
Otherwise the required command is shown by `heimr machine rename`.

The key is also useful during the setup of a Mac that still has its factory
name. In this case `heimr --machine Atelier apply system computer_name`
assigns the name. heimr refuses this on a Mac whose current name has a section
of its own, because it could be the wrong Mac.

If other Macs reach this one at its old `.local` address, heimr reports this
after `local_hostname` has been changed, and `ssh` has to be adapted in the
section.

## Firewall

`firewall` switches on the firewall of macOS, and `firewall_stealth` prevents
the Mac from answering a ping. If a run would switch one of them off, the plan
and the confirmation prompt each contain a separate line about it.

## Login shell

`shell` is the program that is started by new terminal windows and SSH
sessions of the account. A shell that cannot be started would prevent the user
from logging in. heimr therefore changes this value only if the program
exists, is executable and is listed in `/etc/shells`.

A shell from Homebrew is not in this list. heimr asks before it adds the line:

```toml
[packages]
formulae = ["fish"]

[system]
shell = "/opt/homebrew/bin/fish"
```

With `heimr apply --yes` no question is asked, and such a shell is omitted.
With `--add-shell` the line is added without a question. heimr adds only
programs in the folder of Homebrew. The line remains in `/etc/shells` if the
shell is changed again.

On Macs with an Intel processor Homebrew is located in a different folder,
`/usr/local`. These Macs require a different path, which has to be set in their
sections or in a profile.

`heimr prune` and `heimr undo --packages` keep the formula of the login shell,
because no new terminal window could be opened without it. To remove the
formula, another shell has to be selected first with `chsh -s /bin/zsh`. If a
single `undo` reverts both the shell and its formula, the formula is removed
after the shell has been changed. If the shell no longer exists, `heimr
doctor` reports the problem, provided that `shell` is set in `heimr.toml` for
this Mac.

## Time zone

`timezone` accepts the names that macOS accepts, such as `Europe/Berlin`. The
only name without a place is `GMT`, which macOS uses for UTC. Other names that
are valid on Linux, such as `US/Pacific` or `Asia/Kolkata`, are refused, and
`heimr set` and `heimr check` show the corresponding valid name. All names are
listed by `sudo systemsetup -listtimezones`. Since a check on Linux cannot
query macOS, it detects only some of the invalid names.

If macOS sets the time zone of this Mac by location, it can change the value
again, and the plan points this out. The function can be switched off in System
Settings under General, Date & Time. heimr cannot switch it on, and therefore
`timezone = "auto"` is refused. For a Mac that is used in different time zones,
the key should be omitted.

## Battery

`battery_sleep` and `battery_display_sleep` are the minutes until the Mac or
its display sleeps on battery power. `low_power` specifies when Low Power Mode
is active: `never`, `always`, `battery` or `adapter`. On a Mac without a
battery, heimr omits the first two keys. On such a Mac `battery` is equivalent
to `never`, and `adapter` to `always`.

Some Macs also have a High Power Mode. heimr does not set this mode, and keeps
it active where Low Power Mode should be off. If `low_power` switches Low
Power Mode on instead, the plan states that High Power Mode is switched off.

The settings for the power adapter are described under
[`[headless]`](headless.md). Its keys `sleep` and `display_sleep` also apply on
battery power and can therefore contradict `battery_sleep` and
`battery_display_sleep`. If the section that sets these keys is more specific
than the one with the battery value, heimr ignores the battery value for that
Mac. Hence all Macs can share `battery_sleep`, while `heimr headless on` still
has its effect on a Mac mini. If both are in the same section, or if the
battery value is in the more specific one, they cannot be combined, and `heimr
check` reports the Mac concerned.

## Values heimr leaves alone

A configuration profile can set the firewall, the time zone or the battery
times on a Mac. If its value differs from the one in `heimr.toml`, heimr shows
the entry as `unreadable` with this reason and does not write it. The same
applies to functions that the Mac does not have, such as Low Power Mode on an
older model.
