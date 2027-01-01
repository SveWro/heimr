# Coming from another tool

This page describes the transfer of a configuration that is currently managed
with a Brewfile, stow, chezmoi or a bare Git repository. heimr only reads
these sources. The old repository and its files remain unchanged, so that the
previous tool can still be used afterwards.

The transfer starts with an empty repository for heimr, as described in
[Getting started](getting-started.md#start-the-repository). The parts should
then be transferred one after the other, and the output of `git -C
~/.config/heimr/repo status` should be checked after each of them.

## A Brewfile

```bash
heimr import ~/Brewfile
heimr plan packages
```

`import` lists the entries it has found and writes them to `heimr.toml` after
confirmation. Lines that can only be evaluated by Ruby, such as those with a
condition, are listed and omitted. An example is given in
[Packages](packages.md#take-over-a-brewfile).

Without a Brewfile, `heimr capture packages` offers the packages that are
installed on this Mac. Afterwards `brew bundle` is no longer needed. `heimr
apply packages` replaces `brew bundle install`, and [`heimr
prune`](packages.md#remove-a-program) corresponds to `brew bundle cleanup`.

## GNU Stow and other links

stow creates links in the home folder that lead to a folder such as
`~/dotfiles`. heimr stores the files to which the links point and can then
replace the links with ordinary files:

```bash
heimr files add ~/.zshrc --follow
heimr apply files ~/.zshrc
```

In many cases stow links a whole folder. heimr stores the files in this folder
but does not replace the link itself, which therefore has to be removed before
`apply`:

```bash
heimr files add ~/.config/nvim --follow
rm ~/.config/nvim
heimr apply files ~/.config/nvim --all
```

`rm` must be used without `-r` and without a trailing slash. It then removes
only the link, and `~/dotfiles` is not affected. Files that `files add` has
omitted, such as plugins, exist only in that folder afterwards and have to be
copied if they are needed.

The following command finds the links in the upper levels of the home folder
that lead to `~/dotfiles`:

```bash
find ~ -maxdepth 3 -type l -lname '*dotfiles/*' 2>/dev/null
```

`stow` should not be run again for these files, because it would find files in
the place of its links. `~/dotfiles` should be kept until the files have
arrived on the other Macs.

## chezmoi

chezmoi writes ordinary files, which heimr can store without conversion. They
are listed by `chezmoi managed`, and the following loop adds them one after
the other:

```bash
chezmoi managed --include=files | while IFS= read -r file; do
  heimr files add "$HOME/$file" < /dev/null
done
```

heimr stores the content of each file and whether it is executable. For a
template, the generated result is stored, without the conditions of the
template. If a file should differ on one Mac, it is added there with [`--to
here`](dotfiles.md#a-different-file-on-one-mac).

A file that only its owner can read, marked by chezmoi with `private_`, keeps
this restriction on the other Macs. All other permissions, such as those of a
`readonly_` file, have to be given with [`--mode`](dotfiles.md#permissions).
The permissions of folders are not stored.

Files into which chezmoi has inserted a password are refused if heimr
recognizes the secret. They are added individually with a
[reference](dotfiles.md#files-with-a-secret-in-them):

```bash
heimr files add ~/.npmrc --secret op://Private/npm/token
```

Since not every secret can be recognized, the new files should be examined
before the commit. `git diff` shows new files only after `git add -N`:

```bash
git -C ~/.config/heimr/repo add -N .
git -C ~/.config/heimr/repo diff
```

The scripts that chezmoi runs have no counterpart in heimr. If chezmoi is used
with `mode = "symlink"`, the option `--follow` is required as for stow.

## A bare Git repository

With a bare repository the files are already located in the home folder, and
only the data of Git is stored elsewhere, for example in `~/.dotfiles`. The
files are added with the same loop and a different list:

```bash
git --git-dir="$HOME/.dotfiles" --work-tree="$HOME" ls-files -z --full-name "$HOME" |
  while IFS= read -r -d '' file; do heimr files add "$HOME/$file" < /dev/null; done
```

A file that is not wanted on other Macs, for example `README.md`, is removed
again with `heimr files remove ~/README.md`.

## The other Macs

The result is pushed with `heimr commit --push` and fetched on the next Mac
with [`heimr sync`](sync.md). Files with the same content on both Macs are in
sync immediately. Files that differ are shown as new, and each of them
requires a decision:

```bash
heimr diff files
heimr apply files .zshrc
heimr capture files .zshrc --to here
```

`apply` takes the file from the repository. `capture` with `--to here` keeps
the file of this Mac, for this Mac alone.

Links created by stow remain on these Macs as long as the content is the same.
A link is replaced when its file is named in `heimr apply files`.
