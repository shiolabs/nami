---
title: "Apps from other distributions"
description: "AppImages in the app menu, and conversion of a .deb to a package on any distribution."
---


## Put an AppImage in the launcher

An AppImage runs without changes.
`nami add-to-launcher` adds it to the app menu with its own name and icon:

```sh
nami add-to-launcher ~/Downloads/Obsidian-1.7.7.AppImage
```

```ini file="~/.local/share/applications/nami-obsidian.desktop"
[Desktop Entry]
Type=Application
Name=Obsidian
Comment=Obsidian
Categories=Office;
Exec=/nami/bin/nami start /home/ada/Downloads/Obsidian-1.7.7.AppImage %U
Icon=/home/ada/.local/share/nami/icons/nami-obsidian.png
Path=/home/ada/Downloads
X-Nami-Program=/home/ada/Downloads/Obsidian-1.7.7.AppImage
```


## Install a .deb

`nami package from-deb` converts a `.deb`, from Ubuntu's archive or a vendor's site, to a package that installs on any distribution.

```sh
nami package from-deb dctrl-tools
nami build ./dctrl-tools
nami install ./dctrl-tools
```

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import firefox
+ from . import dctrl-tools

  user ada {
  	packages {
  		firefox
+ 		dctrl-tools
  	}
  }
```

[Custom packages](packages.md#package-a-deb) describes the generated file and how to fix dependencies nami could not match.

