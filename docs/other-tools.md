# heimr next to other tools

heimr runs on macOS and manages Macs only. If you also look after Linux servers
or a Linux laptop, keep the tool you use for them. This page shows how the two
get along.

## Which tool for what

| You want to manage | Use |
|---|---|
| programs, settings, the Dock and dotfiles on your Macs | heimr |
| Linux servers | [Ansible](https://docs.ansible.com/) or [pyinfra](https://docs.pyinfra.com/), started from your Mac |
| the same dotfiles on Macs and Linux | [chezmoi](https://www.chezmoi.io/) or [home-manager](https://github.com/nix-community/home-manager), with heimr for the rest of the Mac |

## Manage servers from your Mac

heimr can install the tool, so that every Mac you work from has it. One of these
two is enough:

```bash
heimr add ansible
heimr add pyinfra --type uv
```

After `heimr apply packages` you run it as usual:

```bash
ansible-playbook -i inventory.ini site.yml
```

Keep the playbooks in a repository of their own. With
[remote control](fleet.md), the agent on each Mac has a key that can write to
the heimr repository. Someone who steals one of these Macs could otherwise
change the playbooks for your servers too.

## Let one tool own each thing

Two tools that manage the same file, package or setting undo each other's work.
Most heimr commands leave alone what your repository doesn't mention.
`heimr upgrade` updates every outdated package, and `heimr prune` offers to
remove Homebrew packages the repository doesn't list. For uv and some other
sources, `prune` does the same
[once one package from there is listed](package-sources.md#what-prune-removes).
If Ansible installs packages on a Mac, put them on the ignore list, and both
commands leave them alone:

```bash
heimr ignore awscli
heimr ignore kubernetes-cli
```

When another tool changes a setting that heimr manages, heimr can't tell that
change from one you made yourself. `heimr status` shows it as `capture`. Take
the setting out of one of the two.

## Share dotfiles with Linux

heimr can't write files on Linux. When a file should be the same on both
systems, hand it over to the other tool:

```bash
heimr files remove ~/.zshrc
chezmoi add ~/.zshrc
```

The first command takes the file out of the heimr repository and leaves it in
your home folder. Files you need only on your Macs can stay with heimr.

home-manager puts links into your home folder. Leave those files to it. heimr
refuses to store a link unless you add `--follow`, and `heimr apply` with the
name of such a file would put an ordinary file where the link was.

## Move from Ansible or a dotfile manager

You don't have to move everything at once. Start with one area, for example
`heimr capture packages`, and take the same packages out of the old playbook.
[Coming from another tool](coming-from.md) shows how to take over a Brewfile and
the files of stow, chezmoi or a bare Git repository.
