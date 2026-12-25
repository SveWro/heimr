# Touch ID for sudo

`sudo` in a terminal asks for your password. macOS can ask for Touch ID there as
well, and heimr switches that on.

## Turn it on

Add this to `heimr.toml`:

```toml
[sudo]
touch_id = true
```

Then apply it:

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

From then on `sudo` shows the Touch ID dialog. If the lid is closed or you
cancel the dialog, it asks for the password as before.

heimr writes the line into `/etc/pam.d/sudo_local`. Apple made that file for
such changes, and updates of macOS leave it alone. Other lines in it stay.

## When the dialog doesn't appear

Over SSH there is no Touch ID, so `sudo` asks for the password.

In tmux, Touch ID doesn't reach the dialog on its own. The Homebrew formula
`pam-reattach` helps, and its line has to come before the one for Touch ID.
heimr doesn't add that line. If it is there, heimr keeps it.

A keyboard without Touch ID doesn't show the dialog either.

## When heimr itself asks

heimr asks for administrator rights only for single steps, such as an app from
the App Store. With Touch ID turned on, the dialog appears there as well. It
always names `sudo`, because macOS doesn't show which program asked. heimr
prints the reason right before.

## Turn it off

`touch_id = false`, or no line at all, means that heimr leaves the setting as it
is. To turn it off, delete the line with `pam_tid.so` from
`/etc/pam.d/sudo_local`:

```bash
sudo nano /etc/pam.d/sudo_local
```
