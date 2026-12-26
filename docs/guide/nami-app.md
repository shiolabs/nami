---
title: "The nami app"
description: "The graphical interface to nami: packages, settings files, projects, history and sync."
---

The nami app edits the same files as the `nami` command and preserves their comments. The app, the command line and an editor can be used interchangeably. Each section names the command the app runs.

![The nami app on Apps, at Get Apps](https://namios.dev/screens/app/discover.webp)

## Open the app

On Linux, open **nami** from the app menu, or run:

```sh
nami-gui                    # the app
nami-gui --page installed   # straight to a page: get-apps, installed, setup, projects, history, sync
```

On macOS, open **nami** from Applications, Launchpad or Spotlight. It has Apps, Your Setup, Projects and History, and Get Apps includes Homebrew casks ([Install on a Mac](install.md#install-on-a-mac)).

The installer adds the app if the computer has a desktop. [Install nami](install.md#install-nami) covers excluding, removing and adding it.

Changes apply immediately: there is no Apply button. A change for all users asks for an administrator's password. Changes to your own setup do not.

## Install an app

**Apps** has two parts: **Get Apps** searches for apps and command-line tools, with results from Flathub and the AUR below, and **Installed** lists installed ones. **Get** installs an app (`nami install`).

An app's page has these controls:

| Control | Function |
|---|---|
| **Just Me**, **Everyone** | The scope of the install. |
| **Version** | Selects an older release. |
| **In Your File** | Shows the lines the install writes, and the `nami install` command. |
| **Source** | For an installed app that several sources have (nixpkgs, Flathub, Homebrew, the AUR). The current source is ticked. Select another, then **Switch**. |
| **Package** | At the bottom of the page: the app's name with its source (`cask:visual-studio-code`), its **Version** and its **Source**. |

The package fields and the `nami install` command have copy buttons.

```nami file="~/.config/nami/user.nami"
from nixpkgs import gimp

user ada {
	packages {
		gimp 2.10  // the same as nami install gimp@2.10
	}
}
```

**Switch** rewrites the import in the file that lists the app: `from nixpkgs import firefox` becomes `from flathub import org.mozilla.firefox as firefox`. This is one generation (`change` in nami's output), which can be undone in History.

## Updates

In **Apps**, **Installed** lists every installed app, with available updates at the top.

![Installed, with installed apps and available updates](https://namios.dev/screens/app/installed.webp)

It includes apps from the package folders that `user.nami` lists (`from . import dev`), directly or through other folders, each with its file: `in dev/go/package.nami`. Removing one deletes its line from that file.

**Update All** runs `nami upgrade`, and on Linux also `nami self-update`. On macOS, updates include apps from Homebrew casks, except those that update themselves. **Check for Updates** runs `nami update --refresh`.

## Storage

On **Installed**, **Storage** shows disk usage and nami's share of it: your apps, apps for all users, project tools, older generations and unused downloads (`nami storage`). **Largest Apps** lists the space that removing each app frees. Click an app to open its page, which has **Remove**.

**Clean Up…** shows the space it frees, then deletes your generations beyond what `cleanup` keeps (`nami gc --now --user`), then the system's and the unused downloads (`nami gc --now`). Deleted generations cannot be restored. On macOS, it asks for an administrator's password.

## Settings files

**Your Setup** shows the parts of `user.nami` other than apps: each settings file as fields or **As Text**, and **Shell** for `environment` and `aliases`. A settings file from a package folder shows the file it is defined in, and **Save** edits that file. **Show user.nami** opens the file. **Show in Finder** (**Show in Files** on Linux) opens its folder, `~/.config/nami`.

![Your Setup, with settings files and their apps](https://namios.dev/screens/app/setup.webp)

To edit a file's text, click into it, edit, then click **Save** (Ctrl+S, ⌘S on macOS). **Revert** (or Esc) restores the last saved text. JSON, TOML, YAML, INI and git config files are validated first. If there is an error, it is shown at its line and nothing is saved.

| File | Save | Undo |
|---|---|---|
| Inline in `user.nami` | Edits `user.nami` and applies it, as one generation. | `nami undo` |
| In `home/` | Writes the file immediately. | **Undo Save** restores the previous text. `nami undo` does not change files in `home/`. |
| Sealed as a secret in `user.nami` | Read-only. Run `nami secret edit` on `user.nami`. | |

**Found in your home** lists adoptable settings files, such as `.bashrc`, and marks those that contain a secret. **Keep** adopts one (`nami home adopt`), and **Keep All** adopts all. When an app changes a managed file, choose **Keep** or **Undo** ([user.nami](user-nami.md#mutable-files)).

## Projects

**Projects** lists folders with a `project.nami`, with their tools, services and tasks ([Projects](projects.md)).

![Projects, with a project's tools, tasks and services](https://namios.dev/screens/app/projects.webp)

| Control | Function |
|---|---|
| **Open in Terminal** | Runs `nami shell`. |
| **Open in** | Opens the folder in your editor (VS Code, Zed and others) with the project's tools on `PATH`. |
| **Start**, **Stop**, **Logs** | Run `nami up -d`, `nami down` and `nami logs`. |
| **New Project…** | Creates a named project for C, Go, Node.js, Python or Rust, or an empty one, in the folder under **In Folder** (`nami new <folder> --from <starter>`). |

## History

**History** lists every generation, newest first ([Generations and rollback](changes.md)).

![History, with the list of generations](https://namios.dev/screens/app/history.webp)

Click a generation to see its differences. **Go Back to Here** runs `nami undo <change>`.

## Sync

On **Sync**, **Keep This Setup on All Your Computers** stores your `user.nami` in a private git repository, and **Sync Folders** synchronizes folders with Syncthing ([Sync](sync.md)).


## Report a problem

**Report a Problem** sends your description with `nami report`. **Show Report Contents** shows the exact contents of the report. Values marked `secret` are always excluded ([Troubleshooting](troubleshooting.md#report-a-problem)).

## Uninstall nami

Click **Apps**, then **Installed**, then **Uninstall nami…** at the bottom. On macOS, it is also in the menu bar: **nami > Uninstall nami…**. The app lists what it removes, including every app installed with nami, and what remains, then asks for your password ([Uninstall nami](install.md#uninstall-nami)). On namiOS, nami is part of the system and cannot be uninstalled.
