# Changelog

Every release of heimr is listed here, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and heimr uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.2] - 2026-12-26

### Added

- Install heimr from crates.io with `cargo install --locked heimr`

### Fixed

- Fix a false error after changing the desktop picture
- Wait for a running agent instead of failing after a second
- Let `heimr doctor` check a Mac that has no repository yet
- End `heimr agent run` in a terminal with a readable summary
- Name a command that works when `heimr set` meets a list or table
- Remove a useless `heimr capture` hint for Touch ID
- Stop `heimr fleet add` from offering heimr to Linux servers
- Keep an edit to a dotfile out of the copy of another Mac when `heimr sync`
  combines commits
- Let `heimr remote off` reach the agent after the repository folder was moved
  or renamed
- Leave out casks from a tap nobody has trusted on this Mac in `heimr apply` and
  `heimr upgrade`
- Refuse `heimr files add` and `heimr files remove` when `files.dir` is not a
  folder inside the repository
- Let `heimr remote off` work in a folder whose `heimr.toml` doesn't load, and
  name another repository whose permission stays
- Let `heimr bootstrap` prepare an Intel Mac that Homebrew's installer refuses
- Accept a missing Homebrew in `heimr doctor` when packages are switched off
- Let `heimr fleet add` ask for the password when the SSH agent holds too many
  keys
- Leave `heimr fleet apply` out of the next steps after `heimr fleet add` in mode
  `read`
- Quote names of Macs with spaces in messages about `heimr.toml`
- Report a change that failed on another Mac as failed in `heimr fleet apply`
- Say that macOS may be asking for permission while a Homebrew run waits
- Commit the deletion of the last dotfile when its folder is gone
- Name folders Homebrew cannot write to in `heimr doctor`
- Keep the agent and `heimr remote setup` from running Git hooks and from
  stashing open edits
- Leave open edits alone in `heimr sync` when Git is set to stash them
- Take no commit in which `heimr.toml` is a symbolic link, and read none that
  leads out of the repository
- Leave the contents of a `heimr.toml` that does not load out of reports and
  notifications
- Report a conflict in `heimr sync` when one Mac removes a dictionary and another
  changes it
- Refuse `heimr capture files --to` when it would replace or remove a copy that
  is not in the last commit
- Keep a copy that is not in the last commit in `heimr files add`
- Ask again for a Mac in `heimr fleet add` when the one answer for several Macs
  would give an earlier key more rights there
- Update serde_json

## [0.3.1] - 2026-12-18

### Fixed

- Fix newly installed apps missing from the Dock until a second `heimr apply`

## [0.3.0] - 2026-12-18

heimr 0.3.0 is the first public release.
