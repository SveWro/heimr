# Remote control

With remote control, one Mac can ask others for their state and tell them to
apply the repository. The Mac you sit at puts a signed request into the
repository, and the agent on the other Mac picks it up within a minute. The other
Macs need no open port for this. If a minute is too long,
[send requests directly](#get-answers-within-seconds).

Each Mac has to allow this itself, and it decides how far that goes.

## Choose what others may do

| Mode | Other Macs may |
|---|---|
| `off` | nothing, which is the default |
| `read` | ask for `plan` and `doctor` |
| `settings` | also apply settings, app settings, appearance, menu bar, Dock and desktop picture, and undo that |
| `manage` | also apply and undo packages, services, dotfiles, Terminal profiles and the [default apps](default-apps.md#macos-asks-first) for mail and links, and run `upgrade`, but only from signed commits |

Start with `read` or `settings`. You can change it later.

## Add a Mac

Here Laptop is the Mac you sit at, and Studio should take requests. Studio needs
Remote Login, under General, Sharing in System Settings:

![The Remote Login page of System Settings, switched on and open to administrators](images/remote-login.png)

On Laptop, run:

```bash
heimr fleet add Studio --ssh me@studio.local
```

heimr asks which key should sign your requests and shows those it finds in
Secretive, in 1Password, in your SSH agent and in `~/.ssh`. It can also create
one. Then it asks for the mode. After that it goes through these steps on Studio
over a single SSH connection:

1. It copies heimr there if it is missing.
2. It clones the repository with a key made for Studio's agent.
3. It shows the mode and the key, and you confirm both.
4. It installs the agent and trusts Studio's answers.

Studio's agent needs write access to the repository for its answers. When the Git
host refuses its key, heimr adds it as a deploy key. It uses `gh` for github.com and
`glab` for gitlab.com and hosts that begin with `gitlab.`, if you are logged in
there, and on Forgejo and Gitea a token in `FORGEJO_TOKEN` or `GITEA_TOKEN`.
Otherwise it copies the key to the clipboard, opens the right page in your browser
and waits for you. If your Git host has another address in the browser than in SSH,
name it with `--web https://git.example.com`. heimr remembers it.

heimr sends a token only to a web address you confirmed, by saying yes to the
question that names it or with `--web`. When the Git host or its port changes, heimr
asks again. An address that another Mac offers, or that heimr noted before 0.4.0,
only appears in the question. If it names another host than the repository, Return
answers no.

If Studio already has a copy of the repository under another address than yours,
for example on the Git server you used before, heimr names both and asks whether
they lead to the same repository on the same server. After a no it changes
nothing on Studio and prints the command that moves it to your address.

When `heimr.toml` has settings of apps that aren't from Apple, heimr also asks
whether requests may change those. In mode `settings`, that answer decides. In
mode `manage`, requests at a signed commit may change them either way, and the
answer counts for requests at an unsigned commit and for the agent.

If you run `heimr fleet add` for a Mac again, heimr names the mode the Mac has
so far and starts the list with it. If `remote` under `[automation]` holds the
Mac at that mode, the Mac itself may allow more, and heimr asks before it lowers
that. With several Macs it names the mode of each.
It starts with their mode only when all of them have the same one, and otherwise
with `settings`.

## Send a request

```bash
heimr fleet plan --machines Studio
heimr fleet apply --machines Studio --yes
heimr fleet status
```

`plan` shows what Studio would change, `apply` tells it to go ahead, and
`status` shows the last answer of every Mac. heimr waits two minutes for the
answers, and `--wait` sets another time in seconds. A Mac that is asleep answers
when it wakes up, as long as the request is still valid. That is 24 hours, and
`--expires 3d` sets another time, up to `7d`. A Mac whose remote control is off
gets no request, and heimr says so.

A request contains no settings. Studio applies the commit you have pushed, so
run `heimr commit --push` first. Entries Studio has never had are left out
unless you add `--new`, and what someone changed on Studio itself always stays.

`heimr fleet upgrade --yes` updates the packages, and `heimr fleet doctor` asks
whether the Mac is ready.

A Mac can also refuse and then says why, for example because someone left
something uncommitted there:

```text
× Studio  refused: the repository here has uncommitted changes: docs/catalog.md
```

`heimr fleet status` also names a Mac that works with other commits than the
repository and returns exit code 1. If that Mac has commits that were never
pushed, run `heimr commit --push` there and then `heimr sync` on your Mac. If
others have pushed in the meantime as well, `heimr sync` comes first there and
combines the two. If no branch is checked out in its repository, run
`git switch` there with the name of the branch, for example `git switch main`. If
the branch was renamed or deleted on the Git host, `heimr sync` says how to
follow another one. A branch that follows none on the Git host gets no new
commits either, and heimr names it as soon as Studio lacks a commit you have
pushed.

If the agent on a Mac could not fetch for 12 hours (longer if it runs less often),
`heimr fleet status` says that this Mac gets no new commits. It shows what Git
said there and what to do about it. Hours without a connection alone don't bring
this up. That Mac can't report in that time, and its last report turns stale.

All Macs of a fleet should follow the same branch. If Studio follows another
one, `heimr fleet status` names both branches when Studio lacks a commit you
have pushed. Without `--ssh`, `plan` and `apply` need the very same commit on
both Macs, so they name the branches as well. If you want it that way, for
example to try something out there, leave that Mac out with `--except Studio`.

## Take an apply back

```bash
heimr fleet undo Studio
```

This does on Studio what [`heimr undo`](undo.md) does there. heimr shows when the
last run was, what started it and which entries it changed, and then asks.
Without a terminal it needs `--yes`. The last run can also be one that Studio's
agent or someone at Studio started, so look at the list first.

heimr reads that list from Studio's last report. If somebody runs `heimr apply`
on Studio in the meantime, Studio refuses the request, because it names the run
you saw. With `--direct`, heimr asks Studio for a new list first. That takes a
second signature.

Whatever changed on Studio since that run stays, and so does everything the mode
doesn't cover or that needs administrator rights. The answer lists it. Packages
stay too unless you add `--packages`, which needs mode `manage` and a signed
commit. `--areas dock,defaults` limits it to these areas.

A second `heimr fleet undo` stops, so that a request sent twice by mistake
doesn't go back two runs. If something of the run is left on Studio, the second
one offers what is left. `--further` goes on with the run before in both cases.

With `--ssh`, heimr runs `heimr undo --yes` on the other Macs. There is no list
beforehand, and every call goes back one run further.

A Mac with an older heimr can't do this. heimr says so and sends it nothing,
until you have run `heimr upgrade heimr` there.

## Get answers within seconds

If the other Mac has Remote Login on, a request can go there directly:

```bash
heimr fleet add Studio --direct
heimr fleet plan --machines Studio --direct
```

`fleet add --direct` makes a second key on Laptop that is only for the way there,
and Studio asks whether it may be used. Then Studio gets a line in
`~/.ssh/authorized_keys` that lets this key start `heimr remote serve` and
nothing else. You can run `fleet add` with `--direct` for a Mac that is already
set up, too.

`fleet plan`, `apply`, `undo`, `doctor`, `upgrade` and `status` take `--direct`. The
request is the same one that otherwise goes into the repository. It has the same
signature, Studio checks it the same way, and its agent runs it. Studio also
needs its address in `heimr.toml`, as `ssh = "me@studio.local"`. It still fetches
the commit from the Git host, so push first. If it can't get the commit, its
answer says so.

`status --direct` asks each Mac for a new answer, so it needs your signature and
takes `--key` like the others. Without `--direct`, `status` only reads the last
answers in the repository.

heimr waits two minutes, and `--wait` sets another time in seconds. If Studio
doesn't answer, heimr says why and names the same command without `--direct`. It
doesn't switch to the repository by itself. When the time was too short, Studio
goes on working, and `heimr fleet status` shows the answer later. `fleet status`
also shows the last direct answer when the report in the repository is older.

If a Mac didn't answer, the command heimr names has the same options and only
the Macs that were asked. Macs that `--canary` or `--max-failures` kept from
starting aren't in it.

`--parallel`, `--canary` and `--max-failures` work as they do with
[`--ssh`](#many-macs-at-once). With `--canary`, the other Macs get no request
until the first ones have succeeded, and the request for the first ones doesn't
name the others. With `--max-failures`, heimr goes in groups as large as
`--parallel` says and starts a group when the one before it is done. Every group
gets its own request. `--direct` and `--ssh` don't go together.

A key with Touch ID asks for each request. That is once for all Macs, twice with
`--canary`, and once per group with `--max-failures`. For 20 Macs with
`--max-failures 2`, that makes five times, or twice with `--parallel 10`. The
second question comes only when the first Macs are done. If you miss it, the
remaining Macs get no request, and heimr says so.

An `apply` or `upgrade` you sent through the repository may still wait on Studio
for its commit. `plan`, `doctor` and `status` with `--direct` get their answer
anyway, and the waiting request stays. A newer `apply`, `upgrade` or `undo` with
`--direct` replaces it as soon as Studio accepts it, and the answer says so.
Through the repository, heimr sends no `plan` or `doctor` while an `apply` or
`upgrade` still waits, because it would take its place.

Without `fleet add`, do it by hand. Print the key on Laptop:

```bash
heimr fleet key --direct
```

Then allow it on Studio, in a terminal:

```bash
heimr remote direct on --key 'ssh-ed25519 AAAA... heimr direct Laptop'
```

With `--from 192.0.2.7`, Studio takes connections with this key only from that
address. It accepts several, separated by commas, ranges such as
`198.51.100.0/24` and patterns such as `192.0.2.*`. A range has to start with its
first address, because sshd refuses others. Names such as `laptop.local` don't
work, because sshd on macOS compares only addresses. `heimr remote direct off`
removes the line again.

## Work over SSH instead

With `--ssh`, `status`, `plan`, `apply`, `undo` and `upgrade` log in to the other
Mac and run heimr there. This needs no remote control on the other side, only an SSH
key that Mac accepts and its address in `heimr.toml`:

```toml
[machine.Studio]
ssh = "me@studio.local"
```

```bash
heimr fleet status --ssh
heimr fleet apply --ssh --yes
```

heimr first checks that the other Mac follows the same repository. If it follows
another one, heimr says so and runs nothing there. `plan` and `apply` then take
the new commits on the other Mac before they do anything else.

Sometimes your commits don't arrive there, because no branch is checked out, that
Mac follows another branch or none on the Git host, or `heimr sync` fails on it.
`plan` then names the reason, and `apply` runs nothing on that Mac and counts it
as failed. Both return 1. A failed `heimr sync` doesn't matter if the Mac already
has the last commit you pushed. Commits you haven't pushed can't arrive anywhere,
so `apply` stops until you have run `heimr commit --push`. If the branch your own
Mac follows is gone from the Git host, run `heimr sync` first; it says how to
follow another one.

Entries the other Mac has never had are left out here too, and `--new` doesn't go
with `--ssh`. For a new app or formula, send a [request](#send-a-request) with
`--new`. If its installer wants an administrator password, run `heimr sync` and
`heimr apply packages --all` on that Mac instead.

heimr connects only to hosts that are already in `known_hosts`. For settings that
need administrator rights, `--sudo each` asks for the password of each Mac and
`--sudo once` uses one for all of them. Touch ID for `sudo` needs `--sudo each`.

If a Mac ends the login because `ssh` offered it too many keys, heimr says so. Name
the right one with `IdentityFile` and `IdentitiesOnly yes` for that host in
`~/.ssh/config`.

When the connection to a Mac dies in the middle of a command, heimr gives up on
it after about a minute.

## Many Macs at once

`--machines` takes names, patterns and profiles, `--profile` takes profiles
alone, and `--except` leaves some Macs out:

```bash
heimr fleet status --profile build
heimr fleet plan --machines Studio,@build
heimr fleet upgrade --machines 'node-*' --except node-07 --yes
```

`--profile build` and `@build` both mean every Mac whose section lists the
profile `build`. A pattern that fits no Mac stops the command before anything
runs. Names can also stand right after the command, as in
`heimr fleet plan Studio Atelier`. One request goes to all of them, and a key
with Touch ID asks once. With `--direct` there can be [more than
one](#get-answers-within-seconds).

With `--ssh` or `--direct` you can go step by step:

```bash
heimr fleet apply --ssh --canary 1 --max-failures 2 --yes
```

The first Mac runs alone, and the others follow only if it succeeds. After two
failures heimr starts no further ones. A Mac that applied everything but has
entries it can't read isn't a failure, and heimr names it with a warning.
`--parallel` sets how many run at the same time, four unless you say otherwise.
With `--sudo each` it is always one at a time, and the output appears only in the
terminal. Otherwise the full output of each Mac is in
`~/Library/Logs/heimr/fleet`, in a folder named after the repository.

## Roll out in waves

`--canary` waits for its first Macs within one command. `heimr fleet rollout`
remembers how far it got, so you can look at the first Macs for a day before the
others follow. It also works without `--ssh` and `--direct`:

```bash
heimr fleet rollout start --first Studio --wave 5
heimr fleet rollout status
heimr fleet rollout continue
```

`start` shows the waves, asks, and sends the first one its request. `--first`
takes a number or names, and `--wave` says how many Macs each later wave has.
Without it, all the others are the second wave. `--profile build` or names after
`start` limit the rollout to these Macs, and `--areas` and `--new` work as they
do with `apply`. This Mac is never part of it.

`continue` sends the next wave its request once every Mac of the last one has
reported success for exactly this commit. heimr names each Mac that holds the
rollout up, and why:

- It refused, failed or hasn't answered, or a request with `--direct` didn't reach
  it.
- Nobody was logged in there, so its settings still wait.
- It applied nothing and left entries behind. Somebody changed them on that Mac
  too or took them back there, they are new, heimr can't read them, the commit
  isn't signed with a key that Mac allows, its permission doesn't cover them, or
  they are held for a person at that Mac.
- Over SSH, a change there needs administrator rights, or macOS wants to ask about
  a default app at its screen.
- The commit was taken back there.

A Mac that applied at least one entry passes, and `heimr fleet rollout status` says
how many it left. So does a Mac that had nothing to do, or nothing except changes
that need administrator rights or a question from macOS at its screen. A signed
request always leaves those out. With `--areas`, entries that a Mac doesn't allow in
other areas don't hold the rollout up.

Fix the cause and ask it again, or leave it behind:

```bash
heimr fleet rollout continue --retry
heimr fleet rollout continue --skip Studio
```

If the connection breaks while heimr sends the request, heimr looks into the
repository to see whether it arrived. When it can't find out, `status` says that
the Mac may or may not have applied, and the rollout waits. You can use `--retry`
then without harm. The new request replaces the first one, and a Mac that has
already applied the commit finds nothing left to do. Its answer names the run in
which it applied the commit, and `status` says `applied 3 in an earlier run`. An
older heimr on that Mac names no run, and `status` then says `nothing to apply`.
You can also ask again after `heimr fleet apply`, `undo` and `upgrade`, by typing
the command once more.

If you take the commit back with `heimr fleet undo` on a Mac that already had it,
the rollout stays where it is until you end it or leave that Mac behind with
`--skip`. The same goes for `heimr undo` typed at that Mac. heimr learns both
from the next report of that Mac, so a wave you send before that report arrives
still goes out.

Only an undo of a run that applied the commit counts, whether an earlier request or
the agent there started it. A `heimr apply` that somebody typed at that Mac isn't
tied to the rollout. Once every wave has gone through, the rollout is finished, and
an undo after that changes nothing about it. If the commit was taken back before the
request came, that Mac leaves those entries alone and its answer names them.

Over SSH, an older heimr on the other Mac doesn't say in which run it applied the
commit. The rollout then stops, and `status` says that the commit may have been
taken back. Update heimr there before you ask that Mac again.

Every wave gets the commit the rollout started with. A Mac applies only the
commit its repository is at, so push nothing until the rollout is done. If the
repository has moved on, `continue` refuses. Then end the rollout with
`heimr fleet rollout stop` and start a new one, which also brings the first Macs
up to date.

`stop` takes nothing back. A Mac that hasn't answered yet may still apply until
its request expires, and [`heimr fleet undo`](#take-an-apply-back) takes back
what was applied. Only one rollout per repository can be open, and only the Mac
that started it knows about it.

A rollout doesn't hold back the background agent. If `auto_apply` in
`[automation]` names areas, every Mac applies them by itself, and heimr says so
when you start.

## All Macs in a script

```bash
heimr fleet status --json
heimr fleet plan --machines @build --json
heimr fleet doctor --json
```

Each prints a list with one object per Mac. The exit codes are the same as
without `--json`. Every object has all of these fields, and one heimr doesn't
know is `null`:

| Field | Content |
|---|---|
| `machine`, `here` | the name, and whether it is the Mac you sit at |
| `state` | see below |
| `problem` | why there are no numbers, or what else is wrong |
| `mode` | what other Macs may do there |
| `reported` | when the numbers were true, in UTC |
| `heimr`, `macos`, `commit` | the versions, and the commit that Mac is at |
| `in_sync`, `apply`, `capture`, `conflict`, `new`, `unmanaged` | how many entries are in each status |
| `unread` | areas or entries it couldn't read, which the numbers leave out |
| `updates` | how many packages Homebrew has a newer version of, without pinned ones |
| `pending` | with `plan`, with `--ssh` and for this Mac, the entries that wait, each with `status` and `entry` |
| `pending_more` | how many more entries wait than `pending` names |
| `findings` | with `doctor`, what it found, each starting with `problem:` or `note:` |
| `last_request` | `command`, `outcome`, `reason`, `sent`, `changed` and `left` of the last request |

`state` is `ok`, or `failed` when the last run of the agent or the request
failed, `refused` when the Mac refused the request, `stale` when its report is
too old, `off` when remote control is off, `not_trusted` or `no_report` when no
report counts, `not_asked` when it got no request, `asked` when `--wait 0` didn't
wait, and `no_answer` when it was silent.

A Mac sends at most 500 entries of a list through the repository or with
`--direct`. `pending_more` has the number of the others, and any other list ends
with a line such as `and 7 more`.

`--all-projects` has no `--json`. Run it for each project with `--project`.

For a document or a spreadsheet, `heimr fleet report` prints a table from the
last reports, as Markdown or with `--format csv`:

```bash
heimr fleet report
heimr fleet report --profile build --format csv > fleet.csv
```

It has the versions of heimr and macOS, the time of the last report, the
entries that wait, the updates and the last error. Columns stay empty for a Mac
whose heimr is too old to report them. In CSV, a cell that a spreadsheet could
take for a formula starts with `'`.

## Set up new Macs

A new Mac needs only its first account and Remote Login. heimr can add its
section as well:

```bash
heimr fleet add node-03 --ssh admin@node-03.local --profile build
```

It writes `[machine.node-03]` with that profile, commits and pushes it and then
sets the Mac up. If the other Mac has a different name, heimr offers to rename
it. If the Command Line Tools are missing, it offers to run `heimr bootstrap`
there.

The profile has to be in `heimr.toml` already, as `[profile.build]`, and
everything in the repository has to be committed.

If the section is already in `heimr.toml` but not on the Git host yet, or
nothing was ever pushed, `heimr fleet add` offers to push first. Its question
counts the other commits that go along. While anything besides the section is
uncommitted, it stops and names the files.

heimr copies itself only to a Mac with the same kind of processor. For the other
kind, install Homebrew and heimr on that Mac first, as in
[Getting started](getting-started.md), and then run `heimr fleet add`. If heimr
came from Homebrew or the installer script here, it offers to run the installer
script there. After `cargo install --git`, it offers the same command. With
several Macs on the command line, heimr shows all of them with the mode and the
key and asks once. It asks again for a Mac where an earlier key would get more
rights as well, or lose some.

## A Mac without SSH

Install heimr on the Air first and run `heimr init <url>` there. Its section has
to be in `heimr.toml` on both Macs.

`heimr fleet add Air` asks for the address of the Air. Press Return if there is
none. heimr puts your public key into the repository, waits and shows the command
for the Air. It carries the mode you chose, and `--background` if you gave that:

```bash
heimr remote setup --mode settings
```

It finds the key and asks for the first twelve characters of its fingerprint,
which you read from the screen of Laptop. That way a key someone else has put
there isn't accepted. Back on Laptop, `heimr fleet trust Air` compares the key
the Air signs its answers with.

`heimr fleet add Air` waits for a new report from the Air. If only an older one is
in the repository, for example because you copied all branches to another Git
host, heimr names the address of Laptop and asks whether the Air follows the same
repository on the same server. `git remote -v` on the Air shows its address. After
a no, heimr prints the command that moves the Air and doesn't call it ready.

When you move the repository to another Git host, run `git remote set-url` and
`git fetch` on the Air and then the same `heimr remote setup` again. It tries the
repository with the key of the agent and shows that key if the Git host refuses
it.

## Allow packages and dotfiles

Mode `manage` lets a request install software and insists on signed commits.
`heimr fleet add Studio --mode manage` sets that up on both sides. From then on,
Git signs every commit in this repository with your key, and Studio takes only
commits with that signature. With a key in Secretive, each commit asks for Touch
ID.

Commits from a Mac with another key wait until that key is allowed on Studio
too.

## Use another key, or a second Mac

`heimr fleet key` changes the key that signs your requests. Macs that allow the
old key refuse them until you run `heimr fleet add` for each again. If mode
`manage` made Git sign your commits, Git keeps using the old key until you run
`heimr fleet add` with `--mode manage`.

To send requests from a second Mac, give it a key of its own and run
`heimr fleet add` there. The keys that are already allowed stay.

Two Macs that control Studio share its report, the last request and its deploy key.
`heimr fleet remove Studio` on one of them ends the control for both, and so does
`heimr remote off` on Studio. To end it for one of them, run this on Studio with the
key of the other one:

```bash
heimr remote status
heimr remote allow --mode manage --key office.pub
```

This replaces the whole permission. Give the mode that `status` shows, and also
`--areas`, `--for` and `--poll` if you used them. Studio then refuses requests signed
with the key you left out.

After mode `manage`, Studio still takes commits signed with that key.
`heimr agent signers --remove` with its `.pub` file or fingerprint ends that; the
name of the key no longer works by then. If the Mac you left out pushes another
commit signed with it, Studio applies nothing from there on, not even your later
commits. [Signed commits](agent-security.md#signed-commits) has the way out.

The Mac you left out can still read the reports of Studio. Its line for `--direct`
stays in `~/.ssh/authorized_keys` on Studio, but no request it brings counts. A
normal SSH login goes on too, and `--ssh` with it. To end either, delete the line
with that key on Studio; `heimr remote direct off` would remove the lines of all
Macs. Don't run `heimr fleet remove Studio` on the Mac you left out.

## Change it or switch it off

On the Mac that takes requests:

```bash
heimr remote status
heimr remote allow --mode read --key control.pub
heimr remote allow --mode settings --key control.pub --for 8h
heimr remote off
```

`status` shows the mode, the keys and the last request. `allow` always asks, and
there is no flag to skip that. If this Mac already had a permission, heimr first
names what the new one leaves out, such as a key, areas or an end. With `--for`, it
ends by itself.

`off` works at once. A run of the agent that has already started takes no request
after that, but a request it is already carrying out goes on to its end. The Mac
leaves a signed last answer, and `heimr fleet status` shows it as off. The lines
heimr wrote to `~/.ssh/authorized_keys` go as well. `heimr remote direct off`
removes only those.

`off` ends requests only. After mode `manage`, the Mac still takes commits signed by
the keys that were allowed, also by those from an earlier setup. `off` names these
keys and the lines to delete from the list of signers.
[`heimr agent signers --remove`](agent-security.md#signed-commits) deletes a single
one. If the newest commit was signed by a key you delete, the agent applies nothing
until a commit signed by a remaining key arrives.

`heimr remote off --forget-keys` also deletes what remote control leaves behind.
That is the lines heimr wrote to the list of signers, the key this Mac signs its
reports with and, if no agent is installed any more, the agent's Git key. It shows
them and asks. Lines you wrote yourself stay and are named, and so does a key that
Git signs commits with. The Git host may still list the deploy key, so heimr shows you
its page and fingerprint.

The keys stay as long as the last report of this Mac can't get into the repository,
for example because the Git host is not reachable or the deploy key was deleted
there. In a terminal, heimr asks whether to delete them all the same. In a script,
add `--without-report --yes`. The old report then stays in the repository until
`heimr fleet remove` runs on the Mac that controls this one.

On a Mac without a display, `heimr fleet add` with another `--mode` changes it
from here.

To lower the mode of all Macs, set `remote = "read"` under `[automation]` in
`heimr.toml`. It can't raise the mode of any Mac. With `remote = "off"`, no Mac
takes a request until the line is gone.

## Stop controlling a Mac

If Studio is still in use, run `heimr remote off` there first. Otherwise its agent
writes the report into the repository again. Then `heimr fleet remove Studio` ends
the control from this side, also for a Mac that was sold or no longer starts. It
shows what goes and asks before it changes anything:

- the trust in the reports of Studio and what this Mac noted about them,
- the branch `heimr/reports/Studio` and the last request in the repository,
- the name in a [rollout](#roll-out-in-waves),
- the log of its SSH runs, which goes to the Trash, and its host key for
  `heimr fleet unlock`,
- the deploy key heimr added for it on your Git host, and
- the `[machine.Studio]` section with its files, as with
  [`heimr machine remove`](machines.md#remove-a-mac). `--keep-section` leaves both.

If another Mac controls Studio too, it loses the report, the request and the deploy
key as well, and heimr says so before it asks.
[Use another key, or a second Mac](#use-another-key-or-a-second-mac) shows how to end
the control for one Mac only. On a Mac that doesn't control Studio, the command
deletes what the repository holds for it.

To take heimr off the other Mac as well, run
[`heimr uninstall`](troubleshooting.md#stop-using-heimr) there, or
`heimr agent uninstall` with a heimr older than 0.4.0. For a Mac that a new one
takes over from, see [Replace a Mac](machines.md#replace-a-mac).

If a step fails, the rest is still done, and heimr names the command that tries
again. While a rollout is open, finish it first or take `--keep-section`, because it
can't go on once the removal is pushed.

### The deploy key

Studio can read and write the repository as long as its deploy key is on the Git
host. heimr notes the key when `heimr fleet add` offers it there. To delete it,
heimr needs a login in `gh` or `glab` for the hosts named [above](#add-a-mac), or a
token in `FORGEJO_TOKEN` or `GITEA_TOKEN` and a web address you confirmed for this
Git host. `heimr fleet remove Studio --web https://git.example.com` confirms one,
and heimr takes it only if it finds the key there.

Without that access, heimr names the page and the title of the key, keeps its note
and ends with 1. You can give it access and run `heimr fleet remove Studio` again.
Or you delete the key on that page yourself and tell heimr so. In a terminal it
asks, and later or in a script this does it:

```bash
heimr fleet remove Studio --key-deleted
```

heimr takes your word only where it can't look for itself. If the Git host still
lists the key or gives no answer, the note stays and the command ends with 1. If the
address of the repository names no Git host heimr knows, heimr names the key of a
finished setup only once and ends with 0, so delete it right away.

For a Mac that was added before 0.4.0, heimr has no note. Run
`heimr fleet add Studio` first while it is still set up, or delete the key by hand.
If a Mac was replaced and added again under its name, `heimr fleet add` names the
old key, so that you can delete it.

When `heimr fleet add` ends early, the key can already be on the Git host. heimr
says so and names `heimr fleet remove Studio --keep-section`. For a Mac whose setup
was never finished, that deletes only this key. A Mac that was already under control
keeps its old key until a finished setup replaces it.

### When heimr keeps the key

If Studio goes on under another name, it still needs the key. Two names count as one
Mac if you trust both with the same key, or if you renamed the Mac with heimr. The
key stays then, and heimr names the command that removes both names and the key,
such as `heimr fleet remove Studio Office`. A name the Mac no longer uses doesn't
keep it. If heimr can't fetch the reports, or one of them is dated ahead of the
clock of your Mac, the key stays for now.

heimr changes nothing while it can't tell whether Studio goes on under another name.
Either the [new computer name](machines.md#settle-a-new-computer-name) of Studio
isn't settled yet, and `heimr fleet status` names the command for that. Or the key
of Studio also signed a recent report under a name this Mac doesn't know as Studio.
If that is a Mac of yours with a new name, trust the name with `heimr fleet trust`,
or remove the names together.

`heimr fleet remove Studio --delete-key` deletes the key whatever the reports say.
Another Mac that uses the same key loses its access too, and heimr names it.
`heimr fleet add` doesn't offer a key again that was deleted this way.

Two Macs can share one key, for example because Migration Assistant copied heimr's
files to a new one. The key stays then as well. To give one of the two a key of its
own, run these on it, in this order, and add it again with `heimr fleet add`:

```bash
heimr agent uninstall
heimr remote off --forget-keys
```

Leave the shared key on the Git host, even though heimr names it there at the end.
The other Mac still uses it and would lose its access. If the key is already deleted
there, the second command also needs `--without-report`, because the last report
can't get into the repository any more.

## When no answer comes

`heimr doctor --remote` on the other Mac checks the mode, the agent, the keys
and the access to the repository, and says which step is missing.
`heimr remote status` there shows the last lines of its log. All of it is in
`~/Library/Logs/heimr`, in a file whose name starts with `remote`, and lists
every request with the key that signed it.

With `--direct`, heimr names the reason next to the Mac. If Studio "does not take
the key for direct requests", run `heimr fleet add Studio --direct`. A refusal
without a reason means that Studio doesn't tell a caller it can't identify more
than that. Remote control may be off there, or Studio doesn't allow the key you
sign with. Someone else may also have been connecting at that moment. Studio runs
one direct request at a time and says so to the next one.

If nobody is logged in on Studio, only the
[background agent](headless.md) can take the request, and it looks once a
minute.

The Git host has to allow force pushes to the branch `requests` and to
those under `heimr/reports/`, because heimr replaces the commit there each time.
The deploy key of each Mac needs write access.

If the Macs belong to several owners, give each owner
[a repository of their own](projects.md). What a Mac checks before it obeys is in
[Remote control security](remote-security.md).
