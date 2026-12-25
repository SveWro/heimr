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
| `capture` | this Mac changed | `heimr capture`, or `heimr apply` with the name of the entry to undo it |
| `conflict` | both changed | [choose a side](everyday.md#settle-a-conflict) |
| `new` | this Mac has never had the entry | `heimr apply` with its name, or `--all` |
| `unmanaged` | only this Mac has it, and the repository doesn't mention it | nothing, or `heimr capture` |
| `unreadable` | heimr can't read this side | see [Troubleshooting](troubleshooting.md#an-apps-settings-are-unreadable) |
| `in sync` | both are the same; only with `--all` or a search term | nothing |

Long values are shortened with `…`. `heimr status --wide` shows them in full,
and `heimr diff` lists both sides below each other:

```text
files .gitconfig  apply
  repo  files/.gitconfig
  mac   ~/.gitconfig
  @@ -1,3 +1,3 @@
        [user]
        name = Kim
  repo  email = kim@work.example
  mac   email = kim@home.example
```

The last line says how the command went. It starts with `✓` when everything went
well and with `×` when something failed. Without a symbol, something is left for
you to do. The lines in parentheses below it suggest commands. `--quiet` hides
them, and `advice = false` under `[settings]` hides them on every Mac.

## Choose from a list

`capture` shows a list before it writes, and `apply` and `upgrade` show one when
you answer their question with `p`:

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

The result goes to stdout. Progress, warnings, errors and hints go to stderr.

heimr asks questions only in a terminal. Anywhere else it stops with exit code 2
and names the flag that answers the question, mostly `--yes`. Switching on
remote control is the exception. It has no such flag and needs a person.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | it worked, or there was nothing to do |
| 1 | something failed |
| 2 | something is left to do, a question wasn't answered, or the command was written wrong |
| 3 | `remote setup` switched remote control on, but the agent waits for a signed commit |
| 4 | not found: a key for `unset`, a Dock entry, a managed file |
| 130 | interrupted with Ctrl+C |

Code 2 for something left to do comes from

- `plan`, `fleet plan` and `docs --check`, when there is anything to apply or
  write
- `apply`, when it applied nothing because the rest waits for you
- `prune` without `--yes`, when it found something to remove, and with `--yes`
  when only App Store apps were left to remove and nobody gave the password
- `upgrade`, when it had to leave out everything it planned

The fleet commands return 1 when a Mac refused, failed or didn't answer in time,
when an answer can't be trusted, and with `--ssh` when no Mac could be asked.
`fleet plan` also returns 1 when a Mac answered for another commit. With
`--wait 0` heimr sends the request and returns 0.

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
