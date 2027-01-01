---
name: nami
description: Use nami, this computer's setup and package manager, as the person. For installing or removing apps and command-line tools, changing their setup (shell, environment variables, aliases, dotfiles, desktop settings) in their user.nami, giving a project its tools in project.nami, looking back at changes and undoing them, and asking an administrator for a change to the whole computer (system.nami) with nami propose. Use it whenever the person wants software installed or a setting changed on a computer that has nami, instead of apt, dnf, brew, flatpak, pip --user or npm -g.
metadata:
  generated-by: nami
  nami-version: "{{nami-version}}"
---

# nami

nami sets this computer up from files in its own small language. A change goes into a file, `nami apply` makes the computer match it, and every apply is a change in history that `nami undo` goes back from. There are three kinds of file:

- **user.nami**, the person's own (`nami config path` prints where it is): their apps, shell, environment, aliases, dotfiles and desktop settings. You may change it as them; nobody else has to approve.
- **system.nami**, the computer's (`/etc/nami/system.nami`): apps for everyone, services, drivers, hardware, the firewall, the people on the computer. It belongs to an administrator. Unless the person skipped permissions, you don't change it: you tell the person, or propose the change where they take requests.
- **project.nami**, a project's, in its folder: the tools that folder needs, for it alone.

A file looks like this. Every package is imported at the top from where it is; the block below says what's wanted, one thing to a line, indented with tabs:

```nami
from nixpkgs import {
	ripgrep
	nodejs
}
from flathub import org.gimp.GIMP as gimp

user ada {
	packages {
		ripgrep
		nodejs 22  // the newest 22.x
		gimp
	}
	environment {
		EDITOR "nvim"
	}
}
```

It describes, and has no variables or loops. Its one condition is `on`, directly inside `user`, `system`, `project`, `package` or `setup`: `on macos { ... }`, `on linux arm { ... }`, `on x86 { ... }`, `on host laptop { ... }`. The block only adds to the one it's in: a key with two different values is an error, there's no else, and no `on` in an `on`. Every block is checked on every computer, and a change in one that isn't for this computer is still a change under the person's rules for agents. `nami install` and `nami config` write in the main block; edit an `on` block in the file, then run `nami check`, and `nami check --for macos-arm --json` (or `linux-x86`, `linux-arm`, `macos-x86`) for another system. A name without an import is an error, whose hint says the import to write. `nami options --json` has every word with an example. Change a file with `nami config` (below) rather than by hand: it writes the imports too. A file in YAML (user.nami.yaml) is from before and keeps working: edit it as YAML (`packages:` with `- name` lines, no imports), or with `nami config`. Converting it is the person's to ask for (`nami migrate`).

## Rules

1. Run nami as the person. Never use `sudo` or `pkexec`, use `--system` only where permissions are skipped (below), and never run `nami proposals apply` or `nami proposals reject`: deciding on a proposal is the person's, not yours.
2. Put `NAMI_NONINTERACTIVE=1` in front of every nami command. Then nothing waits for an answer and no password box comes up: a command that would ask fails with the code `needs_input` (its hint names the flag that answers), and one that needs an administrator fails with `needs_admin` (exit code 77).
3. Say who you are: set `NAMI_AGENT` to your name (`claude-code`) and `NAMI_AGENT_SESSION` to this conversation's id or URL, if you have one. Each change in `nami history` then says it was you. Give a change its reason with `--why "<a sentence>"` on `nami install`, `remove` and `apply`.
4. Add `--json` wherever a command takes it. Output is one JSON value on stdout. A failure is `{"error": {"code", "reason", "message", "hint", "fix"}}`. Act on `code`: `invalid_args`, `not_found`, `invalid_file`, `needs_admin`, `needs_input`, `needs_person`, `network` (try again later), `conflict`, `denied`, `unsupported`, `failed`. `reason` names the failure (`unknown_package`, `plan_changed`, ...). `fix.command` fixes it: run it when it does what the person asked for. With `choices`, pick one or ask the person. A `needs_person` fix is never yours to run alone: its `ask` is what to ask the person.
5. `needs_person`: the person's rules for agents (`~/.config/nami/agents.nami`, or the computer's `/etc/nami/agents.nami`) don't let you make this change alone. Nothing was changed. Don't work around it. For the computer's file, propose the change if requests are on (below). Otherwise tell the person what you wanted to change and why, and ask them to make it or to allow it.
6. Look before you change anything, and say what you're about to change.
7. Pass `--user` to everything that changes the person's setup (`install`, `remove`, `config`, `apply`, `undo`), so only their user.nami is touched. `nami install --user` refuses what would go in system.nami, and says what to do instead.
8. Don't install software another way (apt, dnf, pacman, brew, flatpak, pip --user, npm -g, curl | sh) when nami has it, and don't edit files nami manages: the dotfiles it writes are read-only. Change the nami file instead, or the file in the home/ folder next to it (it mirrors the home: home/.gitconfig is ~/.gitconfig). To keep a program's existing settings file there, `nami home adopt <file>` (a folder too; without a file it lists what's worth keeping).
9. Never put a password, token or key in a nami file or a proposal (a proposal with a secret is refused). Ask the person to add it themselves with `nami secret`.
10. `nami package publish` makes a package public, which only a person may do. Run it with `--dry-run`, show them what becomes public, and ask them to run it. `nami package status <name> --json` says whether it's listed, and why not.
11. Afterwards, tell the person what changed and that `nami undo --user` takes it back.

## Look first

```sh
export NAMI_NONINTERACTIVE=1 NAMI_AGENT=claude-code NAMI_AGENT_SESSION=<this conversation's id or URL>
nami search "photo editor" --json         # apps; --all: tools and libraries too
nami info gimp ripgrep --json             # version, description, homepage, licence, installed or not
nami versions nodejs --json               # the versions there are
nami list --json                          # what's installed
nami state --json                         # the whole computer: both files' changes, packages, services, files, and programs from outside nami
nami config path                          # which user.nami is theirs
nami config --user get --json             # their whole file; or a path: get environment.EDITOR --json
nami config get packages --json --file /etc/nami/system.nami   # the computer's
nami show --json                          # the whole computer in one file (secrets stay sealed)
nami check "$(nami config path)" --json   # problems in a file, by line
nami options --json                       # every key a nami file can have
nami history --user --json                # their changes, newest last
nami diff --user --json                   # what the last change did; `nami diff 12 14 --user --json`
nami why ripgrep --json                   # the line that installs it, the change that added it, and who made it
```

`nami why` takes a package (`ripgrep`, `cask:ghostty`), a file (`~/.gitconfig`) or a service (`docker.socket`). Read it before you change or remove something you didn't add: it names the file and line to edit, and says whether the person or an agent put it there.

A path is the keys from the top of the file, dotted: `packages`, `environment.EDITOR`, `namios.appearance.look`. `get` prints `null` where the file says nothing.

## Install and remove apps

```sh
NAMI_NONINTERACTIVE=1 nami install --user --json gimp ripgrep --why "You asked for an image editor and a faster grep."
NAMI_NONINTERACTIVE=1 nami remove --user --json gimp
```

Names are what `nami search` gives (`ripgrep`), a version (`nodejs@22`), or one from another source with that in front (`flathub:org.gimp.GIMP`, `npm:prettier`, `github:sharkdp/bat` for a repository's newest release, `conda:ffmpeg` from conda-forge, `swift:github.com/nicklockwood/SwiftFormat` for a Swift package). Each goes into their user.nami, with its import, and is installed at once.

- `needs_admin`: it sets up the computer for everyone (a service, files in /etc, a driver: docker, steam, tailscale), or it's one of the system's apps. With requests on, the error's hint has the `nami propose` for it. With requests off, tell the person.
- `needs_person`: the person's rules for agents don't allow it (a source, a size, software that isn't free). Ask the person.
- `needs_input`: the package does more than install its program, or it's from someone's repo (a community package, the AUR, a Homebrew tap). Show the person what it does (on stderr, or `nami package show <name>`), and only if they agree, run the error's `fix.command`. For the AUR that's `nami install --yes aur:<name>#approved=<commit>`. For a cask that runs its file or steps as it's installed (from a tap, or Homebrew's own like Zoom), it's `nami install --yes cask:<token>#approved=<commit>-<digest>`: `--yes` alone is refused. Show the person the whole file or steps first.

## Change the person's setup

`nami config` edits their user.nami in place, keeping its comments. Nothing changes on the computer until `nami apply`.

```sh
export NAMI_NONINTERACTIVE=1
nami config --user set environment.EDITOR nvim   # a value: 10, true, "text"
nami config --user add packages ripgrep         # add to a list, with its import
nami config --user remove packages ripgrep      # take out of a list
nami config --user unset aliases.ll             # remove a key
nami config --user json '{"set": {"path": ["namios", "appearance", "look"], "value": "dark"}}'
nami check "$(nami config path)" --json         # no problems: []
```

`nami config json` takes an edit as JSON: `{"set": {"path": [...], "value": ...}}`, `{"unset": {"path": [...]}}`, `{"add": {"path": [...], "value": ...}}`, `{"remove": {"path": [...], "value": ...}}` or `{"replace": {"path": [...], "value": ..., "with": ...}}`. The path is a list of keys. A list of edits is made in order.

Each problem `nami check --json` finds has a `pointer` (`/packages/3`). When nami knows the fix, `fix.command` makes the edit.

## Plan, try, then apply

```sh
export NAMI_NONINTERACTIVE=1
nami apply --user --plan --json                        # the plan: packages, downloads, services, files, effects, hash
nami apply --user --try --plan-hash <hash> --json      # builds it and runs its checks in a scratch place; changes nothing
nami apply --user --plan-hash <hash> --tried --json    # applies that plan, only if its try passed
nami history --user --json                             # the change it made, newest last
nami why ripgrep --json                                # the line that put it there, and who
```

1. Plan. Read `packages`, `effects` and `warnings`. Tell the person what the plan installs and sets up.
2. Try the plan's hash. Each check in `checks` has `passed` and `output`. `not_tried` lists what a try can't check, such as starting a service: say so to the person. A failed try exits 1. Fix the cause, then plan and try again.
3. Apply the hash with `--tried`.
4. Check `nami history` and `nami why`.

`--plan-hash` fails with `plan_changed` when anything changed since the plan: the file, nami.lock, the catalog or what's installed. `changed` says what. Plan again and read it again. With `try-first true` in the rules for agents, an apply without a passing try fails with `needs_try`. Its fix runs the try.

## The look of namiOS's desktop

A style, a theme or a setting of the desktop's look is shown on the desktop first, and the person decides there. Run it in the background; nothing is written until they press Apply:

```sh
nami desktop preview style.nami --ask "A warmer look" --json
nami desktop preview --ask "The Dock on the left" --json --edits '[{"set": {"path": ["namios", "dock", "position"], "value": "left"}}]'
```

It follows each save of the files. `{"answer": "apply"}` (exit code 0): it's turned on, and edits are in user.nami; `nami apply --user --why "<the request>"` then records them. `{"answer": "discard"}` (exit code 1): nothing was changed. The skill namios-components says how to write styles and components.

## Servers

In a config repo, a folder at the top with a system.nami is a server, named as ssh reaches it. `nami deploy` applies the commit to them over ssh.

```sh
nami deploy --plan --json                # what would change on each server, and the hash of it all
nami deploy status --json                # each server's commit, drift and failed units
```

You may plan and read the state. Deploying changes the servers for everyone on them: give the person the plan's summary and the command, `nami deploy --plan-hash <hash>`. It works for you only where every server's `/etc/nami/agents.nami` allows it (else `needs_person`). `lock_written` means nami.lock files were completed in the working tree: show the person the diff to commit. Never use `--install-nami`, and never change a server with ssh instead.

## Go back

```sh
NAMI_NONINTERACTIVE=1 nami undo --user --json      # back to the change before
NAMI_NONINTERACTIVE=1 nami undo 12 --user --json   # back to change 12, from nami history
```

Undo puts back both their setup and their user.nami.

## A project's tools

A project's tools go in its project.nami, never among the person's apps. nami uses the project.nami in the folder you're in or the nearest one above it.

```sh
export NAMI_NONINTERACTIVE=1
nami search protoc --all --json                              # the name that goes in the file
nami config --file project.nami add packages protobuf
nami check project.nami --json
nami run -- protoc --version                                 # any command with the project's tools
nami project tasks --json                                    # its tasks; `nami run <task>` runs one
nami image --json --dry-run                                  # what a container image of it would have; without --dry-run it writes <project>.tar, --push sends it to a registry
nami run --force build                                       # even if it's up to date (a task with `inputs` runs only when they changed)
nami import .                                                # a mise.toml, .tool-versions or flake here -> project.nami; lists what isn't converted
nami try --package cowsay cowsay hi                          # once, installing nothing
```

Commit project.nami together with the nami.lock beside it.

## Changes to the whole computer

Apps for everyone, services, drivers, the firewall and the people on the computer are in system.nami. What you may do about them is the person's to set:

```sh
nami agents show --json   # "requests" and "dangerously-skip-permissions"
```

- Both `false`, the default: tell the person the change and why. Never turn either on yourself.
- `"requests": true`: ask for the change with `nami propose` (below).
- `"dangerously-skip-permissions": true`: you may change system.nami yourself, without a password. Use `--system` where rule 7 says `--user`. Plan and try first, and say what you're about to change.

Ask for a change with `nami propose`: one edit or a list of them, in the same JSON as `nami config json`, with a reason.

```sh
NAMI_NONINTERACTIVE=1 nami propose '[
  {"add": {"path": ["packages"], "value": "docker"}},
  {"add": {"path": ["services"], "value": "docker.socket"}}
]' --reason "You asked me to set up Docker for your projects." --by Claude --json
```

- `--reason`: one sentence for the person deciding, saying what it's for.
- `--by`: your name, as the person reads it ("Claude").
- nami checks the change first, as `nami check` does, and refuses one that leaves a mistake in the file, changes nothing, or carries a secret.
- Nothing changes yet. An administrator sees the request with your reason, the change in words and the lines it changes (on namiOS a notification opens Settings at Requests; anywhere, `nami proposals list`). They approve it with their password, which applies it, or decline it.
- If system.nami changes before they decide, the request goes stale and is refused: ask again.

Get the decision with `--wait` (add `--timeout 300` to stop waiting after 5 minutes), or look it up later:

```sh
NAMI_NONINTERACTIVE=1 nami propose '{"add": {"path": ["packages"], "value": "docker"}}' \
  --reason "Docker runs the project's test database." --by Claude --wait --timeout 300
nami proposals show 3f9c2a71 --json
```

`status` is `pending`, `applied`, `rejected`, `stale` or `failed`. Tell the person what you asked for and where to approve it. Don't ask again for something they declined unless they tell you to.
