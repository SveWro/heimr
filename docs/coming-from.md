# Coming from another tool

You can take over what a Brewfile, stow, chezmoi or a bare Git repository
manages today. heimr only reads them. Your old repository and its files stay
as they are, so you can go back.

Start with a repository for heimr, as in
[Getting started](getting-started.md#start-the-repository). Then take over one
part after the other and look at `git -C ~/.config/heimr/repo status` in
between.

## A Brewfile

```bash
heimr import ~/Brewfile
heimr plan packages
```

`import` shows what it found, asks and writes the entries to `heimr.toml`.
Lines that need Ruby to make sense, such as those with a condition, are listed
and left out. [Packages](packages.md#take-over-a-brewfile) has an example.

Without a Brewfile, `heimr capture packages` offers what is installed on this
Mac. After that you can stop using `brew bundle`. `heimr apply packages` does what
`brew bundle install` did, and [`heimr prune`](packages.md#remove-a-program) is
the counterpart of `brew bundle cleanup`.

## GNU Stow and other links

stow puts links into your home folder that lead to a folder such as
`~/dotfiles`. Store what they point at and let heimr put files in their place:

```bash
heimr files add ~/.zshrc --follow
heimr apply files ~/.zshrc
```

stow often links a whole folder. heimr stores its files but doesn't replace
that link, so remove it yourself before `apply`:

```bash
heimr files add ~/.config/nvim --follow
rm ~/.config/nvim
heimr apply files ~/.config/nvim --all
```

Use `rm` without `-r` and without a slash at the end. It then takes only the
link and leaves `~/dotfiles` alone. What `files add` left out, such as plugins,
is then only there. Copy it over if you need it.

This finds the links in the upper folders of your home folder that lead into
`~/dotfiles`:

```bash
find ~ -maxdepth 3 -type l -lname '*dotfiles/*' 2>/dev/null
```

Don't run `stow` for these files again. It would find files where its links
were. Keep `~/dotfiles` until the other Macs have the files as well.

## chezmoi

chezmoi writes ordinary files, so heimr can take them as they are.
`chezmoi managed` lists them, and this loop adds one after the other:

```bash
chezmoi managed --include=files | while IFS= read -r file; do
  heimr files add "$HOME/$file" < /dev/null
done
```

heimr stores the content of each file and whether it can be executed. A template
becomes its result, without the conditions in it. If a file should differ on one
Mac, add it there with [`--to here`](dotfiles.md#a-different-file-on-one-mac).

A file only you can read, which chezmoi marks with `private_`, stays that way on
the other Macs. For any other permissions, such as those of a `readonly_` file,
name the mode with [`--mode`](dotfiles.md#permissions). heimr doesn't keep the
permissions of folders.

Files into which chezmoi filled a password are refused when heimr recognizes the
secret. Add those by hand with a
[reference](dotfiles.md#files-with-a-secret-in-them):

```bash
heimr files add ~/.npmrc --secret op://Private/npm/token
```

Look through the new files for other secrets before you commit. `git diff` shows
new files only after `git add -N`:

```bash
git -C ~/.config/heimr/repo add -N .
git -C ~/.config/heimr/repo diff
```

Scripts chezmoi runs have no counterpart in heimr. If you use chezmoi with
`mode = "symlink"`, add `--follow` as for stow.

## A bare Git repository

With a bare repository the files are already in your home folder, and Git only
keeps its data elsewhere, for example in `~/.dotfiles`. Adding them is the same
loop with another list:

```bash
git --git-dir="$HOME/.dotfiles" --work-tree="$HOME" ls-files -z --full-name "$HOME" |
  while IFS= read -r -d '' file; do heimr files add "$HOME/$file" < /dev/null; done
```

A file such as `README.md` that you don't want on other Macs comes off again with
`heimr files remove ~/README.md`.

## The other Macs

Commit and push with `heimr commit --push`, then run
[`heimr sync`](sync.md) on the next Mac. Files that are the same there are in
sync at once. Those that differ are new, and you decide for each of them:

```bash
heimr diff files
heimr apply files .zshrc
heimr capture files .zshrc --to here
```

`apply` takes the one from the repository, and `capture` with `--to here` keeps
this Mac's file for this Mac alone.

Links from stow stay there as long as the content is the same. Name the file in
`heimr apply files` to replace the link.
