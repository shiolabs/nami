# Scripts and agents

## JSON output

`--json` prints one JSON value on stdout and nothing else.

```sh
nami search ripgrep --json        # [{"attr": "ripgrep", "version": "16.0.0", ...}]
nami list --json                  # what's installed, each "for": "you" or "everyone"
nami status --json                # who you are to nami, your change, the catalog
nami state --json                 # the whole computer, in one document
nami history --json               # every change, to go back to, and who made it
nami why ripgrep --json           # the line that installs it, and the change that added it
nami check user.nami --json  # problems in a file, by line, each with its fix
nami apply --plan --json          # what an apply would do, with the plan's hash
nami apply --try --json           # the plan's checks, run in a scratch place
```

Commands that only make a change, such as `install`, `remove`, `apply`, `undo` and `update`, print `{"ok": true}` on success. Progress messages go to stderr.

Most other commands accept `--json`. `nami <command> --help` lists it where supported.

### System state

`nami state --json` prints one document with both scopes and the programs installed outside nami.

```json
{
  "nami": "0.38.0",
  "os": { "name": "Ubuntu 24.04.1 LTS", "system": "x86_64-linux", "nami_os": false },
  "system": {
    "file": "/etc/nami/system.nami",
    "pending": false,
    "change": 14,
    "made": 1766300000,
    "packages": [{ "entry": "tailscale", "version": "1.92.3", "source": "nixpkgs" }],
    "services": [{ "name": "tailscaled", "unit": "tailscaled.service", "user": false, "enable": true, "state": "active" }],
    "files": [{ "path": "/etc/hosts", "changed": false }]
  },
  "user": {
    "name": "ada",
    "file": "/home/ada/.config/nami/user.nami",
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

| Key | Value |
|---|---|
| `system`, `user` | The state of a scope, or `null` if it has none. Under `sudo`, `user` is absent. |
| `pending` | The file has unapplied edits. |
| `change`, `made`, `by` | The current generation (`change` in nami's output), its creation time in Unix seconds, and its author. |
| `services[].state` | The current systemd state: `active`, `failed`, `inactive`. |
| `files[].changed` | The managed `/etc` file was edited by hand. |
| `outside` | Programs installed by `apt`, `pip`, `pipx`, `uv`, `npm`, `cargo` or `brew`. `entries` lists the nami packages that replace each one, and is empty if no source has it. [`nami adopt`](changes.md#adopt-programs-installed-outside-nami) installs them. |

## Plans

A plan is the computed result of an apply, identified by a hash.

1. `nami apply --plan --json` computes the plan. Nothing changes.
2. Read `packages`, `effects` and `warnings`. Report them to the person.
3. `nami apply --try --plan-hash <hash> --json` builds the plan and runs its checks in a scratch directory. Nothing changes. See [Try a plan](#try-a-plan).
4. `nami apply --plan-hash <hash> --tried --json` applies only the plan with that hash. `--tried` also requires a passing try.
5. `nami history --json` lists the new generation. `nami why <package> --json` prints the origin of a package. `nami undo` reverts the generation.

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
  "file": "/home/ada/.config/nami/user.nami",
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
        "file": "/home/ada/.config/nami/user.nami",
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
      "file": "/home/ada/.config/nami/user.nami",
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
      "/home/ada/.config/nami/user.nami": "8d02cd5100c3a53bc91040d70f150423850a65f4b5df9b31523953d16957a677"
    },
    "lock": "",
    "catalog": "/i.xz f791a1a1a84d986e0aeecad573d2ca6f3e1d6f056952bc59a420002e10d67bd4",
    "installed": {}
  }
}
```

| Field | Value |
|---|---|
| `file`, `scope` | The file to apply, and its scope: `user` or `system`. |
| `changes` | Whether applying the plan changes anything. |
| `hash` | The argument of `--plan-hash`. The first 12 characters are enough. |
| `packages` | `add`, `remove` and `change`. Each item has its `entry` in the file, its store `name`, its `version` (`from` and `to` for a change), its `source` and the `file` that lists it. |
| `downloads` | The number of store paths to download, and their unpacked size in `bytes`. |
| `builds` | Store paths that no binary cache has. They are built locally. |
| `services` | Service steps: `start web.service`, `write /etc/systemd/system/web.service`. |
| `files` | Files in `/etc` to write or remove. |
| `effects` | What the files and the new packages configure: units, files with modes and owners, shell lines, groups, setuid programs, login rules. Each item has a `kind`, its `file` and `package` of origin, and a `text`. |
| `warnings` | What the plan leaves out, in the format of `nami check --json`. |
| `inputs` | The other inputs of the hash: each file read, `nami.lock`, the catalog and the installed packages. |

The hash covers the files' text, `nami.lock`, the catalog, the installed packages, the store paths to install, the service steps and the effects. It does not cover downloads and builds. If a covered input changes, `--plan-hash` changes nothing and fails with `plan_changed`:

```json
{
  "error": {
    "changed": [
      "user.nami changed",
      "now also adds tree"
    ],
    "code": "conflict",
    "fix": {
      "command": "nami apply --plan-hash 2c3d8f2145553b0608e3d86ae67749e1ef555cf151052749c04254f82007681c",
      "description": "Read the new plan, then apply it"
    },
    "hash": "2c3d8f2145553b0608e3d86ae67749e1ef555cf151052749c04254f82007681c",
    "hint": "Look at the plan again (`nami apply --plan --json`), then apply its hash: 2c3d8f2145553b0608e3d86ae67749e1ef555cf151052749c04254f82007681c",
    "message": "the plan changed since you looked: user.nami changed; now also adds tree; nothing was changed",
    "reason": "plan_changed"
  }
}
```

For `system.nami`, add `--system`: `nami apply --system --plan --json`, then `nami apply --system --plan-hash <hash>`. An administrator runs both through nami's daemon, without `sudo`. On namiOS, `--plan` covers each person's `user.nami` only. `system.nami` defines the whole system there: use `--dry-run`.

## Try a plan

`nami apply --try` computes the plan and downloads or builds its packages into the store. Store paths are content-addressed, so adding them changes no profile. The result is assembled in a scratch directory in nami's cache:

- a scratch profile with the programs of every package in the result
- a scratch home with copies of only the files the plan writes

The plan's checks run there, then the scratch directory is deleted. Your profile, home, services and history are unchanged. With `--plan-hash`, only the plan with that hash is tried. Any other plan fails with `plan_changed`.

| Check | Condition |
|---|---|
| `program` | A program of each new or changed package starts with `--version`, else `--help`, without a missing library. The program is the package's main program, else the one with the package's name, else its first three. |
| `package` | Each check in the package's `checks.nami` passes: the command's output matches `expect`. The file is read from the package's folder, its community repository or, for a catalog name, nami. |
| `unit` | Each new or changed unit file passes `systemd-analyze verify` (`--user` for user units), if systemd-analyze is installed. |
| `file` | Each file the plan writes, including in `/etc`, parses in its format: JSON, TOML, YAML, KDL, or shell (`bash -n`). |

With bubblewrap, checks run in a sandbox: no network, a read-only store, the scratch profile first on `PATH` and the scratch home as `HOME`. If user namespaces are disabled, they run in the scratch directory without a sandbox. `ran_in` is `sandbox` or `scratch`.

```sh
nami apply --try --plan-hash 8a4f8e8623e0 --json
```

```json
{
  "hash": "8a4f8e8623e04f4b2a471324d6ff0ec507e8be103c1fd328efc53468bd059963",
  "file": "/home/ada/.config/nami/user.nami",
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

| Field | Value |
|---|---|
| `hash` | The hash of the plan. |
| `file`, `scope` | The file, and its scope: `user` or `system`. |
| `passed` | Whether every check passed. |
| `ran_in` | `sandbox` or `scratch`. |
| `checks` | Each check: `kind`, `name`, its `package` or `file`, `command`, `expect`, `passed` and `output` (the output, at most 300 characters, or the reason for failure). |
| `not_tried` | Parts of the plan that a try cannot check, each with `what` and `why`. |
| `at` | The time of the try, in Unix seconds. |

A failed try exits with `1`:

```sh
nami apply --try --json
```

```json
{
  "hash": "a093e9f358fc59580dd9bd4e825abbd62d6a2c8323bb40278f7695de3c90321d",
  "file": "/home/ada/.config/nami/user.nami",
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

`not_tried` lists what cannot be checked without changing the computer. These items never count as passed:

- starting, stopping or writing a service
- writing a file in `/etc` (its format is still checked)
- groups, and settings that take effect during the apply
- packages from Flathub, Homebrew casks and formulae, the App Store and bundles, which install only during the apply
- the checks of a package that configures the computer (services, files, groups), which need a configured computer
- a home file with a secret, and a file in a format nami does not parse

For `system.nami`, use `nami apply --system --try --json`. Packages, package checks and file formats are tried in the same way. Service and `/etc` steps are listed in `not_tried`.

The result of each try is stored by plan hash. `nami apply --plan-hash <hash> --tried` applies only if the try of that plan passed. Otherwise nothing changes and it fails with `needs_try`, or with `try_failed` and the failed checks in `failed`. With `try-first true` in [agents.nami](agents.md#required-tries), every apply by an agent needs a passing try.

## Handle errors

With `--json`, a failed command prints an error object on stdout and a plain message on stderr:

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

A change that the agent rules do not allow fails with `needs_person`. `fix.ask` is the question for the person:

```json
{
  "error": {
    "code": "needs_person",
    "fix": {
      "ask": "May I install hello?",
      "description": "Ask the person to make the change, or to allow it in their agents.nami"
    },
    "hint": "Ask the person to make the change, or to allow it with `allow` or `sources` in /home/ada/.config/nami/agents.nami.",
    "message": "claude-code may not do this without a person: install hello. Nothing was changed",
    "reason": "agent_not_allowed"
  }
}
```

| Field | Value |
|---|---|
| `code` | The class of failure. Match on this field. |
| `reason` | The specific failure, if known. |
| `message` | Text for people. It may change between versions. |
| `hint` | A suggested action, if there is one. |
| `file`, `line`, `pointer` | The location of a problem in a nami file. `pointer` is a JSON Pointer: `/packages/3`. |
| `fix` | A known fix: a `description` and its `command`. A fix that edits a file also has the `file` and the `patch`, in the format of `nami config json`. |
| `choices` | Alternative fixes. Choose one, or ask the person. `fix` is the first. |
| `problems` | Every problem in the file, for `invalid_file`. |
| `changed` | The differences from the plan, for `plan_changed`. |
| `hash` | The plan's hash, for `plan_changed`, `needs_try` and `try_failed`. |
| `failed` | The failed checks, for `try_failed`. |

Codes are stable across versions:

| Code | What happened |
|---|---|
| `invalid_args` | The command line or a value on it is wrong. |
| `not_found` | A package, file, change, window, network or page isn't there. |
| `invalid_file` | A nami file has an error in it. `nami check` lists them by line. |
| `needs_admin` | It changes the computer for everyone: an administrator's password is needed. |
| `needs_input` | It would ask a question and nobody can answer. Pass the answer as a flag. |
| `needs_person` | An agent may not make this change without a person ([agents.nami](agents.md#what-an-agent-may-change)). Nothing was changed. Ask the person, or propose it where [requests are on](agents.md#propose-a-system-change). |
| `network` | No connection, or a download failed. Trying again later may work. |
| `conflict` | Something else is changing it, it changed meanwhile, or it already exists. |
| `denied` | Refused: a wrong password, or not allowed. |
| `not_running` | The namiOS desktop isn't running in this session. |
| `unsupported` | Not on this computer: no hardware for it, or not namiOS. |
| `failed` | Anything else. |

Reasons are stable across versions:

| Reason | Code | What happened | The fix |
|---|---|---|---|
| `unknown_package` | `not_found` | A package name the catalog doesn't have. | The command again with the closest name. `choices` has the others. |
| `ambiguous_name` | `invalid_args` | A name that is more than one package. | One choice for each package. |
| `needs_approval` | `needs_input` | A community package, an AUR package, a tap's cask or a package built from a registry's code. It asks before it's installed. | The install of the commit or version shown, with `--yes`. Read what it does on stderr first. `nami package publish` has the same reason: the fix publishes what was shown. |
| `needs_try` | `denied` | `--tried`, or `try-first true` for an agent, and that plan wasn't tried. | The try of that plan. For an agent's install or removal, the plan to make after `nami config` makes the change. |
| `try_failed` | `denied` | `--tried`, or `try-first true` for an agent, and that plan's try failed. `failed` names the checks. | None. Change the setup, then plan and try again. |
| `program_not_listed` | `failed` | `nami package publish`: from GitHub the package installs the program of its name, and from its folder it doesn't. `lines` are the ones to add. | None. Add the lines, or rename the folder. |
| `test_failed` | `failed` | `nami package publish`: the package fails the test of nami's daily run. `step` is `read`, `build` or `checks`, `output` its last lines. | None. Fix the package, then publish again. |
| `plan_changed` | `conflict` | The plan isn't the one with that hash any more. | `--plan-hash` with the new hash. Read the new plan first. |
| `not_admin` | `needs_admin` | It changes system.nami, which only an administrator changes. | With [requests on](agents.md#propose-a-system-change), the `nami propose` that asks an administrator for it. |
| `agent_not_allowed` | `needs_person` | The rules for agents don't allow this change without a person. | For system.nami with requests on, the `nami propose` that asks an administrator. Else `ask`: what to ask the person. Never run it alone. |
| `unknown_key` | `invalid_file` | A key nami doesn't know. | The edit that renames it to the closest key. |
| `unfree_blocked` | `denied` | A package that isn't free software, where the file says `unfree false`. | The edit that takes it out, or the one that takes out `unfree false`. |
| `invalid_file` | `invalid_file` | A nami file has problems. | The first problem's fix. |
| `invalid_value` | `invalid_file` | A wrong value, a value of the wrong kind, or a file that doesn't read. | None. `hint` says what's expected. |
| `went_back` | `failed` | The change was made, then a service it started failed or the network went, so nami went back to the change before. `failed` names the services, `went_back_to` the change. The file is unchanged. | None. Read the service's log, fix the file, apply again. |
| `secret_closed` | `denied` | The computer's key can't open a secret in its system.nami. `files` names the files. | None. `hint` has the `nami secret allow` to run in the config repo. |
| `uncommitted` | `conflict` | [`nami deploy`](deploy.md) deploys a commit, and the config repo has changes that aren't in one. `files` names them. | None. Commit them. |
| `lock_written` | `conflict` | A nami.lock in the config repo lacked something. `nami deploy` wrote it and deployed nothing. | The commit of the lock files. Read the changes first. |
| `server_not_ready` | `failed` | A server can't be deployed to: `servers` has the `error` of each. Nothing was changed. | None. Each `error` has its hint. |
| `contact_lost` | `failed` | A server made its change and wasn't reached over a new connection in time, so it went back. | None. Fix the change to its network, firewall or sshd. |
| `go_back_failed` | `failed` | A server's change failed, and it couldn't go back all the way. | None. Look at the server. |
| `deploy_stopped` | `failed` | A deploy failed on a server. `servers` has the `result` of each. | None. Fix what failed, then deploy again. |

The exit code corresponds to the error code, with or without `--json`:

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

`nami check --json <file>` prints an array of problems. Each has `line`, `column`, `severity`, `message` and `hint`, plus the `reason`, `file`, `pointer`, `fix` and `choices` of an error object:

```json
[
  {
    "choices": [
      {
        "command": "nami config --user json '{\"replace\":{\"path\":[\"packages\"],\"value\":\"treee\",\"with\":\"tree\"}}'",
        "description": "Replace treee with tree",
        "file": "/home/ada/.config/nami/user.nami",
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
        "file": "/home/ada/.config/nami/user.nami",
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
        "file": "/home/ada/.config/nami/user.nami",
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
    "file": "/home/ada/.config/nami/user.nami",
    "fix": {
      "command": "nami config --user json '{\"replace\":{\"path\":[\"packages\"],\"value\":\"treee\",\"with\":\"tree\"}}'",
      "description": "Replace treee with tree",
      "file": "/home/ada/.config/nami/user.nami",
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

For errors, `reason` is `unknown_package`, `unknown_key`, `unfree_blocked` or `invalid_value`. For other severities, it is `warning` or `note`. To apply a fix, run `fix.command` or pass `fix.patch` to `nami config --file <file> json`. The edit preserves comments.

## Non-interactive mode

`NAMI_NONINTERACTIVE=1` disables all prompts, in the terminal and in windows. A command that needs an answer fails with `needs_input`. Its hint names the flag that supplies the answer:

```sh
export NAMI_NONINTERACTIVE=1
nami report                       # needs_input: pass --message "..."
nami report --message "It froze"  # needs_input: pass --yes
```

Without a terminal, nami does not prompt on the command line, but a change to `system.nami` can open a password dialog on the desktop. `NAMI_NONINTERACTIVE` disables the dialog: the command fails with `needs_admin`, unless an administrator's password was entered in the last few minutes.


## Agent instructions

- `nami skill install` installs nami's skill for Claude Code. The skill instructs the agent to run nami as your account and to request approval for changes to the computer. See [Agents](agents.md).
- `nami new <folder> --from <starter>` writes an `AGENTS.md` next to `project.nami`. It describes how to run the project's tasks, add a tool and read nami's JSON. An existing `AGENTS.md` is kept.
- [/llms.txt](https://namios.dev/llms.txt) is an overview of nami for language models.
