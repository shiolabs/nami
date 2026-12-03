---
title: "Your editor"
description: "Get key completion, docs on hover and mistakes marked as you type, in any editor with the YAML language server."
---

nami's files are YAML files, named `.nami.yaml`, so every editor opens them as YAML. Give the YAML language server nami's schemas, and your editor completes keys, shows what each one does and marks what nami would refuse.

## Add a schema to one file

nami publishes a schema for each kind of file. Put a first line like this in a file:

```yaml file="system.nami.yaml"
# yaml-language-server: $schema=https://namios.dev/schema/computer.json
hostname: laptop
packages:
  - namios
```

Each kind of file has its own schema:

| File | Schema |
|---|---|
| `system.nami.yaml` | `https://namios.dev/schema/computer.json` |
| `user.nami.yaml` | `https://namios.dev/schema/user.json` |
| `project.nami.yaml` | `https://namios.dev/schema/project.json` |
| `package.nami.yaml` | `https://namios.dev/schema/package.json` |
| `checks.nami.yaml` | `https://namios.dev/schema/checks.json` |
| A project's service file, like `services/postgres.nami.yaml` | `https://namios.dev/schema/service.json` |
| A set, any other `.nami.yaml` a file lists | `https://namios.dev/schema/set.json` |

A set can have any name, so it carries its schema in its first line. nami writes that line at the top of each new set it makes. `nami options --schema computer` prints the schema your nami has.

## Set up VS Code

Install Red Hat's YAML extension, then add this to your settings. It matches each kind of file to its schema, wherever the file is.

```json
{
  "yaml.schemas": {
    "https://namios.dev/schema/computer.json": "**/system.nami.yaml",
    "https://namios.dev/schema/user.json": "**/user.nami.yaml",
    "https://namios.dev/schema/project.json": "**/project.nami.yaml",
    "https://namios.dev/schema/package.json": "**/package.nami.yaml",
    "https://namios.dev/schema/checks.json": "**/checks.nami.yaml",
    "https://namios.dev/schema/service.json": "**/services/*.nami.yaml"
  }
}
```

If you write [secrets](secrets.md) with the `!secret` tag, also add `"yaml.customTags": ["!secret scalar"]` so the editor accepts it. Secrets written as `{ "!secret": … }` need nothing more.

## Set up Helix or Neovim

Both open `.nami.yaml` files as YAML already. Give their YAML language server the same map of schemas:

- **Helix:** in `languages.toml`, under `[language-server.yaml-language-server.config.yaml.schemas]`.
- **Neovim:** in `yamlls`'s `settings.yaml.schemas`.

## Rename files with the old ending

Before, nami's files ended in `.nami` (`user.nami`, `system.nami`). nami still reads them, and says once each time it runs that a file can be renamed:

```text
note: rename /home/ada/.config/nami/user.nami to user.nami.yaml so editors can check it (nami migrate renames it)
```

`nami migrate` renames your user.nami, the project's file in the folder you're in, and the files they list, such as sets and services. It also changes the lines that list them. With `sudo`, it renames the computer's file. In a git repository it renames them with `git mv`, so you commit the change.

```sh
nami migrate
```

## Check what the schema can't

The schema knows each file's keys and the shape of their values, but not the catalog or your secrets. `nami check` does, so run it before you apply.

```sh
nami check system.nami.yaml
```
