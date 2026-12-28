# Dotfiles

heimr keeps copies of files from your home folder in the repository, for example
`~/.zshrc` or the settings of your editor. It copies in both directions and
doesn't use links. A program that replaces its settings file does no harm, and
the files stay if you stop using heimr.

## Add a file

```console
$ heimr files add ~/.zshrc
✓ ~/.zshrc is now managed (files/home/.zshrc).

$ heimr files add ~/bin/hello
✓ ~/bin/hello is now managed (files/home/bin/hello).
```

The folder `files/home` in the repository looks like your home folder. You can
also put a file there by hand. It is then `new`, and `heimr apply files .zshrc`
takes it when you name it.

`heimr files list` shows what is managed and whether this Mac has the same
content:

```console
$ heimr files list
FILE           LAYER   COPY IN THE REPO        SET              THIS MAC
~/.ssh/config  shared  files/home/.ssh/config  mode 600, early  same
~/.zshrc       shared  files/home/.zshrc       —                same
~/bin/hello    shared  files/home/bin/hello    —                same

✓ 3 files managed for this Mac.
```

## Add a whole folder

```console
$ heimr files add ~/.config/nvim
FILE               SIZE  NOTES
init.lua           2 kB
lua/keys.lua  640 bytes
run-tests     312 bytes  executable

left out: .git (Git keeps it for itself)
left out: pack/plugins/vim-go (a Git repository of its own)

~ Add 3 files (3 kB) to shared? y yes, n no (no) y
✓ 3 files of ~/.config/nvim are now managed (files/home/.config/nvim).
```

Each file becomes an entry of its own, so you can edit, capture and remove it
like any other. A file you create in the folder later isn't managed yet. Run the
command again, and heimr offers only what is new. Copies that are in the
repository already stay as they are.

heimr leaves out what doesn't belong there and names it: `.git`, folders that
are clones of their own, caches such as `node_modules`, sockets, links, folders
for keys and what macOS puts into folders. `--exclude` leaves out more. A name
counts anywhere in the folder, with or without a slash at the end. A pattern with
a slash inside or `./` in front counts from the folder. For a name that has a
`*` or `?` in it, put a backslash in front of that character:

```bash
heimr files add ~/.config/nvim --exclude lazy-lock.json --exclude 'lua/tmp/*'
```

If a single file holds a secret or can't be read, nothing is added. heimr lists
all such files and prints the command that leaves them out. One run takes up to
2000 new files or 50 MB.

Some folders are refused as a whole. `~/.ssh`, `~/.gnupg`, `~/.aws`,
`~/.config/gh`, `~/.docker` and `~/.kube` hold keys and logins, what is in a
cache gets made again, and in `~/Library` macOS and the apps keep their own
data. There heimr takes folders such as `~/Library/LaunchAgents`,
`~/Library/KeyBindings` or the one of a single app in
`~/Library/Application Support`. For preferences use [settings](settings.md).

## After you edited a file

Edit the file in your home folder as before. `status` notices, and `diff` shows
the lines:

```console
$ heimr diff files
files ~/.zshrc  capture
  layer  shared all Macs
  repo  files/home/.zshrc
  mac   ~/.zshrc
  @@ -1 +1,2 @@
        alias ll="ls -l"
  mac   export EDITOR=vim

1 entry differs.
```

If two lines differ only in the login of a web address, `diff` hides the login
and says below them that it differs.

`heimr capture files` copies it into the repository. If you edit the copy there
instead, the same entry shows as `apply`, and `heimr apply files` writes it to
your home folder.

When the file changed on both sides, it is a conflict. heimr compares whole
files and doesn't merge them. Name the file to decide:

```bash
heimr apply files .zshrc
heimr capture files .zshrc
```

`apply` takes the copy from the repository, and `capture` takes the file from
this Mac.

## A different file on one Mac

```bash
heimr capture files .zshrc --to here
```

This Mac gets its own copy in `files/machines/Studio/`, and the other Macs keep
the shared one. `heimr files remove ~/.zshrc --to here` deletes the copy again,
and the shared one counts. If your file differs from it, the entry is new, and
`heimr apply files .zshrc` takes the shared copy. A profile can have its own
files too, with `--to profile:work`. One layer can't have a folder where another
one for the same Mac has a file. `heimr files add` refuses that, and
`heimr check` names both copies.

If your file is still the same as the shared copy, write
`heimr capture files .zshrc --to here --move`.

With `--to shared` or a profile, `capture` replaces the copy there and removes
the ones that stand in its way. If one of them isn't in the last commit and
differs from your file, heimr names it and saves nothing.

Often a small second file is enough. Let `~/.zshrc` load `~/.zshrc.local`, and
manage the second one only where you need it.

## Permissions

`ssh` refuses some files that others can read. `--mode` sets the permissions on
every Mac:

```bash
heimr files add ~/.ssh/config --mode 600
```

```toml
[files]
mode = { ".ssh/config" = "600" }
```

If a file in your home folder is readable only by you, `files add` records that
by itself. For all other files heimr looks only at whether they can be executed,
so a script can still be run on the other Macs. A changed mode shows up in
`status` like a changed line.

## Files that others depend on

```bash
heimr files add ~/.ssh/config --mode 600 --early
```

`apply` writes dotfiles before it installs packages, and those marked `--early`
before the others. That helps on a new Mac, when Homebrew or Git needs the SSH
configuration to fetch something.

## Files with a secret in them

Some files hold a token or a password next to ordinary settings. The repository
can keep such a file with a reference in place of the secret, and heimr fills in
the value on each Mac. This example reads the token from 1Password:

```bash
heimr files add ~/.npmrc --secret op://Private/npm/token
```

heimr asks 1Password for the value, looks for it in the file and stores this
copy:

```ini
save-exact=true
//registry.npmjs.org/:_authToken={{secret op://Private/npm/token}}
```

Repeat `--secret` if the file holds more than one secret. In `heimr.toml` the
file is now on a list. Only in the files on that list does `{{secret …}}` mean
anything to heimr:

```toml
[files]
secrets = [".npmrc"]
```

You can also write the reference and the list by hand. There are two kinds of
references:

| Reference | Where the value comes from |
|---|---|
| `op://vault/item/field` | 1Password, through its command line tool `op`. A section can stand between item and field |
| `keychain://service/account` | a password in your macOS keychain |

In an `op://` reference the names take letters, digits, spaces and `-`, `_`,
`.`. Use the ID that 1Password shows for an item if its name has other
characters. In a `keychain://` reference, write other characters in percent
form, so a space becomes `%20`.

`heimr plan` names the references of a file. `heimr apply` reads them right
before it writes the file, and only while you are at the terminal, because
1Password or macOS may ask you first. The file gets the mode 600, or a stricter
one from `files.mode`. The agent and requests from other Macs leave such a file
out. `heimr status` on that Mac and `heimr fleet plan` show that it waits.

heimr writes no secret into a file that lies inside a clone of a repository it
manages, or into one with a second hard link, because the value would show up
in both places.

If a value can't be read, is empty or has a line break, heimr leaves out that
one file and tells you why. That happens when `op` isn't installed or
1Password is locked, for example. On a new Mac the dotfiles come before the
packages, so run `heimr apply files` again once `op` is installed and 1Password
is set up.

### After a password changed

heimr never compares the values themselves. `status` only looks at the text
around them, so it doesn't notice a new password in 1Password. This command
writes the files again, all of them or only the one you name:

```bash
heimr files refresh
heimr files refresh ~/.npmrc
```

`files refresh` and `files add --secret` work only while you are at the
terminal.

`files refresh` leaves a file alone if you edited the rest of it in the
meantime. That includes text you added right next to a value. Move such text to
a line of its own, or delete the file and let `heimr apply files .npmrc` write
it again. If you replaced the value itself by hand, `files refresh` puts the one
from 1Password or the keychain in its place. A variable such as `${NPM_TOKEN}`
or `$token` in the place of the value counts as an edit, so it stays. So does a
command that reads the value, such as `$(op read op://Private/npm/token)`.

### After you edited such a file

`heimr capture files .npmrc` reads the values, puts the references back in their
places and stores the result. It works only while you are at the terminal. It
refuses if a value isn't in the file any more, is missing in one of its places,
has fewer than eight characters, or if another secret is left over. In that case
[replace the reference](#replace-a-reference), or edit the copy in the repository
by hand and run `heimr apply files .npmrc`.

A new line could hold another secret, and heimr can't recognize every password.
In a file with a reference it therefore shows you every line that is new or
changed and asks once whether to store them as they are.

If no secret is in there, answer `y`. Any other answer leaves the file as it is
in the repository. A real secret belongs in 1Password or the keychain, and
`heimr files add ~/.npmrc --secret <reference>` puts its reference into the copy.

With `--yes` heimr doesn't ask and leaves such a file out. `--allow-text` stores
the lines without the question:

```bash
heimr capture files .npmrc --allow-text
```

Neither the answer nor the flag lets a value through that heimr filled in for a
reference, or a [token heimr recognizes](#what-heimr-refuses).

heimr doesn't ask about lines the copy already has, wherever they stand now. It
also stores a line without a question if only the text in the place of a reference
changed and now is a variable such as `$TOKEN`, `${TOKEN}` or `${env:TOKEN}`, a
command such as `$(op read op://Private/npm/token)`, another reference, or anything
at all for a reference listed in [`files.not_secret`](#the-same-value-in-another-place).
If every reference in the copy is listed there, heimr asks nothing.

If the repository has no copy of the file yet, `files add --secret` can't compare
and checks only for [tokens heimr recognizes](#what-heimr-refuses). With `--to` heimr
compares with the copy in that layer, if there is one. Look at `git diff` before you commit.
If you find a secret there, run `heimr files add <file> --secret <reference>`, and
the reference takes its place in the copy.

A value on a line that is new gets the reference as well, and heimr tells you.
Lines the copy already has stay as they are, even if one of them happens to
contain the same text as a secret. Only a reference that you name with `--secret`
and that the copy doesn't have yet goes into them too.

Two references can have the same value. Every line the copy knows then keeps its
own reference, also after you moved it. `capture` refuses if such a value is on a
new or changed line, because heimr can't tell which of the two belongs there.
Write that line into the copy in the repository yourself.

heimr also remembers which values it filled in, as keyed hashes. If one of them
is still in the file and the copy has no reference for it, `capture` refuses.
That can happen after a password changed, or when another Mac took the
reference out of the copy. `heimr apply files .npmrc` then writes the
repository's copy and drops your edits. An item you deleted from 1Password or the
keychain doesn't stop `capture`, as long as the value heimr wrote is gone from the
file.

`heimr diff` shows only those lines of your file that the repository has too. It
counts the others without showing them. Nothing heimr saves or sends contains a
value. If an app keeps the same value in its own settings, `status`, `plan` and
`diff` show it in your terminal like any other setting.

### Replace a reference

Name the new reference if you renamed an item in 1Password or use another one:

```bash
heimr files add ~/.npmrc --secret op://Private/npm-work/token
```

Its value has to be in the file already. References whose values are still there
stay, the others are dropped. With `--to here` only this Mac gets the new
reference, in its own copy:

```bash
heimr files add ~/.npmrc --to here --secret op://Private/npm-mini/token
```

`heimr capture files .npmrc --to here` also leaves out a reference if you
deleted its line or put a variable or a command in its place.

If no reference is left for this Mac, put `"-.npmrc"` into `files.secrets` in the
section of this Mac and store the file with `--plain --to here`. If no Mac needs
the reference any more, take `.npmrc` off `files.secrets` and store the file with
`--plain`.

### The same value in another place

A value heimr filled in stays out of the rest of the repository too. This
matters if you rename `~/.npmrc` or copy its token into `~/.zshrc`. `files add`
and `capture` refuse the other file then, and the message has the command that
puts the reference there as well:

```bash
heimr files add ~/.zshrc --secret op://Private/npm/token
```

heimr looks only at lines the copy in the repository doesn't have yet, and only
for values of at least eight characters. It still knows a value after the file
lost it, for example when you moved the token to another file or changed the
password. The last 500 of these are kept. `capture` and `record` also leave out an
app setting that contains such a value, and `heimr undo` can't bring back an
earlier one, because heimr keeps no copy of it. A value that is stored in another
form, such as Base64, isn't recognized. If you put another text in the place of a
value yourself, heimr keeps that out of other files too, except for fillers such
as `CHANGEME` or `your-token-here`.

`heimr commit` and the [hook](agent-security.md#the-check-before-every-commit)
look for the values once more in the lines you are about to commit.

A login name or a mail address can be a reference too, and you may well need it
in other files. List such a reference in `heimr.toml`:

```toml
[files]
not_secret = ["op://Private/artifactory/username"]
```

heimr still fills it in, but its value may then stand anywhere. Don't list a token
there to get past a refusal, because heimr then stores and commits it wherever it
stands. A profile or a machine takes an entry off again with a `-` in front.

### If heimr can't read its notes

The hashes are in a file next to heimr's state. Only you can read it, and heimr
closes it again if its permissions change. If that file is damaged, heimr
doesn't replace it. `heimr check` tells you where it is, and until it is fixed
`capture` and `files add` refuse files that differ from the repository. The
command from the message puts it aside and runs `heimr files refresh`, which notes
the current values again.

Without the file heimr doesn't know which values it filled in earlier, and
`heimr commit` and the hook stop until you ran `heimr files refresh`. Run it too
after you moved to a new Mac.

### Take a file off the list

Once heimr filled in a value, the file stays private on this Mac, even if
`files.secrets` doesn't list it any more and you edited it. `diff` hides your
lines, and `capture` refuses the file. That ends when heimr writes a copy without
references there. If you want to keep your version instead, take the secrets out
of the file and store it with `--plain`:

```bash
heimr files add ~/.npmrc --plain
```

heimr still refuses if it finds one of the values it filled in.

### Other Macs need heimr 0.4.0

An older heimr doesn't know references and would write `{{secret …}}` into your
home folder as it stands. `files add --secret` therefore sets
[`requires`](upgrading.md#a-minimum-version-for-a-config-repository) to 0.4.0 in
`heimr.toml`, unless it already names a newer version. Set it yourself if you
write the reference by hand. `files add` and `capture` also set it for a login
file whose password is only a variable, such as `_authToken=${NPM_TOKEN}` in
`~/.npmrc`, because an older heimr takes that for a login and refuses the file.

## What heimr refuses

Secrets don't belong in the repository, even in a private one:

```console
$ heimr files add ~/.netrc
× /Users/me/.netrc holds logins for servers (netrc)
  secrets do not belong in the repository; `heimr files add ~/.netrc --secret
  <reference>` puts a reference in their place
```

The same goes for private keys, for login files such as `~/.aws/credentials` and
for every file that contains a token heimr recognizes. `heimr check` and the
hook before each commit look for them again. The hook reads the files as they are
staged, so a token you removed from the file but not from the commit is found as
well. A login file is fine once every password in it is a
[reference](#files-with-a-secret-in-them). In `~/.aws/credentials` the access key
ID needs one too. In `~/.npmrc` and other files heimr knows by their fields, a
value that is only a variable, such as `_authToken=${NPM_TOKEN}`, or a command is
fine too.

`heimr capture` only looks at files the repository already has. If one of them
is `new` on this Mac and lies in a folder such as `.ssh`, `.gnupg`, `.aws`,
`.config/gh`, `.docker`, `.kube` or `Library/Keychains`, `--all` leaves it out.
You can still take it by its name, as in `heimr capture '~/.ssh/config'`.

A symbolic link is refused too, unless you add
[`--follow`](#links-in-your-home-folder).

In the repository, heimr skips a link to a folder and every link that leads out
of the repository or into `.git`. `heimr check` names them.

## Links in your home folder

Other dotfile managers keep the files in a folder of their own and put links to
them into your home folder. `--follow` stores what such a link points at:

```console
$ heimr files add ~/.zshrc --follow
✓ ~/.zshrc is now managed (files/home/.zshrc).
  ("heimr apply files ~/.zshrc" puts a file where the link is)
```

The link stays until you name the file. `apply` then puts a file in its place,
and what the link pointed at stays where it is:

```console
$ heimr apply files ~/.zshrc
AREA   ENTRY     CHANGE
files  ~/.zshrc  write ~/.zshrc from files/home/.zshrc, in place of a link to ~/dotfiles/zshrc

~ Apply 1 change? y yes, n no (no) y
files: 1 change
~/.zshrc was a link to ~/dotfiles/zshrc, and that file is still there

✓ Applied 1 of 1.
```

`heimr undo` brings the link back. On another Mac with such a link nothing
happens as long as both have the same content. Once they differ, `apply` puts the
file there as well. It does that only while you are at the terminal, so the agent
and requests from other Macs leave a link alone and say so.

With a folder, `--follow` takes every link to a file in it. Links to folders
stay out, and so do links that lead out of your home folder. If the folder you
name is a link itself, heimr stores the files but doesn't replace the link, since
there may be more behind it. Remove the link yourself and let heimr write the
files. `rm` without a slash at the end takes only the link:

```bash
heimr files add ~/.config/nvim --follow
rm ~/.config/nvim
heimr apply files ~/.config/nvim --all
```

`--all` takes every file in the folder you named. The same command puts files in
place of the links in a folder you added with `--follow`.

[Coming from another tool](coming-from.md) has the whole way over from stow,
chezmoi or a bare repository.

## Stop managing a file

```console
$ heimr files remove ~/bin/hello
the file on this Mac stays as it is
~/bin/hello is no longer managed

✓ Removed files/home/bin/hello.
```

With `--delete` the file on this Mac goes to the Trash as well. heimr does that
only while the file is the stored copy. If you changed it here since, it stays
and nothing happens; look at the difference, then add `--force` to move it all
the same. If another layer still provides the file for this Mac, `--delete` does
nothing either, because the next `heimr apply` would write it again.

With a folder, `heimr files remove ~/.config/nvim` takes out every file heimr
manages in it. It lists them and asks first, and `--yes` skips the question. With
`--delete`, one file that differs from its copy keeps the whole folder where it
is, here and in the repository.

The copy in the repository may hold something that neither the last commit nor
the file on this Mac has, for example after you edited it there. heimr names such
copies, asks before it removes them, also with a single file, and moves them to
the Trash. The other copies are deleted. Git has them, or the file on this Mac
is the same.

If the file in your home folder is a link to the copy in the repository, heimr
removes nothing, because the link would then lead nowhere. Run
`heimr apply files ~/bin/hello` first, which puts a file there. If another file
heimr manages is a link to that copy, heimr removes the copy and names the link.
It doesn't know about links from anywhere else.

heimr deletes nothing on another Mac. The Macs that shared the file keep it, and
once they have the new commit they no longer manage it.
