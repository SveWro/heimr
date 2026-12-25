# Agent security

Whoever can push to the repository decides what lands on your Macs. When you run
`heimr apply` yourself, you see the plan first. The agent has nobody to ask, so
each Mac stores its own limits for it.

## What a Mac decides for itself

`heimr agent install` writes the allowed areas and domains, the rule about
signatures and the addresses for messages into a file next to heimr's state, in
`~/Library/Application Support/heimr`. The repository can narrow these limits
but never widen them.

Packages, dotfiles, Terminal profiles, `sudo` and `headless` can't be allowed at
all, because each of them could run commands or needs administrator rights.

## What happens before anything is applied

The agent fetches the new commits and first loads the incoming `heimr.toml` for
this Mac. Only when that works does it move the local repository forward, to
exactly the commit it checked. A file that doesn't load never reaches the
working copy. Then `heimr check` has to pass, which also catches commits that
skipped the hook.

Two files aren't accepted without signed commits. `.lfsconfig` and `.gitmodules`
name servers that Git would contact during the merge. `heimr sync` in a terminal
takes them.

The agent remembers the newest commit it has seen. When the branch later points
to an older one, the report says so, because someone could otherwise hold back a
fix without anyone noticing.

## Signed commits

A Mac can refuse every commit that isn't yours. On each Mac where you make
changes, tell Git to sign the commits of this repository with your SSH key:

```bash
cd ~/.config/heimr/repo
git config gpg.format ssh
git config user.signingkey ~/.ssh/id_ed25519.pub
git config commit.gpgsign true
```

Then list the public keys you trust in a file, on each Mac with an agent:

```bash
echo "me@example.com $(cat ~/.ssh/id_ed25519.pub)" >> ~/.ssh/allowed_signers
heimr agent install --signers ~/.ssh/allowed_signers
```

From then on the agent verifies every new commit. It applies nothing until the
newest one carries a signature, and only SSH signatures from that file count. A
signed commit on top of an unsigned one doesn't help the unsigned one.
`heimr sync` on this Mac becomes just as strict.

`require_signed = true` under `[automation]` asks every Mac for it. A Mac that
has no file with signers then applies nothing. On a Mac without an agent,
`heimr sync` uses the file from Git's `gpg.ssh.allowedSignersFile` and takes
nothing if there is none.

If older commits in your repository are unsigned, look through them and pull
them by hand. `heimr agent install` accepts that history as checked.

## What the repository can't do

These limits apply to every run, with or without an agent:

- Files named in `heimr.toml` have to be inside the repository, and files on the
  Mac inside your home folder. Symbolic links don't lead out of either.
  heimr takes no commit in which `heimr.toml` itself is a link.
- The folder for desktop pictures can't be in `~/Library`, in a hidden folder or
  in the repository. heimr copies only files that begin like a HEIC, JPEG, PNG,
  TIFF, GIF, BMP or WebP picture.
- A preference domain can't be a path, because `defaults` would create that
  file.
- Names of packages are checked for characters a Brewfile could misread.
- An app's `process` can't be one whose restart would end your session, such as
  `loginwindow`.
- The repository can't make Homebrew trust a tap. You do that on each Mac.

The agent copies pictures only to `~/Pictures/heimr`. A picture with a web
address is downloaded by every Mac that uses it, so that server learns when the
Mac is online. The file has to match its sha256.

## What leaves the Mac

The report goes only to the addresses this Mac has agreed to. User names and
passwords in web addresses are replaced with `***`, in messages as well as in
reports for other Macs.

## The check before every commit

`heimr init` installs a hook that runs `heimr check` before each commit, also
for commits from a Git client. It stops unknown keys, unknown packages, missing
files and anything that looks like a secret. A hook of your own and a shared
`core.hooksPath` aren't touched.

`git commit --no-verify` skips the hook, and a clone doesn't bring it along. Run
`heimr hook install` in a copy you cloned by hand. `heimr hook status` tells you
whether it is there, and `heimr hook uninstall` removes it.

## Protect the branch on your Git host

Forbid force pushes to the main branch and require signed commits there. If you
use [remote control](fleet.md), the agents have deploy keys with write access,
so also keep deploy keys from pushing to the main branch.

## Two runs at the same time

The agent and every command that changes something take the same lock, so a run
in the background never overlaps one in a terminal. When the agent is at work,
your command waits up to 30 seconds for it and says so. If another command is
running, for example in a second terminal, heimr stops after a second and names
it. `heimr status` and `heimr diff` work at any time.
