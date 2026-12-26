---
title: "Dotfiles and program settings"
description: "Dotfiles in a home/ folder: symlinks, automatic adoption, merging, sealed secrets and imports."
---

## The home/ folder

`home/`, next to your nami file, contains dotfiles in each program's own format. `nami apply` symlinks each file to the same path in your home:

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

The files are not listed in the nami file. The next apply links a file added to `home/` and removes the link of a deleted one. The link and the file in `home/` are the same file, so an edit to either is ready to commit.

## Adopt existing files

`nami home adopt` copies files or folders into `home/` and replaces the originals with links:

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

From a folder, it skips caches, history, logs, sockets, large files and non-text files. It lists each one.

- `--dry-run` lists the files to adopt without changing anything.
- The original is kept as `<file>.nami-backup`.
- `nami undo` removes the links and restores the originals.

## List adoptable files

Without arguments, `nami home adopt` lists candidates: dotfiles such as `~/.gitconfig` and `~/.zshrc`, plus the settings files of installed programs.

```text
Worth keeping in your setup:
  ~/.config/helix/config.toml  helix's settings
  ~/.gitconfig  a dotfile
  ~/.zshrc  a dotfile · has a secret (GITHUB_TOKEN, line 12): git only gets it sealed
  ~/.config/starship.toml  a dotfile

Keep one: nami home adopt <file> · Keep them all: nami home adopt --all
```

`nami home adopt --all` adopts every file after a confirmation. In the [nami app](nami-app.md), **Your Setup** lists them under **Found in your home**, with **Keep** for each and **Keep All**.

## Automatic adoption

When a program known to nami writes its settings file, the next apply or daily update moves the file into `home/` and links it:

```text
kept zed-editor's ~/.config/zed/settings.json in ~/.config/nami/home/.config/zed/settings.json: it's linked from there now
```

A program's settings file is linked while the program is in `user.nami` or `system.nami`, or is installed outside nami (such as git from your distribution). The apply that removes the program also removes the link. The file remains in `home/` and is linked again when the program returns. `nami apply` prints each file it skips:

```text
~/.config/nami/user.nami: leaving out ~/.config/zed/settings.json while zed-editor isn't installed
```

`nami status` lists them too. `nami home list` prints every file, including those whose program is not installed.

To disable automatic adoption:

```nami file="~/.config/nami/user.nami"
user ada {
	keep-settings false
}
```

## Files that programs overwrite

Most programs save through the link, which writes to the file in `home/`.

Some replace the link with a new file. `nami apply`, `nami status` and the daily update copy that file's changes into `home/` and restore the link. If the `home/` file also changed, the two are merged by setting. On a conflict, the `home/` file wins. The program's version is kept as `<file>.nami-backup`.

```sh
nami home diff
```

```text
~/.config/zed/settings.json
  the app saved it as a file of its own: nami apply takes it into ~/.config/nami/home/.config/zed/settings.json and links it again
  ~ vim_mode: false -> true
```

`nami home keep` merges the changes immediately. `nami home undo <file>` restores the link and keeps the program's version as `<file>.nami-backup`.

JSON (with comments), TOML, YAML, INI, gitconfig, `.env` and KDL files are merged by setting. Any other file, such as a `.vimrc` or an `init.lua`, is copied whole.

### KDL files

In a KDL file, such as niri's or zellij's `config.kdl`, each node is a setting. Its arguments and properties are its value, and the nodes inside its `{ }` are separate settings. Nodes are matched:

- By name: `layout`, `gaps`, niri's bind `Mod+T`, zellij's mode `normal`.
- By name and first argument, if the name repeats: `spawn-at-startup "waybar"`, `output "eDP-1"`, zellij's `bind "Ctrl g"`.
- As a whole, if neither is unique, such as niri's `window-rule` blocks. Their contents are not merged. If both versions changed the same node, the file gets both.

The result keeps the comments and layout of the `home/` file.

## Secrets in settings files

Settings files can contain tokens and passwords: `~/.config/gh/hosts.yml`, `~/.npmrc`, an `export GITHUB_TOKEN=...` in `~/.zshrc`. The file in your home has them in plain text. Git receives them sealed.

Before a `home/` file enters git, nami encrypts each secret in it for the recipients in the repo's `.nami-recipients` ([Secrets](secrets.md)) and writes it as `nami-sealed:...`. Your other computers decrypt it on checkout.

```yaml file="what git has of home/.config/gh/hosts.yml"
github.com:
    oauth_token: nami-sealed:YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSBq...
    user: ada
```

A value is detected as a secret if:

- its setting has a name such as `password`, `token`, `api_key` or `client_secret`
- it matches a known token format (`ghp_...`, `sk-...`, `xoxb-...`, `AKIA...`, `npm_...`), is a private key, or is a password in a URL (`https://ada:...@host`)
- it is long and appears random

In a config repo, nami configures git to seal secrets when a file is staged and to check each commit. `nami sync` seals them before sending. A non-text file that appears to contain a secret is not sent. When nami adopts a file with a secret, it prints the secret's location.

A computer that cannot decrypt a secret keeps its own version of the file unchanged.

## Config repos

In a [config repo](config-repos.md#dotfiles), `shared/home/` applies to every computer and `<computer>/<login>/home/` to one. If both contain a file, the computer's own is linked. `nami home adopt` writes to `shared/home/`, or with `--this-computer` to the computer's `home/`.

An `etc/` folder next to `system.nami` mirrors `/etc`: `sudo nami apply` writes `etc/ssh/sshd_config.d/10-mine.conf` to `/etc/ssh/sshd_config.d/10-mine.conf`.

## Import a dotfiles repo

`nami import` copies an existing dotfiles repo or GNU Stow folder into `home/`:

```sh
nami import ~/dotfiles --dry-run
nami import ~/dotfiles
```

| Layout | Structure |
|---|---|
| GNU Stow | One folder per program, each laid out as a home: `zsh/.zshrc`, `nvim/.config/nvim/init.lua`. |
| Home | `.zshrc` and `.config/` at the top level. |
| Without dots (rcm) | `zshrc` is `~/.zshrc` and `config/nvim` is `~/.config/nvim`. |

README, LICENSE, install scripts and git's own files are skipped. nami's links replace Stow's links into the repo.

## Import Home Manager settings

`nami import` writes the settings of a Home Manager module to `home/` as the program's own file, and adds the program to `packages`:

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

Supported: Zed's settings and keymap, Helix's config and languages, Go's env and telemetry, Git's config and ignores, Claude Code's settings, memory, rules, agents and commands, and AeroSpace's settings. `--dry-run` lists the files to write. Existing files in `home/` are not changed.

## Link with source

`source` links a file from the repo to a path in your home. Use it when the file's name differs from its destination, or to link one file to two paths. A `source` line takes precedence over `home/` for its path. A `{program.<command>}` in the file is not expanded: nami expands it only in text and settings it writes itself.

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

## Migrate from files/ and settings

nami 0.26.3 stored a program's file in `files/` and linked it with a `source` line. This is still supported. `nami home move` moves each file into `home/` and removes its line:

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

nami 0.25 generated a program's file from a `settings` block under its package. This is still supported. `nami home adopt ~/.config/zed/settings.json` copies the generated file into `home/` and removes `settings`.

## Declare a program's settings files

`settings-files` in a package file declares the files the program reads. nami uses it to associate a file with its program, adopt the file when the program writes it and link it while the program is installed.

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

| Key | Definition |
|---|---|
| `path` | A path in the home (`~/...`) or in `/etc` (`/etc/...`), or `linux` and `mac` with a path each. A `*` in the filename makes one file per name, as for Claude Code's rules. |
| `format` | `json`, `toml`, `yaml`, `ini`, `gitconfig`, `env` (`NAME=value` lines, as `go env -w` writes them) or `lines` (verbatim text). |
| `import` | Maps Home Manager options to files, optionally under a key path (`at`). `each true` converts a list's items to keys set to true (Zed's extensions). Options that cannot be imported are listed with the reason under `not-converted`, at the end of the file that import writes. |

nami's package files are in [examples/packages](https://github.com/shiolabs/nami/tree/main/examples/packages). To add a program, open a pull request with its folder.
