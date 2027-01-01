# Reading the output

heimr compares two sides, which are denoted by two words in the output. `repo`
is the repository, and `mac` is this Mac. In a terminal with color, `repo` is
shown in blue and `mac` in yellow.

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

| Status | Meaning | Action |
|---|---|---|
| `apply` | the repository changed | `heimr apply` |
| `capture` | this Mac changed | `heimr capture`, or `heimr apply` with the name of the entry for the value of the repository |
| `conflict` | both changed | [select a side](everyday.md#settle-a-conflict) |
| `new` | this Mac has never had the entry | `heimr apply` with its name, or `--all` |
| `unmanaged` | the entry exists only on this Mac, and the repository does not mention it | none, or `heimr capture` |
| `unreadable` | this side cannot be read | see [Troubleshooting](troubleshooting.md#the-settings-of-an-app-are-unreadable) |
| `in sync` | both are equal; shown only with `--all` or a search term | none |

Long values are shortened with `…`. `heimr status --wide` shows them in full,
and `heimr diff` lists both sides one below the other:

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

The last line states the result of the command. It starts with `✓` if the
command succeeded and with `×` if something failed. If it has no symbol,
something remains to be done. The lines in parentheses below it suggest
commands, and are hidden on every Mac with `advice = false` under `[settings]`.
`--quiet` shows only warnings and errors and asks no questions, so that a
command that requires an answer stops with exit code 2.

## Choose from a list

`capture` shows a list before it writes. `apply`, `undo` and `upgrade` show
one if their question is answered with `p`:

| Key | Function |
|---|---|
| Up and Down | move |
| Space | select or deselect the entry |
| Ctrl+A | select or deselect all entries |
| Return | confirm |
| Esc | cancel |

A longer list is filtered by typing. If the filter hides selected entries, the
first Return shows them again, and the second one confirms the selection.

## Progress and logs

While heimr waits, a rotating symbol and the elapsed time are shown. For
packages, a progress bar shows the number of completed packages and the
current one. A single package can take several minutes, especially a Cargo
crate that is compiled on the Mac.

The output of Homebrew and of the other tools is not mixed with that of heimr.
It is written to a file in `~/Library/Logs/heimr`, and an error message
contains the name of this file. With `--verbose` these lines are shown while
the command runs, together with every command that heimr starts.

## Passwords and Touch ID

heimr requests administrator rights immediately before the step that requires
them, states the purpose, and releases them after this step. The dialog itself
is provided by macOS and always names `sudo`.

## Use it in a script

In a pipe, heimr prints complete lines without color, so that they can be
processed with `grep` and `awk`:

```bash
heimr status | grep cask
heimr status --json
heimr plan --json
```

`--json` is also supported by [`heimr login-items`](settings.md#login-items),
[`heimr services list`](services.md#list-the-services), [`heimr default-app
list`](default-apps.md#list-the-default-apps), [`heimr machine list` and `heimr
profile list`](machines.md) and `heimr fleet status`, `plan` and `doctor`. The
fields of the fleet commands are listed under [All Macs in a
script](fleet.md#all-macs-in-a-script).

`status` and `plan` print a list with one object per entry:

| Field | Content |
|---|---|
| `area`, `id`, `label` | the area, the name for commands, and the name in the table |
| `status` | `in_sync`, `apply`, `capture`, `conflict`, `new`, `unmanaged` or `unreadable` |
| `unreadable` | whether the value of this Mac could not be read |
| `repo`, `mac` | both values in short form, `null` if there is none |
| `hidden` | whether `repo` or `mac` contains a remark instead of the value, because a [secret](dotfiles.md#files-with-a-secret-in-them) is or could be in it; both remarks can then be equal although the values differ |
| `needs_root` | whether the change requires administrator rights |
| `note` | a remark, or `null` |
| `versions` | only if heimr determined versions, as with `--outdated`: `installed`, `available`, `outdated`, `held` and `updates_itself` |

Entries in sync are included only with `status --all`. `plan --json` omits the
same entries as `apply` without arguments, so that the list can be empty while
the exit code is 2. `plan --all --json` includes these entries as well.

The result is written to stdout. Progress, warnings, errors and hints are
written to stderr.

heimr asks questions only in a terminal. Otherwise it stops with exit code 2
and shows the option that answers the question, which is `--yes` in most
cases. There are two exceptions. Remote control has no such option, since it
has to be switched on by a person. The same applies to the question of `heimr
agent install` whether reports may be sent to the `notify` address in
`heimr.toml`. Without a terminal, heimr installs the agent, sends no messages
and reports this.

## Environment variables

`HEIMR_REPO` specifies the repository, `HEIMR_MACHINE` the machine and
`HEIMR_STATE` the state file. The options `--repo`, `--machine` and `--state`
take precedence.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | the command succeeded, or there was nothing to do |
| 1 | something failed |
| 2 | an action is still required, a question was not answered or was answered with no, or the command was invalid |
| 3 | `remote setup` switched on remote control, but the agent is waiting for a signed commit |
| 4 | not found: the given package, key, file, Dock entry, service, project, Mac or profile does not exist; `upgrade` and the fleet commands that send a request to other Macs return 2 for an unknown name, as does `--project`; `status`, `diff`, `plan`, `apply` and `capture` return 0 |
| 5 | `remote setup` switched on remote control, but the account is not the one logged in on the screen, so that no agent runs yet |
| 6 | `remote setup --background` switched on remote control, but the background agent could not be installed |
| 130 | interrupted with Ctrl+C |

A file that cannot be read counts as a failure too. `plan` and `apply` report
it and return 1 if nothing else remains to be done. They also return 1 if none
of the requested entries can be read. `plan` does the same if it lists nothing
but a whole domain without values in the repository.

Exit code 2 for a required action is returned by

- `plan`, `fleet plan` and `docs --check`, if there is anything to apply or
  write
- `apply`, if nothing was applied because the remaining entries require a
  decision
- `prune` without `--yes`, if it found a package to remove or old versions and
  downloads to delete, and with `--yes` if App Store apps were kept because
  the password was not given
- `upgrade`, if all planned packages had to be omitted, or if a given package
  is not installed, heimr itself cannot be updated here, or packages are
  switched off on this Mac

`upgrade` returns 0 if a given package is kept at its version intentionally,
because it is pinned, on the ignore list or listed with a version, and shows
the reason. `status`, `diff`, `plan`, `apply` and `capture` also return 0 if
nothing matches the given name, and report this. They treat the name as a
filter and not as the name of a single entry.

`undo` returns 1 if a change that was to be reverted still exists, if
everything it found had to be omitted, or if a launch agent that was stopped
starts again at the next login.

`status` returns 0 even if entries differ, and 1 if an area could not be read.
A single `unreadable` entry does not affect the exit code. `plan` returns 2 if
there is something to apply. `check` and `doctor` return 1 if they find a
problem. `status --outdated` and `upgrade` return 1 if a source such as npm or
Go did not respond. `prune` with a name returns 2 if another package still
requires the given one.

The fleet commands that send a request return 1 in the following cases: a Mac
refused the request, failed or did not answer in time, an answer cannot be
trusted, or nothing was sent because remote control is not switched on at any
selected Mac or because all of them still have a waiting request. If the Macs
were selected by name, with `--profile` or with `--except`, a single one that
received no request is sufficient for exit code 1. `fleet plan` also returns 1
if a Mac answered for a different commit or could not read one of its areas.
With `--wait 0` heimr does not wait for answers and returns 0 once every
selected Mac has its request.

`fleet status` returns 1 if a Mac failed, works with different commits,
receives no new ones, has not reported under its new name yet, has not
reported for 12 hours (or longer if its agent runs less often) or could not
read one of its areas, and if an answer cannot be trusted. `fleet rollout`
returns 1 if a Mac in the wave failed or did not answer in time, and 0 if the
wave succeeded or was sent with `--wait 0`.

With `--ssh`, `fleet plan` returns 1 as soon as one Mac does not answer. `fleet
status` does so only if none answers or if none of the given Macs has an SSH
address, and the Macs without an answer are listed in the table. With either
command, an area that cannot be read on this Mac also results in exit code 1.
`fleet plan` and `fleet apply` return 1 if a Mac did not receive the commits of
this Mac. `fleet apply` and `fleet upgrade` also return 1 if no other Mac could
be contacted, and `fleet plan` if in addition this Mac is not among the
selected ones.

With `--direct`, a single Mac without a valid answer is sufficient for exit
code 1, also in `fleet status`.

## Colors and symbols

| Representation | Meaning |
|---|---|
| `repo` in blue, `mac` in yellow | the side from which a value originates |
| red and bold | a conflict or an error |
| dim | headers and hints |
| `✓` and `×` | success and failure, `[ok]` and `[x]` without UTF-8 |
| `~` | a question |

heimr uses the 16 colors of the color scheme of the terminal. `NO_COLOR`,
`--no-color` and `TERM=dumb` switch off color, and `--color always` keeps it
on in a pipe. No message relies on color or on a symbol alone.
