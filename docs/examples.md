# Example configurations

This page shows six small configurations for typical Macs, each in its own
folder under [`examples/`](../examples). All of them were applied to new
installations of macOS 27.3, in virtual Macs with 8 GB of memory, and the
remarks below come from those runs. [examples/heimr.toml](../examples/heimr.toml) is different: it
shows every section heimr knows and is meant for looking things up.

| Example | For | Shows |
|---|---|---|
| [minimal](../examples/minimal/heimr.toml) | one Mac | programs and three settings |
| [two-macs](../examples/two-macs/heimr.toml) | a laptop and a desktop | what is shared, what belongs to one Mac, a profile |
| [developer](../examples/developer/heimr.toml) | a Mac for programming | Homebrew, VS Code, Cargo, Go, npm, uv, dotfiles |
| [desktop](../examples/desktop/heimr.toml) | how a Mac looks | dark mode, colors, Dock, desktop picture, an app's settings, Touch ID for sudo |
| [server](../examples/server/heimr.toml) | a Mac mini without a display | sleep, Remote Login, Screen Sharing, updates, the agent |
| [fleet](../examples/fleet/heimr.toml) | one Mac that drives others | addresses from a pattern, signed requests |

[examples/base/base.toml](../examples/base/base.toml) isn't a configuration of
its own. It is a [base for several projects](projects.md#share-settings-between-projects)
and has every section such a base can have, apart from `defaults_host`,
`defaults_reset` and `defaults_host_reset`.

## Use one

Copy the folder into your own repository:

```bash
git clone https://github.com/SveWro/heimr
heimr init --new
cp -R heimr/examples/minimal/. ~/.config/heimr/repo/
```

Then open `~/.config/heimr/repo/heimr.toml` and change the machine names, here
`[machine.Laptop]`, to the names of your Macs. System Settings shows them under
General, About. After that, look at the result:

```bash
heimr check
heimr plan --all
```

`plan --all` changes nothing. When you like what it lists, `heimr apply --all`
does it.

## minimal

This one installs three programs, sets the size of the Dock, keeps recent apps
out of it and shows the path bar in the Finder. `apply` finishes in under a
minute.

`[manage]` switches three areas off. Without it, `heimr status` also lists the
appearance, the Dock and every Terminal profile as `unmanaged`. Delete a line
when you want heimr to take that area over.

## two-macs

Laptop and Studio share one file. The last match wins, from the shared part to
the profile to the Mac:

| | Laptop | Studio |
|---|---|---|
| ripgrep | yes | yes |
| tree | yes | no, because of `"-tree"` |
| ffmpeg | no | yes |
| Hidden Bar | yes, through the profile `travel` | no |
| Dock | 48, hides itself | 64, always visible |

`heimr config` counts what a Mac ends up with in each area, and
`heimr status --all` names the entries. `heimr --machine Studio status --all`
does the same for the other Mac from here, compared with the Mac you are on.

## developer

Go, Node, Rust and uv are in the list themselves. heimr would install them
for the tools anyway, but then they would show up as not in the repository.

The first run took about a minute and a half, most of it for downloads.
Cargo crates are built on your Mac, and a larger one can take several minutes
while the progress bar seems to stand still. `--verbose` shows what Cargo is
doing.

`files/home` holds three dotfiles. `early` writes the SSH configuration before
anything else, which helps when a tap is reached over SSH, and `mode` keeps it
private.

## desktop

![A Mac with the desktop example applied: a dark Finder window with a purple selection, a short Dock with a gap, a plain blue picture and Stats in the menu bar](images/example-desktop.png)

macOS asks up to three questions during the first run, each in a window of its
own. It asks whether Terminal may control System Events, which heimr needs for
dark mode and the desktop picture, and whether Terminal may administer your
computer, for Touch ID in `sudo`. Stats was downloaded, so macOS also asks
whether you want to open it.

heimr waits for your answers. Accent color, highlight color and scroll bars
appear in an app when it is opened the next time, and everywhere after you log
in again.

Stats keeps its settings in memory. That is why they are under `[apps.Stats]`,
where heimr writes the values and restarts the app right away.

## server

Run `heimr apply --all` once at the Mac or over SSH. It asks for the password,
because settings in `[headless]` need administrator rights. After that, the
agent can keep the values under `[defaults]` current:

```bash
heimr agent install --allow defaults --background
```

With `--background`, it also runs while nobody is logged in, but settings then
wait for the next login. New programs and changes to `[headless]` always wait
for `heimr apply` in a terminal. Another Mac can install the programs, too, once
this one [takes requests](fleet.md).

A setting the Mac doesn't have shows as unreadable and is left out.
[FileVault over SSH](headless.md) and automatic login are not part of this
example.

## fleet

Control sends requests to `node-01` and `node-02`. The profile holds the
address for both, with `{machine}` standing for the name.

The nodes get the repository from your Git host. If it isn't there yet, create an
empty one, name it in the folder of the repository and push:

```bash
git remote add origin git@git.example.com:me/mac-config.git
heimr commit --push
```

Then add the nodes:

```bash
heimr fleet add node-01 node-02 --mode manage
heimr fleet plan
heimr fleet apply --yes --new
```

`fleet add` reaches each node over SSH, copies heimr there if it is missing,
clones the repository, installs the agent and compares the keys. A node needs
Remote Login, the Command Line Tools and, for packages, Homebrew. Its agent gets
a key of its own with write access to the repository. heimr adds that key at
your Git host if you are logged in there with `gh` or `glab` or have set a
[token](fleet.md#add-a-mac). Otherwise it copies the key, opens the page for it
and waits.

With `require_signed`, the nodes take only commits signed with a key they
know. `fleet add` sets Git up to sign on Control.
