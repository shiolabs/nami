# Sync

## Turn on sync

`nami sync` synchronizes your `user.nami`, and the settings files in the `home/` folder next to it, between computers through a private git repository.

```sh
nami sync on                         # a private nami-setup repository on your GitHub
nami sync on github:ada/my-setup     # or a repository you choose
```

Run it on each computer. The first sync on a second computer merges both setups and sends the result back:

`~/.config/nami/user.nami`

```diff
- from nixpkgs import htop
+ from nixpkgs import {
+   htop
+   firefox
+   gimp
+ }

  user ada {
    packages {
      htop
+     firefox
+     gimp
    }
  }
```

It works between namiOS and nami on any distribution. In the [nami app](nami-app.md), choose **Sync**, then **Keep This Setup on All Your Computers**.

Without a repository argument, `nami sync on` signs in to GitHub with the `gh` tool, which prints a code to enter at github.com/login/device. Other repositories use git's own authentication. No password is written to a file.

## Schedule and conflicts

A sync runs every 15 minutes, at login, and when your file changes.

```sh
nami sync now       # sync right away
nami sync status    # your computers, the last sync, and what came in
```

Changes are merged by key and by app: apps added on two computers are both kept. If two computers change the same value, the newer change wins. Displays, graphics card, backup drive and sound are per computer and are not synchronized.

`on` blocks are merged like the other settings, also those for other computers ([Conditions](language.md#conditions)).

## Save the system configuration

```sh
nami sync on --system
```

With `--system`, the repository also has a copy of this computer's system configuration, in `computers/`:

- `/etc/nami`: `system.nami`, `nami.lock` and the folder `packages/`
- your whole `user.nami`, including displays, graphics card, backup drive and sound

Each sync updates the copy. nami never applies it to another computer. A file with a secret that isn't sealed is not copied, and `nami sync now` names it. Run `nami sync on` without `--system` to stop updating the copy.

To use it, for example after a new installation, write it to a folder:

```sh
nami sync status                       # which computers have a saved configuration
nami sync system laptop                # writes it to ./laptop
sudo cp -r laptop/system/. /etc/nami/
nami apply --system
```

The disk layout is not part of `/etc/nami`. The installer creates it.

## Settings files

Files in `home/` next to `user.nami` ([Dotfiles and program settings](program-settings.md)) are synchronized and linked on each computer.

If two computers change the same file, nami merges JSON, TOML, YAML, INI, gitconfig, `.env` and KDL files by setting ([KDL node matching](program-settings.md#kdl-files)). On a conflict, the newer change wins. For any other file, such as a `.vimrc`, the newer version replaces the older. The losing version is kept as `<file>.nami-backup`, and `nami sync now` reports it:

```text
  both computers changed ~/.config/zed/settings.json: theme: kept this one's, the newer; the other version is in ~/.config/zed/settings.json.nami-backup
```

Secrets in settings files, such as a token in `~/.config/gh/hosts.yml`, are sealed before sending and decrypted on your other computers. A computer that cannot decrypt them keeps its own file unchanged. To give it access, copy your key (`~/.config/nami/age.key`) to it, or see [Secrets](secrets.md).

## Undo a sync

`nami sync status` numbers each sync and lists its changes to `user.nami` and to the files in `home/`.

```sh
nami sync undo 3    # take back what sync 3 changed, on all your computers
nami sync off       # stop syncing this computer
```

`nami sync undo` restores each file in `home/` to its state before that sync:

| Change made by the sync | Result of the undo |
|---|---|
| Modified a file | The previous text is restored. |
| Added a file | The file and its link are removed. |
| Removed a file | The file is restored and linked. |

A file modified after that sync is merged by setting. On a conflict, the later modification wins. If nami cannot merge the file, it is unchanged and `nami sync undo` names it. The next sync sends the undo to your other computers.

After `nami sync off`, this computer keeps its apps and settings. The other computers continue to sync.

## Sync folders

The `sync` package uses Syncthing to transfer files directly between your computers, encrypted, without a cloud service or an account. It is included in nami, works on namiOS and any other distribution, and needs no administrator. In a [config repo](config-repos.md), a `packages/sync` folder takes precedence over nami's.

`~/.config/nami/user.nami`

```hcl
from nami import sync

user ada {
  packages {
    sync
  }
  files {
    ~/.config/nami-sync.conf {
      folders {
        Sync "~/Sync"  // the same name on each computer is the same folder
        Photos "~/Pictures"
      }
      computers {  // your other computers, by Syncthing ID
        desktop "MFZWI3D-BONSGYC-YLTMRWG-C43ENR5-QXGZDMM-FZWI3DP-BONSGYY-LTMRWAD"
      }
    }
  }
}
```

Apply the file, or run `nami install sync`. Syncthing then runs as a systemd user service, started immediately and at each login. `nami-sync` configures the listed folders and computers, and runs again when the file changes. In the nami app, **Set Up Sync** on the Sync page performs these steps.

## Pair computers

Each computer has an ID. List the ID of each other computer in the file.

```sh
nami-sync id
```

```text
P56IOI7-MZJNU2Y-IQGDREY-DM2MGTI-MGL3BXN-PQ6W5BM-TBBZ4TJ-XZWICQ2
```

Pairing is mutual: the laptop lists the desktop, and the desktop lists the laptop. Every folder syncs to every listed computer. An Android phone with Syncthing-Fork can also be paired.

Removing a folder from the file stops its sync and keeps its files. `nami-sync status` prints each folder's state. Syncthing's own page is at http://127.0.0.1:8384.
