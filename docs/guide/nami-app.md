---
title: "The nami app"
description: "Use nami without a terminal: find apps, keep your setup, run projects and go back to an earlier change, all in one window."
---

The nami app reads and edits the same files as the `nami` command, keeping your comments, so you can switch between the window, the terminal and your editor at any time. Each section below names the command the app runs.

![The nami app on Apps, at Get Apps](https://namios.dev/screens/app/discover.webp)

## Open the app

On your distribution, open **nami** from the app menu, or start it from a terminal:

```sh
nami-gui                    # the app
nami-gui --page installed   # straight to a page: get-apps, installed, setup, projects, history, sync
```

On a Mac, open **nami** from Applications, Launchpad or Spotlight. It has Apps, Your Setup, Projects and History, and Get Apps has Mac apps from Homebrew's casks ([Install on a Mac](install.md#install-on-a-mac)).

The installer adds the app when the computer has a desktop. [Install nami](install.md#install-nami) says how to leave it out, remove it or add it later.

There's no Apply button: what you change takes effect at once. A change for everyone on the computer asks for an administrator's password; your own changes don't.

## Find and install an app

**Apps** has two parts at its top: **Get Apps** finds new apps, and **Installed** lists the ones you have. Search **Get Apps** for apps and command-line tools, with apps from Flathub and the AUR below. **Get** installs an app at once (`nami install`).

On an app's page, choose **Just Me** or **Everyone**, and pick an older release under **Version** if you need one. **In Your File** shows the lines the install writes:

```nami file="~/.config/nami/user.nami"
from nixpkgs import gimp

user ada {
	packages {
		gimp 2.10  // the same as nami install gimp@2.10
	}
}
```

When the same app comes from more than one source (nixpkgs, Flathub, Homebrew, the AUR), an installed app's page has **Source**, with the one you have ticked. Pick another, then **Switch**: the file that lists it then imports the app from there (`from nixpkgs import firefox` becomes `from flathub import org.mozilla.firefox as firefox`), as one change you can undo in History.

At the bottom of the page, **Package** is the app's name with its source (`cask:visual-studio-code`), with its **Version** and **Source**. Each has a copy button, and so does the `nami install` command under **In Your File**.

## Update your apps

In **Apps**, **Installed** lists everything you have, with the updates waiting at the top.

![Installed, with the apps you have and the updates waiting](https://namios.dev/screens/app/installed.webp)

Apps from the package folders your user.nami lists (`from . import dev`), and from the folders those list, are there too, each with the file it's in: `in dev/go/package.nami`. Removing one takes its line out of that file.

**Update All** runs `nami upgrade`, and on Linux `nami self-update` too. On a Mac, apps from Homebrew's casks are among the updates, except apps that update themselves. **Check for Updates** runs `nami update --refresh`.

## See how much space nami uses

On **Installed**, **Storage** shows how full the disk is and what nami takes: your apps, apps for everyone, projects' tools, older changes kept for undo, and downloads nothing uses any more (`nami storage`). **Largest Apps** lists what removing each app frees; click one to open its page, where **Remove** is.

**Clean Up…** says what it frees, then removes your older changes past what `cleanup` keeps (`nami gc --now --user`), then the computer's and the downloads nothing uses (`nami gc --now`). You can't undo back to the changes it removes. On a Mac it asks for an administrator's password.

## Keep your settings files

**Your Setup** is your user.nami apart from its apps: each settings file as fields, or **As Text**, and **Shell** for your `environment` and `aliases`. A settings file from one of your package folders says which file it's in, and **Save** changes that file. **Show user.nami** opens the file itself, and **Show in Finder** (**Show in Files** on Linux) shows it in its folder, `~/.config/nami`.

![Your Setup, with your settings files and the apps they're for](https://namios.dev/screens/app/setup.webp)

To change a file's text, click into it, edit, then click **Save** (Ctrl+S, ⌘S on a Mac). **Revert** (or Esc) puts back the text from the last save. JSON, TOML, YAML, INI and git config files are checked first: a mistake is shown at its line, and nothing is saved.

- A file written in your user.nami is changed there and applied, as one change that `nami undo` takes back.
- A file in `home/` is saved at once. `nami undo` doesn't change files in `home/`, so **Undo Save** puts back the text from before.
- A file sealed as a secret in your user.nami is shown but not changed here: run `nami secret edit` on your user.nami instead.

Under **Found in your home** are the settings files worth keeping: **Keep** adopts one, such as `.bashrc` (`nami home adopt`), and **Keep All** adopts them all. A file with a secret in it says so. When an app changes a file nami keeps, choose **Keep** or **Undo** ([user.nami](user-nami.md)).

## Work on a project

**Projects** lists your folders with a `project.nami`, with their tools, services and tasks ([Projects](projects.md)).

![Projects, with a project's tools, tasks and services](https://namios.dev/screens/app/projects.webp)

**Open in Terminal** runs `nami shell`, and **Open in** your editor (VS Code, Zed and others) opens the folder with the project's tools on its `PATH`. **Start**, **Stop** and **Logs** run `nami up -d`, `nami down` and `nami logs`. **New Project…** starts one from C, Go, Node.js, Python, Rust or an empty folder: give it a name, and it's made in the folder under **In Folder** (`nami new <folder> --from <starter>`).

## Go back to an earlier change

**History** lists every change, newest first ([Changes and undo](changes.md)).

![History, with each change to go back to](https://namios.dev/screens/app/history.webp)

Click a change to see what's different. **Go Back to Here** runs `nami undo <change>`.

## Keep your setup on all your computers

On **Sync**, **Keep This Setup on All Your Computers** puts your user.nami in a private git repository, and **Sync Folders** keeps folders the same with Syncthing ([Sync](sync.md)).


## Report a problem

**Report a Problem** sends what you describe with `nami report`. **Show Report Contents** shows exactly what goes along; values marked `secret` are always left out ([Troubleshooting](troubleshooting.md#tell-us)).

## Uninstall nami

Click **Apps**, then **Installed**, then **Uninstall nami…** at the bottom. On a Mac, it's also in the menu bar: **nami > Uninstall nami…**. The app tells you what it removes, every app you installed with nami included, and what stays, then asks for your password ([Uninstall nami](install.md#uninstall-nami)). On namiOS, nami is the system itself, so there's nothing to uninstall.
