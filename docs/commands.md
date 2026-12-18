# Commands

Every command and flag, taken from heimr's own help pages.
[Everyday use](everyday.md) shows the common ones at work.

These options work with every command:

```text
  --repo <DIR>      Repository with heimr.toml (default: HEIMR_REPO, then the
                    current directory if it has one, then ~/.config/heimr/repo)
  --machine <NAME>  Act as this machine (default: HEIMR_MACHINE, then the
                    computer name)
  --state <FILE>    Local last-synced state file (default: HEIMR_STATE, then
                    under ~/Library/Application Support/heimr)
  --json            Machine-readable output, for status and plan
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
  [AREA]    One of files, sudo, packages, defaults, apps, appearance, menubar,
            terminal, dock, wallpaper, headless; any other word is taken as the
            filter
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
The differing values in full, with the layer each entry lives in

USAGE
  heimr diff [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, defaults, apps, appearance, menubar,
            terminal, dock, wallpaper, headless; any other word is taken as the
            filter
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
  [AREA]    One of files, sudo, packages, defaults, apps, appearance, menubar,
            terminal, dock, wallpaper, headless; any other word is taken as the
            filter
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
  [AREA]    One of files, sudo, packages, defaults, apps, appearance, menubar,
            terminal, dock, wallpaper, headless; any other word is taken as the
            filter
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
  -h, --help        Show this help

EXAMPLES
  heimr apply
  heimr apply packages ripgrep
  heimr apply terminal --all
  heimr apply packages --replace

SEE ALSO
  heimr plan
  heimr capture
  heimr status
```

## heimr capture

```text
Write this Mac's side into the repo where the Mac changed

USAGE
  heimr capture [OPTIONS] [AREA] [FILTER]...

ARGUMENTS
  [AREA]    One of files, sudo, packages, defaults, apps, appearance, menubar,
            terminal, dock, wallpaper, headless; any other word is taken as the
            filter
  [FILTER]  An entry id, the domain or folder that holds it, a word or phrase
            from its label, or a package name

OPTIONS
  --all             Take this Mac's side for every difference
  --to <LAYER>      Write into this layer: here (this Mac), shared (all Macs) or
                    profile:<name>
  --move            Also move entries that are already in sync into --to
  -y, --yes         Write without asking which entries to take or which layer
                    they go to
  -h, --help        Show this help

EXAMPLES
  heimr capture
  heimr capture dock --to shared
  heimr capture defaults com.apple.dock/tilesize --to here

SEE ALSO
  heimr status
  heimr diff
  heimr commit
```

## heimr upgrade

```text
Upgrade outdated packages, Rust toolchains and heimr itself; asks first, and
answering p lets you choose which

USAGE
  heimr upgrade [OPTIONS] [NAMES]...

ARGUMENTS
  [NAMES]  Packages to upgrade, by name or id; none means everything that is
           behind

OPTIONS
  --except <NAMES>  Leave these packages as they are, comma-separated
  -y, --yes         Do not ask before upgrading
  --no-quit         Leave apps running while Homebrew updates them
  -h, --help        Show this help

EXAMPLES
  heimr upgrade
  heimr upgrade ansible node
  heimr upgrade --except docker-desktop
  heimr upgrade --yes --no-quit

SEE ALSO
  heimr status --outdated
  heimr apply
```

## heimr record

```text
Snapshot every preference domain, wait while you change a setting, then list the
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
Search Homebrew, the taps on this Mac, your own casks and the App Store, with
source, publisher, repo and installed state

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
  <NAME>  Formula, cask, tap or tool name; a cask of your own in Casks/ is
          recognized

OPTIONS
  --type <KIND>     formula, cask, tap, vscode, cargo, go, npm or uv when the
                    index cannot tell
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

## heimr remove

```text
Take a package out of heimr.toml without uninstalling it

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

## heimr set

```text
Set a preference key in the repo, typed like the value the Mac has

USAGE
  heimr set [OPTIONS] <DOMAIN> <KEY> <VALUE>

ARGUMENTS
  <DOMAIN>  Preference domain such as com.apple.dock; with --app the app's name,
            its domain or -
  <KEY>     The key, as defaults read shows it
  <VALUE>   The value; heimr types it like the Mac's value unless --type says
            otherwise

OPTIONS
  --type <TYPE>     bool, int, float or string when the Mac does not have the
                    key yet
  --host            Per-host key, as defaults -currentHost writes it
  --app <NAME>      Write under [apps.<name>.values] instead of [defaults]
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr set com.apple.dock tilesize 48
  heimr set com.apple.finder ShowPathbar true --to here

SEE ALSO
  heimr unset
  heimr reset
  heimr record
```

## heimr unset

```text
Stop managing a preference key; the Mac keeps its value

USAGE
  heimr unset [OPTIONS] <DOMAIN> <KEY>

ARGUMENTS
  <DOMAIN>  Preference domain such as com.apple.dock; with --app the app's name,
            its domain or -
  <KEY>     The key, as defaults read shows it

OPTIONS
  --host            Per-host key, as defaults -currentHost writes it
  --app <NAME>      The key lives under [apps.<name>.values]
  --to <LAYER>      Remove it from this layer only: here, shared, profile:<name>
                    or machine:<name> (default: every layer this Mac uses)
  -h, --help        Show this help

EXAMPLES
  heimr unset com.apple.dock tilesize
  heimr unset NSGlobalDomain AppleShowAllExtensions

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
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr reset com.apple.dock autohide-delay
  heimr reset com.apple.finder FXPreferredViewStyle --to here

SEE ALSO
  heimr set
  heimr unset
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
  spacer  Insert a spacer

EXAMPLES
  heimr dock list
  heimr dock add /Applications/Safari.app

SEE ALSO
  heimr dock add
  heimr dock remove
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
  list    The files heimr manages for this Mac, with layer, copy and state
  add     Copy a file from ~ into the repo and manage it from now on
  remove  Stop managing a file and remove its copy from the repo; the Mac keeps
          the file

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
Copy a file from ~ into the repo and manage it from now on

USAGE
  heimr files add [OPTIONS] <PATH>

ARGUMENTS
  <PATH>  Path under ~, e.g. ~/.zshrc; a relative path counts from ~

OPTIONS
  --mode <OCTAL>    File mode to apply, e.g. 600
  --early           Write it first among the dotfiles (for example an SSH config
                    the others need)
  --to <LAYER>      Layer to write to: here, shared, profile:<name> or
                    machine:<name>
  -h, --help        Show this help

EXAMPLES
  heimr files add ~/.zshrc
  heimr files add ~/.ssh/config --mode 600 --early

SEE ALSO
  heimr files remove
  heimr capture files
```

### heimr files remove

```text
Stop managing a file and remove its copy from the repo; the Mac keeps the file

USAGE
  heimr files remove [OPTIONS] <PATH>

ARGUMENTS
  <PATH>  Path under ~, e.g. ~/.zshrc; a relative path counts from ~

OPTIONS
  --to <LAYER>      Layer to remove it from (default: the layer that provides
                    it)
  -h, --help        Show this help

EXAMPLES
  heimr files remove ~/.zshrc
  heimr files remove ~/.zshrc --to here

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
                    go to the Trash
  -y, --yes         Remove the packages; without it heimr only prints a preview
  -h, --help        Show this help

EXAMPLES
  heimr prune
  heimr prune --yes
  heimr prune lm-studio
  heimr prune lm-studio --zap --yes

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
  --staged          Also load the staged heimr.toml for every machine (used by
                    the pre-commit hook)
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
  uninstall  Remove heimr's hook; a hook of your own stays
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
Remove heimr's hook; a hook of your own stays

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
Manage your own casks, with this repository as a Homebrew tap

USAGE
  heimr cask [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  list  Your own casks under Casks/, with version, checksum and where they are
        listed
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
Your own casks under Casks/, with version, checksum and where they are listed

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

## heimr bootstrap

```text
Install Command Line Tools and Homebrew, prepare a key for the Git host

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
  heimr bootstrap --ssh-key git-host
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

## heimr sync

```text
Fetch, combine this Mac's commits with the new ones, then show the status

USAGE
  heimr sync [OPTIONS]

OPTIONS
  --prefer <SIDE>   Which side wins when the same value changed here and on the
                    remote: remote, or local for this Mac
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
             show where it goes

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
                           defaults,dock; files, terminal, packages, sudo and
                           headless are never allowed
  --domains <PATTERNS>     Preference domains the agent may write through
                           defaults and apps, e.g.
                           com.apple.*,NSGlobalDomain,eu.exelban.Stats; a list
                           replaces the default com.apple.* and NSGlobalDomain
  --require-signed         Apply only commits with a valid signature; needs
                           --signers
  --signers <FILE>         SSH allowed-signers file; implies --require-signed
                           and accepts only SSH signatures
  --notify-headers <FILE>  curl header file with credentials for notifications,
                           mode 600
  --git-key <FILE>         Private key the agent and the poll use for Git,
                           without a passphrase; heimr agent key creates one
  --reset                  Start from an empty policy; without it, every policy
                           setting this call leaves out keeps its value from the
                           last install
  --background             Also install a LaunchDaemon that runs the agent as
                           this account while nobody is logged in, e.g. after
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
goes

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

## heimr fleet

```text
Drive other Macs through signed requests in the repository or over SSH, and read
their reports

USAGE
  heimr fleet [OPTIONS] <COMMAND>

OPTIONS
  -h, --help        Show this help

COMMANDS
  add      Set up other Macs so this one can drive them: key, grant, agent,
           deploy key and trust
  key      Choose the key that signs requests from this Mac
  status   Status counts of every machine, from the reports in the repository
  plan     What waits on each machine: changes to apply, conflicts and new
           entries
  doctor   Ask each machine for heimr doctor
  apply    Ask each machine to apply what changed in the repo
  trust    Accept reports from a machine only when this key signed them; heimr
           remote status on that machine shows the key's fingerprint
  upgrade  Ask each machine to upgrade its packages
  unlock   Unlock FileVault over SSH after a restart (Apple silicon, macOS 26,
           Remote Login on); ssh asks for the password
  restart  Restart machines over SSH, one after the other; if FileVault is on
           and the Mac supports it, heimr uses fdesetup authrestart so it comes
           back without unlocking

EXAMPLES
  heimr fleet status
  heimr fleet status --machines Air,Mini

SEE ALSO
  heimr fleet add
  heimr fleet plan
  heimr remote
```

### heimr fleet add

```text
Set up other Macs so this one can drive them: key, grant, agent, deploy key and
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
                     nobody is logged in, e.g. after FileVault was unlocked over
                     SSH; needs administrator rights there
  --ssh <ADDRESS>    How this Mac reaches it: user@host or an alias, written to
                     its [machine] section
  --key <KEY>        Key that signs requests: a public key line, a .pub file or
                     a private key file
  --mode <MODE>      read: plan and doctor; settings: also apply settings;
                     manage: also packages, files, Terminal and upgrade, at
                     signed commits
  --web <URL>        Web address of your Git host, for the page that takes
                     deploy keys
  -h, --help         Show this help

EXAMPLES
  heimr fleet add Mini --ssh me@mini.local
  heimr fleet add Air --mode manage

SEE ALSO
  heimr fleet key
  heimr remote setup
  heimr fleet trust
```

### heimr fleet key

```text
Choose the key that signs requests from this Mac

USAGE
  heimr fleet key [OPTIONS]

OPTIONS
  --key <KEY>       A public key line, a .pub file or a private key file;
                    without it heimr lists the keys of this Mac
  -h, --help        Show this help

EXAMPLES
  heimr fleet key
  heimr fleet key --key ~/.ssh/control.pub

SEE ALSO
  heimr fleet add
  heimr doctor --remote
```

### heimr fleet status

```text
Status counts of every machine, from the reports in the repository

USAGE
  heimr fleet status [OPTIONS]

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
  --ssh               Ask over SSH instead; needs ssh = "user@host" and a full
                      shell there
  --parallel <N>      With --ssh: how many machines are asked at the same time
                      (default: 4)
  -h, --help          Show this help

EXAMPLES
  heimr fleet status
  heimr fleet status --machines Air,Mini

SEE ALSO
  heimr fleet add
  heimr fleet plan
  heimr remote
```

### heimr fleet plan

```text
What waits on each machine: changes to apply, conflicts and new entries

USAGE
  heimr fleet plan [OPTIONS]

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --ssh                 Ask over SSH instead; needs ssh = "user@host" and a full
                        shell there
  --parallel <N>        With --ssh: how many machines are asked at the same time
                        (default: 4)
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request stays valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet plan
  heimr fleet plan --machines @build --ssh

SEE ALSO
  heimr fleet apply
  heimr fleet status
  heimr remote
```

### heimr fleet doctor

```text
Ask each machine for heimr doctor

USAGE
  heimr fleet doctor [OPTIONS]

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request stays valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet doctor
  heimr fleet doctor --machines Air,Mini --wait 300

SEE ALSO
  heimr doctor
  heimr fleet plan
  heimr remote
```

### heimr fleet apply

```text
Ask each machine to apply what changed in the repo

USAGE
  heimr fleet apply [OPTIONS]

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  -y, --yes             Confirm; without it nothing runs
  --new                 Also apply entries a machine has never had
  --areas <AREAS>       Only these areas, e.g. defaults,dock
  --ssh                 Run heimr apply --yes over SSH instead; needs a full
                        shell there
  --parallel <N>        With --ssh: how many machines run at the same time
                        (default: 4)
  --canary <N>          With --ssh: run this many machines first and start the
                        rest only when none of them failed (default: 0)
  --max-failures <N>    With --ssh: start no more machines once this many failed
  --sudo <HOW>          With --ssh, for settings that need root: each asks every
                        Mac for its password in turn, once takes one password
                        for all of them
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request stays valid, at most 7d (default:
                        24h)
  -h, --help            Show this help

EXAMPLES
  heimr fleet apply --yes
  heimr fleet apply --machines Air --new --yes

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
  [FINGERPRINT]  The key to trust; without it heimr reads the key from the
                 machine's report and asks you to compare

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr fleet trust Air
  heimr fleet trust Air SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98

SEE ALSO
  heimr remote status
  heimr fleet status
```

### heimr fleet upgrade

```text
Ask each machine to upgrade its packages

USAGE
  heimr fleet upgrade [OPTIONS]

OPTIONS
  --machines <NAMES>    Only these machines, comma-separated: names, patterns
                        like node-* and @profile for every machine of a profile
  --except <NAMES>      Leave these machines out, written like --machines
  -y, --yes             Confirm; without it nothing runs
  --no-quit             Leave apps running while Homebrew updates them
  --ssh                 Run heimr upgrade --yes over SSH instead; needs a full
                        shell there
  --parallel <N>        With --ssh: how many machines run at the same time
                        (default: 4)
  --canary <N>          With --ssh: run this many machines first and start the
                        rest only when none of them failed (default: 0)
  --max-failures <N>    With --ssh: start no more machines once this many failed
  --wait <SECONDS>      Wait this long for the answers; 0 sends and returns
                        (default: 120)
  --key <FILE>          SSH key that signs the request (default: the key heimr
                        fleet key chose, then Git's user.signingkey)
  --expires <DURATION>  How long the request stays valid, at most 7d (default:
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
  heimr fleet unlock [OPTIONS]

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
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
  heimr fleet restart [OPTIONS]

OPTIONS
  --machines <NAMES>  Only these machines, comma-separated: names, patterns like
                      node-* and @profile for every machine of a profile
  --except <NAMES>    Leave these machines out, written like --machines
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
                        or the key line; without it heimr looks in the
                        repository
  --mode <MODE>         read: plan and doctor; settings: also apply settings;
                        manage: also packages, files, Terminal and upgrade, at
                        signed commits
  --areas <AREAS>       Only these areas for apply, e.g. defaults,dock
  --for <DURATION>      Switch off automatically after this long, e.g. 2h or 7d
  --poll <SECONDS>      Look for requests this often; 0 looks with each agent
                        run (default: 60)
  --web <URL>           Web address of your Git host, for the page that takes
                        deploy keys
  --domains <PATTERNS>  Preference domains requests may write, e.g.
                        com.apple.*,NSGlobalDomain,eu.exelban.Stats; without it
                        heimr asks about the ones heimr.toml sets
  --background          Also install the background agent, which runs while
                        nobody is logged in; needs administrator rights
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
                    manage: also packages, files, Terminal and upgrade, at
                    signed commits
  --key <KEY>       Public key of a Mac that may sign requests: a .pub file or
                    the key line; repeat for more
  --areas <AREAS>   Only these areas for apply, e.g. defaults,dock
  --for <DURATION>  Switch off automatically after this long, e.g. 2h or 7d
  --poll <SECONDS>  Look for requests this often; 0 looks with each agent run
                    (default: 60)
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
  -h, --help        Show this help

EXAMPLES
  heimr remote off
  heimr remote status

SEE ALSO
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
  --to <LAYER>            Where [headless] goes: here (default), shared or
                          profile:<name>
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
  -h, --help        Show this help

EXAMPLES
  heimr headless off
  heimr headless off --to profile:build

SEE ALSO
  heimr headless on
  heimr status headless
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

SEE ALSO
  heimr upgrade
  heimr doctor --interfaces
```

### heimr release trust

```text
Update heimr only to releases signed by one of these keys; the keys named
replace the list

USAGE
  heimr release trust [OPTIONS] <KEY>...

ARGUMENTS
  <KEY>  Public key that signs releases, as a .pub file or a key line; give
         several to trust more than one

OPTIONS
  -h, --help        Show this help

EXAMPLES
  heimr release trust ~/.ssh/heimr-release.pub
  heimr release trust ~/keys/laptop.pub ~/keys/build.pub

SEE ALSO
  heimr upgrade
  heimr doctor --interfaces
```
