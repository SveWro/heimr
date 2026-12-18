# Remote control

One Mac can drive another, much like Ansible does, but only after the other
Mac has switched this on itself, and only as far as it allows. No service
listens for connections. The driving Mac commits a signed request to the
`requests` branch of the config repository, and the other Mac's agent picks
it up the same way it fetches configuration.

| Mode | Other Macs may |
|---|---|
| `off` | nothing (the default) |
| `read` | ask for `plan` and `doctor` |
| `settings` | also `apply` for defaults, apps, appearance, menu bar, Dock and wallpaper |
| `manage` | also `apply` for packages, files and Terminal, and `upgrade`; only at commits signed by a key this Mac allows |

## Setting it up

`heimr fleet add` on the driving Mac walks through everything below, and
`heimr remote setup` does the part that happens on the other Mac.

Only the driving Mac needs the private key that signs requests. It can stay in
Secretive there, because the other Macs get just its public key and check
signatures with it. Requests therefore start at the Mac that holds the key,
and a stolen Mac that only takes requests cannot steer the others.

| Key | Lives on | Job | Asks for |
|---|---|---|---|
| The key that signs requests, for example in Secretive | the driving Mac, with its public key on the others | signs requests | Touch ID, once per request |
| The agent's Git key, a file | each Mac that takes requests, with its public half as a deploy key on the Git host | fetches requests and pushes reports | nothing |
| The report key, a file | each Mac that takes requests, with its fingerprint on the driving Mac | signs reports | nothing |

`heimr fleet add Mini --ssh me@mini.local` first asks which key should sign
requests. The list shows the keys in Secretive, in 1Password and in the agent
that `SSH_AUTH_SOCK` points to, and the key files in `~/.ssh`. It can also
open Secretive to create a key, pick up the new key as soon as it appears,
create a key file or take a pasted key line. Passing the key with `--key`
skips the list. heimr keeps the choice next to the state file, and
`heimr fleet key` changes it. The next question is the mode.

Without `--ssh` heimr asks for the address and suggests the one Tailscale knows
for a Mac of that name. With an address, heimr opens one SSH connection for the
whole step, so a key that needs Touch ID asks once. Agent forwarding stays off,
because root on the other Mac could use your agent while the connection is
open. `ssh` asks about a host that is not in `known_hosts`. Over that connection
heimr asks the other Mac for its two keys and tries the repository with the
agent's key.

A Mac fresh out of the box needs only its first account and Remote Login
(System Settings, General, Sharing) before `heimr fleet add` can take over.
When heimr is missing there and the other Mac has the same kind of processor,
heimr copies its own program to `~/.local/bin/heimr` over that connection, so
the other Mac builds nothing and needs neither Rust nor Homebrew for it. On a
Mac of the other kind, heimr offers to run the command that installed it on
this Mac, as long as that was `cargo install --git` or the installer script,
and otherwise tells you to install heimr there yourself. `heimr fleet add`
replaces a copy that is too old with a fresh one, and
`heimr fleet upgrade --ssh --yes` first replaces every copy that is older
than this Mac's heimr. `heimr upgrade` on that Mac leaves a copy alone, and
`heimr doctor --interfaces` says where it came from.

When the other Mac calls itself something other than its section in
`heimr.toml`, for example "Mac mini", heimr offers to rename it to match its
section, with a network name of letters, digits and dashes, and keeps the new
`.local` address when the old one stops answering.

Before a missing repository is cloned, heimr checks for the Command Line Tools
that Git needs and offers `heimr bootstrap` there. Over SSH, bootstrap leaves
the Command Line Tools to the Homebrew installer, because the dialog that
`xcode-select --install` opens would wait unseen on the other Mac's screen.
The clone itself uses the agent's own key. When the other Mac does not know
the host key of the Git host yet, `ssh` there asks once, in your terminal,
whether to trust it.

A Mac that `heimr.toml` does not know yet gets its section from `heimr fleet
add node-03 --ssh admin@node-03.local --profile build`. heimr writes
`[machine.node-03]` with that profile, leaves out an `ssh` line the profile
already covers, and commits and pushes the change before it touches the other
Mac, so the clone there finds its section.

When several Macs are set up in one run, heimr lists them with the mode and
the key and asks one question that covers all of them. Each Mac it reaches
over SSH then takes that answer for exactly this key and mode and does not ask
again, because whoever can log in there over SSH could switch remote control
on anyway. Without that answer, or for a different key or mode, each Mac asks
for confirmation itself.

The agent's key is added as a deploy key with write access only if the
repository refuses it. heimr uses `gh` for this on github.com and `glab` on
GitLab when they are logged in, and the API of Forgejo or Gitea when
`FORGEJO_TOKEN` or `GITEA_TOKEN` is set and the host speaks https. The token
goes to curl through stdin and never onto a command line. Otherwise heimr
copies the key line to the clipboard, opens the repository's deploy key page
in the browser and tries again after you press Return. For a Git host known
only by an IP address, it asks for the host's web address unless `--web`
supplies it.

Then `heimr remote setup` runs on the other Mac in the same terminal. When
`heimr.toml` sets preferences outside `com.apple.*` and `NSGlobalDomain`, it
asks whether requests may write those too. `--domains` gives the list up front
and skips that question. You see the mode and the keys there and confirm them,
as with `heimr remote allow`. heimr installs the agent and the poll (a second
LaunchAgent that looks for requests), and the driving Mac trusts the report
key it read over the connection.

A Mac without SSH, or one that is asleep, does the last steps itself.
`heimr fleet add Air` puts the public half of the signing key on the
`requests` branch, signed with that key, and `heimr remote setup` on the Air
finds it there. Anyone with push access could put a different key on that
branch, so the Air shows no fingerprint and asks for the first twelve
characters from the screen of the driving Mac. A wrong answer leaves the key
out. The key line is also on the clipboard, and
`heimr remote setup --key '<line>'` takes it without the repository. Back on
the driving Mac, heimr reads the key from the Air's first report and asks you
to compare it. `heimr fleet trust Air` does the same later.

Mode `manage` needs a few more steps, and `--mode manage` runs them on both
sides. On the driving Mac, Git signs the commits of this repository with the
same key from then on (`gpg.format`, `user.signingkey` and `commit.gpgsign` in
the repository's own config), and when the top commit is not signed by it,
heimr offers to make and push an empty signed commit. With Secretive, every
commit then asks for Touch ID. On the other Mac the key goes into an
allowed-signers file next to the state file, the repository catches up with
its remote, and the agent takes only signed commits. A commit from a Mac with
another key waits until that key is allowed there too.

To let another Mac steer later, give it a key of its own and run `heimr fleet
add` there, which adds that key on the other Macs. The keys already allowed
stay.

## Switching on and off

Remote control is switched on at the Mac itself, either as the last step of
`heimr remote setup` or on its own with
`heimr remote allow --mode settings --key ~/.ssh/control.pub`. Both show the
mode, the fingerprint of each key and the time limit and then ask, and neither
has a `--yes`. `remote setup` skips the question only when a `heimr fleet add`
run for several Macs already got a yes for the same key and mode. The grant
lives next to the state file and never in the repository.
`[automation] remote = "read"` in `heimr.toml` can lower the mode of every
Mac, but it cannot raise it. With `--for 8h` the grant runs out by
itself, and `heimr remote off` ends it at once, even for an agent run that has
already started.

The signature decides whether a request counts. A request names the target
Macs, the command, the commit the plan showed, an expiry and a sequence
number, and it is signed with `ssh-keygen -Y sign` in the namespace
`heimr-request`. The driving Mac takes the number from its own clock and
never from the branch. If the number of its last request lies ahead of that
clock, it starts over from the clock. Each Mac checks the signature against
its own allowed keys before it reads anything else. It refuses a request it
has seen before or one older than that, one that has expired, one with a
number from the future, one meant for another Mac, one its mode does not
cover and one signed before `heimr remote allow` gave this Mac its grant.
Every signed request it judges uses up its number, a refused one too, unless
the number lies in the future. An older request that someone withheld or put
back on the branch therefore cannot run after a newer one. If the record of
the last number is missing while a grant is in place, the Mac starts over from
its own clock and counts every older request as taken; granting writes that
record along with the grant. Because a request is marked as taken before it runs, it
never runs twice. Signatures are checked with macOS's own
`/usr/bin/ssh-keygen`, whatever else PATH holds. Push access to the
repository is not enough to send a request, and at most it can replace one
that is still waiting.

The driving Mac sends no settings. `apply` and `upgrade` run only when the
target is at exactly the commit the request names, its repository has no
uncommitted changes and `check` passes. A change made on the target, entries
it has never had (unless `fleet apply --new`) and anything that needs
administrator rights are left to someone at that Mac. Root is never asked
for, even when `sudo` would answer without a password. In `settings` mode the
agent's domain rules apply as well. Packages, files and Terminal in `manage`
mode, and `upgrade`, also need that commit to be signed by a key in this Mac's
allowed-signers file, so pushing to the repository cannot put packages or
dotfiles on it. At an unsigned commit `apply` takes only what mode `settings`
covers and lists the rest. `remote allow --mode manage` refuses until `heimr
agent install --signers` names that file.

Answers come back the same way, and they are signed too. The agent writes its
report to the `heimr/reports/<machine>` branch, signed with a key that heimr
creates and keeps on that Mac. Because every Mac writes only its own branch,
twenty Macs answering in the same minute do not get in each other's way, and
the driving Mac fetches all reports at once. It counts a report only after the
report key has been trusted with `heimr fleet trust <machine> <fingerprint>`.
`heimr remote allow` and `heimr remote status` on the reporting Mac show the
fingerprint. Until the key is trusted, `fleet status` marks the report as not
trusted and prints the fingerprint of the key that signed it. A report
without a valid signature, signed by another key or older than one already
seen is marked the same way and does not count. Each report repeats the
digest of its request, and when a request was replaced in the repository
before its Mac read it, the driving Mac says so. `fleet status` reads the
reports, and `fleet plan`, `doctor`, `apply` and `upgrade` wait up to
`--wait` seconds for the answers. A Mac that is asleep answers when it wakes,
as long as the request has not expired. `heimr remote off`,
`heimr agent uninstall` and a grant that runs out take the report back out of
the repository. Each branch holds a single commit that is replaced every time,
so the repository does not grow. The server has to allow force pushes on
`requests` and on the branches under `heimr/reports/`, and heimr tells you
when it does not.

Requests are picked up within a minute. While a grant is active, the poll
runs `git ls-remote` every 60 seconds to see whether a request is waiting. It
checks the request's signature and starts the agent only for a new, signed
request for this Mac. `--poll` sets a different interval in seconds, and 0
switches the poll off, so requests wait for the next agent run. The agent has
to reach the repository without a prompt, both for fetching and for pushing
its report. A key that needs Touch ID or a passphrase cannot do that, so
`heimr agent key` creates a key of the agent's own and
`heimr agent install --git-key` hands it to the agent and the poll alone. Git
in a terminal keeps using your own keys. The agent's key has to be added on
the Git host as a deploy key with write access. This key and the one a Mac
signs its reports with sit without a passphrase next to the state file. heimr
keeps them out of Time Machine, but a copy of that folder, such as the one
Migration Assistant makes, includes them. `heimr doctor --remote` checks the
grant, the agent, the poll, both keys and whether the repository answers
without a prompt and takes the report, and it says which step is missing.

Every request is logged in `~/Library/Logs/heimr/remote.log` with the key that
signed it. `heimr remote status` shows the grant, the last request and the end
of that log, and the agent's notification names the request.

The driving Mac signs with `--key <file>`, or else with the key `heimr fleet
key` chose, or else with the key Git signs commits with (`gpg.format = ssh`,
`user.signingkey`).

## Many Macs at once

The `fleet` subcommands `status`, `plan`, `doctor`, `apply`, `upgrade`,
`unlock` and `restart` select machines with the same options. `--machines`
accepts names, patterns such as `node-*` and `@build` for every machine whose
section lists the `build` profile. `--except` leaves machines out and is
written the same way. `fleet add` takes the machines as arguments and accepts
the same patterns, along with `--except`. A pattern or profile that finds no
machine stops the command before anything runs.

```bash
heimr fleet status --machines @build
heimr fleet upgrade --machines 'node-*' --except node-07 --yes
```

Through the repository, one signed request goes to all of them, so a key that
needs Touch ID asks once however many Macs there are. Over SSH, `--parallel`
sets how many machines run at the same time, four unless you say otherwise.
Results appear in machine order, and each machine's full output is kept in
`~/Library/Logs/heimr/fleet/<machine>.log`. For a rollout, `--canary 1` runs
one machine first and starts the rest only if it does not fail.
`--max-failures 2` starts no more machines once two have failed, and the ones
already running finish.

```bash
heimr fleet apply --ssh --canary 1 --max-failures 2 --yes
```

`fleet plan --ssh` and `fleet apply --ssh` first run `heimr sync` on each Mac,
so that it works with the commits you have pushed. When that fails, heimr says
so, and the Mac goes on with the commit it has. `fleet status --ssh` fetches
nothing and shows the state as it is there. Entries a Mac has never had stay
out of `apply --ssh`; a signed request with `--new` takes them. `--sudo once`
asks for one password and uses it on every Mac, for settings under
`[headless]`, and `--sudo each` asks on each Mac in turn.

Macs in a rack, without a display, are covered in [headless.md](headless.md).
