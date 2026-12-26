---
title: "The language"
description: "How nami's files are written: the rules, imports, versions, and every word."
---

Everything nami reads is in one small language. This is a person's setup:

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

It has no variables, functions, conditions or loops. A file says what there should be, and `nami apply` makes it so. The same file always means the same thing.

## The rules

- **One thing to a line.** A line is a name, with a value or a block after it when it takes one. There are no commas or semicolons.
- **`{ }` holds a block:** settings, or a set of names, each once and on a line of its own.
- **`[ ]` holds a list**, where order counts and a value can come twice: `cargo-flags ["--features" "pcre2"]`.
- **Text goes in `"..."`.** `\n`, `\t`, `\"` and `\\` are escapes. A single word needs no quotes where the word before it says what it takes: `timezone Europe/Copenhagen`.
- **Text over several lines goes between backticks**, the last on a line of its own. It's kept as it is, without the indentation of that last line.
- **`true`, `false`, `none` and numbers** are what they look like. In quotes they're text.
- **`//` starts a comment.**
- **`secret "..."`** is a [sealed secret](secrets.md).

When something is wrong, nami names the line and says what to write instead, before anything changes. `nami check` does only that.

## Imports

Every package is imported from where it comes from, so a file always shows its sources. A name that isn't imported is a mistake, and so is an import nothing uses.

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

`as` gives a package another name in your file. Several from one source go in `{ }`.

| Source | Has |
|---|---|
| `nixpkgs` | Programs, tools and libraries for Linux and macOS. |
| `aur` | Arch's community packages, on any Linux ([more](aur.md)). |
| `flathub` | Linux apps. |
| `cask`, `formula` | Homebrew's apps and tools. |
| `appstore` | The Mac App Store's apps. |
| `pypi`, `npm`, `crates`, `go`, `gem`, `dotnet`, `hackage`, `luarocks` | Tools from the language registries ([more](language-tools.md)). |
| `nami` | What only nami has, such as `namios` and `printing`. |
| `./packages` | A package of your own, from a folder. |
| `github.com/ada/nami-packages` | A package in someone's repository. |

## Versions

A version goes after the name, where the package is listed: `nodejs 22`. It's the newest one that starts with that, part by part. `python3 3.12` can be 3.12 or 3.12.11, never 3.120.

In a block it's a line of its own:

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

Homebrew's own names can have an `@`, as `temurin@21` has. It's part of the name: `from cask import temurin@21 as java`.

nami writes the exact version of each package to `nami.lock`, beside the file. It stays that one until you update. Keep both in git, and everyone gets the same.

## What a file can be

A file holds one of these, or any number of [tests](#tests):

| Block | Is |
|---|---|
| `user` | A person's setup ([more](user-nami.md)). |
| `system` | A computer ([more](system-nami.md)). |
| `project` | A project's tools, tasks and services ([more](projects.md)). |
| `package` | A package: how it's built, what it sets up, or both ([more](packages.md)). |
| `service` | One service of a project. |
| `setup` | What several computers or people share ([more](config-repos.md)). |
| `agents` | What AI agents may change without asking ([more](agents.md)). |
| `plugin`, `theme` | A plugin or a theme of namiOS's desktop. |

## Every word

### In every kind of block

| Word | Means |
|---|---|
| `packages` | What is installed. |
| `exclude` | What isn't, even if a package lists it. In a program's own block, `docker { exclude setup }` is the program without the setup nami has for it. |
| `environment` | Environment variables. Their values are text. |
| `files` | Files put in place: their text, or another program's settings, written in its format. |
| `services` | In a computer, a person's setup or a package: programs systemd runs. In a project: programs that run while you work on it. |

### A computer: `system`

| Word | Means |
|---|---|
| `timezone`, `language`, `keyboard` | The computer's own. Its name is the block's: `system laptop`. |
| `desktop`, `login-screen`, `kernel` | The one it has: a package that provides one. |
| `users` | Its people. Under each: `admin`, `name`, `groups`, `exclude`, and `ssh-key`, the line of their .pub file. |
| `settings` | Values in the desktop's settings database. |
| `updates`, `cleanup`, `history`, `caches`, `unfree` | How nami looks after it. |

### A person: `user`

| Word | Means |
|---|---|
| `aliases` | Shell aliases. |
| `shell` | Lines for their shell's start-up file. |
| `namios` | Their desktop on namiOS: `dock`, `bar`, `launcher` and the rest. |

### In a package's own block, where it's listed

| Word | Means |
|---|---|
| `version` | The same as after its name, when it has a block: `python3 { version 3.12 }`. |
| `with` | Python packages for that Python: `python3 { with { numpy } }`. |
| `login-shell` | On a shell: it's the person's. |
| a path | That file, as in `files`. |

### A package: `package`

| Word | Means |
|---|---|
| `version`, `source` | Its release, and where it comes from. |
| `extends` | A nixpkgs package to rebuild with the changes here. |
| `requires` | What must be present to build or run it. |
| `runtime-requires` | What it opens only while it runs, when nami can't find that out itself. |
| `patches` | Applied in this order. |
| `build-system` | `cargo`, `go`, `python`, `node`, `meson`, `cmake`, `autotools` or `make`, when its files shouldn't decide. |
| `unpack`, `configure`, `build`, `check`, `install` | The commands for that step, if the standard ones don't fit. |
| `configure-flags`, `cmake-flags`, `meson-flags`, `make-flags`, `cargo-flags`, `go-flags` | Flags for those programs, in order. |
| `build-environment` | Environment variables for the build. |
| `provides` | A part of the computer it can be, and what that needs: `provides desktop { session ... lock-command ... }`, `provides login-screen { service ... }`, `provides kernel { package-set ... }`, `provides distribution { id ... name ... }`. |
| `authentication` | The rules for checking who someone is (PAM). |
| `setuid` | Its programs that run as root. |
| `groups` | Groups the computer's people join: `everyone` or `admins`. |
| `libraries` | Packages whose libraries programs built for other distributions can use. |
| `name-lookup` | Ways to look up a computer's name before DNS. |
| `boot` | What starts before the disk is there: `microcode`, `initrd-programs`, `initrd-modules` and `kernel-options`. |
| `drivers` | Packages with drivers: `firmware`, `graphics`, `graphics-32bit` and `kernel-modules`. |
| `hardware` | The devices it's for, by `pci` and `usb` id. |

### A project: `project`

| Word | Means |
|---|---|
| `tasks` | Named commands: `test "cargo test"`. In a block: `run`, `description` and `depends`, the tasks to run first. |
| `develop` | Whether it has a compiler and its libraries' headers. nami works it out from the packages. |
| `bundle` | How `nami bundle` makes the project one file, where its own files don't say. |

### A project's service: `service`

| Word | Means |
|---|---|
| `about` | What it is, in a few words. |
| `init` | The commands before its first start. |
| `run`, `args` | Its command, and more arguments for it. |
| `ready` | A command that succeeds once it's ready. `ready-timeout` is how long that may take. |
| `port`, `ports` | Its port, and more of them by name. |
| `restart`, `stop-signal`, `dir`, `as-root` | How it runs. |
| `exports` | Variables it gives the project. |

A service's commands and variables can have these names in braces, which nami fills in:

| Name | Is |
|---|---|
| `{state}` | The service's own folder, where it keeps its data. |
| `{sockets}` | A folder for its sockets. |
| `{port}`, `{port.<name>}` | Its port, and the one with that name in `ports`. |
| `{project}`, `{project.dir}` | The project's name, and its folder. |

There are no others, and you can't add any. `{{port}}` is the text `{port}`.

The settings each part takes are in the [options](https://namios.dev/docs/reference/options), and `nami options` lists them, each with an example.

## Tests

A test is a command and what it has to say, as a regular expression:

```nami file="package.nami"
package greet {
	version 1.0
	source ./src
	test `greet` "Hello"
}
```

In a package, it runs on what was built, and a package that fails isn't installed. In a file of tests, it runs on the computer. With a name: `test "it greets" { command ... expect ... }`.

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
          | "`" characters "`"            (* as it is, on one line *)
          | "`" newline lines "`" ;       (* as it is, to a ` on a line of its own *)
comment   = "//" to the end of the line ;
```

- **A new line ends a line.** There are no commas or semicolons.
- **A file has one block**, or any number of tests.
- **A name is imported or an error.** So is an import nothing uses.
- **Text over several lines** is indented as far as the backtick that ends it. That much is left out of the text.
- **`true`, `false` and numbers** are what they look like. In quotes they're text.

The language is open source, at [shiolabs/nami-lang](https://github.com/shiolabs/nami-lang).
