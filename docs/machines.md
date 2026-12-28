# Macs and profiles

Each Mac has a `[machine.<name>]` section in `heimr.toml`, and a profile holds
what several of them share. You can write both by hand. The commands here do the
same and take care of the places that carry the name as well.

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

`SETS` names the sections a Mac or profile has of its own, and `FILES` counts the
files in its folder. Both lists take `--json`.

## Add one

```bash
heimr machine add Mini --profile office --ssh anna@mini.local
heimr profile add travel
heimr profile assign travel Laptop Mini
heimr profile unassign travel Mini
```

The name of a Mac is its computer name, as System Settings shows it under
General, About. `heimr init` on the new Mac and
[`heimr fleet add`](fleet.md#set-up-new-macs) add the section too, so
`machine add` is for a Mac you want to prepare before it is there. A profile you
assign goes to the end of the list, where it wins over the ones before it.

None of these commands asks. They change `heimr.toml` only, and
`heimr commit --push` publishes the result.

A name can't start with `-` or `@`, can't contain a comma, `*` or `?`, and can't be
`shared`, `here` or `base`, because other commands read those as something else.
`.git` is refused too, since Git skips a folder with that name. heimr doesn't read a
`heimr.toml` with a section whose name starts with `-`.
Two names that differ only in case are refused as well, since they would share a
folder. If the computer name of a new Mac differs from its section only in that
way, `heimr init` adds no second one and shows two ways to use the one that is
there.

## Rename a Mac

On any Mac with the repository, run these two. The first one shows what it changes
and asks:

```bash
heimr machine rename Studio Atelier
heimr commit --push
```

```text
heimr.toml  [machine.Studio] becomes [machine.Atelier]
files       files/machines/Studio moves to files/machines/Atelier, 1 file

~ Rename Studio to Atelier? y yes, n no (no)
```

If you did that on another Mac, go to the renamed one afterwards and run:

```bash
heimr sync
heimr machine rename Studio Atelier --follow
```

`--follow` leaves `heimr.toml` as it is and moves what heimr keeps on that Mac
outside the repository. That is the memory of the last sync, the values that
[`heimr headless off`](headless.md) brings back, the agent, the line for [direct
requests](fleet.md#get-answers-within-seconds) and the last report. Until it has
run, that Mac has no section. `heimr apply`, the agent and every command that would
write under the old name change nothing there, and heimr shows the command. A rename
on the Mac itself does all this at once.

heimr finds the section by the computer name, so the Mac needs the new name too.
Rename it in System Settings under General, About, or set `HEIMR_MACHINE` to the new
name in the profile of your shell. As long as the Mac has its old name, heimr shows
both ways at the end, also when you run the rename there again. The agent gets the
new name in either case. With `computer_name` under [`[system]`](system.md#names),
the rename changes that value as well, and heimr can give the Mac its new name
itself.

Commit the rename on its own, before you change anything else in the section of that
Mac. Otherwise `heimr sync` stops on a Mac that has changed the old section, because
it can't tell where that change belongs. On a Mac with commits of its own, let
`heimr sync` do the pull. After a `git pull`, a file that was committed there under
the old name stays in the old folder.

heimr notes each rename in a small file in `.heimr/renames`, and the other Macs go
by that file. heimr puts it into Git's index right away, so it goes into the next
commit, whether you make that with `heimr commit` or with Git. A name you change in
`heimr.toml` by hand has no such note, and no Mac recognizes it as a rename.

If you have the same Mac in several repositories, rename it in each. On the Mac
itself, the command names the listed [projects](projects.md) that still know the old
name.

### A Mac that another one controls

Start on the controlling Mac if you can. Its trust in the reports then moves to the
new name, and nobody has to compare fingerprints again. Until the first report under
the new name arrives, `heimr fleet status` says that the Mac still reports under its
old one, and the other fleet commands send it no request. After that report, run
`heimr fleet remove Studio` to delete the branch with the last report under the old
name.

If you renamed the Mac anywhere else, run these on the controlling Mac, without
`--follow`:

```bash
heimr sync
heimr machine rename Studio Atelier
```

Before that, it shows the renamed one as `not trusted`.

Leave out the second command if two Macs swapped their names or a new Mac has the old
name already, because the old name belongs to another Mac then. `heimr fleet status`
names the command that trusts the renamed Mac under its new name.

## Settle a new computer name

If somebody renames a Mac in System Settings first, its section still has the old
name. heimr doesn't take it for a new Mac then. `heimr status`, `heimr apply`,
`heimr sync`, the agent and the commands that write into `heimr.toml` stop there and
show two commands. For a Mac that was Studio and is called Atelier now, they are

```bash
heimr machine rename Studio Atelier
heimr machine rename Atelier Studio --follow
```

The first one gives the section the new name, and `heimr commit --push` publishes
it. With the second one the Mac stays Studio for heimr, although macOS calls it
Atelier. `heimr fleet status` on the Mac that controls this one shows the same two.

If the repository may have commits this Mac doesn't have yet, heimr names
`heimr sync` first. If there is a section with the new name already, the first
command ends in `--follow` too, and it is right only if that section is for this
Mac. `heimr undo` and `heimr upgrade` work all the time. So does everything on a Mac
where `HEIMR_MACHINE` is set, and an agent whose `--machine` name was another one than
the computer name when it was installed.

A new name that differs only in case changes nothing. macOS also adds a number by
itself when another device in the network has the same name, and Studio becomes
`Studio (2)`. heimr goes on as Studio then, as long as no section has the name with
the number, and `heimr status` and the report of the agent say so.

## Give the old name to a new Mac

Commit the rename first; until then, `heimr machine add` refuses the old name. Let
the renamed Mac run its two commands before you add a section under it. If the new
section gets there earlier, heimr can't tell which of the two is for that Mac. It
holds back there and shows two commands:

```bash
heimr machine rename Studio Atelier --follow
heimr machine rename Studio Atelier --keep
```

The first one is for the Mac that is Atelier now, the second one for the one that
goes on as Studio. Until one of them has run, that Mac also refuses to rename or
remove the two sections or to give them a profile.

heimr 0.3.2 and earlier know neither the note nor these commands. A renamed Mac with
such a heimr takes the new section for its own, so update heimr there first.
`heimr machine add` and `heimr fleet add` warn about that. A Mac that was set up
with 0.3.2 under a name another one had before asks once after its update, and
`--keep` is the answer there.

## Take a rename back

Once the rename is committed, `heimr machine rename Atelier Studio` is the way back,
and the Mac follows as before.

A rename that isn't committed can also go with Git, for example with `git stash` or
`git reset --hard`, which throws away every other open change too. The note goes with
it, and `git stash pop` brings both back. If the Mac you renamed is the one you are
working on, heimr asks there which name it has now and shows a command for each.

If only `heimr.toml` was taken back, the note is still there and heimr can't tell
whether the rename holds. `heimr commit` stops then and names the way for each case.
The Mac the rename is about changes nothing on itself until that is settled.

Don't use `git revert` once the Mac has followed. It takes the note out as well, and
heimr then asks on that Mac which section is its own.

If a merge or rebase stops at a conflict in `heimr.toml`, keep the new names. When a
single rename gets lost there, heimr asks on that Mac. When two Macs swapped names, or
one took the name another had, heimr can't see the loss, and a Mac may take the
section of the other one for its own.

## Replace a Mac

When a new Mac takes over from Studio, first run `heimr uninstall` on the old one,
which also ends its remote control. If the new one gets another name, rename the
section with `heimr machine rename` and push that. Then run `heimr init` with the
address of the repository on the new Mac, and it finds the section by its computer
name. `heimr machine add` warns when an earlier commit had a section of that name,
because a Mac that still goes by it would take the new one for its own.

If another Mac controls Studio, run `heimr fleet add` for the new one there. It
names the earlier [deploy key](fleet.md#the-deploy-key). Delete that key on the Git
host, because the old Mac can write to the repository until it is gone.

Migration Assistant copies heimr with its keys, so it goes the other way round. Move
everything first, run `heimr uninstall --keys` on the old Mac and then
`heimr agent install` on the new one. Leave the deploy key on the Git host, because
the new Mac uses it now. More about that is under [Copied Macs and new
hardware](#copied-macs-and-new-hardware).

## Copied Macs and new hardware

heimr notes which hardware it runs on. If another Mac got the files of this one, for
example through Migration Assistant, its agent sends no report and answers no
request. Make sure the copy has a computer name of its own. heimr then says that it
last ran on other hardware and shows the command for a copy first. If the copy of
Studio is called Atelier, that is

```bash
heimr --machine Atelier capture --to here
```

It gives the copy a section of its own, and Studio keeps its section. If the agent on
the copy was installed with the old name, a second command gives it the new one. Until
then it sends no report, and `heimr status` and `heimr doctor` name the command.
`heimr commit --push` publishes the section.

If Studio was renamed in the meantime, a copy that is still called Studio, or has the
name of another section, needs a new computer name first. heimr says so and shows
the command for a copy after that.

A Mac with a new logic board, or one that takes the place of the old one under the
same name, looks like a copy to heimr. Run `heimr agent install` there once, and the
agent goes on. If the computer name is a new one too, take one of the other two
commands heimr shows, which are those for [a new computer
name](#settle-a-new-computer-name). `heimr machine rename Studio Atelier` takes the
section away from a Studio that is still in use, and says so before it asks.

If that happened, `heimr apply` on the real Studio shows how it gets a section again.
What was in the old one is in the section of Atelier now, and its files are in the
folder of Atelier. Copy from there what Studio needs before you run `heimr apply` on
it, because without those values it applies the shared ones.

heimr can't tell a cloned virtual machine with the same hardware ID from the
original.

## When a rename stops

heimr checks everything before the first change. If a rename is interrupted
afterwards, the same command goes on where it stopped.

On a Mac that controls others, it changes nothing while that one still trusts
another Mac that had the new name before, and shows the `heimr fleet remove` that
ends that. It also refuses while a [rollout](fleet.md#roll-out-in-waves) that names
the Mac is open. `heimr fleet rollout stop` ends the rollout.

If you rename a Mac again before it has followed, heimr may not know which of the
earlier names it still goes by, and shows a command for each. The wrong one changes
nothing there and names the one that works.

If somebody changed the old section or its files on another Mac in the meantime,
`heimr sync` moves the change to the new section and says so. It leaves everything
as it was when it can't tell where the change belongs:

- the new name already has a section or files there,
- both sides changed the same value or file,
- the old name went to another Mac, or the new section was removed since, or
- the commit with the rename changed more in the section than its name.

heimr then shows the Git commands that keep your commits on a branch of their own,
so that you can put the change in by hand. While new or changed files of the old
section are not committed on a Mac, `heimr sync` takes nothing there and names them.
Run `heimr commit` first.

A folder stays where it is when another section uses it too, or names a file in it
by path. The output names that section, and you copy the files the renamed Mac
needs.

## Remove a Mac

`heimr machine remove Studio` takes out the section and moves
`files/machines/Studio` to the Trash. Before it asks, it lists the values and
files that no other section holds, and it warns you if the last commit doesn't have
all of them. Files that Git ignores are named, because after the removal only the
Trash has them. A folder that another section uses as well stays, and so does one
with a file that another section names by path. The other Mac keeps its settings.

heimr refuses to remove

- a Mac that this one still trusts for [remote control](fleet.md), where
  [`heimr fleet remove`](fleet.md#stop-controlling-a-mac) ends that and takes the
  section out in one go,
- the last Mac in the file, because the shared part would then apply to every
  Mac with this repository, and
- the Mac you sit at while its agent runs or others may send it requests.

## Rename or remove a profile

`heimr profile rename office work` also changes the `profiles` list of every Mac
that uses it. `heimr profile remove film` refuses while a Mac uses the profile.
With `--unassign` it takes the profile from those Macs first, and what it sets no
longer applies to them.

Files such as Terminal profiles or pictures that a section names by path keep
their old names. When a removal leaves one behind that nothing uses any more,
heimr names it. The same goes for a folder that only the removed section named as
its `files.dir`.
