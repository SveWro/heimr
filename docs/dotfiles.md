# Dotfiles

heimr stores copies of files from the home folder in the repository, for
example of `~/.zshrc` or of the settings of an editor. The files are copied in
both directions, and no links are used. Hence a program may replace its
settings file without breaking the synchronization, and the files remain in
place if heimr is no longer used.

## Add a file

```console
$ heimr files add ~/.zshrc
✓ ~/.zshrc is now managed (files/home/.zshrc).

$ heimr files add ~/bin/hello
✓ ~/bin/hello is now managed (files/home/bin/hello).
```

The folder `files/home` in the repository has the same structure as the home
folder. A file can also be placed there by hand. It is then `new` and is
applied by naming it, as in `heimr apply files .zshrc`.

`heimr files list` shows the managed files and whether their content is the
same on this Mac:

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

Each file becomes a separate entry and can be edited, captured and removed
individually. A file that is created in the folder later is not managed
automatically. If the command is run again, heimr offers only the new files.
Copies that are already in the repository are not changed.

heimr omits and lists everything that is not suitable for the repository:
`.git`, folders that are separate clones, caches such as `node_modules`,
sockets, links, folders for keys, and files that macOS creates in folders.
Further files are excluded with `--exclude`. A name matches anywhere in the
folder, with or without a trailing slash. A pattern with a slash inside it or
with a leading `./` is relative to the folder. If a name contains `*` or `?`,
this character has to be preceded by a backslash:

```bash
heimr files add ~/.config/nvim --exclude lazy-lock.json --exclude 'lua/tmp/*'
```

If a single file contains a secret or cannot be read, nothing is added. heimr
lists all such files and prints the command that excludes them. One run
accepts up to 2000 new files or 50 MB.

Some folders are refused as a whole. `~/.ssh`, `~/.gnupg`, `~/.aws`,
`~/.config/gh`, `~/.docker` and `~/.kube` contain keys and logins. Caches are
refused because their contents are generated again, and most of `~/Library`
because it contains the internal data of macOS and the apps. heimr accepts only
certain folders in it, such as `~/Library/LaunchAgents`,
`~/Library/KeyBindings` or the folder of a single app in `~/Library/Application
Support`. Preferences are managed as [settings](settings.md).

## Changes to a file

The file is edited in the home folder as before. The change is reported by
`status`, and the changed lines are shown by `diff`:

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
and states below the lines that it differs.

`heimr capture files` copies the file into the repository. If the copy in the
repository is edited instead, the same entry is shown as `apply`, and `heimr
apply files` writes it to the home folder.

If the file has changed on both sides, this is a conflict. heimr compares
whole files and does not merge them. The conflict is resolved by naming the
file:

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

This Mac then has a separate copy in `files/machines/Studio/`, while the other
Macs keep the shared one. `heimr files remove ~/.zshrc --to here` deletes this
copy, and the shared one then applies here again. If the file on this Mac
differs from the shared copy, the entry is new, and `heimr apply files .zshrc`
takes the shared copy.

A profile can have separate files as well, with `--to profile:work`. A layer
cannot contain a folder where another layer of the same Mac contains a file.
`heimr files add` refuses this, and `heimr check` reports both copies.

If the file is still equal to the shared copy, the separate copy is created
with `heimr capture files .zshrc --to here --move`.

With `--to shared` or a profile, `capture` replaces the copy in this layer and
removes those copies that would take precedence over it. If one of them is not
in the last commit and differs from the file, heimr reports it and stores
nothing.

In many cases a second, small file is sufficient. For example, `~/.zshrc` can
load `~/.zshrc.local`, and the second file is managed only on the Macs that
require it.

## Permissions

`ssh` refuses some files that other users can read. The permissions are set on
every Mac with `--mode`:

```bash
heimr files add ~/.ssh/config --mode 600
```

```toml
[files]
mode = { ".ssh/config" = "600" }
```

If a file in the home folder can be read only by its owner, `files add`
records this automatically. For all other files only the executable bit is
considered, so that scripts remain executable on the other Macs. A changed
mode is shown by `status` in the same way as changed content.

## Files that others depend on

```bash
heimr files add ~/.ssh/config --mode 600 --early
```

`apply` writes dotfiles before it installs packages, and those marked with
`--early` before the other dotfiles. This is relevant on a new Mac if Homebrew
or Git requires the SSH configuration to fetch something.

## Files with a secret in them

Some files contain a token or a password in addition to ordinary settings.
Such a file can be stored in the repository with a reference instead of the
secret, and heimr inserts the value on each Mac. In the following example the
token is read from 1Password:

```bash
heimr files add ~/.npmrc --secret op://Private/npm/token
```

heimr requests the value from 1Password, searches for it in the file and
stores the following copy:

```ini
save-exact=true
//registry.npmjs.org/:_authToken={{secret op://Private/npm/token}}
```

If the file contains more than one secret, `--secret` is repeated. In either
case heimr adds the file to a list in `heimr.toml`. It interprets `{{secret
…}}` only in the files on this list:

```toml
[files]
secrets = [".npmrc"]
```

The reference and the list can also be written by hand. Two kinds of
references are supported:

| Reference | Source of the value |
|---|---|
| `op://vault/item/field` | 1Password, through its command-line tool `op`. A section can be given between item and field |
| `keychain://service/account` | a password in the macOS keychain |

In an `op://` reference the names may contain letters, digits, spaces and `-`,
`_`, `.`. If the name of an item contains other characters, the ID that
1Password shows for it has to be used. In a `keychain://` reference other
characters are percent-encoded, so that a space is written as `%20`.

`heimr plan` lists the references of a file. `heimr apply` reads them
immediately before it writes the file, and only during an interactive session
in a terminal, because 1Password or macOS may ask for confirmation. The file
receives the mode 600, or a stricter one from `files.mode`. The agent and
requests from other Macs omit such a file. Its pending state is shown by
`heimr status` on that Mac and by `heimr fleet plan`.

heimr does not write a secret into a file that is located in a clone of a
repository it manages, or into a file with a second hard link, because the
value would then also be present in the other place.

If a value cannot be read, is empty or contains a line break, only this file
is omitted, and the reason is shown. This is the case, for example, if `op` is
not installed or 1Password is locked. On a new Mac the dotfiles are written
before the packages are installed. Therefore `heimr apply files` has to be run
again once `op` has been installed and 1Password has been set up.

### After a password changed

heimr never compares the values themselves. `status` considers only the text
around them and therefore does not detect a new password in 1Password. The
following commands write the files again, either all of them or a single one:

```bash
heimr files refresh
heimr files refresh ~/.npmrc
```

`files refresh` and `files add --secret` are available only during an
interactive session in a terminal.

`files refresh` does not change a file whose remaining content was edited in
the meantime. This includes text that was added directly next to a value. Such
text has to be moved to a separate line, or the file has to be deleted and
written again with `heimr apply files .npmrc`.

If the value itself was replaced by hand, `files refresh` restores the one
from 1Password or the keychain. A variable such as `${NPM_TOKEN}` or `$token`
in the place of the value counts as an edit and is therefore kept. The same
applies to a command that reads the value, such as `$(op read
op://Private/npm/token)`.

### Changes to a file with a reference

`heimr capture files .npmrc` reads the values, restores the references in
their places and stores the result. It is available only during an interactive
session in a terminal. The command refuses the file if a value is no longer
present, is missing in one of its places or has fewer than eight characters,
or if another secret remains. In this case the user can [replace the
reference](#replace-a-reference), or edit the copy in the repository by hand
and run `heimr apply files .npmrc`.

A new line could contain another secret, and heimr cannot recognize every
password. In a file with a reference, it therefore shows every new or changed
line and asks once whether these lines should be stored without modification.

If they contain no secret, the question is answered with `y`. With any other
answer the file in the repository remains unchanged. An actual secret should
be stored in 1Password or the keychain, and its reference is inserted into the
copy with `heimr files add ~/.npmrc --secret <reference>`.

With `--yes` no question is asked, and such a file is omitted. With
`--allow-text` the lines are stored without the question:

```bash
heimr capture files .npmrc --allow-text
```

Neither the answer nor the option permits a value that heimr inserted for a
reference, or a [token that heimr recognizes](#what-heimr-refuses).

No question is asked for lines that the copy already contains, regardless of
their position. The same holds for a line in which only the text in the place
of a reference has changed, if this text is now one of the following: a
variable such as `$TOKEN`, `${TOKEN}` or `${env:TOKEN}`, a command such as
`$(op read op://Private/npm/token)`, or another reference. For a reference
listed in [`files.not_secret`](#the-same-value-in-another-place), any text is
accepted. If every reference in the copy is listed there, no question is asked
at all.

If the repository does not contain a copy of the file yet, `files add --secret`
has no basis for a comparison and checks only for [tokens that heimr
recognizes](#what-heimr-refuses). With `--to` the copy in the given layer is
used for the comparison, if there is one. The output of `git diff` should be
examined before the commit. If it shows a secret, `heimr files add <file>
--secret <reference>` puts the reference in its place in the copy.

heimr replaces a value on a new line with the reference as well and reports
this. Lines that the copy already contains are kept unchanged, even if one of
them happens to contain the same text as a secret. The only exception is a
reference that is given with `--secret` and that the copy does not contain yet,
which is inserted into these lines too.

Two references can have the same value. In this case every line that the copy
already contains keeps its reference, even after it has been moved. If such a
value is on a new or changed line, `capture` refuses the file, because heimr
cannot determine which of the two references belongs there. This line has to be
added to the copy in the repository by hand.

heimr also stores keyed hashes of the values it has inserted. If one of these
values is still in the file while the copy has no reference for it, `capture`
refuses the file. This can occur after a password was changed, or if another
Mac removed the reference from the copy. `heimr apply files .npmrc` then
writes the copy from the repository and discards the local edits. An item that
was deleted from 1Password or the keychain does not prevent `capture`,
provided that the value written by heimr is no longer in the file.

`heimr diff` shows only those lines of the file that the repository contains
as well, and states the number of the others. None of the data that heimr
stores or sends contains a value. However, if an app stores the same value in
its own settings, `status`, `plan` and `diff` show it in the terminal like any
other setting.

### Replace a reference

If an item was renamed in 1Password, or if another item should be used, the
new reference is given as follows:

```bash
heimr files add ~/.npmrc --secret op://Private/npm-work/token
```

Its value has to be in the file already. References whose values are still
present are kept, and the others are removed. With `--to here` only this Mac
uses the new reference, in a separate copy:

```bash
heimr files add ~/.npmrc --to here --secret op://Private/npm-mini/token
```

`heimr capture files .npmrc --to here` also removes a reference if its line
was deleted, or if a variable or a command was written in its place.

If no reference remains for this Mac, `"-.npmrc"` has to be added by hand to
`files.secrets` in the section of this Mac, and the file has to be stored with
`--plain --to here`. If no Mac requires the reference any longer, `.npmrc` has
to be removed from `files.secrets` by hand, and the file has to be stored with
`--plain`.

### The same value in another place

A value that heimr has inserted is also kept out of all other files in the
repository. This is relevant if `~/.npmrc` is renamed or its token is copied
into `~/.zshrc`. `files add` and `capture` then refuse the other file, and the
message contains the command that inserts the reference there as well:

```bash
heimr files add ~/.zshrc --secret op://Private/npm/token
```

Only lines that the copy in the repository does not contain yet, and only
values of at least eight characters, are examined. A value is still recognized
after it has been removed from the file, for example if the token was moved to
another file or the password was changed. The last 500 of these values are
kept. `capture` and `record` also omit an app setting that contains such a
value, and `heimr undo` cannot restore an earlier one, because heimr keeps no
copy of it.

A value that is stored in another form, such as Base64, is not recognized. If
the user replaced a value with another text, heimr keeps this text out of
other files as well, except for placeholders such as `CHANGEME` or
`your-token-here`.

`heimr commit` and the [hook](agent-security.md#the-check-before-every-commit)
examine the lines to be committed for these values once more.

A login name or a mail address can be a reference too, and the same text may be
required in other files. Such a reference has to be listed in `heimr.toml` by
hand:

```toml
[files]
not_secret = ["op://Private/artifactory/username"]
```

heimr still inserts its value, but the value may then appear in any file. A
token should never be listed there merely to circumvent a refusal, because
heimr would then store and commit it wherever it appears. In a profile or in
the section of a Mac, an entry is removed again with a leading `-`.

### If the stored hashes cannot be read

The hashes are stored in a file next to the state of heimr. Only the user can
read this file, and heimr restores this restriction if the permissions change.
If the file is damaged, heimr does not replace it, and `heimr check` shows its
location. Until it is repaired, `capture` and `files add` refuse files that
differ from the repository. The command given in the message moves the damaged
file aside and runs `heimr files refresh`, which records the current values
again.

Without this file, heimr has no record of the values it has inserted before,
and `heimr commit` and the hook stop until `heimr files refresh` has been run.
This command is also required after the move to a new Mac.

### Take a file off the list

Once heimr has inserted a value, the file is treated as private on this Mac,
even if it is no longer listed in `files.secrets` and has been edited. `diff`
hides its lines, and `capture` refuses it. This ends when heimr writes a copy
without references to the same place. To keep the local version instead, the
secrets have to be removed from the file before it is stored with `--plain`:

```bash
heimr files add ~/.npmrc --plain
```

The file is still refused if it contains one of the values that heimr has
inserted.

### Other Macs need heimr 0.4.0

An older version of heimr does not support references and would write `{{secret
…}}` into the home folder literally. `files add --secret` therefore sets
[`requires`](upgrading.md#a-minimum-version-for-a-config-repository) to 0.4.0
in `heimr.toml`, unless a newer version is already given. If the reference is
written by hand, `requires` has to be set by hand as well. `files add` and
`capture` also set it for a login file whose password is only a variable, such
as `_authToken=${NPM_TOKEN}` in `~/.npmrc`, because an older version interprets
it as a login and refuses the file.

## What heimr refuses

Secrets should not be stored in the repository, even if it is private. heimr
therefore refuses files that contain them:

```console
$ heimr files add ~/.netrc
× /Users/me/.netrc holds logins for servers (netrc)
  secrets do not belong in the repository; `heimr files add ~/.netrc --secret
  <reference>` puts a reference in their place
```

The same applies to private keys, to login files such as `~/.aws/credentials`,
and to every file with a token that heimr recognizes. `heimr check` and the
hook before each commit search for them again. The hook reads the staged
version of the files, so that a token is also found if it was removed from the
file but not from the commit.

A login file is accepted once every password in it is a
[reference](#files-with-a-secret-in-them). In `~/.aws/credentials`, the access
key ID requires a reference as well. In `~/.npmrc` and other files whose fields
are known to heimr, a value that consists only of a command or of a variable,
such as `_authToken=${NPM_TOKEN}`, is accepted as well.

`heimr capture` considers only files that are already in the repository. If
one of them is `new` on this Mac and is located in a folder such as `.ssh`,
`.gnupg`, `.aws`, `.config/gh`, `.docker`, `.kube` or `Library/Keychains`,
`--all` omits it. It can still be captured by name, as in `heimr capture
'~/.ssh/config'`.

A symbolic link is refused as well, unless
[`--follow`](#links-in-the-home-folder) is given.

In the repository itself, heimr skips links to folders and all links that lead
out of the repository or into `.git`. They are listed by `heimr check`.

## Links in the home folder

Other dotfile managers store the files in a separate folder and create links
to them in the home folder. With `--follow`, heimr stores the file to which
such a link points:

```console
$ heimr files add ~/.zshrc --follow
✓ ~/.zshrc is now managed (files/home/.zshrc).
  ("heimr apply files ~/.zshrc" puts a file where the link is)
```

The link is kept until the file is named. `apply` then replaces it with a
file, and the target of the link is not changed:

```console
$ heimr apply files ~/.zshrc
AREA   ENTRY     CHANGE
files  ~/.zshrc  write ~/.zshrc from files/home/.zshrc, in place of a link to ~/dotfiles/zshrc

~ Apply 1 change? y yes, n no (no) y
files: 1 change
~/.zshrc was a link to ~/dotfiles/zshrc, and that file is still there

✓ Applied 1 of 1.
```

`heimr undo` restores the link. On another Mac with such a link, nothing is
changed as long as the content is the same. Once it differs, `apply` replaces
the link there as well. This is done only during an interactive session in a
terminal. The agent and requests from other Macs leave a link unchanged and
report this.

For a folder, `--follow` includes every link to a file in it. Links to folders
and links that lead out of the home folder are omitted. If the given folder is
a link itself, heimr stores the files but does not replace the link, since its
target may contain further files. The link then has to be removed by hand
before heimr writes the files. `rm` without a trailing slash removes only the
link:

```bash
heimr files add ~/.config/nvim --follow
rm ~/.config/nvim
heimr apply files ~/.config/nvim --all
```

`--all` includes every file in the given folder. The same command replaces the
links in a folder that was added with `--follow`.

The complete transfer from stow, chezmoi or a bare repository is described in
[Coming from another tool](coming-from.md).

## Stop managing a file

```console
$ heimr files remove ~/bin/hello
the file on this Mac remains unchanged
~/bin/hello is no longer managed

✓ Removed files/home/bin/hello.
```

With `--delete` the file on this Mac is moved to the Trash as well. This is
done only if the file is equal to the stored copy. If it was changed on this
Mac, nothing happens. The difference should then be examined, and `--force`
moves the file regardless. If another layer still provides the file for this
Mac, `--delete` has no effect either, because the next `heimr apply` would
write it again.

For a folder, `heimr files remove ~/.config/nvim` removes every managed file in
it. The files are listed before heimr asks for confirmation, which is skipped
with `--yes`. With `--delete`, a single file that differs from its copy
prevents the removal of the whole folder, both on this Mac and in the
repository.

The copy in the repository may have content that is neither in the last commit
nor in the file on this Mac, for example after it was edited there. heimr
lists such copies, asks before it removes them, even in the case of a single
file, and moves them to the Trash. All other copies are deleted, since their
content is available from Git or from the file on this Mac.

If the file in the home folder is a link to the copy in the repository,
nothing is removed, because the link would then have no target. In this case
`heimr apply files ~/bin/hello` has to be run first, which replaces the link
with a file. If another managed file is a link to that copy, heimr removes the
copy and reports the link. Links from other locations are not detected.

Nothing is deleted on other Macs. The Macs that shared the file keep it, and
they no longer manage it once they have received the new commit.
