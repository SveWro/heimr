# The agent

## What the agent may do

Whoever can push to the config repo decides what lands on every Mac. For that
reason the rules for unattended changes are kept on each Mac and not in the
repo.

`agent install --allow …` stores the permitted areas, the signature
requirement and the allowed-signers file next to the state file on this Mac.
The agent applies the intersection of that list and `[automation] auto_apply`,
so the repo can narrow the list but not widen it. Signatures are required
whenever the local policy or `[automation] require_signed` in the repo asks
for them. Without a local policy the agent only plans and reports. A later
`agent install` keeps every policy setting it does not name, and `--reset`
starts from an empty policy.

Before the agent merges anything, it fetches and loads the incoming
`heimr.toml` for this machine. A fetch that takes longer than a minute counts
as failed. The agent checks exactly the commit it fetched, and an agent
installed for a named machine also makes sure that the machine's section still
exists. Only then does it fast-forward to that commit. Without required
signatures it does not take an update that changes `.lfsconfig` or
`.gitmodules`, because these files name the servers Git and git-lfs contact
during the merge;
`heimr sync` in a terminal takes such an update. If this Mac has commits of
its own or uncommitted changes, the agent cannot fast-forward. It leaves the
local repository as it is and says so in its report, and `heimr sync` on this
Mac combines the commits.

When signatures are required (`--require-signed`, `--signers` or
`[automation] require_signed = true`), the agent first verifies every incoming
commit with `git verify-commit`. `--require-signed` needs `--signers`, and
only SSH signatures from that file count; an OpenPGP signature from a key that
merely sits in the local keyring is rejected. If the repo asks for signed
commits and this Mac names no signers, the agent applies nothing. An unsigned
commit or a configuration that does not load never reaches the working copy,
and a signed commit on top of an unsigned one does not make the unsigned one
acceptable. The agent also remembers the last commit it verified and checks
every commit that has entered the history since then, so a commit that
`heimr sync` or a `git pull` by hand brought in counts too; `heimr sync`
itself takes no unsigned commit while the agent on this Mac or
`[automation] require_signed` asks for signatures. On a Mac without an agent
it checks SSH signatures against `gpg.ssh.allowedSignersFile` from Git's
configuration and takes nothing when that is not set. The agent also
remembers the newest commit it has seen on the upstream branch. When the
branch later points to an older commit, its report says so, since someone
with push access could otherwise hold back a signed fix unnoticed. After a person has reviewed a history with unsigned commits and
pulled it by hand, `heimr agent install` accepts that history as checked.

Some things always wait for a person. `files`, `terminal`, `packages`, `sudo`
and `headless` cannot be allowed at all. Whole-domain imports, the Terminal,
login window and screen saver domains (also through `apps`), anything that
needs root, new entries and conflicts are held back and listed in the report.
`heimr check` has to pass before anything is applied. It refuses a domain that
is a path, because `defaults` would create that file.

`terminal`, `defaults_whole`, `files.dir`, wallpaper files and the catalog
must be relative paths inside the repository. The wallpaper folder has to be
inside your home and outside `~/Library`, hidden folders and the repository.
heimr writes there only through real folders and not through a symbolic link,
and it copies only files whose first bytes match a HEIC, JPEG, PNG, TIFF, GIF,
BMP or WebP image. The agent, and requests from other Macs below mode
`manage`, copy a wallpaper only into `~/Pictures/heimr`; a wallpaper the
repository wants elsewhere waits for a person. Package names are checked for
characters a Brewfile could misread, and an app's `process` may never be
`loginwindow` or anything else whose restart would end your session.

Every Mac that applies a wallpaper with a URL downloads it, and the server
behind that address learns that the Mac is online. heimr accepts this, since
whoever can push to the repository could name such an address anyway. The
download is checked against its sha256 and goes through the same image check.

`agent install` shows the repo's `[automation] notify` targets and records
them in the local policy only when you confirm them in a terminal; without a
terminal it records none. The agent posts to those targets and to no others. A
target that the repo adds or changes later gets neither the report nor the
credentials from `--notify-headers` until the agent is installed again, and
the credentials go to https targets only. A URL in a notification or in a
report for other Macs shows `***` in place of its user name and password. The
kinds are `ntfy` and `webhook`, and `check` rejects any other.

Preference domains are allowed per Mac. Even with `defaults` or `apps`
allowed, the agent writes only domains that match the local `--domains`
patterns, which default to `com.apple.*` and `NSGlobalDomain`. A change to any
other domain waits for a person until this Mac lists that domain, for example
with `--domains com.apple.*,NSGlobalDomain,eu.exelban.Stats`, since some apps,
such as terminal emulators and launchers, keep commands in their preferences.
The list replaces the default, so it has to name the Apple domains again.

`agent install` takes the interval from `--interval` first, then from
`[automation] interval` in the repo, then from the last install, and runs the
agent every 900 seconds when none of them gives one. `remote setup` follows the
same order without the flag. The agent never runs more often than once a
minute, so a smaller value counts as 60 seconds.

An explicit `[tap] url` is not marked trusted for Homebrew; only the
repository's own origin remote is. `trusted = true` on a tap in `heimr.toml`
has no effect. Homebrew asks once on each Mac whether to trust a tap,
`brew trust --tap <tap>` answers that question, and `check` points it out.
`heimr apply` brings only the taps its selection needs: the taps it applies,
the taps of names written with their tap and the taps this Mac already has. A
tap you removed on this Mac stays removed until you apply it by name. Without
Homebrew's index on this Mac heimr cannot tell where a name written without
its tap comes from, so such a name brings all of the repo's taps along.

An entry is applied only if this Mac still has the last-synced value, and
nothing is applied while the repository has uncommitted changes, untracked
files included. The report names those files. Finder's `.DS_Store` does not
count.

The agent takes an exclusive lock, and so do `apply`, `capture`, `upgrade`,
`sync`, `prune`, `commit` and the commands that edit `heimr.toml`. An
unattended run therefore never overlaps one of them started in a terminal. A
command that finds the lock taken names the run that holds it. Read-only
commands such as `status` and `diff` skip the lock and save the state file
only when the lock is free. Every save merges its own changes into the file on
disk and leaves the other entries as they are.

`agent uninstall`, `agent status`, `remote off` and `remote status` work even
when `heimr.toml` does not load.

The agent keeps the last 2000 lines of its log, writes
`~/Library/Logs/heimr/report.json`, and posts to ntfy or a webhook only when
something changed since the last report.

## Who may change the config repo

You can still edit `heimr.toml` by hand, and heimr keeps its comments and
order.

`heimr commit` runs `check` first. `check` knows the whole schema, so an
unknown or misplaced key counts as a problem. So do a formula or cask Homebrew
does not know, a missing file, a domain that is a path, a package name a
Brewfile could misread, a file outside the repo or the home folder and
anything that looks like a secret. The pre-commit hook does the same for
commits made by hand or by a Git client. It checks the keys of the staged
`heimr.toml`, loads it for every machine, runs the other checks on the working
copy and blocks the commit when anything is wrong. When all is well it prints
nothing. A hook of your own and a shared `core.hooksPath` stay untouched, and
the hook also works when `heimr.toml` lives in a subfolder of the Git
repository. `git commit --no-verify` skips it. Hooks are not part of a clone,
so `heimr init` installs the hook on each Mac. The hook runs the `heimr` on
the PATH and falls back to the binary that installed it, so an updated heimr
is used without installing the hook again. A hook of your own counts as
calling heimr when one of its lines runs `heimr … check --staged`.

The agent runs `check` again before it applies anything, so it also catches
commits that skipped the hook.

On the Git host, require signed commits on the main branch and forbid force
pushes in the branch protection. The deploy key an agent pushes its report
with needs write access, so let the branch protection also keep deploy keys
from pushing to the main branch.
