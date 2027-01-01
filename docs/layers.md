# Layers and capture

Most commands that write to the repository have to determine to which Macs a
change applies: to every Mac, to a group, or to this one. If no layer is given,
heimr selects one by the rules below.

## Select a layer

Commands that add, change or remove an entry accept `--to`:

| `--to` | Target |
|---|---|
| `here` | the section of this Mac, `[machine.<name>]` |
| `shared` | the part that every Mac uses |
| `profile:travel` | a profile |
| `machine:Studio` | the section of another Mac; not for `capture` and `record` |

`capture` and `record` read their values from the Mac on which they run, and
therefore write only to layers that this Mac uses. In contrast, `heimr unset`
removes a key from every layer that this Mac uses, or only from the one given
with `--to`.

If the repository has a
[`base.toml`](projects.md#share-settings-between-projects), `heimr diff` shows
its layer as `base`. Since this file is a copy, no command writes to it, and
`--to base` is refused. A change to one of its values is written to the shared
part or to the given layer.

## Where capture writes on its own

Without `--to`, an entry remains in its layer. A key in `[machine.Laptop]` is
updated there, a shared key remains shared, and new entries are written to the
shared part. If the repository describes more than one Mac, `capture` first
lists every entry with its target and asks for confirmation:

```console
$ heimr capture
AREA      ENTRY                    TARGET
defaults  com.apple.dock tilesize  shared all Macs

~ Write as shown? y yes, h all to this Mac, s all to shared, n no (y)
```

`heimr diff` shows the layer from which an entry originates.

A Mac that was added recently often lacks entries that the others have.
`capture` records such missing entries only for this Mac, as a reset or with
`"-name"`, and does not change the shared part. With an explicit `--to
shared`, or the answer `s`, they are removed for all Macs. A [whole
domain](settings.md#take-over-a-whole-domain) in which this Mac has no
settings is omitted until a target is given with `--to`.

## A standing answer

`[capture]` in `heimr.toml` defines a fixed target for an area:

```toml
[capture]
default = "shared"
dock = "machine"
```

`machine` is equivalent to `--to here`. `origin` denotes the behavior
described above and applies wherever nothing else is set.

## What the two choices do

| | `--to here` | `--to shared` |
|---|---|---|
| setting, app value, appearance | this Mac has a separate value, the shared one is kept | the shared value changes, and the separate one of this Mac is removed |
| key deleted on the Mac | reset on this Mac only | removed from the repository |
| package installed | listed for this Mac | listed for every Mac |
| package uninstalled | `"-name"` for this Mac, the others keep it | removed from the shared list; the separate list of another Mac is never changed |
| Dock | this side of the Dock for this Mac, the other side remains shared | the shared list; apps that this Mac does not have keep their position |
| menu extra | shown or hidden on this Mac | on every Mac |
| desktop picture | this Mac | every Mac without a separate one |
| dotfile | a copy in `files/machines/<name>/`, which takes precedence over `files/home/` | `files/home/`, and the separate copy of this Mac is removed |
| Terminal, whole domains | a separate file, `name.<machine>.plist` | the shared file, with everything from the Terminal of this Mac |

For an app value under `[apps]` there is no reset. If such a key is deleted on
one Mac, `--to here` therefore has no effect on it. The key is removed for all
Macs with `--to shared`, or this Mac is assigned a separate value. An app
value from [`base.toml`](projects.md#different-in-one-project) is an
exception, for which heimr records a reset.

For a [setting per computer](settings.md#settings-per-computer) that was
deleted on this Mac while a lower layer still sets it, `--to here` records
nothing either. `heimr reset <domain> <key> --host --to here` records that the
key has to be absent on this Mac.

If a value is captured for all Macs, heimr also removes the separate value of
this Mac, so that the new one applies here as well. heimr does not change a
layer if the change would affect another Mac. In this case heimr reports which
layer still takes precedence.

An exclusion such as `"-redis"` in a profile that another Mac uses is kept,
even if the entry is captured for all Macs or moved to the shared part, and
heimr reports the profile. `--to here` adds the entry for this Mac, and `--to`
with the name of the profile adds it for every Mac that uses the profile.

## Move something that is already in sync

A Dock that was captured for one Mac can be shared with all Macs later. Since
there is no difference at this point, `capture` requires an additional option:

```bash
heimr capture dock --to shared --move
```

For packages, a move removes them from the list from which they originate. Macs
that do not use the new layer then lose these entries, and heimr names them.

## When heimr refuses

Before anything is stored, heimr computes the resulting configuration of every
Mac. Nothing is written if

- a Mac that does not use the target would receive a different value,
- a Mac that uses it would receive a value that is neither the captured one
  nor the one in the target,
- a move would change the value of this Mac,
- the first Terminal file of a layer would replace the file that another Mac
  uses now, or
- an app of another Mac would receive a different preference domain.

In most of these cases `--to here` has the intended effect. Pictures and plist
files are written only after the new configuration has been checked. A file
that is still used by another layer is never overwritten or removed.

## Decide a single entry

If a whole area is given, only changes that were made on one side are included.
If an entry is given by its full name, the command decides it even if both
sides changed:

```bash
heimr apply defaults com.apple.dock/tilesize
heimr capture defaults com.apple.dock/tilesize
```

`apply` takes the value of the repository and `capture` that of this Mac. A
domain or a folder, such as `com.apple.dock` or `.ssh`, only restricts the
command and does not decide a conflict.

heimr stores the last value on which both sides agreed. `capture` leaves this
value unchanged until the next `status` updates it. If a capture is discarded
with `git checkout`, the change on the Mac is therefore still detected. `heimr
sync` and `heimr commit --push` update the stored values before they take new
commits, so that a captured value that another Mac changes later is shown as
`apply`. If a removal was captured and another Mac adds the entry again, it is
shown as `new`. Editing the section of another Mac has no effect on the stored
values of this one.

## What status calls unmanaged

An area that the repository does not mention is shown as `unmanaged` and is
added with `heimr capture <area>`. Once the repository describes a part of the
Dock, the menu bar or the appearance, `status` no longer reports the rest. It
is still offered by `heimr capture dock`, `heimr capture menubar` or `heimr
capture appearance` in a terminal. An entry that is named, as in `heimr
capture menubar VPN`, is also captured with `--yes`. The desktop picture is
shown as unmanaged only if the `wallpaper` formula is installed.

## What status calls unreadable

Entries that cannot be read are not compared. This applies to apps such as
Safari, whose settings macOS protects from a terminal without Full Disk
Access, and to a package tool that does not respond. `apply` and `capture`
omit these entries until they can be read. The same holds for a dotfile that
Git could not merge, until the conflict in it has been resolved.

If a package tool is not installed at all, its list is treated as empty.
Therefore the first `heimr apply --all` installs VS Code and then its
extensions.

## A Mac without a section

If `heimr.toml` has sections for other Macs but none for this one, `heimr
status` and `heimr plan` compare this Mac with the shared part and print a
warning. `heimr apply` changes nothing until the Mac has a section, which is
added by `heimr init` or by `heimr capture --to here`. A repository without
any `[machine]` section applies to every Mac.

The section is selected by the computer name. Another name can be given with
`--machine` or `HEIMR_MACHINE`. If the file has machine sections but none with
that name, `heimr status`, `plan` and `apply` stop. An agent that was installed
with such a name keeps it. If this Mac was renamed by a command on another Mac,
it adopts its [new name](machines.md#rename-a-mac) once `heimr machine rename`
is run here.
