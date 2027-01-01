# Contributing to heimr

I maintain heimr alone and read every pull request myself. A correction can be
submitted as a pull request directly. Larger changes, such as a new command or
a new key in `heimr.toml`, should be discussed in an issue first, so that the
design is agreed upon before the code is written.

heimr runs only on macOS and has to work on Macs and repositories that I do
not know. A change that is useful for only one particular setup is therefore
not merged.

Contributions are accepted under the license of heimr itself, GPL-3.0-only.

## Before the push

The following commands should be run before a pull request is opened. CI runs
the same checks on every pull request, and additionally `cargo package
--locked`. The following commands should be run before a pull request is
opened:

```bash
cargo fmt
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

If a dependency was added or updated, `THIRD-PARTY-NOTICES` has to be
regenerated and committed together with the change:

```bash
HEIMR_WRITE_NOTICES=1 cargo test --test third_party
```

## Code

New code should follow the style of the surrounding code. Some of the rules
are stricter than in most Rust projects:

- The source contains no comments, including doc comments. A block that
  requires an explanation is moved into a function with a descriptive name.
- `clippy.toml` limits a function to 60 lines, five parameters and one `bool`.
  If a second flag is required, an enum or a small options struct is used.
- `unwrap` and `expect` are restricted to tests. Elsewhere they are allowed
  only if the preceding line excludes the failure.
- External programs are run through the `System` trait, with the arguments as
  a list. Data must never be inserted into a shell command string.
- All output is written by `src/ui.rs` and follows
  [docs/output-design.md](docs/output-design.md). The output of Homebrew,
  `mas`, cargo or Git is written to the log, and heimr prints separate lines
  about it.
- An error that is shown to the user is a `ui::Failure`. It states what failed
  and why, and the command that resolves the problem, if there is one.
- `unsafe` is used only for `libc` calls without a safe wrapper, in a block
  that is as small as possible.

A new key in `heimr.toml` requires a check in `heimr check`, a row in
[docs/config.md](docs/config.md) and an example in `examples/heimr.toml`. New
commands and options require a help text with examples that can be run.
Afterwards [docs/commands.md](docs/commands.md) has to be regenerated:

```bash
HEIMR_WRITE_COMMANDS=1 cargo test --test command_reference
```

## Safety

Since heimr changes the configuration of Macs that are in use, every pull
request has to preserve the following properties.

In a terminal, heimr shows the intended changes before they are made, and
removes something only on an explicit command. Questions are asked only in a
terminal. Without one, heimr exits with code 2 and shows the option that
answers the question. The background agent and requests from other Macs never
have more rights than a run in a terminal, and neither of them uses `sudo`. In
a terminal, administrator rights are requested immediately before the step
that requires them, together with the purpose.

Paths from the repository remain inside the repository, paths on the Mac
remain inside the home folder, and symbolic links that lead out of either are
not followed. Text from another tool or from the repository is passed through
`ui::sanitize` before it is shown. heimr opens no ports and sends no
telemetry.

## Tests

Every change in behavior requires a test. For a correction, the test is written
first and has to fail without the correction. For a new check, the code is
broken intentionally once to verify that the test fails, and is then restored.
The pull request should state which line was broken for this purpose.

Tests use `FakeSystem` and never access the real Mac. The few tests that
require real tools are located in `*_live.rs` files. They work in a temporary
folder with `HEIMR_HOME`, `--repo` and `--state`, and place substitutes for
`ssh`, `launchctl`, `open` and `pbcopy` first in the `PATH`. An example is
`tests/setup_live.rs`.

The name of a test describes the behavior that is checked, for example
`a_linked_name_is_a_terminal_link_only_in_a_colored_terminal`. Machines and
hosts have fictitious names, such as `Air`, `Mini` or `git.example`. Tests are
placed in the folder for their topic under `tests/`, and shared helpers are
located in `tests/support/mod.rs`.

## Writing

Messages, help texts and documentation are written in plain American English. A
message states what happened and which action is possible next, in the style of
the existing messages. The documentation does not address the reader directly
and gives the reason for a restriction where it is not evident. The README is
kept short, and longer explanations are placed in `docs/`.

## Commits and pull requests

Each pull request should be limited to one topic, and a refactoring should be
separated from a change in behavior. A commit message is one line in the
imperative, such as "Link search results to their pages", without a prefix
such as `feat:`.

If a change is visible to users, a line is added under `[Unreleased]` in
`CHANGELOG.md`, and the documentation and the help text are updated in the
same pull request. The version number should not be changed, since I set it
for each release.

## Dependencies

The pull request should state why a new crate is required. The standard
library or a crate that heimr already uses is preferred if it is sufficient.
Every crate in the binary has to be available under the MIT license, which is
checked by `tests/third_party.rs`. Since `Cargo.lock` is committed, cargo
should be used with `--locked`.
