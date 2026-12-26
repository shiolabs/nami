---
title: "Install nami"
description: "Put nami on Linux or a Mac, keep it up to date, and take it off again."
---

## Install nami

Run the installer in a terminal on Ubuntu, Fedora, Mint, Arch or any other distribution, on x86_64 or [ARM](#install-on-arm-linux). It asks for your password once and takes a minute or two.

```sh
curl -fsSL https://namios.dev/install | sh
```

Open a new terminal and try `nami install firefox`. Log out and back in once, so your app menu finds nami's apps. Then go on to [Your first apps](first-apps.md).

The installer checks the release against its signed checksums. If a check fails, nothing is installed.

On a computer with a desktop, the installer also adds [the nami app](nami-app.md). To leave it out, install with `curl -fsSL https://namios.dev/install | sh -s -- --no-app`, or set `NAMI_NO_APP=1`. Later, `sudo nami remove nami-gui` removes the app and `sudo nami install nami-gui` adds it.

nami is alpha software: most things work, some may not yet, and you can undo every change. If something isn't working, run `nami report`.

## Install on ARM Linux

nami runs on 64-bit ARM computers with Linux: a Raspberry Pi 4 or 5 with a 64-bit system, ARM servers like AWS Graviton and Ampere, and laptops with Snapdragon chips. The same installer picks the ARM version. Everything else on this page works the same, and packages come ready-built for ARM from the binary cache.

Some things aren't on ARM yet:

- If the binary cache has no ARM build of a package, nami says it isn't ready-built for ARM Linux. That includes apps that aren't free software, which nami builds on x86_64 computers. Package files that change an `extends` build don't build on ARM yet.
- Earlier versions, like `nami install nodejs@22`, and app icons in `nami search` aren't in the ARM catalog yet.
- Bundles you make on ARM are for ARM computers. `--update-url` and `--appimage` are for x86_64 bundles so far, and `nami bundle --test` leaves out Arch Linux and Linux Mint, which have no ARM images.
- The offline installer and the .deb and .rpm downloads are for x86_64.
- A Raspberry Pi needs a 64-bit system, like Raspberry Pi OS (64-bit) or Ubuntu for Raspberry Pi.
- Asahi Linux on Apple silicon Macs uses 16 KB memory pages, and some programs from nixpkgs are made for 4 KB pages and don't start there. The installer tells you when your computer uses pages other than 4 KB, and leaves out the nami app there. You can still add it with `sudo nami install nami-gui`. nami hasn't been tested on Asahi Linux.

## Install on a Mac

nami runs on Macs with Apple silicon and on Intel Macs, with macOS 14 (Sonoma) or newer. Run the same installer in Terminal. It asks for your password once. On an account that isn't an administrator, macOS asks for an administrator's name and password instead.

```sh
curl -fsSL https://namios.dev/install | sh
```

Or with Homebrew: `brew trust --cask shiolabs/tap/nami && brew install shiolabs/tap/nami`. nami updates itself every day. `brew upgrade` leaves it alone.

Open a new Terminal window and try `nami install ripgrep`. Your apps, your user.nami and your projects work on a Mac too:

| Works on a Mac | What to run |
|---|---|
| Apps from the catalog | `nami install`, `remove`, `search`, `info`, `list`, `upgrade`, `update` |
| Your user.nami | `nami apply`, `history`, `diff`, `undo`, with `packages`, `environment`, `aliases` and files in your home folder |
| Services | `services` in your user.nami and in system.nami, run by launchd ([On a Mac](system-nami.md#on-a-mac)) |
| Projects | `project.nami`, `nami shell`, `nami run` and its tasks, `nami up`, `nami hook` |
| Mac apps from Homebrew's casks | `nami install cask:rectangle` |
| Mac App Store apps | `nami install appstore:xcode` |
| Command-line tools from Homebrew's formulae | `nami install formula:blueutil` |
| Everything else | Tab completion in zsh, bash and fish, `nami self-update` |

Apps with a window, like Alacritty or IINA, go in a folder named **nami Apps** in your Applications folder, so Spotlight, the Dock and Finder find them. Apps for everyone go in nami Apps in the Mac's Applications folder. When you remove an app, or undo the change that added it, nami takes it out of Applications too. Anything else you put in nami Apps stays. Each app is a full copy, so it takes its size again on your disk.

What's different on a Mac:

- Packages come ready-built from the binary cache. Apps that aren't free software aren't in it, so nami builds them on your Mac from their makers' downloads, in a sandbox. For any other package without a Mac build, or a package of your own, nami says it isn't ready-built for Mac. It then names Homebrew's cask or formula of it, if Homebrew has one. A plain name with a cask of that name installs the cask, and nami says so.
- Tools from [language registries](language-tools.md) (PyPI, npm, crates.io, Go and the others) are built on your Mac in the same sandbox.
- Desktop `settings`, Flathub apps and bundles are Linux features. nami leaves them out and says so, so one user.nami works on both.
- Earlier versions, like `nami install nodejs@22`, aren't in the Mac catalog yet.
- Apps for everyone on the Mac need `sudo`: `sudo nami install --system vlc`. Everything for you works without it.
- On an Intel Mac, packages come from nixpkgs 26.05, the last release that builds for Intel Macs. It's supported until the end of 2026.

### Mac apps from Homebrew's casks

Most Mac apps, like Google Chrome, Visual Studio Code, iTerm2, Slack or Rectangle, come from their developers, not from nixpkgs. Homebrew lists them as casks, and nami installs them from that list.

```sh
nami search rectangle            # apps from Homebrew's casks come after the catalog's
nami install cask:rectangle
```

In your user.nami, write `from cask import rectangle`, and `rectangle` in `packages`. A name imported from nixpkgs works too: `from nixpkgs import iterm2` is nixpkgs' iTerm2 when the Mac catalog has it ready-built, and otherwise the cask of that name. nami says which one it used. On Linux, `cask` installs the casks that have a [version for Linux](#homebrew-on-linux). nami leaves out the others and says so.

nami downloads each app from its developer and checks it against the checksum in Homebrew's cask. A few casks have no checksum, because the developer's link always has the newest version, like Google Chrome's. nami installs those only if Apple has notarized the app. macOS asks before you open a downloaded app the first time. nami keeps a copy of each app it installs, so undoing a removal doesn't download it again.

- Casks have only the newest version of an app, so `nami install cask:rectangle@0.80` doesn't work.
- `nami upgrade` and the daily update move casks to the newest version. They skip apps that update themselves, like Chrome or Rectangle.
- Command-line programs inside an app come with it: `code` for Visual Studio Code.
- If a cask needs its own installer, other casks or a newer macOS, nami says why when you try. It names the part it doesn't install, like `installer` or `qlplugin`. `nami info cask:<token>` says it too.

#### Casks that run steps

Some casks run steps as they're installed (`preflight_steps`, `postflight_steps`). Zoom's installer opens Zoom, and its cask quits it again. nami shows the steps and what they do, then asks. The answer is No unless you type yes:

```text
cask:zoom: Zoom 7.2.5.90525, from Homebrew's casks
  It runs steps as it's installed, shown here. A yes is to these steps: changed ones ask again.
  runs Apple's installer as root with zoomusInstallerFull.pkg (asks first, showing what it runs and puts in place)
  quits /Applications/zoom.us.app if it's open (your own), after its installer runs
  Its steps:
    │ …
Run its steps and install it? [y/N]
```

Without a terminal, nami installs nothing and prints the command that says yes to those steps: `nami install --yes cask:<token>#approved=<commit>-<digest>`. `--yes` alone shows the same and installs nothing.

- **nami quits the app itself.** It quits only the app at the path the cask names, and only your own copy of it. It says so before you answer.
- **Other steps run as you, in a sandbox**, with Homebrew's own code, on the cask's download and apps before nami puts them in place. See [Casks that run their file](#casks-that-run-their-file) for what the sandbox allows.
- **Some steps aren't run, and the cask isn't installed.** nami names the step before it asks anything. These are steps run as root (`sudo`, changing who owns files), steps that change your home folder or Homebrew's own folders, and steps that stop processes by their name.
- **The same steps go on.** nami.lock keeps their sha256, so another Mac with that nami.lock installs the cask without asking. A newer version with the same steps installs without asking. Changed steps ask again.
- A cask whose steps run in the sandbox can't be installed for everyone (`--system`). Zoom's can.
- If one of Homebrew's casks runs Ruby (`preflight`, `postflight`), nami uses its file from Homebrew/homebrew-cask. The file must match the sha256 in Homebrew's JSON. Then it runs the file as it runs a tap's.

#### Programs, fonts and installers

Not every cask is an app. `nami info cask:<token>` says what a cask puts in place before you install it.

| A cask with | What nami does | When you remove it |
|---|---|---|
| Command-line programs (`binary`) | Links each one into your PATH, with the name the cask gives it | The links go |
| A command Homebrew writes (`command_wrapper`) | Puts a short script in your PATH. It sets the cask's variables, then runs its program with the cask's arguments and yours. | The script goes |
| Fonts (`font`) | Copies them into ~/Library/Fonts, or /Library/Fonts with `--system` | nami's copies go; fonts you put there stay |
| A folder of apps (`suite`) | Puts the folder in nami Apps | The folder goes |
| Apple's installer (`pkg`) | Asks first, then runs the installer as root | The files the installer put in place go |

```sh
nami info cask:font-fira-code      # what it puts in place
nami install cask:font-fira-code
nami install cask:antigravity-cli  # the command agy
```

A command's script runs a program from the cask's download, from its app, or one of macOS's own, like `/usr/bin/open`. A command whose script the cask spells out in full, or that runs a program elsewhere on the Mac, isn't set up. nami says which one. The rest of the cask is installed.

macOS checks each program the first time it runs, as it checks apps. A program or a font needs a checksum: only apps can be installed without one.

nami never runs an installer without asking. It shows the exact command, who signed the package, the scripts it runs and where its files go, then asks **Run it?**. Gatekeeper must accept the package. Without a terminal, nami doesn't run it unless you said `nami install --yes`. You type your password for `sudo`. nami keeps the package's receipt (`pkgutil --files`). Removing the cask removes exactly those files and the folders they leave empty, and asks for your password again.

#### Casks from a tap

Some developers publish their casks in a Homebrew tap of their own, a GitHub repo named `homebrew-<tap>`. Write the cask as `cask:<owner>/<tap>/<token>`:

```sh
nami install cask:ada/tools/agy      # Casks/agy.rb in github.com/ada/homebrew-tools
```

The first time, nami shows what the cask is and does, read from the tap's newest commit, and asks whether to install it and trust the tap from now on. Nobody at nami or Homebrew reviews a tap. nami.lock pins the tap's commit, so another Mac gets the same cask. `nami upgrade` moves it to the tap's newest commit and says what changed: the version, where it downloads from, what it puts in place. The daily update doesn't change it.

Without a terminal, nami shows the same and changes nothing. It ends with the command that installs the commit it showed:

```sh
nami install --yes cask:ada/tools/agy#approved=<commit>
```

A cask file is Ruby. nami reads most of them as data, without running anything:

- `version`, `sha256`, `url`, `name`, `desc` and `homepage`
- `arch arm: …, intel: …`, and `sha256 arm: …, intel: …`
- `app`, `suite`, `binary`, `font`, `pkg`, and `command_wrapper` with `executable` and `args`
- `depends_on macos:` and `depends_on arch:`
- `on_macos`, `on_arm` and `on_intel` blocks. A Mac reads `on_macos` and its own processor's block. It skips `on_linux`.
- `#{version}` and `#{arch}` in a string. A program's path and name may also have `#{appdir}`, `#{staged_path}` and `#{HOMEBREW_PREFIX}`.

It skips `livecheck`, `caveats`, `zap`, `conflicts_with`, `manpage` and the shells' completions.

#### Casks that run their file

A cask with anything else, like `if`, `on_sonoma`, `Dir[...]`, `preflight` or `postflight_steps`, is installed by running its file. nami shows the whole file and says why it can't read it as data. The answer is No unless you type yes, and the yes is to that file at that commit, even from a tap you trust:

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

Without a terminal, nami installs nothing and prints the command that says yes to that file: `nami install --yes cask:<owner>/<tap>/<token>#approved=<commit>-<digest>`. `--yes` alone shows the same and installs nothing.

- **Homebrew's own code reads it.** Homebrew's cask code, at a version nami pins, loads the file with Homebrew's own Ruby (about 12 MB to download), both fetched the first time they're needed and checked against the sha256 nami pins. Homebrew itself isn't used, or needed. What it reads is installed like any cask. nami says what it puts in place as it installs it.
- **Its preflight and postflight run too**, Ruby blocks and steps alike, on its download and its apps before nami puts them in Applications. A step its cask says may fail (`must_succeed: false`) doesn't stop the install. Any other failure does, and nothing is installed. A step that runs something as root (`sudo: true`) isn't run, and the cask isn't installed. nami marks a cask's apps and programs as downloaded (`com.apple.quarantine`), so macOS checks them before they first run. When a postflight takes that mark off, as AeroSpace's does for an app Apple hasn't notarized, nami leaves it off and says which.
- **As you, in a sandbox.** It never runs as root, so `nami install --system` refuses these casks. It has no network access. It can't write anywhere but its own download and apps, or read anything in your home folder but those. It can't open other apps, start launchd jobs or run `sudo`. A step that needs more fails.
- **The same file goes on.** nami.lock keeps the commit and the file's sha256, so `nami apply` with that nami.lock installs it on another Mac without asking. `nami upgrade` moves it to the tap's newest commit if the file there is the same. A changed file is shown and asked about again. Without a terminal, it stays as it is, and nami prints the command that says yes to the new file.

### Mac App Store apps

Apps from the Mac App Store, like Xcode, Things or Final Cut Pro, are written by their name: lowercase, words joined by hyphens.

```sh
nami search xcode                  # the App Store's apps come after the catalog's and Homebrew's
nami install appstore:xcode
nami install appstore:final-cut-pro
```

nami finds the name with Apple's search in your Mac's App Store. A name matches an app's whole App Store name, or the part before its tagline: `appstore:pages` is "Pages: Create Documents". Only an exact match counts. If two apps have the name, nami installs neither: it lists each with its id and seller. Write the one you want by its id, and give it a name with `as`:

```nami
from appstore import 595191960 as copyclip

user ada {
	packages {
		copyclip
	}
}
```

The id is the number in the app's App Store address: `apps.apple.com/app/xcode/id497799835` is `appstore:497799835`.

App Store apps belong to your Apple Account, so they go in your user.nami, never in system.nami. On Linux, nami leaves them out and says so.

The App Store installs the app in /Applications, through [mas](https://github.com/mas-cli/mas), a command-line tool for the App Store. nami takes mas from nixpkgs, or from its signed release on GitHub, checked by its sha256.

- **Sign in first.** The App Store must be signed in to your Apple Account. If it isn't, nami says so and leaves the app out: sign in, then run `nami apply` again. nami never asks for your Apple Account's password. macOS may ask for it in its own window.
- **Free apps** are added to your Apple Account when nami installs them.
- **Paid apps** must be bought in the App Store first. nami says the price. `open macappstore://apps.apple.com/app/id<id>` opens the app's page.
- **Bought with another Apple Account:** nami says so. Sign in with that account, or remove the app and get it again with yours.
- **Your Mac's password.** Apple's installer runs as root, so mas asks for your Mac's password with sudo. That needs a terminal: install App Store apps from Terminal, not the nami app.

nami.lock keeps each app's id and the version that was installed. For an app listed by name, it keeps the id the name was found as, so later applies, `nami upgrade`, `nami remove` and `nami undo` use that id and don't search again. The App Store installs only an app's current version, so `nami apply --locked` installs the current one and says which version nami.lock had.

The App Store updates its apps itself, unless you turned that off in its settings. `nami upgrade` runs `mas upgrade` for the apps your user.nami lists. `nami remove appstore:xcode`, or undoing the change that added it, moves the app to the Trash. nami removes only the apps it installed: an app that was on your Mac before you listed it stays, and nami says so.

### Command-line tools from Homebrew's formulae

Some command-line tools exist only for a Mac, like blueutil or duti, and nixpkgs doesn't have them. Homebrew's formulae do. nami installs them from Homebrew's bottles, its ready-built packages. You don't need Homebrew.

```sh
nami search bluetooth              # a formula shows only where nixpkgs has nothing of that name, or for a Mac-only tool
nami install formula:blueutil
```

In your user.nami, write `from formula import blueutil`, and `blueutil` in `packages`. The same lines work [on Linux](#homebrew-on-linux).

nami reads the formula from Homebrew's API, downloads its bottle for your Mac from ghcr.io and checks it against the formula's sha256. Its dependencies are formulae too, each downloaded, checked and installed first. A formula's Ruby code never runs.

Bottles go in Homebrew's folder, which they're built for: /opt/homebrew on Apple silicon, /usr/local on an Intel Mac. If /opt/homebrew isn't there, nami makes it yours first, and sudo asks for your password. Each formula is in `Cellar/<name>/<version>`, its programs linked into your PATH. Removing it, or undoing the change that added it, takes them out of your PATH. Its folder goes when nami cleans up, once no change in your history uses it.

If Homebrew is installed too, nami shares its Cellar. nami uses a formula Homebrew installed and never removes it. Homebrew sees the formulae nami installed as its own: remove those with nami.

- Formulae have only the newest version. `openssl@3` is a formula of its own name, so it works; `formula:jq@1.7.1` doesn't.
- nami.lock keeps each bottle's address and sha256, its dependencies' too. With [`keep`](keep.md), `nami apply --locked` installs the same bottles again, years later.
- `nami upgrade` moves each formula to its newest version, with its dependencies.
- nami doesn't compile Homebrew's own formulae, so one without a bottle for your computer isn't installed. Neither is one that needs Xcode, a newer macOS, or a post-install step nami doesn't do, such as one written in Ruby. `nami info formula:<name>` says why.
- Post-install steps written as data (a link, a folder, a copy, permissions, one of the formula's own programs run) are done after the bottle is in place. The ca-certificates, node and python formulae use them.

#### Formulae from a tap

A formula from someone's tap is written `formula:<owner>/<tap>/<name>`:

```sh
nami install formula:ada/tools/hello-cli     # Formula/hello-cli.rb in github.com/ada/homebrew-tools
```

The first time, nami shows what the formula is and where it comes from, read from the tap's newest commit, and asks whether to install it and trust the tap from now on. A tap you have a cask from is trusted already. nami.lock pins the tap's commit.

nami reads a formula as data, without running it: its plain lines, its `bottle do` block, and the lines `on_linux`, `on_macos`, `on_arm`, `if OS.mac?` and the like pick for your computer. Then it installs it in one of these ways:

| The formula has | What nami does |
| --- | --- |
| A bottle for your computer | Pours it |
| No bottle, and an `install` that only puts files in place, like `bin.install "hello"` | Downloads the file the formula names, checks its sha256 and puts the files in place |
| No bottle, and an `install` that compiles or runs anything else | On Linux, [builds it from source](#build-a-taps-formula-from-source). On a Mac, it isn't installed |

A formula with something nami can't read, like `on_sonoma` or `if ENV[...]`, is built from source on Linux. On a Mac it isn't installed, and nami says what it couldn't read.

### The nami app on a Mac

The installer puts [the nami app](nami-app.md) in your Applications folder, as **nami**. To leave it out, install with `--no-app`. To remove it, drag it to the Trash: updates then leave it out. To add it later, run the installer again.

- The app has Apps, Your Setup, Projects and History. Sync isn't on a Mac yet, and a project's services start from Terminal, with `nami up`.
- The app isn't notarized by Apple yet. Installed with the installer, it opens without a warning. A copy downloaded with a browser is stopped the first time: open **System Settings > Privacy & Security** and click **Open Anyway** under the message about nami.

### Updates and disk space on a Mac

nami updates itself once a day on a Mac too, with the apps you installed for everyone and each person's apps from Homebrew's casks. A notification says what changed. An app that's open is updated at the first update after you quit it. If your Mac is asleep, the update runs when it wakes. To update only when you ask, see [Update nami](#update-nami).

nami keeps what it installs in `/nix`. macOS keeps the top of the disk read-only, so `/nix` is a link to `/System/Volumes/Data/nami/nix` on your Mac's disk. It isn't a separate volume: it shares your disk's free space, is encrypted with the rest of your disk when FileVault is on, and is left out of Time Machine backups. Installing needs no restart. If Nix is already on your Mac, nami uses its `/nix` and adds nothing. nami's own files are in `/nix/var/nami`.

On a Mac where an earlier nami was installed, `/nix` may be an APFS volume of its own named Nix Store. It keeps working, and uninstalling nami removes it. `nami doctor` shows which one your Mac has.

To uninstall nami from a Mac, see [Uninstall nami](#uninstall-nami).

## Homebrew on Linux

`formula:` and `cask:` work on Linux too, on x86_64 and ARM. You don't need Homebrew.

### Formulae on Linux

```sh
nami search --source homebrew ripgrep
nami install formula:ripgrep
```

In your user.nami, write `from formula import ripgrep`, and `ripgrep` in `packages`. `nami upgrade`, `nami remove`, `nami undo` and nami.lock work as they do for [formulae on a Mac](#command-line-tools-from-homebrews-formulae).

Homebrew builds its Linux bottles for one folder, /home/linuxbrew/.linuxbrew. If it isn't there, nami makes it yours first, and sudo asks for your password. In a script, nami prints the command and changes nothing.

- The bottles run with glibc and GCC's libraries from nami's catalog, so they work on distributions with an older glibc.
- If Homebrew is installed too, nami shares its folder and leaves Homebrew's own files as they are.
- `sudo nami install --system formula:<name>` needs the folder to be root's. On namiOS, formulae go in user.nami only.
- Formulae Homebrew has only for Macs aren't installed. `nami info formula:<name>` says why a formula can't be.
- `gcc` is installed only for the formulae that need its libraries. For the compiler, use nixpkgs' `gcc`.

### Build a tap's formula from source

[Formulae from a tap](#formulae-from-a-tap) work on Linux as on a Mac. One without a bottle that needs compiling is built on your computer:

```sh
nami install formula:ada/tools/hello-cli
```

A formula is Ruby, and building it runs that Ruby. nami shows the whole file first, and the answer is No unless you type yes. The yes is to that file only: a changed file is shown and asked about again. Without a terminal, nami prints the command that says yes to it, `nami install --yes formula:<owner>/<tap>/<name>#approved=<commit>-<digest>`.

- **The build runs in a sandbox.** It has no network access and sees nothing of your computer. nami downloads the source, resources and patches the formula names first, and checks each one's sha256.
- **Homebrew's own code runs it**, at a version nami pins, with nixpkgs' Ruby and compiler. What it's built with comes from Homebrew's bottles.
- **Some can't be built**: a source fetched with git, a download without a sha256, a `post_install` written in Ruby, or a build that downloads more as it runs, as many Go, Rust and Node ones do. nami says which it is.
- nami.lock keeps the tap's commit, the file's sha256 and each download's.

### Casks on Linux

Some of Homebrew's casks have a version for Linux: command-line programs, fonts and AppImages.

```sh
nami install cask:codex
nami install cask:zed
nami install cask:font-3270
```

- Programs run with libraries from nixpkgs, so they work the same on any distribution. If nixpkgs doesn't have a library one needs, nami names it and installs nothing.
- An AppImage is unpacked, so it doesn't need FUSE. It gets an entry in your app menu and a command in your PATH.
- `nami upgrade` moves casks to their newest version. That includes apps that would update themselves, because they can't change their own files here.
- A user.nami you share with a Mac can list Mac apps too. On Linux, nami leaves those out in one line.
- A cask without a checksum isn't installed. Most of the Google Fonts ones have none: use nixpkgs' `google-fonts`.
- A cask that runs its maker's installer, or needs one of Homebrew's formulae, isn't installed. `nami info cask:<name>` says why.
- On namiOS, casks go in user.nami only.
- [Casks from a tap](#casks-from-a-tap) work the same way. If nami can't read one as data, it shows the file and asks, then runs it in the sandbox only to learn what to download. The cask's own steps never run on Linux.

## Set up from your config repo

If you keep your nami files in a [config repo](config-repos.md), the installer can apply it right away.

```sh
curl -fsSL https://namios.dev/install | sh -s -- --config github:ada/nami-config
```

`--config` takes what `nami apply` takes: `github:ada/nami-config`, `github:ada/nami-config@branch`, or any git URL. If that step fails, nami stays installed and you can run `nami apply` later.

## Read the script first

You can download the installer and look at it before you run it.

```sh
curl -fsSL https://namios.dev/install -o install-nami.sh
less install-nami.sh
sh install-nami.sh
```

## Install another way

| Way | How |
|---|---|
| `.deb` or `.rpm` | Download it from [Download](https://namios.dev/download), when the release has one, and open it. Removing the package removes nami. |
| Offline | `sudo sh nami-<version>-x86_64-linux.run`. Apps still download, so installing them needs a network. |
| NixOS | The same one-line installer, or import the release's `nixos/nami.nix` and run `sudo nixos-rebuild switch`. |
| From source | `./build.sh`, `sudo ./install.sh`, then `sudo nami update --from <catalog> --unsigned` for a catalog you built. |

On NixOS, the installer changes nothing in your configuration and needs no rebuild. nami shares the Nix store, and `nix-collect-garbage` leaves nami's apps alone.

## Complete commands with Tab

Press Tab while you type a nami command, and your shell shows what fits: commands, options, apps from the catalog, an app's versions, your project's tasks and services, the changes you can undo, and the keys in your nami file. zsh and fish show what each one is.

```text
$ nami install fire<Tab>
firefox        -- Fast, Private & Safe Web Browser
firefox-esr    -- Browse the World Wide Web
...
$ nami install firefox@<Tab>
firefox@162  -- 162.0, since Dec 10, 2026
firefox@161  -- 161.0.1, Nov 27 – Dec 10, 2026
```

The installer sets it up for bash, zsh and fish, if you have them. Open a new terminal after you install. In bash it needs the `bash-completion` package, and in zsh it needs `compinit` in your `~/.zshrc`, which most setups already have. On namiOS it's already set up.

If you keep your own shell files, load it there instead:

```sh
eval "$(nami completions bash)"     # in ~/.bashrc
eval "$(nami completions zsh)"      # in ~/.zshrc, after compinit
nami completions fish | source      # in ~/.config/fish/config.fish
```

## Know who can change what

nami uses your distribution's admin group: anyone in `wheel`, `sudo` or `admin` is an admin.

```sh
nami install vlc                   # anyone: just for you, in your user.nami
nami install --system vlc          # admins: for everyone, in /etc/nami/system.nami
nami status                        # says which you are
```

Admins install for everyone without `sudo`: a small service, `nami-daemon`, makes the change as root after checking who's asking. `sudo` decides which file `nami apply` and `nami undo` mean: yours without it, the computer's with it.

```sh
nami apply          # your user.nami
sudo nami apply     # the computer's, /etc/nami/system.nami
sudo nami undo      # the computer's last change
```

## Check what it needs

nami is tested on Ubuntu, Debian, Fedora, Arch, openSUSE, Alpine and Void, and runs on NixOS, on x86_64 or ARM (aarch64) processors. It also runs on Macs with macOS 14 (Sonoma) or newer. It needs `curl` or `wget`, and `sudo` once. Services in your files need systemd; on Alpine or Void, apps and files work.

Everything nami installs lives under `/nix`. On a read-only system like Fedora Silverblue or SteamOS, the installer mounts `/var/lib/nami/nix` on `/nix`. Every path nami touches is in [Files on disk](https://namios.dev/docs/reference/files-on-disk).

## Update nami

nami updates itself once a day, with the apps in /etc/nami/system.nami, and says so in a notification. It checks each new release's signature before it installs it. Your nami files don't change.

To update now, open the nami app, click **Apps**, then **Installed**, then **Update All**: it updates your apps and nami. Or run:

```sh
nami self-update            # an admin, without sudo
sudo nami self-update       # anyone else
nami self-update --check    # only say whether there's a newer version
```

To update only when you ask, add one line to system.nami and run `sudo nami apply`:

```nami file="/etc/nami/system.nami" diff
  from nixpkgs import vlc

  system {
  	packages {
  		vlc
  	}
+ 	updates manual
  }
```

To update your own apps, see [Update your apps](first-apps.md#update-your-apps).

## Bring what's already installed

Programs you installed with apt, pip, pipx, uv, npm, cargo or Homebrew aren't in your file yet. `nami adopt` installs each with nami and lists it there:

```sh
nami adopt
```

See [Bring in programs installed outside nami](changes.md#bring-in-programs-installed-outside-nami).

## Bring your Nix setup

nami installs from nixpkgs and the same binary cache as Nix, so the packages are the same. You describe them in nami's language instead of Nix's.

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

When a program's package says where its settings file is, its module's options become that file, in its own format, in `home/` next to your user.nami ([Keep a program's settings](program-settings.md#from-home-manager)). `lib.getExe pkgs.gopls` becomes the program's name, `gopls`, never a store path that changes with each update. A dotfiles repo with no Nix in it, or a GNU Stow folder, comes in as its files: `nami import ~/dotfiles` copies them into `home/` and links them.

Import merges into the file and applies nothing, so run `nami apply` next. What has no nami equivalent, like overlays or the bootloader, is listed at the end of the file. If you're leaving home-manager, remove it and switch first, so its links in your home go away.

| Nix | nami |
|---|---|
| `configuration.nix`, home-manager | `system.nami`, your user.nami |
| a flake's dev shell, `flake.lock` | `project.nami`, `nami.lock` |
| `nixos-rebuild switch`, `home-manager switch` | `nami apply` |
| `nix develop`, direnv's `use flake` | `nami shell`, `nami hook` |
| generations, `--rollback` | `nami history`, `nami undo` |
| `overrideAttrs`, `stdenv.mkDerivation` | `extends`, a [package file](packages.md) |
| `environment.etc`, `home.file`, `dconf.settings` | `files`, `home/`, `settings` |

nami and an installed Nix share one `/nix/store`. Set `NAMI_NIX=off` to make nami ignore Nix.

## Uninstall nami

Uninstalling removes nami itself: the nami app, every app and tool you installed with nami, and nami's store. To remove one app instead, run `nami remove <name>`, or click **Remove** on its page in the nami app.

### In the nami app

- **On Linux:** open nami, click **Apps**, then **Installed**. At the bottom, under **nami**, click **Uninstall nami…**.
- **On a Mac:** choose **nami > Uninstall nami…** in the menu bar. It's also at the bottom of **Apps › Installed**.

The app tells you what it removes and what stays. Click **Uninstall nami**, then enter your password. When it's done, click **Quit**.

On a Mac, dragging nami from Applications to the Trash removes only the app. nami and the apps you installed with it stay.

### In a terminal

```sh
sudo nami self-uninstall
```

It tells you what it removes and what stays, then asks you to type `uninstall`. Anything else cancels. To skip the question in a script, add `--yes`.

If the `nami` command doesn't work any more, use the web uninstaller. It finds nami's uninstaller on your computer and asks the same way:

```sh
curl -fsSL https://namios.dev/uninstall | sh
```

In a script, run it with `sh -s -- --yes`.

Installed nami with Homebrew? `brew uninstall --cask nami` runs the same uninstaller, without the question.

### What stays

- Your nami files: your user.nami and `~/.config/nami`, and on Linux the system's files in `/etc/nami`. Install nami again and they set your computer up the same way.
- Your home folder and everything in it.
- Anything in `/nix/store` that isn't nami's, like the packages of a Nix you installed yourself.

The services and `/etc` files that `nami apply` set up go, and files they replaced come back. If you installed the `.deb` or `.rpm`, `sudo nami self-uninstall` removes the package for you.

On a Mac, nami's folder for `/nix` and its line in /etc/synthetic.conf (or the Nix Store volume) go too, unless Nix uses them. The `/nix` link goes the next time your Mac restarts.
