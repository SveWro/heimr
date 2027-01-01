# Syncing several Macs

Macs exchange their changes through the Git host. Each Mac has a separate
clone of the repository, in which its changes are committed. Two commands are
required:

```bash
heimr commit --push
heimr sync
```

`commit --push` sends the changes of this Mac, and `sync` fetches the changes
of the others. `sync` does not change the configuration of the Mac itself. It
shows which changes the new commits require on this Mac, and `heimr apply` then
[carries them out](everyday.md#carry-changes-to-the-other-mac). An entry that
this Mac has never had is `new` and is applied only if it is named. `heimr sync
--no-status` fetches the new commits without the comparison.

Changes should be committed before `sync` is run, since heimr does not move
uncommitted changes. If the new commits touch the same files, `sync` changes
nothing, lists the files and describes how to proceed.

If another Mac restores an earlier value, this is treated like any other
change. `heimr apply` then restores this value here as well, even if the newer
value had been captured and committed on this Mac.

## When both sides have new commits

heimr places the commits of this Mac on top of the others and combines
`heimr.toml` entry by entry. Changes to different entries are merged without a
question, for example two programs added to the same list, different settings
that were changed on two Macs, or an app added to the Dock on each of them.

Comments are preserved, and an entry that was added on both sides is kept
once. The catalog written by `heimr docs` is generated again.

## Conflicting changes to the same entry

Two different values of the same setting cannot be combined. In this case
heimr changes nothing, and the commits of this Mac remain as they were. The
key, both values and the commands that resolve the conflict are shown, and the
exit code is 1. For a single run, the side that takes precedence can also be
given in advance:

```bash
heimr sync --prefer remote
heimr sync --prefer local
```

With `remote` the values of the other Macs take precedence, with `local` those
of this one. heimr then reports the number of entries that were decided in
this way. If a setting had to be removed from `heimr.toml` for this purpose,
it is named. A shared setting is then removed for every Mac.

The following cases are conflicts as well:

- a list that was reordered on one side and changed on the other,
- an entry that one side adds to a list and the other excludes with `-name`,
  for an App Store app also with `-id`,
- a menu extra that one side hides and the other shows,
- a key that one side resets and the other sets under `[appearance]` or in the
  values of an app,
- a battery value that one side sets under `[system]` and the other under
  `[headless]`, and
- the section of a Mac or profile, an app under `[apps]`, the `[tap]`, the
  `[wallpaper]` or a dictionary that one side removes and the other changes,
  and two different desktop pictures or taps.

If two values contradict each other only because one side assigned a profile
to a Mac, heimr reports the list of profiles and the setting, and how they are
related.

A list that is the value of a preference, under `[defaults]` or in the
`values` of an app, is treated as a single value, and two different changes to
it are a conflict. In contrast, lists of packages, Dock entries and menu
extras are always combined entry by entry, as are the keys of a dictionary
that was changed on both sides.

`--prefer` applies only to `heimr.toml` and `base.toml`. If both sides changed
the same lines of another file, for example a dotfile, heimr changes nothing
and shows the Git command for combining them by hand.

The [`base.toml`](projects.md#share-settings-between-projects) next to
`heimr.toml` is never combined. If both sides have a new copy, `--prefer`
selects one of the two files, and the latest base is fetched afterwards with
`heimr projects update-base`. If one side removed the file, heimr reports this
side, and selecting it removes the base. Other files named `base.toml`, for
example under `files/home`, are combined like any other file.

## Order, spacers and comments

Spacers that were added at different positions of the Dock are all kept. If
both sides made the same change to the order, the lists are combined, even if
one side also added entries. If one side moved an entry that the other removed
or changed, this is a conflict.

Changes to the indentation of a comment are ignored. A comment line that was
added on both sides appears once. A line that was deleted on one side remains
deleted, even if the other side moved the entry below it. If the other side
moved only the comment to another entry, it is kept there. A comment at a
spacer remains with that spacer.

## When `sync` takes nothing

If a merge, cherry-pick or revert is unfinished in the repository, `sync`
changes nothing and shows the two commands that complete or abort it. For a
merge these are

```bash
git -C ~/.config/heimr/repo commit
git -C ~/.config/heimr/repo merge --abort
```

If no branch is checked out in the repository, `sync` reports this and returns
exit code 1. The branch `main` is checked out again with `git switch main`.

Nothing is taken from the remote while `heimr.toml` is missing there or cannot
be loaded. If such a commit is already on this Mac, for example after a `git
pull`, `heimr sync` still fetches the commit that repairs it.

After a Mac has been renamed, `sync` transfers the changes that were made
under its old name. The cases in which this is not possible are described
under [Macs and profiles](machines.md#when-a-rename-stops).

## Pull and push by hand

heimr combines the file only during `heimr sync` or `heimr commit --push`, and
writes nothing into `.git/config` or `.gitattributes`. Therefore a `git pull`
in the repository uses the merge of Git, which operates on lines and has no
information about entries.

If another Mac pushes at the same moment, heimr combines the two sides again
and repeats the push. If the commits of this Mac conflict individually but not
as a whole, they are placed on top as a single commit. In this case commits
that cancel each other out are omitted. A single commit is also created if the
commits contain a merge that was made by hand, whose result is kept unchanged.
A result that cannot be loaded as a configuration is rolled back.

If a commit was removed from the remote with a force push, `sync` removes it
here as well and reports it. If this Mac requires signed commits, this is done
only if the commit that is now the newest one on the remote is newer than the
removed one. Otherwise `sync` stops until the next signed commit. Commits that
were never on the remote are kept. The same applies to a change that another
Mac pushed and then reverted, if this Mac made the same change and has not
pushed it yet.

In a terminal, `heimr sync` and `heimr commit --push` run the Git hooks of the
user, such as `post-merge` or `pre-push`, in the same way as Git. The agent
runs none.

## Files that Git ignores

`heimr commit` includes a managed file even if it matches a rule in a
`.gitignore` or in a global ignore file that heimr manages as a dotfile. Such
a rule is intended for the Mac and is not applied to the repository, even if
only the copy of this Mac contains it. In contrast, a rule in the `.gitignore`
of the repository itself is applied. `heimr commit` then stops and reports the
file and the rule.
