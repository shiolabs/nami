---
title: "Tools from PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage and LuaRocks"
description: "Install command-line tools from a language's registry in place of pipx, npm -g, cargo install, go install, gem install, dotnet tool install, cabal install and luarocks install: built into the store, pinned in nami.lock, kept with keep:."
---

## Install one

```sh
nami install pypi:ruff
nami install npm:prettier
nami install crates:ripgrep
nami install go:github.com/charmbracelet/glow
nami install gem:lolcat
nami install dotnet:csharpier
nami install hackage:hlint
nami install luarocks:luacheck
```

| Entry | From | In place of | Built with (from nixpkgs) |
|---|---|---|---|
| `pypi:<name>` | PyPI | `pipx install`, `uv tool install` | uv, Python |
| `npm:<name>` | npm | `npm install -g` | npm, Node.js |
| `crates:<name>` | crates.io | `cargo install --locked` | cargo, Rust |
| `go:<package>` | Go's module proxy | `go install <package>@latest` | go |
| `gem:<name>` | RubyGems | `gem install` | bundler, Ruby |
| `dotnet:<id>` | NuGet | `dotnet tool install -g` | the .NET SDK; runs on the .NET runtime |
| `hackage:<name>` | Hackage | `cabal install` | cabal, GHC |
| `luarocks:<name>` | LuaRocks | `luarocks install` | LuaRocks, Lua |

Add `@<version>` for a version: `pypi:ruff@0.8.4`, `npm:@angular/cli@19.0.0`, `go:golang.org/x/tools/cmd/stringer@v0.28.0`, `hackage:ShellCheck@0.11.0`. A LuaRocks version ends in its rockspec's revision: `luarocks:luacheck@1.2.0-1`. In the file, `- pypi:ruff: 0.8.4` says the same. Without one, nami installs the newest.

```yaml file="~/.config/nami/user.nami.yaml" diff
  packages:
    - ripgrep
+   - pypi:ruff
+   - npm:prettier
+   - dotnet:csharpier: 1.4.2
```

Each tool gets its own copy of what it needs, so two tools never share or break each other's dependencies. Its programs go in your profile, and `nami remove` and `nami undo` work on it like on any package.

Hackage's names have capital letters in them: `hackage:ShellCheck`. `hackage:shellcheck` finds the same package.

## Find one

```sh
nami search prettier --source npm
nami search ripgrep --source crates
nami search lolcat --source gem
nami search csharpier --source dotnet
nami search hlint --source hackage
nami search luacheck --source luarocks
nami info pypi:httpie
```

`--source npm`, `crates`, `gem` and `hackage` use the registry's own search. `--source dotnet` uses NuGet's search and lists its .NET tools only. PyPI and Go have no search to ask, so `--source pypi` and `--source go` find a package by its exact name or import path. LuaRocks has none either: `--source luarocks` lists the rocks whose names have your word in them, from LuaRocks' list of rocks for Lua 5.4. A plain `nami search` on a terminal also lists each registry's package with exactly the name you typed, marked with its registry.

## How it's built

- **Resolved once.** The registry's own tool works out the exact versions of the package and everything it needs: `uv pip compile` for PyPI, `npm install --package-lock-only` for npm, the crate's own Cargo.lock for crates.io, `go install -n` for Go, `bundle lock` for RubyGems, `cabal build --dry-run` for Hackage. None of these run the packages' code.
  - NuGet: a tool's package has every assembly the tool needs. It's one file.
  - Hackage: `cabal update` fetches Hackage's index. cabal checks its signatures. `cabal get` fetches the package with its newest .cabal revision. The dry run's plan names every package, version, .cabal revision and flag.
  - LuaRocks: nami takes each rock's newest version that fits what the others ask of it, from LuaRocks' manifest for Lua 5.4. When a rock needs another Lua, nami tries 5.3, 5.2 and 5.1. A rockspec is a Lua program, so nixpkgs' Lua reads it: in an environment with no functions or files in it, stopped after ten million steps.
- **Every file by its hash.** nami fetches each wheel, tarball, crate, module, gem, package and rock and checks it against the hash the registry gives (sha256, npm's sha512 `integrity`, go.sum through Go's checksum database, NuGet's sha512, the sha256 in Hackage's index). LuaRocks gives no checksums: nami.lock holds each rock to the sha256 it had when nami first fetched it. nami.lock records the version and each file's address and sha256.
- **Built in the sandbox, with no network.** The build reads only those files and the language from nixpkgs:
  - PyPI: a Python environment of the tool's own (a venv with nixpkgs' Python), the wheels installed offline, and the package's own programs linked into your profile.
  - npm: node_modules laid out as the lock places it; the package's `bin` programs run with nixpkgs' Node.js.
  - crates.io: the crates vendored, `cargo install --locked --offline`.
  - Go: the modules served to `go install` as a local proxy, built without cgo (`CGO_ENABLED=0`).
  - RubyGems: `gem install --local` of every gem, programs wrapped so they find their gems.
  - NuGet: `dotnet tool install` from a folder with only that package, with the .NET SDK of the version the tool is built for. Each of its commands runs on nixpkgs' .NET runtime of that version. A tool built only for an older .NET than nixpkgs has runs on the oldest newer one.
  - Hackage: cabal's only repository is a folder of the tarballs, each with its .cabal revision in place of its own .cabal file. `cabal install` builds them, every version and flag held to the plan. nami.lock keeps the flags after a `#` on each tarball's address, so the build needs no index. The programs keep the data files their packages install; the libraries' code isn't kept.
  - LuaRocks: the rocks are served as a local LuaRocks server. `luarocks install` installs them offline into the tool's own tree. A rock LuaRocks has only as a rockspec is built from the source archive the rockspec names. One whose source is a git repository isn't installed.
- **Prebuilt programs patched.** Wheels and npm packages can carry compiled programs and libraries. nami patches them to use nixpkgs' libraries. Before anything is installed, every library each one needs must be found. If one isn't, nothing is installed and nami names it.
- **Ready-built in nixpkgs.** When nixpkgs has the program too, the install says so: Hackage's hlint is `hlint` there, NuGet's csharpier is `csharpier`. `nami install hlint` installs it with no build.

## What asks first

Where the registry's code runs while the tool is built, `nami install` says what runs and asks, with No as the answer unless you say yes:

- **crates.io, always.** Compiling runs the crates' build scripts (`build.rs`) and macros.
- **RubyGems, for a gem with a native extension.** Its `extconf.rb` and Makefile run.
- **Hackage, always.** Compiling runs the packages' Template Haskell. A package with `build-type: Custom` runs its Setup.hs. One with `build-type: Configure` runs its configure script.
- **LuaRocks, for a rock that builds with make, cmake, commands or a build backend of its own** (its rockspec's `build.type`), or that has install hooks.

```text
ripgrep 16.0.0 · from crates.io · 59 packages
Built here from its source, not reviewed by nami.
Effects
  compiles 59 crates with cargo in nami's build sandbox (no network): their build scripts (build.rs) and macros run there
  every file pinned by its sha256 in nami.lock
Goes into user.nami.yaml
Build and install ripgrep? [y/N]
```

All of these run in nami's build sandbox, with no network and no files outside the build. Without a terminal nothing is installed, and nami prints the `nami install --yes crates:ripgrep#approved=<version>` that installs the version you were shown.

Nothing is asked for PyPI, npm, Go and NuGet, or for a rock with LuaRocks' builtin build type, because nothing of the registry's runs while they're built:

- **PyPI: wheels only.** A package PyPI has only as source code (an sdist) would have to run its build code even to be resolved, so nami doesn't install it, and says which package it is.
- **npm: no install scripts.** nami never runs npm's `preinstall`, `install` and `postinstall` scripts (`--ignore-scripts`). When a package has one, the install says so. A tool that needs its script, for example to download a binary, may not work.
- **Go: no code runs** while it's built.
- **NuGet: no code runs.** A tool's package holds assemblies. `dotnet tool install` copies them. nami installs tools that run on the .NET runtime. A tool with a package for each kind of computer, or with a native program as its command, isn't installed yet.
- **LuaRocks' builtin build type.** Its Lua files are copied. Its C modules are compiled with the C compiler. No code of the rock's runs.

## Keep it

With `keep:`, every file is kept by its sha256, so `nami apply --locked` builds the same versions again with the registries unreachable. See [Your exact setup, later](keep.md).

## Update it

`nami upgrade`, or `nami apply --upgrade`, resolves each tool again at the newest version (or the newest of the version your file asks for) and records it in nami.lock. A plain `nami apply` stays on the versions nami.lock has.

## Where it works

On Linux, x86_64 and aarch64: every registry. On a Mac: PyPI, npm and Go, built in the Mac's own sandbox. A program its makers publish ready-built for macOS, like ruff's wheel or esbuild's npm package, comes as they built it. The other registries aren't on Macs yet: nami says so and installs nothing.

The nami app doesn't install these yet: use `nami install`, or add them to your file.
