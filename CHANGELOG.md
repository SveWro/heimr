# Changelog

Every release of heimr is listed here, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and heimr uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.4.1] - 2027-01-01

### Changed

- Reword the documentation, the help texts and the messages

## [0.4.0] - 2026-12-28

Work on this version started before 0.3.2 was released, and both were developed
side by side for a while. That is why there are so many changes this time.

### Added

- Add `heimr undo` to take back the last `heimr apply`
- Add `heimr import` for the packages and services of a Brewfile
- Add `heimr uninstall`
- Add `heimr services` and `[services]`
- Add `heimr default-app` and `[default_apps]`
- Add `[system]` for names, firewall, login shell, time zone and battery
- Add `heimr login-items`
- Add `heimr machine` and `heimr profile`
- Add `heimr projects` and `--project` for several repositories
- Add a base of settings that several projects share
- Add `control = true` for a Mac that only controls others
- Add `heimr fleet rollout`, `undo`, `remove` and `report`
- Add `--direct` and `heimr remote direct` for quick answers over SSH
- Add `--profile` and names of Macs without an option to the fleet commands
- Add `--json` to `heimr fleet status`, `plan` and `doctor`
- Add `heimr fleet status --all-projects`
- Add references to 1Password and the keychain in dotfiles
- Add `heimr files refresh`
- Add whole folders, `--follow` and `--delete` to `heimr files`
- Accept login files with a variable such as `${NPM_TOKEN}` as password
- Update npm, uv, Go and VS Code packages with `heimr upgrade`
- Take a source such as `npm` as a name in `heimr upgrade`
- Name the packages that `heimr upgrade` leaves as they are
- Remove Cargo crates and taps with `heimr prune <name>`
- Add `heimr ignore` and `heimr unignore`
- Add `heimr dock move`
- Add `heimr sudo on` and `heimr sudo off`
- Add `heimr headless off --forget`
- Set values of more areas with `heimr set`
- Add `heimr set --app` and `--type`
- Add `heimr reset --host`
- Add `heimr agent signers`
- Add `heimr release trust --list` and `--remove`
- Add `heimr remote off --forget-keys` and `--without-report`
- Add `heimr sync --no-status`

### Changed

- Stop `check`, `commit`, `apply` and the agent at any token in `heimr.toml`
- Return exit code 2 for wrong values and names
- Return exit code 1 when something was not read or a Mac not reached
- Refuse a `heimr.toml` larger than 2 MiB
- Refuse `--ssh` for a Mac that follows another repository
- Write `requires` when a value needs a newer heimr
- Leave private keys and tokens out of `heimr capture` and `heimr record`
- Stop the service of a formula before `heimr prune` removes it
- Keep the formula of your login shell in `heimr prune`
- Replace a symbolic link when `heimr apply` is given the file by name
- Set `auto_login` only at the screen of the Mac
- Offer the current mode when `heimr fleet add` sets up a Mac again
- Ask before an earlier key loses rights
- Reset the interval too in `heimr agent install --reset`
- Word many messages more clearly

### Fixed

- Keep files and settings that changed while heimr waited for an answer
- Delete missing keys of `[defaults_whole]` files
- Report settings that still differ after an apply
- Write very long values, and go on when one value cannot be written
- Leave settings kept per computer alone when they can't be read
- Write values under `[apps]` again after the app has quit
- Refuse a property list that is nested too deep
- Keep the menu shortcut `~/` as it is
- Leave times stored as numbers out of `heimr record`
- Find names with umlauts, accents and unusual characters
- Keep Finder tags, access lists and private modes of files
- Keep a hard-linked dotfile when the disk is full
- Apply a file whose mode and content changed together
- Keep the only copy of a file in `heimr files add` and `remove`
- Name a file and a folder of the same name in `heimr check`
- Fix the Dock with different numbers of web links
- Add no app to the Dock twice
- Skip menu extras this Mac does not have
- Capture deleted and changed Terminal profiles together
- Keep comments and line endings of `heimr.toml`
- Never save a `heimr.toml` that does not load
- Read a `heimr.toml` that is a link inside the repository
- Apply a value that another Mac set back
- Keep a value and a reset of the same key apart in `heimr capture`
- Commit the folders of the other Macs
- Commit managed files that `.gitignore` leaves out
- Commit names that differ only in case
- Commit removed Terminal profiles with unusual names
- Commit no other files when a path contains `[`, `*` or `?`
- Support a submodule as `files` in `heimr commit`
- Leave staged files as they were when `heimr commit` stops
- Refuse `heimr commit` while files are unmerged
- Finish a merge correctly with `heimr commit`
- Warn when Git changes line endings
- Report more conflicts in `heimr sync`
- Report no conflict for commits that cancel each other out
- Keep dotfile edits out of the copies of other Macs after a rebase by hand
- Leave out dotfiles that Git could not merge
- Merge `heimr.toml` by entry whatever `.gitattributes` says
- Keep commits that were removed on the remote from coming back
- Notice when the followed branch was rewritten, renamed or deleted
- Name what keeps `heimr sync` from taking new commits
- Remove what an interrupted fetch left behind
- Push to the followed branch whatever `push.default` says
- Notice a new computer name
- Keep a Mac with copied files from answering for the original
- Follow aliases and new names of packages
- Keep packages that others need in `heimr prune`
- Keep tools listed with a version in `heimr prune`
- Stop `heimr prune` when a source does not answer
- Restore Homebrew's trust in taps after an interrupted `heimr prune`
- Warn before `heimr prune --zap` deletes files that are still used
- Report a failed `brew update` in `heimr upgrade`
- Leave deselected packages out of `heimr upgrade` as dependents too
- Go on with `heimr upgrade` without `cargo`
- Offer to install an app again that a failed upgrade removed
- Leave apps from elsewhere in place in `heimr apply --replace`
- Name the right npm package when one fails
- Respect `HOMEBREW_NO_REQUIRE_TAP_TRUST`
- Show the installed version of a cask in `heimr status`
- Keep the address of taps outside GitHub
- Find your own casks in subfolders
- Write valid casks with `heimr cask pin`
- Read VS Code extensions from the editor Homebrew uses
- Install the Command Line Tools over SSH in `heimr bootstrap`
- Report no missing tools in `heimr doctor` when packages are off
- Report no false problems in `heimr doctor` with Homebrew 7.0.23
- Restore the earlier values exactly with `heimr headless off`
- Check the password for `auto_login`
- Keep the `auto_login` account of another Mac
- Read `updates` under `[headless]` on newer macOS
- Write the Touch ID line after `pam_reattach`
- Say why a Mac is behind in `heimr fleet status`
- Apply nothing over SSH when a Mac did not get your commits
- Send no request to a Mac without remote control
- Keep a waiting apply request when you run `heimr fleet plan`
- Give up on a dead SSH connection after a minute
- Explain a login that fails because of too many SSH keys
- Wait for all Macs together in `heimr fleet unlock`
- Stop `heimr fleet add` when the other Mac uses another repository
- Stop `heimr fleet add` when files change while it asks
- Push a new repository in `heimr fleet add --mode manage`
- Finish `heimr fleet add` without the background agent
- Keep the old fleet key when `heimr fleet add` is cancelled
- Test the deploy key again in `heimr remote setup`
- Keep reports and agents of several repositories apart
- Apply nothing in the background during a rebase or bisect
- Fetch new commits on a Mac without a section
- Answer requests with a broken `heimr.toml` or state file
- Run `remote off`, `agent uninstall` and `doctor` with a damaged state file
- Run the agent again after the clock was ahead
- Repair an agent whose program is gone
- Notice an agent that is switched off under Login Items
- Refuse unknown areas in `heimr agent install`
- Refuse names with a comma in `heimr capture --to here`
- Speed up heimr with many profiles

### Security

- Refuse a history that goes back behind the last checked commit
- Refuse links and paths that lead out of the repository or into `.git`
- Refuse commits in which a folder above `heimr.toml` is a link
- Refuse another encoding for `heimr.toml` in `.gitattributes`
- Tell a commit or branch from a tag of the same name
- Refuse names of Macs and profiles that start with `-`
- Check `.lfsconfig` and `.gitmodules` at the top of the repository too
- Fetch your own tap from the checked copy
- Leave a signed last report when a Mac stops reporting
- Write a report again when another Mac deleted or replaced it
- Mark reports as stale after 12 hours or more
- Trust nothing dated ahead of the clock
- Clean and shorten text from reports
- Stop trusting a new key when `heimr remote setup` fails
- Ask on the Mac itself before a permission loses its limits
- Refuse login files such as `.netrc` in any spelling
- Look for secrets in staged files and the folders of every Mac
- Look for secrets in `[defaults_whole]` files and Terminal profiles
- Take `# heimr: not a secret` only as a comment
- Leave logins and tokens out of printed and stored addresses
- Find logins and tokens in addresses in `heimr check`
- Quote nothing from a broken `heimr.toml` in fleet answers
- Send a Git host token only to a web address you confirmed
- Refuse redirects away from https and pictures over 500 MB
- Keep only the command name in the lock file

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
