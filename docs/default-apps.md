# Default apps

macOS remembers which app opens web pages, mail, other links and each kind of
file. heimr keeps these choices in the repository:

```toml
[default_apps]
browser = "com.apple.Safari"
mail = "com.apple.mail"
".md" = "com.microsoft.VSCode"
"ssh:" = "com.apple.Terminal"
"public.plain-text" = "com.apple.TextEdit"
```

On the left stands the kind, on the right the app, by its bundle id or its name.
A bundle id stays the same when an app is renamed or lies in another folder.
Needs heimr 0.4.0. An older heimr reports the section as unknown and applies
nothing until it is updated.

| Kind | What it stands for |
|---|---|
| `browser` | web pages and web links, `http` and `https` together |
| `mail` | links that start a mail |
| `".md"` | files with this extension |
| `"ssh:"` | links with this scheme |
| `"public.plain-text"` | files of this type, for those who know the identifier macOS uses |

A layer closer to the Mac decides for each kind on its own, so one Mac can have
another browser and share the rest.

## Choose an app

```console
$ heimr default-app set browser Safari
the Mac has Firefox (org.mozilla.firefox)

✓ Set default_apps browser = "com.apple.Safari" in shared.
  ("heimr apply" writes it to this Mac)
```

`set` changes only the repository. If the app is installed on this Mac, heimr
finds it by its name and stores the bundle id. Otherwise it stores what you
typed and says that the app is missing. The name is the one the app has in the
Finder with the system in English, such as `Preview`.

`heimr set default_apps browser Safari` does the same. With `--to here` the
choice applies to this Mac alone, and `heimr default-app unset browser` takes it
out of the repository again. The Mac then keeps the app it has.

If you chose an app on the Mac itself, `heimr capture default_apps` writes it to
the repository. If the repository has no `[default_apps]` for this Mac yet,
`--all` stores the browser, the mail app and every app you chose.

## macOS asks first

Links other than web pages change at once. For the browser and for every kind of
file macOS shows a question at the screen, and nothing changes until somebody
answers it. heimr says so before it starts:

```console
$ heimr apply default_apps
AREA          ENTRY      CHANGE
default_apps  .md files  Visual Studio Code (com.microsoft.VSCode) instead of TextEdit (com.apple.TextEdit)
default_apps  browser    Safari (com.apple.Safari) instead of Firefox (org.mozilla.firefox)

macOS asks at the screen before it changes the app for .md files, browser, one question after the other; click the button that names the new app each time
```

heimr puts one question after the other and waits up to two minutes for each.
Ctrl-C stops the waiting. If you keep the old app or don't answer, the entry
counts as not applied and the others go on. After two questions in a row without
an answer, heimr leaves the remaining ones for the next run. A question that is
still open stays open, and answering it later changes the app.

Without a terminal, over SSH or when [another Mac](fleet.md) asks for it, heimr
leaves these entries out and names the reason. Mail and other links are changed
there. The [agent](agent.md) never changes default apps.

## Extensions that belong together

macOS assigns apps to types, and several extensions can share one. `.md` and
`.markdown` are an example, so choosing an app for one of them changes both.
One line in the repository is enough. If it names different apps for two
extensions of one type, `heimr check` warns about it, and heimr changes neither
until they agree.

Changing the browser can also change the app for `.html` files. If the
repository has an entry for them, heimr says that it went along and names the
command that changes it back.

Newer versions of macOS keep one app for both, so choosing one for `.html` files
changes the browser too. heimr looks after each change and says when that
happened. `heimr check` warns if the repository names different apps for the
two, because on such a Mac each `heimr apply` would undo the other entry. Name
the same app for both there.

## See what is set

```console
$ heimr default-app list
KIND     LISTED IN        REPO                       THIS MAC                       ABOUT
browser  shared           Safari (com.apple.Safari)  Firefox (org.mozilla.firefox)
.md      machine:Laptop   Nova                       TextEdit (com.apple.TextEdit)  Nova is not installed on this Mac
mail     not in the repo  —                          Mail (com.apple.mail)

✓ 2 default apps listed for this Mac, 2 different here.
  ("heimr apply default_apps" changes this Mac to what the repo says)
```

`--json` prints the same for a script. As soon as the repository has a
`[default_apps]` section, `heimr status` also shows the apps you chose on this
Mac that aren't on the list, as `unmanaged`.

An app that isn't installed is named in `status`, and its entry waits. If it is
also on the list of [packages](packages.md), one `heimr apply` installs it first
and makes it the default afterwards.

[`heimr undo`](undo.md) gives the earlier app back, and macOS asks again. If no
app opened a kind before, it stays with the new one, because macOS offers no way
back to that.
