# The language

The nami language is a declarative language for packages, systems and projects. Files end in `.nami`.

`~/.config/nami/user.nami`

```hcl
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
    git
  }
  on linux {
    packages {
      spotify
    }
  }
  environment {
    EDITOR "nvim"
  }
}
```

The language has no variables, functions, expressions or loops, and no evaluation step. Its only condition is [`on`](#conditions), which tests the system, the processor or the computer's name.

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

`~/.config/nami/user.nami`

```hcl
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
| `swift` | Swift packages' programs, by repository ([more](language-tools.md#swift-packages)): `from swift import github.com/nicklockwood/SwiftFormat as swiftformat`. |
| `conda` | Packages from conda-forge ([more](conda.md)): `from conda import ffmpeg`. |
| `github`, `gitlab`, `forgejo` | Prebuilt programs from a repository's releases ([more](releases.md)): `from github import sharkdp/bat`. The name is the repository's. |
| `nami` | nami's own packages, such as `namios` and `printing`. |
| `./packages` | A local folder. |
| `github.com/ada/nami-packages` | The nami packages in a GitHub repository. |

## Versions

A version constraint follows the package name: `nodejs 22`. It matches by component prefix and selects the newest match. `python3 3.12` matches 3.12 and 3.12.11, not 3.120.

Inside a block, use `version`:

`~/.config/nami/user.nami`

```hcl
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

## Conditions

An `on` block contains lines for some computers:

`~/.config/nami/user.nami`

```hcl
from nixpkgs import {
  ripgrep
  wl-clipboard
}
from cask import rectangle

user ada {
  packages {
    ripgrep
  }
  on macos {
    packages {
      rectangle
    }
  }
  on linux {
    packages {
      wl-clipboard
    }
  }
  on host laptop {
    environment {
      SCALE "2"
    }
  }
}
```

| Condition | Holds on |
|---|---|
| `macos`, `linux` | That system. |
| `arm`, `x86` | That processor. |
| `macos arm`, `linux x86` | That system on that processor. The system goes first. |
| `host laptop` | The computer named `laptop`. In a `system laptop` block and the files it includes, the name is the block's. Otherwise it is the output of `hostname`, on macOS without `.local`. |

Nothing else can be tested: no installed programs, environment variables, time or network. Another word is an error that lists the conditions.

**Placement.** Directly inside a `user`, `system`, `project`, `package` or `setup` block. The `on` block takes the same keywords as that block. An `on` block cannot contain another `on`, and there is no `else`. Each condition is written once per file.

**Merge.** An `on` block only adds to the block it is in:

- Sets are united.
- Blocks are merged by key.
- A package's version and its settings are merged: `nodejs` and `nodejs 22` are `nodejs 22`.
- Two different values for one key are an error that names both lines. This applies to the main block and an `on` block, and to two `on` blocks that can hold on the same computer, such as `on macos` and `on arm`. An ordered list is one value.

**Checks.** `nami check` and `nami apply` check every `on` block on every computer: syntax, keywords, types, imports and conflicts. An import used only in an `on` block counts as used. A source without packages for the block's computers is an error: `appstore` in `on linux`, `flathub` in `on macos`, `aur` in `on macos` and `on arm`. Names of packages are looked up in one catalog, that of this computer's system and processor. [`--for`](#check-for-another-computer) uses another.

**Lock file.** `nami.lock` has a part for each system and processor. An apply changes only the part of the computer it runs on. It keeps the pins of `on` blocks for other computers, including `on host` blocks for a computer of the same system. The same file and `nami.lock` therefore give the same result on computers with the same system, processor and name.

**Edits.** `nami install` and `nami config` write new lines in the main block, and change an existing line where it is. `nami remove` removes a package from each block that holds on this computer. For a package that only another computer's block lists, it prints the line and changes nothing.

YAML files have no `on`.

### Check for another computer

```sh
nami check --for macos-arm
nami apply --plan --for macos-arm
nami apply --plan --for-host laptop
```

`--for` takes `linux-x86`, `linux-arm`, `macos-x86` or `macos-arm`. `--for-host` takes a computer's name. Both can be combined. For another system or processor without `--for-host`, no `on host` block holds.

| Command | Result |
|---|---|
| `nami check --for` | The file's errors on that computer. Package names are looked up in that system's catalog. |
| `nami apply --plan --for` | The packages, services and files that the file has there. For each package, the version in `nami.lock`, or for nixpkgs the version in that system's catalog. |

nami downloads the other system's catalog for these commands only, verifies its signature and keeps it in the cache. Without the catalog, a warning says that nixpkgs' names are not checked.

These commands do not build, do not write `nami.lock`, and do not look up versions from other sources than nixpkgs. The plan has no hash, effects or downloads, and cannot be applied: run `nami apply --plan` on a computer of that kind.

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
| `component`, `theme` | A component or theme for the namiOS desktop. |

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
| `users` | Accounts. Fields: `admin`, `name`, `groups`, `exclude`, `ssh-key` (a public key line) and `login-shell` (`zsh` or `fish`). |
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
| `provides` | A role the package fills, with its parameters: `provides shell { service ... }`, `provides login-screen { service ... }`, `provides kernel { package-set ... }`, `provides distribution { id ... name ... }`. Several roles go in one `provides { ... }`; a role without parameters is its name. |
| `authentication` | PAM rules. |
| `setuid` | Programs installed setuid root. |
| `groups` | Group membership for `everyone` or `admins`. |
| `libraries` | Libraries exposed to prebuilt programs. |
| `name-lookup` | Name service modules consulted before DNS. |
| `boot` | Early boot: `microcode`, `initrd-programs`, `initrd-modules` and `kernel-options`. |
| `drivers` | Driver packages: `firmware`, `graphics`, `graphics-32bit` and `kernel-modules`. |
| `hardware` | Supported devices, by `pci` and `usb` ID. |

#### Desktop roles

The role contract is unstable: names and parameters can change in any release.

| Role | Parameters | Definition |
|---|---|---|
| `desktop` | none | A named combination of the four roles below. `desktop <package>` in system.nami selects it. |
| `compositor` | `session`, `unit` (optional) | Starts the session that the login screen lists: the name of `wayland-sessions/<session>.desktop`. `unit` is the systemd user unit that the session starts, with its suffix; the default is `graphical-session.target`. |
| `shell` | `service` | The systemd user service that runs the bar and launcher, without `.service`. nami starts it with the compositor's `unit`. |
| `lock-screen` | `command` | The command that locks the screen. |
| `notifications` | none | Owns the D-Bus name `org.freedesktop.Notifications`. |

A desktop has exactly one package for each of the four roles. The package can fill them itself or list packages that do. nami rejects a role with no package or with two before it installs anything. The packages that system.nami lists count too.

In system.nami, the block of `desktop <package>` selects other packages for its roles: `compositor`, `shell`, `lock-screen` or `notifications`, each with one package. A package that provides several roles fills all of them. nami installs that package and omits the one it replaces, with the dependencies only that one needs. If the omitted package filled other roles, those need a package too:

```hcl
from nami import namios-desktop
from github.com/shiolabs/nami-packages import dux

system laptop {
  desktop namios-desktop {
    shell dux
  }
}
```

A package's roles:

```hcl
package my-desktop {
  provides {
    desktop
    notifications
    shell {
      service "waybar"
    }
  }
}
```

### `project`

| Keyword | Definition |
|---|---|
| `tasks` | Named commands: `test "cargo test"`. Block form: `run`, `description`, `depends`, `inputs` and `outputs`. |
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

`package.nami`

```hcl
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
          | "pypi" | "npm" | "crates" | "go" | "gem" | "dotnet" | "hackage" | "luarocks" | "conda"
          | "swift"                       (* its names: github.com/owner/repo, gitlab.com/group/project *)
          | "github"                      (* owner/repo *)
          | "gitlab"                      (* group/project *)
          | "forgejo"                     (* server/owner/repo *)
          | folder                        (* ./desktops, .. *)
          | "github.com/" owner "/" repo ;

block     = kind [ name ] body ;          (* only system and agents can go without a name *)
kind      = "system" | "user" | "package" | "setup" | "project"
          | "service" | "component" | "theme" | "agents" ;
test      = "test" text ( text | body ) ;

body      = "{" { ( line | on ) newline } "}" ;
on        = "on" condition body ;         (* directly in system, user, project, package and setup *)
condition = system [ processor ] | processor | "host" name ;
system    = "macos" | "linux" ;
processor = "arm" | "x86" ;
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
- `on` is a condition only directly in the five kinds above, and only without quotes. Elsewhere it is a name.

Source code, MIT licensed: [shiolabs/nami-lang](https://github.com/shiolabs/nami-lang).
