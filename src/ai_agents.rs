//! The AI agents namiOS knows by a word (`namios { agent codex }`), for `nami check` and Settings,
//! which speaks to each of them the same way: the Agent Client Protocol, over its standard input
//! and output. Any other agent is given as its command: `agent "my-agent --acp"`.
//!
//! An agent differs from another only in what this table says.

pub struct Known {
    pub word: &'static str,
    pub name: &'static str,
    /// Its package in nixpkgs.
    pub package: &'static str,
    pub command: &'static [&'static str],
    /// What of the home folder it keeps its account, its settings and its conversations in.
    pub keeps: &'static [&'static str],
    /// What of that says what it runs: written to only while the person signs in.
    pub fixed: &'static [&'static str],
    /// The command that signs in to it, where its own methods only name that command.
    pub setup: &'static [&'static str],
    /// The environment variables that are its own, by how they begin; `*_API_KEY`: one that speaks
    /// with any company's models has those keys.
    pub env: &'static [&'static str],
}

pub const KNOWN: &[Known] = &[
    Known {
        word: "claude", name: "Claude Code", package: "claude-agent-acp", command: &["claude-agent-acp"],
        keeps: &[".claude", ".claude.json"],
        fixed: &[".claude.json", ".claude/settings.json", ".claude/settings.local.json", ".claude/CLAUDE.md", ".claude/skills", ".claude/commands", ".claude/agents", ".claude/hooks", ".claude/plugins", ".claude/rules"],
        setup: &[],
        env: &["ANTHROPIC_", "CLAUDE_"],
    },
    Known {
        word: "codex", name: "Codex", package: "codex-acp", command: &["codex-acp"],
        keeps: &[".codex"],
        fixed: &[".codex/config.toml", ".codex/AGENTS.md", ".codex/AGENTS.override.md", ".codex/hooks.json", ".codex/prompts", ".codex/rules", ".codex/plugins"],
        setup: &[],
        env: &["OPENAI_", "CODEX_"],
    },
    Known {
        word: "gemini", name: "Gemini CLI", package: "gemini-cli", command: &["gemini", "--acp"],
        keeps: &[".gemini"],
        fixed: &[".gemini/settings.json", ".gemini/GEMINI.md", ".gemini/extensions", ".gemini/commands", ".gemini/policies", ".gemini/skills", ".gemini/agents"],
        setup: &[],
        env: &["GEMINI_", "GOOGLE_"],
    },
    Known {
        word: "opencode", name: "OpenCode", package: "opencode", command: &["opencode", "acp"],
        keeps: &[".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode"],
        fixed: &[".config/opencode"],
        setup: &[],
        env: &["OPENCODE_", "*_API_KEY"],
    },
    Known {
        word: "goose", name: "Goose", package: "goose-cli", command: &["goose", "acp"],
        keeps: &[".config/goose", ".local/share/goose", ".local/state/goose"],
        fixed: &[".config/goose"],
        setup: &["goose", "configure"],
        env: &["GOOSE_", "*_API_KEY"],
    },
    Known {
        word: "qwen", name: "Qwen Code", package: "qwen-code", command: &["qwen", "--acp"],
        keeps: &[".qwen"],
        fixed: &[".qwen/settings.json", ".qwen/QWEN.md", ".qwen/commands", ".qwen/skills", ".qwen/agents"],
        setup: &[],
        env: &["QWEN_", "DASHSCOPE_", "OPENAI_"],
    },
    Known {
        word: "vibe", name: "Mistral Vibe", package: "mistral-vibe", command: &["vibe-acp"],
        keeps: &[".vibe"],
        fixed: &[".vibe/config.toml", ".vibe/agents", ".vibe/skills", ".vibe/tools", ".vibe/prompts"],
        setup: &[],
        env: &["MISTRAL_", "VIBE_"],
    },
    Known {
        word: "pi", name: "Pi", package: "pi-acp", command: &["pi-acp"],
        keeps: &[".pi"],
        fixed: &[".pi/agent/settings.json", ".pi/agent/extensions", ".pi/agent/skills", ".pi/agent/prompts"],
        setup: &[],
        env: &["PI_", "*_API_KEY"],
    },
    Known {
        word: "copilot", name: "GitHub Copilot", package: "github-copilot-cli", command: &["copilot", "--acp"],
        keeps: &[".copilot", ".cache/copilot"],
        fixed: &[".copilot/settings.json", ".copilot/mcp-config.json", ".copilot/copilot-instructions.md", ".copilot/agents", ".copilot/skills", ".copilot/hooks", ".copilot/installed-plugins"],
        setup: &[],
        env: &["COPILOT_"],
    },
    Known {
        word: "cursor", name: "Cursor", package: "cursor-cli", command: &["cursor-agent", "acp"],
        keeps: &[".cursor", ".config/cursor"],
        fixed: &[".cursor/mcp.json", ".cursor/hooks.json", ".cursor/rules", ".cursor/commands", ".cursor/skills", ".cursor/agents", ".cursor/extensions"],
        setup: &["cursor-agent", "login"],
        env: &["CURSOR_"],
    },
    Known {
        word: "grok", name: "Grok", package: "grok-build", command: &["grok", "agent", "stdio"],
        keeps: &[".grok"],
        fixed: &[".grok/hooks", ".grok/skills", ".grok/agents", ".grok/installed-plugins"],
        setup: &[],
        env: &["XAI_", "GROK_"],
    },
    Known {
        word: "kiro", name: "Kiro", package: "kiro-cli", command: &["kiro-cli", "acp"],
        keeps: &[".kiro", ".local/share/kiro-cli"],
        fixed: &[".kiro/settings/mcp.json", ".kiro/agents", ".kiro/hooks", ".kiro/steering", ".kiro/skills"],
        setup: &[],
        env: &["KIRO_"],
    },
];

#[allow(dead_code)]
pub fn known(word: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.word == word)
}

/// A command's words: spaces part them, quotes keep them together. No shell reads it.
pub fn words(said: &str) -> Option<Vec<String>> {
    let (mut all, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in said.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => all.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    (quote.is_none() && all.first().is_some_and(|p| !p.is_empty())).then_some(all)
}

/// Programs whose own folders in the home (`~/.config/<name>` and the like) are no agent's to write to.
const NOT_AGENTS: &[&str] = &["nami", "namios", "ssh", "gnupg", "systemd", "autostart", "config", "local", "cache", "niri", "fish", "bash", "zsh", "sh", "env", "git", "npm", "node", "bun", "deno", "python", "python3", "uv"];

/// Programs that fetch another and run it.
pub const RUNNERS: &[&str] = &["npx", "bunx", "uvx", "pnpx"];

/// What's wrong with `agent "my-agent --acp"`, and what to write.
pub fn problem(said: &str, closest: impl Fn(&str) -> Option<String>) -> Option<(String, String)> {
    if known(said).is_some() {
        return None;
    }
    let Some(words) = words(said) else { return Some(("a command, with each quote closed".into(), "agent \"my-agent --acp\"".into())) };
    if words.len() == 1 && !said.contains('/') {
        let hint = closest(said).map_or_else(|| format!("{}, or any other by its command: \"my-agent --acp\"", KNOWN.iter().map(|k| k.word).collect::<Vec<_>>().join(", ")), |c| format!("did you mean `{c}`?"));
        return Some((format!("namiOS doesn't know {said}"), hint));
    }
    None
}

fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or_default()
}

/// The name of a given command's agent: its program's, or its package's (`npx @x/my-agent@1 --acp`).
#[allow(dead_code)]
pub fn name_of(command: &[String]) -> &str {
    let program = command.first().map_or("", |p| base(p));
    let package = command.iter().skip(1).find(|w| !w.starts_with('-')).filter(|_| RUNNERS.contains(&program));
    package.map_or(program, |p| base(p).split(['@', '=']).next().unwrap_or_default())
}

/// Where a given command's agent may keep things, by its name.
#[allow(dead_code)]
pub fn own_folders(name: &str) -> Vec<String> {
    let name = name.trim_start_matches('.');
    if name.is_empty() || name.contains('/') || NOT_AGENTS.contains(&name) || RUNNERS.contains(&name) {
        return Vec::new();
    }
    ["", "config/", "local/share/", "local/state/", "cache/"].iter().map(|d| format!(".{d}{name}")).collect()
}
