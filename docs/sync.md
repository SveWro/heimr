# Syncing several Macs

Macs exchange their changes through the Git host. Each one has its own copy of
the repository and commits there. You need two commands:

```bash
heimr commit --push   # send what changed here
heimr sync            # fetch what changed elsewhere
```

`sync` changes nothing on the Mac itself. It shows what the new commits mean for
this Mac, and `heimr apply` then carries them out, as [Everyday
use](everyday.md#carry-changes-to-the-other-mac) shows.

Commit before you sync. heimr doesn't move uncommitted changes.

## When both sides have new commits

heimr puts the commits of this Mac on top of the others and combines
`heimr.toml` entry by entry. All of these end up in the file without a question:

- two programs added to the same list
- one setting changed here and another one there
- an app added to the Dock on each of the two Macs

Comments come along, and an entry added on both sides is kept once. The catalog
that `heimr docs` writes is generated again.

## When both changed the same thing

Two different values for one setting can't be combined, and neither can a list
that was reordered on one side and changed on the other. heimr then changes
nothing, and your commits stay as they were. It names the key, both values and
the commands that settle it. The same happens when one side removes a dictionary
and the other changes it. For a single run you can also say up front which side
wins:

```bash
heimr sync --prefer remote   # the other Macs are right
heimr sync --prefer local    # this Mac is right
```

heimr then says how many entries it decided that way.

A list that is the value of a preference, under `[defaults]` or in the `values`
of an app, counts as one value. Two different changes to it are a conflict.
Lists of packages, Dock entries and menu extras are always combined entry by
entry, and so are the keys of a dictionary that both sides changed.

## Order, spacers and comments

Spacers that were added in different places of the Dock all stay. If both sides
made the same new order, that isn't a conflict, even when one side added entries
as well. Moving an entry the other side removed or changed is one.

Changes to the indentation of a comment don't count. A comment line that was
added on both sides appears once, and one that was deleted on one side stays
deleted even if the other side moved it. A comment at a spacer stays with that
spacer.

## Pull and push by hand

heimr combines the file only while `heimr sync` or `heimr commit --push` runs,
and it writes nothing into `.git/config` or `.gitattributes`. A `git pull` in
the repository therefore uses Git's own merge, which knows nothing about
entries.

If another Mac pushes at the same moment, heimr combines the two again and
repeats the push. When your commits conflict one by one but not together, heimr
puts them on top as a single commit. A result that doesn't load as a
configuration is rolled back.
