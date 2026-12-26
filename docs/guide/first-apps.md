---
title: "Your first apps"
description: "Find, install, update and remove apps with nami, next to your distribution's own."
---

## Install an app

nami installs apps from nixpkgs, over 140,000 packages, most of them ready-built. They sit next to apt's or dnf's, and each brings its own libraries, so it never clashes with your distribution's.

```sh
nami install firefox
```

```text
Downloaded 297 packages · 1.5 GB
✓ Installed firefox 160.0 · in your user.nami · 2.3 GB more on disk · opens from the launcher
  Undo with nami undo
```

```nami file="~/.config/nami/user.nami" diff
+ from nixpkgs import firefox
+
  user ada {
+ 	packages {
+ 		firefox
+ 	}
  }
```

Firefox is in your app menu right away. With your file, the same apps come back on another computer. On the command line, `nixpkgs:firefox` is the same as `firefox`.

## Find an app

Search works offline, from the catalog on your computer. A `✓` marks what you have, and the last column says where each result comes from.

```sh
nami search photo
```

```text
  gimp        3.2.8   GNU Image Manipulation Program: High-end image creation and manipulation  nixpkgs
  darktable   5.6.2   Organize and develop images from digital cameras                          nixpkgs
✓ photoflare  1.6.13  Simple but powerful Cross Platform Image Editor                           nixpkgs
  …

nami install gimp · nami info gimp
100 command-line tools and libraries too: nami search --all photo
```

Search shows apps first, and tools and libraries when no app matches or with `--all`. `nami update --refresh` gets the newest catalog.

`nami info` tells you what an app is, whether you have it, and how many versions there are.

```sh
nami info firefox
```

```text
firefox 160.0
Fast, Private & Safe Web Browser
MPL-2.0 · http://www.mozilla.com/en-US/firefox/
Package from nixpkgs · App · opens from the launcher

Not installed · nami install firefox
314 earlier versions, back to 2016 · nami versions firefox
```

```sh
nami search --category games   # office, graphics, audio-video, games, internet, coding, learning, tools
nami info firefox --all        # all of its description, and its screenshots
nami list                      # what you have
```

## Install several, or remove one

```sh
nami install vlc gimp ripgrep
nami remove vlc
```

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import {
  	firefox
- 	vlc
  	gimp
  	ripgrep
  }

  user ada {
  	packages {
  		firefox
- 		vlc
  		gimp
  		ripgrep
  	}
  }
```

Removing an app takes its settings out of your file too. If an install fails, nami puts your file back. The [nami app](nami-app.md) does the same in **Apps**.

## Install for everyone

An admin can install an app for everyone on the computer, without `sudo`. It goes in `/etc/nami/system.nami`, and `sudo nami undo` takes it back.

```sh
nami install --system vlc
```

Packages that set up the computer, like docker or tailscale, always go in that file. See [system.nami](system-nami.md).

## Pin a version

In your file, a name alone means the newest version. Add a version to stay on one.

```nami file="~/.config/nami/user.nami"
from nixpkgs import {
	ripgrep
	firefox
	python3
}

user ada {
	packages {
		ripgrep  // the newest
		firefox 150  // the newest 150.x
		python3 3.12.4  // exactly this
	}
}
```

nami also looks in earlier nixpkgs releases, so old versions are ready-built too. `nami versions` lists them, newest first, with when each was current.

```sh
nami versions firefox
```

```text
firefox 315 versions, back to 2016

  160  160.0    since Nov 12, 2026     current
  159  159.0.1  Oct 28 – Nov 12, 2026  ✓ installed
  158  158.0.1  Oct 13 – Oct 28, 2026
  …

Pick one: nami install firefox@159, or in a nami file: firefox 159
```

`nami versions python3` groups by minor version (3.13, 3.12), and `--all` lists every release. `nami search firefox@150` says whether there's a firefox 150 and how to install it. The version is read as you wrote it, so `3.10` stays 3.10.

## Python with its packages

List the Python packages you want under `with`. You get one Python that has them.

```nami file="~/.config/nami/user.nami"
from nixpkgs import python3

user ada {
	packages {
		python3 {
			version "3.13"  // optional: the newest 3.13
			with {
				numpy
				requests
				django
			}
		}
	}
}
```

`python3 -c 'import numpy'` works, `pip list` lists the packages, and their commands, such as `django-admin`, are on your `PATH`. The packages come from the catalog's set for that Python (`python313Packages`), so they always match the interpreter. Find a package's name with `nami search <word> --all`: `python313Packages.numpy` is `numpy` here. It works the same in system.nami and in a project's project.nami.

## Edit the file, then apply

You can also edit your user.nami yourself, in any editor:

```sh
nami apply --dry-run   # show what would change
nami apply
```

Every apply is a change you can undo. More in [Changes and undo](changes.md).

## Update your apps

nami doesn't update your apps on its own. When you want newer versions:

```sh
nami update --refresh       # get the newest catalog
nami upgrade --dry-run      # see what would get newer
nami upgrade
```

Pinned versions stay within what you picked, and `nami undo` takes an upgrade back. `sudo nami upgrade` updates the apps for everyone; the daily update does that by itself. To update nami itself, see [Update nami](install.md#update-nami).

## Install an app from Flathub

Some developers publish their apps on Flathub. Install one by its ID.

```sh
nami search --flathub calculator
nami install flathub:org.gnome.Calculator
```

Flathub apps need your distribution's `flatpak` package, and they're always installed for you alone. `nami upgrade` updates them too.

## Install an app made with nami bundle

Some developers publish their app as one file made with [nami bundle](ship-your-app.md). Install it from where they publish it, or open a download of it.

```sh
nami install bundle:github:ada/myapp
nami install ./myapp-x86_64
```

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import firefox

  user ada {
  	packages {
  		firefox
+ 		bundle:github:ada/myapp {
+ 			key "3F2A 9C01 5B7E 22D4 8A10 C3F9 0E6B 7D21"
+ 		}
  	}
  }
```

`key` is the key its developer signs it with, written the first time. On another computer, `nami apply` installs the app only if it's signed with that key. The app updates itself. It's installed for you alone.

## Allow or refuse apps that aren't free

Steam, Spotify, VS Code and other apps that aren't free software are allowed unless your file says `unfree false`.

```nami file="~/.config/nami/user.nami"
user ada {
	unfree false  // refuse apps that aren't free software
}
```

These apps aren't in the public binary cache, so nami builds them on your computer, which takes a few minutes the first time. You can [share the build](share-builds.md) with your other computers.

## When an app isn't in the catalog

If nixpkgs renamed or dropped a package, `nami apply` leaves it out, says so, and sets up the rest.

```text
/home/ada/.config/nami/user.nami:3: warning: oldtool isn't in the catalog, so it's left out (did you mean `newtool`?)
```

For an app nixpkgs doesn't have, look in [the AUR](aur.md) or [language registries](language-tools.md), or write [your own package](packages.md). For apps that come only as a `.deb` or a download, see [Apps from other distributions](other-distributions.md).

## When a graphical app shows nothing

The first time you install an app that uses the graphics card, nami also sets up drivers, fonts and languages for it. If an app shows nothing or complains about OpenGL, run `nami doctor`. See [Troubleshooting](troubleshooting.md) for the rest.
