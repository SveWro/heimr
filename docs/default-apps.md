# Default apps

macOS stores which app opens web pages, mail, other links and each kind of
file. heimr manages these assignments in the repository:

```toml
[default_apps]
browser = "com.apple.Safari"
mail = "com.apple.mail"
".md" = "com.microsoft.VSCode"
"ssh:" = "com.apple.Terminal"
"public.plain-text" = "com.apple.TextEdit"
```

Each line assigns an app to a kind. The app is given by its bundle id or by
its name. The bundle id is preferable, since it does not change if the app is
renamed or moved to another folder. This section requires heimr 0.4.0. An
older version reports the section as unknown and applies nothing until it has
been updated.

| Kind | Meaning |
|---|---|
| `browser` | web pages and web links, `http` and `https` together |
| `mail` | links that create a mail |
| `".md"` | files with this extension |
| `"ssh:"` | links with this scheme |
| `"public.plain-text"` | files of this type, given by the identifier that macOS uses |

For each kind, the layer closest to the Mac takes precedence. One Mac can
therefore use a different browser and share the remaining assignments.

## Choose an app

```console
$ heimr default-app set browser Safari
the Mac has Firefox (org.mozilla.firefox)

✓ Set default_apps browser = "com.apple.Safari" in shared.
  ("heimr apply" writes it to this Mac)
```

`set` changes only the repository. If the app is installed on this Mac, heimr
finds it by its name and stores the bundle id. Otherwise the given text is
stored, and heimr reports that the app is missing. The name is the one shown
by the Finder if the system language is English, for example `Preview`.

`heimr set default_apps browser Safari` has the same effect. With `--to here`
the assignment applies to this Mac alone. `heimr default-app unset browser`
removes the assignment from the repository, after which the Mac keeps its
current app.

An app that was selected on the Mac itself is written to the repository with
`heimr capture default_apps`. If the repository has no `[default_apps]` for
this Mac yet, `--all` stores the browser, the mail app and every app that was
selected by the user.

## macOS asks first

Links other than web pages are changed immediately. For the browser and for
every kind of file, macOS shows a question on the screen, and the assignment
does not change until it has been answered. heimr announces this in advance:

```console
$ heimr apply default_apps
AREA          ENTRY      CHANGE
default_apps  .md files  Visual Studio Code (com.microsoft.VSCode) instead of TextEdit (com.apple.TextEdit)
default_apps  browser    Safari (com.apple.Safari) instead of Firefox (org.mozilla.firefox)

macOS asks at the screen before it changes the app for .md files, browser, one question after the other; click the button that names the new app each time
```

The questions are shown one after the other, and heimr waits up to two minutes
for each answer. Ctrl-C ends the wait. If the old app is kept or no answer is
given, the entry counts as not applied, and the run continues with the others.
After two consecutive questions without an answer, the remaining ones are
postponed to the next run. A question that is still open remains on the screen,
and answering it later changes the app.

Without a terminal, over SSH or at the request of [another Mac](fleet.md),
heimr omits these entries and shows the reason, because there may be no user at
the screen to answer. The apps for mail and other links are changed in these
cases as well. The [agent](agent.md) never changes default apps.

## Extensions that belong together

macOS assigns apps to types, and several extensions can belong to the same
type. This is the case for `.md` and `.markdown`, so that an app picked for
one of them is also used for the other. One line in the repository is
therefore sufficient. If different apps are given for two extensions of the
same type, `heimr check` prints a warning, and neither is changed until the
entries agree.

A change of the browser can also change the app for `.html` files. If the
repository contains an entry for these files, heimr reports the change and
shows the command that reverts it.

Newer versions of macOS use the same app for web pages and `.html` files, and a
change of the app for `.html` files then also changes the browser. heimr checks
the result after each change and reports such cases. `heimr check` prints a
warning if the repository specifies different apps for the two, because each
`heimr apply` would then revert the other entry on such a Mac. In this case the
same app should be given for both.

## List the default apps

```console
$ heimr default-app list
KIND     LISTED IN        REPO                       THIS MAC                       ABOUT
browser  shared           Safari (com.apple.Safari)  Firefox (org.mozilla.firefox)
.md      machine:Laptop   Nova                       TextEdit (com.apple.TextEdit)  Nova is not installed on this Mac
mail     not in the repo  —                          Mail (com.apple.mail)

✓ 2 default apps listed for this Mac, 2 different here.
  ("heimr apply default_apps" applies the values of the repo to this Mac)
```

With `--json` the same information is printed for use in scripts. As soon as
the repository has a `[default_apps]` section, `heimr status` also shows the
apps that were selected on this Mac but are not listed, and marks them as
`unmanaged`.

An app that is not installed is reported by `status`, and its entry is not
applied. If the app is also on the list of [packages](packages.md), a single
`heimr apply` installs it first and then assigns it.

[`heimr undo`](undo.md) restores the previous app, for which macOS asks again.
If a kind was not opened by any app before, the new app is kept, because macOS
provides no way to remove the assignment.
