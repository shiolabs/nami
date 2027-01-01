# Projects

## Create a project

`nami new` writes a `project.nami` from a starter, with a language's compiler, tools and a first task.

```sh
nami new shop --from node     # also: c, go, python, rust, empty
```

`shop/project.nami`

```hcl
// JavaScript and TypeScript with Node.js. The tools this project needs; `nami shell` to use them.
from nixpkgs import nodejs

project shop {
  packages {
    nodejs
  }
  tasks {
    dev "npm run dev"
    test "npm test"
  }
}
```

```sh
cd shop && nami shell
```

It also writes an `AGENTS.md` with instructions for coding agents. Without `--from`, `nami new` lists the starters. [Examples](https://namios.dev/docs/reference/examples) has each one in full. nami uses the `project.nami` in the current directory, or in the nearest parent directory.

## Packages and environment

`packages` lists the project's tools. They are available only inside the project. Names under `environment` consist of letters, digits and `_`. They do not start with a digit.

`project.nami`

```hcl
from nixpkgs import {
  nodejs
  ripgrep
}

project shop {
  packages {
    nodejs 22  // a version
    ripgrep
  }
  environment {
    NODE_ENV "development"
  }
}
```

`$NAME` and `${NAME}` in a value are replaced with that variable. `$NAMI_PROJECT` is the project's folder. A variable that is not set stays as written.

`project.nami`

```hcl
project shop {
  environment {
    DATA_DIR "$NAMI_PROJECT/data"
    PATH "$NAMI_PROJECT/scripts:$PATH"
  }
}
```

A Python interpreter and its packages are one entry, with the packages under `with` ([more](first-apps.md#python-packages)):

`project.nami`

```hcl
from nixpkgs import python3

project shop {
  packages {
    python3 {
      version "3.13"
      with {
        numpy
        requests
      }
    }
  }
}
```

Commit `project.nami` and `nami.lock`: every clone then gets the same builds. All keys are in [Options](https://namios.dev/docs/reference/options).

Lines for one system or processor go in an `on` block ([more](language.md#conditions)):

`project.nami`

```hcl
from nixpkgs import {
  nodejs
  inotify-tools
}

project shop {
  packages {
    nodejs
  }
  on linux {
    packages {
      inotify-tools
    }
  }
}
```

`nami.lock` keeps the packages of each system and processor. `on` blocks can contain tasks and services.

## Project shell

`nami shell` starts your shell with the project's tools first on `PATH`, its `environment` and the variables its services export.

```sh
nami shell
```

```text
nami shell · shop · nodejs 22.12.0, ripgrep 14.1.1 · exit to leave
```

`exit` leaves the shell. A remote project needs no clone: `nami shell github:acme/tools@v2`.

## Shell hook

The shell hook loads a project's tools when you `cd` into it and restores the environment when you leave.

```sh
# ~/.bashrc or ~/.zshrc
eval "$(nami hook bash)"     # zsh: nami hook zsh
```

In fish, add `nami hook fish | source` to `config.fish`. For direnv, put `eval "$(nami env)"` in an `.envrc`.

A project can set any variable in your shell, so the hook loads only allowed projects. In any other project it loads nothing and prints one line:

```text
nami: /home/ada/code/shop has a project; `nami allow` loads it here
```

Read the `project.nami`, then run `nami allow` in its folder. The permission covers the current contents of `project.nami`, `nami.lock` and the local files and package folders they list. If any of them changes, the hook stops loading the project and prompts again. `nami new` allows the projects it creates. `nami allow --remove` revokes the permission. The hook ignores a project file owned by another user, or in a world-writable folder such as `/tmp`.

## Tasks

A task is a named command. The block form adds a description and dependencies.

`project.nami`

```hcl
from nixpkgs import {
  cargo
  rustc
  clippy
}

project shop {
  packages {
    cargo
    rustc
    clippy
  }
  tasks {
    build "cargo build"
    lint {
      run "cargo clippy"
      description "Checks the code for common mistakes"
    }
    test {
      run "cargo test"
      depends {  // these run first, once each
        build
        lint
      }
    }
  }
}
```

```sh
nami run test                # build, lint, then test
nami run test --release     # extra arguments go to test alone
nami run -- cargo fmt        # any command, with the project's tools
```

If a task fails, the tasks after it do not run, and `nami run` exits with its exit code. This makes it usable in CI and git hooks. A task runs in the folder `nami run` is called from. `$NAMI_PROJECT` is the project's folder.

## Skip a task that is up to date

`inputs` lists the files a task reads, `outputs` the files it makes. A task with `inputs` runs only when something changed.

`project.nami`

```hcl
from nixpkgs import {
  cargo
  rustc
}

project shop {
  packages {
    cargo
    rustc
  }
  tasks {
    build {
      run "cargo build --release"
      inputs {
        src/**
        Cargo.toml
        Cargo.lock
      }
      outputs {
        target/release/shop
      }
    }
  }
}
```

```sh
nami run build           # builds
nami run build           # nami: build: up to date
nami run --force build   # runs it, and the tasks it depends on, anyway
```

A task is up to date when every output exists and all of these equal its last successful run's:

- the content of the files in `inputs`, their names and whether they are executable
- the command and its extra arguments
- the folder `nami run` is called from
- the project's `environment`, and the shell's value of each variable the command names
- the project's tools, as pinned in `nami.lock`
- the results of the tasks it depends on

A failed run is not recorded. A task without `inputs` always runs. A task that depends on it also always runs, unless the dependency lists `outputs`: then their content is its result. `nami check` prints a warning for such a task.

| Pattern | Matches |
|---|---|
| `Cargo.lock` | A file. |
| `src`, `src/**` | Every file in a folder and its subfolders. |
| `*.toml`, `src/**/*.rs` | `*` matches within a name, `**` any number of folders. |
| `"src/*.{ts,tsx}"` | Either ending. A pattern with `{ }` or `[ ]` needs quotes. |

- **Paths** are relative to the project's folder. A path outside it is an error.
- **Ignored files.** A file listed in `.gitignore` or `.git/info/exclude` is left out, unless the pattern names the file or its folder: `**` leaves out an ignored `dist/`, `dist/**` includes it. The task's own outputs are left out too.
- **No match.** If a pattern in `inputs` matches no file, nami prints it. If none of them matches a file, the task runs.
- **Links.** A symbolic link counts as its target's path, and the content of that file if it is in the project. nami does not follow links to folders, unless the pattern names the link.
- **Undeclared files.** nami does not detect files a task reads but does not list.

The records are in `~/.cache/nami/tasks`. nami reads a file's content again only when its size, times or inode changed. nami does not keep copies of outputs: after switching to another branch and back, the task runs again.

## Compilers and libraries

If a project lists a compiler, a build tool or a library such as `openssl`, nami configures headers, libraries and `pkg-config` for building.

`project.nami`

```hcl
from nixpkgs import {
  gcc
  pkg-config
  openssl
  zlib
}

project shop {
  packages {
    gcc
    pkg-config
    openssl
    zlib
  }
}
```

```sh
nami run -- sh -c 'cc app.c $(pkg-config --cflags --libs openssl zlib) -o app'
```

`develop false` disables this. `develop true` enables it for a project that lists none of these.

## Lock file

The first use of a project writes `nami.lock`, which pins every tool to an exact build ([more](changes.md#lock-file)).

```sh
nami run --locked test     # in CI: fail instead of changing the lock
nami shell --upgrade       # move to today's catalog
```

## Services

A project's services are processes it needs during development, such as a database or a mail catcher. nami runs them directly, without containers, root or systemd.

```sh
nami new . --from postgres
```

`project.nami`

```diff
+ from ./services import postgres
+
  project shop {
    tasks {
      dev "npm run dev"
      test "npm test"
    }
+   services {
+     postgres
+   }
  }
```

This copies the service file into `services/` and lists it. A service can also be defined inline:

`project.nami`

```hcl
from ./services import postgres

project shop {
  services {
    postgres
    worker {
      run "npm run worker"
      environment {
        QUEUE "default"
      }
    }
  }
}
```

The postgres service exports `DATABASE_URL` and the `PG` variables, and listens only on this computer. Services store their data in the project's `.nami` folder, which git ignores.

## Start and stop services

```sh
nami up                 # start them all and show their output, until Ctrl-C
nami up -d              # start them in the background
nami logs               # follow their output
nami project services   # each one's state
nami down               # stop them
```

Services start in the listed order, each after the previous one is ready. A service that exits is restarted, unless `restart` is `on-failure` or `no`. To reset a database, run `nami down` and delete its folder, such as `.nami/postgres`.

## Service files

nami includes four service files: `postgres`, `mysql`, `redis` and `mailpit`. `from nami import postgres` uses one without copying it. A custom service file requires `run`, a command that stays in the foreground.

`services/redis.nami`

```hcl
from nixpkgs import redis

service redis {
  about "Redis, the in-memory store"
  packages {
    redis
  }
  port 6379  // nami waits for it to answer
  run "redis-server --port {port} --bind 127.0.0.1 --dir {state} --daemonize no"
  ready "redis-cli -p {port} ping"
  exports {
    REDIS_URL "redis://localhost:{port}"  // for the whole project
  }
}
```

| Placeholder | Value |
|---|---|
| `{state}` | The service's folder in `.nami`. |
| `{sockets}` | A folder for its sockets. |
| `{port}` | The port. |
| `{project}` | The name of the project's folder. |
| `{project.dir}` | The project's folder. |

To override a setting for one project, add a block to the entry, such as `port 6380` in `redis { ... }`. The other keys are in [Options](https://namios.dev/docs/reference/options#services-project-your-own).

## Container image

`nami image` makes a container image of the project, with the versions in `nami.lock`. It starts the task named `start` ([more](images.md)).

```sh
nami image --tag shop:1.2 --load             # into the local Docker or Podman
nami image --push ghcr.io/ada/shop:1.2       # to a registry
```

## Provide packages

`provides` in a public repository's `project.nami` lists packages that others can install.

```hcl
// project.nami in github.com/acme/tools
project tools {
  provides {
    greet "./tools/greet"  // a package file in the repo
  }
}
```

```sh
nami install github:acme/tools#greet
```

`~/.config/nami/user.nami`

```diff
  from nixpkgs import firefox
+ from github.com/acme/tools import greet

  user ada {
    packages {
      firefox
+     greet
    }
  }
```

Any nami file can import the package this way. A repository with a `flake.nix` and no package file also works: [Packages from a flake](packages.md#packages-from-a-flake). `github:owner/repo` without a name is the repository's [releases](releases.md).

## Shared sets

A set is a `.nami` file with tools, tasks and services shared by several projects. It starts with `setup node-service {`. Each project lists it.

`project.nami`

```hcl
from nixpkgs import nodejs

project shop {
  packages {
    github:acme/dev/node-service.nami  // the team's set
    nodejs 22
  }
}
```

On a conflict, the project's value wins. `nami.lock` pins the set's commit, and `nami layers --update` updates it. See [Config repos and sets](config-repos.md).

A `project.nami` cannot add a binary cache, so a cloned repository cannot make your computer trust a new key ([Share builds](share-builds.md)). For tokens in `environment`, see [Secrets](secrets.md).
