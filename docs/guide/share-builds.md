---
title: "Share builds"
description: "Signing keys, binary caches and catalogs: build a package once and download it on other computers."
---

## Make a signing key

nami downloads most packages ready-built from cache.nixos.org. Your own packages and unfree apps are built on each computer unless a signed binary cache has them.

```sh
nami keygen ada-1
```

```text
ada-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY=
```

The printed line is the public key, which is safe to share. The secret key is stored in `~/.config/nami/keys/`. Back it up and keep it private: anyone with it can sign builds your computers trust.

## Push a build to a cache

`nami push` writes this computer's builds and their dependencies to a folder, compressed and signed.

```sh
nami push ~/cache ./packages/mytool     # a package of your own, built first if needed
nami push ~/cache                       # everything built for your current change
```

```text
✓ Pushed 1 path · to /home/ada/cache
```

Paths from cache.nixos.org are skipped, since other computers download them from there. The folder is a standard Nix binary cache. `--key <name>` selects the signing key when there are several.

## Serve the cache

Any file server or static web host can serve the folder.

```sh
rclone sync ~/cache r2:my-cache     # an object store, or any static web host
```

A shared folder, such as an NFS mount or a USB disk, needs no setup. The host need not be trusted: a computer refuses any path not signed by a key it lists.

Before serving an unfree app from a public host, check its licence. Many allow only the maker to distribute it.

## Use the cache on your other computers

An admin lists the cache in system.nami, with the public key `nami keygen` printed.

```nami file="/etc/nami/system.nami"
from ./packages import mytool

system {
	caches [
		{
			url "https://cache.example.org"
			key "ada-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY="
		}
		{
			url "/mnt/team-cache"  // a folder works too
			key "team-1:Lk8xbQ0n3S7m2y5WvR1cHk9pZt4uJdF6gA8sE0oN2Yc="
		}
	]
	packages {
		mytool  // downloaded, not built
	}
}
```

```text
mytool: downloading from cache instead of building
```

Only an admin can make the computer trust a key: user.nami can use only caches the computer already lists, and project.nami cannot add one.

## Use another catalog

The catalog lists every package nami can install. A computer accepts only a catalog signed by a key it trusts. An admin can change its source.

```sh
sudo nami update --from https://example.org/menu/nixos-unstable --trust cat-1:...
```

| Option | Effect |
|---|---|
| `--from` | Source: a channel or one index file. |
| `--trust` | Adds the key the catalog is signed with. The key is valid for catalogs only, never for nami itself. |
| `--unsigned` | Accepts a catalog without a signature, for one you built yourself. |

Without sudo, each of these asks for an admin's password.

## Sign a catalog you built

A catalog built with `index/build-index.sh` in nami's repository is signed with a key from `nami keygen`.

```sh
nami catalog sign out/ --key cat-1     # writes a .sig next to each index
```

A signed catalog can name binary caches of its own, which nami trusts with it.
