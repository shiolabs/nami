---
title: "user.nami"
description: "Keep your apps, dotfiles, environment, shell and desktop settings in one file, your user.nami."
---

## Write your file

Your user.nami, in `~/.config/nami/user.nami`, is yours: what you install, how your programs are set up, and your shell. It works the same on any distribution and on namiOS.

```nami file="~/.config/nami/user.nami"
from nixpkgs import {
	ripgrep
	git
}
from aur import google-chrome

user ada {
	packages {
		google-chrome
		ripgrep
		git {
			~/.gitconfig {  // git's settings, under git
				user {
					name "Ada"
					email "ada@example.org"
				}
			}
		}
	}
	environment {
		EDITOR "nvim"
	}
	aliases {
		ll "ls -la"
	}
}
```

```sh
nami apply
```

Each apply is a [change](changes.md) you can undo.

A nami file has one thing to a line: a name, with a value or a `{ }` block after it. Text goes in `"..."` or between backticks, and `//` starts a comment. When a line is wrong, nami names it and shows how to write it.

If you set `XDG_CONFIG_HOME`, your file is in `$XDG_CONFIG_HOME/nami/user.nami` instead. A `~/user.nami` you already have keeps working: nami uses it and moves nothing. `nami config path` prints which file nami uses.

## Import packages from any source

Each package is imported from where it comes from, by its name there. Several names go in `{ }`, and `as` gives one another name in your file:

```nami file="~/.config/nami/user.nami"
from cask import {
	visual-studio-code
	ghostty
}
from nixpkgs import {
	ripgrep
	nodejs
	fish
}
from flathub import org.gimp.GIMP as gimp

user ada {
	packages {
		visual-studio-code
		ghostty
		ripgrep
		nodejs 22  // a version
		fish {
			login-shell true  // its setup
		}
		gimp
	}
}
```

The sources are nixpkgs, nami (for what only nami has, such as `namios` and `printing`), cask, formula, appstore, flathub, aur, pypi, npm, crates, go, gem, dotnet, hackage and luarocks. A package of your own is imported from its folder (`from ./packages import hello`), and one in a GitHub repository from there (`from github.com/ada/nami-packages import syncthing`).

On the command line, the source goes in front of the name: `nami install cask:iina` writes the import and lists iina. `nami remove iina` takes both out.

## Which file to use

nami reads three files with the same keys. The file decides whose setup it is.

| File | Where it lives | Who changes it | What it's for |
|---|---|---|---|
| `user.nami` | `~/.config/nami/user.nami` | you | your apps, dotfiles, shell and desktop settings |
| `system.nami` | `/etc/nami/system.nami` | admins | apps for everyone, services, `/etc` files ([more](system-nami.md)) |
| `project.nami` | a project's folder | anyone with the code | a project's tools, tasks and services ([more](projects.md)) |

`nami apply` applies your user.nami, and `nami undo` takes back your last change, admin or not. `sudo nami apply` and `sudo nami undo` are for system.nami. `nami apply <file>` applies just that file.

## Keep your dotfiles

Your settings files go in a `home/` folder next to your nami file. Each one is linked at the same path in your home: `home/.gitconfig` at `~/.gitconfig`, `home/.config/zed/settings.json` at `~/.config/zed/settings.json`. Your nami file doesn't list them.

```sh
nami home adopt ~/.gitconfig ~/.config/fish     # files and folders you have
nami home adopt                                 # what's worth keeping here
```

When a program nami knows writes its settings file, nami keeps that file in `home/` by itself (`keep-settings false` turns that off). [Keep a program's settings](program-settings.md) has the rest: apps that save over the link, secrets, config repos, Stow, and `source` for a file of another name.

## Write a dotfile in your nami file

A short file can be written right in your nami file instead. Put a program's settings under its package, so they go when the package goes. Nested settings are written in the file's own format.

```nami file="~/.config/nami/user.nami"
from nixpkgs import {
	vim
	alacritty
}

user ada {
	packages {
		vim {
			~/.vimrc `
				set number
				`
		}
		alacritty {
			~/.config/alacritty/alacritty.toml {  // settings, written as TOML
				font {
					size 12
				}
			}
		}
	}
	files {
		~/notes/todo.md `
			- water the plants
			`
	}
}
```

nami writes JSON, TOML, YAML, INI, gitconfig and `.env` files from settings. Anything else, like a vimrc or a shell script, is text. Every path starts with `~/`.

### Name a program's full path

For a setting that needs a program's full path, write `{program.<command>}`. nami puts in the command's path in your profile, `~/.local/state/nami/profile/bin/<command>`, which stays the same from one change to the next:

```nami file="~/.config/nami/user.nami"
from nixpkgs import gopls

user ada {
	packages {
		gopls
	}
	files {
		~/.config/zed/settings.json {
			lsp {
				gopls {
					binary {
						path "{program.gopls}"
					}
				}
			}
		}
	}
}
```

It works in the text and settings nami writes. In system.nami it's the computer's profile, `/nix/var/nami/profiles/default/bin/<command>`. Files in `home/` and `source` files are linked or copied byte for byte, so nami doesn't change them. A plain name (`path "gopls"`) works wherever the program looks in PATH.

## Let an app change its settings file

A dotfile written from your nami file is a read-only link. For a file an app saves to itself, like VS Code's, mark it `mutable`.

```nami file="~/.config/nami/user.nami"
from nixpkgs import vscode

user ada {
	packages {
		vscode {
			~/.config/Code/User/settings.json {
				mutable true
				content {
					editor.fontSize 14
				}
			}
		}
	}
}
```

When both you and the app change it, nami merges them setting by setting, and your file wins where both changed the same one. `nami home diff` shows what apps changed, and `nami home keep` writes it into your file:

```sh
nami home keep
```

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import vscode

  user ada {
  	packages {
  		vscode {
  			~/.config/Code/User/settings.json {
  				mutable true
  				content {
- 					editor.fontSize 14
+ 					editor.fontSize 16
+ 					workbench.colorTheme "Solarized Light"
  				}
  			}
  		}
  	}
  }
```

`nami home undo` puts your version back instead.

## Set your environment and aliases

`environment` reaches bash, zsh, fish and your desktop session. `aliases` work in all three shells.

```nami file="~/.config/nami/user.nami"
user ada {
	environment {
		EDITOR "nvim"
		PATH "$HOME/.local/bin:$PATH"  // refers to the variable before
	}
	aliases {
		ll "ls -la"
		gs "git status"
	}
}
```

A new terminal has them at once. Apps you start from the menu get them after you log in again. For a token, use a [secret](secrets.md).

## Add lines to your shell's startup

`shell` holds lines run at the end of each interactive shell's startup, like prompts and plugins.

```nami file="~/.config/nami/user.nami"
from nixpkgs import {
	starship
	zsh-autosuggestions
}

user ada {
	packages {
		starship
		zsh-autosuggestions
	}
	shell {
		zsh `
			source "$(nami_share zsh-autosuggestions/zsh-autosuggestions.zsh)"
			eval "$(starship init zsh)"
			`
		bash `
			eval "$(starship init bash)"
			`
	}
}
```

`nami_share` finds a package's `share/` files, so a plugin's path survives updates. Package folders you list can bring shell lines too: theirs run first, then yours. Applying adds one marked line at the end of `~/.bashrc` and `~/.zshrc`, and leaves your own lines alone:

```sh file="~/.zshrc" diff
  …
+ [ -r "$HOME/.config/nami/shell.zsh" ] && . "$HOME/.config/nami/shell.zsh"  # added by nami (home.shell)
```

## Choose the shell your terminals open

```nami file="~/.config/nami/user.nami"
from nixpkgs import zsh

user ada {
	packages {
		zsh {  // or fish
			login-shell true
		}
	}
}
```

Terminals open zsh without `chsh` or root. Your login shell stays bash, so if zsh is ever missing, you can still get in.

## Set desktop settings

GNOME and GTK apps keep their settings in GSettings. List them by schema under `settings`.

```nami file="~/.config/nami/user.nami"
from nixpkgs import gnome-text-editor

user ada {
	settings {
		org.gnome.desktop.interface {
			color-scheme "prefer-dark"
			clock-format "24h"
		}
	}
	packages {
		gnome-text-editor {
			org.gnome.TextEditor {  // an app's settings, under the app
				show-line-numbers true
			}
		}
	}
}
```

nami sets them again on every apply, so take a value out of the file to keep your own. To find a setting, run `dconf watch /` and flip the switch in the app. Over ssh, settings wait for your desktop session.

KDE, niri and sway keep their settings in files: keep those in [home/](program-settings.md).

## Run a service for yourself

A service in user.nami runs as you, in your session (`systemctl --user`).

```nami file="~/.config/nami/user.nami"
from nixpkgs import syncthing

user ada {
	packages {
		syncthing
	}
	services {
		syncthing.service  // the package's own unit
	}
}
```

It starts when you apply and each time you log in. To keep it running when you're logged out, run `loginctl enable-linger` once. A service of your own, a schedule, and what's different on a Mac are in [system.nami](system-nami.md#run-a-service).

## Change your file from the command line

These commands keep your file's comments and layout.

```sh
nami install ripgrep              # add it and apply
nami config add packages tree     # add it, apply nothing
nami config set env.EDITOR nvim   # change one value, apply nothing
```

```text
✓ env.EDITOR is nvim in user.nami · nami apply to use it
```

`nami config remove packages tree` and `nami config unset env.EDITOR` take them out again, and `nami config get packages` prints what's there. A key with dots in it goes in brackets: `nami config set 'files["~/.gitconfig"].user.name' Ada`. With `sudo`, the same commands change system.nami. Your first `nami install` writes your user.nami, with the apps you already had.

## Check your file

`nami check` finds mistakes without changing anything, and `nami apply` runs it first.

```sh
nami check ~/.config/nami/user.nami
```

```text
/home/ada/.config/nami/user.nami:3: error: fiefox isn't in the catalog (did you mean `firefox`?)
```

It exits with 1 on an error, so CI can run it. See also [Your editor](editor.md).

## See the whole file

Your file can list other files, called sets. `nami show --flat` prints it merged, with where each value came from.

```sh
nami show --flat ~/.config/nami/user.nami
```

```text
packages:
  - htop  # work.nami
  - ripgrep  # user.nami
```

How files build on each other is in [Config repos and sets](config-repos.md).

## Files from before

Older nami files are in YAML: `user.nami.yaml`, or a `user.nami` with YAML in it. They keep working, and nami goes on writing to them in YAML. New files are in nami's language.

To switch, run `nami migrate`. It converts your file, the files it lists by path and the project's in the folder you're in: all of them or none, and only if they still mean the same. The old files stay beside the new ones as `<name>.old`. In a git repository, a file git already has is renamed there without a copy, and the commit is yours to make. For system.nami, run `sudo nami migrate`.
