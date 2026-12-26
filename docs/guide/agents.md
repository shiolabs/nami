---
title: "Agents"
description: "Let an AI agent such as Claude install apps and change your setup, and ask before it changes the computer."
---

An agent works with nami the way you do: it runs `nami` as you. Your own setup, your user.nami, is yours to change, so the agent can change it too. The computer's file, `/etc/nami/system.nami`, takes an administrator's password, which stays with you. For that, the agent asks, and you decide.

## Give your agent nami's skill

nami's skill tells an agent how to use nami: look first, change only your user.nami, and propose changes to the computer instead of using `sudo`. It's an [Agent Skill](https://agentskills.io), a `SKILL.md` file that agents read when a task needs it.

```sh
nami skill install
```

```text
✓ nami's skill installed: /home/ada/.claude/skills/nami/SKILL.md
```

Claude Code reads it the next time it starts. Run the command again after you update nami to bring the skill up to date with it.


For another agent, put the skill in that agent's skills folder, or give it the text:

```sh
nami skill install --dir ~/.agents/skills   # writes ~/.agents/skills/nami/SKILL.md
nami skill show                              # prints it
```

## What the skill tells the agent

| Task | What the agent runs |
|---|---|
| Find apps and tools | `nami search`, `nami info` |
| Read your file or the computer's, find mistakes | `nami config get`, `nami show`, `nami check` |
| See the whole computer at once | `nami state` |
| Look back at changes | `nami history`, `nami diff`, `nami why` |
| Install or remove your apps | `nami install --user`, `nami remove --user` |
| Change your setup, apply it, go back | `nami config --user`, `nami apply --user`, `nami undo --user` |
| Plan a change, try it, apply that plan | `nami apply --plan`, `nami apply --try`, `nami apply --plan-hash` |
| Give a project its tools | `nami config --file project.nami`, `nami run` |
| Ask to change `system.nami`, then see the decision | `nami propose`, `nami proposals show` |

The agent sets `NAMI_NONINTERACTIVE=1`, so nami never waits for an answer and no password box comes up. It sets `NAMI_AGENT` and `NAMI_AGENT_SESSION`, so each change says who made it. It reads nami's `--json` output and its [error codes](scripts-and-agents.md#handle-errors).

Changes to your own file need no approval, as when you run `nami install` yourself. Each apply is a [change](changes.md) you can undo. With `--user`, an install never reaches `system.nami`: what would go there, such as Docker, is refused with the `nami propose` command that asks for it.

## Say which agent it is

nami treats a run as an agent's when its environment says so. The agent's harness sets these, and nami's skill tells the agent to set them:

| Variable | What it says |
|---|---|
| `NAMI_AGENT` | The agent's name, like `claude-code`. `NAMI_AGENT=none` says a person runs nami. |
| `NAMI_AGENT_SESSION` | The conversation or session: an id or a URL. Optional. |
| `NAMI_WHY` | Why, in a sentence. Optional. `--why "..."` on `nami apply`, `install` and `remove` says the same. |

Without `NAMI_AGENT`, nami knows two agents by what their harnesses document:

- **Claude Code** sets `CLAUDE_CODE_CHILD_SESSION=1` in the commands it runs. nami reads it as `claude-code`. Its session id comes from `CLAUDE_CODE_BRIDGE_SESSION_ID` or `CLAUDE_CODE_REMOTE_SESSION_ID` when one is set. `CLAUDECODE=1` alone doesn't count: an editor's terminal sets it too, where a person types.
- **Gemini CLI** sets `GEMINI_CLI=1`. nami reads it as `gemini-cli`.

Other agents set `NAMI_AGENT` themselves.

## What an agent may change

An agent's change is checked before anything changes. What it may do without a person is in a small file of its own:

```nami file="~/.config/nami/agents.nami"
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

| Key | What it says | Without it |
|---|---|---|
| `allow` | What an agent may do without a person. | `install`, `remove`, `settings`, `files` |
| `sources` | Where an agent may install packages from. | `nixpkgs`, `flathub`, `cask`, `formula`, `appstore` |
| `max-download` | The most one change may download from binary caches, unpacked. `none` for no limit. | `4 GB` |
| `try-first` | An agent's apply needs a passing [try](scripts-and-agents.md#try-a-plan) of the same plan. | `false` |

What `allow` can list:

| Word | What it lets an agent do |
|---|---|
| `install` | Add packages. |
| `remove` | Take packages out. |
| `settings` | Change settings: environment, aliases, shell, desktop settings, a package's setup. |
| `files` | Add or take out files nami links into place (`home/`, `files`). |
| `services` | Add, change or take out services. |
| `system` | Change `system.nami`, the computer's file. Only `/etc/nami/agents.nami` can allow it. |
| `unfree` | Install software that isn't free software. |
| `setuid` | Add a program that runs as root for whoever starts it. |
| `login` | Change login (PAM) rules. |

`sources` takes `nixpkgs`, `flathub`, `cask`, `formula`, `appstore`, `aur`, `github` (community packages), `folder` (a package folder on this computer), `bundle`, and each registry: `pypi`, `npm`, `crates` and the rest.

Two files hold the rules:

- `~/.config/nami/agents.nami` is yours. It decides for your own setup.
- `/etc/nami/agents.nami` is an administrator's. It decides for the computer's file. It also decides for your setup while you have no file of your own.

With neither file, an agent may change your own setup from the five sources above. It never changes `system.nami`. It never adds services, a setuid program, login rules or software that isn't free. `nami check ~/.config/nami/agents.nami` finds mistakes in the file, by line.

A change the rules don't allow is refused. Nothing changes. The error's code is `needs_person`, and its hint says what to ask:

```sh
NAMI_AGENT=claude-code nami install --user --json spotify
```

```json
{"error": {"code": "needs_person", "message": "claude-code may not do this without a person: install software that isn't free (spotify). Nothing was changed", "hint": "Ask the person to make the change, or to allow it with `allow` or `sources` in /home/ada/.config/nami/agents.nami (there's none: nami's defaults)."}}
```

The exit code is `77`. For the computer's file, the hint names `nami propose`: the agent asks, and an administrator decides.

## Try before it applies

With `try-first true`, an agent applies only a plan it tried. `nami apply --try` builds the plan and runs its checks in a scratch profile and home. Your own profile, home, services and history stay the same. An apply without a passing try of that plan fails with `needs_try`. Nothing changes:

```sh
NAMI_AGENT=test nami apply --plan-hash 0eae7dbf83ee --json
```

```json
{"error": {"code": "denied", "fix": {"command": "nami apply --try --plan-hash 0eae7dbf83eee7c099881ee68d496f65e5312931f1ae0491130280e3de73fcaa --json", "description": "Try the plan; apply it if it passes"}, "hash": "0eae7dbf83eee7c099881ee68d496f65e5312931f1ae0491130280e3de73fcaa", "hint": "Try it: `nami apply --try --plan-hash 0eae7dbf83eee7c099881ee68d496f65e5312931f1ae0491130280e3de73fcaa`. If it passes, apply it again.", "message": "plan 0eae7dbf83ee hasn't been tried, and test's rules ask for one (try-first true in /home/ada/.config/nami/agents.nami); nothing was changed", "reason": "needs_try"}}
```

The fix runs the try. When it passes, the same apply goes ahead. When a check fails, the apply fails with `try_failed`, and `failed` names the checks. An agent's `nami install` and `nami remove` need a try too: the agent makes the change with `nami config`, then plans it, tries it and applies the hash. `try-first` holds for agents only. You apply as always.

The rules hold for an agent that says who it is. An agent runs as you, with your rights, so they aren't a lock. `sudo` clears the environment: under `sudo`, nami sees a person.

## Who made each change

Each change records who made it: you, or the agent with its session and reason. `nami history` shows an agent's change on a line under it:

```text
● 14  2 minutes ago  + ripgrep  · in use
      by claude-code · session session_01ab · “The project's search needs it.”
  13  yesterday      + htop
```

`nami history --json` has the same in each change's `by`: `agent`, `person`, `session` and `why`. Changes from before nami kept this have no `by`.

`nami why` says what put a package, a file or a service there. It names the line in the file, the package folders and sets that list that file, and the change that added it:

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

It looks in your user.nami and the computer's system.nami. `--user` or `--system` looks in one.

## When the agent asks to change the computer

Apps for everyone, services, drivers, the firewall and the people on the computer are in `system.nami`. The agent proposes a change, with a reason:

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

`--by` is the name you see. In Claude Code, it's Claude without `--by`.

nami checks the change first, as `nami check` does, and refuses one that leaves a mistake in the file. Nothing changes yet.

`nami proposals show 3f9c2a71` gives the reason, the change in words, and the lines it changes:

```nami file="/etc/nami/system.nami" diff
- from nixpkgs import firefox
+ from nixpkgs import {
+ 	firefox
+ 	syncthing
+ }

  system {
  	packages {
  		firefox
+ 		syncthing
+ 	}
+ 	services {
+ 		syncthing@ada
  	}
  }
```

`nami proposals apply` asks for an administrator's password, then changes the file and applies it. `nami proposals reject` discards the request. Either way, the agent is told.

## Decide in a terminal

```sh
nami proposals list            # what's waiting
nami proposals show 3f9c2a71   # the reason, the words, the lines
nami proposals apply 3f9c2a71  # asks for the password, then applies
nami proposals reject 3f9c2a71
```

An agent that wants the answer before going on adds `--wait`, and gets it as JSON:

```sh
nami propose '{"add": {"path": ["packages"], "value": "docker"}}' \
  --reason "Docker runs the project's test database." --by Claude --wait
```

```json
{"id": "3f9c2a71", "status": "applied", "by": "Claude", "message": "system.nami was changed and applied."}
```

The status is `applied`, `rejected`, `stale`, `failed`, or `pending` if `--timeout` ran out first.

## What keeps it safe

- **Only you approve.** A request is only a note in your `~/.local/state/nami/proposals`. Applying it asks for an administrator's password, there and then.
- **It's checked twice.** At apply time, nami checks the change again, against the file at that moment.
- **Stale requests are refused.** If `system.nami` changed after the agent asked, Apply refuses: "system.nami changed since Claude asked: nothing was changed. Ask for the change again."
- **No secrets.** A request can't carry a secret. Add one yourself, as in [Secrets](secrets.md).
- **You apply what you saw.** If the request changes after you looked at it, nami refuses it.
