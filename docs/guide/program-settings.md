---
title: "Keep a program's settings"
description: "Keep your dotfiles in a home/ folder next to your nami file: linked into your home, merged setting by setting, synced, with their secrets sealed."
---

## Manage your dotfiles

Your settings files stay whole, in each program's own format. Keep them in a `home/` folder next to your nami file. When you apply, nami symlinks each one to the same path in your home:

```txt
~/.config/nami/
├── user.nami
└── home/
    ├── .gitconfig                     # linked at ~/.gitconfig
    ├── .zshrc                         # linked at ~/.zshrc
    └── .config/
        ├── fish/config.fish           # linked at ~/.config/fish/config.fish
        └── zed/settings.json          # linked at ~/.config/zed/settings.json
```

Your nami file doesn't list them. Put a file in `home/`, and the next apply links it. Take one out, and the next apply removes its link. Edit a file in the program or in `home/`: it's one file, ready to commit.

## Keep files you already have

`nami home adopt` copies files, or whole folders, into `home/` and links them back:

```sh
nami home adopt ~/.gitconfig ~/.config/fish ~/.config/zed
```

```text
keeping ~/.gitconfig in ~/.config/nami/home/.gitconfig
keeping ~/.config/fish/config.fish in ~/.config/nami/home/.config/fish/config.fish
keeping ~/.config/fish/functions/ll.fish in ~/.config/nami/home/.config/fish/functions/ll.fish
keeping ~/.config/zed/settings.json in ~/.config/nami/home/.config/zed/settings.json (zed-editor's)
left out ~/.config/fish/fish_history: an app's state (cache, history, logs)
✓ 4 files in your setup now, linked from ~/.config/nami/home
```

From a folder, caches, history, logs, sockets, large files and files that aren't text are left out, and named.

- `--dry-run` lists what would be kept, and changes nothing.
- Your own file is kept as `<file>.nami-backup`.
- `nami undo` takes it back: the links go, and your own files return.

## Find what's worth keeping

Without files, `nami home adopt` lists the files on this computer worth keeping: dotfiles like `~/.gitconfig` and `~/.zshrc`, and the settings files of programs you have.

```text
Worth keeping in your setup:
  ~/.config/helix/config.toml  helix's settings
  ~/.gitconfig  a dotfile
  ~/.zshrc  a dotfile · has a secret (GITHUB_TOKEN, line 12): git only gets it sealed
  ~/.config/starship.toml  a dotfile

Keep one: nami home adopt <file> · Keep them all: nami home adopt --all
```

`nami home adopt --all` keeps every one, once you say yes. In the [nami app](nami-app.md), **Your Setup** lists them under **Found in your home**, each with **Keep**, and **Keep All**.

## Settings a program writes, kept by themselves

When a program nami knows writes its settings file, the next apply, or the daily update, moves the file into `home/` and links it back:

```text
kept zed-editor's ~/.config/zed/settings.json in ~/.config/nami/home/.config/zed/settings.json: it's linked from there now
```

A program's settings file is linked while the program is in your setup or the computer's, or installed outside nami (git from your distribution). Take the program out of your setup, and the apply that removes it takes the file's link away too. The file stays in `home/`, linked again once the program is back. Apply names each file it leaves out:

```text
~/.config/nami/user.nami: leaving out ~/.config/zed/settings.json while zed-editor isn't installed
```

`nami status` lists them too, and `nami home list` shows each file with the ones waiting for their program.

To keep them yourself instead:

```nami file="~/.config/nami/user.nami"
user ada {
	keep-settings false
}
```

## Apps that save their own settings

Most apps save to their settings file through the link, so what they save lands in your `home/` file.

Some apps save by writing a new file in place of the link. `nami apply`, `nami status` and the daily update take that file's changes into your `home/` file and link it again. When you changed the `home/` file too, the two are merged setting by setting, and your `home/` file wins where both changed the same setting. The app's version is kept as `<file>.nami-backup`.

```sh
nami home diff
```

```text
~/.config/zed/settings.json
  the app saved it as a file of its own: nami apply takes it into ~/.config/nami/home/.config/zed/settings.json and links it again
  ~ vim_mode: false -> true
```

`nami home keep` takes it in now. `nami home undo <file>` links it again and keeps the app's version as `<file>.nami-backup`.

nami merges JSON (with comments), TOML, YAML, INI, gitconfig, `.env` and KDL files setting by setting. Any other file, like a `.vimrc` or an `init.lua`, is taken whole.

### KDL files

In a KDL file, such as niri's or zellij's `config.kdl`, each node is a setting: its arguments and properties are its value, and the nodes inside its `{ }` are settings of their own. nami matches the nodes of the two versions:

- By name: `layout`, `gaps`, niri's bind `Mod+T`, zellij's mode `normal`.
- By name and first argument, where a name repeats: `spawn-at-startup "waybar"`, `output "eDP-1"`, zellij's `bind "Ctrl g"`.
- Whole, where neither tells them apart, like niri's `window-rule` blocks. Nothing inside such a node is merged. When both versions changed the same one, the file gets both.

The result is your `home/` file, with its comments and layout, and the app's changes written in.

## Secrets in your settings files

Settings files hold tokens and passwords: `~/.config/gh/hosts.yml`, `~/.npmrc`, an `export GITHUB_TOKEN=...` in `~/.zshrc`. The file in your home keeps them, so your programs work. Git only gets them sealed.

Before a `home/` file goes into git, nami seals each secret in it for the people in your repo's `.nami-recipients` ([Secrets](secrets.md)) and writes it as `nami-sealed:...`. On your other computers, it's opened again.

```yaml file="what git has of home/.config/gh/hosts.yml"
github.com:
    oauth_token: nami-sealed:YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSBq...
    user: ada
```

nami finds a secret three ways:

- a setting whose name says so: `password`, `token`, `api_key`, `client_secret` and the like
- a value in a known token's shape (`ghp_...`, `sk-...`, `xoxb-...`, `AKIA...`, `npm_...`), a private key, or a password in an address (`https://ada:...@host`)
- a long value that looks random

In a config repo, nami sets up git to seal them as a file goes in, and to check each commit. `nami sync` seals them before it sends anything. A file that isn't text and looks like it holds a secret isn't sent. When nami keeps a file with a secret in it, it says where the secret is.

A computer that can't open a secret keeps its own file unchanged.

## Files of a config repo

In a [config repo](config-repos.md#share-your-dotfiles), `shared/home/` is on every computer, and `<computer>/<login>/home/` on this computer alone. When both have a file, this computer's is linked. `nami home adopt` puts a file in `shared/home/`, or with `--this-computer`, in this computer's `home/`.

An `etc/` folder next to `system.nami` mirrors `/etc`: `etc/ssh/sshd_config.d/10-mine.conf` is written to `/etc/ssh/sshd_config.d/10-mine.conf` by `sudo nami apply`.

## Bring in a dotfiles repo

`nami import` takes an existing dotfiles repo, or a GNU Stow folder, into `home/`:

```sh
nami import ~/dotfiles --dry-run
nami import ~/dotfiles
```

- A Stow folder has a folder per program, each laid out as a home: `zsh/.zshrc`, `nvim/.config/nvim/init.lua`.
- A repo laid out as a home has `.zshrc` and `.config/` at its top.
- In a repo without the dots, `zshrc` is `~/.zshrc` and `config/nvim` is `~/.config/nvim`, as rcm reads it.

README, LICENSE, install scripts and git's own files stay out. Stow's links into the repo are replaced by nami's.

## Bring in Home Manager's settings

`nami import` writes the settings of a Home Manager module as the program's own file in `home/`, and lists the program:

```nami file="~/.config/nami/user.nami" diff
+ from nixpkgs import go
+
  user ada {
+ 	packages {
+ 		go
+ 	}
  }
```

```txt
home/.config/go/env
```

It does this for Zed's settings and keymap, Helix's config and languages, Go's env and telemetry, Git's config and ignores, Claude Code's settings, memory, rules, agents and commands, and AeroSpace's settings. `--dry-run` lists the files it would write. A file already in `home/` isn't changed.

## Link a file of another name, or to two places

`source` links a file of your repo to a place in your home, for a file whose name differs from its place, or one file in two places. A `source` line wins over `home/` for its path. A `{program.<command>}` in such a file stays in it unchanged: nami fills it in only in the text and settings it writes itself.

```nami file="~/.config/nami/user.nami"
from nixpkgs import neovim

user ada {
	packages {
		neovim {
			~/.config/nvim/init.lua {
				source "./home/.config/nvim/init.lua"
			}
			~/.vim/vimrc {
				source "./shared/vimrc"
			}
		}
	}
}
```

## Move files/ and source lines into home/

nami 0.26.3 kept a program's file in `files/` and linked it with a `source` line. Those keep working. `nami home move` moves each one into `home/` and takes its line out:

```sh
nami home move --dry-run
nami home move
```

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import zed-editor

  user ada {
  	packages {
- 		zed-editor {
- 			~/.config/zed/settings.json {
- 				source "./files/zed/settings.json"
- 			}
- 		}
+ 		zed-editor
  	}
  }
```

nami 0.25 took a program's settings in your nami file, under `settings` beneath its package, and wrote the file from them. Those keep working too. `nami home adopt ~/.config/zed/settings.json` copies the file nami wrote into `home/` and takes `settings` out.

## Say where a program's settings are

A package file names the files its program reads with `settings-files`. That's how nami knows whose file it is, keeps it when the program writes it, and links it while the program is installed.

```nami file="packages/zed-editor/package.nami"
from nixpkgs import zed-editor

package zed-editor {
	extends zed-editor
	settings-files {
		settings {
			path "~/.config/zed/settings.json"
			format "json"
		}
	}
	import {
		home-manager "programs.zed-editor"
		options {
			userSettings "settings"
			extensions {
				to "settings"
				at "auto_install_extensions"
				each true
			}
		}
	}
}
```

- `path` is in a person's home (`~/...`) or in `/etc` (`/etc/...`), or `linux` and `mac` with a path each. A `*` in the file's name makes one file per name, like Claude Code's rules.
- `format` is `json`, `toml`, `yaml`, `ini`, `gitconfig`, `env` (`NAME=value` lines, as `go env -w` writes them) or `lines` (the text word for word).
- `import` maps Home Manager's options to files, optionally under a key path (`at`). `each true` turns a list's items into keys set to true (Zed's extensions). What import can't bring is listed at the end of the file it writes, under `not-converted`, with the reason.

nami's own package files are in [examples/packages](https://github.com/shiolabs/nami/tree/main/examples/packages). To add a program, add its folder there with a pull request.
