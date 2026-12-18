# Example configurations

Six small configurations for typical Macs, each in its own folder under
[`examples/`](../examples). All of them were applied to new installations of
macOS 27.3, in virtual Macs with 8 GB of memory, and the remarks below come
from those runs. [examples/heimr.toml](../examples/heimr.toml) is different: it
shows every section heimr knows and is meant for looking things up.

| Example | For | Shows |
|---|---|---|
| [minimal](../examples/minimal/heimr.toml) | one Mac | programs and three settings |
| [two-macs](../examples/two-macs/heimr.toml) | a laptop and a desktop | what is shared, what belongs to one Mac, a profile |
| [developer](../examples/developer/heimr.toml) | a Mac for programming | Homebrew, VS Code, Cargo, Go, npm, uv, dotfiles |
| [desktop](../examples/desktop/heimr.toml) | how a Mac looks | dark mode, colors, Dock, desktop picture, an app's settings, Touch ID for sudo |
| [server](../examples/server/heimr.toml) | a Mac mini without a display | sleep, Remote Login, Screen Sharing, updates, the agent |
| [fleet](../examples/fleet/heimr.toml) | one Mac that drives others | addresses from a pattern, signed requests |

## Use one

Copy the folder into your own repository and change the machine names in
`heimr.toml` to the names of your Macs, as System Settings shows them under
General, About:

```bash
git clone https://github.com/SveWro/heimr
heimr init --new
cp -R heimr/examples/minimal/. ~/.config/heimr/repo/
heimr check
heimr plan --all
```

`plan --all` changes nothing. When you like what it lists, `heimr apply --all`
does it.

## minimal

Three programs, the size of the Dock, no recent apps in it and the path bar in
the Finder. `apply` finishes in under a minute.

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

`heimr config` shows what a Mac ends up with, and
`heimr --machine Studio plan --all` does the same for the other Mac from here.

## developer

Go, Node, Rust and uv are in the list themselves. heimr would install them
for the tools anyway, but then they would show up as not in the repository.

The first run took about a minute and a half, most of it for downloads.
Cargo crates are built on your Mac, so a larger one can take several minutes
while the progress bar seems to stand still. `--verbose` shows what Cargo is
doing.

`files/home` holds three dotfiles. `early` writes the SSH configuration before
anything else, which helps when a tap is reached over SSH, and `mode` keeps it
private.

## desktop

![A Mac with the desktop example applied: dark windows, a short Dock with a gap, a plain blue picture and Stats in the menu bar](images/example-desktop.png)

macOS asks up to three questions during the first run, each in a window of its
own:

- whether Terminal may control System Events, which heimr needs for dark mode
  and the desktop picture
- whether Terminal may administer your computer, for Touch ID in `sudo`
- whether you want to open Stats, because it was downloaded

heimr waits for your answers. Accent color, highlight color and scroll bars
appear in an app when it is opened the next time, and everywhere after you log
in again.

Stats keeps its settings in memory, so they are under `[apps.Stats]` and not
under `[defaults]`. heimr quits the app, writes the values and opens it again.

## server

Run `heimr apply --all` once at the Mac or over SSH. It asks for the password,
because settings in `[headless]` need administrator rights. After that, the
agent takes care of the rest:

```bash
heimr agent install --allow defaults,dock --background
```

With `--background`, it also runs while nobody is logged in. Programs can then
be installed by a request from another Mac, while settings and the Dock wait
for the next login.

A setting the Mac doesn't have, such as `restart_after_power_loss` on a
MacBook, shows as unreadable and is left out. [Macs without a
display](headless.md) covers FileVault, unlocking over SSH and automatic login.

## fleet

Control sends requests to `node-01` and `node-02`. The profile holds the
address for both, with `{machine}` standing for the name.

```bash
heimr fleet add node-01 --mode manage
heimr fleet plan
heimr fleet apply --yes --new
```

`fleet add` reaches the other Mac over SSH, copies heimr there if it is
missing, clones the repository, installs the agent and compares the keys. The
new Mac needs Remote Login, the Command Line Tools and, for packages,
Homebrew. Its agent gets a key of its own, and you add the public half to the
repository on your Git host as a deploy key with write access. `fleet add`
prints it and waits.

With `require_signed`, the nodes take only commits signed with a key they
know. `fleet add` sets Git up to sign on Control. [Remote control](remote.md)
explains the modes and the keys.
