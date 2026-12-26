---
title: "Install nami"
description: "Installation, updates and removal of nami on Linux and macOS."
---

## Install nami

The installer supports Ubuntu, Fedora, Mint, Arch and other distributions on x86_64 and [ARM](#install-on-arm-linux). It asks for your password once and takes a minute or two.

```sh
curl -fsSL https://namios.dev/install | sh
```

Open a new terminal to use the `nami` command. Log out and back in once, so that the app menu lists nami's apps. Next: [Install and update packages](first-apps.md).

The installer checks the release against its signed checksums. If a check fails, nothing is installed.

On a computer with a desktop, the installer also adds [the nami app](nami-app.md). `curl -fsSL https://namios.dev/install | sh -s -- --no-app` or `NAMI_NO_APP=1` leaves it out. `sudo nami remove nami-gui` removes the app; `sudo nami install nami-gui` adds it.

nami is alpha software: some features may not work yet. Every change can be undone. `nami report` reports a problem.

## Install on ARM Linux

nami supports 64-bit ARM computers with Linux: a Raspberry Pi 4 or 5, ARM servers such as AWS Graviton and Ampere, and laptops with Snapdragon chips. The same installer selects the ARM version. Packages are downloaded as ARM builds from the binary cache.

Limits on ARM:

- A package without an ARM build in the binary cache is not installed: nami reports that it isn't ready-built for ARM Linux. This includes unfree apps, which nami builds on x86_64 only. Package files that change an `extends` build do not build on ARM.
- The ARM catalog has no earlier versions (`nami install nodejs@22`) and no app icons in `nami search`.
- Bundles made on ARM run on ARM computers. `--update-url` and `--appimage` require an x86_64 bundle. `nami bundle --test` omits Arch Linux and Linux Mint, which have no ARM images.
- The offline installer and the .deb and .rpm downloads are x86_64 only.
- A Raspberry Pi requires a 64-bit system, such as Raspberry Pi OS (64-bit) or Ubuntu for Raspberry Pi.
- Asahi Linux on Apple silicon uses 16 KB memory pages. Some programs from nixpkgs are built for 4 KB pages and do not start there. When the page size is not 4 KB, the installer prints a warning and leaves out the nami app; `sudo nami install nami-gui` adds it. nami is not tested on Asahi Linux.

## Install on a Mac

nami requires macOS 14 (Sonoma) or newer, on Apple silicon or Intel. Run the same installer in Terminal. It asks for your password once. On an account that is not an administrator, macOS asks for an administrator's name and password.

```sh
curl -fsSL https://namios.dev/install | sh
```

With Homebrew: `brew trust --cask shiolabs/tap/nami && brew install shiolabs/tap/nami`. nami updates itself every day; `brew upgrade` does not update it.

Open a new Terminal window to use the `nami` command. Supported on a Mac:

| Feature | Commands and keys |
|---|---|
| Apps from the catalog | `nami install`, `remove`, `search`, `info`, `list`, `upgrade`, `update` |
| user.nami | `nami apply`, `history`, `diff`, `undo`, with `packages`, `environment`, `aliases` and files in the home folder |
| Services | `services` in user.nami and system.nami, run by launchd ([On a Mac](system-nami.md#macos)) |
| Projects | `project.nami`, `nami shell`, `nami run` and its tasks, `nami up`, `nami hook` |
| Mac apps from Homebrew's casks | `nami install cask:rectangle` |
| Mac App Store apps | `nami install appstore:xcode` |
| Command-line tools from Homebrew's formulae | `nami install formula:blueutil` |
| Other | Tab completion in zsh, bash and fish, `nami self-update` |

Apps with a window, such as Alacritty or IINA, are placed in a folder named **nami Apps** in your Applications folder, where Spotlight, the Dock and Finder find them. Apps for everyone go in nami Apps in the Mac's Applications folder. Removing an app, or undoing the change that added it, removes it from Applications. Other items in nami Apps are not touched. Each app is a full copy and takes its size on disk a second time.

Differences on a Mac:

- Packages are downloaded from the binary cache. Unfree apps are not in it: nami builds them on the Mac from their makers' downloads, in a sandbox. Other packages without a Mac build, and your own packages, are not installed: nami names Homebrew's cask or formula, if there is one. A plain name with a cask of that name installs the cask, with a message.
- Tools from [language registries](language-tools.md) (PyPI, npm, crates.io, Go and the others) are built on the Mac in the same sandbox.
- Desktop `settings`, Flathub apps and bundles are Linux only. nami skips them with a message, so one user.nami works on both.
- The Mac catalog has no earlier versions (`nami install nodejs@22`).
- Apps for everyone require `sudo`: `sudo nami install --system vlc`. Apps for one user do not.
- On an Intel Mac, packages come from nixpkgs 26.05, the last release that builds for Intel Macs. It is supported until the end of 2026.

### Mac apps from Homebrew's casks

Most Mac apps, such as Google Chrome, Visual Studio Code, iTerm2, Slack and Rectangle, are published by their developers and not in nixpkgs. nami installs them from Homebrew's list of casks.

```sh
nami search rectangle            # apps from Homebrew's casks come after the catalog's
nami install cask:rectangle
```

In user.nami, a cask is imported with `from cask import rectangle` and listed as `rectangle` in `packages`. For `from nixpkgs import iterm2`, nami installs nixpkgs' iTerm2 when the Mac catalog has it ready-built, otherwise the cask of that name, and reports which one it used. On Linux, `cask` installs the casks that have a [version for Linux](#homebrew-on-linux) and skips the others with a message.

nami downloads each app from its developer and checks it against the checksum in Homebrew's cask. A few casks, such as Google Chrome's, have no checksum because the developer's link always serves the newest version. nami installs those only if Apple has notarized the app. macOS asks for confirmation the first time a downloaded app is opened. nami keeps a copy of each app it installs, so undoing a removal does not download it again.

- Casks have only the newest version of an app: `nami install cask:rectangle@0.80` is an error.
- `nami upgrade` and the daily update move casks to the newest version. They skip apps that update themselves, such as Chrome and Rectangle.
- Command-line programs inside an app are installed with it: `code` for Visual Studio Code.
- A cask that needs its own installer, other casks or a newer macOS is not installed. nami and `nami info cask:<token>` give the reason and name the unsupported part, such as `installer` or `qlplugin`.

#### Casks that run steps

Some casks run steps during installation (`preflight_steps`, `postflight_steps`). Zoom's installer opens Zoom, and its cask quits it again. nami shows the steps and their effects, then asks. The default answer is No:

```text
cask:zoom: Zoom 7.2.5.90525, from Homebrew's casks
  It runs steps as it's installed, shown here. A yes is to these steps: changed ones ask again.
  runs Apple's installer as root with zoomusInstallerFull.pkg (asks first, showing what it runs and puts in place)
  quits /Applications/zoom.us.app if it's open (your own), after its installer runs
  Its steps:
    │ …
Run its steps and install it? [y/N]
```

Without a terminal, nami installs nothing and prints the command that approves those steps: `nami install --yes cask:<token>#approved=<commit>-<digest>`. `--yes` alone shows the same and installs nothing.

- **Quitting an app** is done by nami itself. It quits only the app at the path the cask names, and only your own copy of it. The question lists this.
- **Other steps run as the user, in a sandbox**, with Homebrew's own code, on the cask's download and apps before nami installs them. The sandbox is described in [Casks that run their file](#casks-that-run-their-file).
- **Refused steps:** steps run as root (`sudo`, changing file ownership), steps that change the home folder or Homebrew's own folders, and steps that stop processes by name. A cask with one is not installed; nami names the step before asking anything.
- **Approval is per set of steps.** nami.lock records their sha256, so another Mac with that nami.lock installs the cask without asking, as does a newer version with the same steps. Changed steps ask again.
- A cask whose steps run in the sandbox cannot be installed for everyone (`--system`). Zoom's can.
- If one of Homebrew's casks runs Ruby (`preflight`, `postflight`), nami uses its file from Homebrew/homebrew-cask, which must match the sha256 in Homebrew's JSON. The file runs under the same rules as a tap's.

#### Programs, fonts and installers

A cask can contain other things than an app. `nami info cask:<token>` lists what a cask installs.

| Cask contents | Installation | Removal |
|---|---|---|
| Command-line programs (`binary`) | Each is linked into PATH, under the name the cask gives it | Removes the links |
| A command Homebrew writes (`command_wrapper`) | A short script in PATH sets the cask's variables, then runs its program with the cask's arguments and those given on the command line | Removes the script |
| Fonts (`font`) | Copied to ~/Library/Fonts, or /Library/Fonts with `--system` | Removes nami's copies; other fonts are not touched |
| A folder of apps (`suite`) | The folder is placed in nami Apps | Removes the folder |
| Apple's installer (`pkg`) | Asks first, then runs the installer as root | Removes the files the installer installed |

```sh
nami info cask:font-fira-code      # what it puts in place
nami install cask:font-fira-code
nami install cask:antigravity-cli  # the command agy
```

A command's script can run a program from the cask's download, from its app, or one of macOS's own, such as `/usr/bin/open`. A command whose script the cask spells out in full, or that runs a program elsewhere on the Mac, is not set up: nami names it and installs the rest of the cask.

macOS checks each program the first time it runs. A program or a font requires a checksum: only apps can be installed without one.

nami never runs an installer without asking. It shows the exact command, who signed the package, the scripts it runs and where its files go, then asks **Run it?**. Gatekeeper must accept the package. Without a terminal, the installer runs only with `nami install --yes`. `sudo` asks for your password. nami keeps the package's receipt (`pkgutil --files`). Removing the cask removes exactly those files and the folders they leave empty, and asks for the password again.

#### Casks from a tap

A Homebrew tap is a GitHub repo named `homebrew-<tap>` in which a developer publishes casks. Its casks are written `cask:<owner>/<tap>/<token>`:

```sh
nami install cask:ada/tools/agy      # Casks/agy.rb in github.com/ada/homebrew-tools
```

The first time, nami shows the cask's contents and effects, read from the tap's newest commit, and asks whether to install it and trust the tap from then on. Taps are not reviewed by nami or Homebrew. nami.lock pins the tap's commit, so another Mac gets the same cask. `nami upgrade` moves the pin to the tap's newest commit and reports changes to the version, the download address and the installed parts. The daily update does not move it.

Without a terminal, nami shows the same, changes nothing and prints the command that installs the commit it showed:

```sh
nami install --yes cask:ada/tools/agy#approved=<commit>
```

A cask file is Ruby. nami reads most of them as data, without running anything. It reads:

- `version`, `sha256`, `url`, `name`, `desc` and `homepage`
- `arch arm: …, intel: …`, and `sha256 arm: …, intel: …`
- `app`, `suite`, `binary`, `font`, `pkg`, and `command_wrapper` with `executable` and `args`
- `depends_on macos:` and `depends_on arch:`
- `on_macos`, `on_arm` and `on_intel` blocks. A Mac reads `on_macos` and its own processor's block, and skips `on_linux`.
- `#{version}` and `#{arch}` in a string. A program's path and name may also contain `#{appdir}`, `#{staged_path}` and `#{HOMEBREW_PREFIX}`.

It skips `livecheck`, `caveats`, `zap`, `conflicts_with`, `manpage` and shell completions.

#### Casks that run their file

A cask with anything else, such as `if`, `on_sonoma`, `Dir[...]`, `preflight` or `postflight_steps`, is installed by running its file. nami shows the whole file and the reason it cannot be read as data. The default answer is No. A yes covers that file at that commit only, even from a trusted tap:

```text
cask:nikitabobko/tap/aerospace: a cask from the tap nikitabobko/tap
  from github.com/nikitabobko/homebrew-tap at 3c1f0d2a9b7e, not reviewed by nami or Homebrew
  nami can't read it as data (it has Ruby's `Dir`), so it runs this file to install it: Ruby from the tap, with Homebrew's cask code.
  It runs as you, without network access. It can change only its own download and apps before nami puts them in place. It can't read your home folder.
  If it takes macOS's download mark off its apps or programs, macOS won't check them before they first run.
  Its file (29 lines, sha256 ab0d811dd41eb98f):
    │ cask "aerospace" do
    …
Run its file and install it? [y/N]
```

Without a terminal, nami installs nothing and prints the command that approves that file: `nami install --yes cask:<owner>/<tap>/<token>#approved=<commit>-<digest>`. `--yes` alone shows the same and installs nothing.

- **Interpreter.** Homebrew's cask code, at a version nami pins, loads the file with Homebrew's own Ruby (about 12 MB to download). Both are fetched on first use and checked against the sha256 nami pins. A Homebrew installation is not used or needed. The result is installed like any cask. nami lists what it installs.
- **Preflight and postflight** run too, Ruby blocks and steps alike, on the download and its apps before nami places them in Applications. A step marked `must_succeed: false` may fail. Any other failure stops the installation, and nothing is installed. A cask with a step that runs as root (`sudo: true`) is not installed.
- **Quarantine.** nami marks a cask's apps and programs as downloaded (`com.apple.quarantine`), so macOS checks them before they first run. When a postflight removes that mark, as AeroSpace's does for an app Apple has not notarized, nami leaves it off and names the app.
- **Sandbox.** The file runs as the user, never as root, so `nami install --system` refuses these casks. It has no network access. It can write only to its own download and apps, and reads nothing else in the home folder. It cannot open other apps, start launchd jobs or run `sudo`. A step that needs more fails.
- **Pinning.** nami.lock records the commit and the file's sha256, so `nami apply` with that nami.lock installs the cask on another Mac without asking. `nami upgrade` moves the pin to the tap's newest commit if the file is unchanged. A changed file is shown and asked about again. Without a terminal, nami changes nothing and prints the command that approves the new file.

### Mac App Store apps

Apps from the Mac App Store, such as Xcode, Things and Final Cut Pro, are written by name: lowercase, words joined by hyphens.

```sh
nami search xcode                  # the App Store's apps come after the catalog's and Homebrew's
nami install appstore:xcode
nami install appstore:final-cut-pro
```

nami resolves the name with Apple's search in your Mac's App Store. A name must match an app's whole App Store name, or the part before its tagline: `appstore:pages` is "Pages: Create Documents". If two apps match, nami installs neither and lists each with its id and seller. Import the app by its id, with a name after `as`:

```nami
from appstore import 595191960 as copyclip

user ada {
	packages {
		copyclip
	}
}
```

The id is the number in the app's App Store address: `apps.apple.com/app/xcode/id497799835` is `appstore:497799835`.

App Store apps belong to an Apple Account, so they are allowed only in user.nami, not in system.nami. On Linux, nami skips them with a message.

The App Store installs the app in /Applications, through [mas](https://github.com/mas-cli/mas), a command-line tool for the App Store. nami takes mas from nixpkgs, or from its signed release on GitHub, checked by its sha256.

- **Sign-in.** The App Store must be signed in to your Apple Account. If it is not, nami prints a message and skips the app: sign in, then run `nami apply` again. nami never asks for the Apple Account's password. macOS may ask for it in its own window.
- **Free apps** are added to your Apple Account when nami installs them.
- **Paid apps** must be bought in the App Store first. nami shows the price. `open macappstore://apps.apple.com/app/id<id>` opens the app's page.
- **Apps bought with another Apple Account** are reported. Sign in with that account, or remove the app and get it again with your own.
- **The Mac's password.** Apple's installer runs as root, so mas asks for your Mac's password with sudo. That requires a terminal: install App Store apps from Terminal, not the nami app.

nami.lock records each app's id and the installed version. For an app listed by name, it records the resolved id; later applies, `nami upgrade`, `nami remove` and `nami undo` use that id without searching. The App Store installs only an app's current version, so `nami apply --locked` installs the current one and reports the version nami.lock had.

The App Store updates its apps itself, unless that is turned off in its settings. `nami upgrade` runs `mas upgrade` for the apps user.nami lists. `nami remove appstore:xcode`, or undoing the change that added it, moves the app to the Trash. nami removes only the apps it installed: an app that was on the Mac before it was listed is kept, with a message.

### Command-line tools from Homebrew's formulae

Some Mac-only command-line tools, such as blueutil and duti, are in Homebrew's formulae and not in nixpkgs. nami installs them from Homebrew's bottles (prebuilt packages). Homebrew is not required.

```sh
nami search bluetooth              # a formula shows only where nixpkgs has nothing of that name, or for a Mac-only tool
nami install formula:blueutil
```

In user.nami, a formula is imported with `from formula import blueutil` and listed as `blueutil` in `packages`. The same lines work [on Linux](#homebrew-on-linux).

nami reads the formula from Homebrew's API, downloads its bottle from ghcr.io and checks it against the formula's sha256. Dependencies are formulae too, each downloaded, checked and installed first. A formula's Ruby code never runs.

Bottles are installed in Homebrew's folder, for which they are built: /opt/homebrew on Apple silicon, /usr/local on an Intel Mac. If /opt/homebrew does not exist, nami creates it with your account as owner, and sudo asks for your password. Each formula is in `Cellar/<name>/<version>`, with its programs linked into PATH. Removing it, or undoing the change that added it, removes the links. Cleanup deletes the folder once no change in the history uses it.

If Homebrew is installed, nami shares its Cellar. nami uses formulae Homebrew installed and never removes them. Homebrew treats the formulae nami installed as its own: remove those with nami.

- Formulae have only the newest version. `openssl@3` is a formula's own name and is valid; `formula:jq@1.7.1` is an error.
- nami.lock records the address and sha256 of each bottle and its dependencies. With [`keep`](keep.md), `nami apply --locked` installs the same bottles again, years later.
- `nami upgrade` moves each formula to its newest version, with its dependencies.
- nami does not compile Homebrew's own formulae. A formula is not installed if it has no bottle for the computer, or if it needs Xcode, a newer macOS or an unsupported post-install step, such as one written in Ruby. `nami info formula:<name>` gives the reason.
- Post-install steps written as data (a link, a folder, a copy, permissions, running one of the formula's own programs) run after the bottle is installed. The ca-certificates, node and python formulae use them.

#### Formulae from a tap

A formula from a tap is written `formula:<owner>/<tap>/<name>`:

```sh
nami install formula:ada/tools/hello-cli     # Formula/hello-cli.rb in github.com/ada/homebrew-tools
```

The first time, nami shows the formula and its origin, read from the tap's newest commit. It asks whether to install the formula and trust the tap from then on. A tap with an installed cask is already trusted. nami.lock pins the tap's commit.

nami reads a formula as data, without running it: its plain lines, its `bottle do` block, and the lines that `on_linux`, `on_macos`, `on_arm`, `if OS.mac?` and similar select for the computer. The formula's contents determine the installation:

| Formula | Installation |
| --- | --- |
| A bottle for the computer | Installs the bottle |
| No bottle, and an `install` that only places files, such as `bin.install "hello"` | Downloads the file the formula names, checks its sha256 and installs the files |
| No bottle, and an `install` that compiles or runs anything else | On Linux, [builds from source](#build-a-taps-formula-from-source). On a Mac, not installed |

A formula nami cannot read as data, for example with `on_sonoma` or `if ENV[...]`, is built from source on Linux. On a Mac it is not installed: nami names the part it could not read.

### The nami app on a Mac

The installer places [the nami app](nami-app.md) in your Applications folder, as **nami**. `--no-app` leaves it out. To remove it, drag it to the Trash: updates then leave it out. To add it later, run the installer again.

- The app has Apps, Your Setup, Projects and History. Sync is not available on a Mac. A project's services start from Terminal, with `nami up`.
- The app is not notarized by Apple. Installed with the installer, it opens without a warning. macOS blocks a copy downloaded with a browser the first time: open **System Settings > Privacy & Security** and click **Open Anyway** under the message about nami.

### Updates and disk space on a Mac

nami updates itself once a day, with the apps installed for everyone and each person's apps from Homebrew's casks. A notification lists the changes. An open app is updated at the first update after it quits. If the Mac is asleep, the update runs when it wakes. [Update nami](#update-nami) describes manual updates.

nami keeps what it installs in `/nix`. The top of macOS's disk is read-only, so `/nix` is a link to `/System/Volumes/Data/nami/nix`. It is not a separate volume: it shares the disk's free space, is encrypted with the rest of the disk when FileVault is on, and is excluded from Time Machine backups. Installation requires no restart. If Nix is already on the Mac, nami uses its `/nix` and adds nothing. nami's own files are in `/nix/var/nami`.

On a Mac where an earlier nami was installed, `/nix` may be a separate APFS volume named Nix Store. It continues to work. Uninstalling nami removes it. `nami doctor` shows which one the Mac has.

For removal, see [Uninstall nami](#uninstall-nami).

## Homebrew on Linux

`formula:` and `cask:` work on Linux, on x86_64 and ARM. Homebrew is not required.

### Formulae on Linux

```sh
nami search --source homebrew ripgrep
nami install formula:ripgrep
```

In user.nami, a formula is imported with `from formula import ripgrep` and listed as `ripgrep` in `packages`. `nami upgrade`, `nami remove`, `nami undo` and nami.lock behave the same for these and for [formulae on a Mac](#command-line-tools-from-homebrews-formulae).

Homebrew builds its Linux bottles for one folder, /home/linuxbrew/.linuxbrew. If it does not exist, nami creates it with your account as owner, and sudo asks for your password. In a script, nami prints the command and changes nothing.

- The bottles run with glibc and GCC's libraries from nami's catalog, so they work on distributions with an older glibc.
- If Homebrew is installed, nami shares its folder and does not touch Homebrew's own files.
- `sudo nami install --system formula:<name>` requires the folder to be owned by root. On namiOS, formulae are allowed only in user.nami.
- Mac-only formulae are not installed. `nami info formula:<name>` gives the reason a formula cannot be installed.
- `gcc` is installed only for the formulae that need its libraries. For the compiler, use nixpkgs' `gcc`.

### Build a tap's formula from source

[Formulae from a tap](#formulae-from-a-tap) work on Linux and on a Mac. On Linux, one without a bottle that needs compiling is built on the computer:

```sh
nami install formula:ada/tools/hello-cli
```

A formula is Ruby, and building it runs that Ruby. nami shows the whole file first; the default answer is No. A yes covers that file only: a changed file is shown and asked about again. Without a terminal, nami prints the command that approves it, `nami install --yes formula:<owner>/<tap>/<name>#approved=<commit>-<digest>`.

- **Sandbox.** The build has no network access and sees nothing of the computer. nami first downloads the source, resources and patches the formula names and checks each one's sha256.
- **Interpreter.** Homebrew's own code, at a version nami pins, runs the build with nixpkgs' Ruby and compiler. Build dependencies come from Homebrew's bottles.
- **Unsupported:** a source fetched with git, a download without a sha256, a `post_install` written in Ruby, or a build that downloads more as it runs, as many Go, Rust and Node ones do. nami reports which applies.
- **Pinning.** nami.lock records the tap's commit and the sha256 of the file and of each download.

### Casks on Linux

Some of Homebrew's casks have a version for Linux: command-line programs, fonts and AppImages.

```sh
nami install cask:codex
nami install cask:zed
nami install cask:font-3270
```

- Programs run with libraries from nixpkgs, so they work the same on any distribution. If nixpkgs lacks a library a program needs, nami names it and installs nothing.
- An AppImage is unpacked and does not need FUSE. It gets an app menu entry and a command in PATH.
- `nami upgrade` moves casks to their newest version, including apps with an updater of their own, which cannot change their files here.
- A user.nami shared with a Mac can list Mac apps. On Linux, nami skips them and reports them in one line.
- A cask without a checksum is not installed. Most of the Google Fonts ones have none: use nixpkgs' `google-fonts`.
- A cask that runs its maker's installer, or needs one of Homebrew's formulae, is not installed. `nami info cask:<name>` gives the reason.
- On namiOS, casks are allowed only in user.nami.
- [Casks from a tap](#casks-from-a-tap) work the same way. If nami cannot read one as data, it shows the file and asks, then runs it in the sandbox only to learn what to download. The cask's own steps never run on Linux.

## Set up from your config repo

`--config` applies a [config repo](config-repos.md) at the end of the installation.

```sh
curl -fsSL https://namios.dev/install | sh -s -- --config github:ada/nami-config
```

It accepts the same values as `nami apply`: `github:ada/nami-config`, `github:ada/nami-config@branch`, or any git URL. If this step fails, nami remains installed; run `nami apply` later.

## Read the script first

To inspect the installer before running it, download it:

```sh
curl -fsSL https://namios.dev/install -o install-nami.sh
less install-nami.sh
sh install-nami.sh
```

## Other installation methods

| Method | Steps |
|---|---|
| `.deb` or `.rpm` | Download it from [Download](https://namios.dev/download), when the release has one, and open it. Removing the package removes nami. |
| Offline | `sudo sh nami-<version>-x86_64-linux.run`. Installing apps still requires a network. |
| NixOS | The same one-line installer, or import the release's `nixos/nami.nix` and run `sudo nixos-rebuild switch`. |
| From source | `./build.sh`, `sudo ./install.sh`, then `sudo nami update --from <catalog> --unsigned` for a catalog you built. |

On NixOS, the installer does not change the configuration and needs no rebuild. nami shares the Nix store, and `nix-collect-garbage` does not remove nami's apps.

## Tab completion

Tab completes commands, options, apps from the catalog, an app's versions, a project's tasks and services, the changes that can be undone, and the keys in a nami file. zsh and fish also show a description of each.

```text
$ nami install fire<Tab>
firefox        -- Fast, Private & Safe Web Browser
firefox-esr    -- Browse the World Wide Web
...
$ nami install firefox@<Tab>
firefox@162  -- 162.0, since Dec 10, 2026
firefox@161  -- 161.0.1, Nov 27 – Dec 10, 2026
```

The installer sets up completion for bash, zsh and fish, if they are installed. It takes effect in a new terminal. bash requires the `bash-completion` package; zsh requires `compinit` in `~/.zshrc`, which most setups have. On namiOS it is already set up.

To load it from your own shell files instead:

```sh
eval "$(nami completions bash)"     # in ~/.bashrc
eval "$(nami completions zsh)"      # in ~/.zshrc, after compinit
nami completions fish | source      # in ~/.config/fish/config.fish
```

## Permissions

Members of the distribution's admin group (`wheel`, `sudo` or `admin`) are admins.

```sh
nami install vlc                   # anyone: just for you, in your user.nami
nami install --system vlc          # admins: for everyone, in /etc/nami/system.nami
nami status                        # says which you are
```

Admins install for everyone without `sudo`: the `nami-daemon` service checks who is asking and makes the change as root. For `nami apply` and `nami undo`, `sudo` selects the file: user.nami without it, system.nami with it.

```sh
nami apply          # your user.nami
sudo nami apply     # the computer's, /etc/nami/system.nami
sudo nami undo      # the computer's last change
```

## System requirements

| | |
|---|---|
| Tested distributions | Ubuntu, Debian, Fedora, Arch, openSUSE, Alpine and Void. nami also runs on NixOS. |
| macOS | 14 (Sonoma) or newer |
| Processor | x86_64 or ARM (aarch64) |
| Programs | `curl` or `wget`, and `sudo` once |
| Services in nami files | systemd. On Alpine and Void, apps and files work. |

Everything nami installs is under `/nix`. On a read-only system such as Fedora Silverblue or SteamOS, the installer mounts `/var/lib/nami/nix` on `/nix`. [Files on disk](https://namios.dev/docs/reference/files-on-disk) lists every path nami uses.

## Update nami

nami updates itself once a day, with the apps in /etc/nami/system.nami, and shows a notification. It checks each release's signature before installing it. Updates do not change your nami files.

To update now, open the nami app and click **Apps**, then **Installed**, then **Update All**, which updates your apps and nami. In a terminal:

```sh
nami self-update            # an admin, without sudo
sudo nami self-update       # anyone else
nami self-update --check    # only say whether there's a newer version
```

`updates manual` in system.nami turns off the daily update. Run `sudo nami apply` after adding it:

```nami file="/etc/nami/system.nami" diff
  from nixpkgs import vlc

  system {
  	packages {
  		vlc
  	}
+ 	updates manual
  }
```

For your own apps, see [Update your apps](first-apps.md#upgrade-packages).

## Adopt installed programs

`nami adopt` finds programs installed with apt, pip, pipx, uv, npm, cargo or Homebrew, installs each with nami and lists it in your file:

```sh
nami adopt
```

See [Bring in programs installed outside nami](changes.md#adopt-programs-installed-outside-nami).

## Bring your Nix setup

`nami import` converts Nix configurations to nami files. nami installs from nixpkgs and the same binary cache as Nix, so the packages are the same.

```sh
nami import ~/.config/home-manager/home.nix
```

```nami file="~/.config/nami/user.nami" diff
- from nixpkgs import firefox
+ from nixpkgs import {
+ 	firefox
+ 	ripgrep
+ }

  user ada {
  	packages {
  		firefox
+ 		ripgrep
+ 	}
+ 	environment {
+ 		EDITOR "nvim"
  	}
  }
+
+ // Not converted from home.nix (nami import):
+ //   xdg.mimeApps: no nami equivalent
```

```sh
nami import .                                    # a flake's dev shell or shell.nix → project.nami
sudo nami import /etc/nixos/configuration.nix    # NixOS → /etc/nami/system.nami
nami import ~/dotfiles --to user --dry-run       # show what it would write
```

When a program's package defines where its settings file is, its module's options are written to that file, in its own format, in `home/` next to user.nami ([Dotfiles and program settings](program-settings.md#import-home-manager-settings)). `lib.getExe pkgs.gopls` becomes the program's name, `gopls`, never a store path that changes with each update. A dotfiles repo without Nix, or a GNU Stow folder, is imported as files: `nami import ~/dotfiles` copies them into `home/` and links them.

Import merges into the file and applies nothing; run `nami apply` next. Settings with no nami equivalent, such as overlays or the bootloader, are listed at the end of the file. When leaving home-manager, remove it and switch first, so that its links in the home folder are removed.

| Nix | nami |
|---|---|
| `configuration.nix`, home-manager | `system.nami`, user.nami |
| a flake's dev shell, `flake.lock` | `project.nami`, `nami.lock` |
| `nixos-rebuild switch`, `home-manager switch` | `nami apply` |
| `nix develop`, direnv's `use flake` | `nami shell`, `nami hook` |
| generations, `--rollback` | `nami history`, `nami undo` |
| `overrideAttrs`, `stdenv.mkDerivation` | `extends`, a [package file](packages.md) |
| `environment.etc`, `home.file`, `dconf.settings` | `files`, `home/`, `settings` |

nami and an installed Nix share one `/nix/store`. `NAMI_NIX=off` makes nami ignore Nix.

## Uninstall nami

Uninstalling removes nami, the nami app, every app and tool installed with nami, and nami's store. To remove one app instead, run `nami remove <name>`, or click **Remove** on its page in the nami app.

### In the nami app

- **On Linux:** open nami, click **Apps**, then **Installed**. At the bottom, under **nami**, click **Uninstall nami…**.
- **On a Mac:** choose **nami > Uninstall nami…** in the menu bar. It is also at the bottom of **Apps › Installed**.

The app lists what it removes and what it keeps. Click **Uninstall nami**, then enter your password. When it finishes, click **Quit**.

On a Mac, dragging nami from Applications to the Trash removes only the app, not nami or the apps installed with it.

### In a terminal

```sh
sudo nami self-uninstall
```

The command lists what it removes and what it keeps, then asks you to type `uninstall`. Any other answer cancels. `--yes` skips the question.

If the `nami` command does not work, the web uninstaller finds nami's uninstaller on the computer and asks the same question:

```sh
curl -fsSL https://namios.dev/uninstall | sh
```

In a script, run it with `sh -s -- --yes`.

If nami was installed with Homebrew, `brew uninstall --cask nami` runs the same uninstaller, without the question.

### Files kept

- Your nami files: user.nami, `~/.config/nami`, and on Linux the system's files in `/etc/nami`. After a new installation they set up the computer again.
- The home folder and its contents.
- Anything in `/nix/store` that is not nami's, such as the packages of a separately installed Nix.

The services and `/etc` files that `nami apply` set up are removed, and files they replaced are restored. If nami was installed from the `.deb` or `.rpm`, `sudo nami self-uninstall` removes the package too.

On a Mac, nami's folder for `/nix` and its line in /etc/synthetic.conf (or the Nix Store volume) are also removed, unless Nix uses them. The `/nix` link is removed at the next restart.
