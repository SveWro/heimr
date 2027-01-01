# Commands

This page lists every command and flag, as shown by the help pages of heimr.
Examples of the common ones are given in [Everyday use](everyday.md).

Every command accepts these options. The exceptions for `--project` and `--json`
are stated in their descriptions:

```text
  --repo <DIR>      Repository with heimr.toml (default: HEIMR_REPO, then the
                    current directory if it has one, then ~/.config/heimr/repo)
  --project <NAME>  Repository by the name heimr projects add gave it, instead
                    of --repo; projects, init, bootstrap and login-items take
                    none
  --machine <NAME>  Act as this machine (default: HEIMR_MACHINE, then the
                    computer name)
  --state <FILE>    Local last-synced state file (default: HEIMR_STATE, then
                    under ~/Library/Application Support/heimr)
  --json            Machine-readable output, for status, plan, login-items,
                    services list, default-app list, machine list, profile list,
                    fleet status, fleet plan and fleet doctor
  --color <WHEN>    When to use color; auto follows NO_COLOR and whether the
                    output is a terminal
  --no-color        Turn color off, the same as --color never
  -q, --quiet       Only warnings and errors, and no questions
  --wide            Never shorten a value to fit the line
  -v, --verbose     Show every command heimr runs and the lines brew, mas, cargo
                    and rustup print as they come
  -h, --help        Show this help
  -V, --version     Show the version number
```

## heimr status

```text
Repo, Mac and last-synced value per entry, with a suggestion

USAGE
  heimr status [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, services, default_apps, defaults,
            apps, appearance, menubar, terminal, dock, wallpaper, headless,
            system; any other word is taken as the filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  -a, --all         Show entries that are in sync as well
  --outdated        Only packages with a newer version, installed and available
                    side by side
  -h, --help        Show this help

EXAMPLES
  heimr status
  heimr status dock
  heimr status defaults com.apple.dock
  heimr status --outdated

SEE ALSO
  heimr diff
  heimr plan
  heimr apply
  heimr capture
```

## heimr diff

```text
The differing values in full, with the layer of each entry

USAGE
  heimr diff [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, services, default_apps, defaults,
            apps, appearance, menubar, terminal, dock, wallpaper, headless,
            system; any other word is taken as the filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr diff
  heimr diff defaults com.apple.dock

SEE ALSO
  heimr status
  heimr capture
```

## heimr plan

```text
What apply would run; exit 2 when there is something to do

USAGE
  heimr plan [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, services, default_apps, defaults,
            apps, appearance, menubar, terminal, dock, wallpaper, headless,
            system; any other word is taken as the filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  --all             Take the repo's side for every difference, as apply --all
                    does: new, conflicting and locally changed entries
  -h, --help        Show this help

EXAMPLES
  heimr plan
  heimr plan packages
  heimr plan --all

SEE ALSO
  heimr apply
  heimr status
```

## heimr apply

```text
Make the Mac match the repo where the repo changed

USAGE
  heimr apply [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, services, default_apps, defaults,
            apps, appearance, menubar, terminal, dock, wallpaper, headless,
            system; any other word is taken as the filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  --all             Take the repo's side for every difference, including local
                    changes
  -y, --yes         Do not ask before writing
  --replace         Move an app Homebrew cannot take over to the Trash and
                    install Homebrew's
  --no-quit         Leave apps running whose values changed; they read the new
                    values when reopened
  --add-shell       Add a login shell from Homebrew to /etc/shells without
                    asking; with --yes alone it is not added
  -h, --help        Show this help

EXAMPLES
  heimr apply
  heimr apply packages ripgrep
  heimr apply terminal --all
  heimr apply packages --replace
  heimr apply system shell --add-shell

SEE ALSO
  heimr plan
  heimr undo
  heimr capture
```

## heimr undo

```text
Revert what the last apply changed on this Mac

USAGE
  heimr undo [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, services, default_apps, defaults,
            apps, appearance, menubar, terminal, dock, wallpaper, headless,
            system; any other word is taken as the filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  --list            List the recorded runs of apply and change nothing
  --packages        Also remove packages that run installed
  -y, --yes         Do not ask before writing
  --no-quit         Leave apps running whose values changed; they read the old
                    values when reopened
  -h, --help        Show this help

EXAMPLES
  heimr undo
  heimr undo --list
  heimr undo files .zshrc
  heimr undo --packages

SEE ALSO
  heimr apply
  heimr status
  heimr capture
```

## heimr capture

```text
Write this Mac's side into the repo where the Mac changed

USAGE
  heimr capture [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, services, default_apps, defaults,
            apps, appearance, menubar, terminal, dock, wallpaper, headless,
            system; any other word is taken as the filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  --all             Take this Mac's side for every difference
  --to <LAYER>      Write into this layer: here (this Mac), shared (all Macs) or
                    profile:<name>
  --move            Also move entries that are already in sync into --to
  -y, --yes         Write without asking which entries to take or which layer to
                    write them to
  --allow-text      Store the new lines of a file with references without
                    asking, even if a secret could be in there
  -h, --help        Show this help

EXAMPLES
  heimr capture
  heimr capture dock --to shared
  heimr capture defaults com.apple.dock/tilesize --to here
  heimr capture files ~/.npmrc --allow-text

SEE ALSO
  heimr status
  heimr diff
  heimr commit
```

## heimr upgrade

```text
Upgrade outdated packages, extensions, Rust toolchains and heimr itself after a
confirmation; the answer p selects individual ones

USAGE
  heimr upgrade [OPTIONS] [NAMES]...

ARGUMENTS
  [NAMES]  Packages to upgrade, by name or id; a source such as npm means all it
           has, and none means everything that is behind

OPTIONS
  --except <NAMES>  Leave these packages unchanged, comma-separated
  -y, --yes         Do not ask before upgrading
  --no-quit         Leave apps running while Homebrew updates them
  -h, --help        Show this help

EXAMPLES
  heimr upgrade
  heimr upgrade ansible node
  heimr upgrade npm
  heimr upgrade --except docker-desktop
  heimr upgrade --yes --no-quit

SEE ALSO
  heimr status --outdated
  heimr apply
```

## heimr record

```text
Snapshot every preference domain, wait while a setting is changed, then list the
keys that changed

USAGE
  heimr record [OPTIONS]

OPTIONS
  --wait <SECONDS>   Pause this long instead of waiting for Return
  --no-prompt        Only list the changes and do not offer to track them
  --domain <DOMAIN>  Watch one domain only
  --to <LAYER>       Layer to write to: here, shared or profile:<name> for one
                     of this Mac's profiles
  -h, --help         Show this help

EXAMPLES
  heimr record
  heimr record --domain com.apple.dock --wait 30

SEE ALSO
  heimr set
  heimr capture
```

## heimr search

```text
Search Homebrew, the taps on this Mac, user-defined casks and the App Store,
with source, publisher, repo and installed state

USAGE
  heimr search [OPTIONS] <TEXT>

ARGUMENTS
  <TEXT>  Name, app, command or a word of the description

OPTIONS
  --formula         Command-line tools and libraries only (Homebrew formulae)
  --cask            Apps, fonts and whatever else Homebrew ships as a cask
  --offline         Skip the App Store lookup
  --limit <LIMIT>   Number of matches to show from Homebrew and from the App
                    Store (default: 15)
  -h, --help        Show this help

EXAMPLES
  heimr search ripgrep
  heimr search "Final Cut Pro"
  heimr search firefox --cask

SEE ALSO
  heimr add
```

## heimr add

```text
Add a package to heimr.toml, sorted, comments kept

USAGE
  heimr add [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  Formula, cask, tap or tool name; a user-defined cask in Casks/ is
          recognized

OPTIONS
  --type <KIND>     formula, cask, tap, vscode, cargo, go, npm or uv, if the
                    index does not determine the type
  --mas <ID>        App Store id; the name becomes the display name
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name> (default: shared)
  --appdir <DIR>    Install the cask's app into this folder instead of
                    /Applications
  -h, --help        Show this help

EXAMPLES
  heimr add ripgrep
  heimr add firefox --to here
  heimr add "Final Cut Pro" --mas 424389933

SEE ALSO
  heimr search
  heimr remove
  heimr apply
  heimr commit
```

## heimr import

```text
Import the packages and services of a Brewfile into heimr.toml

USAGE
  heimr import [OPTIONS] [BREWFILE]

ARGUMENTS
  [BREWFILE]  The file, or - to read what another command pipes into heimr;
              without it ./Brewfile, ~/.Brewfile or ~/.config/homebrew/Brewfile

OPTIONS
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name> (default: shared)
  -y, --yes         Do not ask before writing
  -h, --help        Show this help

EXAMPLES
  heimr import
  heimr import ~/dotfiles/Brewfile --to here
  brew bundle dump --file=- | heimr import - --yes

SEE ALSO
  heimr add
  heimr plan
  heimr commit
```

## heimr remove

```text
Remove a package from heimr.toml without uninstalling it

USAGE
  heimr remove [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  The package as heimr.toml lists it; an App Store app by name or id

OPTIONS
  --type <KIND>     formula, cask, tap, mas, vscode, cargo, go, npm or uv when
                    the name is listed as more than one
  --to <LAYER>      Take it from this layer only: here, shared, profile:<name>
                    or machine:<name> (default: every layer this Mac uses)
  -h, --help        Show this help

EXAMPLES
  heimr remove ripgrep
  heimr remove firefox --to here
  heimr remove jq --type cask

SEE ALSO
  heimr add
  heimr prune
  heimr commit
```

## heimr ignore

```text
Add a package that was installed intentionally to the ignore list

USAGE
  heimr ignore [OPTIONS] <PACKAGE>...

ARGUMENTS
  <PACKAGE>  Packages as heimr status shows them, of any kind; an App Store app
             by name or id

OPTIONS
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name> (default: shared)
  -h, --help        Show this help

EXAMPLES
  heimr ignore rectangle
  heimr ignore jq wget --to here
  heimr ignore 'cask docker'

SEE ALSO
  heimr unignore
  heimr add
  heimr prune
```

## heimr unignore

```text
Remove a package from the ignore list

USAGE
  heimr unignore [OPTIONS] <PACKAGE>...

ARGUMENTS
  <PACKAGE>  Packages on the ignore list

OPTIONS
  --to <LAYER>      Change this layer only: here, shared, profile:<name> or
                    machine:<name> (default: every layer this Mac uses)
  -h, --help        Show this help

EXAMPLES
  heimr unignore rectangle
  heimr unignore jq --to here

SEE ALSO
  heimr ignore
  heimr add
  heimr status
```

## heimr set

```text
Set a preference key in the repo, typed like the value the Mac has

USAGE
  heimr set [OPTIONS] <DOMAIN> <KEY> <VALUE>

ARGUMENTS
  <DOMAIN>  Preference domain such as com.apple.dock, or an area: appearance,
            default_apps, menubar, wallpaper, headless, system, sudo or manage;
            with --app the app's name, its domain or -
  <KEY>     The key, as defaults read shows it, or the name of the setting in
            the area
  <VALUE>   The value; heimr types it like the Mac's value unless --type
            specifies otherwise

OPTIONS
  --type <TYPE>      bool, int, float, string, date, data (Base64), list or dict
                     (both JSON) when the Mac does not have the key yet
  --host             Per-host key, as defaults -currentHost writes it
  --app <NAME>       Write under [apps.<name>.values] instead of [defaults]
  --domain <DOMAIN>  Domain of a new app, when heimr should not read it from the
                     installed one
  --sha256 <SUM>     Checksum of the picture behind heimr set wallpaper url
  --to <LAYER>       Layer to write to: here, shared, profile:<name> or
                     machine:<name>
  -h, --help         Show this help

EXAMPLES
  heimr set com.apple.dock tilesize 48
  heimr set com.apple.finder ShowPathbar true --to here
  heimr set com.example.editor colors '["red", "blue"]' --type list
  heimr set Stats CPU_state true --app Stats
  heimr set appearance dark true
  heimr set menubar TimeMachine show
  heimr set default_apps browser Safari
  heimr set headless sleep 0 --to here
  heimr set system timezone Europe/Berlin
  heimr set wallpaper file ~/Pictures/harbor.jpg --to here

SEE ALSO
  heimr unset
  heimr reset
  heimr record
```

## heimr unset

```text
Stop managing a preference key; the Mac keeps its value

USAGE
  heimr unset [OPTIONS] <DOMAIN> [KEY]

ARGUMENTS
  <DOMAIN>  Preference domain such as com.apple.dock, or an area; with --app the
            app's name, its domain or -
  [KEY]     The key, as defaults read shows it; only wallpaper works without one

OPTIONS
  --host            Per-host key, as defaults -currentHost writes it
  --app <NAME>      The key is stored under [apps.<name>.values]
  --to <LAYER>      Remove it from this layer only: here, shared, profile:<name>
                    or machine:<name> (default: every layer this Mac uses)
  -h, --help        Show this help

EXAMPLES
  heimr unset com.apple.dock tilesize
  heimr unset NSGlobalDomain AppleShowAllExtensions
  heimr unset appearance dark

SEE ALSO
  heimr set
  heimr reset
```

## heimr reset

```text
Require a preference key to be absent (factory setting)

USAGE
  heimr reset [OPTIONS] <DOMAIN> <KEY>

ARGUMENTS
  <DOMAIN>  Preference domain such as com.apple.dock
  <KEY>     The key, as defaults read shows it

OPTIONS
  --host            Per-host key, as defaults -currentHost writes it
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr reset com.apple.dock autohide-delay
  heimr reset com.apple.finder FXPreferredViewStyle --to here
  heimr reset NSGlobalDomain com.apple.trackpad.scrollBehavior --host

SEE ALSO
  heimr set
  heimr unset
```

## heimr services

```text
Services that start at login: those of Homebrew formulae and user-defined launch
agents

USAGE
  heimr services [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list     The services of the repo and this Mac, with layer, state and program
  add      Add a service to the repo; heimr apply starts it now and at every
           login
  remove   Remove a service from the repo; it keeps running without --stop
  start    Start a service on this Mac, now and at every login
  stop     Stop a service on this Mac, now and at every login
  restart  Stop a service on this Mac and start it again

EXAMPLES
  heimr services list
  heimr services add redis
  heimr services stop redis

SEE ALSO
  heimr status services
  heimr apply services
```

### heimr services list

```text
The services of the repo and this Mac, with layer, state and program

USAGE
  heimr services list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr services list
  heimr services list --json

SEE ALSO
  heimr status services
  heimr login-items
```

### heimr services add

```text
Add a service to the repo; heimr apply starts it now and at every login

USAGE
  heimr services add [OPTIONS] <NAME>...

ARGUMENTS
  <NAME>  Name of the formula, or label of the launch agent (its file name
          without .plist)

OPTIONS
  --brew            The names are formulae
  --agent           The names are labels of launch agents
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name> (default: the one that has the formula or the
                    property list, else shared)
  -h, --help        Show this help

EXAMPLES
  heimr services add redis postgresql@17
  heimr services add com.example.backup --to here

SEE ALSO
  heimr apply services
  heimr files add
```

### heimr services remove

```text
Remove a service from the repo; it keeps running without --stop

USAGE
  heimr services remove [OPTIONS] <NAME>...

ARGUMENTS
  <NAME>  Name of the formula, or label of the launch agent (its file name
          without .plist)

OPTIONS
  --brew            The names are formulae
  --agent           The names are labels of launch agents
  --stop            Also stop it on this Mac
  --to <LAYER>      Remove it from this layer only: here, shared, profile:<name>
                    or machine:<name> (default: every layer this Mac uses)
  -h, --help        Show this help

EXAMPLES
  heimr services remove redis
  heimr services remove com.example.backup --stop

SEE ALSO
  heimr services stop
  heimr services add
```

### heimr services start

```text
Start a service on this Mac, now and at every login

USAGE
  heimr services start [OPTIONS] <NAME>...

ARGUMENTS
  <NAME>  Name of the formula, or label of the launch agent (its file name
          without .plist)

OPTIONS
  --brew            The names are formulae
  --agent           The names are labels of launch agents
  -h, --help        Show this help

EXAMPLES
  heimr services start redis
  heimr services start --agent com.example.backup

SEE ALSO
  heimr services stop
  heimr services list
```

### heimr services stop

```text
Stop a service on this Mac, now and at every login

USAGE
  heimr services stop [OPTIONS] <NAME>...

ARGUMENTS
  <NAME>  Name of the formula, or label of the launch agent (its file name
          without .plist)

OPTIONS
  --brew            The names are formulae
  --agent           The names are labels of launch agents
  -h, --help        Show this help

EXAMPLES
  heimr services stop redis
  heimr services stop --agent com.example.backup

SEE ALSO
  heimr services start
  heimr services remove
```

### heimr services restart

```text
Stop a service on this Mac and start it again

USAGE
  heimr services restart [OPTIONS] <NAME>...

ARGUMENTS
  <NAME>  Name of the formula, or label of the launch agent (its file name
          without .plist)

OPTIONS
  --brew            The names are formulae
  --agent           The names are labels of launch agents
  -h, --help        Show this help

EXAMPLES
  heimr services restart redis
  heimr services restart com.example.backup

SEE ALSO
  heimr services list
```

## heimr default-app

```text
Define in the repo which apps open web pages, mail, links and kinds of files

USAGE
  heimr default-app [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list   The default apps of the repo and this Mac side by side, with layer
  set    Specify in the repo which app opens a kind; heimr apply changes this
         Mac
  unset  Remove a kind from the repo; this Mac keeps the app it has

EXAMPLES
  heimr default-app list
  heimr default-app set browser Safari
  heimr default-app set .md TextEdit --to here

SEE ALSO
  heimr status default_apps
  heimr apply default_apps
```

### heimr default-app list

```text
The default apps of the repo and this Mac side by side, with layer

USAGE
  heimr default-app list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr default-app list
  heimr default-app list --json

SEE ALSO
  heimr status default_apps
  heimr capture default_apps
```

### heimr default-app set

```text
Specify in the repo which app opens a kind; heimr apply changes this Mac

USAGE
  heimr default-app set [OPTIONS] <KIND> <APP>

ARGUMENTS
  <KIND>  browser, mail, an extension such as .md, a scheme such as ssh: or a
          type such as public.plain-text
  <APP>   Name of the app, or its bundle id

OPTIONS
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr default-app set browser Safari
  heimr default-app set mail com.apple.mail
  heimr default-app set .md TextEdit --to here
  heimr default-app set ssh: Terminal

SEE ALSO
  heimr apply default_apps
  heimr default-app unset
```

### heimr default-app unset

```text
Remove a kind from the repo; this Mac keeps the app it has

USAGE
  heimr default-app unset [OPTIONS] <KIND>

ARGUMENTS
  <KIND>  browser, mail, an extension such as .md, a scheme such as ssh: or a
          type such as public.plain-text

OPTIONS
  --to <LAYER>      Remove it from this layer only: here, shared, profile:<name>
                    or machine:<name> (default: every layer this Mac uses)
  -h, --help        Show this help

EXAMPLES
  heimr default-app unset .md
  heimr default-app unset browser --to here

SEE ALSO
  heimr default-app set
  heimr default-app list
```

## heimr dock

```text
Edit the Dock lists in the repo

USAGE
  heimr dock [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list    Repo list and this Mac's Dock side by side
  add     Add an app or folder to the list
  remove  Remove an entry from the list
  move    Move an entry to another place on its side
  spacer  Insert a spacer

EXAMPLES
  heimr dock list
  heimr dock add /Applications/Safari.app

SEE ALSO
  heimr dock add
  heimr dock remove
  heimr dock move
  heimr dock spacer
  heimr capture dock
```

### heimr dock list

```text
Repo list and this Mac's Dock side by side

USAGE
  heimr dock list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr dock list
  heimr dock list --machine Mini

SEE ALSO
  heimr dock add
  heimr dock remove
```

### heimr dock add

```text
Add an app or folder to the list

USAGE
  heimr dock add [OPTIONS] <PATH>

ARGUMENTS
  <PATH>  Path of the app or folder, ~ allowed

OPTIONS
  --after <ENTRY>   Insert after this entry
  --before <ENTRY>  Insert before this entry
  --right           The right side (folders and documents)
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr dock add /Applications/Safari.app
  heimr dock add ~/Downloads --right

SEE ALSO
  heimr dock remove
  heimr dock spacer
```

### heimr dock remove

```text
Remove an entry from the list

USAGE
  heimr dock remove [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  App name, path or spacer

OPTIONS
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr dock remove Safari
  heimr dock remove spacer --to shared

SEE ALSO
  heimr dock add
  heimr dock list
```

### heimr dock move

```text
Move an entry to another place on its side

USAGE
  heimr dock move <NAME> --before <ENTRY>|--after <ENTRY>|--first|--last

ARGUMENTS
  <NAME>  App name, path or spacer; of several spacers the last one moves

OPTIONS
  --before <ENTRY>  Put it before this entry
  --after <ENTRY>   Put it after this entry
  --first           Put it at the beginning of its side
  --last            Put it at the end of its side
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr dock move Safari --first
  heimr dock move Mail --after Safari
  heimr dock move spacer --before Terminal

SEE ALSO
  heimr dock add
  heimr dock list
```

### heimr dock spacer

```text
Insert a spacer

USAGE
  heimr dock spacer [OPTIONS]

OPTIONS
  --small           A small spacer
  --flex            A flexible spacer
  --after <ENTRY>   Insert after this entry
  --before <ENTRY>  Insert before this entry
  --right           The right side
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr dock spacer --after Safari
  heimr dock spacer --small --right

SEE ALSO
  heimr dock add
  heimr dock list
```

## heimr files

```text
Manage dotfiles from ~

USAGE
  heimr files [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list     The files heimr manages for this Mac, with layer, copy and state
  add      Copy a file or a folder from ~ into the repo and manage it from now
           on
  refresh  Write the files with references again, with the values 1Password and
           the keychain have now
  remove   Stop managing a file, or every file in a folder, and remove the
           copies from the repo; the Mac keeps the files unless --delete is
           given

EXAMPLES
  heimr files list
  heimr files add ~/.zshrc

SEE ALSO
  heimr files add
  heimr files remove
  heimr capture files
```

### heimr files list

```text
The files heimr manages for this Mac, with layer, copy and state

USAGE
  heimr files list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr files list
  heimr files list --machine Mini

SEE ALSO
  heimr files add
  heimr diff files
```

### heimr files add

```text
Copy a file or a folder from ~ into the repo and manage it from now on

USAGE
  heimr files add [OPTIONS] <PATH>

ARGUMENTS
  <PATH>  Path under ~, e.g. ~/.zshrc; a relative path counts from ~

OPTIONS
  --mode <OCTAL>        File mode to apply, e.g. 600
  --early               Write it first among the dotfiles (for example an SSH
                        config the others need)
  --secret <REFERENCE>  Put this reference where its value is in the file, e.g.
                        op://Private/npm/token; repeatable
  --plain               Store the file as it is; secrets that heimr filled in
                        for references have to be removed from it first
  --allow-text          Store the new lines of a file with references without
                        asking, even if a secret could be in there
  --exclude <PATTERN>   Leave this out of a folder, e.g. lazy-lock.json or
                        '*.log'; one with a slash inside, such as lua/tmp,
                        counts from the folder; repeatable
  --follow              Store what a symbolic link points at, in a folder for
                        every link to a file
  -y, --yes             Do not ask before adding a folder
  --to <LAYER>          Layer to write to: here, shared, profile:<name> or
                        machine:<name>
  -h, --help            Show this help

EXAMPLES
  heimr files add ~/.zshrc
  heimr files add ~/.ssh/config --mode 600 --early
  heimr files add ~/.npmrc --secret op://Private/npm/token
  heimr files add ~/.config/nvim --exclude lazy-lock.json
  heimr files add ~/.zshrc --follow

SEE ALSO
  heimr files refresh
  heimr files remove
  heimr capture files
```

### heimr files refresh

```text
Write the files with references again, with the values 1Password and the
keychain have now

USAGE
  heimr files refresh [OPTIONS] [FILES]...

ARGUMENTS
  [FILES]  Paths under ~; none means every file with references

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr files refresh
  heimr files refresh ~/.npmrc

SEE ALSO
  heimr files add
  heimr files list
```

### heimr files remove

```text
Stop managing a file, or every file in a folder, and remove the copies from the
repo; the Mac keeps the files unless --delete is given

USAGE
  heimr files remove [OPTIONS] <PATH>

ARGUMENTS
  <PATH>  Path under ~, e.g. ~/.zshrc; a relative path counts from ~

OPTIONS
  --to <LAYER>      Layer to remove it from (default: the layer that provides
                    it)
  --delete          Also move the file on this Mac to the Trash, if it is the
                    stored copy
  --force           With --delete, move the file to the Trash even if it has
                    changes of its own
  -y, --yes         Do not ask before removing a folder or a copy that exists
                    nowhere else
  -h, --help        Show this help

EXAMPLES
  heimr files remove ~/.zshrc
  heimr files remove ~/.zshrc --to here
  heimr files remove ~/.oldrc --delete
  heimr files remove ~/.config/nvim

SEE ALSO
  heimr files add
```

## heimr prune

```text
Remove packages that are not in the repo, all or the ones named; preview without
--yes

USAGE
  heimr prune [OPTIONS] [NAME]...

ARGUMENTS
  [NAME]  Remove only these, named as heimr status shows them, including apps
          installed by hand

OPTIONS
  --zap             Also remove casks' leftover files (brew uninstall --zap);
                    for an app installed by hand, the leftovers its cask names
                    are moved to the Trash
  -y, --yes         Remove the packages; without it heimr only prints a preview
  -h, --help        Show this help

EXAMPLES
  heimr prune
  heimr prune --yes
  heimr prune lm-studio
  heimr prune lm-studio --zap --yes
  heimr prune cargo/trunk --yes

SEE ALSO
  heimr status
  heimr add
  heimr apply
```

## heimr docs

```text
Write the catalog from heimr.toml to docs/catalog.md, or to the file that
[settings] catalog names

USAGE
  heimr docs [OPTIONS]

OPTIONS
  --check           Only report whether the catalog is up to date (exit 2 when
                    not)
  -h, --help        Show this help

EXAMPLES
  heimr docs
  heimr docs --check

SEE ALSO
  heimr commit
```

## heimr check

```text
Find problems in the repo: unknown keys, unknown packages, missing files, paths
outside the repo, secrets

USAGE
  heimr check [OPTIONS]

OPTIONS
  --staged          Also check the staged files and load the staged heimr.toml
                    for every machine (used by the pre-commit hook)
  -h, --help        Show this help

EXAMPLES
  heimr check
  heimr check --staged

SEE ALSO
  heimr hook
  heimr commit
```

## heimr config

```text
How the repo resolves for this machine

USAGE
  heimr config [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr config
  heimr config --machine Mini

SEE ALSO
  heimr status
```

## heimr hook

```text
The pre-commit hook that runs heimr check --staged in this clone

USAGE
  heimr hook [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  install    Install the pre-commit hook in this clone
  uninstall  Remove heimr's hook; a user-defined hook remains
  status     Whether the hook is installed

EXAMPLES
  heimr hook install
  heimr hook status

SEE ALSO
  heimr check --staged
```

### heimr hook install

```text
Install the pre-commit hook in this clone

USAGE
  heimr hook install [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr hook install
  heimr hook status

SEE ALSO
  heimr check --staged
```

### heimr hook uninstall

```text
Remove heimr's hook; a user-defined hook remains

USAGE
  heimr hook uninstall [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr hook uninstall
  heimr hook status

SEE ALSO
  heimr hook install
```

### heimr hook status

```text
Whether the hook is installed

USAGE
  heimr hook status [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr hook status
  heimr hook status --repo ~/mac-config

SEE ALSO
  heimr hook install
  heimr check --staged
```

## heimr cask

```text
Manage user-defined casks, with this repository as a Homebrew tap

USAGE
  heimr cask [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list  User-defined casks under Casks/, with version, checksum and where they
        are listed
  pin   Fetch the official cask, pin it to a version, verify the download and
        add it to the layer given by --to

EXAMPLES
  heimr cask list
  heimr cask pin nova 12.4

SEE ALSO
  heimr add
  heimr apply packages
```

### heimr cask list

```text
User-defined casks under Casks/, with version, checksum and where they are
listed

USAGE
  heimr cask list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr cask list
  heimr cask pin nova 12.4

SEE ALSO
  heimr add
  heimr apply packages
```

### heimr cask pin

```text
Fetch the official cask, pin it to a version, verify the download and add it to
the layer given by --to

USAGE
  heimr cask pin [OPTIONS] <NAME> <VERSION>

ARGUMENTS
  <NAME>     Official cask token, e.g. nova
  <VERSION>  Version to pin, e.g. 12.4

OPTIONS
  --no-verify       Skip the download and write sha256 :no_check
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name> (default: shared)
  -h, --help        Show this help

EXAMPLES
  heimr cask pin nova 12.4
  heimr cask pin nova 12.4 --to here

SEE ALSO
  heimr cask list
  heimr apply packages
```

## heimr doctor

```text
Check the Mac before the first apply: permissions, tools, conflicts, apps
installed by hand

USAGE
  heimr doctor [OPTIONS]

OPTIONS
  --interfaces      Only check whether Homebrew and mas respond the way heimr
                    expects, and how this heimr is updated
  --remote          Only check remote control: the grant, agent, poll and keys,
                    and whether Git reaches the repository without a prompt
  -h, --help        Show this help

EXAMPLES
  heimr doctor
  heimr doctor --interfaces
  heimr doctor --remote
  heimr doctor --repo ~/mac-config

SEE ALSO
  heimr bootstrap
  heimr apply
```

## heimr login-items

```text
Show the apps macOS opens at login and the programs it lets run in the
background, after asking for administrator rights

USAGE
  heimr login-items [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr login-items
  heimr login-items --wide
  heimr login-items --json

SEE ALSO
  heimr doctor
```

## heimr uninstall

```text
Remove heimr from this Mac: the agent, remote control, the Git hook, its notes,
logs and keys; settings, packages, dotfiles and the repository remain

USAGE
  heimr uninstall [OPTIONS]

OPTIONS
  --dry-run         Show what would be removed and change nothing
  --program         Remove the program too, the way it was installed: Homebrew,
                    Cargo or the installer
  --keys            Also delete the SSH keys heimr made on this Mac; without it
                    heimr asks
  --all-projects    Every repository that heimr manages on this Mac
  -y, --yes         Do not ask; the keys remain unless --keys is given
  -h, --help        Show this help

EXAMPLES
  heimr uninstall --dry-run
  heimr uninstall --keys --program
  heimr --project work uninstall

SEE ALSO
  heimr fleet remove
  heimr remote off
```

## heimr bootstrap

```text
Install Command Line Tools and, except on an Intel Mac, Homebrew, and prepare a
key for the Git host

USAGE
  heimr bootstrap [OPTIONS]

OPTIONS
  --ssh-key <NAME>  Create ~/.ssh/<name> for the Git host and print its public
                    key
  --no-wait         Do not wait for the Command Line Tools installer
  -y, --yes         Add the line that loads Homebrew to ~/.zprofile without
                    asking
  -h, --help        Show this help

EXAMPLES
  heimr bootstrap
  heimr bootstrap --ssh-key id_ed25519
  heimr bootstrap --yes

SEE ALSO
  heimr init
  heimr doctor
```

## heimr init

```text
Clone a config repository or start one, add this machine, install the hook

USAGE
  heimr init [OPTIONS] [SOURCE]

ARGUMENTS
  [SOURCE]  Git URL or local path of the config repository

OPTIONS
  --new             Start a new repository by writing heimr.toml into a new
                    folder, or into a clone that has none
  -h, --help        Show this help

EXAMPLES
  heimr init https://git.example.org/me/mac-config.git
  heimr init ~/mac-config
  heimr init --new

SEE ALSO
  heimr bootstrap
  heimr sync
```

## heimr projects

```text
Name the repositories from which other Macs are controlled, and select one with
--project

USAGE
  heimr projects [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  add          Register the folder of a repository under a name
  list         The projects of this Mac and its part in each
  rename       List a project under another name; its folder remains where it is
  remove       Remove a project from the list; its folder remains
  base         Give a project a base, the settings several projects share
  update-base  Copy the base into the projects and commit it there

EXAMPLES
  heimr projects list
  heimr projects add ~/Developer/office --name office
  heimr --project office fleet status

SEE ALSO
  heimr fleet status
  heimr init
```

### heimr projects add

```text
Register the folder of a repository under a name

USAGE
  heimr projects add [OPTIONS] <PATH>

ARGUMENTS
  <PATH>  Folder of a repository that is already on this Mac

OPTIONS
  --name <NAME>     Name for --project (default: the name of the folder)
  --control         Write control = true for this Mac into heimr.toml, so that
                    heimr never changes it from this repository
  -h, --help        Show this help

EXAMPLES
  heimr projects add ~/Developer/office
  heimr projects add ~/Developer/studio --name film
  heimr projects add ~/Developer/office --control

SEE ALSO
  heimr projects list
  heimr fleet add
```

### heimr projects list

```text
The projects of this Mac and its part in each

USAGE
  heimr projects list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr projects list
  heimr projects add ~/Developer/office --name office
  heimr --project office fleet status

SEE ALSO
  heimr fleet status
  heimr init
```

### heimr projects rename

```text
List a project under another name; its folder remains where it is

USAGE
  heimr projects rename [OPTIONS] <OLD> <NEW>

ARGUMENTS
  <OLD>  Name as heimr projects list shows it
  <NEW>  New name for --project

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr projects rename office work
  heimr --project work status

SEE ALSO
  heimr projects list
  heimr projects remove
```

### heimr projects remove

```text
Remove a project from the list; its folder remains

USAGE
  heimr projects remove [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  Name as heimr projects list shows it

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr projects remove office
  heimr projects list

SEE ALSO
  heimr projects add
```

### heimr projects base

```text
Give a project a base, the settings several projects share

USAGE
  heimr projects base [OPTIONS] <PROJECT> [FOLDER]

ARGUMENTS
  <PROJECT>  Name as heimr projects list shows it
  [FOLDER]   Folder with a committed base.toml, in a Git repository on this Mac

OPTIONS
  --none            Remove the base, and remove base.toml from the project with
                    a commit
  -y, --yes         With --none: commit without asking
  -h, --help        Show this help

EXAMPLES
  heimr projects base office ~/Developer/common
  heimr projects base office --none

SEE ALSO
  heimr projects update-base
  heimr projects list
```

### heimr projects update-base

```text
Copy the base into the projects and commit it there

USAGE
  heimr projects update-base [OPTIONS] [PROJECT]...

ARGUMENTS
  [PROJECT]  Projects to update (default: all with a base)

OPTIONS
  -y, --yes         Commit without asking, except where a copy may be newer than
                    the base here
  -h, --help        Show this help

EXAMPLES
  heimr projects update-base
  heimr projects update-base office film --yes

SEE ALSO
  heimr projects base
  heimr commit
```

## heimr machine

```text
List, add, rename and remove the [machine] sections of heimr.toml

USAGE
  heimr machine [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list    The Macs in heimr.toml, their profiles and what each sets itself
  add     Add a [machine] section for a Mac
  rename  Give a Mac another name, in heimr.toml, in the files folders and in
          what heimr keeps on this Mac
  remove  Remove the section of a Mac and its files folder from the repository

EXAMPLES
  heimr machine list
  heimr machine list --json

SEE ALSO
  heimr machine add
  heimr profile list
```

### heimr machine list

```text
The Macs in heimr.toml, their profiles and what each sets itself

USAGE
  heimr machine list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr machine list
  heimr machine list --json

SEE ALSO
  heimr machine add
  heimr profile list
```

### heimr machine add

```text
Add a [machine] section for a Mac

USAGE
  heimr machine add [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  Computer name of the Mac, as System Settings shows it under General,
          About

OPTIONS
  --profile <PROFILE>  Profile the Mac uses; give it several times for several
  --ssh <DEST>         How heimr fleet reaches it, e.g. anna@studio.local
  -h, --help           Show this help

EXAMPLES
  heimr machine add Studio
  heimr machine add Studio --profile office --ssh anna@studio.local

SEE ALSO
  heimr profile assign
  heimr fleet add
```

### heimr machine rename

```text
Give a Mac another name, in heimr.toml, in the files folders and in what heimr
keeps on this Mac

USAGE
  heimr machine rename [OPTIONS] <OLD> <NEW>

ARGUMENTS
  <OLD>  Name it has in heimr.toml
  <NEW>  New name

OPTIONS
  --follow          On a Mac whose new name was set on another Mac: leave
                    heimr.toml unchanged and adopt the name here
  --keep            On the Mac that continues under the old name: note that the
                    rename was for another one, and change nothing else
  -y, --yes         Rename without asking
  -h, --help        Show this help

EXAMPLES
  heimr machine rename Studio Atelier
  heimr machine rename Studio Atelier --yes
  heimr machine rename Studio Atelier --follow
  heimr machine rename Studio Atelier --keep

SEE ALSO
  heimr machine list
  heimr commit
```

### heimr machine remove

```text
Remove the section of a Mac and its files folder from the repository

USAGE
  heimr machine remove [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  Name it has in heimr.toml

OPTIONS
  -y, --yes         Remove without asking
  -h, --help        Show this help

EXAMPLES
  heimr machine remove Studio
  heimr machine remove Studio --yes

SEE ALSO
  heimr fleet remove
  heimr machine list
  heimr commit
```

## heimr profile

```text
List, add, rename and remove profiles, and give them to Macs

USAGE
  heimr profile [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list      The profiles in heimr.toml, the Macs that use them and what they set
  add       Add an empty profile
  rename    Give a profile another name, also in the list of every Mac that uses
            it
  remove    Remove a profile and its files folder from the repository
  assign    Give a profile to one or more Macs
  unassign  Take a profile from one or more Macs

EXAMPLES
  heimr profile list
  heimr profile list --json

SEE ALSO
  heimr profile add
  heimr machine list
```

### heimr profile list

```text
The profiles in heimr.toml, the Macs that use them and what they set

USAGE
  heimr profile list [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr profile list
  heimr profile list --json

SEE ALSO
  heimr profile add
  heimr machine list
```

### heimr profile add

```text
Add an empty profile

USAGE
  heimr profile add [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  Name of the new profile

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr profile add office
  heimr add ripgrep --to profile:office

SEE ALSO
  heimr profile assign
  heimr profile list
```

### heimr profile rename

```text
Give a profile another name, also in the list of every Mac that uses it

USAGE
  heimr profile rename [OPTIONS] <OLD> <NEW>

ARGUMENTS
  <OLD>  Name it has in heimr.toml
  <NEW>  New name

OPTIONS
  -y, --yes         Rename without asking
  -h, --help        Show this help

EXAMPLES
  heimr profile rename office work
  heimr profile rename office work --yes

SEE ALSO
  heimr profile list
  heimr commit
```

### heimr profile remove

```text
Remove a profile and its files folder from the repository

USAGE
  heimr profile remove [OPTIONS] <NAME>

ARGUMENTS
  <NAME>  Name it has in heimr.toml

OPTIONS
  --unassign        Take it from the Macs that use it as well
  -y, --yes         Remove without asking
  -h, --help        Show this help

EXAMPLES
  heimr profile remove office
  heimr profile remove office --unassign

SEE ALSO
  heimr profile unassign
  heimr profile list
```

### heimr profile assign

```text
Give a profile to one or more Macs

USAGE
  heimr profile assign [OPTIONS] <PROFILE> <MACHINE>...

ARGUMENTS
  <PROFILE>  Name of the profile
  <MACHINE>  Macs that should use it

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr profile assign office Studio
  heimr profile assign office Studio Mini

SEE ALSO
  heimr profile unassign
  heimr plan
```

### heimr profile unassign

```text
Take a profile from one or more Macs

USAGE
  heimr profile unassign [OPTIONS] <PROFILE> <MACHINE>...

ARGUMENTS
  <PROFILE>  Name of the profile
  <MACHINE>  Macs that should no longer use it

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr profile unassign office Studio
  heimr profile unassign office Studio Mini

SEE ALSO
  heimr profile assign
  heimr plan
```

## heimr sync

```text
Fetch, combine this Mac's commits with the new ones, then show the status

USAGE
  heimr sync [OPTIONS]

OPTIONS
  --prefer <SIDE>   Which side wins when the same value changed here and on the
                    remote: remote, or local for this Mac
  --no-status       Take the new commits and stop, without showing what differs
  -h, --help        Show this help

EXAMPLES
  heimr sync
  heimr sync --prefer remote

SEE ALSO
  heimr commit
  heimr status
```

## heimr commit

```text
Run heimr check, refresh the catalog, then git add and commit with a generated
message

USAGE
  heimr commit [OPTIONS]

OPTIONS
  -m, --message <MESSAGE>  Commit message instead of the generated one
  --push                   Combine with new commits on the remote, then push
  --prefer <SIDE>          Which side wins when the same value changed here and
                           on the remote: remote, or local for this Mac
  -h, --help               Show this help

EXAMPLES
  heimr commit
  heimr commit --push

SEE ALSO
  heimr sync
  heimr check
  heimr docs
```

## heimr agent

```text
Run heimr unattended on a schedule and apply only what this Mac allows

USAGE
  heimr agent [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  run        Run the agent once now; it fetches, verifies and merges, then
             plans, applies what this Mac allows and writes a report
  install    Install the LaunchAgent and record this Mac's policy
  uninstall  Remove the LaunchAgent, and the background agent when there is one
  status     This Mac's policy and the last report
  key        Create a separate Git key for the agent, without a passphrase, and
             show where it has to be added
  signers    Show the keys whose commits the agent applies, or stop trusting one

EXAMPLES
  heimr agent status
  heimr agent install --allow defaults,dock

SEE ALSO
  heimr agent run
  heimr fleet
```

### heimr agent run

```text
Run the agent once now; it fetches, verifies and merges, then plans, applies
what this Mac allows and writes a report

USAGE
  heimr agent run [OPTIONS]

OPTIONS
  --no-apply        Plan and report only
  -h, --help        Show this help

EXAMPLES
  heimr agent run
  heimr agent run --no-apply

SEE ALSO
  heimr agent status
  heimr agent install
```

### heimr agent install

```text
Install the LaunchAgent and record this Mac's policy

USAGE
  heimr agent install [OPTIONS]

OPTIONS
  --interval <SECONDS>     Seconds between runs, at least 60 (default:
                           [automation] interval, then the last install's
                           interval, then 900)
  --allow <AREAS>          Areas this Mac lets the agent apply, e.g.
                           defaults,dock; files, terminal, packages, services,
                           default_apps, sudo, headless and system are never
                           allowed
  --domains <PATTERNS>     Preference domains the agent may write through
                           defaults and apps, e.g.
                           'com.apple.*,NSGlobalDomain,eu.exelban.Stats'; a list
                           replaces the default com.apple.* and NSGlobalDomain
  --require-signed         Apply only commits with a valid signature; needs
                           --signers
  --signers <FILE>         SSH allowed-signers file; implies --require-signed
                           and accepts only SSH signatures
  --notify-headers <FILE>  curl header file with credentials for notifications,
                           mode 600
  --git-key <FILE>         Private key the agent and the poll use for Git,
                           without a passphrase; heimr agent key creates one
  --reset                  Start from an empty policy and forget the interval of
                           the last install; without it, every policy setting
                           this call leaves out keeps its value from the last
                           install
  --background             Also install a LaunchDaemon that runs the agent as
                           this account while no user is logged in, e.g. after
                           FileVault was unlocked over SSH; needs administrator
                           rights
  -h, --help               Show this help

EXAMPLES
  heimr agent install --allow defaults,dock
  heimr agent install --interval 3600 --signers ~/.ssh/allowed_signers
  heimr agent install --background

SEE ALSO
  heimr agent key
  heimr agent status
  heimr agent uninstall
```

### heimr agent uninstall

```text
Remove the LaunchAgent, and the background agent when there is one

USAGE
  heimr agent uninstall [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr agent uninstall
  heimr agent status

SEE ALSO
  heimr agent install
```

### heimr agent status

```text
This Mac's policy and the last report

USAGE
  heimr agent status [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr agent status
  heimr agent install --allow defaults,dock

SEE ALSO
  heimr agent run
  heimr fleet
```

### heimr agent key

```text
Create a separate Git key for the agent, without a passphrase, and show where it
has to be added

USAGE
  heimr agent key [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr agent key
  heimr agent key --repo ~/mac-config

SEE ALSO
  heimr doctor --remote
  heimr agent install
```

### heimr agent signers

```text
Show the keys whose commits the agent applies, or stop trusting one

USAGE
  heimr agent signers [OPTIONS]

OPTIONS
  --remove <KEY>    Remove this key from the list, given as its fingerprint,
                    name, .pub file or key line
  -y, --yes         Do not ask
  -h, --help        Show this help

EXAMPLES
  heimr agent signers
  heimr agent signers --remove ~/.ssh/old.pub

SEE ALSO
  heimr remote off --forget-keys
  heimr agent status
```

## heimr fleet

```text
Control other Macs through signed requests in the repository or over SSH, and
read their reports

USAGE
  heimr fleet [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  add      Set up other Macs for control from this one: key, grant, agent,
           deploy key and trust
  remove   End the control of other Macs: trust, report branch, requests, deploy
           key and their sections
  key      Choose the key that signs requests from this Mac
  status   Status counts of every machine, from the reports in the repository
  plan     What is pending on each machine: changes to apply, conflicts and new
           entries
  doctor   Ask each machine to run heimr doctor
  apply    Ask each machine to apply what changed in the repo
  trust    Accept reports from a machine only when this key signed them; heimr
           remote status on that machine shows the key's fingerprint
  report   A table of every machine for a document or a spreadsheet, from the
           reports in the repository
  rollout  Apply one commit in waves, and start the next only if the last one
           succeeded
  undo     Revert the last run of heimr apply on each machine, as heimr undo
           does there
  upgrade  Ask each machine to upgrade its packages
  unlock   Unlock FileVault over SSH after a restart (Apple silicon, macOS 26,
           Remote Login on); ssh asks for the password
  restart  Restart machines over SSH, one after the other; if FileVault is on
           and the Mac supports it, heimr uses fdesetup authrestart so it comes
           back without unlocking

EXAMPLES
  heimr fleet status
  heimr fleet status Air Mini
  heimr fleet status --profile build
  heimr fleet status --all-projects
  heimr fleet status --json

SEE ALSO
  heimr fleet add
  heimr fleet plan
  heimr projects
  heimr remote
```

### heimr fleet add

```text
Set up other Macs for control from this one: key, grant, agent, deploy key and
trust

USAGE
  heimr fleet add [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  The Macs to set up: names, patterns like node-* and @profile;
             without one heimr offers those not trusted yet

OPTIONS
  --except <NAMES>   Leave these machines out: names, patterns like node-* and
                     @profile
  --profile <NAMES>  Profiles to put in the [machine] section heimr writes for a
                     Mac not yet in heimr.toml
  --background       Also install the background agent there, which runs while
                     no user is logged in, e.g. after FileVault was unlocked
                     over SSH; needs administrator rights there
  --ssh <ADDRESS>    How this Mac reaches it: user@host or an alias, written to
                     its [machine] section
  --key <KEY>        Key that signs requests: a public key line, a .pub file or
                     a private key file
  --mode <MODE>      read: plan and doctor; settings: also apply settings;
                     manage: also packages, services, default apps for mail and
                     links, files, Terminal and upgrade, at signed commits
  --web <URL>        Web address of the Git host, for the page on which deploy
                     keys are added; the token for the Git host may also be sent
                     there
  --direct           Also allow direct requests there: a key of this Mac that
                     can start nothing but heimr over SSH
  -h, --help         Show this help

EXAMPLES
  heimr fleet add Mini --ssh me@mini.local
  heimr fleet add Air --mode manage
  heimr fleet add Mini --direct

SEE ALSO
  heimr fleet key
  heimr remote setup
  heimr fleet trust
```

### heimr fleet remove

```text
End the control of other Macs: trust, report branch, requests, deploy key and
their sections

USAGE
  heimr fleet remove [OPTIONS] <MAC>...

ARGUMENTS
  <MAC>  Names as in [machine.<name>]

OPTIONS
  --keep-section    Leave the [machine] section and its files in the repo
  --delete-key      Delete its deploy key even if it reports under another name
                    or another Mac uses the key
  --key-deleted     Its deploy key is already deleted on the Git host; only for
                    a key that heimr cannot check there
  --web <URL>       Web address of the Git host, for the page on which deploy
                    keys are added; the token for the Git host may also be sent
                    there
  -y, --yes         Do not ask
  -h, --help        Show this help

EXAMPLES
  heimr fleet remove Studio
  heimr fleet remove Studio Air --yes
  heimr fleet remove Studio --keep-section
  heimr fleet remove Studio --web https://git.example.com

SEE ALSO
  heimr machine remove
  heimr remote off
  heimr fleet add
```

### heimr fleet key

```text
Choose the key that signs requests from this Mac

USAGE
  heimr fleet key [OPTIONS]

OPTIONS
  --key <KEY>       A public key line, a .pub file or a private key file;
                    without it heimr lists the keys of this Mac
  --direct          Print the public half of the key heimr uses only to deliver
                    direct requests, and create it if there is none
  -h, --help        Show this help

EXAMPLES
  heimr fleet key
  heimr fleet key --key ~/.ssh/control.pub
  heimr fleet key --direct

SEE ALSO
  heimr fleet add
  heimr doctor --remote
```

### heimr fleet status

```text
Status counts of every machine, from the reports in the repository

USAGE
  heimr fleet status [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
  --profile <NAMES>   Every machine of these profiles, in addition to the ones
                      --machines names
  --ssh               Ask over SSH instead; needs ssh = "user@host" and a full
                      shell there
  --direct            Send the signed request straight to the Mac over SSH, with
                      a key that opens nothing but heimr there; needs ssh =
                      "user@host" and heimr fleet add --direct
  --parallel <N>      With --ssh or --direct: how many machines are asked at the
                      same time (default: 4)
  --wait <SECONDS>    With --direct: wait this long for the answers (default:
                      120)
  --key <FILE>        With --direct: SSH key that signs the request (default:
                      the key heimr fleet key chose, then Git's user.signingkey)
  --all-projects      The machines of every repository that heimr projects
                      lists, in one table
  -h, --help          Show this help

EXAMPLES
  heimr fleet status
  heimr fleet status Air Mini
  heimr fleet status --profile build
  heimr fleet status --all-projects
  heimr fleet status --json

SEE ALSO
  heimr fleet add
  heimr fleet plan
  heimr projects
  heimr remote
```

### heimr fleet plan

```text
What is pending on each machine: changes to apply, conflicts and new entries

USAGE
  heimr fleet plan [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --profile <NAMES>     Every machine of these profiles, in addition to the ones
                        --machines names
  --ssh                 Ask over SSH instead; needs ssh = "user@host" and a full
                        shell there
  --direct              Send the signed request straight to the Mac over SSH,
                        with a key that opens nothing but heimr there; needs ssh
                        = "user@host" and heimr fleet add --direct
  --parallel <N>        With --ssh or --direct: how many machines are asked at
                        the same time (default: 4)
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request remains valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet plan
  heimr fleet plan --machines @build --ssh
  heimr fleet plan Mini --direct
  heimr fleet plan --json

SEE ALSO
  heimr fleet apply
  heimr fleet status
  heimr remote
```

### heimr fleet doctor

```text
Ask each machine to run heimr doctor

USAGE
  heimr fleet doctor [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --profile <NAMES>     Every machine of these profiles, in addition to the ones
                        --machines names
  --direct              Send the signed request straight to the Mac over SSH,
                        with a key that opens nothing but heimr there; needs ssh
                        = "user@host" and heimr fleet add --direct
  --parallel <N>        With --direct: how many machines are asked at the same
                        time (default: 4)
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request remains valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet doctor
  heimr fleet doctor --machines Air,Mini --wait 300
  heimr fleet doctor --json

SEE ALSO
  heimr doctor
  heimr fleet plan
  heimr remote
```

### heimr fleet apply

```text
Ask each machine to apply what changed in the repo

USAGE
  heimr fleet apply [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --profile <NAMES>     Every machine of these profiles, in addition to the ones
                        --machines names
  -y, --yes             Confirm; without it nothing runs
  --new                 Also apply entries a machine has never had
  --areas <AREAS>       Only these areas, e.g. defaults,dock
  --ssh                 Run heimr apply --yes over SSH instead; needs a full
                        shell there
  --direct              Send the signed request straight to the Mac over SSH,
                        with a key that opens nothing but heimr there; needs ssh
                        = "user@host" and heimr fleet add --direct
  --parallel <N>        With --ssh or --direct: how many machines run at the
                        same time (default: 4)
  --canary <N>          With --ssh or --direct: run this many machines first and
                        start the rest only when none of them failed; with
                        --direct, the rest needs a second signature (default: 0)
  --max-failures <N>    With --ssh or --direct: start no more machines once this
                        many failed; with --direct, heimr proceeds in groups of
                        --parallel machines and signs once for each
  --sudo <HOW>          With --ssh, for settings that need root: each asks every
                        Mac for its password in turn, once takes one password
                        for all of them
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request remains valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet apply --yes
  heimr fleet apply --machines Air --new --yes
  heimr fleet apply Mini --direct --yes

SEE ALSO
  heimr fleet plan
  heimr fleet upgrade
  heimr remote
```

### heimr fleet trust

```text
Accept reports from a machine only when this key signed them; heimr remote
status on that machine shows the key's fingerprint

USAGE
  heimr fleet trust [OPTIONS] <MACHINE> [FINGERPRINT]

ARGUMENTS
  <MACHINE>      The machine whose reports to trust
  [FINGERPRINT]  The key to trust; without it heimr shows the fingerprint of the
                 key from the machine's report and asks whether that machine
                 shows the same one

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr fleet trust Air
  heimr fleet trust Air SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98

SEE ALSO
  heimr remote status
  heimr fleet status
```

### heimr fleet report

```text
A table of every machine for a document or a spreadsheet, from the reports in
the repository

USAGE
  heimr fleet report [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
  --profile <NAMES>   Every machine of these profiles, in addition to the ones
                      --machines names
  --format <FORMAT>   markdown or csv (default: markdown)
  -h, --help          Show this help

EXAMPLES
  heimr fleet report
  heimr fleet report --profile build --format csv > fleet.csv

SEE ALSO
  heimr fleet status
  heimr status
```

### heimr fleet rollout

```text
Apply one commit in waves, and start the next only if the last one succeeded

USAGE
  heimr fleet rollout [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  start     Divide the machines into waves and ask the first one
  status    How far the rollout is, with the state of every machine
  continue  Ask the next wave when every machine of the last one reported
            success
  stop      End the rollout; machines that applied keep what they have

EXAMPLES
  heimr fleet rollout start --first 1
  heimr fleet rollout start --profile build --first Mini,Air --wave 5
  heimr fleet rollout start --first 2 --direct

SEE ALSO
  heimr fleet rollout status
  heimr fleet rollout continue
  heimr fleet apply
```

#### heimr fleet rollout start

```text
Divide the machines into waves and ask the first one

USAGE
  heimr fleet rollout start [OPTIONS] --first <N|NAMES> [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --profile <NAMES>     Every machine of these profiles, in addition to the ones
                        --machines names
  --first <N|NAMES>     The first wave: this many machines, or the ones named
                        here
  --wave <N>            How many machines each wave after the first has
                        (default: all that are left)
  --areas <AREAS>       Only these areas, e.g. defaults,dock
  --new                 Also apply entries a machine has never had
  -y, --yes             Do not ask before the first wave
  --ssh                 Run heimr apply --yes over SSH instead; needs a full
                        shell there
  --direct              Send the signed request straight to the Mac over SSH,
                        with a key that opens nothing but heimr there; needs ssh
                        = "user@host" and heimr fleet add --direct
  --parallel <N>        With --ssh or --direct: how many machines of a wave run
                        at the same time (default: 4)
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request remains valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet rollout start --first 1
  heimr fleet rollout start --profile build --first Mini,Air --wave 5
  heimr fleet rollout start --first 2 --direct

SEE ALSO
  heimr fleet rollout status
  heimr fleet rollout continue
  heimr fleet apply
```

#### heimr fleet rollout status

```text
How far the rollout is, with the state of every machine

USAGE
  heimr fleet rollout status [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr fleet rollout status
  heimr fleet rollout status --wide

SEE ALSO
  heimr fleet rollout continue
  heimr fleet status
```

#### heimr fleet rollout continue

```text
Ask the next wave when every machine of the last one reported success

USAGE
  heimr fleet rollout continue [OPTIONS]

OPTIONS
  --skip <MACHINES>     Continue without these machines of the last wave
  --retry               Ask the machines of the last wave that did not report
                        success again
  -y, --yes             Do not ask before the wave
  --wait <SECONDS>      Wait this long for the answers, from now on in this
                        rollout
  --key <FILE>          SSH key that signs the requests, from now on in this
                        rollout
  --expires <DURATION>  How long the requests remain valid, at most 7d, from now
                        on in this rollout
  -h, --help            Show this help

EXAMPLES
  heimr fleet rollout continue
  heimr fleet rollout continue --retry
  heimr fleet rollout continue --skip Mini --yes

SEE ALSO
  heimr fleet rollout status
  heimr fleet rollout stop
```

#### heimr fleet rollout stop

```text
End the rollout; machines that applied keep what they have

USAGE
  heimr fleet rollout stop [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr fleet rollout stop
  heimr --project work fleet rollout stop

SEE ALSO
  heimr fleet undo
  heimr fleet rollout start
```

### heimr fleet undo

```text
Revert the last run of heimr apply on each machine, as heimr undo does there

USAGE
  heimr fleet undo [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --profile <NAMES>     Every machine of these profiles, in addition to the ones
                        --machines names
  -y, --yes             Do not ask; required when there is no terminal
  --packages            Also remove packages that run installed; needs mode
                        manage there
  --areas <AREAS>       Only these areas, e.g. defaults,dock
  --further             Where the last run has already been reverted, revert the
                        one before it
  --ssh                 Run heimr undo --yes over SSH instead, which reverts one
                        more run each time; needs a full shell there
  --direct              Send the signed request straight to the Mac over SSH,
                        with a key that opens nothing but heimr there; needs ssh
                        = "user@host" and heimr fleet add --direct
  --parallel <N>        With --ssh or --direct: how many machines run at the
                        same time (default: 4)
  --canary <N>          With --ssh or --direct: run this many machines first and
                        start the rest only when none of them failed; with
                        --direct, the rest needs a second signature (default: 0)
  --max-failures <N>    With --ssh or --direct: start no more machines once this
                        many failed; with --direct, heimr proceeds in groups of
                        --parallel machines and signs once for each
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request remains valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet undo Air
  heimr fleet undo --profile build --yes
  heimr fleet undo Mini --packages --direct

SEE ALSO
  heimr undo
  heimr fleet apply
  heimr fleet status
```

### heimr fleet upgrade

```text
Ask each machine to upgrade its packages

USAGE
  heimr fleet upgrade [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --profile <NAMES>     Every machine of these profiles, in addition to the ones
                        --machines names
  -y, --yes             Confirm; without it nothing runs
  --no-quit             Leave apps running while Homebrew updates them
  --ssh                 Run heimr upgrade --yes over SSH instead; needs a full
                        shell there
  --direct              Send the signed request straight to the Mac over SSH,
                        with a key that opens nothing but heimr there; needs ssh
                        = "user@host" and heimr fleet add --direct
  --parallel <N>        With --ssh or --direct: how many machines run at the
                        same time (default: 4)
  --canary <N>          With --ssh or --direct: run this many machines first and
                        start the rest only when none of them failed; with
                        --direct, the rest needs a second signature (default: 0)
  --max-failures <N>    With --ssh or --direct: start no more machines once this
                        many failed; with --direct, heimr proceeds in groups of
                        --parallel machines and signs once for each
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request remains valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet upgrade --yes
  heimr fleet upgrade --machines Air,Mini --yes --no-quit

SEE ALSO
  heimr upgrade
  heimr fleet status
```

### heimr fleet unlock

```text
Unlock FileVault over SSH after a restart (Apple silicon, macOS 26, Remote Login
on); ssh asks for the password

USAGE
  heimr fleet unlock [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
  --profile <NAMES>   Every machine of these profiles, in addition to the ones
                      --machines names
  --wait <SECONDS>    Wait this long for each Mac to finish starting (default:
                      300)
  -h, --help          Show this help

EXAMPLES
  heimr fleet unlock --machines node-03
  heimr fleet unlock --machines @build --wait 600

SEE ALSO
  heimr fleet restart
  heimr agent install --background
```

### heimr fleet restart

```text
Restart machines over SSH, one after the other; if FileVault is on and the Mac
supports it, heimr uses fdesetup authrestart so it comes back without unlocking

USAGE
  heimr fleet restart [OPTIONS] [MACHINE]...

ARGUMENTS
  [MACHINE]  Only these machines, written like --machines

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
  --profile <NAMES>   Every machine of these profiles, in addition to the ones
                      --machines names
  -y, --yes           Confirm; without it nothing restarts
  --wait <SECONDS>    Wait this long for each Mac to come back; 0 does not wait
                      (default: 600)
  -h, --help          Show this help

EXAMPLES
  heimr fleet restart --machines node-03 --yes
  heimr fleet restart --machines @build --wait 0 --yes

SEE ALSO
  heimr fleet unlock
  heimr fleet status
```

## heimr remote

```text
Let other Macs send requests to this Mac, within a mode chosen here

USAGE
  heimr remote [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  setup   Set this Mac up to take requests: key, mode, deploy key, agent and
          grant, step by step
  allow   Switch remote control on with a mode and the keys that may sign
          requests
  off     Switch remote control off at once
  status  Mode, keys, time limit, the last requests and this Mac's report key
  direct  Take the same signed requests over SSH too, from a key that can start
          nothing but heimr

EXAMPLES
  heimr remote status
  heimr remote allow --mode read --key ~/.ssh/control.pub

SEE ALSO
  heimr remote setup
  heimr remote off
  heimr fleet
```

### heimr remote setup

```text
Set this Mac up to take requests: key, mode, deploy key, agent and grant, step
by step

USAGE
  heimr remote setup [OPTIONS]

OPTIONS
  --key <KEY>           Public key of the Mac that sends requests: a .pub file
                        or the key line; without it heimr searches the
                        repository
  --mode <MODE>         read: plan and doctor; settings: also apply settings;
                        manage: also packages, services, default apps for mail
                        and links, files, Terminal and upgrade, at signed
                        commits
  --areas <AREAS>       Only these areas for apply, e.g. defaults,dock
  --for <DURATION>      Switch off automatically after this long, e.g. 2h or 7d
  --poll <SECONDS>      Interval between checks for requests, at least 30; with
                        0, every run of the agent checks (default: 60)
  --web <URL>           Web address of the Git host, for the page on which
                        deploy keys are added; the token for the Git host may
                        also be sent there
  --domains <PATTERNS>  Preference domains requests may write, e.g.
                        'com.apple.*,NSGlobalDomain,eu.exelban.Stats'; without
                        it heimr asks about the ones heimr.toml sets
  --background          Also install the background agent, which runs while no
                        user is logged in; needs administrator rights
  -h, --help            Show this help

EXAMPLES
  heimr remote setup
  heimr remote setup --mode settings --key ~/.ssh/control.pub

SEE ALSO
  heimr fleet add
  heimr remote status
  heimr doctor --remote
```

### heimr remote allow

```text
Switch remote control on with a mode and the keys that may sign requests

USAGE
  heimr remote allow [OPTIONS] --mode <MODE>

OPTIONS
  --mode <MODE>     read: plan and doctor; settings: also apply settings;
                    manage: also packages, services, default apps for mail and
                    links, files, Terminal and upgrade, at signed commits
  --key <KEY>       Public key of a Mac that may sign requests, required: a .pub
                    file or the key line; repeat for more
  --areas <AREAS>   Only these areas for apply, e.g. defaults,dock
  --for <DURATION>  Switch off automatically after this long, e.g. 2h or 7d
  --poll <SECONDS>  Interval between checks for requests, at least 30; with 0,
                    every run of the agent checks (default: 60)
  -h, --help        Show this help

EXAMPLES
  heimr remote allow --mode read --key ~/.ssh/control.pub
  heimr remote allow --mode settings --key ~/.ssh/control.pub --for 2h

SEE ALSO
  heimr remote setup
  heimr remote off
  heimr remote status
```

### heimr remote off

```text
Switch remote control off at once

USAGE
  heimr remote off [OPTIONS]

OPTIONS
  --forget-keys     Also delete the keys and the signer lines heimr made for
                    remote control
  -y, --yes         Delete them without asking
  --without-report  Delete them even if the last report of this Mac cannot be
                    written to the repository
  -h, --help        Show this help

EXAMPLES
  heimr remote off
  heimr remote off --forget-keys

SEE ALSO
  heimr remote status
  heimr remote allow
  heimr remote setup
```

### heimr remote status

```text
Mode, keys, time limit, the last requests and this Mac's report key

USAGE
  heimr remote status [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr remote status
  heimr remote allow --mode read --key ~/.ssh/control.pub

SEE ALSO
  heimr remote setup
  heimr remote off
  heimr fleet
```

### heimr remote direct

```text
Take the same signed requests over SSH too, from a key that can start nothing
but heimr

USAGE
  heimr remote direct [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  on   Allow a key in ~/.ssh/authorized_keys to pass signed requests to heimr
  off  Remove the lines heimr wrote to ~/.ssh/authorized_keys

EXAMPLES
  heimr remote direct on --key direct.pub
  heimr remote direct on --key direct.pub --from 192.0.2.7

SEE ALSO
  heimr remote direct off
  heimr fleet key --direct
  heimr remote status
```

#### heimr remote direct on

```text
Allow a key in ~/.ssh/authorized_keys to pass signed requests to heimr

USAGE
  heimr remote direct on [OPTIONS] --key <KEY>

OPTIONS
  --key <KEY>         Public key that heimr fleet key --direct shows on the
                      other Mac: a .pub file or the key line
  --from <ADDRESSES>  Accept connections only from these addresses, e.g.
                      192.0.2.7,198.51.100.0/24; names are not accepted
  -h, --help          Show this help

EXAMPLES
  heimr remote direct on --key direct.pub
  heimr remote direct on --key direct.pub --from 192.0.2.7

SEE ALSO
  heimr remote direct off
  heimr fleet key --direct
  heimr remote status
```

#### heimr remote direct off

```text
Remove the lines heimr wrote to ~/.ssh/authorized_keys

USAGE
  heimr remote direct off [OPTIONS]

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr remote direct off
  heimr remote status

SEE ALSO
  heimr remote direct on
  heimr remote off
```

## heimr headless

```text
Switch this Mac to running without a display, keyboard and mouse, and back

USAGE
  heimr headless [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  on   No sleep, wake on network, restart after a power failure, Remote Login,
       Screen Sharing, no Bluetooth assistant, updates downloaded only
  off  Restore the values this Mac had before heimr headless on

EXAMPLES
  heimr headless on
  heimr headless on --to profile:build
  heimr headless on --auto-login admin

SEE ALSO
  heimr headless off
  heimr status headless
  heimr apply headless
```

### heimr headless on

```text
No sleep, wake on network, restart after a power failure, Remote Login, Screen
Sharing, no Bluetooth assistant, updates downloaded only

USAGE
  heimr headless on [OPTIONS]

OPTIONS
  --to <LAYER>            Layer for [headless]: here (default), shared or
                          profile:<name> for one of this Mac's profiles
  --auto-login <ACCOUNT>  Also log this account in automatically at startup;
                          only while FileVault is off
  -h, --help              Show this help

EXAMPLES
  heimr headless on
  heimr headless on --to profile:build
  heimr headless on --auto-login admin

SEE ALSO
  heimr headless off
  heimr status headless
  heimr apply headless
```

### heimr headless off

```text
Restore the values this Mac had before heimr headless on

USAGE
  heimr headless off [OPTIONS]

OPTIONS
  --to <LAYER>      The layer heimr headless on wrote to: here (default), shared
                    or profile:<name>
  --forget          Only remove [headless] from the repo and drop the saved
                    values; this Mac remains unchanged
  -y, --yes         With --forget, do not ask
  -h, --help        Show this help

EXAMPLES
  heimr headless off
  heimr headless off --to profile:build
  heimr headless off --forget

SEE ALSO
  heimr headless on
  heimr status headless
```

## heimr sudo

```text
Switch Touch ID for sudo on this Mac on or off, here and in the repo

USAGE
  heimr sudo [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  on   Write the line for Touch ID to /etc/pam.d/sudo_local
  off  Remove the line for Touch ID again; other lines remain

EXAMPLES
  heimr sudo on
  heimr sudo off

SEE ALSO
  heimr set sudo touch_id
  heimr status sudo
```

### heimr sudo on

```text
Write the line for Touch ID to /etc/pam.d/sudo_local

USAGE
  heimr sudo on [OPTIONS]

OPTIONS
  -y, --yes         Do not ask
  -h, --help        Show this help

EXAMPLES
  heimr sudo on
  heimr sudo off

SEE ALSO
  heimr set sudo touch_id
  heimr status sudo
```

### heimr sudo off

```text
Remove the line for Touch ID again; other lines remain

USAGE
  heimr sudo off [OPTIONS]

OPTIONS
  -y, --yes         Do not ask
  -h, --help        Show this help

EXAMPLES
  heimr sudo on
  heimr sudo off

SEE ALSO
  heimr set sudo touch_id
  heimr status sudo
```

## heimr release

```text
The keys that sign heimr's own releases, checked before heimr updates itself

USAGE
  heimr release [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  trust  Update heimr only to releases signed by one of these keys; the keys
         named replace the list

EXAMPLES
  heimr release trust ~/.ssh/heimr-release.pub
  heimr release trust ~/keys/laptop.pub ~/keys/build.pub
  heimr release trust --list
  heimr release trust --remove ~/keys/laptop.pub

SEE ALSO
  heimr upgrade
  heimr doctor --interfaces
```

### heimr release trust

```text
Update heimr only to releases signed by one of these keys; the keys named
replace the list

USAGE
  heimr release trust [OPTIONS] [KEY]...

ARGUMENTS
  [KEY]  Public key that signs releases, as a .pub file or a key line; give
         several to trust more than one

OPTIONS
  --list            Show the trusted keys
  --remove <KEY>    Stop trusting this key, given as its fingerprint, name, .pub
                    file or key line
  -y, --yes         Do not ask
  -h, --help        Show this help

EXAMPLES
  heimr release trust ~/.ssh/heimr-release.pub
  heimr release trust ~/keys/laptop.pub ~/keys/build.pub
  heimr release trust --list
  heimr release trust --remove ~/keys/laptop.pub

SEE ALSO
  heimr upgrade
  heimr doctor --interfaces
```
