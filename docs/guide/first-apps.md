# Install and update packages

## Install a package

`nami install` installs a package from nixpkgs, which has over 140,000 packages, most of them prebuilt. Packages are installed beside the distribution's own and include their own libraries, so they do not conflict with apt's or dnf's.

```sh
nami install firefox
```

```text
Downloaded 297 packages · 1.5 GB
✓ Installed firefox 160.0 · in your user.nami · 2.3 GB more on disk · opens from the launcher
  Undo with nami undo
```

`~/.config/nami/user.nami`

```diff
+ from nixpkgs import firefox
+
  user ada {
+   packages {
+     firefox
+   }
  }
```

The app appears in the app menu immediately. Applying the same file on another computer installs the same apps. On the command line, `nixpkgs:firefox` is equivalent to `firefox`.

## Search

`nami search` works offline, from the local catalog. `✓` marks installed packages. The last column is the source.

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

Results contain only apps. Tools and libraries are shown if no app matches, or with `--all`. If a newer catalog is published, nami downloads it first.

`nami info` prints a package's description, its install state and its number of versions.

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

## Install and remove packages

```sh
nami install vlc gimp ripgrep
nami remove vlc
```

`~/.config/nami/user.nami`

```diff
  from nixpkgs import {
    firefox
-   vlc
    gimp
    ripgrep
  }

  user ada {
    packages {
      firefox
-     vlc
      gimp
      ripgrep
    }
  }
```

Removing a package also removes its settings from the file. If an install fails, the file is restored. In the [nami app](nami-app.md), the same functions are in **Apps**.

## Install for all users

An administrator can install a package for all users, without `sudo`. The package is listed in `/etc/nami/system.nami`. `nami undo --system` reverts the install.

```sh
nami install --system vlc
```

Packages that configure the computer, such as docker or tailscale, are always installed there. See [system.nami](system-nami.md).

## Version constraints

A name without a version selects the newest version. A version after the name constrains it.

`~/.config/nami/user.nami`

```hcl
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

Older versions come from earlier nixpkgs releases and are also prebuilt. `nami versions` lists them, newest first, with the dates each was current.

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

`nami versions python3` groups by minor version (3.13, 3.12), and `--all` lists every release. `nami search firefox@150` reports whether version 150 exists and how to install it. Versions match by component: `3.10` does not match 3.1.

## Python packages

`with` lists Python packages for the interpreter.

`~/.config/nami/user.nami`

```hcl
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

`python3 -c 'import numpy'` works, `pip list` lists the packages, and their commands, such as `django-admin`, are on `PATH`. The packages come from the catalog's set for that Python version (`python313Packages`), so they match the interpreter. To find a name, run `nami search <word> --all`: `python313Packages.numpy` is written as `numpy`. `with` works in `user.nami`, `system.nami` and `project.nami`.

## Edit and apply

`user.nami` can also be edited in any editor:

```sh
nami apply --dry-run   # show what would change
nami apply
```

Each apply creates a generation (`change` in nami's output) that you can undo. See [Generations and rollback](changes.md).

## Upgrade packages

nami does not upgrade your packages automatically.

```sh
nami update --refresh       # get the newest catalog
nami upgrade --dry-run      # see what would get newer
nami upgrade
```

Upgrades stay within version constraints, and `nami undo` reverts one. `nami upgrade --system` upgrades the packages for all users. The daily update does this automatically. To update nami itself, see [Update nami](install.md#update-nami).

## Flathub apps

A Flathub app is installed by its ID.

```sh
nami search --flathub calculator
nami install flathub:org.gnome.Calculator
```

Flathub apps require the distribution's `flatpak` package and are always installed for your account only. `nami upgrade` updates them.

## Bundles

A bundle is an app published as one file, made with [nami bundle](ship-your-app.md). Install it from its repository or from a downloaded file.

```sh
nami install bundle:github:ada/myapp
nami install ./myapp-x86_64
```

`~/.config/nami/user.nami`

```diff
  from nixpkgs import firefox

  user ada {
    packages {
      firefox
+     bundle:github:ada/myapp {
+       key "3F2A 9C01 5B7E 22D4 8A10 C3F9 0E6B 7D21"
+     }
    }
  }
```

`key` is the developer's signing key, recorded at the first install. On another computer, `nami apply` installs the app only if it is signed with that key. A bundle updates itself and is installed for your account only.

## Unfree packages

Unfree software, such as Steam, Spotify and VS Code, is allowed unless the file contains `unfree false`.

`~/.config/nami/user.nami`

```hcl
user ada {
  unfree false  // refuse apps that aren't free software
}
```

The public binary cache does not contain unfree packages, so nami builds them locally, which takes a few minutes the first time. The build can be [shared](share-builds.md) with your other computers.

## Missing packages

If nixpkgs renamed or removed a package, `nami apply` prints a warning, leaves it out and applies the rest.

```text
/home/ada/.config/nami/user.nami:3: warning: oldtool isn't in the catalog, so it's left out (did you mean `newtool`?)
```

For software that nixpkgs does not have, see [the AUR](aur.md), [language registries and Swift packages](language-tools.md), [conda-forge](conda.md), [GitHub, GitLab and Forgejo releases](releases.md) or [your own package](packages.md). For a `.deb` or another download, see [Apps from other distributions](other-distributions.md).

## Graphics drivers

The first install of an app that uses the graphics card also configures drivers, fonts and locales. If an app opens no window or reports an OpenGL error, run `nami doctor`. See [Troubleshooting](troubleshooting.md).
