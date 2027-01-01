# Macs and profiles

Each Mac has a `[machine.<name>]` section in `heimr.toml`, and a profile
contains the entries that several Macs share. Both can be written by hand. The
commands described here have the same effect and also update all other places
that contain the name.

```console
$ heimr machine list
MACHINE        PROFILES      SSH                SETS      FILES
Laptop (here)  office        —                  defaults  0
Studio         office, film  anna@studio.local  packages  1

$ heimr profile list
PROFILE  MACHINES        SSH  SETS      FILES
film     Studio          —    packages  0
office   Laptop, Studio  —    packages  0
```

`SETS` lists the sections that a Mac or profile defines itself, and `FILES` is
the number of files in its folder. Both lists support `--json`.

## Add one

```bash
heimr machine add Mini --profile office --ssh anna@mini.local
heimr profile add travel
heimr profile assign travel Laptop Mini
heimr profile unassign travel Mini
```

The name of a Mac is its computer name, which is shown in System Settings
under General, About. Since `heimr init` on the new Mac and [`heimr fleet
add`](fleet.md#set-up-new-macs) add the section as well, `machine add` is only
required for a Mac that is prepared in advance. An assigned profile is added
at the end of the list, where it takes precedence over the ones before it.

None of these commands asks for confirmation. They change only `heimr.toml`,
and the result is published with `heimr commit --push`.

A name must not start with `-` or `@`, must not contain a comma, `*` or `?`,
and must not be `shared`, `here` or `base`, because these have a special
meaning in other commands. `.git` is refused as well, since Git skips a folder
with this name. A `heimr.toml` with a section whose name starts with `-` is
not read.

Two names that differ only in case are also refused, since they would share a
folder. If the computer name of a new Mac differs from its section only in
this respect, `heimr init` does not add a second section and shows two ways to
use the existing one.

## Rename a Mac

A Mac is renamed with the following commands, which can be run on any Mac with
the repository. The first one shows the changes and asks for confirmation:

```bash
heimr machine rename Studio Atelier
heimr commit --push
```

```text
heimr.toml  [machine.Studio] becomes [machine.Atelier]
files       files/machines/Studio moves to files/machines/Atelier, 1 file

~ Rename Studio to Atelier? y yes, n no (no)
```

If the commands were run on another Mac, the following ones are required on
the renamed Mac afterwards:

```bash
heimr sync
heimr machine rename Studio Atelier --follow
```

`--follow` does not change `heimr.toml`. It transfers the data that heimr
stores on that Mac outside the repository: the values of the last sync, the
values that [`heimr headless off`](headless.md) restores, the agent, the line
for [direct requests](fleet.md#get-answers-within-seconds) and the last
report. Until this command has been run, the Mac has no section. `heimr
apply`, the agent and every command that would write under the old name change
nothing there, and heimr shows the command. If the rename is made on the Mac
itself, these steps are included.

Since heimr selects the section by the computer name, the Mac itself requires
the new name as well. The name can be changed in System Settings under General,
About, or `HEIMR_MACHINE` can be set to the new name in the profile of the
shell. As long as the Mac has its old name, heimr shows both ways at the end,
also if the rename is run there again. The agent receives the new name in
either case. If `computer_name` is set under [`[system]`](system.md#names), the
rename changes this value as well, and heimr can then assign the new name to
the Mac.

The rename should be committed separately, before any other change to the
section of that Mac. Otherwise `heimr sync` stops on a Mac that has changed
the old section, because it cannot determine to which section that change
belongs. On a Mac with commits of its own, `heimr sync` should be used instead
of `git pull`, since after a `git pull` a file that was committed there under
the old name remains in the old folder.

heimr records each rename in a small file in `.heimr/renames`, which the other
Macs evaluate. This file is added to the index of Git immediately and is
therefore included in the next commit, whether it is made with `heimr commit`
or with Git. A name that is changed in `heimr.toml` by hand has no such
record, and no Mac recognizes it as a rename.

If the same Mac is described in several repositories, it has to be renamed in
each of them. On the Mac itself, the command lists the [projects](projects.md)
that still use the old name.

### A Mac that another one controls

If possible, the rename should be started on the controlling Mac. Its trust in
the reports is then transferred to the new name, and the fingerprints do not
have to be compared again. Until the first report under the new name arrives,
`heimr fleet status` states that the Mac still reports under its old name, and
the other fleet commands send no request to it. Afterwards `heimr fleet remove
Studio` deletes the branch with the last report under the old name.

If the Mac was renamed elsewhere, the following commands are run on the
controlling Mac, without `--follow`:

```bash
heimr sync
heimr machine rename Studio Atelier
```

Until then, the renamed Mac is shown as `not trusted`.

The second command must be omitted if two Macs have exchanged their names or
if a new Mac already has the old name, because the old name then belongs to
another Mac. In this case `heimr fleet status` shows the command that
establishes trust in the renamed Mac under its new name.

## Settle a new computer name

If a Mac is renamed in System Settings first, its section still has the old
name. heimr recognizes that this is not a new Mac. `heimr status`, `heimr
apply`, `heimr sync`, the agent and the commands that write to `heimr.toml`
stop and show two commands. For a Mac that was called Studio and is now called
Atelier, these are

```bash
heimr machine rename Studio Atelier
heimr machine rename Atelier Studio --follow
```

The first command assigns the new name to the section, which is published with
`heimr commit --push`. With the second one heimr continues to use the name
Studio, although the Mac is called Atelier in macOS. The same commands are
shown by `heimr fleet status` on the Mac that controls this one.

If the repository may contain commits that this Mac does not have yet, heimr
suggests `heimr sync` first. If a section with the new name already exists,
the first command also ends in `--follow`, and it is correct only if this
section belongs to this Mac. `heimr undo` and `heimr upgrade` are available at
all times. The restriction does not apply to a Mac on which `HEIMR_MACHINE` is
set, or to an agent whose `--machine` name differed from the computer name
when it was installed.

A new name that differs only in case has no effect. macOS also adds a number
if another device in the network has the same name, so that Studio becomes
`Studio (2)`. As long as no section has the name with the number, heimr
continues to use the name Studio, which is stated by `heimr status` and in the
report of the agent.

## Give the old name to a new Mac

The rename has to be committed first, and until then `heimr machine add`
refuses the old name. Before a section with the old name is added, the renamed
Mac should run its two commands. Otherwise heimr cannot determine which of the
two sections belongs to that Mac. It then changes nothing there and shows two
commands:

```bash
heimr machine rename Studio Atelier --follow
heimr machine rename Studio Atelier --keep
```

The first command is for the Mac that is now called Atelier, and the second
one for the Mac that continues as Studio. Until one of them has been run, that
Mac also refuses to rename or remove the two sections or to assign a profile
to them.

heimr 0.3.2 and earlier versions support neither the record nor these
commands. A renamed Mac with such a version would use the new section as its
own, and therefore heimr has to be updated there first. `heimr machine add`
and `heimr fleet add` print a warning about this. A Mac that was set up with
0.3.2 under a name that another Mac had before asks once after its update, and
`--keep` is the correct choice there.

## Take a rename back

After the rename has been committed, it is reverted with `heimr machine rename
Atelier Studio`, and the Mac follows as before.

A rename that has not been committed can also be discarded with Git, for
example with `git stash` or `git reset --hard`, where the latter discards all
other uncommitted changes too. The record is removed as well, and `git stash
pop` restores both. If the rename is discarded on the renamed Mac itself, heimr
asks there which name the Mac has now and shows a command for each.

If only `heimr.toml` was restored, the record still exists, and heimr cannot
determine whether the rename is valid. `heimr commit` then stops and shows the
procedure for each case. The Mac concerned applies no changes until this has
been resolved.

`git revert` must not be used once the Mac has followed. It removes the record
as well, and heimr then asks on that Mac which section is its own.

If a merge or rebase stops at a conflict in `heimr.toml`, the new names should
be kept. If a single rename is lost at this point, heimr asks on that Mac. If
two Macs exchanged their names, or if one received the name of another, the
loss cannot be detected, and a Mac may use the section of the other one.

## Replace a Mac

If a new Mac replaces Studio, `heimr uninstall` is run on the old Mac first,
which also ends its remote control. If the new Mac has a different name, the
section is renamed with `heimr machine rename`, and the change is pushed. Then
`heimr init` has to be run on the new Mac with the address of the repository.
It finds the section by the computer name. `heimr machine add` prints a warning
if an earlier commit contained a section of that name, because a Mac that still
uses this name would treat the new section as its own.

If Studio is controlled by another Mac, `heimr fleet add` is run there for the
new one, which reports the earlier [deploy key](fleet.md#the-deploy-key). This
key should be deleted on the Git host, because the old Mac can write to the
repository until then.

Migration Assistant copies heimr together with its keys, and the order is
therefore different. After the transfer, `heimr uninstall --keys` is run on
the old Mac and then `heimr agent install` on the new one. The deploy key must
remain on the Git host, because the new Mac uses it now. Further details are
given under [Copied Macs and new hardware](#copied-macs-and-new-hardware).

## Copied Macs and new hardware

heimr records the hardware on which it runs. If another Mac has received the
files of this one, for example through Migration Assistant, its agent sends no
report and answers no request. The copy needs a computer name of its own. After
that, heimr reports that it last ran on other hardware and shows several
commands, the first of which is for a copy. If the copy of Studio is called
Atelier, this is

```bash
heimr --machine Atelier capture --to here
```

The command creates a separate section for the copy, while Studio keeps its
section. If the agent on the copy was installed with the old name, a second
command assigns the new one to it. Until then it sends no report, and the
command is shown by `heimr status` and `heimr doctor`. The section is
published with `heimr commit --push`.

If Studio was renamed in the meantime, a copy that is still called Studio, or
that has the name of another section, needs a new computer name first. heimr
reports this and shows the command for a copy afterwards.

A Mac with a new logic board, or one that replaces the old Mac under the same
name, cannot be distinguished from a copy. In this case `heimr agent install`
has to be run there once, after which the agent resumes. If the computer name
is new as well, one of the other two commands shown by heimr is required, which
are those for [a new computer name](#settle-a-new-computer-name). `heimr
machine rename Studio Atelier` removes the section from a Studio that is still
in use, and heimr states this before it asks for confirmation.

If this has happened, `heimr apply` on the actual Studio shows how the Mac
receives a section again. The contents of the old section are then in the
section of Atelier, and its files are in the folder of Atelier. The values
that Studio requires have to be copied from there before `heimr apply` is run
on it, because otherwise the shared values are applied.

A cloned virtual machine with the same hardware ID cannot be distinguished
from the original.

## When a rename stops

All conditions are checked before the first change is made. If a rename is
interrupted afterwards, the same command continues from that point.

On a Mac that controls others, nothing is changed while that Mac still trusts
another Mac that had the new name before, and the required `heimr fleet remove`
is shown. The rename is also refused while a
[rollout](fleet.md#roll-out-in-waves) that includes the Mac is open. The
rollout is ended with `heimr fleet rollout stop`.

If a Mac is renamed again before it has followed, heimr may be unable to
determine which of the earlier names it still uses, and shows a command for
each of them. The wrong command changes nothing and shows the correct one.

If the old section or its files were changed on another Mac in the meantime,
`heimr sync` transfers the change to the new section and reports it. Nothing
is changed if the correct place cannot be determined, that is, if

- the new name already has a section or files there,
- both sides changed the same value or file,
- the old name was assigned to another Mac, or the new section has been
  removed since, or
- the commit with the rename changed more in the section than its name.

heimr then shows the Git commands that keep the commits of this Mac on a
separate branch, so that the change can be inserted by hand. If new or changed
files of the old section have not been committed on a Mac, `heimr sync`
transfers no commits there and lists these files. In this case `heimr commit`
has to be run first.

A folder is not moved if another section uses it too, or refers to a file in it
by its path. The output contains the name of the other section, and the files
that the renamed Mac requires have to be copied by hand.

## Remove a Mac

`heimr machine remove Studio` removes the section and moves
`files/machines/Studio` to the Trash. Before it asks for confirmation, it lists
the values and files that no other section contains, and prints a warning if
the last commit does not contain all of them. Files that Git ignores are
listed, because after the removal they exist only in the Trash. A folder is
kept if another section uses it or refers to a file in it by its path. The
removed Mac itself keeps its settings.

The removal is refused for

- a Mac that this one still trusts for [remote control](fleet.md), where
  [`heimr fleet remove`](fleet.md#stop-controlling-a-mac) ends the trust and
  removes the section in one step,
- the last Mac in the file, because the shared part would then apply to every
  Mac with this repository, and
- the Mac on which the command is run, while its agent is running or others
  may send requests to it.

## Rename or remove a profile

`heimr profile rename office work` also changes the `profiles` list of every
Mac that uses the profile. `heimr profile remove film` is refused while a Mac
uses the profile. With `--unassign` the profile is first removed from these
Macs, and its entries no longer apply to them.

Files such as Terminal profiles or pictures to which a section refers by path
keep their old names. If a removal leaves such a file without any reference,
heimr reports it. The same applies to a folder that only the removed section
named as its `files.dir`.
