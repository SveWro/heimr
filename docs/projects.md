# Macs of several owners

If Macs of different owners are managed from one Mac, each owner should have a
separate repository. The owner hosts it on a Git host of their choice and
grants access to the administrator. The owners do not need access to the
repository of the administrator, and none of them can see the repository of
another owner.

In the following, Laptop is the Mac of the administrator, and `office` and
`studio` are the repositories of two owners, both of which have been cloned to
`~/Developer`.

## Give each repository a name

```bash
heimr projects add ~/Developer/office
heimr projects add ~/Developer/studio --name film
```

Without `--name`, the project has the name of its folder. Afterwards the
commands that work on a repository accept this name with `--project`:

```bash
heimr --project office fleet status
heimr --project film fleet plan --machines cutting-01
```

The title of the window and every question contain the name of the project
whose Macs are about to be changed:

```text
~ office: Apply 3 changes? y yes, p pick, n no (no)
```

heimr also recognizes the project if a command is run in its folder or with
`--repo`. The commands that it suggests include the name.

The list is stored in `~/Library/Application Support/heimr/projects.json` on
the controlling Mac and is not part of any repository.

## Exclude the controlling Mac

The controlling Mac sends the requests but should not receive the programs and
settings of an owner. This is specified in its section in the `heimr.toml` of
each owner:

```toml
[machine.Laptop]
control = true
```

`heimr projects add` offers to write this section if the repository has none
for the controlling Mac. With `--control` it is written without a question,
also into an existing section. Afterwards it has to be committed and pushed.

On Laptop, the following commands are then refused for this repository, also
with `--machine`: `apply`, `undo`, `capture`, `prune`, `record`, `upgrade`,
`headless`, `sudo`, `files refresh`, `services start`, `services stop`,
`services restart`, `services remove --stop`, `agent install`, `agent run`,
`remote setup`, `remote allow` and `remote direct on`. `undo --list` is still
available. The fleet commands omit Laptop, and `--to here` is refused because
entries in the section of Laptop would have no effect. The repository can still
be edited for the other Macs, for example with `heimr add jq --to shared`.

`heimr sync` on Laptop verifies the signatures of incoming commits as soon as
a key for this purpose is given by `gpg.ssh.allowedSignersFile` in Git or by
`heimr fleet key`. An [unsigned commit](agent-security.md#signed-commits) is
then refused.

The entry `control` requires heimr 0.4.0 or later on every Mac that uses the
repository. An older version reports it as unknown and stops `apply`. If
[`requires`](upgrading.md#a-minimum-version-for-a-config-repository) is set,
the required version is shown as well.

A repository without any `[machine]` section applies to every Mac on which it
is present. Therefore a section has to be added for each Mac of the owner
before one is added for the controlling Mac.

## See all Macs at once

```console
$ heimr fleet status --all-projects
PROJECT  MACHINE     MODE      REPORTED   IN SYNC  APPLY  CAPTURE  CONFLICT  NEW
film     cutting-01  manage    2 min ago       41      0        0         0    0
film     cutting-02  manage    2 min ago       39      2        0         0    0
office   desk-01     settings  3 h ago         12      0        1         0    0

2 of 3 machines need attention, in film and office.
  ("heimr --project film fleet plan" asks what waits there)
  ("heimr --project office fleet plan" asks what waits there)
```

heimr fetches the reports of the repositories one after the other. If one of
them cannot be read, the others are still shown, and the reason is given below
the table. In this case the exit code is 1. The same exit code is returned if
a Mac failed, works with different commits, has not reported for 12 hours (or
longer if its agent runs less often), could not read one of its areas, or sent
an answer that cannot be trusted. The controlling Mac is not listed.

Only `fleet status` covers all projects. `fleet apply`, `fleet upgrade` and
the other fleet commands always operate on a single one.

## Share settings between projects

Programs and settings that every owner should receive can be stored in a single
place, which is called a base. A base is a folder in a Git repository of the
administrator. It contains a file named `base.toml`:

```toml
[packages]
formulae = ["jq"]
casks = ["firefox"]

[defaults."com.apple.finder"]
ShowPathbar = true
```

The folder must not contain a `heimr.toml`. It can be a subfolder of an
existing repository, for example `~/Developer/mac-config/common`. After the
file has been committed, the folder is assigned to each project that should
use it:

```bash
heimr projects base office ~/Developer/common
heimr projects base film ~/Developer/common
```

Different projects can have different bases, and a project without a base is
not affected.

The base is then copied into the projects:

```console
$ heimr projects update-base
PROJECT  BASE        CHANGE
film     4f1c09a2be  first copy; defaults, packages; requires heimr 0.4.0
office   4f1c09a2be  packages.casks

[heimr] requires becomes 0.4.0 in film: an older heimr ignores base.toml without a word, and with this line it stops until it is updated

~ Commit this into 2 projects? y yes, p pick, n no (no)
```

Each project receives the file as `base.toml` next to its `heimr.toml`, in a
separate commit. heimr neither pushes this commit nor applies it. After it has
been examined, it is published with `heimr --project office commit --push`.
Since the copy is complete, the Macs of the owner do not need access to the
repository of the administrator.

heimr copies the committed version of the base. The command is refused while
`base.toml` has uncommitted changes there or contains a value that `heimr
check` would reject. A project that cannot be updated is omitted, and the
reason is shown. This is the case, for example, if its `base.toml` has
uncommitted changes, if a merge or rebase is unfinished, or if one of its Macs
could not load the result. The other projects are still updated, and the exit
code is 1. Without a terminal, heimr only shows the table and returns exit code
2. With `--yes` the changes are committed without a question.

A copy is replaced without a further question if its commit is part of the
history of the base on this Mac, or if both have the same content. Otherwise
the copy may be the newer one. This occurs if another Mac made the copy and
the base was not pulled here, if the history of the base was rewritten, or if
the project was assigned a different base. In a terminal, heimr then asks for
each of these projects, even with `--yes`. Without a terminal, they are
omitted. A base in a shallow clone lacks its older commits, which are fetched
by running `git fetch --unshallow` in its folder.

### Take the base away

```console
$ heimr projects base film --none
PROJECT  BASE        CHANGE
film     4f1c09a2be  removes base.toml; defaults, packages

~ Commit this into 1 project? y yes, n no (no)
```

heimr removes `base.toml` from the project in a separate commit and removes
the assignment of the base on this Mac. The commit is published with `heimr
--project film commit --push`. Afterwards the shared settings no longer apply
there. Programs and settings that the Macs already have are kept, as is
`requires` in `heimr.toml`.

If the file cannot be removed, for example because it has uncommitted changes,
the project keeps its base. The same holds for a file that was deleted without
a commit, since the Macs of the owner still receive it, and for a project
whose folder no longer exists. Without a terminal, heimr changes nothing and
returns exit code 2, unless `--yes` is given.

### What a base can contain

The following sections have the same meaning as in [heimr.toml](config.md):

- `packages`, with `taps` and `ignore`
- `services`; the property list of a launch agent has to be stored in the
  project itself
- `default_apps`
- `defaults`, `defaults_host`, `defaults_reset` and `defaults_host_reset`
- `appearance`, `apps`, `menubar` and `dock`

All other sections are refused and named in the message, for example `files`,
`sudo`, `headless`, `system`, `automation` or the section of a Mac. They would
require additional files or grant rights on the Mac of another person, and
this decision belongs in the repository of the owner. A tap from the base
still has to be [trusted on each Mac](package-sources.md#taps-and-trust).
[examples/base/base.toml](../examples/base/base.toml) can be used as a
starting point.

### Different in one project

The base is the lowest layer. All values in `heimr.toml`, whether in the
shared part, in a profile or in the section of a Mac, take precedence over it.
This also holds if both define the same key of a domain in different sections.
If `heimr.toml` sets the key under `[apps.Stats.values]`, the entry of the
base under `[defaults]` or `[defaults_reset]` is ignored, and vice versa. A
key in the [Terminal file](appearance.md#terminal-profiles) of the project
takes precedence as well. A package of the base is excluded as follows:

```console
$ heimr --project office remove jq
shared applies to every Mac, so it leaves the list of every Mac
Laptop only controls the other Macs of this repository, so heimr leaves it unchanged.

✓ formula jq: shared leaves it out with "-jq", because base lists it.
```

`capture`, `set` and the other commands always write to `heimr.toml` and never
to `base.toml`. `heimr unset` cannot remove a value that originates from the
base. Such a value is overridden with `heimr set`, or the key is deleted with
`heimr reset <domain> <key>`, also if the base sets it under `[apps]`. For a
value from `defaults_host`, `--host` has to be added. `heimr unignore` removes
a name of the base from the ignore list by writing it with a leading `-` under
`[packages] ignore` in `heimr.toml`.

The name `base.toml` has to be written in lower case, and a repository with a
`Base.toml` is not loaded. The file is renamed with `git mv Base.toml
base.toml`, since Git on a Mac usually keeps the old name if the file is
renamed in the Finder.

`base.toml` should not be edited in a project. Its first line contains the
commit from which it originates and a checksum of the remaining content. If
the checksum does not match, `heimr check` reports this, and `apply` and the
agent stop. This mechanism detects accidental changes. It provides no
protection against a person with write access to the repository, who can also
write a new checksum. [Signed commits](agent-security.md#signed-commits) cover
`base.toml` like every other file.

## See and change the list

```console
$ heimr projects list
PROJECT  REPOSITORY          THIS MAC        BASE
film     ~/Developer/studio  has no section  4f1c09a2be, base is at 9b2d7710ce
office   ~/Developer/office  only controls   9b2d7710ce
  ("heimr projects update-base film" copies the current base)
```

The last column shows the commit of the base that a project contains, and
whether the base has a newer one. Only commits that change `base.toml` are
considered. If the commit of a copy is not in the history of the base on this
Mac and its content differs, this is stated in the column, and `heimr projects
list` does not suggest an update.

If `THIS MAC` shows `is managed`, the repository also changes the Mac on which
the command is run. This is intended for the repository of the administrator.
Two repositories that manage the same Mac overwrite each other's changes, and
`heimr projects add` prints a warning in this case. The agent works for only
one of them, and `heimr agent status` in the other one shows which.

`heimr projects remove film` removes the name and the assignment of the base
from the list and does not change the folder. `heimr projects rename film
studio` changes only the name in the list. If a folder has been moved, the
project has to be removed and added again.
