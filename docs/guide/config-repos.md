---
title: "Config repos and sets"
description: "One git repository for the nami files of several computers, with shared sets, pinned remote sets and validation."
---

A config repo is a git repository with the nami files of several computers: a folder per computer, a folder inside it per person, and `shared/` for common configuration.

```txt
nami-config/
├── .nami-recipients     # who can open the secrets
├── packages/            # your own package folders
├── shared/
│   ├── system.nami  # what every computer has
│   ├── user.nami   # you, on every computer
│   └── home/            # your dotfiles, on every computer
└── laptop/              # named after the computer's hostname
    ├── system.nami
    ├── etc/             # this computer's own files in /etc
    ├── nami.lock
    └── ada/
        ├── user.nami  # named after the login
        └── home/        # your dotfiles on this computer alone
```

`system.nami` and `user.nami` are both optional. On a distribution where nami does not manage the computer, `laptop/ada/user.nami` alone is a valid repo.

## Create a repo


Create the repo in `~/.config/nami` (run `git init` there), then move your `user.nami` into this computer's folder and link it:

```sh
cd ~/.config/nami
mkdir -p $(hostname)/$USER
mv user.nami $(hostname)/$USER/
ln -s $(hostname)/$USER/user.nami user.nami
```

For a `~/user.nami` from an earlier nami, run `mv ~/user.nami ~/.config/nami/$(hostname)/$USER/` instead.

nami excludes this computer's own files from git in `.git/info/exclude`: the secrets key `age.key`, and the link to your file (`/user.nami*`). Back up `age.key`.

Dotfiles go in `home/` next to `user.nami` (`$(hostname)/$USER/home`), or in `shared/home/` for every computer.

## Share what your computers have in common

A file includes another by listing its path in `packages`. On a conflict, the including file wins:

```nami file="laptop/system.nami"
from aur import google-chrome

system laptop {
	packages {
		../shared/system.nami  // what every computer has
		google-chrome  // and this one's own
	}
	users {
		ada {
			admin true
		}
	}
}
```

```nami file="laptop/ada/user.nami"
from nixpkgs import obs-studio

user ada {
	packages {
		../../shared/user.nami
		obs-studio
	}
}
```

An included file is a set. A set that is not a `system.nami` or `user.nami` can have any name, and starts with `setup work {`. Sets nest up to eight levels. Each file includes at most one set, so precedence is unambiguous. Paths are relative to the file that contains them.

## Dotfiles

Each nami file's `home/` folder mirrors your home, and every file in it is linked ([Dotfiles and program settings](program-settings.md)). A set includes its `home/`: `shared/home/` applies to every computer, `laptop/ada/home/` to the laptop. If both contain a file, the laptop's is linked.

```sh
nami home adopt ~/.gitconfig                  # into shared/home/
nami home adopt --this-computer ~/.config/kitty/kitty.conf   # into laptop/ada/home/
```

A computer's `etc/` folder, next to its `system.nami`, mirrors `/etc`.

Secrets in these files are sealed when git stages them and decrypted on checkout ([Secrets in settings files](program-settings.md#secrets-in-settings-files)). This is configured in each computer's `.git/` and is not committed.

## Merged output

`nami show --flat` prints a file merged with everything it includes, with the origin of each line:

```sh
nami show --flat laptop/system.nami
```

Lists are joined, and blocks are merged by key. A single value such as `timezone` comes from the nearest file that sets it.

## Remote sets

A set can be included from any git repository:

```nami file="system.nami"
from nixpkgs import htop

system laptop {
	packages {
		github:alice/os/system.nami  // a layer, pinned to a commit
		htop
	}
}
```

A git address has the form `repo[/path][@ref][#name]`, such as `github:alice/os/gaming.nami@v2` or `git+https://codeberg.org/bob/os.git#gaming.nami`. Private repositories work over SSH or HTTPS, with git's own authentication.

A set can change anything on the computer. Read it before you use it. On first use, nami pins it to its current commit in `nami.lock`. Commit the lock file with the nami file.

## Update pinned commits

`nami layers` lists the remote sets of a file with their pinned commits:

```sh
nami layers
```

```text
github:alice/os/system.nami  1a2b3c4d5e6f  https://github.com/alice/os.git
```

`nami layers --update` updates each pin to the newest commit:

```sh
nami layers --update
```

```json file="laptop/nami.lock" diff
  "layers": {
    "github:alice/os": {
      "url": "https://github.com/alice/os.git",
-     "rev": "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d"
+     "rev": "7c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f809"
    }
  }
```

`nami apply --upgrade` updates them too, together with all packages. No other command moves a pin. A pinned set works offline.


## Set up a computer from the repo

On a computer with nami, this clones the repo into `~/.config/nami` and applies it:

```sh
nami apply github:ada/nami-config
nami apply github:ada/nami-config/laptop@main    # a computer's folder, on a branch
```

Without a folder in the address, nami selects the one named after the computer's hostname. For an administrator, its `system.nami` becomes the computer's file. `<login>/user.nami` is linked as `~/.config/nami/user.nami` and applied. An existing `user.nami` is kept, and nami prints a message. To install nami and apply a repo in one step, see [Install nami](install.md).

## Commit and push

nami then uses the files in the checkout, and `nami install` and `nami config` edit them there. Commit and push:

```sh
cd ~/.config/nami
git add -A && git commit -m "laptop: add htop" && git push
```

On the other computers, `nami apply github:ada/nami-config` pulls and applies the changes.

## Validate the repo

`nami check` validates every computer's and person's file in the repo, and the files they include:

```sh
nami check ~/.config/nami
```

The exit code is `4` if there is an error, for use in CI. Passwords and tokens can be stored in the files, sealed as `secret "..."` ([Secrets](secrets.md)).
