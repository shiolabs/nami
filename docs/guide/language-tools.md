---
title: "Tools from PyPI, npm, crates.io, Go, RubyGems, NuGet, Hackage and LuaRocks"
description: "Command-line tools from language registries: sources, build process, sandboxing and pinning in nami.lock."
---

## Install a tool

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

| Entry | Registry | Equivalent command | Built with (from nixpkgs) |
|---|---|---|---|
| `pypi:<name>` | PyPI | `pipx install`, `uv tool install` | uv, Python |
| `npm:<name>` | npm | `npm install -g` | npm, Node.js |
| `crates:<name>` | crates.io | `cargo install --locked` | cargo, Rust |
| `go:<package>` | Go's module proxy | `go install <package>@latest` | go |
| `gem:<name>` | RubyGems | `gem install` | bundler, Ruby |
| `dotnet:<id>` | NuGet | `dotnet tool install -g` | the .NET SDK; runs on the .NET runtime |
| `hackage:<name>` | Hackage | `cabal install` | cabal, GHC |
| `luarocks:<name>` | LuaRocks | `luarocks install` | LuaRocks, Lua |

`@<version>` selects a version: `pypi:ruff@0.8.4`, `npm:@angular/cli@19.0.0`, `go:golang.org/x/tools/cmd/stringer@v0.28.0`, `hackage:ShellCheck@0.11.0`. A LuaRocks version ends in its rockspec's revision: `luarocks:luacheck@1.2.0-1`. In a nami file, the version follows the name in `packages`: `ruff 0.8.4`. Without a version, nami installs the newest.

```nami file="~/.config/nami/user.nami" diff
  from nixpkgs import ripgrep
+ from pypi import ruff
+ from npm import prettier
+ from dotnet import csharpier

  user ada {
  	packages {
  		ripgrep
+ 		ruff
+ 		prettier
+ 		csharpier 1.4.2
  	}
  }
```

Each tool has its own copy of its dependencies, isolated from other tools'. Its programs are linked into your profile. `nami remove` and `nami undo` work as for any package.

Hackage's names contain capital letters: `hackage:ShellCheck`. `hackage:shellcheck` finds the same package.

## Search

```sh
nami search prettier --source npm
nami search ripgrep --source crates
nami search lolcat --source gem
nami search csharpier --source dotnet
nami search hlint --source hackage
nami search luacheck --source luarocks
nami info pypi:httpie
```

| Source | Search method |
|---|---|
| `npm`, `crates`, `gem`, `hackage` | The registry's own search. |
| `dotnet` | NuGet's search, limited to .NET tools. |
| `pypi`, `go` | Exact name or import path. These registries have no search. |
| `luarocks` | Rocks whose names contain the word, from LuaRocks' list for Lua 5.4. |

On a terminal, a plain `nami search` also lists each registry's package with exactly the given name, marked with its registry.

## Build process

- **Resolution.** The registry's own tool resolves the exact versions of the package and its dependencies: `uv pip compile` for PyPI, `npm install --package-lock-only` for npm, the crate's own Cargo.lock for crates.io, `go install -n` for Go, `bundle lock` for RubyGems, `cabal build --dry-run` for Hackage. None of these run the packages' code.
  - NuGet: a tool's package is one file that contains every assembly the tool needs.
  - Hackage: `cabal update` fetches Hackage's index, and cabal checks its signatures. `cabal get` fetches the package with its newest .cabal revision. The dry run's plan names every package, version, .cabal revision and flag.
  - LuaRocks: nami takes each rock's newest version that satisfies the other rocks' constraints, from LuaRocks' manifest for Lua 5.4. When a rock needs another Lua, nami tries 5.3, 5.2 and 5.1. A rockspec is a Lua program, so nixpkgs' Lua reads it in an environment without functions or files, stopped after ten million steps.
- **Verification.** nami fetches each wheel, tarball, crate, module, gem, package and rock and checks it against the registry's hash (sha256, npm's sha512 `integrity`, go.sum through Go's checksum database, NuGet's sha512, the sha256 in Hackage's index). LuaRocks provides no checksums: each rock must match the sha256 recorded in nami.lock at its first fetch. nami.lock records the version and each file's address and sha256.
- **Sandboxed build, without network.** The build reads only those files and the language from nixpkgs:
  - PyPI: a Python environment for the tool (a venv with nixpkgs' Python), with the wheels installed offline and the package's own programs linked into your profile.
  - npm: node_modules laid out as in the lock; the package's `bin` programs run with nixpkgs' Node.js.
  - crates.io: the crates vendored, `cargo install --locked --offline`.
  - Go: the modules served to `go install` as a local proxy, built without cgo (`CGO_ENABLED=0`).
  - RubyGems: `gem install --local` of every gem, with programs wrapped to find their gems.
  - NuGet: `dotnet tool install` from a folder with only that package, with the .NET SDK of the version the tool is built for. Its commands run on nixpkgs' .NET runtime of that version. A tool built only for a .NET older than nixpkgs has runs on the oldest newer one.
  - Hackage: cabal's only repository is a folder of the tarballs, each with its .cabal revision in place of its own .cabal file. `cabal install` builds them with every version and flag fixed by the plan. nami.lock keeps the flags after a `#` on each tarball's address, so the build needs no index. The programs keep the data files their packages install; the libraries' code is not kept.
  - LuaRocks: the rocks are served as a local LuaRocks server, and `luarocks install` installs them offline into the tool's own tree. A rock available only as a rockspec is built from the source archive the rockspec names. One whose source is a git repository is not installed.
- **Prebuilt programs.** Wheels and npm packages can contain compiled programs and libraries. nami patches them to use nixpkgs' libraries. If a required library is not found, nothing is installed and nami names it.
- **Alternatives in nixpkgs.** When nixpkgs has the program too, the install prints its name there: Hackage's hlint is `hlint`, NuGet's csharpier is `csharpier`. `nami install hlint` installs it without a build.

## Confirmation

If the registry's code runs during the build, `nami install` lists what runs and asks. The default answer is No.

| Registry | Asks | Code that runs |
|---|---|---|
| crates.io | Always | The crates' build scripts (`build.rs`) and macros. |
| RubyGems | For a gem with a native extension | Its `extconf.rb` and Makefile. |
| Hackage | Always | The packages' Template Haskell; Setup.hs with `build-type: Custom`; the configure script with `build-type: Configure`. |
| LuaRocks | For a rock that builds with make, cmake, commands or a build backend of its own (its rockspec's `build.type`), or that has install hooks | The rock's build and hooks. |

```text
ripgrep 16.0.0 · from crates.io · 59 packages
Built here from its source, not reviewed by nami.
Effects
  compiles 59 crates with cargo in nami's build sandbox (no network): their build scripts (build.rs) and macros run there
  every file pinned by its sha256 in nami.lock
Goes into user.nami
Build and install ripgrep? [y/N]
```

All of these run in nami's build sandbox, without network or files outside the build. Without a terminal nothing is installed, and nami prints the `nami install --yes crates:ripgrep#approved=<version>` that installs the version it showed.

nami does not ask for PyPI, npm, Go and NuGet, or for a rock with LuaRocks' builtin build type, because none of the registry's code runs during the build:

- **PyPI: wheels only.** A package available only as source code (an sdist) would run its build code even to be resolved. nami names the package and does not install it.
- **npm: no install scripts.** nami never runs npm's `preinstall`, `install` and `postinstall` scripts (`--ignore-scripts`). When a package has one, the install prints a message. A tool that needs its script, for example to download a binary, may not work.
- **Go:** no code runs during the build.
- **NuGet:** a tool's package contains assemblies, which `dotnet tool install` copies. nami installs tools that run on the .NET runtime. A tool with a package per platform, or with a native program as its command, is not supported.
- **LuaRocks' builtin build type:** Lua files are copied and C modules are compiled with the C compiler. No code of the rock runs.

## Offline copies

With `keep`, every file is kept by its sha256, so `nami apply --locked` builds the same versions again when the registries are unreachable. See [Reproducible setups](keep.md).

## Updates

`nami upgrade`, or `nami apply --upgrade`, resolves each tool again to the newest version that matches the file's constraint and records it in nami.lock. A plain `nami apply` uses the versions in nami.lock.

## Supported systems

Linux on x86_64 and aarch64, and macOS, in the Mac's own sandbox. A program published ready-built for macOS, such as ruff's wheel or esbuild's npm package, is installed unmodified.

The nami app does not install these tools: use `nami install`, or add them to your file.
