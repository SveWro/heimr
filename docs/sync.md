# Syncing several Macs

Macs exchange their changes through the Git host. Each one has its own copy of
the repository and commits there. You need two commands:

```bash
heimr commit --push
heimr sync
```

`commit --push` sends what changed here, and `sync` fetches what changed
elsewhere. `sync` changes nothing on the Mac itself. It shows what the new
commits mean for this Mac, and `heimr apply` then
[carries them out](everyday.md#carry-changes-to-the-other-mac). An entry this
Mac has never had is `new` and waits until you name it. `heimr sync --no-status`
takes the new commits and skips the comparison.

Commit before you sync. heimr doesn't move uncommitted changes. If they are in the
way of the new commits, `sync` takes nothing, names the files and says how to go on.

A value that another Mac set back to what it was before is a change like any other.
`heimr apply` sets it back here too, also when it was this Mac that captured the
newer value and committed it.

## When both sides have new commits

heimr puts the commits of this Mac on top of the others and combines
`heimr.toml` entry by entry. Two programs added to the same list, one setting
changed here and another one there, or an app added to the Dock on each of the
two Macs all end up in the file without a question.

Comments come along, and an entry added on both sides is kept once. The catalog
that `heimr docs` writes is generated again.

## When both changed the same thing

Two different values for one setting can't be combined. heimr then changes nothing,
and your commits stay as they were. It names the key, both values and the commands
that settle it, and returns exit code 1. For a single run you can also say up front
which side wins:

```bash
heimr sync --prefer remote
heimr sync --prefer local
```

With `remote` the other Macs are right, with `local` this one. heimr then says how
many entries it decided that way. If it had to take a setting out of `heimr.toml`
for that, it names the setting. A setting that was shared is then gone for every
Mac.

These are conflicts too:

- a list that was reordered on one side and changed on the other,
- an entry that one side adds to a list and the other excludes with `-name`, for an
  App Store app also with `-id`,
- a menu extra that one side hides and the other shows,
- a key that one side resets and the other sets under `[appearance]` or in an app's
  values,
- a battery value that one side sets under `[system]` and the other under
  `[headless]`, and
- the section of a Mac or profile, an app under `[apps]`, the `[tap]`, the
  `[wallpaper]` or a dictionary that one side removes and the other changes, and two
  different desktop pictures or taps.

If two values only meet because one side gave a Mac a profile, heimr names the list
of profiles and the setting, and says how they meet.

A list that is the value of a preference, under `[defaults]` or in the `values` of
an app, counts as one value. Two different changes to it are a conflict. Lists of
packages, Dock entries and menu extras are always combined entry by entry, and so
are the keys of a dictionary that both sides changed.

`--prefer` decides only about `heimr.toml` and `base.toml`. When both sides changed
the same lines of another file, for example a dotfile, heimr changes nothing and
shows the Git command to combine them by hand.

The [`base.toml`](projects.md#share-settings-between-projects) next to `heimr.toml`
is never combined. If both sides have a new copy, `--prefer` picks one of the two
files, and `heimr projects update-base` brings the latest base afterwards. If one
side removed the file, heimr names that side, and choosing it takes the base away.
Other files called `base.toml`, for example under `files/home`, are combined like
any other file.

## Order, spacers and comments

Spacers that were added in different places of the Dock all stay. When both sides
made the same new order, heimr combines them, even if one side added entries as
well. When one side moved an entry that the other removed or changed, that is a
conflict.

Changes to the indentation of a comment don't count. A comment line that was
added on both sides appears once. One that was deleted on one side stays deleted
even if the other side moved the entry below it. If the other side moved only
the comment to another entry, it stays there. A comment at a spacer stays with
that spacer.

## When `sync` takes nothing

If a merge, cherry-pick or revert isn't finished in the repository, `sync` leaves
everything as it is and names the two commands that finish or abort it. For a merge
they are

```bash
git -C ~/.config/heimr/repo commit
git -C ~/.config/heimr/repo merge --abort
```

If no branch is checked out in the repository, `sync` says so and returns exit code
1. `git switch main` goes back to the branch `main`.

heimr takes nothing from the remote while `heimr.toml` is missing or doesn't load
there. If such a commit is already on this Mac, for example after a `git pull`,
`heimr sync` still fetches the one that repairs it.

After somebody renamed a Mac, `sync` moves the changes made under its old name. The
page on Macs and profiles says [when it can't](machines.md#when-a-rename-stops).

## Pull and push by hand

heimr combines the file only while `heimr sync` or `heimr commit --push` runs, and
it writes nothing into `.git/config` or `.gitattributes`. A `git pull` in the
repository therefore uses Git's own merge, which knows nothing about entries.

If another Mac pushes at the same moment, heimr combines the two again and repeats
the push. When your commits conflict one by one but not together, heimr puts them on
top as a single commit. Commits that cancel each other out are left out then. It
also makes one commit when they contain a merge you made by hand, and your merged
result stays as it is. A result that doesn't load as a configuration is rolled back.

When a commit was taken off the remote with a force push, `sync` removes it here too
and names it. If this Mac requires signed commits, it does so only when the commit
now on top is newer than the removed one, and otherwise stops until the next signed
commit. Commits that were never on the remote stay. So does a change that another
Mac pushed and took back again, if this Mac made the same one and hasn't pushed it
yet.

`heimr sync` and `heimr commit --push` in a terminal run your own Git hooks, such as
`post-merge` or `pre-push`, as Git does by hand. The agent runs none.

## Files that Git ignores

`heimr commit` takes a managed file even if a rule in a `.gitignore` or in a global
ignore file that heimr manages as a dotfile would hide it. Such a rule is meant for
the Mac and doesn't count in the repository, also when only this Mac's own copy has
it. A rule in the `.gitignore` of the repository itself does count. `heimr commit`
then stops and names the file and the rule.
