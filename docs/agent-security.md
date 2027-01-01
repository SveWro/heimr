# Agent security

Anyone who can push to the repository determines the configuration of the
Macs. If `heimr apply` is run by hand, the plan is shown before any change is
made. The agent runs without a person who could examine the plan, and
therefore each Mac stores separate limits for it.

## Settings stored on each Mac

`heimr agent install` writes the allowed areas and domains, the requirement
for signatures and the addresses for messages to a file next to the state of
heimr, in `~/Library/Application Support/heimr`. The repository can restrict
these limits but cannot extend them.

Packages, services, default apps, dotfiles, Terminal profiles, `sudo`,
`headless` and `system` cannot be allowed. Each of them could run commands,
needs administrator rights or, in the case of default apps, requires an answer
on the screen.

## What happens before anything is applied

The agent fetches the new commits and first loads the incoming `heimr.toml`
for this Mac. Only if this succeeds is the local repository advanced, to
exactly the commit that was checked. A file that cannot be loaded therefore
never reaches the working copy. Afterwards `heimr check` has to succeed, which
also detects commits that bypassed the hook.

Two files are not accepted without signed commits. `.lfsconfig` and
`.gitmodules` specify servers to which Git would connect during the merge.
`heimr sync` in a terminal accepts them.

The agent stores the newest commit it has seen. If the branch no longer
contains this commit, every report states this, because a correction could
otherwise be withheld without notice. The message disappears when the branch
contains the commit again, or when `heimr sync` or `heimr agent install` is
run after the history has been examined.

heimr fetches only the branch that the clone follows. Another branch whose
name differs only in case, such as `Main` and `main`, cannot take its place. A
plain `git fetch` or `git pull` can still confuse the two, because the file
system of the Mac treats both names as the same file.

## Signed commits

A Mac can be configured to refuse every commit that is not signed by a known
key. On each Mac on which changes are made, Git is configured to sign the
commits of this repository with the SSH key:

```bash
cd ~/.config/heimr/repo
git config gpg.format ssh
git config user.signingkey ~/.ssh/id_ed25519.pub
git config commit.gpgsign true
```

On each Mac with an agent, the trusted public keys are then listed in a file:

```bash
echo "me@example.com $(cat ~/.ssh/id_ed25519.pub)" >> ~/.ssh/allowed_signers
heimr agent install --signers ~/.ssh/allowed_signers
```

Afterwards the agent verifies every new commit. Only SSH signatures with a key
from this file are accepted, and nothing is applied until the newest commit has
such a signature. An unsigned commit is refused even if a signed commit follows
it. The same rules then apply to `heimr sync` on this Mac.

`heimr agent signers` lists the keys in this file. A key is removed by its
fingerprint, its name or its `.pub` file:

```bash
heimr agent signers --remove ~/.ssh/old.pub
```

If the newest commit on this Mac was signed with the removed key, the agent
applies nothing until a commit signed by a remaining key arrives. If no key
remains, nothing is applied at all. While remote control is on in mode
`manage`, a removed key stays excluded when another one is set up.

A commit signed with the removed key that arrives after the removal is refused,
together with all later commits, regardless of their signature. These commits
have to be examined. If they are acceptable, they are pulled by hand on this
Mac, and the history is accepted:

```bash
git -C ~/.config/heimr/repo pull --ff-only
heimr agent install
```

The agent resumes once the newest commit is signed by a remaining key.

`require_signed = true` under `[automation]` requires signatures on every Mac.
A Mac without a file of signers then applies nothing. On a Mac without an
agent, `heimr sync` uses the file given by `gpg.ssh.allowedSignersFile` in Git
and takes nothing if there is none. A Mac with `control = true` verifies
incoming commits even without `require_signed`. It uses this file or, if none
is configured in Git, the key that was selected there with `heimr fleet key`.
If neither exists, nothing is verified.

Signed commits alone do not prevent a person with write access from resetting
the branch to an older signed commit. The agent and `heimr sync` therefore
refuse a history that does not contain the last commit they checked. If a
commit was removed intentionally, the next signed commit on that branch
resolves this. `heimr sync` follows a rewritten branch if every new commit is
signed and the newest one is later than the last one that this Mac received
from there.

If the repository contains older unsigned commits, they have to be examined
and pulled by hand. `heimr agent install` then accepts this history as
checked.

## Restrictions on the repository

The following limits apply to every run, with or without an agent:

- Files that are named in `heimr.toml` have to be located inside the
  repository, and files on the Mac inside the home folder. Symbolic links that
  lead out of either are not followed. A commit in which `heimr.toml` or a
  folder above it is a link is not accepted.
- The folder for desktop pictures must not be in `~/Library`, in a hidden
  folder or in the repository. heimr copies only files whose header identifies
  them as a HEIC, JPEG, PNG, TIFF, GIF, BMP or WebP picture.
- A preference domain must not be a path, because `defaults` would create this
  file.
- Names of packages are checked for characters that could be misinterpreted in
  a Brewfile.
- The `process` of an app must not be one whose restart would end the session,
  such as `loginwindow`.
- The repository cannot make Homebrew trust a foreign tap. This has to be done
  on each Mac.
- heimr marks only the tap of the repository itself, given by `[tap]`, as
  trusted. Without a `url` it is read from the copy of the repository on the
  Mac, and its casks are subject to the same signature check as every commit.
  Homebrew updates all other taps from their own addresses, and the code in
  their casks is not checked by heimr.

The agent copies pictures only to `~/Pictures/heimr`. A picture with a web
address is downloaded by every Mac that uses it, and the server therefore
learns when the Mac is online. The file has to match its sha256.

## What leaves the Mac

The report is sent only to the addresses that this Mac has accepted. User
names and passwords in web addresses are replaced with `***`, as are tokens in
the query of an address. This applies both to messages and to reports for
other Macs.

## The check before every commit

`heimr init` installs a hook that runs `heimr check` before each commit,
including commits from a Git client. A commit is stopped by unknown keys,
unknown packages, missing files, and dotfiles that contain a private key, a
login or a token that heimr recognizes. In `heimr.toml` the same keys and
tokens are detected, as well as web addresses with a user name or token, and
long values whose key has a name such as `password`, `secret` or `token`.

If a line is classified incorrectly, `# heimr: not a secret` is added at its
end. For a text over several lines it is added after the closing quotation
marks, since it would be part of the text anywhere else. Other files of the
repository, such as scripts, are not searched for tokens. `heimr.toml` and the
dotfiles are checked in their staged version.

`heimr capture` and `heimr record` omit a setting that contains a private key
or a token that heimr recognizes, and report it.

A value that heimr inserted for a
[reference](dotfiles.md#files-with-a-secret-in-them) stops the commit in every
file, including the one that contains the reference. heimr searches for values
with fewer than eight characters only in the file into which it inserted them.
An inserted value on a line that is already in the last commit does not stop
the next one, even if the line is moved to another file. A recognized token in
a dotfile stops every commit until it has been removed.

An existing hook of the user and a shared `core.hooksPath` are not changed.

The hook is bypassed by `git commit --no-verify` and is not included in a
clone. In a copy that was cloned by hand, it is installed with `heimr hook
install`. `heimr hook status` shows whether it is installed, and `heimr hook
uninstall` removes it.

## Protect the branch on the Git host

The Git host should forbid force pushes to the main branch and require signed
commits on it. If [remote control](fleet.md) is used, the agents have deploy
keys with write access. In this case deploy keys should also be prevented from
pushing to the main branch.

## Two runs at the same time

The agent and every command that writes to this Mac or to `heimr.toml` acquire
the same lock. Each repository has one. Therefore a run in the background never
overlaps with `heimr apply`, `capture` or `sync` for the same repository in a
terminal. `heimr remote off`, `heimr remote allow` and `heimr agent signers` do
not wait for the lock, whereas `heimr agent install`, `heimr agent uninstall`
and `heimr remote setup` do.

If the lock is held by the agent, a command waits for up to 30 seconds and
reports this. If it is held by another command, for example in a second
terminal, heimr stops after one second and shows that command. `heimr status`
and `heimr diff` are available at all times.
