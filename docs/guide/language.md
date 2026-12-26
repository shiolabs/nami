---
title: "The language"
description: "Syntax, imports, versions, block kinds, keywords and grammar of the nami language."
---

The nami language is a declarative language for packages, systems and projects. Files end in `.nami`.

```nami file="~/.config/nami/user.nami"
from nixpkgs import {
	firefox
	nodejs
	git
}
from aur import spotify

user ada {
	packages {
		firefox
		nodejs 22
		spotify
		git {
			~/.gitconfig {
				user {
					name "Ada Lovelace"
				}
			}
		}
	}
	environment {
		EDITOR "nvim"
	}
}
```

The language has no variables, functions, conditions or loops, and no evaluation step.

## Syntax

| Form | Syntax |
|---|---|
| Statement | A name, then a value or a block. One per line. No separators. |
| Block | `{ }`. Contains statements. |
| Set | `{ }`. Unordered names, each unique, one per line. |
| List | `[ ]`. Ordered, duplicates allowed: `cargo-flags ["--features" "pcre2"]`. |
| String | `"..."`, with the escapes `\n`, `\t`, `\"` and `\\`. |
| Raw string | Backticks. No escapes. Over several lines, the closing backtick has its own line, and its indentation is removed from every line. |
| Bare word | A string without quotes, where the keyword defines the type: `timezone Europe/Copenhagen`. |
| Literal | `true`, `false`, `none` and numbers. Quoted, they are strings. In a program's settings, `1.10` is an error, because as a number it equals 1.1: write `"1.10"` or `1.1`. |
| Comment | `//` to the end of the line. |
| Secret | `secret "..."`, a [sealed secret](secrets.md). |
| GVariant | `gvariant "..."`, in `settings`: a value in GVariant text format, for types without a literal. |

`nami check` validates syntax, names and types. It reports every error in the file with its line; `--json` adds the column. `nami apply` runs the same checks first.

## Imports

An import binds a package name to its source. An undefined name is an error. So is an unused import.

```nami file="~/.config/nami/user.nami"
from nixpkgs import ripgrep
from aur import google-chrome
from flathub import org.gimp.GIMP as gimp
from npm import prettier

user ada {
	packages {
		ripgrep
		google-chrome
		gimp
		prettier 3
	}
}
```

`as` renames a package within the file. `{ }` groups several imports from one source. A service defined inline, `web { run ... }`, needs no import.

| Source | Contents |
|---|---|
| `nixpkgs` | Programs and libraries for Linux and macOS. |
| `aur` | Arch User Repository, on any Linux ([more](aur.md)). |
| `flathub` | Linux apps. |
| `cask`, `formula` | Homebrew apps and tools. |
| `appstore` | Mac App Store apps. |
| `pypi`, `npm`, `crates`, `go`, `gem`, `dotnet`, `hackage`, `luarocks` | Language registries ([more](language-tools.md)). |
| `nami` | nami's own packages, such as `namios` and `printing`. |
| `./packages` | A local folder. |
| `github.com/ada/nami-packages` | A GitHub repository. |

## Versions

A version constraint follows the package name: `nodejs 22`. It matches by component prefix and selects the newest match. `python3 3.12` matches 3.12 and 3.12.11, not 3.120.

Inside a block, use `version`:

```nami file="~/.config/nami/user.nami"
from nixpkgs import python3

user ada {
	packages {
		python3 {
			version 3.12
			with {
				numpy
			}
		}
	}
}
```

In Homebrew's names, `@` is part of the name: `from cask import temurin@21 as java`.

`nami.lock`, next to the file, pins each package to an exact build and each repository to a commit. Updates change it. Commit both files.

## Block kinds

A file contains one block, or any number of [tests](#tests).

| Kind | Scope |
|---|---|
| `user` | One account ([more](user-nami.md)). |
| `system` | The computer ([more](system-nami.md)). |
| `project` | A directory: tools, tasks and services ([more](projects.md)). |
| `package` | A package: its build, its configuration, or both ([more](packages.md)). |
| `service` | A project service. |
| `setup` | Shared configuration ([more](config-repos.md)). |
| `agents` | Permissions for AI agents ([more](agents.md)). |
| `plugin`, `theme` | A plugin or theme for the namiOS desktop. |

## Keywords

### Common

| Keyword | Definition |
|---|---|
| `packages` | Packages to install. |
| `exclude` | Packages to leave out, including ones another package lists. `docker { exclude setup }` installs the program without nami's configuration. |
| `environment` | Environment variables. Values are strings. |
| `files` | Managed files: raw text, or settings serialized to the program's format. |
| `services` | systemd units. In a project, processes started by `nami up`. |

### `system`

| Keyword | Definition |
|---|---|
| `timezone`, `language`, `keyboard` | Locale settings. The block name is the hostname: `system laptop`. |
| `desktop`, `login-screen`, `kernel` | The selected provider of each: a package with a matching `provides`. |
| `users` | Accounts. Fields: `admin`, `name`, `groups`, `exclude` and `ssh-key` (a public key line). |
| `settings` | GSettings (dconf) values. |
| `updates`, `cleanup`, `history`, `caches`, `unfree` | Update policy, garbage collection, kept versions, binary caches and unfree packages. |

### `user`

| Keyword | Definition |
|---|---|
| `aliases` | Shell aliases. |
| `shell` | Lines appended to the shell's start-up file. |
| `namios` | namiOS desktop settings: `dock`, `bar`, `launcher` and others. |

### Package entries

| Keyword | Definition |
|---|---|
| `version` | Version constraint, inside a block: `python3 { version 3.12 }`. |
| `with` | Python packages for the interpreter: `python3 { with { numpy } }`. |
| `login-shell` | Makes this shell the account's login shell. |
| a path | A managed file, as in `files`. |

### `package`

| Keyword | Definition |
|---|---|
| `version`, `source` | Version and source location. |
| `extends` | A nixpkgs package to rebuild with modifications. |
| `requires` | Build and runtime dependencies. |
| `runtime-requires` | Runtime dependencies that nami can't detect. |
| `patches` | Patches, applied in order. |
| `build-system` | `cargo`, `go`, `python`, `node`, `meson`, `cmake`, `autotools` or `make`, overriding detection. |
| `unpack`, `configure`, `build`, `check`, `install` | Commands that replace the standard build phase. |
| `configure-flags`, `cmake-flags`, `meson-flags`, `make-flags`, `cargo-flags`, `go-flags` | Build flags, in order. |
| `build-environment` | Environment variables for the build. |
| `provides` | A role the package fills, with its parameters: `provides desktop { session ... lock-command ... }`, `provides login-screen { service ... }`, `provides kernel { package-set ... }`, `provides distribution { id ... name ... }`. |
| `authentication` | PAM rules. |
| `setuid` | Programs installed setuid root. |
| `groups` | Group membership for `everyone` or `admins`. |
| `libraries` | Libraries exposed to prebuilt programs. |
| `name-lookup` | Name service modules consulted before DNS. |
| `boot` | Early boot: `microcode`, `initrd-programs`, `initrd-modules` and `kernel-options`. |
| `drivers` | Driver packages: `firmware`, `graphics`, `graphics-32bit` and `kernel-modules`. |
| `hardware` | Supported devices, by `pci` and `usb` ID. |

### `project`

| Keyword | Definition |
|---|---|
| `tasks` | Named commands: `test "cargo test"`. Block form: `run`, `description` and `depends`. |
| `develop` | Adds a compiler and library headers. Detected from the packages by default. |
| `bundle` | `nami bundle` settings that the project's files don't define. |

### `service`

| Keyword | Definition |
|---|---|
| `about` | A short description. |
| `init` | Commands run before the first start. |
| `run`, `args` | The command and its arguments. |
| `ready` | A readiness check: a command that exits 0. `ready-timeout` limits the wait. |
| `port`, `ports` | The main port, and named ports. |
| `restart`, `stop-signal`, `dir`, `as-root` | Restart policy, stop signal, working directory and root. |
| `exports` | Variables exported to the project. |

Placeholders in a service's commands and variables:

| Placeholder | Value |
|---|---|
| `{state}` | The service's data directory. |
| `{sockets}` | The socket directory. |
| `{port}`, `{port.<name>}` | The main port, or a named port. |
| `{project}`, `{project.dir}` | The project's name and directory. |

`{{port}}` escapes to the literal `{port}`.

The [options reference](https://namios.dev/docs/reference/options) and `nami options` list every setting with an example.

## Tests

A test is a command and a regular expression that its output must match:

```nami file="package.nami"
package greet {
	version 1.0
	source ./src
	test `greet` "Hello"
}
```

In a package, tests run on the build output. A failure blocks installation. In a test file, they run on the computer. A named test uses a block: `test "it greets" { command ... expect ... }`.

## Grammar

```ebnf
file      = { import | block | test } ;

import    = "from" source "import" ( name [ "as" name ]
          | "{" { name [ "as" name ] newline } "}" ) newline ;
source    = "nixpkgs" | "nami" | "flathub" | "aur" | "cask" | "formula" | "appstore"
          | "pypi" | "npm" | "crates" | "go" | "gem" | "dotnet" | "hackage" | "luarocks"
          | folder                        (* ./desktops, .. *)
          | "github.com/" owner "/" repo ;

block     = kind [ name ] body ;          (* only system and agents can go without a name *)
kind      = "system" | "user" | "package" | "setup" | "project"
          | "service" | "plugin" | "theme" | "agents" ;
test      = "test" text ( text | body ) ;

body      = "{" { line newline } "}" ;
line      = name [ value [ value ] ] ;    (* two values only for a few words, as provides *)
value     = word | text | secret | body | list ;
list      = "[" { value } "]" ;           (* where order counts *)
secret    = "secret" text ;

name      = word | text ;
word      = a run of characters without spaces, { } [ ] " or ` ;
text      = '"' characters '"'            (* \n \t \e \" \\ \u{...} are escapes *)
          | "`" characters "`"            (* unchanged, on one line *)
          | "`" newline lines "`" ;       (* unchanged, to a ` on a line of its own *)
comment   = "//" to the end of the line ;
```

- A newline terminates a statement.
- A file has one block, or any number of tests.
- An undefined name is an error. So is an unused import.
- A multi-line raw string is dedented by the indentation of its closing backtick.
- `true`, `false` and numbers are literals. Quoted, they are strings.

Source code, MIT licensed: [shiolabs/nami-lang](https://github.com/shiolabs/nami-lang).
