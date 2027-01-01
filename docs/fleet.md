# Remote control

With remote control, one Mac can query the state of other Macs and instruct
them to apply the repository. The controlling Mac writes a signed request to
the repository, and the agent on the other Mac reads it within one minute.
Since each Mac fetches the requests from the Git host, no Mac needs an open
port for this. If one minute is too long, requests can be [sent
directly](#get-answers-within-seconds).

Remote control has to be allowed on each Mac itself, where the extent of the
permission is also set.

## Choose what others may do

| Mode | Permitted requests from other Macs |
|---|---|
| `off` | none, which is the default |
| `read` | `plan` and `doctor` |
| `settings` | in addition, apply and undo settings, app settings, appearance, menu bar, Dock and desktop picture |
| `manage` | in addition, apply and undo packages, services, dotfiles, Terminal profiles and the [default apps](default-apps.md#macos-asks-first) for mail and links, and run `upgrade`, but only from signed commits |

It is recommended to start with `read` or `settings`, since the mode can be
changed later.

## Add a Mac

In the following example, Laptop is the controlling Mac, and Studio should
accept requests. Studio requires Remote Login, which is switched on in System
Settings under General, Sharing:

![The Remote Login page of System Settings, switched on and open to administrators](images/remote-login.png)

The following command is run on Laptop:

```bash
heimr fleet add Studio --ssh me@studio.local
```

heimr asks which key should sign the requests and lists the keys found in
Secretive, in 1Password, in the SSH agent and in `~/.ssh`. A new key can also
be created. After the mode has been selected, the following steps are carried
out on Studio over a single SSH connection:

1. heimr is copied to Studio if it is missing.
2. The repository is cloned with a key that was created for the agent of
   Studio.
3. The mode and the key are shown and have to be confirmed.
4. The agent is installed, and its answers are trusted on Laptop.

The agent of Studio writes its answers to the repository and therefore requires
write access. If the Git host refuses its key, heimr registers it as a deploy
key. For github.com this is done with `gh`, and for gitlab.com and hosts that
begin with `gitlab.` with `glab`, provided that a login exists. For Forgejo and
Gitea a token in `FORGEJO_TOKEN` or `GITEA_TOKEN` is used. Otherwise heimr
copies the key to the clipboard, opens the corresponding page in the browser
and waits. If the address of the Git host in the browser differs from that in
SSH, `--web https://git.example.com` specifies it, and heimr stores it for
later use.

A token is sent only to a web address that was confirmed, either in the
question that names it or with `--web`. If the Git host or its port changes,
heimr asks again. An address that was suggested by another Mac, or that was
stored by a version before 0.4.0, appears only in the question. If it contains
a different host than the repository, the default answer is no.

If Studio already has a clone of the repository under a different address, for
example on a Git server that was used before, heimr shows both addresses and
asks whether they lead to the same repository on the same server. If the answer
is no, nothing is changed on Studio, and the command that changes its address
is printed.

If `heimr.toml` contains settings of apps that are not from Apple, heimr also
asks whether requests may change them. In mode `settings` this answer is
decisive for all requests. In mode `manage`, requests at a signed commit may
change these settings in any case, and the answer applies to requests at an
unsigned commit and to the agent.

If `heimr fleet add` is run again for a Mac, its current mode is shown and
preselected. If this mode results from `remote` under `[automation]`, the Mac
itself may allow more, and heimr asks before it reduces this permission. For
several Macs, heimr shows the mode of each one. If all of them have the same
mode, it is preselected, and otherwise `settings` is.

## Send a request

```bash
heimr fleet plan --machines Studio
heimr fleet apply --machines Studio --yes
heimr fleet status
```

`plan` shows the changes that are pending on Studio, `apply` instructs Studio
to make them, and `status` shows the last answer of every Mac. heimr waits two
minutes for the answers, and `--wait` sets a different time in seconds. A Mac
that is asleep answers after it has woken up, provided that the request is
still valid. A request is valid for 24 hours, and `--expires 3d` sets a
different period of up to `7d`. If remote control is off on a Mac, heimr
reports this and sends it no request.

A request contains no settings. Since Studio applies the pushed commit, `heimr
commit --push` has to be run first. Entries that Studio has never had are
omitted unless `--new` is given, and changes that were made on Studio itself
are never overwritten.

`heimr fleet upgrade --yes` updates the packages, and `heimr fleet doctor`
queries whether the Mac meets all requirements.

A Mac can refuse a request and then gives the reason, for example that its
repository contains uncommitted changes:

```text
× Studio  refused: the repository here has uncommitted changes: docs/catalog.md
```

`heimr fleet status` also lists every Mac that works with different commits
than the repository, and then returns exit code 1. If that Mac has commits
that were never pushed, `heimr commit --push` has to be run there and `heimr
sync` on the controlling Mac afterwards. If others have pushed in the meantime
as well, `heimr sync` is required there first, which combines the two.

If no branch is checked out in the repository of the other Mac, `git switch`
has to be run there with the name of the branch, for example `git switch main`.
If the branch was renamed or deleted on the Git host, `heimr sync` describes
how to follow another one. A branch that follows none on the Git host receives
no new commits either, and is reported as soon as Studio lacks a commit that
was pushed.

If the agent on a Mac could not fetch for 12 hours, or longer if it runs less
often, `heimr fleet status` states that this Mac receives no new commits. The
error message of Git on that Mac is shown together with a suggested remedy.
This message does not appear if the only cause is a missing network
connection. In that case the Mac cannot report either, and its last report
becomes stale.

All Macs of a fleet should follow the same branch. If Studio follows a
different one, `heimr fleet status` shows both branches as soon as Studio
lacks a commit that was pushed. Without `--ssh`, `plan` and `apply` require
the same commit on both Macs and therefore show the branches as well. If the
difference is intended, for example for a test, that Mac is excluded with
`--except Studio`.

## Take an apply back

```bash
heimr fleet undo Studio
```

This command has the same effect on Studio as [`heimr undo`](undo.md) run
there. heimr shows the time of the last run, its origin and the changed
entries, and then asks for confirmation. Without a terminal, `--yes` is
required. Since the last run may also have been started by the agent of Studio
or by a person at Studio, the list should be examined first.

The list is taken from the last report of Studio. If `heimr apply` is run on
Studio in the meantime, Studio refuses the request, because the request refers
to the run that was shown. With `--direct`, heimr requests a new list from
Studio first, which requires a second signature.

Values that were changed on Studio since that run are not reverted. The same
applies to all entries that are not covered by the mode or that require
administrator rights. They are listed in the answer. Packages are kept as well
unless `--packages` is given, which requires mode `manage` and a signed
commit. `--areas dock,defaults` restricts the command to these areas.

A second `heimr fleet undo` stops, so that a request that was sent twice by
mistake does not revert two runs. If a part of the run has not been reverted
on Studio, the second command offers this part. In both cases `--further`
continues with the run before.

With `--ssh`, heimr runs `heimr undo --yes` on the other Macs. No list is
shown beforehand, and every call reverts one further run.

A Mac with an older version of heimr does not support this request. This is
reported, and nothing is sent to it until `heimr upgrade heimr` has been run
there.

## Get answers within seconds

If Remote Login is switched on, a request can be sent to the other Mac
directly:

```bash
heimr fleet add Studio --direct
heimr fleet plan --machines Studio --direct
```

`fleet add --direct` creates a second key on Laptop that is used only for this
connection, and Studio asks whether it may be used. Studio then adds a line to
`~/.ssh/authorized_keys` that permits this key to start `heimr remote serve`
and nothing else. `fleet add --direct` can also be run for a Mac that is
already set up.

`fleet plan`, `apply`, `undo`, `doctor`, `upgrade` and `status` accept
`--direct`. The request is identical to the one that is otherwise written to
the repository. It has the same signature, is verified by Studio in the same
way, and is carried out by its agent. The address of Studio is required in
`heimr.toml`, as `ssh = "me@studio.local"`. Since Studio still fetches the
commit from the Git host, the commit has to be pushed first. If it cannot be
fetched, this is stated in the answer.

`status --direct` requests a new answer from each Mac. It therefore requires a
signature and accepts `--key` like the other commands. Without `--direct`,
`status` only reads the last answers from the repository.

heimr waits two minutes, and `--wait` sets a different time in seconds. If
Studio does not answer, heimr shows the reason and the same command without
`--direct`. It does not use the repository automatically. If the time was too
short, Studio continues its work, and `heimr fleet status` shows the answer
later. `fleet status` also shows the last direct answer if the report in the
repository is older.

The suggested command has the same options and contains only the Macs that were
sent a request but did not answer. Macs that were held back by `--canary` or
`--max-failures` are not included.

`--parallel`, `--canary` and `--max-failures` have the same meaning as with
[`--ssh`](#many-macs-at-once). With `--canary`, the other Macs receive no
request until the first ones have succeeded, and the request for the first
ones does not mention the others. With `--max-failures`, the Macs are divided
into groups of the size given by `--parallel`, and a group is started when the
previous one is complete. Each group receives a separate request. `--direct`
and `--ssh` cannot be combined.

A key with Touch ID asks for confirmation of each request. This is required
once for all Macs, twice with `--canary`, and once per group with
`--max-failures`. For 20 Macs with `--max-failures 2` this results in five
confirmations, or in two with `--parallel 10`. Every further confirmation is
requested only after the previous Macs have finished. If it is missed, heimr
reports this and sends no request to the remaining Macs.

An `apply` or `upgrade` that was sent through the repository may still be
waiting on Studio for its commit. `plan`, `doctor` and `status` with `--direct`
are still answered, and the waiting request is kept. A newer `apply`, `upgrade`
or `undo` with `--direct` replaces it as soon as Studio accepts the new
request, and the answer mentions the replacement. Through the repository, heimr
sends no `plan` or `doctor` while an `apply` or `upgrade` is waiting, because
the new request would take its place.

Direct requests can also be allowed without `fleet add`. The following command
prints the required key on Laptop:

```bash
heimr fleet key --direct
```

It is then allowed on Studio, in a terminal:

```bash
heimr remote direct on --key 'ssh-ed25519 AAAA... heimr direct Laptop'
```

With `--from 192.0.2.7`, Studio accepts connections with this key only from
that address. Several addresses can be given, separated by commas, as well as
ranges such as `198.51.100.0/24` and patterns such as `192.0.2.*`. A range has
to start with its first address, because sshd refuses others. Names such as
`laptop.local` are not supported, because sshd on macOS compares only
addresses. `heimr remote direct off` removes the line again.

## Work over SSH instead

With `--ssh`, `status`, `plan`, `apply`, `undo` and `upgrade` log in to the
other Mac and run heimr there. This does not require remote control on the
other side. The only requirements are an SSH key that the Mac accepts and its
address in `heimr.toml`:

```toml
[machine.Studio]
ssh = "me@studio.local"
```

```bash
heimr fleet status --ssh
heimr fleet apply --ssh --yes
```

heimr first checks that the other Mac follows the same repository. If this is
not the case, it is reported, and nothing is run there. `plan` and `apply`
then fetch the new commits on the other Mac before any other step.

The new commits cannot be taken over if no branch is checked out on that Mac,
if it follows a different branch or none on the Git host, or if `heimr sync`
fails. `plan` then shows the reason, and `apply` runs nothing on that Mac and
counts it as failed. Both return exit code 1. A failed `heimr sync` has no
consequence if the Mac already has the last pushed commit.

Since commits that have not been pushed are not available to other Macs,
`apply` stops until `heimr commit --push` has been run. If the branch of the
controlling Mac no longer exists on the Git host, `heimr sync` has to be run
first, which describes how to follow another one.

Entries that the other Mac has never had are omitted here too, and `--new`
cannot be combined with `--ssh`. For a new app or formula, a
[request](#send-a-request) with `--new` is required. If its installer needs an
administrator password, `heimr sync` and `heimr apply packages --all` have to
be run on that Mac instead.

heimr connects only to hosts that are listed in `known_hosts`. For settings
that require administrator rights, `--sudo each` asks for the password of each
Mac, and `--sudo once` uses one password for all of them. Touch ID for `sudo`
requires `--sudo each`.

If a Mac terminates the login because `ssh` offered too many keys, heimr
reports this. The correct key then has to be set with `IdentityFile` and
`IdentitiesOnly yes` for that host in `~/.ssh/config`.

If the connection to a Mac is lost during a command, heimr abandons it after
about one minute.

## Many Macs at once

`--machines` accepts names, patterns and profiles, `--profile` accepts only
profiles, and `--except` excludes individual Macs:

```bash
heimr fleet status --profile build
heimr fleet plan --machines Studio,@build
heimr fleet upgrade --machines 'node-*' --except node-07 --yes
```

`--profile build` and `@build` both denote every Mac whose section lists the
profile `build`. If a pattern matches no Mac, the command stops before
anything is run. Names can also be given directly after the command, as in
`heimr fleet plan Studio Atelier`. All Macs receive the same request, and a
key with Touch ID asks once. With `--direct`, [more than
one](#get-answers-within-seconds) request can be necessary.

With `--ssh` or `--direct`, the Macs can be processed in steps:

```bash
heimr fleet apply --ssh --canary 1 --max-failures 2 --yes
```

The first Mac is processed alone, and the others follow only if it succeeds.
After two failures no further Mac is started. A Mac that applied everything
but has entries that cannot be read is not counted as a failure, and is listed
with a warning. `--parallel` sets the number of Macs that are processed at the
same time, which is four by default. With `--sudo each` they are always
processed one at a time, and the output appears only in the terminal.
Otherwise the full output of each Mac is stored in
`~/Library/Logs/heimr/fleet`, in a folder named after the repository.

## Roll out in waves

`--canary` waits for the first Macs within a single command. In contrast,
`heimr fleet rollout` stores its progress, so that the first Macs can be
observed, for example for a day, before the others follow. It is also
available without `--ssh` and `--direct`:

```bash
heimr fleet rollout start --first Studio --wave 5
heimr fleet rollout status
heimr fleet rollout continue
```

`start` shows the waves, asks for confirmation and sends the request to the
first wave. `--first` accepts a number or names, and `--wave` sets the number
of Macs in each later wave. Without `--wave`, all remaining Macs form the
second wave. `--profile build` or names after `start` restrict the rollout to
these Macs, and `--areas` and `--new` have the same meaning as for `apply`.
The controlling Mac is never part of the rollout.

`continue` sends the request to the next wave once every Mac of the previous
one has reported success for exactly this commit. heimr lists each Mac that
delays the rollout together with the reason, which is one of the following:

- The Mac refused the request, failed or has not answered, or a request with
  `--direct` did not reach it.
- Nobody was logged in there, so that its settings are still pending.
- The Mac applied nothing and entries remain, for one of these reasons: they
  were also changed or reverted on that Mac, they are new, they cannot be read,
  the commit is not signed with a key that the Mac allows, they are not covered
  by its permission, or they require a decision at that Mac.
- Over SSH, a change there requires administrator rights, or macOS has to ask
  about a default app on its screen.
- The commit was reverted there.

A Mac that applied at least one entry is counted as successful, and `heimr
fleet rollout status` shows how many entries remain. The same holds for a Mac
without pending changes, or whose only pending changes require administrator
rights or a question from macOS on its screen, since a signed request always
omits these. With `--areas`, entries that a Mac does not allow in other areas
do not delay the rollout.

After the cause has been removed, `--retry` sends the request to the Mac again.
Alternatively, `--skip` continues without this Mac:

```bash
heimr fleet rollout continue --retry
heimr fleet rollout continue --skip Studio
```

If the connection fails while the request is being sent, heimr checks in the
repository whether it has arrived. If this cannot be determined, `status`
states that the Mac may or may not have applied the commit, and the rollout
waits. `--retry` is safe in this case. The new request replaces the first one,
and a Mac that has already applied the commit finds nothing left to do. Its
answer contains the run in which the commit was applied, and `status` shows
`applied 3 in an earlier run`. An older version of heimr on that Mac does not
report the run, and `status` then shows `nothing to apply`. After `heimr fleet
apply`, `undo` and `upgrade`, the request can also be repeated by running the
command again.

If the commit is reverted with `heimr fleet undo` on a Mac that already had it,
the rollout does not continue unless that Mac is skipped with `--skip`.
Otherwise it has to be ended. The same applies to `heimr undo` run on that Mac
itself. heimr learns of both only from the next report of that Mac, so that a
wave that is started before this report arrives is still sent.

Only the undo of a run that applied the commit is considered, regardless of
whether this run was started by an earlier request or by the agent. A `heimr
apply` that was run by hand on that Mac is not related to the rollout. Once
every wave has been completed, the rollout is finished, and a later undo does
not affect it. If the commit was reverted before the request arrived, that Mac
omits the entries concerned and lists them in its answer.

Over SSH, an older version of heimr on the other Mac does not report the run in
which it applied the commit. The rollout then stops, and `status` states that
the commit may have been reverted. In this case heimr should be updated there
before the request is sent again.

Every wave receives the commit with which the rollout was started. Since a Mac
applies only the current commit of its repository, nothing should be pushed
until the rollout has been completed. If the repository contains newer commits,
`continue` is refused. In this case `heimr fleet rollout stop` ends the
rollout, and a new one has to be started, which also updates the first Macs.

`stop` does not revert any change. A Mac that has not answered yet may still
apply the commit until the request expires. Applied changes are reverted with
[`heimr fleet undo`](#take-an-apply-back). Each repository can have only one
open rollout, which is known only to the Mac that started it.

A rollout does not restrict the background agent. If `auto_apply` in
`[automation]` contains areas, every Mac applies them independently, which is
stated when the rollout is started.

## All Macs in a script

```bash
heimr fleet status --json
heimr fleet plan --machines @build --json
heimr fleet doctor --json
```

Each command prints a list with one object per Mac. The exit codes are the
same as without `--json`. Every object contains all of the following fields,
and an unknown value is `null`:

| Field | Content |
|---|---|
| `machine`, `here` | the name, and whether it is the Mac on which the command is run |
| `state` | see below |
| `problem` | the reason for missing numbers, or any other problem |
| `mode` | the permission of other Macs there |
| `reported` | the time to which the numbers refer, in UTC |
| `heimr`, `macos`, `commit` | the versions, and the current commit of that Mac |
| `in_sync`, `apply`, `capture`, `conflict`, `new`, `unmanaged` | the number of entries in each status |
| `unread` | areas or entries that could not be read and are not included in the numbers |
| `updates` | the number of packages of which Homebrew has a newer version, without pinned ones |
| `pending` | with `plan`, with `--ssh` and for this Mac, the pending entries, each with `status` and `entry` |
| `pending_more` | the number of pending entries beyond those in `pending` |
| `findings` | with `doctor`, its findings, each starting with `problem:` or `note:` |
| `last_request` | `command`, `outcome`, `reason`, `sent`, `changed` and `left` of the last request |

`state` has one of the following values. It is `ok` if no problem occurred,
`failed` if the last run of the agent or the request failed, `refused` if the
Mac refused the request, `stale` if its report is too old, and `off` if remote
control is off. It is `not_trusted` or `no_report` if there is no valid
report, `not_asked` if no request was sent, `asked` if `--wait 0` was given,
and `no_answer` if the Mac did not answer.

A Mac sends at most 500 entries of a list, both through the repository and
with `--direct`. The number of the remaining ones is given in `pending_more`,
and any other list ends with a line such as `and 7 more`.

`--all-projects` does not support `--json`. The command has to be run for each
project with `--project`.

For use in a document or a spreadsheet, `heimr fleet report` prints a table
from the last reports, either as Markdown or with `--format csv`:

```bash
heimr fleet report
heimr fleet report --profile build --format csv > fleet.csv
```

The table contains the versions of heimr and macOS, the time of the last
report, the pending entries, the updates and the last error. Columns are empty
for a Mac whose version of heimr does not report them. In CSV, a cell that a
spreadsheet could interpret as a formula starts with `'`.

## Set up new Macs

A new Mac requires only its first account and Remote Login. Its section can be
added by the same command:

```bash
heimr fleet add node-03 --ssh admin@node-03.local --profile build
```

The command writes `[machine.node-03]` with this profile, commits and pushes
the section, and then sets up the Mac. If the other Mac has a different name,
heimr offers to rename it. If the Command Line Tools are missing, it offers to
run `heimr bootstrap` there.

The profile has to exist in `heimr.toml`, as `[profile.build]`, and the
repository must not contain uncommitted changes.

If the section exists in `heimr.toml` but not on the Git host, or if nothing
has been pushed yet, `heimr fleet add` offers to push first. The question
states how many other commits are included. If there are uncommitted changes
besides the section, the command stops and lists the files.

heimr copies itself only to a Mac with the same type of processor. For the
other type, Homebrew and heimr have to be installed on that Mac first, as
described in [Getting started](getting-started.md), before `heimr fleet add`
is run. If heimr was installed on this Mac with Homebrew or the installer
script, it offers to run the installer script there. After `cargo install
--git`, it offers the same command.

If several Macs are given, all of them are shown with the mode and the key,
and a single question is asked. A separate question is asked for a Mac on
which an earlier key would also gain or lose rights.

## A Mac without SSH

In this example the Mac is called Air. heimr is installed on it first, and
`heimr init <url>` is run there. Its section has to be present in `heimr.toml`
on both Macs.

`heimr fleet add Air` asks for the address of Air. If there is none, Return
leaves it empty. heimr then writes the public key to the repository, waits and
shows the command that has to be run on Air. It contains the selected mode, and
`--background` if this option was given:

```bash
heimr remote setup --mode settings
```

This command finds the key and asks for the first twelve characters of its
fingerprint, which the user reads from the screen of Laptop. In this way a key
that someone else has placed in the repository is not accepted. On Laptop,
`heimr fleet trust Air` then compares the key with which Air signs its answers.

`heimr fleet add Air` waits for a new report from Air. If the repository
contains only an older one, for example because all branches were copied to
another Git host, heimr shows the address of Laptop and asks whether Air
follows the same repository on the same server. `git remote -v` on Air shows
its address. If the question is answered with no, heimr prints the command that
changes the address of Air, and does not report the setup as complete.

If the repository is moved to another Git host, `git remote set-url` and `git
fetch` have to be run on Air, followed by the same `heimr remote setup`. This
command tests the access to the repository with the key of the agent, and shows
the key if the Git host refuses it.

## Allow packages and dotfiles

In mode `manage`, a request can install software, and signed commits are
therefore mandatory. `heimr fleet add Studio --mode manage` configures both
sides accordingly. Afterwards Git signs every commit in this repository with
the key of the controlling Mac, and Studio accepts only commits with this
signature. If the key is stored in Secretive, each commit requires Touch ID.

Commits from a Mac with a different key are not applied until this key is
allowed on Studio as well.

## Use another key, or a second Mac

`heimr fleet key` changes the key that signs the requests. Macs that allow the
old key refuse requests until `heimr fleet add` has been run again for each of
them. If Git was configured to sign commits by mode `manage`, it continues to
use the old key until `heimr fleet add` is run with `--mode manage`.

If requests are to be sent from a second Mac as well, that Mac needs a key of
its own, and `heimr fleet add` has to be run there. Keys that are already
allowed are kept.

If two Macs control Studio, they share its report, the last request and its
deploy key. `heimr fleet remove Studio` on one of them therefore ends the
control for both, as does `heimr remote off` on Studio. To end it for only one
of them, the following commands are run on Studio with the key of the Mac that
keeps the control:

```bash
heimr remote status
heimr remote allow --mode manage --key office.pub
```

This replaces the whole permission. The mode shown by `status` has to be
given, together with `--areas`, `--for` and `--poll` if they were used. Studio
then refuses requests signed with the key that was omitted.

After mode `manage`, Studio still accepts commits signed with that key. This
is ended by `heimr agent signers --remove` with its `.pub` file or its
fingerprint, since the name of the key is no longer known at this point. If
the excluded Mac pushes another commit signed with this key, Studio applies
nothing from then on, including later commits of the controlling Mac. The
solution is described under [Signed
commits](agent-security.md#signed-commits).

The excluded Mac can still read the reports of Studio. Its line for `--direct`
remains in `~/.ssh/authorized_keys` on Studio, but its requests are not
accepted. An ordinary SSH login, and therefore `--ssh`, also remains possible.
To end either of them, the line with the corresponding key is deleted on
Studio, since `heimr remote direct off` would remove the lines of all Macs.
`heimr fleet remove Studio` must not be run on the excluded Mac.

## Change it or switch it off

The following commands are run on the Mac that accepts the requests:

```bash
heimr remote status
heimr remote allow --mode read --key control.pub
heimr remote allow --mode settings --key control.pub --for 8h
heimr remote off
```

`status` shows the mode, the keys and the last request. `allow` always asks
for confirmation, and there is no option to skip the question. If this Mac
already had a permission, heimr first lists what the new one omits, such as a
key, areas or an end. With `--for` the permission ends automatically.

`off` takes effect immediately. A run of the agent that has already started
accepts no further request, but a request that is being carried out is
completed. The Mac writes a signed last answer, after which `heimr fleet
status` shows it as off. The lines that heimr wrote to
`~/.ssh/authorized_keys` are removed as well. `heimr remote direct off`
removes only these lines.

`off` affects only requests. After mode `manage`, the Mac still accepts
commits signed by the keys that were allowed, including those from an earlier
setup. `off` lists these keys and the lines that have to be deleted from the
list of signers. A single one is deleted with [`heimr agent signers
--remove`](agent-security.md#signed-commits). If the newest commit was signed
by a deleted key, the agent applies nothing until a commit signed by a
remaining key arrives.

`heimr remote off --forget-keys` also deletes the remaining data of remote
control. This comprises the lines that heimr wrote to the list of signers, the
key with which this Mac signs its reports and, if no agent is installed any
longer, the Git key of the agent. They are listed before the question for
confirmation. Lines that were written by the user, and a key with which Git
signs commits, are kept and listed. Since the deploy key may still be
registered at the Git host, heimr shows its page and fingerprint.

The keys are kept as long as the last report of this Mac cannot be written to
the repository, for example because the Git host is not reachable or the
deploy key was deleted there. In a terminal, heimr asks whether they should be
deleted nevertheless. In a script, `--without-report --yes` has to be given.
The old report then remains in the repository until `heimr fleet remove` is
run on the Mac that controls this one.

For a Mac without a display, the mode can be changed from the controlling Mac
by running `heimr fleet add` with another `--mode`.

The line `remote = "read"` under `[automation]` in `heimr.toml` reduces the
mode of all Macs. It cannot raise the mode of any Mac. With `remote = "off"`,
no Mac accepts a request until the line has been removed.

## Stop controlling a Mac

If Studio is still in use, `heimr remote off` has to be run there first, since
otherwise its agent writes the report to the repository again. `heimr fleet
remove Studio` then ends the control from this side, also for a Mac that was
sold or no longer starts. The following items are listed and deleted after
confirmation:

- the trust in the reports of Studio and the data that this Mac has stored
  about them,
- the branch `heimr/reports/Studio` and the last request in the repository,
- the name in a [rollout](#roll-out-in-waves),
- the log of its SSH runs, which is moved to the Trash, and its host key for
  `heimr fleet unlock`,
- the deploy key that heimr registered for it at the Git host, and
- the `[machine.Studio]` section with its files, as with [`heimr machine
  remove`](machines.md#remove-a-mac). Both are kept with `--keep-section`.

If another Mac controls Studio too, it loses the report, the request and the
deploy key as well. heimr states this before it asks for confirmation. [Use
another key, or a second Mac](#use-another-key-or-a-second-mac) describes how
the control is ended for one Mac only. On a Mac that does not control Studio,
the command deletes the data about Studio in the repository.

To remove heimr from the other Mac as well, [`heimr
uninstall`](troubleshooting.md#stop-using-heimr) is run there, or `heimr agent
uninstall` with a version before 0.4.0. If the Mac is replaced by a new one,
the procedure is described under [Replace a Mac](machines.md#replace-a-mac).

If a step fails, the remaining ones are still carried out, and heimr shows the
command that repeats it. An open rollout has to be completed first, or
`--keep-section` has to be given, because the rollout cannot continue after
the removal has been pushed.

### The deploy key

Studio can read and write the repository as long as its deploy key is
registered at the Git host. heimr records this key when `heimr fleet add`
offers it to the Git host, even if it is then added by hand. To delete it,
heimr requires a login in `gh` or `glab` for the hosts given
[above](#add-a-mac), or a token in `FORGEJO_TOKEN` or `GITEA_TOKEN` and a web
address that was confirmed for this Git host. `heimr fleet remove Studio --web
https://git.example.com` confirms an address, and heimr accepts it only if it
finds the key there.

Without this access, heimr shows the page and the title of the key, keeps its
record and returns exit code 1. The access can then be provided, after which
`heimr fleet remove Studio` is run again. Alternatively, the key can be deleted
by hand on that page. In a terminal, heimr then asks whether this has been
done. Later, or in a script, the following command confirms it:

```bash
heimr fleet remove Studio --key-deleted
```

This confirmation is accepted only if heimr cannot check the state itself. If
the Git host still lists the key or gives no answer, the record is kept, and
the exit code is 1. If the address of the repository does not belong to a Git
host that heimr supports, the key of a completed setup is shown only once, and
the exit code is 0. In this case the key should be deleted immediately.

For a Mac that was added with a version before 0.4.0, heimr has no record of
the key. Either `heimr fleet add Studio` is run first while the Mac is still
set up, or the key is deleted by hand. If a Mac was replaced and added again
under its name, `heimr fleet add` shows the old key, so that it can be
deleted.

If `heimr fleet add` ends prematurely, the key may already be registered at
the Git host. heimr reports this and shows `heimr fleet remove Studio
--keep-section`. For a Mac whose setup was never completed, this command
deletes only the key. A Mac that was already controlled keeps its old key
until a completed setup replaces it.

### When heimr keeps the key

If Studio continues under another name, it still requires the key. Two names
are treated as the same Mac if both are trusted with the same key, or if the
Mac was renamed with heimr. In this case the key is kept, and heimr shows the
command that removes both names and the key, such as `heimr fleet remove
Studio Office`. A name that the Mac no longer uses does not prevent the
deletion. If the reports cannot be fetched, or if one of them has a date later
than the clock of the controlling Mac, the key is kept for the time being.

Nothing is changed while heimr cannot determine whether Studio continues under
another name. This is the case if the [new computer
name](machines.md#settle-a-new-computer-name) of Studio has not been settled
yet, and `heimr fleet status` then shows the command that settles it. It is
also the case if the key of Studio has signed a recent report under a name that
this Mac does not associate with Studio. If it is the new name of a known Mac,
the name can be trusted with `heimr fleet trust`, or both names can be removed
together.

`heimr fleet remove Studio --delete-key` deletes the key regardless of the
reports. Another Mac that uses the same key then loses its access as well and
is listed. A key that was deleted in this way is not offered again by `heimr
fleet add`.

Two Macs can share one key, for example because Migration Assistant copied the
files of heimr to a new Mac. The key is also kept in this case. To give one of
them a key of its own, the following commands have to be run on it in the given
order, and the Mac has to be added again with `heimr fleet add`:

```bash
heimr agent uninstall
heimr remote off --forget-keys
```

heimr lists the shared key at the end. It must nevertheless remain at the Git
host, because the other Mac still uses it and would lose its access. If the key
has already been deleted there, the second command also requires
`--without-report`, because the last report can no longer be written to the
repository.

## When no answer comes

`heimr doctor --remote` on the other Mac checks the mode, the agent, the keys
and the access to the repository, and reports which step is missing. `heimr
remote status` shows the last lines of its log there. The complete log is
stored in `~/Library/Logs/heimr`, in a file whose name starts with `remote`,
and contains every request with the key that signed it.

With `--direct`, the reason is shown next to the Mac. If Studio "does not take
the key for direct requests", `heimr fleet add Studio --direct` has to be run.
A refusal without a reason means that Studio could not identify the sender and
therefore discloses no details. Possible causes are that remote control is off
there, that Studio does not allow the signing key, or that another Mac was
connecting at the same moment. Studio processes one direct request at a time
and reports this to the next one.

If no user is logged in on Studio, only the [background agent](headless.md) can
accept the request. It checks for new requests once a minute.

The Git host has to permit force pushes to the branch `requests` and to the
branches under `heimr/reports/`, because heimr replaces their commit each
time. The deploy key of each Mac requires write access.

If the Macs belong to several owners, each owner should have [a separate
repository](projects.md). The checks that a Mac performs before it carries out
a request are described in [Remote control security](remote-security.md).
