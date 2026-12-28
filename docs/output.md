# Reading the output

heimr compares two sides, and two words name them. `repo` is the repository and
`mac` is this Mac. In a terminal with color, `repo` is blue and `mac` yellow.

## What status shows

```text
AREA      ENTRY                                  STATUS    DETAIL
defaults  NSGlobalDomain AppleShowAllExtensions  capture   mac true, repo false
defaults  com.apple.dock tilesize                conflict  repo 48.0, mac 33.0
defaults  com.apple.finder FXPreferredViewStyle  apply     repo "clmv", mac "Nlsv"

1 of 4 entries in sync; 1 to apply, 1 to capture, 1 in conflict.
  ("heimr apply" takes the repo's side where the repo changed)
  ("heimr capture" takes this Mac's side where the Mac changed)
```

| Status | Meaning | What to do |
|---|---|---|
| `apply` | the repository changed | `heimr apply` |
| `capture` | this Mac changed | `heimr capture`, or `heimr apply` with the name of the entry for the value of the repository |
| `conflict` | both changed | [choose a side](everyday.md#settle-a-conflict) |
| `new` | this Mac has never had the entry | `heimr apply` with its name, or `--all` |
| `unmanaged` | only this Mac has it, and the repository doesn't mention it | nothing, or `heimr capture` |
| `unreadable` | heimr can't read this side | see [Troubleshooting](troubleshooting.md#an-apps-settings-are-unreadable) |
| `in sync` | both are the same; only with `--all` or a search term | nothing |

Long values are shortened with `…`. `heimr status --wide` shows them in full,
and `heimr diff` lists both sides below each other:

```text
files ~/.gitconfig  apply
  layer  shared all Macs
  repo  files/home/.gitconfig
  mac   ~/.gitconfig
  @@ -1,3 +1,3 @@
        [user]
        name = Kim
  repo  email = kim@work.example
  mac   email = kim@home.example
```

The last line says how the command went. It starts with `✓` when everything went
well and with `×` when something failed. Without a symbol, something is left for
you to do. The lines in parentheses below it suggest commands. `advice = false`
under `[settings]` hides them on every Mac. `--quiet` shows only warnings and
errors and asks no questions, so a command that needs an answer stops with exit
code 2.

## Choose from a list

`capture` shows a list before it writes, and `apply`, `undo` and `upgrade` show
one when you answer their question with `p`:

| Key | What it does |
|---|---|
| Up and Down | move |
| Space | switch the entry on or off |
| Ctrl+A | switch all entries on or off |
| Return | confirm |
| Esc | cancel |

In a longer list you can type to filter it. If chosen entries are hidden by the
filter, the first Return shows them again and the second one confirms.

## Progress and logs

While heimr waits, a small symbol turns and shows the elapsed time. For packages
there is a bar with the number done and the current one. One package can take
minutes, especially a Cargo crate that is built on your Mac.

Homebrew and the other tools don't print into heimr's output. Everything they
say goes to a file in `~/Library/Logs/heimr`, and an error names that file. With
`--verbose` you see their lines while the command runs, along with every command
heimr starts.

## Passwords and Touch ID

heimr asks for administrator rights right before the step that needs them and
says what for. It gives them up again after that step. The dialog itself comes
from macOS and always names `sudo`.

## Use it in a script

In a pipe, heimr prints whole lines without color, so `grep` and `awk` work:

```bash
heimr status | grep cask
heimr status --json
heimr plan --json
```

[`heimr login-items`](settings.md#login-items),
[`heimr services list`](services.md#see-what-runs),
[`heimr default-app list`](default-apps.md#see-what-is-set),
[`heimr machine list` and `heimr profile list`](machines.md) and
`heimr fleet status`, `plan` and `doctor` take `--json` too. [All Macs in a script](fleet.md#all-macs-in-a-script)
lists the fields of the fleet commands.

`status` and `plan` print a list with one object per entry:

| Field | Content |
|---|---|
| `area`, `id`, `label` | the area, the name for commands, and the name in the table |
| `status` | `in_sync`, `apply`, `capture`, `conflict`, `new`, `unmanaged` or `unreadable` |
| `unreadable` | whether this Mac's value couldn't be read |
| `repo`, `mac` | both values in short form, `null` where there is none |
| `hidden` | whether `repo` or `mac` holds a remark instead of the value, because a [secret](dotfiles.md#files-with-a-secret-in-them) is or could be in it; both can then read the same although the values differ |
| `needs_root` | whether the change needs administrator rights |
| `note` | a remark, or `null` |
| `versions` | only when heimr looked versions up, as with `--outdated`: `installed`, `available`, `outdated`, `held` and `updates_itself` |

Entries in sync are only in the list with `status --all`. `plan --json` leaves
out what a plain `apply` leaves out, so the list can be empty while the exit
code is 2. `plan --all --json` has those entries too.

The result goes to stdout. Progress, warnings, errors and hints go to stderr.

heimr asks questions only in a terminal. Anywhere else it stops with exit code 2
and names the flag that answers the question, mostly `--yes`. Switching on
remote control is an exception. It has no such flag and needs a person. So does
the question of `heimr agent install` whether reports may go to the `notify`
address in `heimr.toml`. Without a terminal, heimr installs the agent, sends no
messages and says so.

## Environment variables

`HEIMR_REPO` names the repository, `HEIMR_MACHINE` the machine and `HEIMR_STATE`
the state file. The options `--repo`, `--machine` and `--state` come first.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | it worked, or there was nothing to do |
| 1 | something failed |
| 2 | something is left to do, a question wasn't answered or was answered with no, or the command was written wrong |
| 3 | `remote setup` switched remote control on, but the agent waits for a signed commit |
| 4 | not found: the package, key, file, Dock entry, service, project, Mac or profile you named isn't there; `upgrade` and the fleet commands that ask other Macs return 2 for a name they don't know, and so does `--project`; `status`, `diff`, `plan`, `apply` and `capture` return 0 |
| 5 | `remote setup` switched remote control on, but your account isn't the one logged in at the screen, so no agent runs yet |
| 6 | `remote setup --background` switched remote control on, but the background agent could not be installed |
| 130 | interrupted with Ctrl+C |

A file that can't be read is a failure too. `plan` and `apply` name it and
return 1 when nothing else is left to do. They also return 1 when none of the
entries you asked for can be read, and `plan` does when all it lists is a whole
domain without values in the repository.

Code 2 for something left to do comes from

- `plan`, `fleet plan` and `docs --check`, when there is anything to apply or
  write
- `apply`, when it applied nothing because the rest waits for you
- `prune` without `--yes`, when it found a package to remove or old versions and
  downloads to clear, and with `--yes` when App Store apps stayed because nobody
  gave the password
- `upgrade`, when it had to leave out everything it planned, or when a package
  you named isn't installed, heimr itself can't be updated here or packages are
  switched off on this Mac

`upgrade` returns 0 when a package you named stays as it is on purpose, because it
is pinned, on the ignore list or listed with a version, and names the reason.
`status`, `diff`, `plan`, `apply` and `capture` also return 0 when nothing matches
the name you gave, and say so. They take it as a filter, not as the name of one
entry.

`undo` returns 1 when a change it was to take back is still there, when it had to
leave out everything it found, and when a launch agent it stopped starts again at
the next login.

`status` returns 0 also when entries differ, and 1 when an area couldn't be
read. A single `unreadable` entry doesn't change the code. `plan` returns 2 when
there is something to apply. `check` and `doctor` return 1 when they find a
problem. `status --outdated` and `upgrade` return 1 when a source such as npm or
Go didn't answer. `prune` with a name returns 2 when another package still needs
it.

The fleet commands that send a request return 1 when a Mac refused, failed or
didn't answer in time, when an answer can't be trusted, and when nothing was
sent because remote control isn't on at any Mac asked or all of them still have
a request waiting. When you chose the Macs by name, with `--profile` or with
`--except`, one of them that got no request is enough for 1. `fleet plan` also
returns 1 when a Mac answered for another commit or couldn't read one of its
areas. With `--wait 0` heimr waits for no answer and returns 0 once every Mac
you chose has its request.

`fleet status` returns 1 when a Mac failed, works with other commits, gets no new
ones, hasn't reported under its new name yet, hasn't reported for 12 hours
(longer if its agent runs less often) or couldn't read one of its areas, and when
an answer can't be trusted. `fleet rollout` returns 1 when a Mac in the wave
failed or didn't answer in time, and 0 when the wave went through or was sent
with `--wait 0`.

With `--ssh`, `fleet plan` returns 1 as soon as one Mac is silent.
`fleet status` does so only when none answers or when none of the Macs you named
has an SSH address, and the table names the silent ones. An unreadable area on
the Mac you sit at counts there as well. `fleet plan` and `fleet apply` return 1
when a Mac didn't get the commits of the Mac you sit at. `fleet apply` and
`fleet upgrade` also return 1 when no other Mac could be asked, and `fleet plan`
when this Mac isn't among the ones you chose either.

With `--direct`, every Mac that gives no answer that counts is enough for 1,
also in `fleet status`.

## Colors and symbols

| Looks like | Meaning |
|---|---|
| `repo` in blue, `mac` in yellow | which side a value comes from |
| red and bold | a conflict or an error |
| dim | headers and hints |
| `✓` and `×` | done and failed, `[ok]` and `[x]` without UTF-8 |
| `~` | a question |

heimr uses the 16 colors of your terminal's own scheme. `NO_COLOR`, `--no-color`
and `TERM=dumb` switch color off, and `--color always` keeps it on in a pipe. No
message depends on color or on a symbol alone.
