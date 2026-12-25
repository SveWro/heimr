# Remote control

With remote control, one Mac can ask others for their state and tell them to
apply the repository. Nothing on the other Macs listens for connections. The Mac
you sit at puts a signed request into the repository, and the agent on the other
Mac picks it up within a minute.

Each Mac has to allow this itself, and it decides how far that goes.

## Choose what others may do

| Mode | Other Macs may |
|---|---|
| `off` | nothing, which is the default |
| `read` | ask for `plan` and `doctor` |
| `settings` | also apply settings, app settings, appearance, menu bar, Dock and desktop picture |
| `manage` | also apply packages, dotfiles and Terminal profiles, and run `upgrade`, but only from signed commits |

Start with `read` or `settings`. You can change it later.

## Add a Mac

Here Laptop is the Mac you sit at, and Studio should take requests. Studio needs
Remote Login, under General, Sharing in System Settings. On Laptop, run:

```bash
heimr fleet add Studio --ssh me@studio.local
```

heimr asks which key should sign your requests and shows those it finds in
Secretive, in 1Password, in your SSH agent and in `~/.ssh`. It can also create
one. Then it asks for the mode. After that it goes through these steps on Studio
over a single SSH connection:

1. It copies heimr there if it is missing.
2. It clones the repository with a key made for Studio's agent.
3. It shows the mode and the key, and you confirm both.
4. It installs the agent and trusts Studio's answers.

Studio's agent needs write access to the repository for its answers. When the
Git host refuses its key, heimr adds it as a deploy key. On github.com and
GitLab it uses `gh` or `glab` if you are logged in there, and on Forgejo and
Gitea a token in `FORGEJO_TOKEN` or `GITEA_TOKEN`. Otherwise it copies the key
to the clipboard, opens the right page in your browser and waits for you.

When `heimr.toml` has settings of apps that aren't from Apple, heimr also asks
whether requests may change those.

## Send a request

```bash
heimr fleet plan --machines Studio
heimr fleet apply --machines Studio --yes
heimr fleet status
```

`plan` shows what Studio would change, `apply` tells it to go ahead, and
`status` shows the last answer of every Mac. heimr waits two minutes for the
answers, and `--wait` sets another time in seconds. A Mac that is asleep answers
when it wakes up, unless the request has expired by then.

A request contains no settings. Studio applies the commit you have pushed, so
run `heimr commit --push` first. Entries Studio has never had are left out
unless you add `--new`, and what someone changed on Studio itself always stays.

`heimr fleet upgrade --yes` updates the packages, and `heimr fleet doctor` asks
whether the Mac is ready.

A Mac can also refuse and then says why, for example because someone left
something uncommitted there:

```text
× Studio  refused: the repository here has uncommitted changes: docs/catalog.md
```

## Work over SSH instead

With `--ssh`, `status`, `plan`, `apply` and `upgrade` log in to the other Mac
and run heimr there. This needs no remote control on the other side, only an SSH
key that Mac accepts and its address in `heimr.toml`:

```toml
[machine.Studio]
ssh = "me@studio.local"
```

```bash
heimr fleet status --ssh
heimr fleet apply --ssh --yes
```

`plan` and `apply` run `heimr sync` on the other Mac first. heimr connects only
to hosts that are already in `known_hosts`. For settings that need administrator
rights, `--sudo each` asks for the password of each Mac and `--sudo once` uses
one for all of them.

## Many Macs at once

`--machines` takes names, patterns and profiles, and `--except` leaves some out:

```bash
heimr fleet status --machines @build
heimr fleet upgrade --machines 'node-*' --except node-07 --yes
```

`@build` means every Mac whose section lists the profile `build`. A pattern that
fits no Mac stops the command before anything runs. One request goes to all of
them, so a key with Touch ID asks once.

Over SSH you can go step by step:

```bash
heimr fleet apply --ssh --canary 1 --max-failures 2 --yes
```

The first Mac runs alone, and the others follow only if it succeeds. After two
failures heimr starts no further ones. `--parallel` sets how many run at the
same time, four unless you say otherwise. The full output of each Mac is in
`~/Library/Logs/heimr/fleet`.

## Set up new Macs

A new Mac needs only its first account and Remote Login. heimr can add its
section as well:

```bash
heimr fleet add node-03 --ssh admin@node-03.local --profile build
```

It writes `[machine.node-03]` with that profile, commits and pushes it and then
sets the Mac up. If the other Mac has a different name, heimr offers to rename
it. If the Command Line Tools are missing, it offers to run `heimr bootstrap`
there.

heimr copies itself only to a Mac with the same kind of processor. For the other
kind it offers to repeat the command that installed it here. With several Macs
on the command line, heimr shows all of them with the mode and the key and asks
once. It asks again for a Mac where an earlier key would get more rights as well.

## A Mac without SSH

`heimr fleet add Air` asks for the address of the Air. Press Return if there is
none. heimr puts your public key into the repository and waits, and on the Air
you run:

```bash
heimr remote setup
```

It finds the key and asks for the first twelve characters of its fingerprint,
which you read from the screen of Laptop. That way a key someone else has put
there isn't accepted. Back on Laptop, `heimr fleet trust Air` compares the key
the Air signs its answers with.

## Allow packages and dotfiles

Mode `manage` lets a request install software, so it insists on signed commits.
`heimr fleet add Studio --mode manage` sets that up on both sides. From then on,
Git signs every commit in this repository with your key, and Studio takes only
commits with that signature. With a key in Secretive, each commit asks for Touch
ID.

Commits from a Mac with another key wait until that key is allowed on Studio
too.

## Use another key, or a second Mac

`heimr fleet key` changes the key that signs your requests. To send requests
from a second Mac, give it a key of its own and run `heimr fleet add` there. The
keys that are already allowed stay.

## Switch it off

On the Mac that takes requests:

```bash
heimr remote status                     # mode, keys and the last request
heimr remote allow --mode read --key control.pub
heimr remote allow --mode settings --key control.pub --for 8h
heimr remote off
```

`allow` always asks, and there is no flag to skip that. With `--for`, it ends by
itself. `off` works at once, even for a run that has already started.

To lower the mode of all Macs, set `remote = "read"` under `[automation]` in
`heimr.toml`. It can't raise the mode of any Mac.

## When no answer comes

`heimr doctor --remote` on the other Mac checks the mode, the agent, the keys
and the access to the repository, and says which step is missing.
`~/Library/Logs/heimr/remote.log` lists every request with the key that signed
it.

The Git host has to allow force pushes to the branch `requests` and to those
under `heimr/reports/`, because heimr replaces the commit there each time.

[Remote control security](remote-security.md) explains how requests and answers
are checked. [Macs without a display](headless.md) covers unlocking and
restarting.
