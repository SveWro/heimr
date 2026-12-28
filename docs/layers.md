# Layers and capture

Most commands that write to the repository have to decide who the change is for:
every Mac, a group or this one. If you don't say, they choose by the rules
below.

## Say which layer you mean

Commands that add, change or remove an entry take `--to`:

| `--to` | Writes to |
|---|---|
| `here` | the section of this Mac, `[machine.<name>]` |
| `shared` | the part every Mac uses |
| `profile:travel` | a profile |
| `machine:Studio` | the section of another Mac; not for `capture` and `record` |

`capture` and `record` take their values from the Mac they run on, so they only
write to layers this Mac uses. `heimr unset` works the other way and removes a
key from every layer this Mac uses, or only from the one `--to` names.

If the repository has a [`base.toml`](projects.md#share-settings-between-projects),
`heimr diff` calls its layer `base`. No command writes there, and `--to base` is
refused, because the file is a copy. A change to one of its values goes to the
shared part, or to the layer you name.

## Where capture writes on its own

Without `--to`, an entry stays where it is. A key that is in `[machine.Laptop]`
is updated there, a shared one stays shared, and anything new goes to the shared
part. When the repository has more than one Mac, `capture` first shows every
entry with its target and asks:

```console
$ heimr capture
AREA      ENTRY                    TARGET
defaults  com.apple.dock tilesize  shared all Macs

~ Write as shown? y yes, h all to this Mac, s all to shared, n no (y)
```

`heimr diff` shows the layer an entry comes from.

A Mac that has just joined often lacks things the others have. `capture` notes
those only for this Mac, as a reset or with `"-name"`, and doesn't touch the
shared part. An explicit `--to shared`, or the answer `s`, removes them for
everyone. A [whole domain](settings.md#take-over-a-whole-domain) this Mac has no
settings in is left out until you name a target with `--to`.

## A standing answer

`[capture]` in `heimr.toml` sets a fixed target for an area:

```toml
[capture]
default = "shared"
dock = "machine"
```

`machine` means the same as `--to here`. `origin` is the behavior described
above and applies wherever nothing else is set.

## What the two choices do

| | `--to here` | `--to shared` |
|---|---|---|
| setting, app value, appearance | this Mac gets its own value, the shared one stays | the shared value changes, and this Mac's own one is removed |
| key deleted on the Mac | reset on this Mac only | removed from the repository |
| package installed | listed for this Mac | listed for every Mac |
| package uninstalled | `"-name"` for this Mac, the others keep it | off the shared list; the own list of another Mac is never touched |
| Dock | this side of the Dock for this Mac, the other side stays shared | the shared list; apps this Mac doesn't have keep their place |
| menu extra | shown or hidden on this Mac | on every Mac |
| desktop picture | this Mac | every Mac without its own |
| dotfile | a copy in `files/machines/<name>/`, which wins over `files/home/` | `files/home/`, and this Mac's own copy is removed |
| Terminal, whole domains | a file of its own, `name.<machine>.plist` | the shared file, with everything from this Mac's Terminal |

An app value under `[apps]` has no reset. If you delete such a key on one Mac,
`--to here` leaves it as it is. Remove it for everyone with `--to shared`, or give
this Mac its own value. An app value that comes from
[`base.toml`](projects.md#different-in-one-project) is the exception: heimr records
a reset for it.

A [setting per computer](settings.md#settings-per-computer) is left as it is too
when you capture with `--to here`. `heimr reset <domain> <key> --host --to here`
records that this Mac has to be without it.

When you capture for all Macs, heimr also clears this Mac's own value, so that
the new one applies here too. It leaves a layer alone when clearing it would
change another Mac, and tells you which layer still decides.

An exclusion such as `"-redis"` in a profile that another Mac uses stays, even if
you capture for all Macs or move the entry there. heimr names the profile. This
Mac gets the entry with `--to here`, and every Mac with the profile gets it when
you name the profile with `--to`.

## Move something that is already in sync

A Dock that was captured for one Mac can become everyone's later. Nothing
differs at that point, so `capture` needs to be told:

```bash
heimr capture dock --to shared --move
```

For packages, a move takes them off the list they came from. Macs that don't use
the new layer lose them, and heimr names those Macs.

## When heimr refuses

Before it saves anything, heimr works out what every Mac would get with the new
file. It writes nothing when

- a Mac that doesn't use the target would get a different value,
- a Mac that uses it would end up with a value that is neither the captured one
  nor the one in the target,
- a move would change the value of this Mac,
- the first Terminal file of a layer would switch another Mac away from the file
  it uses now, or
- an app of another Mac would end up with a different preference domain.

In most of these cases `--to here` does what you want. Pictures and plist files
are written only after the new configuration has been checked. A file that
another layer still uses is never overwritten or removed.

## Decide a single entry

A whole area only takes what changed on one side. When you name an entry in
full, the command you run decides it, even if both sides changed:

```bash
heimr apply defaults com.apple.dock/tilesize
heimr capture defaults com.apple.dock/tilesize
```

`apply` takes the repository's value and `capture` the one from this Mac. A
domain or a folder, such as `com.apple.dock` or `.ssh`, only narrows the command
and decides nothing.

heimr remembers the last value both sides agreed on. `capture` leaves that
memory alone until the next `status`, so if you throw a capture away with
`git checkout`, the change on your Mac is still pending. `heimr sync` and
`heimr commit --push` update the memory before they take new commits, so a
captured value that another Mac changes later shows as `apply`. If you captured
a removal and another Mac adds the entry again, it shows as `new`. Editing the
section of another Mac never touches the memory of this one.

## What status calls unmanaged

An area the repository doesn't mention shows as `unmanaged`, and
`heimr capture <area>` takes it over. Once the repository describes part of the
Dock, the menu bar or the appearance, `status` is silent about the rest. Run
`heimr capture dock`, `heimr capture menubar` or `heimr capture appearance` in a
terminal, and heimr still offers it. An entry you name, as in
`heimr capture menubar VPN`, is taken with `--yes` as well. The desktop picture
shows up as unmanaged only when the `wallpaper` formula is installed.

## What status calls unreadable

heimr doesn't compare what it can't read. That happens with apps such as Safari,
whose settings macOS keeps from a terminal without Full Disk Access, and with a
package tool that gives no answer. `apply` and `capture` leave these entries out
until they can be read. The same goes for a dotfile Git couldn't merge, until
the conflict in it is settled.

If a package tool isn't installed at all, its list counts as empty. A first
`heimr apply --all` therefore installs VS Code and then its extensions.

## A Mac without a section

If `heimr.toml` has sections for other Macs but none for this one,
`heimr status` and `heimr plan` compare this Mac with the shared part and print
a warning. `heimr apply` changes nothing until the Mac has a section.
`heimr init` adds one, and so does `heimr capture --to here`. A repository
without any
`[machine]` sections applies to every Mac. heimr finds the section by the
computer name. `--machine` or `HEIMR_MACHINE` sets another name. If the file has
machine sections and none with that name, `heimr status`, `plan` and `apply`
stop. An agent installed with such a name keeps it. After a rename on another
Mac, `heimr machine rename` gives this one its
[new name](machines.md#rename-a-mac).