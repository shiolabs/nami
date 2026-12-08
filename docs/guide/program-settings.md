---
title: "Settings for your programs"
description: "Give a program's settings under its package, and nami writes its config file: Zed, Helix, Go, Git, Claude Code, AeroSpace, and any package that says where its settings go."
---

## Give a program its settings

Some packages know where their program keeps its settings. For those, write the settings under the package in your user.nami.yaml, and nami writes the program's config file for you.

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - zed-editor:
      settings:
        vim_mode: true
        auto_install_extensions: { golangci-lint: true }
  - go:
      env:
        GOPATH: ~/Developer/.go
      telemetry: off
```

```sh
nami apply
```

nami writes `~/.config/zed/settings.json`, `~/.config/go/env` and Go's telemetry setting. The files are part of each change, like your other files: `nami undo` brings back the earlier ones, and a file that was already there is kept as `<file>.nami-backup`.

`nami check` knows each package's settings, so a misspelt name or a value of the wrong kind shows up before you apply:

```text
user.nami.yaml:3: packages: zed-editor: settings: vim_mode: "yes" is true or false, not text
```

## Programs that have settings

| Package | Under it | The file |
|---|---|---|
| `zed-editor` | `settings:`, `keymap:` | `~/.config/zed/settings.json`, `keymap.json` |
| `helix` | `settings:`, `languages:` | `~/.config/helix/config.toml`, `languages.toml` |
| `go` | `env:`, `telemetry:` (on, off or local) | Go's `env` and telemetry files |
| `git` | `config:`, `ignore:` | `~/.config/git/config`, `~/.config/git/ignore` |
| `claude-code` | `settings:`, `memory:`, `rules:`, `agents:`, `commands:` | `~/.claude/settings.json`, `CLAUDE.md`, one file per rule, agent or command |
| `aerospace` | `settings:` | `~/.config/aerospace/aerospace.toml` |

The settings are written in the file's own format: JSON, TOML, INI and so on. You write them as YAML, the way the program's docs name them.

Some programs save to their settings file themselves, like Zed and Claude Code. Those files stay writable: what you change in the app is kept, and the settings in your nami file go over it.

For Go, `~/` in `env:` becomes your home's full path, since the go command reads the file as it is. On a Mac, Go's files are in `~/Library/Application Support/go`.

## One file per name

`rules:`, `agents:` and `commands:` for Claude Code are one file each. Give each its text, or a file from your config repo:

```yaml file="~/.config/nami/user.nami.yaml"
packages:
  - claude-code:
      rules:
        go: |
          ---
          paths: ["**/*.go", "**/go.mod"]
          ---
          - Use `gofumpt` for formatting.
        review: { source: ./claude/review.md }
```

## Say where a program's settings go

Any package file can say which config files its program reads, with `settings-files:`. Each has a name, which is what a person writes under the package, and its file:

```yaml file="packages/zed-editor/package.nami.yaml"
extends: zed-editor
settings-files:
  settings:
    path: ~/.config/zed/settings.json
    format: json
    mutable: true                 # Zed saves to it too
    defaults:
      telemetry: { metrics: false }
    keys:
      vim_mode: true/false
```

- `path:` is in a person's home (`~/...`) or the computer's `/etc` (`/etc/...`), the same for every computer, or `linux:` and `mac:` with a path each. A `*` in the file's name makes one file per name, like Claude Code's rules.
- `format:` is `json`, `toml`, `yaml`, `ini`, `gitconfig`, `env` (`NAME=value` lines, as `go env -w` writes them) or `lines` (the text as it is, or a list of lines).
- `defaults:` are written first, and a person's settings go over them: maps key by key, anything else replaced.
- `at:` puts a person's settings inside the file, under a key path such as `editor.settings`.
- `type:` is the kind of the whole value, and `keys:` the kind of single keys, by dotted path: `text`, `number`, `true/false`, `list`, `map`, or a list of the values it takes. `nami check` uses them.

A setting's file shows in the package's effects, before it's installed:

```text
Effects
  writes ~/.config/zed/settings.json (json) from the settings you give under the package
```

A file in `/etc` is the computer's, so its settings go under the package in system.nami.yaml. A file in a home goes in a person's user.nami.yaml.

nami's own package files with settings are in [examples/packages](https://github.com/shiolabs/nami/tree/main/examples/packages): `zed-editor`, `helix`, `go`, `git`, `claude-code` and `aerospace`. A package folder of yours with the same name, in your `packages/` folder, is used before nami's. To add a program, add its folder there with a pull request.

## From Home Manager

A package file can also say how `nami import` reads its Home Manager module, so the options of `programs.<name>` become the program's settings:

```yaml file="packages/zed-editor/package.nami.yaml"
import:
  home-manager: programs.zed-editor
  options:
    userSettings: settings
    extensions: { to: settings, at: auto_install_extensions, each: true }
  not-converted:
    userKeymaps: "a reason, said in the file nami import writes"
```

Each option goes to a setting, optionally under a key path (`at:`). `each: true` makes a list's items keys set to true, as Home Manager does with Zed's extensions. An option under another (`telemetry.mode`) is written with a dot. What the import can't bring is listed at the end of the file it writes, with the reason given in `not-converted:`, or "no nami equivalent".
