---
title: "Scripts and agents"
description: "Read nami's output as JSON, handle its errors by code, and run it with nobody to answer questions."
---

## Get JSON

Add `--json` to any command whose output a program reads. It prints one JSON value on stdout, and nothing else there.

```sh
nami search ripgrep --json        # [{"attr": "ripgrep", "version": "16.0.0", ...}]
nami list --json                  # what's installed, each "for": "you" or "everyone"
nami status --json                # who you are to nami, your change, the catalog
nami state --json                 # the whole computer, in one document
nami history --json               # every change, to go back to, and who made it
nami why ripgrep --json           # the line that installs it, and the change that added it
nami check user.nami.yaml --json  # problems in a file, by line, each with its fix
nami apply --plan --json          # what an apply would do, with the plan's hash
nami apply --try --json           # the plan's checks, run in a scratch place
```

Commands that only change something, such as `install`, `remove`, `apply`, `undo` and `update`, print `{"ok": true}` when they're done. What they say along the way goes to stderr.

Most other commands take `--json` too: `nami <command> --help` says so.

### The whole computer

`nami state --json` joins what the others say into one document: both setups, and what's installed from outside nami.

```json
{
  "nami": "0.38.0",
  "os": { "name": "Ubuntu 24.04.1 LTS", "system": "x86_64-linux", "nami_os": false },
  "system": {
    "file": "/etc/nami/system.nami.yaml",
    "pending": false,
    "change": 14,
    "made": 1766300000,
    "packages": [{ "entry": "tailscale", "version": "1.92.3", "source": "nixpkgs" }],
    "services": [{ "name": "tailscaled", "unit": "tailscaled.service", "user": false, "enable": true, "state": "active" }],
    "files": [{ "path": "/etc/hosts", "changed": false }]
  },
  "user": {
    "name": "ada",
    "file": "/home/ada/.config/nami/user.nami.yaml",
    "pending": true,
    "change": 31,
    "made": 1766386400,
    "by": { "agent": "claude-code", "person": "ada", "why": "ripgrep for the search task" },
    "packages": [{ "entry": "pypi:ruff", "version": "0.17.8", "source": "pypi" }],
    "services": [],
    "files": [{ "path": "~/.gitconfig" }]
  },
  "outside": [{ "name": "htop", "by": "apt", "version": "3.3.0-4build2", "entries": ["htop"], "remove": "sudo apt remove htop" }]
}
```

| Key | What it says |
|---|---|
| `system`, `user` | A setup, or `null` when there's none. Run with `sudo`, there's no `user`. |
| `pending` | The file has changes that aren't applied yet. |
| `change`, `made`, `by` | The change in use, when it was made (seconds since 1970) and who made it. |
| `services[].state` | As systemd says now: `active`, `failed`, `inactive`. |
| `files[].changed` | An `/etc` file of nami's that was edited by hand since. |
| `outside` | Programs installed without nami: by `apt`, `pip`, `pipx`, `uv`, `npm`, `cargo` or `brew`. `entries` is what installs each with nami, empty when nami's sources don't have it. [`nami adopt`](changes.md#bring-in-programs-installed-outside-nami) brings them in. |

## Plan, then apply

An agent changes a computer in five steps. Each step's output is data.

1. `nami apply --plan --json` makes the plan. Nothing changes.
2. Read it: `packages`, `effects` and `warnings`. Tell the person what it does.
3. `nami apply --try --plan-hash <hash> --json` builds the plan and runs its checks in a scratch place. Nothing changes. See [Try a plan](#try-a-plan).
4. `nami apply --plan-hash <hash> --tried --json` applies that plan, and only that plan. With `--tried`, only if its try passed.
5. `nami history --json` shows the change it made. `nami why <package> --json` says what put it there. `nami undo` takes it back.

```sh
export NAMI_NONINTERACTIVE=1
nami apply --plan --json > plan.json
hash=$(jq -r .hash plan.json)
nami apply --try --plan-hash "$hash" --json > tried.json
nami apply --plan-hash "$hash" --tried --json
nami history --json
```

```json
{
  "file": "/home/ada/.config/nami/user.nami.yaml",
  "scope": "user",
  "changes": true,
  "hash": "1143d33f4103f173bdea4c7350be0f1e3aded012961bbdde65f9a6a59991e735",
  "packages": {
    "add": [
      {
        "entry": "jq",
        "name": "jq-1.8.2",
        "version": "1.8.2",
        "source": "nixpkgs",
        "file": "/home/ada/.config/nami/user.nami.yaml",
        "paths": [
          "/nix/store/0vvpq4547vfdln9nqsxvk8fmhvjl72np-jq-1.8.2-bin"
        ]
      }
    ],
    "remove": [],
    "change": []
  },
  "downloads": {
    "count": 7,
    "bytes": 39443976
  },
  "builds": [],
  "services": [],
  "files": [],
  "effects": [
    {
      "file": "/home/ada/.config/nami/user.nami.yaml",
      "text": "shell init (bash): alias ll='ls -l'",
      "kind": "shell",
      "shells": [
        "bash"
      ],
      "lines": {
        "bash": "alias ll='ls -l'"
      }
    }
  ],
  "warnings": [],
  "inputs": {
    "files": {
      "/home/ada/.config/nami/user.nami.yaml": "8d02cd5100c3a53bc91040d70f150423850a65f4b5df9b31523953d16957a677"
    },
    "lock": "",
    "catalog": "/i.xz f791a1a1a84d986e0aeecad573d2ca6f3e1d6f056952bc59a420002e10d67bd4",
    "installed": {}
  }
}
```

| Field | What it holds |
|---|---|
| `file`, `scope` | The file it applies, and whose it is: `user` or `system`. |
| `changes` | Whether applying it changes anything. |
| `hash` | What `--plan-hash` takes. Its first 12 characters are enough. |
| `packages` | `add`, `remove` and `change`. Each has its `entry` as the file lists it, its store `name`, its `version` (`from` and `to` for a change), its `source` and the `file` that lists it. |
| `downloads` | How many store paths it downloads, and their size unpacked in `bytes`. |
| `builds` | The store paths no binary cache has. They're built on this computer. |
| `services` | Each step for the services: `start web.service`, `write /etc/systemd/system/web.service`. |
| `files` | The files in /etc it writes or removes. |
| `effects` | What the files and the new packages set up: units, files with their modes and owners, shell lines, groups, setuid programs, login rules. Each has its `kind`, the `file` and `package` it comes from, and nami's `text` for it. |
| `warnings` | What it leaves out, each in the shape `nami check --json` uses. |
| `inputs` | What the hash covers besides the steps: each file read, nami.lock, the catalog and what's installed now. |

The hash covers everything that decides the change: the files' text, nami.lock, the catalog, what's installed, the store paths it installs, the services' steps and the effects. Downloads and builds aren't in it. When any of the rest changes, `--plan-hash` changes nothing and fails with `plan_changed`:

```json
{
  "error": {
    "changed": [
      "user.nami.yaml changed",
      "now also adds tree"
    ],
    "code": "conflict",
    "fix": {
      "command": "nami apply --plan-hash 2c3d8f2145553b0608e3d86ae67749e1ef555cf151052749c04254f82007681c",
      "description": "Read the new plan, then apply it"
    },
    "hash": "2c3d8f2145553b0608e3d86ae67749e1ef555cf151052749c04254f82007681c",
    "hint": "Look at the plan again (`nami apply --plan --json`), then apply its hash: 2c3d8f2145553b0608e3d86ae67749e1ef555cf151052749c04254f82007681c",
    "message": "the plan changed since you looked: user.nami.yaml changed; now also adds tree; nothing was changed",
    "reason": "plan_changed"
  }
}
```

For the computer's file, add `--system`: `nami apply --system --plan --json`, then `nami apply --system --plan-hash <hash>`. An administrator runs both through nami's daemon, without sudo. On namiOS, `--plan` covers each person's user.nami.yaml. The system's file there is the whole system: `--dry-run` shows what changes.

## Try a plan

`nami apply --try` proves a change works before it touches your setup. It makes the plan and fetches or builds its packages into nami's store. Store paths are named by their content, so having them changes nothing. Then it puts the result together in a scratch place in nami's cache:

- a scratch profile, with the programs of every package the result has
- a scratch home, with a copy of only the files the plan writes

It runs the plan's checks there, then deletes the scratch place. Your profile, home, services and history stay the same. With `--plan-hash`, it tries only the plan with that hash, and fails with `plan_changed` otherwise.

The checks:

| Kind | What's checked |
|---|---|
| `program` | Each new or changed package's program starts with `--version`, then `--help`, without a missing library. Its main program, else the one of its name, else its first three. |
| `package` | Each check in the package's `checks.nami.yaml`: its folder's, its community repo's, or nami's own for a catalog name. Its `run` output must match `expect`. |
| `unit` | Each new or changed unit file passes `systemd-analyze verify` (`--user` for yours), where systemd-analyze is installed. |
| `file` | Each file the plan writes reads in its format: JSON, TOML, YAML, KDL, or shell (`bash -n`). Files in /etc too. |

With bubblewrap, the checks run in its sandbox: no network, the store read-only, the scratch profile first on `PATH`, the scratch home as `HOME`. Where user namespaces are turned off, they run in the scratch place without it. `ran_in` says which: `sandbox` or `scratch`.

```sh
nami apply --try --plan-hash 8a4f8e8623e0 --json
```

```json
{
  "hash": "8a4f8e8623e04f4b2a471324d6ff0ec507e8be103c1fd328efc53468bd059963",
  "file": "/home/ada/.config/nami/user.nami.yaml",
  "scope": "user",
  "passed": true,
  "ran_in": "sandbox",
  "checks": [
    {
      "kind": "program",
      "name": "rg starts",
      "package": "ripgrep",
      "command": "rg --version",
      "passed": true,
      "output": "ripgrep 16.0.0\n\nfeatures:+pcre2\nsimd(compile):+SSE2,-SSSE3,-AVX2\nsimd(runtime):+SSE2,+SSSE3,+AVX2\n\nPCRE2 10.45 is available (JIT is available)"
    }
  ],
  "not_tried": [],
  "at": 1797204773
}
```

| Field | What it holds |
|---|---|
| `hash` | The plan it tried: what `--plan-hash` takes. |
| `file`, `scope` | The file, and whose it is: `user` or `system`. |
| `passed` | Every check passed. |
| `ran_in` | `sandbox` or `scratch`. |
| `checks` | Each check: its `kind`, `name`, the `package` or `file` it's for, the `command` and `expect`, `passed`, and `output`: what it printed (at most 300 characters), or why it failed. |
| `not_tried` | What the plan does that a try can't check, each with `what` and `why`. |
| `at` | When it ran, in seconds since 1970. |

A failed try exits with `1`:

```sh
nami apply --try --json
```

```json
{
  "hash": "a093e9f358fc59580dd9bd4e825abbd62d6a2c8323bb40278f7695de3c90321d",
  "file": "/home/ada/.config/nami/user.nami.yaml",
  "scope": "user",
  "passed": false,
  "ran_in": "sandbox",
  "checks": [
    {
      "kind": "program",
      "name": "broken starts",
      "package": "/home/ada/.config/nami/packages/broken",
      "command": "broken --help",
      "passed": false,
      "output": "a library is missing: /nix/store/5g32x913c0qnv9hp27y72q6xycyd8sdq-broken-1.0/bin/broken: error while loading shared libraries: libnami-missing.so.1: cannot open shared object file: No such file or directory"
    }
  ],
  "not_tried": [],
  "at": 1797205594
}
```

A try leaves out what it can't do without changing the computer. Each is in `not_tried`, never counted as passed:

- starting, stopping or writing a service
- writing a file in /etc (its content is still read in its format)
- groups, and settings that take effect as the change applies
- packages from Flathub, Homebrew casks and formulae, the App Store and bundles: they install only as the change applies
- the checks of a package that sets up the computer (services, files, groups): they need a computer it has set up
- a home file with a secret, and a file in a format nami doesn't read

For the computer's file, add `--system`: `nami apply --system --try --json`. Its packages, their checks and its files' formats are tried the same way. Its services and /etc steps are in `not_tried`.

Each try is kept beside the plans, by the plan's hash. `nami apply --plan-hash <hash> --tried` applies only if the try of that plan passed. Else nothing changes and it fails with `needs_try`, or with `try_failed` and the checks in `failed`. With `try-first: true` in [agents.nami.yaml](agents.md#try-before-it-applies), every apply by an agent needs a passing try.

## Handle errors

With `--json`, a command that fails prints an error object on stdout. Its plain message goes to stderr as always:

```json
{
  "error": {
    "choices": [
      {
        "command": "nami install --user igrep --json",
        "description": "Use igrep instead of rigrep"
      },
      {
        "command": "nami install --user ripgrep --json",
        "description": "Use ripgrep instead of rigrep"
      },
      {
        "command": "nami install --user bingrep --json",
        "description": "Use bingrep instead of rigrep"
      }
    ],
    "code": "not_found",
    "fix": {
      "command": "nami install --user igrep --json",
      "description": "Use igrep instead of rigrep"
    },
    "hint": "did you mean `igrep` or `ripgrep` or `bingrep`?",
    "message": "rigrep isn't in the catalog; nothing was changed",
    "reason": "unknown_package"
  }
}
```

An agent the rules for agents don't allow gets `needs_person`. Its fix is what to ask the person:

```json
{
  "error": {
    "code": "needs_person",
    "fix": {
      "ask": "May I install hello?",
      "description": "Ask the person to make the change, or to allow it in their agents.nami.yaml"
    },
    "hint": "Ask the person to make the change, or to allow it with `allow:` or `sources:` in /home/ada/.config/nami/agents.nami.yaml.",
    "message": "claude-code may not do this without a person: install hello. Nothing was changed",
    "reason": "agent_not_allowed"
  }
}
```

| Field | What it holds |
|---|---|
| `code` | The kind of failure. Match on it. |
| `reason` | Which failure of that kind it is, when nami knows. |
| `message` | For people. It may change. |
| `hint` | What to do, when there's something to suggest. |
| `file`, `line`, `pointer` | Where a problem in a nami file is. `pointer` is a JSON Pointer into the file: `/packages/3`. |
| `fix` | A fix nami knows: `description`, and the `command` that makes it. A fix that edits a file also has the `file` and the `patch`, the edit `nami config json` takes. |
| `choices` | More than one fix: pick one, or ask the person. `fix` is the first. |
| `problems` | Every problem in the file, for `invalid_file`. |
| `changed` | What changed since the plan, for `plan_changed`. |
| `hash` | The plan's hash, for `plan_changed`, `needs_try` and `try_failed`. |
| `failed` | The checks that failed, for `try_failed`. |

The codes stay the same from one nami to the next:

| Code | What happened |
|---|---|
| `invalid_args` | The command line or a value on it is wrong. |
| `not_found` | A package, file, change, window, network or page isn't there. |
| `invalid_file` | A nami file has an error in it. `nami check` lists them by line. |
| `needs_admin` | It changes the computer for everyone: an administrator's password is needed. |
| `needs_input` | It would ask a question and nobody can answer. Pass the answer as a flag. |
| `needs_person` | An agent may not make this change without a person ([agents.nami.yaml](agents.md#what-an-agent-may-change)). Nothing was changed. Propose it, or ask the person. |
| `network` | No connection, or a download failed. Trying again later may work. |
| `conflict` | Something else is changing it, it changed meanwhile, or it already exists. |
| `denied` | Refused: a wrong password, or not allowed. |
| `not_running` | The namiOS desktop isn't running in this session. |
| `unsupported` | Not on this computer: no hardware for it, or not namiOS. |
| `failed` | Anything else. |

The reasons stay the same too:

| Reason | Code | What happened | The fix |
|---|---|---|---|
| `unknown_package` | `not_found` | A package name the catalog doesn't have. | The command again with the closest name. `choices` has the others. |
| `ambiguous_name` | `invalid_args` | A name that is more than one package. | One choice for each package. |
| `needs_approval` | `needs_input` | A community package, an AUR package, a tap's cask or a package built from a registry's code. It asks before it's installed. | The install of the commit or version shown, with `--yes`. Read what it does on stderr first. |
| `needs_try` | `denied` | `--tried`, or `try-first: true` for an agent, and that plan wasn't tried. | The try of that plan. For an agent's install or removal, the plan to make after `nami config` makes the change. |
| `try_failed` | `denied` | `--tried`, or `try-first: true` for an agent, and that plan's try failed. `failed` names the checks. | None. Change the setup, then plan and try again. |
| `plan_changed` | `conflict` | The plan isn't the one with that hash any more. | `--plan-hash` with the new hash. Read the new plan first. |
| `not_admin` | `needs_admin` | It changes system.nami.yaml, which only an administrator changes. | The `nami propose` that asks an administrator for it. |
| `agent_not_allowed` | `needs_person` | The rules for agents don't allow this change without a person. | For system.nami.yaml, the `nami propose` that asks an administrator. Else `ask`: what to ask the person. Never run it alone. |
| `unknown_key` | `invalid_file` | A key nami doesn't know. | The edit that renames it to the closest key. |
| `unfree_blocked` | `denied` | A package that isn't free software, where the file says `unfree: false`. | The edit that takes it out, or the one that takes out `unfree: false`. |
| `invalid_file` | `invalid_file` | A nami file has problems. | The first problem's fix. |
| `invalid_value` | `invalid_file` | A wrong value, a value of the wrong kind, or YAML that doesn't read. | None. `hint` says what's expected. |
| `went_back` | `failed` | The change was made, then a service it started failed or the network went, so nami went back to the change before. `failed` names the services, `went_back_to` the change. The file is as written. | None. Read the service's log, fix the file, apply again. |

The exit code says the same, with or without `--json`:

| Exit code | Code |
|---|---|
| `0` | It worked. |
| `1` | `failed` |
| `2` | `invalid_args` |
| `3` | `not_found` |
| `4` | `invalid_file` (and `nami check` with an error) |
| `5` | `needs_input` |
| `6` | `conflict` |
| `7` | `denied` |
| `8` | `not_running` |
| `9` | `unsupported` |
| `75` | `network`: try again later |
| `77` | `needs_admin` or `needs_person` |

## Check a file

`nami check --json` lists a file's problems. Each has the fields the app reads (`line`, `column`, `severity`, `message`, `hint`), and the `reason`, `file`, `pointer`, `fix` and `choices` an error has:

```json
[
  {
    "choices": [
      {
        "command": "nami config --user json '{\"replace\":{\"path\":[\"packages\"],\"value\":\"treee\",\"with\":\"tree\"}}'",
        "description": "Replace treee with tree",
        "file": "/home/ada/.config/nami/user.nami.yaml",
        "patch": {
          "replace": {
            "path": [
              "packages"
            ],
            "value": "treee",
            "with": "tree"
          }
        }
      },
      {
        "command": "nami config --user json '{\"replace\":{\"path\":[\"packages\"],\"value\":\"treee\",\"with\":\"creek\"}}'",
        "description": "Replace treee with creek",
        "file": "/home/ada/.config/nami/user.nami.yaml",
        "patch": {
          "replace": {
            "path": [
              "packages"
            ],
            "value": "treee",
            "with": "creek"
          }
        }
      },
      {
        "command": "nami config --user json '{\"replace\":{\"path\":[\"packages\"],\"value\":\"treee\",\"with\":\"creep\"}}'",
        "description": "Replace treee with creep",
        "file": "/home/ada/.config/nami/user.nami.yaml",
        "patch": {
          "replace": {
            "path": [
              "packages"
            ],
            "value": "treee",
            "with": "creep"
          }
        }
      }
    ],
    "column": 0,
    "file": "/home/ada/.config/nami/user.nami.yaml",
    "fix": {
      "command": "nami config --user json '{\"replace\":{\"path\":[\"packages\"],\"value\":\"treee\",\"with\":\"tree\"}}'",
      "description": "Replace treee with tree",
      "file": "/home/ada/.config/nami/user.nami.yaml",
      "patch": {
        "replace": {
          "path": [
            "packages"
          ],
          "value": "treee",
          "with": "tree"
        }
      }
    },
    "hint": "did you mean `tree` or `creek` or `creep`?",
    "line": 4,
    "message": "treee isn't in the catalog",
    "pointer": "/packages/1",
    "reason": "unknown_package",
    "severity": "error"
  }
]
```

The diagnostics' reasons are `unknown_package`, `unknown_key`, `unfree_blocked` and `invalid_value` for errors, `warning` and `note` for the rest. Run `fix.command`, or pass `fix.patch` to `nami config --file <file> json`. The edit keeps the file's comments.

## Run with nobody to answer

Set `NAMI_NONINTERACTIVE=1` and nothing waits for an answer, in the terminal or in a window. A command that would ask fails with `needs_input`, and its hint names the flag that answers it:

```sh
export NAMI_NONINTERACTIVE=1
nami report                       # needs_input: pass --message "..."
nami report --message "It froze"  # needs_input: pass --yes
```

Without a terminal, nami asks nothing in one either, but a change to the computer's file can still bring up a password box on the desktop. With `NAMI_NONINTERACTIVE` set, no box comes up: the command fails with `needs_admin`, unless an administrator's password was given in the last few minutes.


## Tell your agent about nami

`nami skill install` gives Claude Code nami's skill, which tells it how to use nami as you and to ask before it changes the computer. See [Agents](agents.md).

`nami new <folder> --from <starter>` writes an `AGENTS.md` next to `project.nami.yaml`. It tells coding agents how to run the project's tasks, add a tool, and read nami's JSON. A file that's already there is kept.

For an overview of nami to give a language model, see [/llms.txt](https://namios.dev/llms.txt).
