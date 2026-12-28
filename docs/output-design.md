# Output rules

These rules apply to every message in heimr's code. If you only want to know how
to read what heimr prints, see [Reading the output](output.md).

`src/ui.rs` writes all of heimr's output except the help pages, the version
number and JSON. `src/help.rs` renders the help pages, `src/main.rs` prints
them together with the version number, and JSON goes straight to stdout.

## Color

heimr writes no hex values and no 256-color indices. It names colors from
the 16 base colors by number, and the color scheme of the terminal decides
what they look like.

| Role | Color | SGR | Without color |
|---|---|---|---|
| The repository | blue | 34 | the word `repo` |
| This Mac | yellow | 33 | the word `mac` |
| Conflict, unreadable, error | red, bold | 1;31 | the word, `×` for an error |
| Success | green | 32 | `✓` in the conclusion |
| Warning | bold | 1 | the prefix `warning:` |
| Hint | dim | 2 | parentheses |
| Conclusion | bold | 1 | a line of its own after a blank line |

Table headers and the descriptions next to commands are dim as well. heimr
sets no background color and uses neither italics nor underline. Blue and
yellow are reserved for the words `repo` and `mac`, which name where a value
comes from in the detail of `status` and at the start of a line in `diff`. A
conflict belongs to neither side, so it is shown in red and bold, like a
conflict in `git status`.

`NO_COLOR`, `--no-color`, a missing terminal and `TERM=dumb` each switch
color off. Otherwise the 16 colors are on. `--color always` switches them
back on, even in a pipe; `--color never` is the same as `--no-color`. When both
flags are given, the last one wins. Without color the output is the same text
without the escape codes. With `TERM=dumb`, heimr also draws no waiting line or
progress bar and sets no window title.

## Symbols

| Symbol | Where | ASCII |
|---|---|---|
| ✓ | the conclusion after success | `[ok]` |
| × | the first line of an error, a package or Mac that failed | `[x]` |
| ~ | a question | `~` |

Every other line says what it means in words. The status column reads
`apply`, `capture`, `conflict`, `new`, `unmanaged` or `unreadable`, and
`in sync` with `--all` or a search term. A warning starts with `warning:`, a
finished package leaves its name and version, and a Mac in a `fleet` list
carries `applied` or `this Mac` after its name. heimr falls back to ASCII
when the locale is not UTF-8, for example with `LANG=C`. The first of
`LC_ALL`, `LC_CTYPE` and `LANG` that has a value decides.

## Lines and tables

In a terminal, notes, warnings, errors, hints and the conclusion wrap at 80
columns. A command in backticks is never split, and a list breaks only between
its items. Continuation lines line up with the text of the first line: two
columns in for most lines, nine after `warning:`. A line that explains the one
above it is indented by two columns, at most two levels deep.

Each column is as wide as its longest value. A table does not stretch to the
width of the window. Headers are uppercase and dim, columns are separated by two
spaces, numbers are right-aligned and an empty cell shows a long dash (`-` in
ASCII). One free-text column per table, such as the detail in `status`, the
change in `plan` or the URL in `cask list`, is shortened with `…` so that a
terminal line stays within the hard limit of 100 columns, and `--wide` shows
everything. `heimr record` shortens the new value first and then the old one.
`heimr search` has more to show and shortens the notes, the description, the
version and the publisher, in that order and only as far as needed; long names
can still push a line past the limit. `undo --list` and `login-items` shorten
more than one column too. No table has a frame, a colored row or a column of
symbols.

In a terminal with color, the names in `heimr search` are links. A formula
or cask from Homebrew itself opens its page on formulae.brew.sh, and an App
Store app its page on apps.apple.com. Packages from other taps have no fixed
page and stay plain text. When a column had to be shortened, a hint names the
same search with `--wide`.

```text
AREA      ENTRY                                  STATUS    DETAIL
defaults  NSGlobalDomain AppleShowAllExtensions  capture   mac true, repo false
defaults  com.apple.dock tilesize                conflict  repo 48.0, mac 33.0
defaults  com.apple.finder FXPreferredViewStyle  apply     repo "clmv", mac "Nlsv"

1 of 4 entries in sync; 1 to apply, 1 to capture, 1 in conflict.
  ("heimr apply" takes the repo's side where the repo changed)
  ("heimr capture" takes this Mac's side where the Mac changed)
```

In a pipe heimr prints whole lines without wrapping, shortening, color or
control characters, so `heimr status | grep cask` and `awk` work.

The conclusion answers the question the command was started for. It stands
alone after a blank line, and only hints follow it. Apart from the first line
of an error, it is the only bold line a command leaves on screen. A conclusion
starts with `✓` when everything went well and with `×` when something failed,
and with no symbol when there is something left to do.

`plan` and `apply` name the entries they leave out below the table, after a
blank line, with the reason and the area on an indented line. In front of its
question `apply` gives no hint for them, because `p` offers them as well:

```text
AREA      ENTRY                CHANGE
packages  Homebrew app iterm2  install from Homebrew

1 more entry differs and is left out; p offers it too
  new in the repo  packages: formula gh

~ Apply 1 change? y yes, p pick, n no (no)
```

## Diff

`diff` compares the repo's value of an entry with the Mac's value, so no line
in it is old or removed. In place of the minus and plus of a unified diff, a
line that differs starts with the word for its side. The text keeps the
normal color; only the word is blue or yellow.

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

A list such as the Dock shows each position once. Where both sides hold the
same item it appears without a word, and where they differ the repo's item and
the Mac's item follow each other.

## Streams and hints

stdout carries the result: tables, notes and the conclusion. stderr carries
progress, warnings, errors, questions and hints, so `heimr status > now.txt`
writes nothing but the result into the file.

A hint names a command that helps with what is pending right now and says
what that command does. It follows the conclusion, indented by two columns,
dim and in parentheses, with the command in quotes so that it can be copied:

```text
  ("heimr apply" takes the repo's side where the repo changed)
```

heimr gives at most two hints per run. A command with more than two to offer
shows the two most useful. When heimr asks a question, the hints come before
it, so they stay on screen while heimr waits for the answer. `advice = false`
in the `[settings]` section of `heimr.toml` switches hints off for every Mac,
and `--quiet` leaves them out as well.

Without a terminal, progress and warnings on stderr become one event per line:

```text
2026-09-26T10:14:03Z WARN  Homebrew: Not upgrading orion, the latest version is already installed
2026-09-26T10:14:41Z WARN  apps Foo: "~/prefs" is not a preference domain, skipped
```

## Progress

A spinner `▘ ▀ ▝ ▐ ▗ ▄ ▖ ▌` turns every 80 ms while heimr waits, for example
while it reads the Mac, on `defaults export` or on `brew`. It appears after
200 ms, adds the elapsed seconds at 2 s and what is running at 10 s, and its
line is cleared when the step ends. Without UTF-8 the spinner is `| / - \`,
and without a terminal there is none.

When one step follows the next, the spinner keeps turning and only its text
changes. `upgrade` keeps a single spinner turning while Homebrew fetches the
current versions and while heimr reads what is installed and asks the App
Store, crates.io, npm, Go, uv, the heimr repository and rustup for newer
versions. `status --outdated` shows the same spinner from the reading step
onward. All spinners and bars share one animation clock, so the next one picks
up where the last one stopped. A line heimr prints while a spinner runs appears
above it, and the spinner continues below.

When the number of steps is known, a bar joins the spinner. That holds for
the packages `upgrade`, `apply` and `prune` hand to Homebrew or the App Store,
and for what `upgrade` hands to cargo, rustup, Go, npm, uv and the editor. The bar
has 20 cells, `█` in the text color and `░` dim (`#` and `.` without
UTF-8), followed by the count, the current package and the elapsed time. The
spinner in front keeps turning while a single package takes a long time, such
as a crate that compiles for minutes.

```text
▐ Formulae  ███████░░░░░░░░░░░░░  21/58 · upgrading c-ares · 18s
```

Each finished package leaves one line above the bar with its name and the
version it reached, such as `node 26.10.0`, and a failed one leaves
`× stats: failed`. A cask that Homebrew rolled back after a failed upgrade, a
crate that cargo kept at its old version and a toolchain that rustup did not
change never count as finished. heimr asks cargo for the exact version the
plan shows, and an App Store update that aborts gets one retry before heimr
counts it as failed. The bar is cleared at the end.

VS Code can't say whether an extension has a newer version, and uv can't always.
heimr names those packages in a line under the table and doesn't guess a number.
Afterwards it compares what is installed with what was there before, prints
`golang.go 0.50.0 to 0.52.0` for each change and counts the rest as "nothing
newer".

Homebrew, `mas`, cargo, rustup, Go, npm, uv and the editor never write into heimr's output directly.
heimr reads their lines and turns them into the bar and the result lines. Each
of their warnings and errors appears once, after the tool's name and in the
tool's own wording, as in the event example above. Every line they printed
goes to a log under `~/Library/Logs/heimr/`, named after the command and the
time, and a failure names that file. With `--verbose` their lines appear dim
and indented as they come. A warning that `mas` gives for every app it finds
outside the Spotlight index becomes one line with the count.

The bar never hides a `sudo` password prompt. heimr asks for administrator
rights just before each step that needs them, with Touch ID where it is set
up, holds them only for that step and gives them up with `sudo -k` afterwards.
Homebrew gets `SUDO_ASKPASS=/usr/bin/false`, and an unexpected prompt fails at
once and does not wait unseen; heimr then asks for the rights itself and
retries the affected packages. While a step holds the rights, heimr also sets
`HOMEBREW_SUDO_CHECKED=1`, because Homebrew otherwise resets sudo's
credentials before its first `sudo`.

Ctrl+C clears the line and ends heimr through the interrupt itself, so the
shell reports 130 and a calling script stops. A caller that ignores Ctrl+C
keeps heimr running.

`--verbose` shows every command heimr runs as a step of its own. With
`--quiet` heimr shows only errors, warnings, every × line and a conclusion
that names a failure, a conflict or something left out, and it asks nothing. A
note about something left out becomes a warning then. The lines of the tools
stay hidden, even with `--verbose`.

## Questions

A question reads `~ question (default)` and is answered with Return. A question
with fixed answers names them before the default, as in
`~ Apply 1 change? y yes, n no (no)`. Almost every question that waits for a yes
or no takes `--yes`, for example in `apply`, `undo`, `upgrade`, `capture`,
`import` and `uninstall`. `apply` also takes `--replace` for replacing apps,
`capture` takes `--to` for the target layer, `capture` and `files add` take
`--allow-text` for new lines in a file with references, and `record` takes
`--wait` and `--no-prompt`. Questions go to stderr, so heimr asks only when
stdin and stderr are a terminal. `apply`, `capture`, `upgrade` and other
commands that show a table first need stdout to be one as well. Otherwise it
stops with exit code 2 and names the flag. `bootstrap` takes `--yes` for the
line it adds to `~/.zprofile`; when it cannot ask, it leaves the file alone,
names the flag and carries on, because the rest of the run does not depend on
that line.

`fleet apply --ssh --sudo once` asks for a password, so the same rule holds for
it. When stdin is a pipe, heimr takes the password from there, with `--quiet` as
well. `--sudo each` leaves the question to each Mac and stops with `--quiet`.

`remote allow`, `remote setup`, `remote direct on` and `fleet add` are the
exception. Switching remote control on is left to a person, and so is letting a
key into `~/.ssh/authorized_keys`. These commands have no `--yes`. Without a terminal they stop with exit code 2 and change nothing.
`remote allow` needs `--mode` and `--key` on the command line and asks only
whether to switch on. In `fleet add` and `remote setup`, `--key` and `--mode`
answer the questions about the key and the mode, and `--web` answers the one
about the web address of the Git host. `fleet add` also takes `--ssh` for the
SSH address, and `remote setup` takes `--domains` for the preference domains
that requests may write. `remote off` and `remote direct off` need no question.

`agent install` has no flag for its question whether reports may go to the
`notify` address in `heimr.toml`, because a person on that Mac has to agree to
the address. Without a terminal it installs the agent, sends no messages, says
so and ends with exit code 0.

A question for administrator rights comes from macOS, and its Touch ID dialog
always names sudo, because macOS takes no reason from the program that asks.
heimr writes the reason right before it, as in `~ heimr: updating Keynote from
the App Store needs administrator rights; macOS asks for Touch ID or your
password`, shows the reason in the window title while the dialog is open and
hands it to sudo for its own password line in the terminal. When Touch ID is
not set up for sudo, the line ends in `macOS asks for your password`.

In a terminal heimr sets the window and tab title to `heimr` and the command,
for example `heimr upgrade`. When it ends, even after Ctrl+C, it clears its
title and asks the terminal for the previous one back. In a pipe it sets no
title.

## Lists to pick from

In a terminal, `capture` with more than one entry shows a list before it
writes, and `apply`, `undo` and `upgrade` offer the same list when their
question is answered with `p`. Every planned entry starts out chosen. The list
of `apply` also holds the entries a plain `apply` leaves out (new in the repo, in
conflict or changed on this Mac), and none of them is chosen at first. When
those are all there is, `apply` asks whether to pick from them. The active
line starts with `>` and is bold, without a background. A chosen entry shows
`on` and one left out a dim `off`, and the key line underneath reads

```text
↑↓ move · space on/off · ctrl-a all · ↵ confirm · esc cancel
```

With nine or more entries, typing filters the list, and Ctrl+A then turns the
shown entries on or off. Return takes every chosen entry, shown or not; the
count in the first line says how many, and while a filter hides chosen
entries it says that too. In that case the first Return clears the filter and
shows the whole list, and only the second one confirms the choice. Keys
pressed before the list appears are dropped. The list draws on stderr, is
never wider than the terminal, wide characters included, and leaves one line
behind with the answer, such as `~ Capture which? 3 of 5`. Esc, Ctrl+C and a
terminating signal put the terminal back the way it was. When the command
line names a single entry or gives `--yes`, no list appears. `--to` answers
the question about the target layer, which `capture` asks once the entries
are chosen.

`fleet add`, `fleet key` and `remote setup` use the same list for a single
choice, such as the key that signs requests or the mode that sets what other
Macs may ask for. It shows no `on` or `off`. Return takes the active line even
while a filter is on, and the key line reads

```text
↑↓ move · ↵ choose · esc cancel
```

## Errors

Every error goes to stderr in the same form. What happened comes first, after
`×` and in red and bold, then why it happened, indented by two columns. The
command that helps follows after a blank line, indented by four columns and in
the normal text color; the indent marks it for copying. Suggested commands
keep the `--project`, `--repo`, `--machine` and `--state` the command was
started with.

```text
× Nothing applied
  heimr asks before writing and there is no terminal to ask; --yes applies
  these 2 changes

    heimr apply --yes
```

## Help pages

Every page starts with a short description, which is one sentence for a
subcommand. USAGE, ARGUMENTS, OPTIONS, COMMANDS, EXAMPLES and SEE ALSO follow
in that order, and a section that would be empty is left out. Section titles
are dim, defaults appear in parentheses, required arguments are bold and no
line is wider than 80 columns. Every page has at least two examples that run
as they are, and the subcommands of a group may share one list of them.
`--help` goes to stdout with code 0; `--version` prints the number and
nothing else.

## Decisions

### Exit code 2 for something to do

[Reading the output](output.md#exit-codes) lists all codes. `plan`,
`fleet plan` and `docs --check` exit with 2 when there is something to apply or
rewrite, conflicts and new entries included. `apply` does the same when it
applies nothing while such entries wait. A script can then tell a Mac with
unresolved entries from one that is set up. Wrong usage also exits with 2 and
prints the error form on stderr.

### `--json` for `status`, `plan`, the lists and three fleet commands

Scripts, the agent and `fleet` read the first two. `login-items` has it because
its list is data that no file in the repository holds, and `services list` and
`default-app list` for the same reason. `machine list` and `profile list` have
it so that a script can go through the Macs without reading `heimr.toml` itself.
`fleet status`, `fleet plan` and `fleet doctor` have it for monitoring. These
three print the same fields, and one that doesn't apply is `null`. The other
commands print for people.

### No `--dry-run`

`plan` is the dry run of `apply`, `prune` previews unless it gets `--yes`, and
`capture` shows its table before it writes. Commands that edit `heimr.toml`
change only the repository, where `git diff` shows the result and `git checkout`
undoes it. `heimr uninstall` is the exception: no other command shows what it
would take away, and most of that can't be brought back with Git.

### Names

The everyday commands are the verbs of the sync itself: `status`, `diff`,
`plan`, `apply`, `capture`, `sync`, `commit`. Commands that manage an object name
it first and the verb second, as in `dock add` or `hook install`. Such groups
list their subcommands in a COMMANDS section after OPTIONS.

### Next steps after setting up

`init`, `bootstrap` and `fleet add` list the next steps on stdout under a dim
NEXT STEPS heading, in the form of a help page. `machine rename` does the same,
because the rest of a rename may happen on other Macs. Every other command gives
at most two hints.

### Lists and log lines

In a list with several choices, each line says `on` or `off` after the mark of
the active line. A log line carries the sentence a terminal would show, with the
time and the level in front.

### Short flags

Short forms exist for five flags: `-q`, `-v`, `-y`, `-a` (for `status --all`
only) and `-m`. The argument parser adds `-h` and `-V`.
