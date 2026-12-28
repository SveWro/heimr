# Remote control security

A request counts only with a signature the other Mac trusts. Push access to the
repository isn't enough to send one.

## The keys

| Key | Where it is | What it does | What it asks for |
|---|---|---|---|
| your key for requests, for example in Secretive | on the Mac you send from; the others have its public half | signs requests | Touch ID for each request with a key in Secretive; a key file asks for its passphrase, or for nothing if it has none |
| the agent's Git key, a file | on each Mac that takes requests; its public half is a deploy key on the Git host | fetches requests and pushes answers | nothing |
| the report key, a file | on each Mac that takes requests; you trust its fingerprint | signs answers | nothing |
| the key for direct requests, a file, only with `--direct` | on the Mac you send from; the others have its public half in `~/.ssh/authorized_keys` | opens the connection for a request | nothing |

A Mac that only takes requests has no key to send any. If it is stolen, it can't
send requests to the others. Its deploy key can still write to the repository,
so [keep deploy keys off the main
branch](agent-security.md#protect-the-branch-on-your-git-host).

The files have no passphrase, because nobody is there to type it. They are
in `~/Library/Application Support/heimr`, and heimr keeps them out of Time
Machine. A copy of that folder includes them, and so does one that Migration
Assistant makes.

## What a Mac checks before it obeys

A request names the target Macs, the command, the commit, an expiry and a
number. It is signed with `ssh-keygen -Y sign` in the namespace `heimr-request`,
and the other Mac checks the signature with macOS's own `/usr/bin/ssh-keygen`
before it acts on anything in it. The answer to a request without a valid
signature repeats only its number and its digest. A Mac refuses a request

- that is meant for another Mac,
- that its mode doesn't cover,
- that has expired,
- that it has seen before, or that is older than the last one,
- with a number from the future, or
- that was signed more than 5 minutes before remote control was switched on.

The 5 minutes are there because the clocks of two Macs can differ. If a key you
allow sent a request to this Mac just before you switched remote control on, that
request still runs.

The number comes from the clock of the sending Mac. A request with a valid
signature that is meant for this Mac uses up its number, even when the Mac then
refuses it because of its mode or its age. An old request that someone kept
can't run after a newer one, with one exception. An `apply` or `upgrade` from
the repository can be waiting for its commit, after the Mac has checked it. It
still runs, once, after newer requests over SSH. It ends when a newer request
takes its place in the repository, or when the Mac accepts a newer `apply`,
`upgrade` or `undo` over SSH. The log on that Mac names a request that ended
this way. It also ends ten minutes after it was signed, if the commit hasn't
arrived by then. The Mac then refuses it and says why.

Requests without a valid signature, for another Mac or with a number from the
future use up nothing. One with a number from the future stays refused until it
expires. A request is marked as taken before it runs and never runs twice.

If the clock of a Mac was ahead when remote control was switched on there, that
Mac refuses every request until its clock gets to that time, and says so.
`heimr remote setup` on that Mac starts the count again from the clock, but never
below a request it has already taken.

Every Mac a request names can read it and pass it on to the others it names. A
request in the repository therefore names only Macs that get it at once.

Someone with push access can at most replace or delete a request that is still
waiting. If it was replaced, you find out because the answer repeats the digest
of the request. If it was deleted, no answer comes.

## What a request can't do

A request sends no settings. The other Mac applies the commit it names, and only
if it is at exactly that commit, has no uncommitted changes and passes
`heimr check`. Changes someone made on that Mac stay. Nothing asks for
administrator rights there, not even when `sudo` would answer without a
password.

A request to undo names no commit. It names the run it takes back, by the time
that run started, for each Mac separately. A Mac refuses it when another run came
later or when it can't read the record of its last run. Later runs that requests
have already asked it to take back don't count, even if something of them is
left. What comes back is what
this Mac itself recorded before that run, so the request can't bring in values of
its own. An entry stays when the mode, the areas or the domains allowed there
would keep `apply` from writing it, and a package stays when its removal may ask
for a password. Unlike `heimr undo` in a terminal, the request is refused while
`heimr.toml` doesn't load on that Mac.

In mode `settings` the [limits of the agent](agent-security.md) apply, including
its list of domains. Packages, services, default apps, dotfiles, Terminal
profiles and `upgrade` need mode `manage` and a commit signed by a key from the
Mac's own list. For undo it is the commit that Mac is at. At an unsigned commit,
`apply` does only what `settings` covers and lists the rest. A request never
changes the browser or the app for a kind of file, because macOS asks about them
at the screen. In mode `manage`, the list of domains doesn't limit a request at
a signed commit. Such a request can write the settings of any app in
`heimr.toml`. If the Mac allows files but no [services](services.md), a new
property list for a launch agent on the list is left out as well, because heimr
would load it. The same goes for an old one that `undo` would bring back.

## Who can switch it on

The permission is a file on the Mac that takes requests. Someone has to switch
it on there, because `heimr remote allow` and `heimr remote setup` have no
`--yes`.

The permission belongs to the folder of the repository. When the folder of the
agent's repository was moved or deleted, `heimr remote off` in any repository
removes the permission of the old folder. So do `heimr remote setup`,
`heimr agent install` and `heimr agent uninstall`. After that, a repository at
the old path takes no requests until someone switches it on there.

`heimr remote off` works while `heimr.toml` doesn't load or is missing, too. If
the repository you stand in has a permission, `off` removes that one, also from
a subfolder. Otherwise it acts on the repository other commands would take, and
where there is none, on the one the agent works for. heimr names the repository
when it isn't the one other commands would take. `heimr remote status` chooses
the same way.

With `--repo`, `--state`, `HEIMR_REPO` or `HEIMR_STATE` your choice counts.

`heimr remote off` leaves the permission of any other repository alone. If the
repository you stand in or the one the agent works for still has one, `off` and
`status` say so and name the command that removes it. `off` returns 0 then too,
because it is done with the repository it acted on. A permission that has run out
is named as well, but it doesn't count as allowing requests.

If `heimr remote setup` can't start the agent, it puts back the earlier
permission, the earlier limits of the agent and the list of keys whose commits
the agent takes. The new key isn't trusted for anything then, and heimr hasn't
taken any commits from the Git host.

`heimr fleet add` can answer for several Macs at once. Each of them takes that
answer only over SSH and only for exactly this key and mode. If an earlier key
would get more rights there as well, or lose some, heimr asks again for that
Mac. It also asks when the permission there would lose its list of areas, or its
end after its time ran out. Someone who can log in over SSH could switch remote
control on anyway.

Agent forwarding is off on that connection, because an administrator of the
other Mac could use your keys while it is open.

## The answers

Every Mac writes its answer to a branch of its own, `heimr/reports/<machine>`,
signed with its report key. You have to trust that key once. `heimr fleet add`
does it over SSH, and `heimr fleet trust Studio` later. `heimr remote status` on
the other Mac shows the fingerprint to compare.

Until then, `heimr fleet status` marks an answer as not trusted. The same
happens to one without a valid signature, with another key, dated more than 5
minutes ahead of your Mac's clock or older than one you have already seen.

Each branch has a single commit that is replaced every time, so the repository
doesn't grow. `heimr remote off`, `heimr agent uninstall` and a permission that
runs out replace the answer with a signed last one, and `heimr fleet status`
shows that Mac as off. The last one still names the result of the last request,
so nothing is lost when a permission runs out while a request is carried out.

The deploy keys of the other Macs can write these branches too, and one Mac could
delete the answer of another or keep showing an old one. Only the Git host can
limit each Mac to its own branch. heimr can't stop such a change, but it shows
it.

An answer that disappears without the signed last one counts as not trusted. If
an older heimr switched remote control off there, `heimr fleet trust` with the
same fingerprint starts the count again.

An answer that hasn't been renewed for 12 hours is marked as stale. With the
usual interval, a Mac sends a new one at least every 6 hours, so that Mac is
offline or someone is holding its newer answers back. An agent that runs less
often says so in its signed answer and gets twice its interval and 6 hours more,
which is 54 hours for one that runs once a day. After 3 days every answer is
stale, whatever it says.

When the agent finds its branch gone or pointing at a commit it didn't write, it
writes its answer again, even when nothing in it changed.

If one branch can't be fetched, for example because it holds very large objects,
`heimr fleet status` fetches the answers one by one and marks only that Mac. A
report also names the version of macOS, the number of waiting updates and the
last run that can be undone, with the entries it changed but not their values.
Text from an answer reaches the terminal without control
characters, and each line is cut after 300 characters. The same goes for what a
Mac says over a direct connection.

## Direct requests over SSH

With `--direct`, a request goes to the other Mac over SSH and not through the
repository. Only the way is different. The request has the same signature, and
the same code checks it. Both ways share the number and the list of requests
already taken, so one that arrives on both runs once. The answer is signed with
the report key, and your Mac accepts it only if it names the digest of the
request it has just sent. heimr keeps that answer. While the report in the
repository is older or missing, `heimr fleet status` shows the kept answer and
says so. Right after a direct request, the Mac may not have pushed its new
report yet. If the note stays, the Mac can't push, or someone put an old report
back.

A request names only the Macs that nothing can keep from getting it. With
`--canary`, heimr signs one request for the first Macs, and a second one for the
rest when the first have succeeded. With `--max-failures`, it signs one per group
of `--parallel` Macs. A Mac that was held back is in no signed request, so the
Macs before it have nothing they could pass on to it. The later requests name the
same commit as the first and have higher numbers.

A Mac named in a request may still miss it, because it is offline or because you
stop heimr before its turn. Another Mac in the same request could pass it on
until it expires. A request is valid for the time from `--wait`, once for every
round of `--parallel` Macs, and ten minutes more.

The other Mac has a line like this in `~/.ssh/authorized_keys`:

```text
restrict,command="/opt/homebrew/bin/heimr --repo /Users/me/mac --state ... remote serve" ssh-ed25519 AAAA... heimr direct Laptop
```

`restrict` rules out a terminal, forwarding and everything else SSH offers. sshd
runs the command in the line, whatever the caller asked for, and heimr doesn't
look at what that was. `heimr remote serve` reads one request of at most 512 KiB
and gives the caller ten seconds for it. If the request passes the checks, it
goes to the agent, and the agent checks it again and runs it.

Someone who steals the key for direct requests can open that connection and
nothing more. Without a valid signature, the answer is an empty refusal. It looks
the same whether the signature is wrong, remote control is off or the permission
has run out. Such attempts aren't written to heimr's log, so nobody can fill it
that way; the system log of macOS has the connections. One connection is read at
a time and one request runs at a time. The holder of the key can keep that place
busy, but requests through the repository still arrive. If the holder can also
read the repository and passes on a request that waits there for its commit, it
goes on waiting there and still runs.

`heimr remote direct on` asks in a terminal and has no `--yes`. It works only
while remote control is on, and not on a Mac with `control = true`. It keeps
everything else in `authorized_keys` as it is, and it refuses a file or folder
that is a symbolic link, a path that sshd couldn't read back, a name or range for
`--from` that sshd would never match, and a key that already has a line of its
own there. SSH could go by that line and give the key more than heimr does.

`heimr remote direct off`, `heimr remote off` and `heimr agent uninstall` remove
exactly the lines heimr wrote. If someone changed such a line or added another
one with the same key, it stays, and heimr names its number. If the line has no
command, the key can start a shell with it, and heimr says that too. `heimr
remote direct off` returns 1 then. `heimr remote status` shows who may send
direct requests, and `heimr doctor --remote` checks the line, the program in it,
Remote Login and whether another line has the same key.

heimr on your Mac offers this key first, doesn't ask your SSH agent, forwards
nothing and connects only to hosts in `known_hosts`. After it, `ssh` also offers
the keys that `~/.ssh/config` names for that host. If the other Mac takes one of
those, it opens an ordinary shell and finds no program called
`heimr-direct-request` there. heimr then says that another key let it in, and
nothing runs.

## How the other Mac notices a request

While remote control is on, a second LaunchAgent runs `git ls-remote` once a
minute. It starts the agent only for a new, signed request that is meant for
this Mac. `--poll` sets another interval in seconds, 30 at the least. With
`--poll 0` a request waits for the next run of the agent. A direct request starts
the agent at once.
