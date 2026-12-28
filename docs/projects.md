# Macs of several owners

If you look after Macs for other people, give each owner a repository of their
own. The owner keeps it at their Git host and gives you access. Nobody needs
access to your own repository, and one owner never sees another's.

Here Laptop is your Mac, and `office` and `studio` are the repositories of two
owners, both already cloned to `~/Developer`.

## Give each repository a name

```bash
heimr projects add ~/Developer/office
heimr projects add ~/Developer/studio --name film
```

Without `--name`, the project is called like its folder. From then on,
`--project` takes the name in every command:

```bash
heimr --project office fleet status
heimr --project film fleet plan --machines cutting-01
```

The window title and every question name the project whose Macs you are about to
change:

```text
~ office: Apply 3 changes? y yes, p pick, n no (no)
```

heimr also recognizes the project when you are in its folder or use `--repo`.
The commands it suggests carry the name along.

The list is in `~/Library/Application Support/heimr/projects.json` on your Mac
and in none of the repositories.

## Keep your own Mac out of it

Your Mac sends the requests, but it should never get the programs and settings
of an owner. Its section in their `heimr.toml` says so:

```toml
[machine.Laptop]
control = true
```

`heimr projects add` offers to write this when the repository has no section
for your Mac. With `--control` it writes it without asking, also into a section
that is already there. Commit and push it afterwards.

On Laptop, `apply`, `undo`, `capture`, `prune`, `record`, `upgrade`, `headless`,
`sudo`, `files refresh`, `services start`, `services stop`, `services restart`,
`services remove --stop`, `agent install`, `agent run`, `remote setup`,
`remote allow` and `remote direct on` then refuse to run from this repository,
also with `--machine`. `undo --list` still works. The fleet commands leave Laptop out, and
`--to here` is refused because nothing belongs in its section.
You can still edit the repository for the others, for example with
`heimr add jq --to shared`.

`heimr sync` on Laptop checks the signatures of incoming commits, as soon as
`gpg.ssh.allowedSignersFile` in Git or `heimr fleet key` names a key to check
against. An [unsigned commit](agent-security.md#signed-commits) is then refused.

Every Mac that uses the repository needs heimr 0.4.0 or later for this key. An
older version reports it as unknown and stops `apply`. With
[`requires`](upgrading.md#a-minimum-version-for-a-config-repository) it names
the version it needs.

A repository without any `[machine]` sections applies to every Mac that has it.
Add a section for each of the owner's Macs before you add one for yours.

## See all Macs at once

```console
$ heimr fleet status --all-projects
PROJECT  MACHINE     MODE      REPORTED   IN SYNC  APPLY  CAPTURE  CONFLICT  NEW
film     cutting-01  manage    2 min ago       41      0        0         0    0
film     cutting-02  manage    2 min ago       39      2        0         0    0
office   desk-01     settings  3 h ago         12      0        1         0    0

2 of 3 machines need a look, in film and office.
  ("heimr --project film fleet plan" asks what waits there)
  ("heimr --project office fleet plan" asks what waits there)
```

heimr fetches the reports of one repository after the other. If it can't read
one of them, the others still appear and the reason is below the table. The exit
code is 1 in that case, and also when a Mac failed, works with other commits,
hasn't reported for 12 hours (longer if its agent runs less often), couldn't read
one of its areas or sent an answer that can't be trusted. Your own Mac has no
row.

Only `fleet status` covers every project. `fleet apply`, `fleet upgrade` and the
other fleet commands always work on a single one.

## Share settings between projects

A program or setting that every owner should get can be in one place, a base.
It is a folder in a Git repository of yours with a file called `base.toml`:

```toml
[packages]
formulae = ["jq"]
casks = ["firefox"]

[defaults."com.apple.finder"]
ShowPathbar = true
```

The folder needs to be its own, without a `heimr.toml` next to it. It may be a
subfolder of a repository you already have, for example
`~/Developer/mac-config/common`. Commit the file, then name the folder for each
project that should use it:

```bash
heimr projects base office ~/Developer/common
heimr projects base film ~/Developer/common
```

Projects can have different bases, and a project without one stays as it is.

Now copy it:

```console
$ heimr projects update-base
PROJECT  BASE        CHANGE
film     4f1c09a2be  first copy; defaults, packages; requires heimr 0.4.0
office   4f1c09a2be  packages.casks

[heimr] requires becomes 0.4.0 in film: an older heimr ignores base.toml without a word, and with this line it stops until it is updated

~ Commit this into 2 projects? y yes, p pick, n no (no)
```

Each project gets the file as `base.toml` next to its `heimr.toml`, in a commit
of its own. heimr doesn't push that commit and applies nothing. Look at it, and
then publish it with `heimr --project office commit --push`. The Macs of the
owner need no access to your repository, because the copy has everything.

heimr copies what is committed in the base, and refuses while `base.toml` there
has open changes or a value that `heimr check` would reject. It leaves a
project out and says why, for example when its `base.toml` has open changes, when
a merge or rebase isn't finished or when one of its Macs couldn't load the
result. The others are still updated, and the exit code is 1. Without a terminal
heimr only shows the table and exits with 2. `--yes` commits without asking.

heimr replaces a copy without a further question if its commit is part of the
history of the base on this Mac, or if both have the same lines. Otherwise the
copy may be the newer one. That happens when another Mac made the copy and the
base wasn't pulled here. It also happens after you rewrote the history of the
base or gave the project another base. In a terminal heimr then asks for each of
these projects, with `--yes` as well. Without a terminal it leaves them out. A
base from a shallow clone lacks its older commits, and `git fetch --unshallow` in
its folder gets them.

### Take the base away

```console
$ heimr projects base film --none
PROJECT  BASE        CHANGE
film     4f1c09a2be  removes base.toml; defaults, packages

~ Commit this into 1 project? y yes, n no (no)
```

heimr removes `base.toml` from the project in a commit of its own and takes the
base off the list of this Mac. Publish the commit with
`heimr --project film commit --push`. From then on the shared settings no longer
apply there. Programs and settings the Macs already have stay as they are, and
so does `requires` in `heimr.toml`.

If heimr can't remove the file, for example because it has open changes, the
project keeps its base. The same goes for a file you deleted without a commit, as
the Macs of the owner still get it, and for a project whose folder is gone.
Without a terminal heimr changes nothing and exits with 2, unless you add `--yes`.

### What a base can contain

These sections work as they do in [heimr.toml](config.md):

- `packages`, with `taps` and `ignore`
- `services`; the property list of a launch agent has to be in the project itself
- `default_apps`
- `defaults`, `defaults_host`, `defaults_reset` and `defaults_host_reset`
- `appearance`, `apps`, `menubar` and `dock`

Everything else is refused by name, for example `files`, `sudo`, `headless`,
`system`, `automation` or a machine section. They would need more files or give rights on
someone else's Mac, and that decision belongs in the repository of the owner. A
tap from the base still has to be [trusted on each Mac](package-sources.md#taps-and-trust).
[examples/base/base.toml](../examples/base/base.toml) shows one to start from.

### Different in one project

The base is the lowest layer. Whatever `heimr.toml` says, in the shared part, a
profile or a machine section, comes before it. That is also true when the two
name the same key of a domain in different sections. If `heimr.toml` sets it under
`[apps.Stats.values]`, the entry of the base under `[defaults]` or
`[defaults_reset]` doesn't count, and the other way round. A key in the
[Terminal file](appearance.md#terminal-profiles) of the project counts as well.
To leave out a package:

```console
$ heimr --project office remove jq
shared applies to every Mac, so it leaves the list of every Mac
Laptop only controls the other Macs of this repository, so heimr leaves it alone.

✓ formula jq: shared leaves it out with "-jq", because base lists it.
```

`capture`, `set` and the other commands write to `heimr.toml` as always and never
to `base.toml`. `heimr unset` can't remove a value that comes from the base. Give
it another value with `heimr set`, or have the key deleted with
`heimr reset <domain> <key>`, also when the base sets it under `[apps]`. For a value
from `defaults_host`, add `--host`. `heimr unignore` takes a name of the base off
the ignore list by writing it with a `-` in front under `[packages] ignore` in
`heimr.toml`.

The file has to be called `base.toml` in small letters. heimr refuses to load a
repository with a `Base.toml`. Rename it with `git mv Base.toml base.toml`. After a
rename in the Finder, Git on a Mac usually keeps the old name.

Don't edit `base.toml` in a project. Its first line names the commit it comes
from and a checksum of the rest. If they don't match, `heimr check` reports it,
and `apply` and the agent stop. This finds a change made by mistake. It is no
protection against someone who may write to the repository, since they can
write a new checksum too. [Signed commits](agent-security.md#signed-commits)
cover `base.toml` like every other file.

## See and change the list

```console
$ heimr projects list
PROJECT  REPOSITORY          THIS MAC        BASE
film     ~/Developer/studio  has no section  4f1c09a2be, base is at 9b2d7710ce
office   ~/Developer/office  only controls   9b2d7710ce
  ("heimr projects update-base film" copies the current base)
```

The last column shows which commit of the base a project has, and whether the
base has a newer one. Only commits that change `base.toml` count. For a copy whose
commit isn't in the history of the base on this Mac and whose lines differ from
it, the column says so, and `heimr projects list` doesn't suggest an update.

If `THIS MAC` says `is managed`, the repository also changes the Mac you
sit at. That is right for your own repository. Two repositories that manage the
same Mac overwrite each other, and `heimr projects add` warns about it. The agent
works for one of them only, and `heimr agent status` in the other says which.

`heimr projects remove film` takes the name off the list and leaves the folder
alone. It forgets the base of the project as well.
`heimr projects rename film studio` changes only the name on the list. When a
folder has moved, remove the project and add it again.
