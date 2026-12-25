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
also put a file there by hand. Folders aren't added as a whole, so name the
files in them one by one.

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

`heimr capture files` copies it into the repository. If you edit the copy there
instead, the same entry shows as `apply`, and `heimr apply files` writes it to
your home folder.

When the file changed on both sides, it is a conflict. heimr compares whole
files and doesn't merge them. Name the file to decide:

```bash
heimr apply files .zshrc     # take the copy from the repository
heimr capture files .zshrc   # take the file from this Mac
```

## A different file on one Mac

```bash
heimr capture files .zshrc --to here
```

This Mac gets its own copy in `files/machines/Studio/`, and the other Macs keep
the shared one. `heimr files remove ~/.zshrc --to here` deletes the copy again,
and the shared one counts. A profile can have its own files too, with
`--to profile:work`.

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

## What heimr refuses

Secrets don't belong in the repository, even in a private one:

```console
$ heimr files add ~/.netrc
× /Users/me/.netrc holds logins for servers (netrc)
  secrets do not belong in the repository
```

The same goes for private keys, for login files such as `~/.aws/credentials` and
for every file that contains a token heimr recognizes. `heimr check` and the
hook before each commit look for them again.

`heimr capture --all` skips new files in folders such as `.ssh`, `.gnupg`,
`.aws`, `.config/gh`, `.docker`, `.kube` and `Library/Keychains`. You can still
add a harmless one by its name.

A symbolic link can't be added either. Add the file it points to, or replace the
link with a copy. heimr doesn't write through a link, so a home folder full of
links from another dotfile manager needs that step first.

## Stop managing a file

```console
$ heimr files remove ~/bin/hello
the file on this Mac stays as it is
~/bin/hello is no longer managed

✓ Removed files/home/bin/hello.
```
