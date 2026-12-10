---
title: "Tools from PyPI, npm, crates.io, Go and RubyGems"
description: "Install command-line tools from a language's registry in place of pipx, npm -g, cargo install, go install and gem install: built into the store, pinned in nami.lock, kept with keep:."
---

## Install one

```sh
nami install pypi:ruff
nami install npm:prettier
nami install crates:ripgrep
nami install go:github.com/charmbracelet/glow
nami install gem:lolcat
```

| Entry | From | In place of | Built with (from nixpkgs) |
|---|---|---|---|
| `pypi:<name>` | PyPI | `pipx install`, `uv tool install` | uv, Python |
| `npm:<name>` | npm | `npm install -g` | npm, Node.js |
| `crates:<name>` | crates.io | `cargo install --locked` | cargo, Rust |
| `go:<package>` | Go's module proxy | `go install <package>@latest` | go |
| `gem:<name>` | RubyGems | `gem install` | bundler, Ruby |

Add `@<version>` for a version: `pypi:ruff@0.8.4`, `npm:@angular/cli@19.0.0`, `go:golang.org/x/tools/cmd/stringer@v0.28.0`. In the file, `- pypi:ruff: 0.8.4` says the same. Without one, nami installs the newest.

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
    - ripgrep
+   - pypi:ruff
+   - npm:prettier
```

Each tool gets its own copy of what it needs, so two tools never share or break each other's dependencies. Its programs go in your profile like any other package's. `nami remove`, `nami undo` and `nami rollback` work as they do for everything else.

## Find one

```sh
nami search prettier --source npm
nami search ripgrep --source crates
nami search lolcat --source gem
nami info pypi:httpie
```

`--source npm`, `crates` and `gem` use the registry's own search. PyPI and Go have no search to ask, so `--source pypi` and `--source go` find a package by its exact name or import path. A plain `nami search` on a terminal also lists each registry's package with exactly the name you typed, marked PyPI, npm, crates.io or RubyGems.

## How it's built

- **Resolved once.** The registry's own tool works out the exact versions of the package and everything it needs: `uv pip compile` for PyPI, `npm install --package-lock-only` for npm, the crate's own Cargo.lock for crates.io, `go install -n` for Go, `bundle lock` for RubyGems. None of these run the packages' code.
- **Every file by its hash.** nami fetches each wheel, tarball, crate, module and gem and checks it against the hash the registry gives (sha256, npm's sha512 `integrity`, go.sum through Go's checksum database). nami.lock records the version and each file's address and sha256.
- **Built in the sandbox, with no network.** The build reads only those files and the language from nixpkgs:
  - PyPI: a Python environment of the tool's own (a venv with nixpkgs' Python), the wheels installed offline, and the package's own programs linked into your profile.
  - npm: node_modules laid out as the lock places it; the package's `bin` programs run with nixpkgs' Node.js.
  - crates.io: the crates vendored, `cargo install --locked --offline`.
  - Go: the modules served to `go install` as a local proxy, built without cgo (`CGO_ENABLED=0`).
  - RubyGems: `gem install --local` of every gem, programs wrapped so they find their gems.
- **Prebuilt programs patched.** Wheels and npm packages can carry compiled programs and libraries. nami patches them to nixpkgs' libraries, as it does for .debs. Before anything is installed, every library each one needs must be found. If one isn't, nothing is installed and nami names it.

## What asks first

Where the registry's code runs while the tool is built, `nami install` says what runs and asks, with No as the answer unless you say yes:

- **crates.io, always.** Compiling runs the crates' build scripts (`build.rs`) and macros.
- **RubyGems, for a gem with a native extension.** Its `extconf.rb` and Makefile run.

```text
ripgrep 16.0.0 · from crates.io · 59 packages
Built here from its source, not reviewed by nami.
Effects
  compiles 59 crates with cargo in nami's build sandbox (no network): their build scripts (build.rs) and macros run there
  every file pinned by its sha256 in nami.lock
Goes into user.nami.yaml
Build and install ripgrep? [y/N]
```

Both run in nami's build sandbox, with no network and no files outside the build. Without a terminal nothing is installed, and nami prints the `nami install --yes crates:ripgrep#approved=<version>` that installs the version you were shown.

Nothing is asked for PyPI, npm and Go, because nothing of the registry's runs while they're built:

- **PyPI: wheels only.** A package PyPI has only as source code (an sdist) would have to run its build code even to be resolved, so nami doesn't install it, and says which package it is.
- **npm: no install scripts.** nami never runs npm's `preinstall`, `install` and `postinstall` scripts (`--ignore-scripts`). When a package has one, the install says so. A tool that needs its script, for example to download a binary, may not work.
- **Go: no code runs** while it's built.

## Keep it

These work with `keep:` like everything else from outside nixpkgs. Every file is kept by its sha256, so `nami apply --locked` builds the same versions again from your keep, with the registries unreachable. See [Your exact setup, later](keep.md).

## Update it

`nami upgrade`, or `nami apply --upgrade`, resolves each tool again at the newest version (or the newest of the version your file asks for) and records it in nami.lock. A plain `nami apply` stays on the versions nami.lock has.

## Where it works

On Linux, x86_64 and aarch64. The build sandbox isn't on Macs yet, so on a Mac nami says so and installs nothing.

The nami app doesn't install these yet: use `nami install`, or add them to your file.
