# Programs from GitHub, GitLab and Forgejo releases

## Install a program

```sh
nami install github:sharkdp/bat
nami install gitlab:gitlab-org/cli
nami install forgejo:codeberg.org/mergiraf/mergiraf
```

`~/.config/nami/user.nami`

```diff
  from nixpkgs import ripgrep
+ from github import sharkdp/bat
+ from gitlab import gitlab-org/cli as glab
+ from forgejo import codeberg.org/mergiraf/mergiraf

  user ada {
    packages {
      ripgrep
+     bat
+     glab 1.50
+     mergiraf
    }
  }
```

| Source | Import | Command line |
|---|---|---|
| GitHub | `from github import owner/repo` | `github:owner/repo` |
| GitLab (gitlab.com) | `from gitlab import group/project` | `gitlab:group/project` |
| Forgejo (Codeberg and any other server) | `from forgejo import server/owner/repo` | `forgejo:server/owner/repo` |

The name in the file is the repository's name. `as` changes it. A Forgejo address always starts with its server. GitLab groups can be nested: `gitlab:group/subgroup/project`.

Without a version, nami installs the newest release that is not a prerelease. A version selects the newest release that matches it by its parts: `glab 1.50` matches 1.50.0 and 1.50.2, not 1.500. On the command line, the version follows an `@`: `github:sharkdp/bat@0.27`. A prerelease is installed only when its whole version is given: `bat 1.0.0-rc.1`.

## Releases and packages in a repository

`github:owner/repo` with nothing after it is the repository's releases. Anything after the repository is something in it:

| Address | Meaning |
|---|---|
| `github:sharkdp/bat` | The program in the newest release. |
| `github:ada/nami-packages/packages/syncthing` | A [community package](packages.md#install-a-community-package). In a file: `from github.com/ada/nami-packages import syncthing`. |
| `github:acme/tools#greet` | A [package that a project provides](projects.md#provide-packages), or one in its [`flake.nix`](packages.md#packages-from-a-flake). In a file: `from github.com/acme/tools import greet`. |

If one form is used in place of another, the error shows the other form.

In earlier versions, `github:owner/repo` alone was the package that the repository's `project.nami` or `flake.nix` defines. Where `nami.lock` has it at a commit, it remains that package, and nami prints a message. Write it with its name: `github:owner/repo#<name>`.

## File selection

A release has files for several systems. nami selects one by name:

1. The operating system and processor must match.
2. Files with the fewest additional words come first: `bun-linux-x64.zip` before `bun-linux-x64-baseline.zip`.
3. On Linux, musl and static builds come before glibc builds, because they need no libraries.
4. Archives come before single files, because they can contain manual pages and completions.

Checksums, signatures, SBOMs, source code, debug symbols, `.deb`, `.rpm`, `.apk`, `.msi`, `.pkg`, `.dmg` and AppImage files are never selected.

If no file matches, or several match equally, nothing is installed. The error lists the files. On Linux it also prints a [package file](packages.md#follow-the-newest-release) that names one, ready to edit.

nami reads tar archives (gzip, xz, zstd, bzip2), zip archives, single compressed files and plain programs. It links the programs in the archive's `bin`, or else those nearest its top level, into your profile, with their manual pages and their bash, zsh and fish completions.

`nami info github:sharkdp/bat` shows the release, the selected file and its verification. `nami versions github:sharkdp/bat` lists the releases.

## Libraries

A static program is installed unmodified. A program linked against a distribution's libraries is patched in nami's build sandbox to use nixpkgs' loader and libraries, so it runs on every distribution, including those with musl. If nixpkgs does not have a library, nothing is installed and nami names it.

A program that needs musl's shared libraries, such as Bun's musl build, is replaced by the same release's glibc build.

On a Mac, the program is installed unmodified. On Apple silicon, a program without a signature is signed ad hoc, because macOS runs only signed code.

No code from the download runs during the installation.

## Verification

Each download is checked against a SHA-256 before it is unpacked. nami prints where the SHA-256 comes from and records it in `nami.lock`:

| `by` in nami.lock | Source of the SHA-256 | What it detects |
|---|---|---|
| `github` | GitHub computes it when the file is uploaded. | A download that differs from the uploaded file. |
| A file name, such as `checksums.txt` | A checksum file in the same release. | A download that differs from the one the project listed. |
| `first download` | The release publishes none. nami computes it from the first download. | A change after the first download. |

GitLab and Forgejo do not provide a SHA-256 of their own, so their releases use the second or third method. None of these methods verifies who built the file: anyone who can publish a release in the repository can publish its checksums. nami does not check signature files or GitHub's artifact attestations.

## Pins and updates

`nami.lock` records the release, and the address and SHA-256 of its file for each system that has one:

```json
"releases": {
  "github:sharkdp/bat": {
    "tag": "v0.27.0",
    "version": "0.27.0",
    "files": {
      "aarch64-darwin": {
        "url": "https://github.com/sharkdp/bat/releases/download/v0.27.0/bat-v0.27.0-aarch64-apple-darwin.tar.gz",
        "sha256": "3bd50d70e1a2c52c57b4ffaaee3113595ec970604bf1b4e2e0992e3e1752c23b",
        "by": "github"
      }
    }
  }
}
```

The same `nami.lock` therefore installs the same release on x86_64 and ARM Linux and on Macs. A file without a published SHA-256 is pinned only for the systems that have downloaded it.

- `nami apply` installs the pinned release. It looks up a release only when none is pinned.
- `nami apply --locked` never looks up a release.
- `nami upgrade` moves the pin to the newest release that matches the file. If that release has no file for this computer, or the forge cannot be reached, the pin is unchanged and nami prints a message.
- `nami undo` returns to the previous version.
- With [`keep`](keep.md), every download is kept by its SHA-256.

## Lookup limits

GitHub allows 60 API lookups an hour from one address without an account. nami uses no token. It finds the newest release through `github.com/<owner>/<repo>/releases/latest`, which does not count, and uses the API once per release for the list of files. When the limit is reached, nami reads the list from the release's page and the versions from the repository's git tags instead. `nami search` and `nami versions` need the API: at the limit, the error says when it ends.

## Search

```sh
nami search markdown --source github
nami search markdown --source gitlab
nami search markdown --source forgejo
```

These use the search of github.com, gitlab.com and codeberg.org, sorted by stars. The results are repositories. Not all of them publish programs in their releases.
