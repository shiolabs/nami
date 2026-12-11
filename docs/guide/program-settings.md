---
title: "Keep a program's settings"
description: "Keep each program's own settings file, in its own format, in your config repo, linked into your home: Zed, Helix, Go, Git, Claude Code, AeroSpace and any other."
---

## Keep a program's settings file

A program's settings stay in its own file, in its own format. Keep that file in your config repo, next to your user.nami.yaml, and nami links it into your home.

```sh
nami home adopt ~/.config/zed/settings.json
```

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
-   - zed-editor
+   - zed-editor:
+       ~/.config/zed/settings.json:
+         source: ./files/zed/settings.json
```

The file moves to `files/zed/settings.json`, and `~/.config/zed/settings.json` links to it. Edit it in Zed or in the repo: it's one file, ready to commit. On another computer, `nami apply` links it there too.

## Where adopt puts a file

A file goes in `files/`, next to your nami file, by its path in your home without the `.config/` it starts with, or else without its leading dot:

| In your home | In your repo |
|---|---|
| `~/.config/zed/settings.json` | `files/zed/settings.json` |
| `~/.claude/CLAUDE.md` | `files/claude/CLAUDE.md` |
| `~/.gitconfig` | `files/gitconfig` |
| `~/Library/Application Support/go/env` | `files/go/env` |

A name another file already has gets a number: `files/zed/settings-2.json`. A folder moves whole.

The file goes under its package when your file lists it and nami knows the program reads it. Any other file goes under `files:`.

- `--dry-run` shows what would move and what your nami file would say.
- `nami undo` takes the change back: the link goes, and your own file is back where it was.
- Your own file is kept as `<file>.nami-backup` until then.
- Your nami file must be in a folder of your home you can write in, like `~/.config/nami`. adopt says so when it isn't.

## Apps that save their own settings

Zed, Claude Code and many other apps save to their settings file themselves. Through the link, what they save lands in your repo's file.

Some apps save by writing a new file in place of the link. `nami apply`, `nami status` and the daily update take that file's changes into your repo's file and link it again. When you changed the repo's file too, the two are merged setting by setting, and your repo's file wins where both changed the same setting. The app's version is then kept as `<file>.nami-backup`.

```sh
nami home diff
```

```text
~/.config/zed/settings.json
  the app saved it as a file of its own: nami apply takes it into ~/.config/nami/files/zed/settings.json and links it again
  ~ vim_mode: false -> true
```

`nami home keep` takes it in at once. `nami home undo <file>` links it again and keeps the app's version aside.

## From Home Manager

`nami import` writes the settings of a Home Manager module as the program's own file, in `files/`, and links it under the package:

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
+   - go:
+       ~/.config/go/env:
+         source: ./files/go/env
+   - zed-editor:
+       ~/.config/zed/settings.json:
+         source: ./files/zed/settings.json
```

It does this for Zed's settings and keymap, Helix's config and languages, Go's env and telemetry, Git's config and ignores, Claude Code's settings, memory, rules, agents and commands, and AeroSpace's settings. `--dry-run` lists the files it would write.

## Say where a program's settings are

A package file says which files its program reads, with `settings-files:`. adopt and import use it to put a file under its package.

```yaml file="packages/zed-editor/package.nami.yaml"
extends: zed-editor
settings-files:
  settings:
    path: ~/.config/zed/settings.json
    format: json
import:
  home-manager: programs.zed-editor
  options:
    userSettings: settings
    extensions: { to: settings, at: auto_install_extensions, each: true }
```

- `path:` is in a person's home (`~/...`) or the computer's `/etc` (`/etc/...`), or `linux:` and `mac:` with a path each. A `*` in the file's name makes one file per name, like Claude Code's rules.
- `format:` is `json`, `toml`, `yaml`, `ini`, `gitconfig`, `env` (`NAME=value` lines, as `go env -w` writes them) or `lines` (the text as it is).
- `import:` says which Home Manager option goes in which file, optionally under a key path (`at:`). `each: true` makes a list's items keys set to true, as Home Manager does with Zed's extensions. What import can't bring is listed at the end of the file it writes, with the reason given in `not-converted:`.

nami's own package files are in [examples/packages](https://github.com/shiolabs/nami/tree/main/examples/packages). To add a program, add its folder there with a pull request.

## Settings under a package

nami 0.25 took a program's settings as YAML under its package (`- zed-editor:` with `settings:` under it) and wrote the file from them. Files written that way keep working. To move one to its own file, adopt it: `nami home adopt ~/.config/zed/settings.json` copies the file nami wrote into your repo and takes `settings:` out from under the package.
