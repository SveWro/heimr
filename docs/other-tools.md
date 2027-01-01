# heimr next to other tools

heimr runs on macOS and manages Macs only. Linux servers and Linux laptops
therefore require another tool. This page describes how heimr can be combined
with such a tool.

## Which tool for what

| What is managed | Tool |
|---|---|
| programs, settings, the Dock and dotfiles on Macs | heimr |
| Linux servers | [Ansible](https://docs.ansible.com/) or [pyinfra](https://docs.pyinfra.com/), started from a Mac |
| the same dotfiles on Macs and Linux | [chezmoi](https://www.chezmoi.io/) or [home-manager](https://github.com/nix-community/home-manager), with heimr for the remaining configuration of the Mac |

## Manage servers from a Mac

heimr can install the other tool, so that it is available on every Mac from
which servers are managed. One of the following commands is sufficient:

```bash
heimr add ansible
heimr add pyinfra --type uv
```

After `heimr apply packages` the tool is used in the usual way:

```bash
ansible-playbook -i inventory.ini site.yml
```

The playbooks should be kept in a separate repository. With [remote
control](fleet.md), the agent on each Mac holds a key that can write to the
heimr repository. If the playbooks were stored there as well, a person who
steals one of these Macs could also change the configuration of the servers.

## Assign each setting to one tool

Two tools that manage the same file, package or setting revert each other's
changes. Most heimr commands ignore everything that the repository does not
mention. Two commands that act on packages are exceptions: `heimr upgrade`
updates every outdated package, and `heimr prune` offers to remove Homebrew
packages that the repository does not list. For uv and some other sources,
`prune` does the same [once one package from there is
listed](package-sources.md#what-prune-removes). Packages that Ansible installs
on a Mac should therefore be added to the ignore list, which both commands
respect:

```bash
heimr ignore awscli
heimr ignore kubernetes-cli
```

If another tool changes a setting that heimr manages, heimr cannot distinguish
this change from one made by the user, and `heimr status` shows it as
`capture`. The setting should be removed from one of the two tools.

## Share dotfiles with Linux

heimr does not write files on Linux. A file that should be the same on both
systems is transferred to the other tool:

```bash
heimr files remove ~/.zshrc
chezmoi add ~/.zshrc
```

The first command removes the file from the heimr repository and leaves it in
the home folder. Files that are only needed on Macs can remain with heimr.

home-manager creates links in the home folder, and these files should be left
to it. heimr refuses to store a link unless `--follow` is given. However,
`heimr apply` with the name of such a file would replace the link with an
ordinary file.

## Move from Ansible or a dotfile manager

The transfer can be made in steps. A possible start is a single area, for
example `heimr capture packages`, after which the same packages are removed
from the old playbook. [Coming from another tool](coming-from.md) describes
the transfer of a Brewfile and of the files of stow, chezmoi or a bare Git
repository.
