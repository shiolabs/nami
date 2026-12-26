---
title: "Projects"
description: "Give a project its own tools, tasks and services in a project.nami, so everyone who clones it gets the same setup."
---

## Start a project

A starter writes a project.nami with a language's compiler, tools and a first task.

```sh
nami new shop --from node     # also: c, go, python, rust, empty
```

```nami file="shop/project.nami"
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

It also writes an `AGENTS.md`, which tells coding agents how to use the project's tools. `nami new` with no `--from` lists the starters, and [Examples](https://namios.dev/docs/reference/examples) shows each in full. nami uses the `project.nami` in the folder you're in, or the nearest one above it.

## Give a project its tools

List the tools under `packages`. They're there only inside the project, never among your apps. Names under `environment` are letters, digits and `_`, not starting with a digit.

```nami file="project.nami"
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

A Python with its packages is one entry, with them under `with` ([more](first-apps.md#python-with-its-packages)):

```nami file="project.nami"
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

Commit `project.nami` and the `nami.lock` next to it, so whoever clones the project gets exactly the same tools. Every key a project.nami takes is in [Options](https://namios.dev/docs/reference/options).

## Work in the project

`nami shell` opens your shell with the project's tools first on `PATH`, plus its `environment` and what its services export.

```sh
nami shell
```

```text
nami shell · shop · nodejs 22.12.0, ripgrep 14.1.1 · exit to leave
```

Type `exit` to leave. You can also open a project you haven't cloned, such as `nami shell github:acme/tools@v2`.

## Load tools as you cd

nami's shell hook loads a project's tools when you `cd` into it and puts everything back when you leave.

```sh
# ~/.bashrc or ~/.zshrc
eval "$(nami hook bash)"     # zsh: nami hook zsh
```

In fish, add `nami hook fish | source` to `config.fish`. With direnv instead, put `eval "$(nami env)"` in an `.envrc`.

The hook loads only a project you allowed. A project you cloned could set anything in your shell, so the first time you `cd` into one, nami says so on one line and loads nothing:

```text
nami: /home/ada/code/shop has a project; `nami allow` loads it here
```

Read its `project.nami`, then run `nami allow` in its folder. nami remembers the project at that moment: its file, its `nami.lock` and the local files and package folders it lists. If any of them changes, the hook stops loading it and asks again. Projects you make with `nami new` are allowed already. `nami allow --remove` takes the permission back. The hook skips a project file that belongs to someone else, or that sits in a folder anyone can write to, such as `/tmp`.

## Run a task

A task is a named command. Give it a description and the tasks it needs first when it says more than one line.

```nami file="project.nami"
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

If a task fails, the ones after it don't run, and `nami run` exits with its code, so it works in CI and git hooks.

## Build C code with the project's libraries

When a project lists a compiler, a build tool or a library such as `openssl`, nami sets it up for building: headers, libraries and `pkg-config` all work.

```nami file="project.nami"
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

Add `develop false` to turn this off, or `develop true` to turn it on for a project that lists none of these.

## Pin the project's tools

The first time you open a project, nami writes `nami.lock`, which pins every tool to an exact build ([more](changes.md#get-the-same-apps-on-another-computer)).

```sh
nami run --locked test     # in CI: fail instead of changing the lock
nami shell --upgrade       # move to today's catalog
```

## Run a service for a project

A project's services are what it needs running while you work, like a database or a mail catcher. nami runs them itself, with no containers, root or systemd.

```sh
nami new . --from postgres
```

```nami file="project.nami" diff
+ from ./services import postgres
+
  project shop {
  	tasks {
  		dev "npm run dev"
  		test "npm test"
  	}
+ 	services {
+ 		postgres
+ 	}
  }
```

That copies the service file into `services/` and lists it. A service of the project's own goes in the same list:

```nami file="project.nami"
from ./services import postgres

project shop {
	services {
		postgres
		worker {
			run "npm run worker"
			env {
				QUEUE "default"
			}
		}
	}
}
```

The service file gives the project `DATABASE_URL` and the other `PG` variables, and listens only on this computer. Everything services keep is in the project's `.nami` folder, which git ignores.

## Start and stop services

```sh
nami up                 # start them all and show their output, until Ctrl-C
nami up -d              # start them in the background
nami logs               # follow their output
nami project services   # each one's state
nami down               # stop them
```

Services start in the order they're listed, each once the one before is ready. One that ends is restarted, unless its `restart` says `on-failure` or `no`. To start over with an empty database, run `nami down` and delete its folder, such as `.nami/postgres`.

## Write a service file

nami has four service files to copy: `postgres`, `mysql`, `redis` and `mailpit`. `from nami import postgres` uses nami's own without a copy. A service file of your own needs `run`, a command that stays in the foreground.

```nami file="services/redis.nami"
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

nami fills in `{state}` (the service's folder in `.nami`), `{sockets}` (a folder for its sockets), `{port}`, `{project}` (the folder's name) and `{project.dir}`. To change a setting where you list it, write `port 6380` in a block after its name: `redis { ... }`. The rest of the keys are in [Options](https://namios.dev/docs/reference/options#services-project-your-own).

## Share a tool from a project

A project in a public repository can offer tools it builds, for anyone to install.

```nami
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

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import firefox

  user ada {
  	packages {
  		firefox
+ 		github:acme/tools#greet
  	}
  }
```

Any nami file can list it the same way. A repository with a `flake.nix` and no package file works too: an admin can install its package for everyone, as in `nami install github:numtide/treefmt`.

## Share a base between projects

A team can keep the tools, tasks and services all its projects share in one set, a `.nami` file of its own that starts `setup node-service {`, and each project lists it.

```nami file="project.nami"
from nixpkgs import nodejs

project shop {
	packages {
		github:acme/dev/node-service.nami  // the team's set
		nodejs 22
	}
}
```

Where the set and the project both say something, the project wins. The set's commit is pinned in `nami.lock`, and `nami layers --update` moves it on. [Config repos and sets](config-repos.md) covers sets in full.

A project.nami can't add a binary cache, so a repository you clone can't make your computer trust a new key; see [Share builds](share-builds.md). For tokens in `environment`, see [Secrets](secrets.md).
