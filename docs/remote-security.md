# Remote control security

A request is accepted only if it has a signature that the other Mac trusts.
Push access to the repository alone is therefore not sufficient to send one.

## The keys

| Key | Location | Purpose | User interaction |
|---|---|---|---|
| the key for requests, for example in Secretive | on the sending Mac; the others have its public half | signs requests | Touch ID for each request with a key in Secretive; a key file requires its passphrase, or nothing if it has none |
| the Git key of the agent, a file | on each Mac that accepts requests; its public half is a deploy key on the Git host | fetches requests and pushes answers | none |
| the report key, a file | on each Mac that accepts requests; its fingerprint is trusted by the controlling Mac | signs answers | none |
| the key for direct requests, a file, only with `--direct` | on the sending Mac; the others have its public half in `~/.ssh/authorized_keys` | opens the connection for a request | none |

A Mac that only accepts requests has no key to send them. If it is stolen, it
cannot be used to send requests to the other Macs. However, its deploy key can
still write to the repository, and deploy keys should therefore be [excluded
from the main branch](agent-security.md#protect-the-branch-on-the-git-host).

The key files have no passphrase, because no user is present to enter it. They
are stored in `~/Library/Application Support/heimr` and are excluded from Time
Machine. A copy of this folder contains them, including one made by Migration
Assistant.

## Checks before a request is carried out

A request contains the target Macs, the command, the commit, an expiry and a
number. It is signed with `ssh-keygen -Y sign` in the namespace
`heimr-request`. The other Mac verifies the signature with
`/usr/bin/ssh-keygen` of macOS before it acts on any part of the request. The
answer to a request without a valid signature repeats only its number and its
digest. A Mac refuses a request

- that is intended for another Mac,
- that is not covered by its mode,
- that has expired,
- that it has received before, or that is older than the last one,
- with a number from the future, or
- that was signed more than 5 minutes before remote control was switched on.

The tolerance of 5 minutes accounts for differences between the clocks of two
Macs. As a consequence, a request that was sent with an allowed key
immediately before remote control was switched on is still carried out.

The number is derived from the clock of the sending Mac. A request with a valid
signature that is intended for this Mac uses up its number, even if the Mac
then refuses it because of its mode or its age. An old request that someone has
kept can therefore not run after a newer one, with one exception. An `apply` or
`upgrade` from the repository that the Mac has already checked can be waiting
for its commit. It is still carried out once, after newer requests over SSH.

Such a waiting request ends when a newer request takes its place in the
repository, or when the Mac accepts a newer `apply`, `upgrade` or `undo` over
SSH. In both cases the log of that Mac records the request that was replaced.
It also ends ten minutes after it was signed if the commit has not arrived by
then. The Mac then refuses it and states the reason.

Requests without a valid signature, for another Mac or with a number from the
future do not use up a number. A request with a number from the future is
refused until it expires. Each request is marked as accepted before it is
carried out and never runs twice.

If the clock of a Mac was ahead when remote control was switched on there, this
Mac refuses every request until its clock reaches that time, and states this in
its answer. `heimr remote setup` on that Mac restarts the count from the
current time, but never below a number that has already been used up.

Every Mac that is named in a request can read it and forward it to the others
that are named. A request in the repository therefore names only Macs that
receive it immediately.

A person with push access can at most replace or delete a request that has not
been processed yet. A replacement is detected because the answer repeats the
digest of the request. After a deletion, no answer arrives.

## Restrictions on requests

A request does not contain any settings. The other Mac applies the commit that
is named in the request, and only if it is at exactly this commit, has no
uncommitted changes and passes `heimr check`. Changes that were made on that
Mac are not overwritten. Administrator rights are never requested there, even
if `sudo` would grant them without a password.

A request to undo does not name a commit. For each Mac separately, it
identifies the run to be reverted by the time at which that run started. A Mac
refuses it if another run took place later or if the record of its last run
cannot be read. Later runs that earlier requests have already asked this Mac to
revert are not considered, even if a part of them remains.

The restored values are those that this Mac itself recorded before that run,
and the request therefore cannot introduce other values. An entry is not
reverted if the mode, the areas or the domains allowed there would prevent
`apply` from writing it, and a package is kept if its removal may require a
password. In contrast to `heimr undo` in a terminal, the request is refused
while `heimr.toml` cannot be loaded on that Mac.

In mode `settings` the [limits of the agent](agent-security.md) apply,
including its list of domains. Packages, services, default apps, dotfiles,
Terminal profiles and `upgrade` require mode `manage` and a commit signed by a
key from the list of the Mac. For undo, this is the commit at which the Mac
is. At an unsigned commit, `apply` is restricted to the areas of `settings`,
and the remaining entries are listed. A request never changes the browser or
the app for a kind of file, because macOS asks about them on the screen.

In mode `manage`, a request at a signed commit is not restricted by the list
of domains and can write the settings of any app in `heimr.toml`. If the Mac
allows files but no [services](services.md), a new property list for a listed
launch agent is omitted as well, because heimr would load it. The same applies
to an old one that `undo` would restore.

## Who can switch it on

The permission is stored in a file on the Mac that accepts requests. It has to
be granted on that Mac by a person, and `heimr remote allow` and `heimr remote
setup` therefore have no option `--yes`.

The permission belongs to the folder of the repository. If the folder of the
repository of the agent was moved or deleted, `heimr remote off` in any
repository removes the permission of the old folder, as do `heimr remote
setup`, `heimr agent install` and `heimr agent uninstall`. Afterwards a
repository at the old path accepts no requests until they are allowed there
again.

`heimr remote off` is also available if `heimr.toml` cannot be loaded or is
missing. If the repository in the current folder has a permission, this
permission is removed, also from a subfolder. Otherwise the command acts on
the repository that other commands would use and, if there is none, on the one
for which the agent works. heimr shows the repository if it differs from the
one that other commands would use. `heimr remote status` selects the
repository in the same way.

An explicit choice with `--repo`, `--state`, `HEIMR_REPO` or `HEIMR_STATE`
takes precedence.

`heimr remote off` does not change the permission of any other repository. If
the repository in the current folder or the one of the agent still has a
permission, `off` and `status` report this and show the command that removes
it. `off` returns 0 in this case as well, because it has completed its task
for the selected repository. An expired permission is also shown, but it is
not regarded as allowing requests.

If `heimr remote setup` cannot start the agent, it restores the earlier
permission, the earlier limits of the agent and the list of keys whose commits
the agent accepts. The new key is then not trusted for any purpose, and no
commits have been taken from the Git host.

`heimr fleet add` can confirm the permission for several Macs at once. Each of
them accepts this confirmation only over SSH and only for exactly this key and
mode. heimr asks separately for a Mac on which an earlier key would also gain
or lose rights. The same applies if the permission there would lose its list
of areas, or its end after its time has expired. This does not weaken the
protection, since a person who can log in over SSH could switch on remote
control in any case.

Agent forwarding is disabled on this connection, because an administrator of
the other Mac could otherwise use the keys of the user while it is open.

## The answers

Every Mac writes its answer to a separate branch, `heimr/reports/<machine>`,
signed with its report key. This key has to be trusted once. `heimr fleet add`
establishes this trust over SSH, and it can be established later with `heimr
fleet trust Studio`. The fingerprint for the comparison is shown by `heimr
remote status` on the other Mac.

Until then, `heimr fleet status` marks an answer as not trusted. The same
applies to an answer without a valid signature, with a different key, with a
date more than 5 minutes ahead of the clock of the controlling Mac, or older
than one that was seen before.

Each branch contains a single commit that is replaced every time, so that the
repository does not grow. `heimr remote off`, `heimr agent uninstall` and the
expiry of a permission replace the answer with a signed last one, after which
`heimr fleet status` shows that Mac as off. The last answer still contains the
result of the last request. Hence no result is lost if a permission expires
while a request is being carried out.

The deploy keys of the other Macs can also write to these branches. One Mac
could therefore delete the answer of another or restore an old one. Only the
Git host can restrict each Mac to its own branch. heimr cannot prevent such a
change, but it detects and reports it.

An answer that disappears without the signed last one is treated as not
trusted. If remote control was switched off there by an older version of
heimr, `heimr fleet trust` with the same fingerprint restarts the count.

An answer that has not been renewed for 12 hours is marked as stale. With the
usual interval, a Mac sends a new one at least every 6 hours. A stale answer
therefore means that the Mac is offline or that its newer answers are being
withheld. An agent that runs less often states this in its signed answer, and
the limit is then twice its interval plus 6 hours, which is 54 hours for an
agent that runs once a day. After 3 days every answer is stale, regardless of
this statement.

If the agent finds that its branch is missing or points to a commit that it
did not write, it writes its answer again, even if the content is unchanged.

If a branch cannot be fetched, for example because it contains very large
objects, `heimr fleet status` fetches the answers individually and marks only
that Mac. A report also contains the version of macOS, the number of available
updates and the last run that can be reverted, with the changed entries but
without their values. Text from an answer is printed without control
characters, and each line is truncated after 300 characters. The same applies
to the output of a Mac over a direct connection.

## Direct requests over SSH

With `--direct`, a request is sent to the other Mac over SSH instead of
through the repository. Only the transport differs. The request has the same
signature and is verified by the same code. Both transports share the number
and the list of accepted requests, so that a request that arrives on both is
carried out once. The answer is signed with the report key and is accepted
only if it contains the digest of the request that was just sent.

heimr stores this answer. While the report in the repository is older or
missing, `heimr fleet status` shows the stored answer and states this.
Immediately after a direct request, the Mac may not have pushed its new report
yet. If the note persists, either the Mac cannot push, or an old report was
restored by another party.

A request names only Macs to which it is sent regardless of the results on
other Macs. With `--canary`, heimr signs one request for the first Macs and a
second one for the others after the first have succeeded. With
`--max-failures`, it signs one per group of `--parallel` Macs. A Mac that was
held back is therefore not named in any signed request, and the Macs before it
have no request that they could forward to it. The later requests name the same
commit as the first and have higher numbers.

A Mac that is named in a request may still not receive it, because it is
offline or because heimr is stopped before its turn. Another Mac in the same
request could forward it until it expires. A request is valid for the time
given by `--wait`, once for every round of `--parallel` Macs, plus ten
minutes.

The other Mac has a line of the following form in `~/.ssh/authorized_keys`:

```text
restrict,command="/opt/homebrew/bin/heimr --repo /Users/me/mac --state ... remote serve" ssh-ed25519 AAAA... heimr direct Laptop
```

`restrict` excludes a terminal, forwarding and all other functions of SSH.
sshd runs the command in this line regardless of the command that the client
requested, which heimr does not evaluate. `heimr remote serve` reads one
request of at most 512 KiB within ten seconds. If the request passes the
checks, it is given to the agent, which verifies it again and carries it out.

A person who obtains the key for direct requests can open this connection but
cannot have a new request carried out. Without a valid signature, the answer is
an empty refusal. It is identical for a wrong signature, for remote control
that is off, and for an expired permission. Such attempts are not written to
the log of heimr, so that the log cannot be filled in this way, but the
connections are recorded in the system log of macOS.

One connection is read at a time, and one request runs at a time. The holder
of the key can therefore occupy this place, while requests through the
repository still arrive. If the holder can also read the repository and
forwards a request that is waiting there for its commit, this request
continues to wait and is still carried out.

`heimr remote direct on` asks for confirmation in a terminal and has no option
`--yes`. It is available only while remote control is on, and not on a Mac
with `control = true`. The remaining content of `authorized_keys` is not
changed. The command refuses a file or folder that is a symbolic link, a path
that sshd could not read back, and a name or range for `--from` that sshd
would never match. It also refuses a key that already has a separate line,
since SSH could use this line and grant the key more rights than heimr does.

`heimr remote direct off`, `heimr remote off` and `heimr agent uninstall`
remove exactly the lines that heimr wrote. If such a line was modified, or if
another one with the same key was added, it is kept, and its number is
reported. If the line contains no command, the key can start a shell with it,
which is reported as well. `heimr remote direct off` then returns 1. `heimr
remote status` shows which keys may send direct requests, and `heimr doctor
--remote` checks the line, the program in it, Remote Login, and whether
another line contains the same key.

The sending Mac offers this key first, does not use the SSH agent, forwards
nothing and connects only to hosts in `known_hosts`. Afterwards `ssh` also
offers the keys that `~/.ssh/config` specifies for that host. If the other Mac
accepts one of these, it opens an ordinary shell, in which no program called
`heimr-direct-request` exists. heimr then reports that the connection was
accepted with another key, and nothing is run.

## How the other Mac notices a request

While remote control is on, a second LaunchAgent runs `git ls-remote` once a
minute. It starts the agent only for a new, signed request that is intended
for this Mac. `--poll` sets a different interval in seconds, with a minimum
of 30. With `--poll 0` a request waits for the next run of the agent. A direct
request starts the agent immediately.
