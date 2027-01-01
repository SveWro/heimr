# Output rules

These rules apply to every message in the code of heimr. The interpretation of
the output is described in [Reading the output](output.md).

`src/ui.rs` writes all of heimr's output except the help pages, the version
number and JSON. `src/help.rs` renders the help pages, `src/main.rs` prints
them together with the version number, and JSON goes straight to stdout.

## Color

heimr writes no hex values and no 256-color indices. It refers to the 16 base
colors by number, and their appearance is determined by the color scheme of the
terminal.

| Role | Color | SGR | Without color |
|---|---|---|---|
| The repository | blue | 34 | the word `repo` |
| This Mac | yellow | 33 | the word `mac` |
| Conflict, unreadable, error | red, bold | 1;31 | the word, `×` for an error |
| Success | green | 32 | `✓` in the conclusion |
| Warning | bold | 1 | the prefix `warning:` |
| Hint | dim | 2 | parentheses |
| Conclusion | bold | 1 | a line of its own after a blank line |

Table headers and the descriptions next to commands are dim as well. heimr sets
no background color and uses neither italics nor underline. Blue and yellow are
reserved for the words `repo` and `mac`, which state the origin of a value in
the detail of `status` and at the start of a line in `diff`. A conflict belongs
to neither side and is therefore shown in red and bold, like a conflict in `git
status`.

Color is disabled by `NO_COLOR`, by `--no-color`, by `TERM=dumb` and if the
output is not a terminal. Otherwise the 16 colors are used. `--color always`
enables them even in a pipe, and `--color never` is equivalent to `--no-color`.
If both flags are given, the last one applies. Without color, the output
consists of the same text without the escape codes. With `TERM=dumb`, heimr
also omits the waiting line, the progress bar and the window title.

## Symbols

| Symbol | Where | ASCII |
|---|---|---|
| ✓ | the conclusion after success | `[ok]` |
| × | the first line of an error, a package or Mac that failed | `[x]` |
| ~ | a question | `~` |

In every other line the meaning is expressed in words. The status column
contains `apply`, `capture`, `conflict`, `new`, `unmanaged` or `unreadable`,
and with `--all` or a search term also `in sync`. A warning starts with
`warning:`. For a finished package, its name and version are printed, and in a
`fleet` list the name of a Mac is followed by `applied` or `this Mac`. If the
locale is not UTF-8, for example with `LANG=C`, heimr uses ASCII. The locale is
taken from the first of `LC_ALL`, `LC_CTYPE` and `LANG` that has a value.

## Lines and tables

In a terminal, notes, warnings, errors, hints and the conclusion wrap at 80
columns. A command in backticks is never split, and a list breaks only between
its items. Continuation lines are aligned with the text of the first line,
which corresponds to two columns for most lines and to nine after `warning:`. A
line that explains the preceding line is indented by two columns, with at most
two levels.

Each column is as wide as its longest value. A table does not stretch to the
width of the window. Headers are uppercase and dim, columns are separated by
two spaces, numbers are right-aligned and an empty cell shows a long dash (`-`
in ASCII). One free-text column per table, such as the detail in `status`, the
change in `plan` or the URL in `cask list`, is shortened with `…` so that a
terminal line stays within the hard limit of 100 columns, and `--wide` shows
everything. `heimr record` shortens the new value first and then the old one.
`heimr search` has more columns and shortens the notes, the description, the
version and the publisher, in this order and only as far as necessary. With
long names a line can nevertheless exceed the limit. `undo --list` and
`login-items` also shorten more than one column. Tables have no frame, no
colored rows and no column of symbols.

In a terminal with color, the names in `heimr search` are links. The link of a
formula or cask from Homebrew itself leads to its page on formulae.brew.sh, and
that of an App Store app to its page on apps.apple.com. Packages from other
taps have no fixed page and are shown as plain text. If a column was shortened,
a hint shows the same search with `--wide`.

```text
AREA      ENTRY                                  STATUS    DETAIL
defaults  NSGlobalDomain AppleShowAllExtensions  capture   mac true, repo false
defaults  com.apple.dock tilesize                conflict  repo 48.0, mac 33.0
defaults  com.apple.finder FXPreferredViewStyle  apply     repo "clmv", mac "Nlsv"

1 of 4 entries in sync; 1 to apply, 1 to capture, 1 in conflict.
  ("heimr apply" takes the repo's side where the repo changed)
  ("heimr capture" takes this Mac's side where the Mac changed)
```

In a pipe, heimr prints complete lines without wrapping, shortening, color or
control characters. The output can therefore be processed with tools such as
`grep` and `awk`, for example with `heimr status | grep cask`.

The conclusion states the result of the command. It is printed after a blank
line, and only hints follow it. Apart from the first line of an error, it is
the only bold line in the final output of a command. A conclusion starts with
`✓` if the command succeeded, with `×` if something failed, and has no symbol
if something remains to be done.

`plan` and `apply` list omitted entries below the table, after a blank line,
with the reason and the area on an indented line. Before its question, `apply`
prints no hint for these entries, because they can also be selected with `p`:

```text
AREA      ENTRY                CHANGE
packages  Homebrew app iterm2  install from Homebrew

1 more entry differs and is left out; it can be selected with p
  new in the repo  packages: formula gh

~ Apply 1 change? y yes, p pick, n no (no)
```

## Diff

`diff` compares the repo's value of an entry with the Mac's value, so no line
in it is old or removed. Instead of the minus and plus signs of a unified diff,
a line that differs starts with the word for its side. Only this word is blue
or yellow, and the text has the normal color.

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

In a list such as the Dock, each position is shown once. An item that is the
same on both sides appears without a word. Where the sides differ, the item of
the repo is followed by the item of the Mac.

## Streams and hints

The result, which consists of tables, notes and the conclusion, is written to
stdout. Progress, warnings, errors, questions and hints are written to stderr.
`heimr status > now.txt` therefore writes only the result into the file.

A hint shows a command that is applicable in the current state and describes
its effect. It follows the conclusion, indented by two columns, dim and in
parentheses, with the command in quotes so that it can be copied:

```text
  ("heimr apply" takes the repo's side where the repo changed)
```

At most two hints are printed per run. If more than two are applicable, the two
most relevant ones are shown. The hints are printed before a question and are
therefore visible while heimr waits for the answer. `advice = false` in the
`[settings]` section of `heimr.toml` disables hints on every Mac, and `--quiet`
omits them as well.

Without a terminal, progress and warnings on stderr become one event per line:

```text
2026-09-26T10:14:03Z WARN  Homebrew: Not upgrading orion, the latest version is already installed
2026-09-26T10:14:41Z WARN  apps Foo: "~/prefs" is not a preference domain, skipped
```

## Progress

While heimr waits, for example for `defaults export` or `brew`, a spinner `▘ ▀
▝ ▐ ▗ ▄ ▖ ▌` advances every 80 ms. It appears after 200 ms. The elapsed seconds
are added after 2 s and the name of the running step after 10 s, and the line
is cleared when the step ends. Without UTF-8 the spinner is `| / - \`, and
without a terminal it is omitted.

Between consecutive steps the spinner continues and only its text changes.
`upgrade` uses a single spinner while Homebrew fetches the current versions,
while heimr reads the installed packages and while it requests newer versions
from the App Store, crates.io, npm, Go, uv, the heimr repository and rustup.
`status --outdated` shows the same spinner from the reading step onward. All
spinners and bars share one animation clock, so the animation is not
interrupted between them. A line printed while a spinner is active appears
above it.

If the number of steps is known, a bar is shown next to the spinner. This
applies to the packages that `upgrade`, `apply` and `prune` pass to Homebrew or
the App Store, and to those that `upgrade` passes to cargo, rustup, Go, npm, uv
and the editor. The bar has 20 cells, `█` in the text color and `░` dim (`#`
and `.` without UTF-8), followed by the count, the current package and the
elapsed time. The spinner continues while a single package takes a long time,
for example during the compilation of a crate.

```text
▐ Formulae  ███████░░░░░░░░░░░░░  21/58 · upgrading c-ares · 18s
```

For each finished package, one line with its name and its new version is
printed above the bar, such as `node 26.10.0`, and for a failed one `× stats:
failed`. A cask that Homebrew rolled back after a failed upgrade, a crate that
cargo kept at its old version and a toolchain that rustup did not change are
not counted as finished. heimr requests the exact version shown in the plan
from cargo. If an App Store update is aborted, heimr repeats it once before it
counts as failed. The bar is cleared at the end.

VS Code cannot report whether an extension has a newer version, and for uv this
is not always possible. These packages are listed in a line under the table
without a version number. Afterwards, heimr compares the installed versions
with the previous ones. Each change is printed in the form `golang.go 0.50.0 to
0.52.0`, and the remaining packages are counted as "nothing newer".

The output of Homebrew, `mas`, cargo, rustup, Go, npm, uv and the editor is not
shown directly. heimr reads it and derives the bar and the result lines from
it. Each warning and error of these tools appears once, with the name of the
tool in front and in its original wording, as in the event example above. The
complete output is written to a log under `~/Library/Logs/heimr/`, which is
named after the command and the time. If a tool fails, the message contains the
path of this file. With `--verbose` the lines of the tools are also shown, dim
and indented. The warning that `mas` prints for every app outside the Spotlight
index is combined into one line with the number of apps.

The bar does not cover the password prompt of `sudo`. heimr requests
administrator rights immediately before each step that requires them, with
Touch ID if it is configured, holds them only for that step and releases them
with `sudo -k` afterwards. Homebrew is run with `SUDO_ASKPASS=/usr/bin/false`,
so that an unexpected prompt fails immediately instead of waiting without being
visible. heimr then requests the rights itself and retries the affected
packages. While a step holds the rights, heimr also sets
`HOMEBREW_SUDO_CHECKED=1`, because Homebrew otherwise resets the credentials of
sudo before its first `sudo`.

After Ctrl+C the line is cleared and heimr is terminated by the signal itself.
The shell therefore reports exit code 130, and a calling script stops. If the
calling process ignores Ctrl+C, heimr continues.

With `--verbose`, every command that heimr runs is shown as a separate step.
With `--quiet`, heimr prints only errors, warnings, every × line and a
conclusion that reports a failure, a conflict or an omitted entry, and it asks
no questions. A note about an omitted entry is printed as a warning in this
case. The lines of the tools are not shown, even with `--verbose`.

## Questions

A question has the form `~ question (default)`, and Return selects the default.
If a question has fixed answers, they are listed before the default, as in `~
Apply 1 change? y yes, n no (no)`. Almost every question with the answers yes
and no can be answered in advance with `--yes`, for example in `apply`, `undo`,
`upgrade`, `capture`, `import` and `uninstall`. For other questions, separate
flags exist: `--replace` in `apply` for the replacement of apps, `--to` in
`capture` for the target layer, `--allow-text` in `capture` and `files add` for
new lines in a file with references, and `--wait` and `--no-prompt` in
`record`.

Questions are written to stderr, and heimr therefore asks only if both stdin
and stderr are connected to a terminal. For `apply`, `capture`, `upgrade` and
other commands that first show a table, the same applies to stdout. Otherwise
the command stops with exit code 2 and shows the required flag. In `bootstrap`,
`--yes` confirms the line that is added to `~/.zprofile`. If the question
cannot be asked, `bootstrap` leaves the file unchanged, shows the flag and
continues, because the remaining steps do not depend on this line.

The same rule applies to the password requested by `fleet apply --ssh --sudo
once`. If stdin is a pipe, heimr reads the password from it, also with
`--quiet`. With `--sudo each`, the password is requested on each Mac, and the
command stops if `--quiet` is given.

`remote allow`, `remote setup`, `remote direct on` and `fleet add` are
exceptions. Enabling remote control and adding a key to
`~/.ssh/authorized_keys` require the confirmation of a user, and these commands
therefore have no `--yes`. Without a terminal they stop with exit code 2 and
change nothing. `remote allow` requires `--mode` and `--key` on the command
line and asks only for the confirmation. In `fleet add` and `remote setup`,
`--key` and `--mode` answer the questions about the key and the mode, and
`--web` answers the question about the web address of the Git host. `fleet add`
also accepts `--ssh` for the SSH address, and `remote setup` accepts
`--domains` for the preference domains that requests may write. `remote off`
and `remote direct off` ask no question.

`agent install` has no flag for the question whether reports may be sent to the
`notify` address in `heimr.toml`, because this address has to be confirmed by a
user on that Mac. Without a terminal, heimr installs the agent, sends no
messages, reports this and ends with exit code 0.

The request for administrator rights is displayed by macOS. Its Touch ID dialog
always names sudo, because macOS accepts no reason from the requesting program.
heimr therefore prints the reason immediately before the dialog, as in `~
updating Keynote from the App Store needs administrator rights; macOS asks for
Touch ID or the password`. The reason is also shown in the window title while
the dialog is open. If the line could not be printed to a terminal, the
password prompt of sudo contains the reason instead. If Touch ID is not
configured for sudo, the line ends with `macOS asks for the password`.

In a terminal, heimr sets the title of the window and the tab to `heimr` and
the command, for example `heimr upgrade`. When heimr ends, also after Ctrl+C,
it clears this title and requests the previous one from the terminal, which not
every terminal supports. In a pipe, no title is set.

## Selection lists

In a terminal, `capture` shows a list before it writes if there is more than
one entry. `apply`, `undo` and `upgrade` show the same list if their question
is answered with `p`. Initially, every planned entry is selected. The list of
`apply` also contains the entries that `apply` omits without this list, which
are new in the repo, in conflict or changed on this Mac. None of these is
selected initially. If there are no other entries, `apply` asks whether to
select from them. The active line starts with `>` and is bold, without a
background. A selected entry is marked `on`, and any other entry is marked with
a dim `off`. The line with the keys below the list is

```text
↑↓ move · space on/off · ctrl-a all · ↵ confirm · esc cancel
```

With nine or more entries, typed text filters the list, and Ctrl+A then selects
or deselects the entries shown. Return confirms all selected entries, including
those hidden by the filter. Their number is given in the first line, which also
states whether the filter hides selected entries. In this case, the first
Return clears the filter and shows the whole list, and the second one confirms
the selection. Keys pressed before the list appears are discarded. The list is
written to stderr and is never wider than the terminal, also with wide
characters. After the selection one line with the answer remains, such as `~
Capture which? 3 of 5`. Esc, Ctrl+C and a terminating signal restore the
previous state of the terminal. No list appears if the command line names a
single entry or contains `--yes`. `--to` answers the question about the target
layer, which `capture` asks after the selection.

`fleet add`, `fleet key` and `remote setup` use the same list for a single
selection, such as the key that signs requests or the mode that limits the
requests of other Macs. In this form, `on` and `off` are not shown. Return
confirms the active line even if a filter is active. The line with the keys is

```text
↑↓ move · ↵ choose · esc cancel
```

## Errors

Every error is written to stderr in the same form. The first line describes the
error, after `×` and in red and bold. The cause follows, indented by two
columns. After a blank line, the command that resolves the problem is shown in
the normal text color, indented by four columns so that it can be recognized
and copied. Suggested commands contain the same `--project`, `--repo`,
`--machine` and `--state` with which the command was started.

```text
× Nothing applied
  heimr asks before writing and there is no terminal to ask; --yes applies
  these 2 changes

    heimr apply --yes
```

## Help pages

Every page starts with a short description, which is one sentence for a
subcommand. USAGE, ARGUMENTS, OPTIONS, COMMANDS, EXAMPLES and SEE ALSO follow
in this order, and empty sections are omitted. Section titles are dim, defaults
appear in parentheses, required arguments are bold and no line is wider than 80
columns. Every page has at least two examples that run as they are, and the
subcommands of a group may share one list of them. `--help` goes to stdout with
code 0; `--version` prints the number and nothing else.

## Decisions

### Exit code 2 for something to do

[Reading the output](output.md#exit-codes) lists all codes. `plan`, `fleet
plan` and `docs --check` exit with 2 when there is something to apply or
rewrite, conflicts and new entries included. `apply` does the same when it
applies nothing and such entries are pending. A script can thus distinguish a
Mac with entries to apply or to decide from one on which nothing remains to be
applied. Incorrect usage also results in exit code 2, and the error is printed
on stderr.

### `--json` for `status`, `plan`, the lists and three fleet commands

The first two are read by scripts, by the agent and by `fleet`. `login-items`
supports it because its list is not contained in any file of the repository,
and the same applies to `services list` and `default-app list`. `machine list`
and `profile list` support it so that a script can iterate over the Macs
without reading `heimr.toml`. `fleet status`, `fleet plan` and `fleet doctor`
support it for monitoring. These three print the same fields, and a field that
does not apply is `null`. All other commands are intended for interactive use.

### No `--dry-run`

`plan` is the dry run of `apply`, `prune` shows a preview unless `--yes` is
given, and `capture` shows its table before it writes. Commands that edit
`heimr.toml` change only the repository, where `git diff` shows the result and
`git checkout` reverts it. `heimr uninstall` is an exception, since no other
command shows what it would remove, and most of this cannot be restored with
Git.

### Names

The most frequently used commands are named after the steps of the
synchronization: `status`, `diff`, `plan`, `apply`, `capture`, `sync`,
`commit`. Commands that manage an object name it first and the verb second, as
in `dock add` or `hook install`. Such groups list their subcommands in a
COMMANDS section after OPTIONS.

### Next steps after setting up

`init`, `bootstrap` and `fleet add` list the next steps on stdout under a dim
NEXT STEPS heading, in the form of a help page. `machine rename` does the same,
because the rest of a rename may happen on other Macs. Every other command
gives at most two hints.

### Lists and log lines

In a list with multiple selection, each line contains `on` or `off` after the
mark of the active line. A log line contains the sentence that is shown in a
terminal, preceded by the time and the level.

### Short flags

Short forms exist for five flags: `-q`, `-v`, `-y`, `-a` (for `status --all`
only) and `-m`. The argument parser adds `-h` and `-V`.
