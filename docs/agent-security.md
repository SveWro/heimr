# Agent security

Whoever can push to the repository decides what lands on your Macs. When you run
`heimr apply` yourself, you see the plan first. The agent has nobody to ask, so
each Mac stores its own limits for it.

## What a Mac decides for itself

`heimr agent install` writes the allowed areas and domains, the rule about
signatures and the addresses for messages into a file next to heimr's state, in
`~/Library/Application Support/heimr`. The repository can narrow these limits
but never widen them.

Packages, services, default apps, dotfiles, Terminal profiles, `sudo`,
`headless` and `system` can't be allowed at all, because each of them could run
commands, needs administrator rights or, as default apps do, an answer at the
screen.

## What happens before anything is applied

The agent fetches the new commits and first loads the incoming `heimr.toml` for
this Mac. Only when that works does it move the local repository forward, to
exactly the commit it checked. A file that doesn't load never reaches the
working copy. Then `heimr check` has to pass, which also catches commits that
skipped the hook.

Two files aren't accepted without signed commits. `.lfsconfig` and `.gitmodules`
name servers that Git would contact during the merge. `heimr sync` in a terminal
takes them.

The agent remembers the newest commit it has seen. When the branch no longer
contains that commit, every report says so, because someone could otherwise hold
back a fix without anyone noticing. This ends when the branch contains the
commit again, or when you look through the history and run `heimr sync` or
`heimr agent install`.

heimr fetches only the branch your clone follows. Another branch whose name
differs only in upper and lower case, such as `Main` next to `main`, can't take
its place. A plain `git fetch` or `git pull` can still mix the two up, because
the Mac's file system treats both names as the same file.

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

`heimr agent signers` lists the keys in that file. To stop trusting one, give its
fingerprint, its name or its `.pub` file:

```bash
heimr agent signers --remove ~/.ssh/old.pub
```

If the newest commit on this Mac carries that key's signature, the agent applies
nothing until a commit signed by a remaining key arrives. With no key left it
applies nothing at all. While remote control is on in mode `manage`, a key you
removed stays out when you set up another one.

A commit with that signature that arrives after the removal is refused, and so is
everything after it, whoever signed that. Look through these commits. If they are
fine, pull them by hand on this Mac and accept the history:

```bash
git -C ~/.config/heimr/repo pull --ff-only
heimr agent install
```

The agent goes on once the newest commit is signed by a remaining key.

`require_signed = true` under `[automation]` asks every Mac for it. A Mac that
has no file with signers then applies nothing. On a Mac without an agent,
`heimr sync` uses the file from Git's `gpg.ssh.allowedSignersFile` and takes
nothing if there is none. A Mac with `control = true` checks incoming commits
even without `require_signed`, against that file or, if Git names none, against
the key `heimr fleet key` chose there. With neither, it checks nothing.

Signed commits alone don't stop someone with write access from setting the
branch back to an older signed commit. The agent and `heimr sync` therefore
refuse a history that goes back behind the last commit they checked. If you
took a commit back yourself, the next signed commit on that branch settles it:
`heimr sync` follows a rewritten branch when every new commit is signed and the
one on top is newer than the last one this Mac had from there.

If older commits in your repository are unsigned, look through them and pull
them by hand. `heimr agent install` accepts that history as checked.

## What the repository can't do

These limits apply to every run, with or without an agent:

- Files named in `heimr.toml` have to be inside the repository, and files on the
  Mac inside your home folder. Symbolic links don't lead out of either.
  heimr takes no commit in which `heimr.toml` or a folder above it is a link.
- The folder for desktop pictures can't be in `~/Library`, in a hidden folder or
  in the repository. heimr copies only files that begin like a HEIC, JPEG, PNG,
  TIFF, GIF, BMP or WebP picture.
- A preference domain can't be a path, because `defaults` would create that
  file.
- Names of packages are checked for characters a Brewfile could misread.
- An app's `process` can't be one whose restart would end your session, such as
  `loginwindow`.
- The repository can't make Homebrew trust a foreign tap. You do that on each
  Mac.
- heimr marks only your own tap from `[tap]` as trusted. Without a `url` it comes
  from the copy of the repository on the Mac, and its casks pass the same
  signature check as every commit. Homebrew updates all other taps from their own
  addresses, and heimr doesn't check the code in those casks.

The agent copies pictures only to `~/Pictures/heimr`. A picture with a web
address is downloaded by every Mac that uses it, so that server learns when the
Mac is online. The file has to match its sha256.

## What leaves the Mac

The report goes only to the addresses this Mac has agreed to. User names and
passwords in web addresses are replaced with `***`, and so is a token in the query of an
address. That goes for messages as well as for reports for other Macs.

## The check before every commit

`heimr init` installs a hook that runs `heimr check` before each commit, also
for commits from a Git client. It stops unknown keys, unknown packages, missing
files and dotfiles that hold a private key, a login or a token heimr recognizes.
In `heimr.toml` it stops the same keys and tokens, web addresses with a user
name or token in them, and long values whose key has a name such as `password`,
`secret` or `token`. If heimr is wrong about a line, end it with
`# heimr: not a secret`. A text over several lines takes it after the closing
quotes, because it would become part of the text anywhere else. heimr doesn't
look for tokens in other files of the repository, such as a script.
`heimr.toml` and your dotfiles are checked as they are staged.

`heimr capture` and `heimr record` leave out a setting with a private key or a
token heimr recognizes and name it.

A value heimr filled in for a
[reference](dotfiles.md#files-with-a-secret-in-them) stops the commit in
whatever file it is, also in the one that holds the reference. Values under
eight characters are looked for only in the file heimr filled them into. A
filled-in value on a line your last commit already has doesn't stop the next
one, even if the line moves to another file. A token heimr recognizes in a
dotfile stops every commit until it is gone.

A hook of your own and a shared `core.hooksPath` aren't touched.

`git commit --no-verify` skips the hook, and a clone doesn't bring it along. Run
`heimr hook install` in a copy you cloned by hand. `heimr hook status` tells you
whether it is there, and `heimr hook uninstall` removes it.

## Protect the branch on your Git host

Forbid force pushes to the main branch and require signed commits there. If you
use [remote control](fleet.md), the agents have deploy keys with write access,
so also keep deploy keys from pushing to the main branch.

## Two runs at the same time

The agent and every command that writes to this Mac or to `heimr.toml` take the
same lock, one for each repository. A run in the background never overlaps
`heimr apply`, `capture` or `sync` for the same repository in a terminal.
`heimr remote off`, `heimr remote allow` and `heimr agent signers` don't wait
for it. `heimr agent install`, `heimr agent uninstall` and `heimr remote setup`
do. When the agent is at work, your command waits up to 30 seconds for it and
says so. If another command is running, for example in a second terminal, heimr
stops after a second and names it. `heimr status` and `heimr diff` work at any
time.
