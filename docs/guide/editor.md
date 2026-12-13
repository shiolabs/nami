---
title: "Your editor"
description: "Get key completion, docs on hover and mistakes marked as you type, in any editor with the YAML language server."
---

nami's files end in `.nami.yaml`, so every editor opens them as YAML. Give the YAML language server nami's schemas, and your editor completes keys, shows what each one does and marks what nami would refuse.

## Add a schema to one file

nami publishes a schema for each kind of file. Put it on the file's first line:

```yaml file="system.nami.yaml"
# yaml-language-server: $schema=https://namios.dev/schema/computer.json
packages:
  - htop
```

| File | Schema |
|---|---|
| `system.nami.yaml` | `https://namios.dev/schema/computer.json` |
| `user.nami.yaml` | `https://namios.dev/schema/user.json` |
| `project.nami.yaml` | `https://namios.dev/schema/project.json` |
| `package.nami.yaml` | `https://namios.dev/schema/package.json` |
| `checks.nami.yaml` | `https://namios.dev/schema/checks.json` |
| A project's service file, like `services/postgres.nami.yaml` | `https://namios.dev/schema/service.json` |
| A set, any other `.nami.yaml` a file lists | `https://namios.dev/schema/set.json` |
| `agents.nami.yaml`, [what agents may change](agents.md#what-an-agent-may-change) | `https://namios.dev/schema/agents.json` |

A set can have any name, so it carries its schema on its first line. nami writes that line at the top of each new set it makes. `nami options --schema computer` prints the schema your nami has; the other kinds are `user`, `project`, `package`, `checks`, `service`, `set` and `agents`.

## Set up VS Code

Install Red Hat's YAML extension, then add this to your settings. It matches each kind of file to its schema, wherever the file is:

```json
{
  "yaml.schemas": {
    "https://namios.dev/schema/computer.json": "**/system.nami.yaml",
    "https://namios.dev/schema/user.json": "**/user.nami.yaml",
    "https://namios.dev/schema/project.json": "**/project.nami.yaml",
    "https://namios.dev/schema/package.json": "**/package.nami.yaml",
    "https://namios.dev/schema/checks.json": "**/checks.nami.yaml",
    "https://namios.dev/schema/service.json": "**/services/*.nami.yaml",
    "https://namios.dev/schema/agents.json": "**/agents.nami.yaml"
  }
}
```

If you write [secrets](secrets.md) with the `!secret` tag, also add `"yaml.customTags": ["!secret scalar"]` so the editor accepts it. Secrets written as `{ "!secret": … }` need nothing more.

## Set up Helix or Neovim

Both open `.nami.yaml` files as YAML already. Give their YAML language server the same map of schemas:

- **Helix:** in `languages.toml`, under `[language-server.yaml-language-server.config.yaml.schemas]`.
- **Neovim:** in `yamlls`'s `settings.yaml.schemas`.

## Rename files with the old ending

Older nami files end in `.nami` (`user.nami`, `system.nami`). nami still reads them, and each run says a file can be renamed:

```text
note: rename /home/ada/.config/nami/user.nami to user.nami.yaml so editors can check it (nami migrate renames it)
```

```sh
nami migrate
```

`nami migrate` renames your user.nami, the project's file in the folder you're in, and the files they list, such as sets and services, and changes the lines that list them. With `sudo`, it renames system.nami. In a git repository it renames them with `git mv`, for you to commit. `nami migrate <folder>` renames every nami file in a folder, such as a config repo.
## Check what the schema can't

The schema knows each file's keys and the shape of their values, but not the catalog or your secrets. `nami check` does, and `nami apply` runs it first.

```sh
nami check system.nami.yaml
```
