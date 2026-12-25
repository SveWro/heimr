# Remote control security

A request counts only with a signature the other Mac trusts. Push access to the
repository isn't enough to send one.

## The keys

| Key | Where it is | What it does | What it asks for |
|---|---|---|---|
| your key for requests, for example in Secretive | on the Mac you send from; the others have its public half | signs requests | Touch ID, once per request |
| the agent's Git key, a file | on each Mac that takes requests; its public half is a deploy key on the Git host | fetches requests and pushes answers | nothing |
| the report key, a file | on each Mac that takes requests; you trust its fingerprint | signs answers | nothing |

A Mac that only takes requests has no key to send any. If it is stolen, it can't
steer the others.

The two files have no passphrase, because nobody is there to type it. They are
in `~/Library/Application Support/heimr`, and heimr keeps them out of Time
Machine. A copy of that folder includes them, and so does one that Migration
Assistant makes.

## What a Mac checks before it obeys

A request names the target Macs, the command, the commit, an expiry and a
number. It is signed with `ssh-keygen -Y sign` in the namespace `heimr-request`,
and the other Mac checks the signature with macOS's own `/usr/bin/ssh-keygen`
before it reads anything else. It refuses a request

- that is meant for another Mac,
- that its mode doesn't cover,
- that has expired,
- that it has seen before, or that is older than the last one,
- with a number from the future, or
- that was signed before remote control was switched on.

The number comes from the clock of the sending Mac. Every request uses up its
number, even a refused one, so an old request that someone kept can't run after
a newer one. A request is marked as taken before it runs and never runs twice.

Someone with push access can at most replace a request that is still waiting.
The answer repeats the digest of the request, so you find out.

## What a request can't do

A request sends no settings. The other Mac applies the commit it names, and only
if it is at exactly that commit, has no uncommitted changes and passes
`heimr check`. Changes someone made on that Mac stay. Nothing asks for
administrator rights there, not even when `sudo` would answer without a
password.

In mode `settings` the [limits of the agent](agent-security.md) apply, including
its list of domains. Packages, dotfiles, Terminal profiles and `upgrade` need
mode `manage` and a commit signed by a key from the Mac's own list. At an
unsigned commit, `apply` does only what `settings` covers and lists the rest.

## Who can switch it on

The permission is a file on the Mac that takes requests. Someone has to switch
it on there, because `heimr remote allow` and `heimr remote setup` have no
`--yes`.

`heimr fleet add` can answer for several Macs at once. Each of them takes that
answer only over SSH and only for exactly this key and mode. If an earlier key
would get more rights there as well, heimr asks again for that Mac. Someone who
can log in over SSH could switch remote control on anyway.

Agent forwarding is off on that connection, because an administrator of the
other Mac could use your keys while it is open.

## The answers

Every Mac writes its answer to a branch of its own, `heimr/reports/<machine>`,
signed with its report key. You have to trust that key once. `heimr fleet add`
does it over SSH, and `heimr fleet trust Studio` later. `heimr remote status` on
the other Mac shows the fingerprint to compare.

Until then, `heimr fleet status` marks an answer as not trusted. The same
happens to one without a valid signature, with another key or older than one you
have already seen.

Each branch has a single commit that is replaced every time, so the repository
doesn't grow. `heimr remote off`, `heimr agent uninstall` and a permission that
runs out take the answer back out of the repository.

`heimr remote off` acts on the repository of the current folder, even when its
`heimr.toml` doesn't load. If the permission of another repository stays, it
names that repository.

## How the other Mac notices a request

While remote control is on, a second LaunchAgent runs `git ls-remote` once a
minute. It starts the agent only for a new, signed request that is meant for
this Mac. `--poll` sets another interval in seconds, 30 at the least. With
`--poll 0` a request waits for the next run of the agent.
