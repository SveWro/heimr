# Contributing to heimr

I maintain heimr on my own and read every pull request myself. A fix can go
straight to a pull request. For anything bigger, like a new command or a new
key in `heimr.toml`, please open an issue first, so we can agree on the idea
before you spend time on the code.

heimr only runs on macOS, and it has to work on Macs and repositories I have
never seen. A change that only helps one particular setup won't be
merged.

Contributions are accepted under the license of heimr itself, GPL-3.0-only.

## Before you push

CI checks the same on every pull request and also runs `cargo package --locked`,
so run these three first:

```bash
cargo fmt
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

If you added or updated a dependency, regenerate `THIRD-PARTY-NOTICES` and
commit it with your change:

```bash
HEIMR_WRITE_NOTICES=1 cargo test --test third_party
```

## Code

Read the code next to your change and write it the same way. Some rules here
are stricter than in most Rust projects:

- There are no comments in the source, doc comments included. If a block
  needs explaining, move it into a function whose name explains it.
- `clippy.toml` limits a function to 60 lines, five parameters and one
  `bool`. When you need a second flag, use an enum or a small options struct.
- `unwrap` and `expect` belong in tests. Elsewhere they are only allowed
  where the line before rules out the failure.
- External programs run through the `System` trait, with the arguments as a
  list. Never put data into a shell command string.
- All output goes through `src/ui.rs` and follows
  [docs/output-design.md](docs/output-design.md). Output from Homebrew, `mas`,
  cargo or Git goes to the log, and heimr prints its own lines about it.
- An error the user will see is a `ui::Failure`. It says what went wrong and
  why, and names the command that helps if there is one.
- `unsafe` is only for `libc` calls that have no safe wrapper, in a block as
  small as possible.

A new key in `heimr.toml` needs a check in `heimr check`, a row in
[docs/config.md](docs/config.md) and an example in `examples/heimr.toml`.
New commands and flags need help text with examples that actually run. Write
[docs/commands.md](docs/commands.md) again afterwards:

```bash
HEIMR_WRITE_COMMANDS=1 cargo test --test command_reference
```

## Safety

heimr changes real Macs, so a pull request has to keep a few things true.

In a terminal, heimr shows what it is about to change before it changes
anything, and it only removes things on an explicit command. It asks questions only in a
terminal. Without one it asks nothing, exits with code 2 and names the flag
that answers the question. The background agent and requests from other
Macs never do more than a run in a terminal would, and neither of them uses
`sudo`. In a terminal, heimr asks for administrator rights right before the
step that needs them and says what for.

Paths from the repository stay inside the repository, paths on the Mac stay
inside the home folder, and symbolic links don't lead out of either. Text
that comes from another tool or from the repository goes through
`ui::sanitize` before it is shown. heimr doesn't open ports or send
telemetry.

## Tests

Every change in behavior needs a test. For a bug fix, write the test first
and make sure it fails without the fix. When you add a new check, break the
code on purpose once, watch the test fail and put the code back. Mention in
the pull request which line you broke.

Tests run against `FakeSystem` and never touch the real Mac. The few that need
real tools live in `*_live.rs` files. They work in a temporary folder with
`HEIMR_HOME`, `--repo` and `--state`, and put stand-ins for `ssh`,
`launchctl`, `open` and `pbcopy` first in the `PATH`. `tests/setup_live.rs`
shows how.

A test's name describes the behavior it checks, for example
`a_linked_name_is_a_terminal_link_only_in_a_colored_terminal`. Use made-up
names for machines and hosts, such as `Air`, `Mini` or `git.example`. Tests
go into the folder for their topic under `tests/`, and shared helpers live in
`tests/support/mod.rs`.

## Writing

Messages, help text and documentation are in plain American English. Say
what happened and what the user can do next, in the tone of the messages
that are already there. Please leave out emoji, exclamation marks and
marketing words. The README stays short, and longer explanations go into
`docs/`.

## Commits and pull requests

Keep each pull request to one topic, and send a refactor separately from a
change in behavior. A commit message is one line in the imperative, like
"Link search results to their pages", without a prefix such as `feat:`.

If users will notice the change, add a line under `[Unreleased]` in
`CHANGELOG.md`, and update the docs and help text in the same pull request.
Please don't change the version number; I do that when I make a release.

## Dependencies

Explain in the pull request why a new crate is needed, and prefer the
standard library or a crate heimr already uses when either can do the job.
Every crate that ends up in the binary has to be available under the MIT
license, which `tests/third_party.rs` checks. `Cargo.lock` is committed, so
use `--locked` with cargo.
