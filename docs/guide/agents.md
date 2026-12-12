---
title: "Agents"
description: "Let an AI agent such as Claude install apps and change your setup, and ask before it changes the computer."
---

An agent works with nami the way you do: it runs `nami` as you. Your own setup, your user.nami.yaml, is yours to change, so the agent can change it too. The computer's file, `/etc/nami/system.nami.yaml`, takes an administrator's password, which stays with you. For that, the agent asks, and you decide.

## Give your agent nami's skill

nami's skill tells an agent how to use nami: look first, change only your user.nami.yaml, and propose changes to the computer instead of using `sudo`. It's an [Agent Skill](https://agentskills.io), a `SKILL.md` file that agents read when a task needs it.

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
| Look back at changes | `nami history`, `nami diff` |
| Install or remove your apps | `nami install --user`, `nami remove --user` |
| Change your setup, apply it, go back | `nami config --user`, `nami apply --user`, `nami undo --user` |
| Give a project its tools | `nami config --file project.nami.yaml`, `nami run` |
| Ask to change `system.nami.yaml`, then see the decision | `nami propose`, `nami proposals show` |

The agent sets `NAMI_NONINTERACTIVE=1`, so nami never waits for an answer and no password box comes up. It reads nami's `--json` output and its [error codes](scripts-and-agents.md#handle-errors).

Changes to your own file need no approval, as when you run `nami install` yourself. Each apply is a [change](changes.md) you can undo. With `--user`, an install never reaches `system.nami.yaml`: what would go there, such as Docker, is refused with the `nami propose` command that asks for it.

## When the agent asks to change the computer

Apps for everyone, services, drivers, the firewall and the people on the computer are in `system.nami.yaml`. The agent proposes a change, with a reason:

```sh
nami propose '[
  {"add": {"path": ["packages"], "value": "docker"}},
  {"add": {"path": ["services"], "value": "docker.socket"}}
]' --by Claude --reason "You asked me to set up Docker for your projects."
```

```text
proposal 3f9c2a71: waiting for approval
system.nami.yaml
  Apps
    + docker
  Services
    + docker.socket
Review it in Settings, or:
  nami proposals show 3f9c2a71
```

`--by` is the name you see. In Claude Code, it's Claude without `--by`.

nami checks the change first, as `nami check` does, and refuses one that leaves a mistake in the file. Nothing changes yet.

`nami proposals show 3f9c2a71` gives the reason, the change in words, and the lines it changes:

```yaml file="/etc/nami/system.nami.yaml" diff
  packages:
    - firefox
+   - docker
+ services:
+   - docker.socket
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
{"id": "3f9c2a71", "status": "applied", "by": "Claude", "message": "system.nami.yaml was changed and applied."}
```

The status is `applied`, `rejected`, `stale`, `failed`, or `pending` if `--timeout` ran out first.

## What keeps it safe

- **Only you approve.** A request is only a note in your `~/.local/state/nami/proposals`. Applying it asks for an administrator's password, there and then.
- **It's checked twice.** At apply time, nami checks the change again, against the file at that moment.
- **Stale requests are refused.** If `system.nami.yaml` changed after the agent asked, Apply refuses: "system.nami.yaml changed since Claude asked: nothing was changed. Ask for the change again."
- **No secrets.** A request can't carry a secret. Add one yourself, as in [Secrets](secrets.md).
- **You apply what you saw.** If the request changes after you looked at it, nami refuses it.
