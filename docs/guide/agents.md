# Agents

An AI agent runs `nami` as your account. It can change your `user.nami`. A change to `/etc/nami/system.nami` requires an administrator's password, so the agent submits a proposal for an administrator to approve.

## Install the skill

nami's skill is an [Agent Skill](https://agentskills.io): a `SKILL.md` file that agents read when a task needs it. It instructs the agent to inspect the setup first, change only your `user.nami` and propose changes to the computer instead of using `sudo`.

```sh
nami skill install
```

```text
✓ nami's skill installed: /home/ada/.claude/skills/nami/SKILL.md
```

Claude Code loads the skill at its next start. After an update of nami, run the command again to update the skill.


For other agents, write the skill to the agent's skills folder, or print its text:

```sh
nami skill install --dir ~/.agents/skills   # writes ~/.agents/skills/nami/SKILL.md
nami skill show                              # prints it
```

## Commands in the skill

| Task | Commands |
|---|---|
| Find apps and tools | `nami search`, `nami info` |
| Read and validate your file or the computer's | `nami config get`, `nami show`, `nami check` |
| Read the state of the whole computer | `nami state` |
| Read the history | `nami history`, `nami diff`, `nami why` |
| Install or remove your apps | `nami install --user`, `nami remove --user` |
| Edit your setup, apply it, roll back | `nami config --user`, `nami apply --user`, `nami undo --user` |
| Plan a change, try it, apply that plan | `nami apply --plan`, `nami apply --try`, `nami apply --plan-hash` |
| Add tools to a project | `nami config --file project.nami`, `nami run` |
| Plan a deployment to servers, read their state | `nami deploy --plan`, `nami deploy status` |
| Propose a change to `system.nami`, then read the decision | `nami propose`, `nami proposals show` |

The skill has the agent set `NAMI_NONINTERACTIVE=1`, which disables prompts and password dialogs, and `NAMI_AGENT` and `NAMI_AGENT_SESSION`, which record the author of each change. The agent reads nami's `--json` output and its [error codes](scripts-and-agents.md#handle-errors).

Changes to your own file need no approval. Each apply creates a [generation](changes.md) (`change` in nami's output) that you can undo. With `--user`, an install never changes `system.nami`: a package that belongs there, such as Docker, is refused with the `nami propose` command that requests it.

## Agent identification

nami identifies an agent by environment variables, set by the agent's harness or by the agent as the skill instructs:

| Variable | Value |
|---|---|
| `NAMI_AGENT` | The agent's name, such as `claude-code`. `none` marks the run as a person's. |
| `NAMI_AGENT_SESSION` | The session's id or URL. Optional. |
| `NAMI_WHY` | The reason, in one sentence. Optional. Equivalent to `--why "..."` on `nami apply`, `install` and `remove`. |

Without `NAMI_AGENT`, nami detects two agents by the variables their harnesses document:

| Agent | Variable | Name |
|---|---|---|
| Claude Code | `CLAUDE_CODE_CHILD_SESSION=1`. The session id is read from `CLAUDE_CODE_BRIDGE_SESSION_ID` or `CLAUDE_CODE_REMOTE_SESSION_ID`, if set. | `claude-code` |
| Gemini CLI | `GEMINI_CLI=1` | `gemini-cli` |

`CLAUDECODE=1` alone is ignored, because an editor's terminal also sets it for a person. Other agents must set `NAMI_AGENT`.

## What an agent may change

`agents.nami` defines what an agent may do without a person. nami checks each change against it before making the change.

`~/.config/nami/agents.nami`

```hcl
agents {
  allow {
    install
    remove
    settings
    files
  }
  sources {
    nixpkgs
    flathub
  }
  max-download "2 GB"
  try-first true
}
```

| Key | Definition | Default |
|---|---|---|
| `allow` | Permitted actions. | `install`, `remove`, `settings`, `files` |
| `sources` | Permitted package sources. | `nixpkgs`, `flathub`, `cask`, `formula`, `appstore` |
| `max-download` | The maximum download from binary caches per change, measured unpacked. `none` removes the limit. | `4 GB` |
| `try-first` | Requires a passing [try](scripts-and-agents.md#try-a-plan) of the same plan before an agent's apply. | `false` |
| `dangerously-skip-permissions` | Permits [every change](#skip-permissions). | `false` |

Values of `allow`:

| Value | Permits |
|---|---|
| `install` | Adding packages. |
| `remove` | Removing packages. |
| `settings` | Changing settings: environment, aliases, shell, desktop settings, a package's configuration. |
| `files` | Adding or removing managed files (`home/`, `files`). |
| `services` | Adding, changing or removing services. |
| `system` | Changing `system.nami`. Only `/etc/nami/agents.nami` can permit it. |
| `unfree` | Installing unfree software. |
| `setuid` | Adding a program that runs as root for any user who starts it. |
| `login` | Changing login (PAM) rules. |
| `access` | Allowing a namiOS desktop component its access, with `nami desktop allow <component>`. |
| `propose` | Submitting requests to change `system.nami`, with [`nami propose`](#propose-a-system-change). |

`nami agents allow` turns `install`, `remove`, `settings` or `files` on or off in your own file, which is created if there is none. Only a person can run it:

```sh
nami agents allow remove off
```


Values of `sources`: `nixpkgs`, `flathub`, `cask`, `formula`, `appstore`, `aur`, `github` (releases, and packages in a GitHub repository, including community packages), `gitlab`, `forgejo`, `conda`, `folder` (a local package folder), `bundle`, and each registry (`pypi`, `npm`, `crates`, `swift` and the others).

| File | Owner | Applies to |
|---|---|---|
| `~/.config/nami/agents.nami` | You | Your `user.nami`. |
| `/etc/nami/agents.nami` | Administrators | `system.nami`, and the `user.nami` of any account without its own `agents.nami`. |

nami compares the whole setup with the one last applied. The rules therefore also cover:

- the [sets](config-repos.md#share-what-your-computers-have-in-common) a file lists, in any folder, and the sets they list
- a remote set or package that is pinned to another commit
- [`on` blocks](language.md#conditions) for other computers
- the files of a package folder that is built (`install` from the source `folder`), and files copied with `source` (`files`)
- commands that write `system.nami` or its packages without applying them, such as `nami config --system`
- commands that upgrade the computer's packages, such as `nami upgrade --system` and `nami os-update` (`system`); `--dry-run` and `--plan` are permitted, and the daily update is not affected

If a change made by nami 0.46 or older is in use and one of these files was edited since, everything in the setup counts as changed for the next apply by an agent. An apply by a person resolves this.

With neither file, the defaults apply: an agent may change `user.nami` from the five default sources. It may not change `system.nami` or add services, setuid programs, login rules or unfree software, or allow a component its access. `nami check ~/.config/nami/agents.nami` reports errors by line.

A change that the rules do not permit is refused, and nothing changes. The error code is `needs_person`, and the hint states what to ask:

```sh
NAMI_AGENT=claude-code nami install --user --json spotify
```

```json
{"error": {"code": "needs_person", "message": "claude-code may not do this without a person: install software that isn't free (spotify). Nothing was changed", "hint": "Ask the person to make the change, or to allow it with `allow` or `sources` in /home/ada/.config/nami/agents.nami (there's none: nami's defaults)."}}
```

The exit code is `77`. For `system.nami`, the hint names `nami propose`.

## Required tries

With `try-first true`, an agent can apply only a plan that passed a try. `nami apply --try` builds the plan and runs its checks in a scratch profile and home. Your profile, home, services and history are unchanged. An apply without a passing try fails with `needs_try` and changes nothing:

```sh
NAMI_AGENT=test nami apply --plan-hash 0eae7dbf83ee --json
```

```json
{"error": {"code": "denied", "fix": {"command": "nami apply --try --plan-hash 0eae7dbf83eee7c099881ee68d496f65e5312931f1ae0491130280e3de73fcaa --json", "description": "Try the plan; apply it if it passes"}, "hash": "0eae7dbf83eee7c099881ee68d496f65e5312931f1ae0491130280e3de73fcaa", "hint": "Try it: `nami apply --try --plan-hash 0eae7dbf83eee7c099881ee68d496f65e5312931f1ae0491130280e3de73fcaa`. If it passes, apply it again.", "message": "plan 0eae7dbf83ee hasn't been tried, and test's rules ask for one (try-first true in /home/ada/.config/nami/agents.nami); nothing was changed", "reason": "needs_try"}}
```

`fix.command` runs the try. If it passes, repeat the apply. If a check fails, the apply fails with `try_failed`, and `failed` lists the checks. `nami install` and `nami remove` also need a try: the agent edits the file with `nami config`, then plans, tries and applies the hash. `try-first` applies to agents only.

These rules are not a security boundary. They depend on the agent identifying itself, and an agent runs with your account's rights. `sudo` clears the environment, so a run under `sudo` counts as a person's.

## Change records

Each generation records its author: you, or the agent with its session and reason. `nami history` prints an agent's record on a separate line:

```text
● 14  2 minutes ago  + ripgrep  · in use
      by claude-code · session session_01ab · “The project's search needs it.”
  13  yesterday      + htop
```

`nami history --json` has the same data in `by`: `agent`, `person`, `session` and `why`. Generations older than this feature have no `by`.

`nami why` prints the origin of a package, a file or a service: the line in the file, the package folders and sets that include that file and the generation that added it.

```sh
nami why ripgrep
```

```text
ripgrep
  packages/dev/package.nami:4  packages ripgrep
    listed by user.nami:6  dev
  added by change 14 · 2 minutes ago · by claude-code · session session_01ab · “The project's search needs it.”
```

```sh
nami why ~/.gitconfig        # a file: home/.gitconfig, or the line that names it
nami why docker.socket       # a service
nami why ripgrep --json      # {"what", "found": [{"kind", "file", "line", "text", "via", "change"}]}
```

It searches your `user.nami` and `system.nami`. `--user` or `--system` limits it to one.

## Skip permissions

`dangerously-skip-permissions true` permits an agent every action, from every source, with no download limit and no required try:

```sh
nami agents dangerously-skip-permissions on
```

The command writes the setting to `/etc/nami/agents.nami` and requires an administrator's password.
The setting applies to every account on the computer:

- An agent may change `system.nami`.
- For an administrator's agent, nami does not ask for the password. Changing a person's password, the package catalog or its keys, and this setting still require it.

**Risk.** nami identifies an agent by the environment variables of its process. Any program that runs as an administrator can set them, change `system.nami` and run code as root. Use the setting only on a computer where that is acceptable, such as a virtual machine.

In `~/.config/nami/agents.nami`, the setting applies to your `user.nami` only. `nami agents dangerously-skip-permissions off` removes it from the computer's rules.

## Propose a system change

Apps for all users, services, drivers, the firewall and accounts are defined in `system.nami`. `nami propose` submits a change to it for an administrator's approval. Requests are off by default. To turn them on for your account:

```sh
nami agents requests on
```

This adds `propose` to `allow` in `~/.config/nami/agents.nami`. While requests are off, `nami propose` is refused. An agent cannot change the setting.

`nami propose` takes the change and a reason:

```sh
nami propose '[
  {"add": {"path": ["packages"], "value": "syncthing"}},
  {"add": {"path": ["services"], "value": "syncthing@ada"}}
]' --by Claude --reason "You asked me to keep your folders in sync."
```

```text
proposal 3f9c2a71: waiting for approval
system.nami
  Apps
    + syncthing
  Services
    + syncthing@ada
Review it in Settings, or:
  nami proposals show 3f9c2a71
```

`--by` sets the displayed name. In Claude Code, it defaults to Claude.

nami validates the proposal with the checks of `nami check`, and refuses one that leaves an error in the file. A proposal does not change the file.

`nami proposals show 3f9c2a71` prints the reason, a description of the change and its diff:

`/etc/nami/system.nami`

```diff
- from nixpkgs import firefox
+ from nixpkgs import {
+   firefox
+   syncthing
+ }

  system {
    packages {
      firefox
+     syncthing
+   }
+   services {
+     syncthing@ada
    }
  }
```

`nami proposals apply` asks for an administrator's password, then changes the file and applies it. `nami proposals reject` discards the request. The agent receives the decision in both cases.

## Review proposals

```sh
nami proposals list            # what's waiting
nami proposals show 3f9c2a71   # the reason, the words, the lines
nami proposals apply 3f9c2a71  # asks for the password, then applies
nami proposals reject 3f9c2a71
```

With `--wait`, `nami propose` waits for the decision and prints it as JSON:

```sh
nami propose '{"add": {"path": ["packages"], "value": "docker"}}' \
  --reason "Docker runs the project's test database." --by Claude --wait
```

```json
{"id": "3f9c2a71", "status": "applied", "by": "Claude", "message": "system.nami was changed and applied."}
```

`status` is `applied`, `rejected`, `stale` or `failed`, or `pending` if `--timeout` expired first.

## Proposal security

- **Approval.** A proposal is a file in `~/.local/state/nami/proposals`. Applying it requires an administrator's password.
- **Validation.** nami validates the change again when it is applied, against the current file.
- **Stale proposals.** If `system.nami` changed after the request, Apply refuses it: "system.nami changed since Claude asked: nothing was changed. Ask for the change again."
- **Secrets.** A proposal cannot contain a secret. Add secrets yourself ([Secrets](secrets.md)).
- **Integrity.** If the request changes after it was displayed, nami refuses it.
