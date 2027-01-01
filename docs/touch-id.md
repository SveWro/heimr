# Touch ID for sudo

In a terminal, `sudo` asks for the password of the user. macOS can use Touch
ID for this purpose as well, and heimr enables this function.

## Turn it on

```bash
heimr sudo on
```

This command writes the line for Touch ID on the Mac and then `touch_id =
true` to the section of this Mac in `heimr.toml`. If the first step fails, for
example because the permission was not granted, `heimr.toml` is not changed.
If the line was written but its owner or mode could not be set, heimr reports
this and shows the command that sets them. To enable Touch ID on every Mac,
the following section is used:

```toml
[sudo]
touch_id = true
```

`heimr set sudo touch_id true --to shared` writes this section, and each Mac
applies it with `apply` in a terminal:

```console
$ heimr apply sudo touch_id
AREA  ENTRY              CHANGE
sudo  Touch ID for sudo  write /etc/pam.d/sudo_local through /usr/bin/sudo tee, owned by root:wheel…

~ Apply 1 change? y yes, n no (no) y
~ turning on Touch ID for sudo needs administrator rights; macOS asks for the
  password
```

On first use, macOS also asks whether the terminal may administer the
computer. After Allow has been chosen, heimr continues:

![A macOS window saying that Terminal would like to administer your computer, with the buttons Don't Allow and Allow](images/administer.png)

If heimr is stopped while this window is open and Allow is chosen later, macOS
still writes the line. It can be removed with `heimr sudo off`.

If Don't Allow is chosen, macOS stores this decision and does not ask again.
The file remains unchanged, and heimr shows the command that resets the
decision. For Terminal it is the following one, and for other terminals the
identifier differs:

```bash
tccutil reset SystemPolicySysAdminFiles com.apple.Terminal
```

Afterwards `heimr sudo on` has to be run again.

Once the function is enabled, `sudo` shows the Touch ID dialog. If the lid is
closed or the dialog is cancelled, it asks for the password as before.

The line is written to `/etc/pam.d/sudo_local`, a file that Apple provides for
such changes and that is not modified by updates of macOS. Other lines in this
file are kept. heimr does not change the file if it is a symbolic link or is
not UTF-8 text.

## When the dialog does not appear

Touch ID is not available over SSH, where `sudo` asks for the password.

Within tmux, the dialog does not appear without an additional module. This
module is provided by the Homebrew formula `pam-reattach`, and its line has to
precede the one for Touch ID. heimr does not add this line. If it exists,
heimr keeps it and writes its own line below.

If the keyboard has no Touch ID sensor, the dialog does not appear either.

## When heimr itself asks

heimr requests administrator rights only for single steps, such as the
installation of an app from the App Store. If Touch ID is enabled, the dialog
also appears for these steps. It always names `sudo`, because macOS does not
show which program sent the request. heimr therefore prints the reason
immediately before.

## Turn it off

```console
$ heimr sudo off
this Mac    the line with pam_tid.so is removed from /etc/pam.d/sudo_local, and the other lines remain
repository  [sudo] touch_id = false in machine:Air of heimr.toml

~ Do this? y yes, n no (no) y

✓ Touch ID for sudo is off on this Mac.
```

The command requires a terminal and administrator rights. Other lines in the
file are kept, such as the one for `pam-reattach`. If only the comments from
the template of Apple remain, the file is removed. The change counts as
completed after heimr has read the file again. If `/etc/pam.d/sudo` itself
contains a line with `pam_tid.so`, this line was not written by heimr, and
heimr reports that `sudo` still asks for Touch ID.

In `heimr.toml`, both `touch_id = false` and the absence of the line mean that
heimr does not change this setting. Therefore `touch_id = false` for all Macs
does not disable Touch ID on any of them. Since an entry in the repository
cannot ask for the password on each Mac, `heimr sudo off` has to be run there.
