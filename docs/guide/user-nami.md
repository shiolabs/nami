---
title: "user.nami.yaml"
description: "Keep your apps, dotfiles, environment, shell and desktop settings in one file, your user.nami.yaml."
---

## Write your file

Your user.nami.yaml, in `~/.config/nami/user.nami.yaml`, is yours: what you install, how your programs are set up, and your shell. It works the same on any distribution and on namiOS.

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - ripgrep
  - git:
      ~/.gitconfig:                  # git's settings, under git
        user:
          name: Ada
          email: ada@example.org
env:
  EDITOR: nvim
aliases:
  ll: ls -la
```

```sh
nami apply
```

Each apply is a [change](changes.md) you can undo.

nami files use a small, strict part of YAML, with each key and each list item on a line of its own. When you stray from it, nami names the line and shows how to write it.

If you set `XDG_CONFIG_HOME`, your file is in `$XDG_CONFIG_HOME/nami/user.nami.yaml` instead. A `~/user.nami.yaml` you already have keeps working: nami uses it and moves nothing. `nami config path` prints which file nami uses.

## Group packages by source

A package from another source has its prefix: `cask:ghostty`, `npm:prettier`. Write the prefix once with a list under it to group them:

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - cask:
      - visual-studio-code
      - ghostty
  - nixpkgs:
      - ripgrep
      - nodejs: 22                   # a version
      - fish:
          login-shell: true          # its setup
```

That's `- cask:visual-studio-code`, `- cask:ghostty`, `- nixpkgs:ripgrep` and so on. Every prefix groups: nixpkgs, cask, formula, appstore, flathub, aur, github, pypi, npm, crates, go, gem, dotnet, hackage and luarocks.

Only a list makes a group. `- go: 1.22` is the package go at 1.22, and `- go:` with settings under it is go's setup. `- go:` with a list under it is the go: registry's tools.

`nami install cask:iina` adds iina to your `- cask:` group. `nami remove` takes a package out of its group, and an empty group goes with it.

## Which file to use

nami reads three files with the same keys. The file decides whose setup it is.

| File | Where it lives | Who changes it | What it's for |
|---|---|---|---|
| `user.nami.yaml` | `~/.config/nami/user.nami.yaml` | you | your apps, dotfiles, shell and desktop settings |
| `system.nami.yaml` | `/etc/nami/system.nami.yaml` | admins | apps for everyone, services, `/etc` files ([more](system-nami.md)) |
| `project.nami.yaml` | a project's folder | anyone with the code | a project's tools, tasks and services ([more](projects.md)) |

`nami apply` applies your user.nami.yaml, and `nami undo` takes back your last change, admin or not. `sudo nami apply` and `sudo nami undo` are for system.nami.yaml. `nami apply <file>` applies just that file.

## Keep your dotfiles

Your settings files go in a `home/` folder next to your nami file. Each one is linked at the same path in your home: `home/.gitconfig` at `~/.gitconfig`, `home/.config/zed/settings.json` at `~/.config/zed/settings.json`. Your nami file doesn't list them.

```sh
nami home adopt ~/.gitconfig ~/.config/fish     # files and folders you have
nami home adopt                                 # what's worth keeping here
```

When a program nami knows writes its settings file, nami keeps that file in `home/` by itself (`keep-settings: false` turns that off). [Keep a program's settings](program-settings.md) has the rest: apps that save over the link, secrets, config repos, Stow, and `source:` for a file of another name.

## Write a dotfile in your nami file

A short file can be written right in your nami file instead. Put a program's settings under its package, so they go when the package goes. Nested YAML is written in the file's own format.

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - vim:
      ~/.vimrc: |                    # text, written exactly
        set number
  - alacritty:
      ~/.config/alacritty/alacritty.toml:   # settings, written as TOML
        font:
          size: 12
files:
  ~/notes/todo.md: |                 # a file that belongs to no program
    - water the plants
```

nami writes JSON, TOML, YAML, INI, gitconfig and `.env` files from settings. Anything else, like a vimrc or a shell script, is text. Every path starts with `~/`.

### Name a program's full path

For a setting that needs a program's full path, write `{program.<command>}`. nami puts in the command's path in your profile, `~/.local/state/nami/profile/bin/<command>`, which stays the same from one change to the next:

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - gopls
files:
  ~/.config/zed/settings.json:
    lsp:
      gopls:
        binary:
          path: "{program.gopls}"
```

It works in the text and settings nami writes. In system.nami.yaml it's the computer's profile, `/nix/var/nami/profiles/default/bin/<command>`. Files in `home/` and `source:` files are linked or copied byte for byte, so nami doesn't change them. A plain name (`path: gopls`) works wherever the program looks in PATH.

## Let an app change its settings file

A dotfile written from your nami file is a read-only link. For a file an app saves to itself, like VS Code's, mark it `mutable`.

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - vscode:
      ~/.config/Code/User/settings.json:
        mutable: true
        content:
          editor.fontSize: 14
```

When both you and the app change it, nami merges them setting by setting, and your file wins where both changed the same one. `nami home diff` shows what apps changed, and `nami home keep` writes it into your file:

```sh
nami home keep
```

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
    - vscode:
        ~/.config/Code/User/settings.json:
          mutable: true
          content:
-           editor.fontSize: 14
+           editor.fontSize: 16
+           workbench.colorTheme: Solarized Light
```

`nami home undo` puts your version back instead.

## Set your environment and aliases

`env:` reaches bash, zsh, fish and your desktop session. `aliases:` work in all three shells.

```yaml file="~/.config/nami/user.nami.yaml"
env:
  EDITOR: nvim
  PATH: $HOME/.local/bin:$PATH       # refers to the variable before
aliases:
  ll: ls -la
  gs: git status
```

A new terminal has them at once. Apps you start from the menu get them after you log in again. For a token, use a [secret](secrets.md).

## Add lines to your shell's startup

`shell:` holds lines run at the end of each interactive shell's startup, like prompts and plugins.

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - starship
  - zsh-autosuggestions
shell:
  zsh: |
    source "$(nami_share zsh-autosuggestions/zsh-autosuggestions.zsh)"
    eval "$(starship init zsh)"
  bash: |
    eval "$(starship init bash)"
```

`nami_share` finds a package's `share/` files, so a plugin's path survives updates. Package folders you list can bring shell lines too: theirs run first, then yours. Applying adds one marked line at the end of `~/.bashrc` and `~/.zshrc`, and leaves your own lines alone:

```sh file="~/.zshrc" diff
  …
+ [ -r "$HOME/.config/nami/shell.zsh" ] && . "$HOME/.config/nami/shell.zsh"  # added by nami (home.shell)
```

## Choose the shell your terminals open

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - zsh:                   # or fish
      login-shell: true
```

Terminals open zsh without `chsh` or root. Your login shell stays bash, so if zsh is ever missing, you can still get in.

## Set desktop settings

GNOME and GTK apps keep their settings in GSettings. List them by schema under `settings:`.

```yaml file="~/.config/nami/user.nami.yaml"
settings:
  org.gnome.desktop.interface:
    color-scheme: prefer-dark
    clock-format: 24h
packages:
  - gnome-text-editor:
      org.gnome.TextEditor:          # an app's settings, under the app
        show-line-numbers: true
```

nami sets them again on every apply, so take a value out of the file to keep your own. To find a setting, run `dconf watch /` and flip the switch in the app. Over ssh, settings wait for your desktop session.

KDE, niri and sway keep their settings in files: keep those in [home/](program-settings.md).

## Run a service for yourself

A service in user.nami.yaml runs as you, in your session (`systemctl --user`).

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - syncthing
services:
  - syncthing.service    # the package's own unit
```

It starts when you apply and each time you log in. To keep it running when you're logged out, run `loginctl enable-linger` once. A service of your own, a schedule, and what's different on a Mac are in [system.nami.yaml](system-nami.md#run-a-service).

## Change your file from the command line

These commands keep your file's comments and layout.

```sh
nami install ripgrep              # add it and apply
nami config add packages tree     # add it, apply nothing
nami config set env.EDITOR nvim   # change one value, apply nothing
```

```text
✓ env.EDITOR is nvim in user.nami.yaml · nami apply to use it
```

`nami config remove packages tree` and `nami config unset env.EDITOR` take them out again, and `nami config get packages` prints what's there. A key with dots in it goes in brackets: `nami config set 'files["~/.gitconfig"].user.name' Ada`. With `sudo`, the same commands change system.nami.yaml. Your first `nami install` writes your user.nami.yaml, with the apps you already had.

## Check your file

`nami check` finds mistakes without changing anything, and `nami apply` runs it first.

```sh
nami check ~/.config/nami/user.nami.yaml
```

```text
/home/ada/.config/nami/user.nami.yaml:3: error: fiefox isn't in the catalog (did you mean `firefox`?)
```

It exits with 1 on an error, so CI can run it. Set up [your editor](editor.md) to see mistakes as you type.

## See the whole file

Your file can list other files, called sets. `nami show --flat` prints it merged, with where each value came from.

```sh
nami show --flat ~/.config/nami/user.nami.yaml
```

```text
packages:
  - htop  # work.nami.yaml
  - ripgrep  # user.nami.yaml
```

How files build on each other is in [Config repos and sets](config-repos.md).
