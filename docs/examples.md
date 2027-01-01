# Example configurations

This page describes six small configurations for typical Macs, each in a
separate folder under [`examples/`](../examples). All of them were applied to
new installations of macOS 27.3 on virtual Macs with 8 GB of memory, and the
remarks below are based on these runs. In contrast,
[examples/heimr.toml](../examples/heimr.toml) contains every section that
heimr supports and is intended as a reference.

| Example | Purpose | Contents |
|---|---|---|
| [minimal](../examples/minimal/heimr.toml) | one Mac | programs and three settings |
| [two-macs](../examples/two-macs/heimr.toml) | a laptop and a desktop | shared entries, entries of one Mac, a profile |
| [developer](../examples/developer/heimr.toml) | a Mac for programming | Homebrew, VS Code, Cargo, Go, npm, uv, dotfiles |
| [desktop](../examples/desktop/heimr.toml) | the appearance of a Mac | dark mode, colors, Dock, desktop picture, the settings of an app, Touch ID for sudo |
| [server](../examples/server/heimr.toml) | a Mac mini without a display | sleep, Remote Login, Screen Sharing, updates, the agent |
| [fleet](../examples/fleet/heimr.toml) | one Mac that controls others | addresses from a pattern, signed requests |

[examples/base/base.toml](../examples/base/base.toml) is not a complete
configuration. It is a [base for several
projects](projects.md#share-settings-between-projects) and contains every
section that such a base can have, except `defaults_host`, `defaults_reset`
and `defaults_host_reset`.

## Use one

The folder of the example is copied into a new repository:

```bash
git clone https://github.com/SveWro/heimr
heimr init --new
cp -R heimr/examples/minimal/. ~/.config/heimr/repo/
```

In `~/.config/heimr/repo/heimr.toml`, the machine names, here
`[machine.Laptop]`, have to be replaced by the names of the actual Macs. They
are shown in System Settings under General, About. The result can then be
examined:

```bash
heimr check
heimr plan --all
```

`plan --all` changes nothing. The listed changes are made by `heimr apply
--all`.

## minimal

This example installs three programs, sets the size of the Dock, hides recent
apps in it and shows the path bar in the Finder. `apply` takes less than a
minute.

Three areas are switched off under `[manage]`. Otherwise `heimr status` would
also list the appearance, the Dock and every Terminal profile as `unmanaged`.
An area is managed again when its line is deleted.

## two-macs

Laptop and Studio share one file. The entries are read in the order shared
part, profile, Mac, and the last match takes precedence:

| | Laptop | Studio |
|---|---|---|
| ripgrep | yes | yes |
| tree | yes | no, because of `"-tree"` |
| ffmpeg | no | yes |
| Hidden Bar | yes, through the profile `travel` | no |
| Dock | 48, hides itself | 64, always visible |

`heimr config` shows the number of entries that apply to a Mac in each area,
and `heimr status --all` lists them by name. `heimr --machine Studio status
--all` lists the entries of the other Mac, compared with the Mac on which the
command is run.

## developer

Go, Node, Rust and uv are listed explicitly. heimr would also install them as
requirements of the other tools, but they would then be reported as missing
from the repository.

The first run took about one and a half minutes, most of which was spent on
downloads. Cargo crates are compiled on the Mac itself. A larger crate can
take several minutes, during which the progress bar does not move. The output
of Cargo is shown with `--verbose`.

`files/home` contains three dotfiles. With `early`, the SSH configuration is
written before all other entries, which is useful if a tap is accessed over
SSH. `mode` restricts the access to this file.

## desktop

![A Mac with the desktop example applied: a dark Finder window with a purple selection, a short Dock with a gap, a plain blue picture and Stats in the menu bar](images/example-desktop.png)

During the first run, macOS asks up to three questions, each in a separate
window. It asks whether Terminal may administer the computer, which is required
for Touch ID in `sudo`, and whether Terminal may control System Events, which
is required for dark mode and the desktop picture. Since Stats was downloaded,
macOS also asks whether it should be opened.

heimr waits for the answers. The accent color, the highlight color and the
scroll bars take effect in an app when it is next opened, and in all apps
after the next login.

Stats keeps its settings in memory and would overwrite a value that is written
while it runs. The settings are therefore listed under `[apps.Stats]`, so that
heimr writes the values and restarts the app immediately.

## server

`heimr apply --all` is run once, either at the Mac or over SSH. It asks for
the password, because the settings in `[headless]` require administrator
rights. Afterwards the agent can keep the values under `[defaults]` up to
date:

```bash
heimr agent install --allow defaults --background
```

With `--background`, the agent also runs while no user is logged in, although
settings are then applied only at the next login. New programs and changes to
`[headless]` always require `heimr apply` in a terminal. Another Mac can also
request the installation of programs, provided that the server [accepts
requests](fleet.md).

A setting that does not exist on the Mac is shown as unreadable and omitted.
[FileVault over SSH](headless.md) and automatic login are not part of this
example.

## fleet

The Mac named Control sends requests to `node-01` and `node-02`. The profile
contains one address for both nodes, in which `{machine}` stands for the name.

The nodes fetch the repository from the Git host. If it does not exist there
yet, an empty repository is created on the host, and its address is added in
the folder of the local repository:

```bash
git remote add origin git@git.example.com:me/mac-config.git
heimr commit --push
```

The nodes are then added:

```bash
heimr fleet add node-01 node-02 --mode manage
heimr fleet plan
heimr fleet apply --yes --new
```

`fleet add` connects to each node over SSH, copies heimr to it if necessary,
clones the repository, installs the agent and compares the keys. A node
requires Remote Login, the Command Line Tools and, for packages, Homebrew. The
agent of the node receives a separate key with write access to the repository.
heimr registers this key at the Git host if the user is logged in there with
`gh` or `glab`, or if a [token](fleet.md#add-a-mac) is set. Otherwise it copies
the key to the clipboard, opens the corresponding page and waits.

With `require_signed`, the nodes accept only commits that are signed with a
known key. `fleet add` configures Git on Control so that commits are signed.
