# Touch ID for sudo

`sudo` in a terminal asks for your password. macOS can ask for Touch ID there as
well, and heimr switches that on.

## Turn it on

```bash
heimr sudo on
```

This writes the line for Touch ID on the Mac and then `touch_id = true` into the
section of this Mac in `heimr.toml`. If the first step doesn't work, for example
because nobody allowed it, `heimr.toml` stays as it is. If the line is in the
file and only its owner or mode couldn't be set, heimr says so and names the
command that sets them. To have it on every Mac, set it for all of them:

```toml
[sudo]
touch_id = true
```

`heimr set sudo touch_id true --to shared` writes that, and each Mac takes it
with `apply` in a terminal:

```console
$ heimr apply sudo touch_id
AREA  ENTRY              CHANGE
sudo  Touch ID for sudo  write /etc/pam.d/sudo_local through /usr/bin/sudo tee, owned by root:wheel…

~ Apply 1 change? y yes, n no (no) y
~ turning on Touch ID for sudo needs administrator rights; macOS asks for your
  password
```

The first time, macOS also asks whether your terminal may administer the
computer. Choose Allow, and heimr goes on:

![A macOS window saying that Terminal would like to administer your computer, with the buttons Don't Allow and Allow](images/administer.png)

If you stop heimr while that window is open and choose Allow later, macOS still
writes the line. `heimr sudo off` takes it back.

If you choose Don't Allow, macOS remembers that and doesn't ask again. The file
stays as it is, and heimr names the command that brings the question back. In
Terminal it is this one, and other terminals have a name of their own:

```bash
tccutil reset SystemPolicySysAdminFiles com.apple.Terminal
```

After that, run `heimr sudo on` again.

Once it is on, `sudo` shows the Touch ID dialog. If the lid is closed or you
cancel the dialog, it asks for the password as before.

heimr writes the line into `/etc/pam.d/sudo_local`. Apple made that file for
such changes, and updates of macOS leave it alone. Other lines in it stay. heimr
leaves the file alone if it is a symbolic link or isn't UTF-8 text.

## When the dialog doesn't appear

Over SSH there is no Touch ID, and `sudo` asks for the password.

In tmux, Touch ID doesn't reach the dialog on its own. The Homebrew formula
`pam-reattach` helps, and its line has to come before the one for Touch ID.
heimr doesn't add that line. If it is there, heimr keeps it and writes its own
line below.

A keyboard without Touch ID doesn't show the dialog either.

## When heimr itself asks

heimr asks for administrator rights only for single steps, such as an app from
the App Store. With Touch ID turned on, the dialog appears there as well. It
always names `sudo`, because macOS doesn't show which program asked. heimr
prints the reason right before.

## Turn it off

```console
$ heimr sudo off
this Mac    the line with pam_tid.so leaves /etc/pam.d/sudo_local, the other lines stay
repository  [sudo] touch_id = false in machine:Air of heimr.toml

~ Do this? y yes, n no (no) y

✓ Touch ID for sudo is off on this Mac.
```

It works in a terminal and needs administrator rights once more. Other lines in
the file stay, such as the one for `pam-reattach`. If only comments from Apple's
template are left, heimr removes the file. The change counts as done after heimr
has read the file again. If `/etc/pam.d/sudo` itself has a line with
`pam_tid.so`, somebody else wrote it, and heimr tells you that `sudo` still asks
for Touch ID.

In `heimr.toml`, `touch_id = false` or no line at all means that heimr leaves the
setting as it is. Setting it for all Macs therefore turns Touch ID off on none of
them. A key in the repository can't ask for your password on each Mac, so run
`heimr sudo off` there.
