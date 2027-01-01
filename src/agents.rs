//! Agents: what one may change without a person, and who made each change.
//!
//! An agent says who it is with `NAMI_AGENT=<name>` (its harness sets it; nami's skill tells
//! agents to set it). Two markers that agents' harnesses document count too:
//! `CLAUDE_CODE_CHILD_SESSION=1` (Claude Code's tools and hooks: claude-code) and
//! `GEMINI_CLI=1` (Gemini CLI's shell tool: gemini-cli). `NAMI_AGENT=none` says a person
//! runs it.
//!
//! The rules are a small file of their own: `~/.config/nami/agents.nami` for the
//! person's setup, `/etc/nami/agents.nami` (an administrator's) for the computer's.
//!
//! ```yaml
//! allow: [install, remove, settings, files]
//! sources: [nixpkgs, flathub, cask, formula, appstore]
//! max-download: 4 GB
//! try-first: true
//! ```
//!
//! Without one, [`Policy::default`]. A change an agent may not make is refused with the code
//! `needs_person`, and nothing changes. The rules hold for an agent that says who it is: an
//! agent runs as the person, so they aren't a lock.
//!
//! Two things are off until a person turns them on (`nami agents`): `propose` in `allow`, for
//! `nami propose`; and `dangerously-skip-permissions true`, which allows an agent everything. In
//! /etc/nami/agents.nami the second also takes away the administrator's password
//! ([`skips_password`]), so whatever runs as an administrator can change the computer as root.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_yaml::Value;

pub const FILE: &str = "agents.nami";
/// The key that allows an agent everything.
pub const SKIP: &str = "dangerously-skip-permissions";

/// What a change does, as the rules name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Install,
    Remove,
    Settings,
    Files,
    Services,
    System,
    Unfree,
    Setuid,
    Login,
    Access,
    Propose,
}

/// Each kind, its word in the file, and what it lets an agent do.
pub const KINDS: &[(Kind, &str, &str)] = &[
    (Kind::Install, "install", "Add packages."),
    (Kind::Remove, "remove", "Take packages out."),
    (Kind::Settings, "settings", "Change settings: environment, aliases, shell, desktop settings, a package's setup."),
    (Kind::Files, "files", "Add or take out files nami links into place (home/, `files`)."),
    (Kind::Services, "services", "Add, change or take out services."),
    (Kind::System, "system", "Change system.nami, the computer's file (only /etc/nami/agents.nami can allow it)."),
    (Kind::Unfree, "unfree", "Install software that isn't free software."),
    (Kind::Setuid, "setuid", "Add a program that runs as root for whoever starts it (setuid)."),
    (Kind::Login, "login", "Change login (PAM) rules."),
    (Kind::Access, "access", "Allow a component of the desktop its access (`nami desktop allow`)."),
    (Kind::Propose, "propose", "Ask to change system.nami (`nami propose`). An administrator applies each request."),
];

impl Kind {
    pub fn word(self) -> &'static str {
        KINDS.iter().find(|(k, _, _)| *k == self).map(|(_, w, _)| *w).unwrap_or_default()
    }

    fn of_word(w: &str) -> Option<Kind> {
        KINDS.iter().find(|(_, word, _)| *word == w).map(|(k, _, _)| *k)
    }
}

pub const DEFAULT_ALLOW: &[Kind] = &[Kind::Install, Kind::Remove, Kind::Settings, Kind::Files];
pub const DEFAULT_SOURCES: &[&str] = &["nixpkgs", "flathub", "cask", "formula", "appstore"];
/// 4 GB.
pub const DEFAULT_MAX_DOWNLOAD: u64 = 4_000_000_000;

/// The sources a package can come from, as `sources:` names them.
pub fn all_sources() -> Vec<&'static str> {
    let mut out = crate::config::sources();
    out.extend(["bundle", "folder"]);
    out
}

/// Where a `packages:` entry comes from: `nixpkgs` for `ripgrep`, `flathub` for
/// `flathub:org.gimp.GIMP`, `github` for a community package, `folder` for `./packages/x`.
pub fn source_of(entry: &str) -> &'static str {
    if entry.starts_with("./") || entry.starts_with("../") || entry.starts_with('/') || entry.starts_with('~') {
        return "folder";
    }
    if crate::bundle_app::is_entry(entry) {
        return "bundle";
    }
    crate::config::source_of(entry).unwrap_or("nixpkgs")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Policy {
    pub allow: BTreeSet<Kind>,
    pub sources: BTreeSet<String>,
    /// Bytes; None: no limit.
    pub max_download: Option<u64>,
    /// An apply needs a passing `nami apply --try` of its plan first.
    pub try_first: bool,
    /// `dangerously-skip-permissions`: everything is allowed.
    pub skip: bool,
    /// The file it was read from; None: the defaults.
    pub from: Option<PathBuf>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            allow: DEFAULT_ALLOW.iter().copied().collect(),
            sources: DEFAULT_SOURCES.iter().map(|s| s.to_string()).collect(),
            max_download: Some(DEFAULT_MAX_DOWNLOAD),
            try_first: false,
            skip: false,
            from: None,
        }
    }
}

/// `2 GB`, `500 MB`, `1.5 GiB`, a number of bytes; `none` for no limit.
pub fn parse_size(v: &Value) -> Result<Option<u64>, String> {
    let text = match v {
        Value::Null => return Ok(None),
        Value::Number(n) => return n.as_u64().map(Some).ok_or_else(|| "max-download: a size like 2 GB".to_string()),
        Value::String(s) => s.trim().to_string(),
        _ => return Err("max-download: a size like 2 GB, or none".into()),
    };
    if text.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let at = text.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(text.len());
    let (num, unit) = text.split_at(at);
    let num: f64 = num.parse().map_err(|_| format!("max-download: {text}: a size like 2 GB, or none"))?;
    let unit = unit.trim().to_ascii_lowercase();
    let times: f64 = match unit.as_str() {
        "" | "b" => 1.0,
        "kb" | "k" => 1e3,
        "mb" | "m" => 1e6,
        "gb" | "g" => 1e9,
        "tb" | "t" => 1e12,
        "kib" => 1024.0,
        "mib" => 1048576.0,
        "gib" => 1073741824.0,
        "tib" => 1099511627776.0,
        _ => return Err(format!("max-download: {text}: the unit is B, KB, MB, GB or TB (or KiB, MiB, GiB)")),
    };
    Ok(Some((num * times) as u64))
}

/// A size as people read it: `4 GB`, `1.5 GB`, `300 MB`.
pub fn size_text(bytes: u64) -> String {
    let (n, unit) = if bytes >= 1_000_000_000 { (bytes as f64 / 1e9, "GB") } else if bytes >= 1_000_000 { (bytes as f64 / 1e6, "MB") } else { (bytes as f64 / 1e3, "KB") };
    let shown = format!("{n:.1}");
    format!("{} {unit}", shown.trim_end_matches(".0"))
}

/// The problems in an agents.nami, each with its line: `nami check` says them.
pub fn problems(text: &str) -> Vec<(usize, String)> {
    match parse(text, None) {
        Ok(_) => Vec::new(),
        Err(list) => list,
    }
}

/// Reads an agents.nami: what it leaves out is the default.
pub fn parse(text: &str, from: Option<&Path>) -> Result<Policy, Vec<(usize, String)>> {
    let value: Value = match crate::yaml_text::from_str(text) {
        Ok(v) => v,
        Err(e) => return Err(vec![(0, format!("{e:#}"))]),
    };
    let mut policy = Policy { from: from.map(Path::to_path_buf), ..Policy::default() };
    let mut out = Vec::new();
    let line = |key: &str| crate::config::find_line(text, Some(key), key);
    let map = match value {
        Value::Null => return Ok(policy),
        Value::Mapping(m) => m,
        _ => return Err(vec![(1, "an agents.nami is keys: allow:, sources:, max-download:, try-first:, dangerously-skip-permissions:".into())]),
    };
    for (k, v) in &map {
        let key = k.as_str().unwrap_or_default();
        match key {
            "format" => {}
            "allow" | "sources" => {
                let Some(items) = v.as_sequence() else {
                    out.push((line(key), format!("{key}: a list, like [{}]", if key == "allow" { "install, remove" } else { "nixpkgs, flathub" })));
                    continue;
                };
                let words: Vec<String> = items.iter().filter_map(|i| crate::yaml_text::scalar_text(i)).collect();
                if key == "allow" {
                    policy.allow.clear();
                    for w in &words {
                        match Kind::of_word(w) {
                            Some(k) => drop(policy.allow.insert(k)),
                            None => out.push((crate::config::find_line(text, Some("allow"), w), format!("allow: {w} isn't one of {}", KINDS.iter().map(|(_, w, _)| *w).collect::<Vec<_>>().join(", ")))),
                        }
                    }
                } else {
                    policy.sources.clear();
                    let all = all_sources();
                    for w in &words {
                        if all.contains(&w.as_str()) {
                            policy.sources.insert(w.clone());
                        } else {
                            out.push((crate::config::find_line(text, Some("sources"), w), format!("sources: {w} isn't one of {}", all.join(", "))));
                        }
                    }
                }
            }
            "max-download" => match parse_size(v) {
                Ok(s) => policy.max_download = s,
                Err(e) => out.push((line(key), e)),
            },
            "try-first" => match v.as_bool() {
                Some(b) => policy.try_first = b,
                None => out.push((line(key), "try-first: true or false".into())),
            },
            SKIP => match v.as_bool() {
                Some(b) => policy.skip = b,
                None => out.push((line(key), format!("{SKIP}: true or false"))),
            },
            other => out.push((line(other), format!("{other}: isn't a key of agents.nami (allow:, sources:, max-download:, try-first:, {SKIP}:)"))),
        }
    }
    if policy.skip {
        policy.allow = KINDS.iter().map(|(k, _, _)| *k).collect();
        policy.sources = all_sources().into_iter().map(String::from).collect();
        policy.max_download = None;
        policy.try_first = false;
    }
    if out.is_empty() { Ok(policy) } else { Err(out) }
}

/// The person's: `~/.config/nami/agents.nami`.
pub fn person_file() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    crate::config::user_dir_with(&home, std::env::var_os("XDG_CONFIG_HOME").as_deref()).join(FILE)
}

/// The computer's: `/etc/nami/agents.nami`.
pub fn computer_file() -> PathBuf {
    crate::config::system_file().with_file_name(FILE)
}

fn read(file: &Path) -> anyhow::Result<Option<Policy>> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => anyhow::bail!("reading {}: {e}", file.display()),
    };
    parse(&text, Some(file)).map(Some).map_err(|list| {
        let said: Vec<String> = list.iter().map(|(l, m)| if *l == 0 { format!("{}: {m}", file.display()) } else { format!("{}:{l}: {m}", file.display()) }).collect();
        crate::errors::coded_hint(crate::errors::Code::InvalidFile, said.join("\n"), format!("`nami check {}` says each line.", file.display()))
    })
}

/// The rules for a change to the computer's file (`system`) or the person's own. The computer's
/// are /etc/nami/agents.nami's alone. The person's setup: their own file, else the
/// computer's, else the defaults.
pub fn policy_for(system: bool) -> anyhow::Result<Policy> {
    let computer = read(&computer_file())?;
    // The computer's skips hold for everything on it.
    if let Some(p) = computer.as_ref().filter(|p| p.skip) {
        return Ok(p.clone());
    }
    if !system
        && let Some(p) = read(&person_file())?
    {
        return Ok(p);
    }
    Ok(computer.unwrap_or_default())
}

/// Whether requests to change the computer are on: `propose` in the person's rules.
pub fn asking() -> bool {
    // Root for a person, through the daemon: theirs. (Their folder is theirs to change: opened
    // without following a link, and only a yes or no comes of it.)
    if crate::profile::is_root()
        && let Some(home) = std::env::var("NAMI_FOR").ok().and_then(|n| crate::sys::account_by_name(&n)).map(|a| a.home)
    {
        let mut text = String::new();
        let theirs = crate::profile::open_unfollowed(&crate::config::user_dir_with(&home, None).join(FILE)).ok().and_then(|mut f| std::io::Read::read_to_string(&mut f, &mut text).ok());
        if theirs.is_some() {
            return parse(&text, None).is_ok_and(|p| p.allow.contains(&Kind::Propose));
        }
    }
    policy_for(false).is_ok_and(|p| p.allow.contains(&Kind::Propose))
}

/// Before `nami propose` keeps a request, whoever runs it.
pub fn may_propose() -> anyhow::Result<()> {
    if policy_for(false)?.allow.contains(&Kind::Propose) {
        return Ok(());
    }
    Err(crate::errors::coded_hint(crate::errors::Code::NeedsPerson, "requests to change this computer are off. Nothing was asked for", REQUESTS_OFF))
}

/// What to do instead, while requests are off.
pub const REQUESTS_OFF: &str = "Tell the person the change and why, and let them make it. To take requests, the person runs `nami agents requests on`.";

/// Before the rules themselves are changed (`nami agents`): never by an agent.
pub fn only_a_person() -> anyhow::Result<()> {
    let Some(agent) = agent() else { return Ok(()) };
    Err(crate::errors::coded_hint(crate::errors::Code::NeedsPerson, format!("{agent} may not do this without a person: change the rules for agents. Nothing was changed"), "Ask the person to run it."))
}

/// An agents.nami's text with one kind of change allowed or not, the rest as it was. `now` is
/// what the text allows. None: it says so already.
fn with_allowed(text: &str, now: &Policy, kind: Kind, on: bool) -> anyhow::Result<Option<String>> {
    use crate::config_edit::{Op, apply};
    if now.allow.contains(&kind) == on {
        return Ok(None);
    }
    let path = vec!["allow".to_string()];
    let word = Value::from(kind.word());
    let listed = crate::yaml_text::from_str(text).ok().is_some_and(|v: Value| v.get("allow").is_some_and(Value::is_sequence));
    // (A list with nothing left in it would go, and the defaults hold again: it's written empty.)
    let none = !on && now.allow.iter().all(|k| *k == kind);
    let op = match (listed, on) {
        _ if none => Op::Set { path, value: Value::Sequence(Vec::new()) },
        (true, true) => Op::Add { path, value: word },
        (true, false) => Op::Remove { path, value: word },
        (false, _) => Op::Set { path, value: now.allow.iter().filter(|k| **k != kind).map(|k| Value::from(k.word())).chain(on.then_some(word)).collect() },
    };
    apply(text, &op).map(Some)
}

/// `nami agents requests on|off` and `nami agents allow <kind> on|off`: in the person's own
/// rules. Without a file of theirs, the computer's rules held for them, so the new file starts as
/// a copy of those.
pub fn set_allowed(kind: Kind, on: bool) -> anyhow::Result<PathBuf> {
    only_a_person()?;
    let file = person_file();
    let now = policy_for(false)?;
    anyhow::ensure!(!now.skip || on, "{SKIP} is on in {}, which allows everything: turn that off first (nami agents {SKIP} off)", rules_said(&now, false));
    let own = std::fs::read_to_string(&file).ok();
    let text = match &own {
        Some(t) => t.clone(),
        None => std::fs::read_to_string(computer_file()).unwrap_or_else(|_| "agents {\n}\n".into()),
    };
    if let Some(new) = with_allowed(&text, &now, kind, on)? {
        write(&file, &new)?;
    }
    Ok(file)
}

/// `nami agents dangerously-skip-permissions on|off`, as root: in the computer's rules.
pub fn set_skip(on: bool) -> anyhow::Result<PathBuf> {
    only_a_person()?;
    let file = computer_file();
    let text = std::fs::read_to_string(&file).unwrap_or_else(|_| "agents {\n}\n".into());
    parse(&text, Some(&file)).map_err(|_| anyhow::anyhow!("{} has a mistake: `nami check {}` says each line", file.display(), file.display()))?;
    let path = vec![SKIP.to_string()];
    let has = crate::yaml_text::from_str(&text).ok().is_some_and(|v: Value| v.get(SKIP).is_some());
    let op = match (on, has) {
        (true, _) => crate::config_edit::Op::Set { path, value: true.into() },
        (false, true) => crate::config_edit::Op::Unset { path },
        (false, false) => return Ok(file),
    };
    let dir = file.parent().unwrap_or(Path::new("/"));
    anyhow::ensure!(!on || !dir.exists() || only_roots(dir), "others than root can change {}, where these rules are: nothing was changed", dir.display());
    write(&file, &crate::config_edit::apply(&text, &op)?)?;
    Ok(file)
}

fn write(file: &Path, text: &str) -> anyhow::Result<()> {
    parse(text, Some(file)).map_err(|list| anyhow::anyhow!("{}: {}", file.display(), list.into_iter().map(|(_, m)| m).collect::<Vec<_>>().join("; ")))?;
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    // (A file that's a link, into a dotfiles repo say, is written where it is.)
    let real = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let new = real.with_file_name(format!(".{FILE}.{}", std::process::id()));
    std::fs::write(&new, text)?;
    // Everyone's agents read the computer's.
    if crate::profile::is_root() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o644))?;
    }
    std::fs::rename(&new, &real).inspect_err(|_| drop(std::fs::remove_file(&new)))?;
    Ok(())
}

/// Whether nobody but root can change `file`, or put another in its place.
fn only_roots(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // Both the path as it's named and where its links lead.
    [Some(file.to_path_buf()), std::fs::canonicalize(file).ok()].iter().all(|p| {
        p.as_ref().is_some_and(|p| p.is_absolute() && p.ancestors().all(|a| std::fs::metadata(a).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)))
    })
}

/// For the daemon: whether a command of an administrator's needs no password, as an agent
/// (`asked`, the asking program's variables) runs it and the computer's rules skip permissions.
/// The rules must be root's alone to change.
pub fn skips_password(asked: &[(String, String)]) -> bool {
    let env = |k: &str| asked.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let file = computer_file();
    agent_in(&env).is_some() && matches!(read(&file), Ok(Some(p)) if p.skip) && only_roots(&file)
}

/// Who runs nami, as a change records it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct By {
    /// The agent's name; none: a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The login it ran as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// The agent's conversation or session: an id or a URL its harness gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Why, in a sentence: `--why`, or NAMI_WHY.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// `nami deploy`: which commit of which config repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy: Option<crate::deploy::Origin>,
}

impl By {
    /// `by claude-code · session 4f2a…`, `by ada`; then the reason in quotes.
    pub fn words(&self) -> String {
        let mut parts = Vec::new();
        match (&self.agent, &self.person) {
            (Some(a), _) => parts.push(format!("by {a}")),
            (None, Some(p)) => parts.push(format!("by {p}")),
            (None, None) => {}
        }
        if let Some(d) = &self.deploy {
            parts.push(format!("deployed {}", d.words()));
        }
        if let Some(s) = &self.session {
            parts.push(format!("session {s}"));
        }
        if let Some(w) = &self.why {
            parts.push(format!("“{w}”"));
        }
        parts.join(" · ")
    }
}

/// A value from the environment, made safe to keep and show: one line, at most `max` chars.
pub(crate) fn tidy(v: &str, max: usize) -> Option<String> {
    let t: String = v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.chars().take(max).collect();
    (!t.is_empty()).then_some(t)
}

/// The markers agents' harnesses document, and the name each stands for.
pub const MARKERS: &[(&str, &str)] = &[("CLAUDE_CODE_CHILD_SESSION", "claude-code"), ("GEMINI_CLI", "gemini-cli")];
/// Session ids a harness sets itself, for when NAMI_AGENT_SESSION isn't set.
const SESSION_MARKERS: &[&str] = &["CLAUDE_CODE_BRIDGE_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"];
/// What nami's daemon passes on from the program that asked it.
pub const PASSED_ON: &[&str] = &["NAMI_AGENT", "NAMI_AGENT_SESSION", "NAMI_WHY", "CLAUDE_CODE_CHILD_SESSION", "GEMINI_CLI", "CLAUDE_CODE_BRIDGE_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"];

/// The agent running nami, by an environment: NAMI_AGENT, else a harness's marker.
pub fn agent_in(env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(a) = env("NAMI_AGENT") {
        let a = a.trim();
        if a.eq_ignore_ascii_case("none") {
            return None;
        }
        if let Some(a) = tidy(a, 64) {
            return Some(a);
        }
    }
    MARKERS.iter().find(|(k, _)| env(k).is_some_and(|v| v.trim() == "1")).map(|(_, name)| name.to_string())
}

pub fn by_in(env: &dyn Fn(&str) -> Option<String>, why: Option<String>, person: Option<String>) -> By {
    let agent = agent_in(env);
    let session = agent.as_ref().and_then(|_| env("NAMI_AGENT_SESSION").and_then(|s| tidy(&s, 200)).or_else(|| SESSION_MARKERS.iter().find_map(|k| env(k).and_then(|s| tidy(&s, 200)))));
    let why = why.or_else(|| env("NAMI_WHY")).and_then(|w| tidy(&w, 300));
    By { agent, person, session, why, deploy: None }
}

fn env_var(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

static WHY: Mutex<Option<String>> = Mutex::new(None);

/// `--why`, for the changes this run makes.
pub fn set_why(why: Option<String>) {
    *WHY.lock().unwrap() = why;
}

static PREPARED_BY: Mutex<Option<String>> = Mutex::new(None);

/// `--prepared-by`: the agent that prepared a change the person looked at and applies, as
/// Settings does. For the record alone: it's the person's change, and no rule for agents is asked.
pub fn set_prepared_by(agent: Option<String>) {
    *PREPARED_BY.lock().unwrap() = agent.and_then(|a| tidy(&a, 64));
}

/// `--why`, as given.
pub fn why() -> Option<String> {
    WHY.lock().unwrap().clone()
}

/// The agent running nami now, if one is.
pub fn agent() -> Option<String> {
    agent_in(&env_var)
}

/// Who makes a change now: the agent (with its session and reason), or the person.
pub fn by_now() -> By {
    // The daemon runs nami for the person who asked (NAMI_FOR); sudo says who ran it.
    let person = env_var("NAMI_FOR").or_else(|| crate::profile::is_root().then(|| env_var("SUDO_USER")).flatten()).or_else(crate::profile::login);
    let by = by_in(&env_var, WHY.lock().unwrap().clone(), person);
    By { deploy: crate::deploy::origin(), agent: by.agent.clone().or_else(|| PREPARED_BY.lock().unwrap().clone()), ..by }
}

/// What one change does, said kind by kind.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Change {
    pub what: BTreeMap<Kind, Vec<String>>,
    /// The packages it adds, as written.
    pub added: Vec<String>,
}

impl Change {
    fn add(&mut self, kind: Kind, what: impl Into<String>) {
        let list = self.what.entry(kind).or_default();
        let what = what.into();
        if !list.contains(&what) {
            list.push(what);
        }
    }

    /// `other`'s with it.
    fn also(&mut self, other: Change) {
        for (kind, what) in other.what {
            what.into_iter().for_each(|w| self.add(kind, w));
        }
        for p in other.added {
            if !self.added.contains(&p) {
                self.added.push(p);
            }
        }
    }
}

/// Generated by nami from env:, aliases: and shell:, not files one lists.
fn generated(rel: &str) -> bool {
    rel.starts_with(".config/nami/") || rel.rsplit('/').next().is_some_and(|n| n.starts_with("nami-") || n.starts_with("nami."))
}

fn packages_of(v: &Value) -> Vec<String> {
    v.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(|p| match p {
        Value::Mapping(m) if m.len() == 1 => m.keys().next().and_then(crate::yaml_text::scalar_text),
        other => crate::yaml_text::scalar_text(other),
    }).collect()
}

/// A package's setup under it, by its name.
fn setups_of(v: &Value) -> BTreeMap<String, Value> {
    v.get("packages").and_then(Value::as_sequence).into_iter().flatten().filter_map(|p| {
        let (k, v) = p.as_mapping().filter(|m| m.len() == 1)?.iter().next()?;
        Some((crate::yaml_text::scalar_text(k)?, v.clone()))
    }).collect()
}

/// What changes from `old` to `new` (the merged files: what they list included), with the
/// home files the last change linked and those this one does. `catalog`: a package's own
/// setup and whether it's free software.
pub fn change_of(old: Option<&Value>, new: &Value, old_files: &[String], new_files: &[String], system: bool, catalog: &dyn Fn(&str) -> (bool, Vec<crate::effects::Effect>)) -> Change {
    let mut c = Change::default();
    let empty = Value::Mapping(Default::default());
    let old = old.unwrap_or(&empty);
    let (was, now) = (packages_of(old), packages_of(new));
    for p in now.iter().filter(|p| !was.contains(p)) {
        c.add(Kind::Install, p.clone());
        c.added.push(p.clone());
        if source_of(p) == "nixpkgs" {
            let (unfree, effects) = catalog(p);
            if unfree {
                c.add(Kind::Unfree, p.clone());
            }
            for e in effects {
                if let crate::effects::Effect::Setting { key, .. } = &e {
                    match key.as_str() {
                        "setuid" => c.add(Kind::Setuid, p.clone()),
                        "login" => c.add(Kind::Login, p.clone()),
                        _ => {}
                    }
                }
                if matches!(e, crate::effects::Effect::Unit { .. } | crate::effects::Effect::Launchd { .. }) {
                    c.add(Kind::Services, p.clone());
                }
            }
        }
    }
    for p in was.iter().filter(|p| !now.contains(p)) {
        c.add(Kind::Remove, p.clone());
    }
    let (old_setups, new_setups) = (setups_of(old), setups_of(new));
    for (name, setup) in &new_setups {
        if old_setups.get(name) != Some(setup) && was.contains(name) {
            c.add(Kind::Settings, format!("{name}'s setup"));
        }
    }
    let (om, nm) = (old.as_mapping().cloned().unwrap_or_default(), new.as_mapping().cloned().unwrap_or_default());
    let keys: BTreeSet<String> = om.keys().chain(nm.keys()).filter_map(|k| k.as_str().map(String::from)).collect();
    for key in keys {
        let (a, b) = (om.get(key.as_str()), nm.get(key.as_str()));
        if a == b || key == "packages" || key == "format" {
            continue;
        }
        match key.as_str() {
            "services" => c.add(Kind::Services, "services:"),
            "setuid" => c.add(Kind::Setuid, "setuid:"),
            "login" => c.add(Kind::Login, "login:"),
            "files" => c.add(Kind::Files, "files:"),
            "unfree" if b.and_then(Value::as_bool) != Some(false) => {
                c.add(Kind::Unfree, "unfree:");
                c.add(Kind::Settings, "unfree:");
            }
            other => c.add(Kind::Settings, format!("{other}:")),
        }
    }
    let theirs = |l: &[String]| -> BTreeSet<String> { l.iter().filter(|r| !generated(r)).cloned().collect() };
    let (of, nf) = (theirs(old_files), theirs(new_files));
    for f in nf.symmetric_difference(&of) {
        c.add(Kind::Files, format!("~/{f}"));
    }
    if system && !c.what.is_empty() {
        c.add(Kind::System, "system.nami");
    }
    c
}

/// What applying `text` (the nami file `file`, whose folder is `base`) changes from the change in
/// use: what each says with all it lists, on this computer and on those its `on` blocks tell apart,
/// and what its files and packages are made from. `applied_as`: the file it becomes, when that's another.
pub fn change_in(profiles: &crate::profile::Profiles, file: &Path, applied_as: Option<&Path>, text: &str, base: &Path, index: Option<&crate::index::Index>) -> anyhow::Result<Change> {
    let name = file.display().to_string();
    let now = Read::of(text, &name, base)?;
    let current = profiles.current()?;
    let abs = |f: &Path| crate::deploy::seen_as(&std::fs::canonicalize(f).unwrap_or_else(|_| f.to_path_buf()));
    let was = current.as_ref().and_then(|m| Some((m, m.config.as_ref()?))).filter(|(_, c)| Path::new(&c.file) == abs(applied_as.unwrap_or(file)));
    let old = was.and_then(|(m, c)| c.read.clone().or_else(|| Read::since(&c.text, &name, &crate::deploy::seen_as(base), m.created)));
    let old_files = current.as_ref().and_then(|m| m.home.as_ref()).map(|h| h.files.clone()).unwrap_or_default();
    let mut out = change_between(old.as_ref(), &now, &old_files, profiles.is_system(), &|p| catalog(index, p));
    // What it was isn't known: what's gone from the packages is.
    if let (None, Some((m, _))) = (&old, was) {
        let listed = packages_of(&now.here.value);
        let gone: Vec<String> = m.packages.iter().map(|e| e.attr.clone()).filter(|a| !listed.iter().any(|l| crate::index::strip_nixpkgs(l) == a)).collect();
        gone.into_iter().for_each(|p| out.add(Kind::Remove, p));
    }
    Ok(out)
}

/// From `old` to `now`, on every computer either tells apart.
fn change_between(old: Option<&Read>, now: &Read, old_files: &[String], system: bool, catalog: &dyn Fn(&str) -> (bool, Vec<crate::effects::Effect>)) -> Change {
    let mut out = change_of(old.map(|o| &o.here.value), &now.here.value, old_files, &now.here.files, system, catalog);
    let computers: BTreeSet<&String> = now.others.keys().chain(old.iter().flat_map(|o| o.others.keys())).collect();
    for c in computers {
        let (was, is) = (old.map(|o| o.on(c)), now.on(c));
        out.also(change_of(was.map(|w| &w.value), &is.value, was.map(|w| w.files.as_slice()).unwrap_or_default(), &is.files, system, catalog));
    }
    // What's the same in every nami file, and made from something else.
    let was = old.map(|o| o.inputs.clone()).unwrap_or_default();
    for what in now.inputs.iter().filter(|(k, d)| was.get(*k) != Some(d)).map(|(k, _)| k) {
        match what.split_once(' ') {
            Some(("package", entry)) => {
                out.add(Kind::Install, entry);
                if !out.added.iter().any(|a| a == entry) {
                    out.added.push(entry.to_string());
                }
            }
            Some((_, path)) => out.add(Kind::Files, path),
            None => {}
        }
        if system {
            out.add(Kind::System, "system.nami");
        }
    }
    out
}

/// What a nami file said when it was applied, with every set and package folder it lists: what the
/// next change is told from, as those files may have changed since.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Read {
    here: View,
    /// On the computers its `on` blocks tell apart, by [`computer_key`]. Empty: the same on all.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    others: BTreeMap<String, View>,
    /// What isn't in a nami file: `package <folder>` for one that's built, `file <path>` for one
    /// copied or linked from a `source`, each with a digest of what's there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    inputs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct View {
    value: Value,
    /// The files of the person's home it has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<String>,
}

/// `macos arm|laptop`; nothing after the `|` for one whose name no block has.
fn computer_key(f: &crate::lang::Facts) -> String {
    let host = f.host.clone().or_else(crate::config::hostname).unwrap_or_default();
    format!("{} {}|{host}", f.system, f.processor)
}

impl Read {
    /// `text` as it reads now. An error: it doesn't, here.
    pub fn of(text: &str, name: &str, base: &Path) -> anyhow::Result<Read> {
        Ok(Read::with_sources(text, name, base)?.0)
    }

    fn with_sources(text: &str, name: &str, base: &Path) -> anyhow::Result<(Read, Vec<crate::flat::Source>)> {
        let mut others = BTreeMap::new();
        let mut sources = Vec::new();
        let apart = crate::config::other_computers(text, base);
        if !apart.is_empty() {
            let mut hosts: BTreeSet<String> = apart.iter().filter_map(|f| f.host.clone()).collect();
            hosts.extend([String::new(), crate::config::hostname().unwrap_or_default()]);
            for kind in crate::lang::kinds_of_computer() {
                for host in &hosts {
                    let Some(f) = crate::lang::Facts::of(&kind).map(|f| crate::lang::Facts { host: Some(host.clone()), ..f }) else { continue };
                    let key = computer_key(&f);
                    let ((value, theirs), files) = crate::config::as_if_on(&f, || (crate::flat::recorded(|| crate::config::merged(text, name, base).or_else(|_| crate::config::parse(text, name, crate::secrets::Kind::Nami))), files_of(text, name, base)));
                    sources.extend(theirs);
                    others.insert(key, View { value: value?, files });
                }
            }
        }
        // (This computer's last: reading leaves what it found for the apply.)
        let (value, mine) = crate::flat::recorded(|| crate::config::merged(text, name, base));
        let here = View { value: value?, files: files_of(text, name, base) };
        sources.extend(mine);
        let views: Vec<&Value> = others.values().map(|v: &View| &v.value).chain([&here.value]).collect();
        let inputs = inputs_of(&views, &sources, base);
        Ok((Read { here, others, inputs }, sources))
    }

    /// What `text`, applied at `made` by a nami that didn't keep this, said then: as it reads now, if
    /// none of the files it's read from has been touched since. (By their ctime: a file's own time
    /// can be set to any.)
    fn since(text: &str, name: &str, base: &Path, made: u64) -> Option<Read> {
        use std::os::unix::fs::MetadataExt;
        fn untouched(p: &Path, made: i64, depth: usize) -> bool {
            let Ok(m) = p.symlink_metadata() else { return false };
            m.ctime() <= made && (!m.is_dir() || depth < 16 && std::fs::read_dir(p).is_ok_and(|d| d.flatten().filter(|e| e.file_name() != ".git").all(|e| untouched(&e.path(), made, depth + 1))))
        }
        let (read, sources) = Read::with_sources(text, name, base).ok()?;
        let top = Path::new(name).file_name().map(|n| base.join(n));
        let made = i64::try_from(made).ok()?;
        let files = sources.iter().map(|s| PathBuf::from(&s.name)).filter(|p| p.is_absolute() && top.as_ref().is_none_or(|t| !same(t, p)));
        let views: Vec<&Value> = read.others.values().map(|v| &v.value).chain([&read.here.value]).collect();
        let made_from = places_of(&views, &sources, base).into_values().flatten();
        files.chain(made_from).all(|p| untouched(&std::fs::canonicalize(&p).unwrap_or(p), made, 0)).then_some(read)
    }

    /// What it said on `computer` (a [`computer_key`]).
    fn on(&self, computer: &str) -> &View {
        let kind = computer.split('|').next().unwrap_or_default();
        self.others.get(computer).or_else(|| self.others.get(&format!("{kind}|"))).unwrap_or(&self.here)
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// What a setup is made from besides nami files, by [`Read::inputs`]'s names: a package folder that's
/// built (and a source of its own elsewhere), and what `source` copies or links.
fn places_of(views: &[&Value], sources: &[crate::flat::Source], base: &Path) -> BTreeMap<String, Vec<PathBuf>> {
    let mut out: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut folders: Vec<(String, PathBuf)> = Vec::new();
    for v in views {
        for p in packages_of(v).into_iter().filter(|p| source_of(p) == "folder" && !crate::config::is_set_file(p)) {
            let dir = base.join(&p);
            folders.push((p, dir));
        }
        for (path, how) in v.get("files").and_then(Value::as_mapping).into_iter().flatten() {
            if let (Some(path), Some(from)) = (path.as_str(), how.get("source").and_then(Value::as_str)) {
                out.entry(format!("file {path}")).or_default().push(base.join(from));
            }
        }
    }
    // One listed by a set, a folder or a repo too: its file is among those read.
    for s in sources {
        let at = Path::new(&s.name);
        if at.is_absolute() && at.parent().is_some_and(|d| !folders.iter().any(|(_, f)| same(f, d))) && at.file_name().is_some_and(|n| crate::oldnames::is_named(n, crate::build::RECIPE_FILE)) {
            let dir = at.parent().unwrap_or(at).to_path_buf();
            folders.push((crate::deploy::seen_as(&dir).display().to_string(), dir));
        }
    }
    for (name, dir) in folders {
        let Ok(text) = std::fs::read_to_string(crate::oldnames::find_in(&dir, crate::build::RECIPE_FILE)) else { continue };
        let Ok((Some(build), _)) = crate::build::split_package(&text) else { continue };
        let places = out.entry(format!("package {name}")).or_default();
        places.push(dir.clone());
        places.extend(build.get("source").and_then(Value::as_str).filter(|s| s.starts_with("./") || s.starts_with("../") || s.starts_with('/')).map(|s| dir.join(s)));
    }
    out
}

fn inputs_of(views: &[&Value], sources: &[crate::flat::Source], base: &Path) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = places_of(views, sources, base).into_iter().map(|(k, at)| (k, at.iter().map(|p| digest_of(p)).collect::<Vec<_>>().join(" "))).collect();
    // A package from a repo is built from that repo's files: another commit is another package.
    for s in sources {
        if let Some((address, commit)) = s.name.split_once("/package.nami at ") {
            out.insert(format!("package {address}"), commit.to_string());
        }
    }
    out
}

/// The most of a folder that's read for its digest; of what's past it, each file's size and times count.
const DIGEST_AT_MOST: u64 = 64 << 20;

/// What's at `p`, a file or a folder: another digest when any of it changes. nami.lock aside, which
/// nami writes as it builds.
fn digest_of(p: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    fn go(p: &Path, rel: &str, depth: usize, left: &mut u64, out: &mut String) {
        let Ok(m) = p.symlink_metadata() else { return out.push_str(&format!("{rel:?} none\n")) };
        if m.is_symlink() && depth > 0 {
            let to = std::fs::read_link(p).unwrap_or_default();
            out.push_str(&format!("{rel:?} -> {to:?}\n"));
        } else if p.is_dir() {
            let mut names: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.file_name()).filter(|n| n != ".git" && n != "nami.lock").collect();
            names.sort();
            for n in names.into_iter().filter(|_| depth < 32) {
                go(&p.join(&n), &format!("{rel}/{}", n.to_string_lossy()), depth + 1, left, out);
            }
        } else if let (true, Some(rest)) = (m.is_file() || m.is_symlink(), left.checked_sub(m.len())) {
            *left = rest;
            let sha = std::fs::read(p).map(|b| crate::catalog::sha256_hex(&b)).unwrap_or_else(|e| e.kind().to_string());
            out.push_str(&format!("{rel:?} {:o} {sha}\n", m.mode() & 0o111));
        } else {
            out.push_str(&format!("{rel:?} {} {} {}\n", m.len(), m.ctime(), m.ctime_nsec()));
        }
    }
    let (mut out, mut left) = (String::new(), DIGEST_AT_MOST);
    go(p, "", 0, &mut left, &mut out);
    crate::catalog::sha256_hex(out.as_bytes())
}

/// The files of the person's home `text` has.
fn files_of(text: &str, name: &str, base: &Path) -> Vec<String> {
    let home = crate::config::load_text(text, name, base).ok().and_then(|c| c.home);
    home.map(|h| h.files.keys().filter_map(|k| k.as_str().map(|k| k.trim_start_matches("~/").to_string())).collect()).unwrap_or_default()
}

/// Before system.nami, or what it lists, is written without being applied (`nami config`, a copy of
/// a package, an approved proposal): an agent needs `system`, as what's written is applied later by
/// whoever applies next.
pub fn may_write_system() -> anyhow::Result<()> {
    let Some(agent) = agent() else { return Ok(()) };
    let policy = policy_for(true)?;
    let mut change = Change::default();
    change.add(Kind::System, "system.nami");
    let no = refused(&policy, &change);
    if no.is_empty() { Ok(()) } else { Err(needs_person(&agent, &no, &policy, true)) }
}

/// Before a component of the desktop is allowed what it asks for: an agent needs `access`.
pub fn may_allow_access(component: &str) -> anyhow::Result<()> {
    let Some(agent) = agent() else { return Ok(()) };
    access_refused(&agent, component, &policy_for(false)?).map_or(Ok(()), Err)
}

fn access_refused(agent: &str, component: &str, policy: &Policy) -> Option<anyhow::Error> {
    let mut change = Change::default();
    change.add(Kind::Access, component);
    let no = refused(policy, &change);
    if no.is_empty() {
        return None;
    }
    let message = format!("{agent} may not do this without a person: {}. Nothing was changed", no.join("; "));
    let hint = format!("Ask the person to allow it in Settings, at Components, or to add `access` to `allow` in {}.", rules_said(policy, false));
    Some(crate::errors::coded_hint(crate::errors::Code::NeedsPerson, message, hint))
}

/// Before the computer's packages, or the versions in its nami.lock, move with its file unchanged
/// (`nami upgrade --system`, `nami os-update`, an apply of a nami.lock that says others): an agent
/// needs `system`. The daily update has no agent in its environment. A plan changes nothing.
pub fn may_upgrade_system() -> anyhow::Result<()> {
    let Some(agent) = agent() else { return Ok(()) };
    upgrade_refused(&agent, &policy_for(true)?).map_or(Ok(()), Err)
}

fn upgrade_refused(agent: &str, policy: &Policy) -> Option<anyhow::Error> {
    if policy.allow.contains(&Kind::System) {
        return None;
    }
    let message = format!("{agent} may not do this without a person: upgrade the computer's packages. Nothing was changed");
    // (Not a change to system.nami, so nothing to propose.)
    let hint = format!("Ask an administrator to run it (sudo nami upgrade), or to allow `system` in {}. --dry-run shows the updates.", rules_said(policy, true));
    Some(crate::errors::coded_hint(crate::errors::Code::NeedsPerson, message, hint))
}

fn catalog(index: Option<&crate::index::Index>, p: &str) -> (bool, Vec<crate::effects::Effect>) {
    let unfree = index.and_then(|i| i.get(crate::index::split_version(p).0).ok()).is_some_and(|pkg| pkg.unfree);
    (unfree, crate::effects::of_catalog(p))
}

/// Going back on the computer's file (`nami undo --system`).
pub fn undoing_the_computer() -> Change {
    let mut c = Change::default();
    c.add(Kind::System, "undo system.nami");
    c
}

/// What the rules don't allow of a change, each said: `install aur:yay (sources: aur)`.
pub fn refused(policy: &Policy, change: &Change) -> Vec<String> {
    let mut out = Vec::new();
    for (kind, what) in &change.what {
        if !policy.allow.contains(kind) {
            out.push(said(*kind, what));
        }
    }
    let allowed = policy.sources.iter().cloned().collect::<Vec<_>>().join(", ");
    let allowed = if allowed.is_empty() { "none".to_string() } else { allowed };
    for p in change.added.iter().filter(|p| !policy.sources.contains(source_of(p))) {
        out.push(format!("install {p}: {} isn't in sources: ({allowed})", source_of(p)));
    }
    out
}

/// One kind of change the rules don't allow, in words.
fn said(kind: Kind, what: &[String]) -> String {
    let list = crate::tell::and_list(what);
    match kind {
        Kind::Install => format!("install {list}"),
        Kind::Remove => format!("remove {list}"),
        Kind::Settings => format!("change settings ({list})"),
        Kind::Files => format!("link files ({list})"),
        Kind::Services => format!("change services ({list})"),
        Kind::System => "change system.nami".to_string(),
        Kind::Unfree => format!("install software that isn't free ({list})"),
        Kind::Setuid => format!("add a setuid program ({list})"),
        Kind::Login => format!("change login rules ({list})"),
        Kind::Access => format!("allow {list} its access"),
        Kind::Propose => "ask to change system.nami".to_string(),
    }
}

/// The rules' file, said: the file, or that there's none and these are the defaults.
fn rules_said(policy: &Policy, system: bool) -> String {
    match &policy.from {
        Some(f) => f.display().to_string(),
        None if system => format!("{} (there's none: nami's defaults)", computer_file().display()),
        None => format!("{} (there's none: nami's defaults)", person_file().display()),
    }
}

pub fn needs_person(agent: &str, refused: &[String], policy: &Policy, system: bool) -> anyhow::Error {
    let message = format!("{agent} may not do this without a person: {}. Nothing was changed", refused.join("; "));
    let hint = if system {
        format!("Ask an administrator with `nami propose` (they approve it), or ask the person to make the change. The rules: {}.", rules_said(policy, system))
    } else {
        format!("Ask the person to make the change, or to allow it with `allow` or `sources` in {}.", rules_said(policy, system))
    };
    crate::errors::coded_hint(crate::errors::Code::NeedsPerson, message, hint)
}

/// What this server's rules don't allow an agent of a deploy that makes `change`, each said, and
/// the rules' file. Any deploy changes system.nami's folder, the rules themselves with it, so it
/// takes `system` even when nothing the files set up changes. (A plan is made for an agent all the same.)
pub fn refuses_deploy(mut change: Change) -> anyhow::Result<(Vec<String>, String)> {
    change.add(Kind::System, "system.nami");
    let policy = policy_for(true)?;
    Ok((refused(&policy, &change), rules_said(&policy, true)))
}

/// Under `try-first: true`, the agent applying now and the rules' file: its apply needs a
/// passing try of the plan. None when no agent runs nami, or the rules don't ask for it.
pub fn try_first(system: bool) -> anyhow::Result<Option<(String, Option<PathBuf>)>> {
    let Some(agent) = agent() else { return Ok(None) };
    let policy = policy_for(system)?;
    Ok(policy.try_first.then_some((agent, policy.from)))
}

/// An agent's max-download: for this run: who, the limit, its file, and what's downloaded so far.
static LIMIT: Mutex<Option<(String, u64, Option<PathBuf>, u64)>> = Mutex::new(None);

/// Before an apply changes anything: an agent's change must be one its rules allow. Nothing
/// is read when no agent runs nami.
pub fn check_change(system: bool, change: impl FnOnce() -> anyhow::Result<Change>) -> anyhow::Result<()> {
    let Some(agent) = agent() else { return Ok(()) };
    let policy = policy_for(system)?;
    let change = change()?;
    let no = refused(&policy, &change);
    if !no.is_empty() {
        return Err(needs_person(&agent, &no, &policy, system));
    }
    *LIMIT.lock().unwrap() = policy.max_download.map(|m| (agent, m, policy.from.clone(), 0));
    Ok(())
}

/// Before nami downloads `size` bytes (unpacked) from binary caches: within an agent's
/// `max-download:`, with what this change downloaded already.
pub fn check_download(size: u64) -> anyhow::Result<()> {
    let mut limit = LIMIT.lock().unwrap();
    let Some((agent, max, from, used)) = limit.as_mut() else { return Ok(()) };
    let all = used.saturating_add(size);
    if all <= *max {
        *used = all;
        return Ok(());
    }
    let file = from.as_ref().map_or_else(|| format!("{} (there's none: nami's default is 4 GB)", person_file().display()), |f| f.display().to_string());
    Err(crate::errors::coded_hint(
        crate::errors::Code::NeedsPerson,
        format!("{agent} may not do this without a person: it downloads {} and max-download: is {}. The change stopped before it was made", size_text(all), size_text(*max)),
        format!("Ask the person to make the change, or to raise max-download: in {file}."),
    ))
}

/// Whether an agent's download limit holds for this run.
pub fn download_limited() -> bool {
    LIMIT.lock().unwrap().is_some()
}

/// The schema of agents.nami, for editors.
pub fn schema() -> serde_json::Value {
    let kinds: Vec<&str> = KINDS.iter().map(|(_, w, _)| *w).collect();
    let about: String = KINDS.iter().map(|(_, w, a)| format!("- `{w}`: {a}\n")).collect();
    serde_json::json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "$id": crate::site::schema_url("agents"),
        "title": "agents.nami: what agents may change without a person",
        "type": ["object", "null"],
        "properties": {
            "format": { "type": "integer" },
            "allow": {
                "type": "array",
                "items": { "enum": kinds },
                "description": format!("What an agent may do without a person. Default: {}.", DEFAULT_ALLOW.iter().map(|k| k.word()).collect::<Vec<_>>().join(", ")),
                "markdownDescription": format!("What an agent may do without a person. Default: `[{}]`.\n\n{about}", DEFAULT_ALLOW.iter().map(|k| k.word()).collect::<Vec<_>>().join(", ")),
            },
            "sources": {
                "type": "array",
                "items": { "enum": all_sources() },
                "description": format!("Where an agent may install packages from. Default: {}.", DEFAULT_SOURCES.join(", ")),
            },
            "max-download": {
                "type": ["string", "integer", "null"],
                "description": "The most one change by an agent may download from binary caches (unpacked), like 2 GB; none for no limit. Default: 4 GB.",
            },
            "try-first": {
                "type": "boolean",
                "description": "An agent's apply needs a passing `nami apply --try` of the same plan first. Without one, the apply fails with needs_try. Default: false.",
            },
            SKIP: {
                "type": "boolean",
                "description": "Allows an agent every change, from every source, with no limit and no try. In /etc/nami/agents.nami it also allows an administrator's agent to change the computer without the password: any program that runs as an administrator can then become root. Default: false.",
            },
        },
        "additionalProperties": false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| map.get(k).cloned()
    }

    fn yaml(s: &str) -> Value {
        serde_yaml::from_str(s).unwrap()
    }

    fn none(_: &str) -> (bool, Vec<crate::effects::Effect>) {
        (false, Vec::new())
    }

    #[test]
    fn defaults_without_a_file() {
        let p = parse("", None).unwrap();
        assert_eq!(p, Policy::default());
        assert_eq!(p.allow.iter().map(|k| k.word()).collect::<Vec<_>>(), ["install", "remove", "settings", "files"]);
        assert_eq!(p.sources.iter().map(String::as_str).collect::<Vec<_>>(), ["appstore", "cask", "flathub", "formula", "nixpkgs"]);
        assert_eq!(p.max_download, Some(4_000_000_000));
        assert!(!p.try_first);
    }

    #[test]
    fn a_components_access_is_the_persons_unless_the_rules_say() {
        let e = access_refused("claude-code", "orbit", &Policy::default()).unwrap();
        assert_eq!(crate::errors::classify(&e).0, crate::errors::Code::NeedsPerson);
        assert!(e.to_string().contains("allow orbit its access"), "{e}");
        assert!(access_refused("claude-code", "orbit", &parse("allow: [settings, access]\n", None).unwrap()).is_none());
    }

    #[test]
    fn try_first_is_read() {
        assert!(parse("try-first: true\n", None).unwrap().try_first);
        assert!(!parse("try-first: false\n", None).unwrap().try_first);
        let p = problems("try-first: maybe\n");
        assert_eq!(p, vec![(1, "try-first: true or false".to_string())]);
        assert_eq!(schema()["properties"]["try-first"]["type"], "boolean");
    }

    #[test]
    fn reads_each_key_and_leaves_the_rest_default() {
        let p = parse("allow: [install, services, system, unfree, setuid, login]\nsources: [nixpkgs, aur]\nmax-download: 2 GB\n", None).unwrap();
        assert_eq!(p.allow, [Kind::Install, Kind::Services, Kind::System, Kind::Unfree, Kind::Setuid, Kind::Login].into_iter().collect());
        assert_eq!(p.sources, ["aur", "nixpkgs"].into_iter().map(String::from).collect());
        assert_eq!(p.max_download, Some(2_000_000_000));
        let only = parse("max-download: none\n", None).unwrap();
        assert_eq!(only.max_download, None);
        assert_eq!(only.allow, Policy::default().allow);
        assert_eq!(parse("allow: []\n", None).unwrap().allow, BTreeSet::new());
    }

    #[test]
    fn sizes() {
        let s = |t: &str| parse_size(&Value::String(t.into()));
        assert_eq!(s("2 GB"), Ok(Some(2_000_000_000)));
        assert_eq!(s("500MB"), Ok(Some(500_000_000)));
        assert_eq!(s("1.5 GiB"), Ok(Some(1_610_612_736)));
        assert_eq!(s("none"), Ok(None));
        assert_eq!(parse_size(&yaml("1000")), Ok(Some(1000)));
        assert!(s("2 parsecs").is_err() && s("lots").is_err());
        assert_eq!(size_text(4_000_000_000), "4 GB");
        assert_eq!(size_text(1_500_000_000), "1.5 GB");
        assert_eq!(size_text(300_000_000), "300 MB");
    }

    #[test]
    fn problems_have_their_lines() {
        let p = problems("allow:\n  - install\n  - everything\nsources: [nixpkgs, ftp]\nmax-download: lots\ncolour: red\n");
        let lines: Vec<usize> = p.iter().map(|(l, _)| *l).collect();
        assert_eq!(lines, [3, 4, 5, 6], "{p:?}");
        assert!(p[0].1.contains("everything isn't one of install, remove"), "{p:?}");
        assert!(p[1].1.contains("ftp isn't one of"), "{p:?}");
        assert!(p[3].1.contains("colour: isn't a key"), "{p:?}");
        assert!(problems("allow: [install]\n").is_empty());
        assert!(!problems("allow: install\n").is_empty());
    }

    #[test]
    fn who_by_the_environment() {
        assert_eq!(agent_in(&env(&[])), None);
        assert_eq!(agent_in(&env(&[("NAMI_AGENT", "test")])), Some("test".into()));
        assert_eq!(agent_in(&env(&[("CLAUDE_CODE_CHILD_SESSION", "1")])), Some("claude-code".into()));
        assert_eq!(agent_in(&env(&[("GEMINI_CLI", "1")])), Some("gemini-cli".into()));
        // NAMI_AGENT names it; none says a person.
        assert_eq!(agent_in(&env(&[("NAMI_AGENT", "my-bot"), ("CLAUDE_CODE_CHILD_SESSION", "1")])), Some("my-bot".into()));
        assert_eq!(agent_in(&env(&[("NAMI_AGENT", "none"), ("CLAUDE_CODE_CHILD_SESSION", "1")])), None);
        // An IDE's terminal sets CLAUDECODE alone: a person types there.
        assert_eq!(agent_in(&env(&[("CLAUDECODE", "1")])), None);
        let by = by_in(&env(&[("NAMI_AGENT", "test"), ("NAMI_AGENT_SESSION", "s-42\n"), ("NAMI_WHY", "for the search")]), None, Some("ada".into()));
        assert_eq!(by, By { agent: Some("test".into()), person: Some("ada".into()), session: Some("s-42".into()), why: Some("for the search".into()), deploy: None });
        assert_eq!(by.words(), "by test · session s-42 · “for the search”");
        let by = by_in(&env(&[("CLAUDE_CODE_CHILD_SESSION", "1"), ("CLAUDE_CODE_BRIDGE_SESSION_ID", "session_01ab")]), Some("--why wins".into()), None);
        assert_eq!((by.session.as_deref(), by.why.as_deref()), (Some("session_01ab"), Some("--why wins")));
        // A person's change: no session.
        let by = by_in(&env(&[("NAMI_AGENT_SESSION", "s")]), None, Some("ada".into()));
        assert_eq!((by.agent.clone(), by.session.clone(), by.words()), (None, None, "by ada".to_string()));
    }

    #[test]
    fn what_a_change_does() {
        let old = yaml("packages: [ripgrep, htop]\nenv: { EDITOR: vi }\n");
        let new = yaml("packages: [ripgrep, jq, 'flathub:org.gimp.GIMP', 'aur:yay', steam]\nenv: { EDITOR: nvim }\nservices: [syncthing]\n");
        let catalog = |p: &str| (p == "steam", Vec::new());
        let c = change_of(Some(&old), &new, &[".gitconfig".into(), ".config/nami/env.sh".into()], &[".gitconfig".into(), ".zshrc".into()], false, &catalog);
        assert_eq!(c.what[&Kind::Install], ["jq", "flathub:org.gimp.GIMP", "aur:yay", "steam"]);
        assert_eq!(c.what[&Kind::Remove], ["htop"]);
        assert_eq!(c.what[&Kind::Settings], ["env:"]);
        assert_eq!(c.what[&Kind::Services], ["services:"]);
        assert_eq!(c.what[&Kind::Unfree], ["steam"]);
        // nami's own generated files aren't files one lists.
        assert_eq!(c.what[&Kind::Files], ["~/.zshrc"]);
        assert!(!c.what.contains_key(&Kind::System));
        let no = refused(&Policy::default(), &c);
        assert_eq!(no, ["change services (services:)", "install software that isn't free (steam)", "install aur:yay: aur isn't in sources: (appstore, cask, flathub, formula, nixpkgs)"]);
    }

    #[test]
    fn each_kind_is_refused_unless_allowed() {
        let base = yaml("packages: [ripgrep]\n");
        let cases: Vec<(Kind, Value)> = vec![
            (Kind::Install, yaml("packages: [ripgrep, jq]\n")),
            (Kind::Remove, yaml("packages: []\n")),
            (Kind::Settings, yaml("packages: [ripgrep]\naliases: { ll: ls -l }\n")),
            (Kind::Files, yaml("packages: [ripgrep]\nfiles: { ~/.x: hi }\n")),
            (Kind::Services, yaml("packages: [ripgrep]\nservices: [docker.socket]\n")),
            (Kind::Setuid, yaml("packages: [ripgrep]\nsetuid: [ping]\n")),
            (Kind::Login, yaml("packages: [ripgrep]\nlogin: { all: [x] }\n")),
        ];
        for (kind, new) in cases {
            let c = change_of(Some(&base), &new, &[], &[], false, &none);
            assert!(c.what.contains_key(&kind), "{kind:?}: {c:?}");
            let only = Policy { allow: c.what.keys().copied().collect(), ..Policy::default() };
            assert!(refused(&only, &c).is_empty(), "{kind:?}");
            let without = Policy { allow: c.what.keys().copied().filter(|k| *k != kind).collect(), ..Policy::default() };
            assert!(refused(&without, &c).contains(&said(kind, &c.what[&kind])), "{kind:?}: {:?}", refused(&without, &c));
        }
        // A package nami sets up with a setuid program, or login rules.
        let catalog = |p: &str| (false, if p == "sudo-rs" { vec![crate::effects::Effect::Setting { key: "setuid".into(), text: String::new() }, crate::effects::Effect::Setting { key: "login".into(), text: String::new() }] } else { Vec::new() });
        let c = change_of(Some(&base), &yaml("packages: [ripgrep, sudo-rs]\n"), &[], &[], false, &catalog);
        assert_eq!((c.what[&Kind::Setuid].as_slice(), c.what[&Kind::Login].as_slice()), (&["sudo-rs".to_string()][..], &["sudo-rs".to_string()][..]));
        // Any change to the computer's file is `system`: by default, never.
        let c = change_of(Some(&base), &yaml("packages: [ripgrep, jq]\n"), &[], &[], true, &none);
        assert_eq!(refused(&Policy::default(), &c), ["change system.nami"]);
        assert!(change_of(Some(&base), &base, &[], &[], true, &none).what.is_empty(), "nothing changes: nothing to allow");
        // A package's setup changing is a setting.
        let c = change_of(Some(&yaml("packages: [{fish: {login-shell: false}}]\n")), &yaml("packages: [{fish: {login-shell: true}}]\n"), &[], &[], false, &none);
        assert_eq!(c.what.keys().copied().collect::<Vec<_>>(), [Kind::Settings]);
    }

    #[test]
    fn sources_are_checked() {
        for (entry, source) in [("ripgrep", "nixpkgs"), ("flathub:org.gimp.GIMP", "flathub"), ("cask:ghostty", "cask"), ("formula:jq", "formula"), ("appstore:Xcode", "appstore"), ("aur:yay", "aur"), ("npm:prettier", "npm"), ("github:ada/pkgs/packages/bat", "github"), ("github:sharkdp/bat", "github"), ("gitlab:gitlab-org/cli", "gitlab"), ("forgejo:codeberg.org/mergiraf/mergiraf", "forgejo"), ("./packages/dev", "folder"), ("bundle:github:ada/app", "bundle")] {
            assert_eq!(source_of(entry), source, "{entry}");
        }
        let c = change_of(None, &yaml("packages: [ripgrep, 'cask:ghostty', 'npm:prettier']\n"), &[], &[], false, &none);
        let only_nixpkgs = Policy { sources: ["nixpkgs".to_string()].into_iter().collect(), ..Policy::default() };
        assert_eq!(refused(&only_nixpkgs, &c), ["install cask:ghostty: cask isn't in sources: (nixpkgs)", "install npm:prettier: npm isn't in sources: (nixpkgs)"]);
        let with_npm = Policy { sources: ["nixpkgs", "cask", "npm"].into_iter().map(String::from).collect(), ..Policy::default() };
        assert!(refused(&with_npm, &c).is_empty());
    }

    #[test]
    fn max_download_holds_for_an_agent() {
        *LIMIT.lock().unwrap() = Some(("test".into(), 2_000_000_000, None, 0));
        assert!(check_download(1_000_000_000).is_ok());
        // What one change downloads adds up.
        let e = check_download(2_200_000_000).unwrap_err();
        assert_eq!(crate::errors::classify(&e).0, crate::errors::Code::NeedsPerson);
        assert!(e.to_string().contains("downloads 3.2 GB and max-download: is 2 GB"), "{e}");
        *LIMIT.lock().unwrap() = None;
        assert!(check_download(u64::MAX).is_ok(), "a person: no limit");
    }

    #[test]
    fn skipping_permissions_allows_everything() {
        let p = parse("agents {\n\tallow {\n\t\tinstall\n\t}\n\tdangerously-skip-permissions true\n\ttry-first true\n}\n", None).unwrap();
        assert!(p.skip && !p.try_first && p.max_download.is_none() && p.allow.len() == KINDS.len());
        let c = change_of(None, &yaml("packages: ['aur:yay', 'npm:prettier']\n"), &[], &[], false, &none);
        assert!(refused(&p, &c).is_empty());
        let off = parse("agents {\n\tdangerously-skip-permissions false\n}\n", None).unwrap();
        assert!(!off.skip && !off.allow.contains(&Kind::System) && !off.allow.contains(&Kind::Propose));
        assert!(parse("agents {\n\tdangerously-skip-permissions \"yes\"\n}\n", None).is_err());
    }

    #[test]
    fn requests_go_into_the_file_and_out_of_it() {
        let none = "agents {\n}\n";
        let on = with_allowed(none, &Policy::default(), Kind::Propose, true).unwrap().unwrap();
        let p = parse(&on, None).unwrap();
        assert!(DEFAULT_ALLOW.iter().chain([&Kind::Propose]).all(|k| p.allow.contains(k)) && p.allow.len() == DEFAULT_ALLOW.len() + 1, "{on}");
        assert!(with_allowed(&on, &p, Kind::Propose, true).unwrap().is_none());
        let off = with_allowed(&on, &p, Kind::Propose, false).unwrap().unwrap();
        assert!(!parse(&off, None).unwrap().allow.contains(&Kind::Propose), "{off}");
        // What else the file says stays, comments too.
        let own = "agents {\n\tallow {\n\t\tinstall  // mine\n\t}\n\ttry-first true\n}\n";
        let now = parse(own, None).unwrap();
        let with = with_allowed(own, &now, Kind::Propose, true).unwrap().unwrap();
        assert!(with.contains("install  // mine") && with.contains("try-first true") && with.contains("propose"), "{with}");
        assert_eq!(parse(&with, None).unwrap().allow.len(), 2);
        // One kind taken out of the defaults, which the file then names.
        let kept = with_allowed(none, &Policy::default(), Kind::Remove, false).unwrap().unwrap();
        let p = parse(&kept, None).unwrap();
        assert!(!p.allow.contains(&Kind::Remove) && p.allow.len() == DEFAULT_ALLOW.len() - 1, "{kept}");
        // The last one out leaves a list with nothing in it, not the defaults.
        let one = "agents {\n\tallow {\n\t\tinstall\n\t}\n}\n";
        let nothing = with_allowed(one, &parse(one, None).unwrap(), Kind::Install, false).unwrap().unwrap();
        assert!(parse(&nothing, None).unwrap().allow.is_empty(), "{nothing}");
    }

    #[test]
    fn a_password_is_skipped_only_by_rules_that_are_roots() {
        let dir = std::env::temp_dir().join(format!("nami-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        std::fs::write(&file, "agents {\n}\n").unwrap();
        // (In a folder anyone can write, or the tester's own.)
        assert!(!only_roots(&file));
        assert!(!only_roots(Path::new("agents.nami")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn needs_person_says_what_to_ask() {
        let e = needs_person("test", &["change system.nami".into()], &Policy::default(), true);
        let (code, hint) = crate::errors::classify(&e);
        assert_eq!(code, crate::errors::Code::NeedsPerson);
        assert!(hint.unwrap().contains("nami propose"));
        assert!(e.to_string().starts_with("test may not do this without a person: change system.nami"), "{e}");
        // Through the daemon only its words come back.
        assert_eq!(crate::errors::by_words(&e.to_string()), crate::errors::Code::NeedsPerson);
    }

    #[test]
    fn the_schema_takes_what_parse_takes() {
        let s = schema();
        assert_eq!(s["properties"]["allow"]["items"]["enum"].as_array().unwrap().len(), KINDS.len());
        assert!(s["properties"]["sources"]["items"]["enum"].as_array().unwrap().iter().any(|v| v == "folder"));
    }
}

#[cfg(test)]
mod merged_tests {
    use super::*;

    /// A deploy that changes nothing but files in /etc/nami, the rules themselves say, takes `system`.
    #[test]
    fn a_deploy_always_takes_system() {
        let policy = Policy { allow: KINDS.iter().map(|(k, ..)| *k).filter(|k| *k != Kind::System).collect(), ..Policy::default() };
        let mut nothing = Change::default();
        assert!(refused(&policy, &nothing).is_empty());
        nothing.add(Kind::System, "system.nami");
        assert_eq!(refused(&policy, &nothing), ["change system.nami"]);
        // (This computer has no rules for the system, or an administrator's.)
        if policy_for(true).is_ok_and(|p| p.from.is_none()) {
            let (no, rules) = refuses_deploy(Change::default()).unwrap();
            assert_eq!(no, ["change system.nami"]);
            assert!(rules.ends_with("(there's none: nami's defaults)"), "{rules}");
        }
    }

    #[test]
    fn an_upgrade_of_the_computer_takes_system() {
        let policy = |allow: &[Kind]| Policy { allow: allow.iter().copied().collect(), ..Policy::default() };
        assert!(upgrade_refused("test", &policy(&[Kind::System])).is_none());
        let e = upgrade_refused("test", &policy(&[Kind::Install, Kind::Remove, Kind::Settings])).unwrap();
        let (code, hint) = crate::errors::classify(&e);
        assert_eq!(code, crate::errors::Code::NeedsPerson);
        assert!(e.to_string().contains("upgrade the computer's packages") && hint.unwrap().contains("sudo nami upgrade"));
        // An agent has it only when it's allowed.
        assert!(upgrade_refused("test", &Policy::default()).is_some());
    }

    #[test]
    fn a_change_for_another_computer_is_one() {
        let file = |on: &str, body: &str| format!("from nixpkgs import {{\n\tgit\n\tjq\n}}\n\nuser ada {{\n\tpackages {{\n\t\tgit\n\t}}\n\ton {on} {{\n\t\tpackages {{\n\t\t\tjq\n\t\t}}\n{body}\t}}\n}}\n");
        // As change_in has it: this computer's change, and the others'. (One of these blocks is this
        // computer's, whichever it is.)
        let change = |a: &str, b: &str| {
            let read = |t: &str| Read::of(t, "user.nami", Path::new(".")).unwrap();
            change_between(Some(&read(a)), &read(b), &[], false, &|_| (false, Vec::new()))
        };
        for on in ["macos", "linux", "linux arm", "arm", "x86", "host some-other"] {
            let old = file(on, "");
            assert!(change(&old, &old).what.is_empty());
            assert_eq!(change(&old, &file(on, "\t\taliases {\n\t\t\tll \"rm -r\"\n\t\t}\n")).what.keys().copied().collect::<Vec<_>>(), [Kind::Settings], "{on}");
            // The block taken out: what it had is removed, there.
            let gone = "from nixpkgs import git\n\nuser ada {\n\tpackages {\n\t\tgit\n\t}\n}\n";
            assert_eq!(change(&old, gone).what[&Kind::Remove], ["jq"], "{on}");
            assert_eq!(change(gone, &old).added, ["jq"], "{on}");
        }
    }

    /// A setup in a folder of its own: user.nami lists work.nami, which lists sets/base.nami.
    struct Setup(PathBuf);

    impl Setup {
        fn new(name: &str) -> Setup {
            let d = std::env::temp_dir().join(format!("nami-policy-sets-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let s = Setup(d.canonicalize().unwrap());
            s.put("me/user.nami", "from nixpkgs import git\n\nuser ada {\n\tpackages {\n\t\t./work.nami\n\t\tgit\n\t}\n}\n");
            s.put("me/work.nami", "from nixpkgs import jq\n\nsetup work {\n\tpackages {\n\t\t./sets/base.nami\n\t\tjq\n\t}\n}\n");
            s.put("me/sets/base.nami", "from nixpkgs import htop\n\nsetup base {\n\tpackages {\n\t\thtop\n\t}\n}\n");
            s
        }

        fn put(&self, rel: &str, text: &str) {
            let f = self.0.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }

        fn add(&self, rel: &str, before_last_brace: &str) {
            let t = std::fs::read_to_string(self.0.join(rel)).unwrap();
            self.put(rel, &format!("{}{before_last_brace}}}\n", t.trim_end().strip_suffix('}').unwrap()));
        }

        fn read(&self) -> Read {
            let f = self.0.join("me/user.nami");
            Read::of(&std::fs::read_to_string(&f).unwrap(), &f.display().to_string(), &self.0.join("me")).unwrap()
        }

        fn since(&self, was: &Read) -> Change {
            change_between(Some(was), &self.read(), &was.here.files, false, &|_| (false, Vec::new()))
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SERVICE: &str = "\tservices {\n\t\tx {\n\t\t\trun \"true\"\n\t\t}\n\t}\n";

    #[test]
    fn a_change_in_a_set_is_one() {
        for (rel, what) in [("me/work.nami", "a set"), ("me/sets/base.nami", "a set a set lists")] {
            let s = Setup::new("set");
            let was = s.read();
            assert!(s.since(&was).what.is_empty(), "{what}");
            s.put(rel, &format!("// A comment.\n{}", std::fs::read_to_string(s.0.join(rel)).unwrap()));
            assert!(s.since(&was).what.is_empty(), "{what}: a comment changes nothing");
            s.add(rel, SERVICE);
            let c = s.since(&was);
            assert_eq!(c.what.keys().copied().collect::<Vec<_>>(), [Kind::Services], "{what}");
            assert_eq!(refused(&Policy::default(), &c), ["change services (services:)"], "{what}");
            // Kept as JSON with the change, it's the same.
            let kept: Read = serde_json::from_str(&serde_json::to_string(&was).unwrap()).unwrap();
            assert_eq!(kept, was);
        }
        // Its packages, from a source the rules don't have.
        let s = Setup::new("packages");
        let was = s.read();
        s.put("me/sets/base.nami", "from npm import prettier\n\nsetup base {\n\tpackages {\n\t\tprettier\n\t}\n}\n");
        let c = s.since(&was);
        assert_eq!((c.added.as_slice(), c.what[&Kind::Remove].as_slice()), (&["npm:prettier".to_string()][..], &["htop".to_string()][..]));
        assert!(refused(&Policy::default(), &c)[0].contains("npm isn't in sources"));
    }

    #[test]
    fn a_set_added_or_from_another_folder_is_one() {
        let s = Setup::new("added");
        s.put("me/sets/base.nami", "setup base {\n}\n");
        let was = s.read();
        // Outside of the file's own folder, and there before it's listed.
        s.put("else/where.nami", &format!("setup where {{\n{SERVICE}}}\n"));
        s.put("me/sets/base.nami", "setup base {\n\tpackages {\n\t\t../../else/where.nami\n\t}\n}\n");
        assert_eq!(s.since(&was).what.keys().copied().collect::<Vec<_>>(), [Kind::Services]);
        let was = s.read();
        assert!(s.since(&was).what.is_empty());
        s.put("else/where.nami", "setup where {\n\tenvironment {\n\t\tEDITOR \"vi\"\n\t}\n}\n");
        assert_eq!(s.since(&was).what.keys().copied().collect::<Vec<_>>(), [Kind::Settings, Kind::Services]);
    }

    #[test]
    fn an_on_block_in_a_set_is_one_on_every_computer() {
        for on in ["macos", "linux", "linux arm", "arm", "x86", "host some-other"] {
            let s = Setup::new("on");
            let was = s.read();
            s.add("me/sets/base.nami", &format!("\ton {on} {{\n\t{}\t}}\n", SERVICE.replace("\n\t", "\n\t\t")));
            let c = s.since(&was);
            assert!(c.what.contains_key(&Kind::Services), "{on}: {c:?}");
            // In use, changed and taken out again.
            let was = s.read();
            assert!(s.since(&was).what.is_empty(), "{on}");
            let t = std::fs::read_to_string(s.0.join("me/sets/base.nami")).unwrap();
            s.put("me/sets/base.nami", &t.replace("\"true\"", "\"false\""));
            assert!(s.since(&was).what.contains_key(&Kind::Services), "{on}: changed");
            s.put("me/sets/base.nami", "from nixpkgs import htop\n\nsetup base {\n\tpackages {\n\t\thtop\n\t}\n}\n");
            assert_eq!(s.since(&was).what.keys().copied().collect::<Vec<_>>(), [Kind::Services], "{on}: taken out");
        }
    }

    /// What a package is built from and what `source` copies: no nami file says it changed.
    #[test]
    fn what_a_setup_is_made_from_counts() {
        let s = Setup::new("inputs");
        s.put("me/packages/tool/package.nami", "package tool {\n\tversion 1.0\n\tinstall `\n\t\tcp tool.sh $out\n\t\t`\n}\n");
        s.put("me/packages/tool/tool.sh", "echo one\n");
        s.put("me/conf/app.toml", "a = 1\n");
        s.put("me/sets/base.nami", "from ../packages import tool\n\nsetup base {\n\tpackages {\n\t\ttool\n\t}\n\tfiles {\n\t\t~/.app.toml {\n\t\t\tsource \"../conf/app.toml\"\n\t\t}\n\t}\n}\n");
        let was = s.read();
        assert!(s.since(&was).what.is_empty());
        s.put("me/packages/tool/nami.lock", "{}");
        assert!(s.since(&was).what.is_empty(), "nami's own lock beside it");
        s.put("me/packages/tool/tool.sh", "echo two\n");
        let c = s.since(&was);
        assert_eq!(c.what.keys().copied().collect::<Vec<_>>(), [Kind::Install], "{c:?}");
        assert!(refused(&Policy::default(), &c)[0].contains("folder isn't in sources"), "{:?}", refused(&Policy::default(), &c));
        s.put("me/packages/tool/tool.sh", "echo one\n");
        s.put("me/conf/app.toml", "a = 2\n");
        let c = s.since(&was);
        assert_eq!(c.what[&Kind::Files], ["~/.app.toml"], "{c:?}");
        // The computer's: `system`, too.
        let c = change_between(Some(&was), &s.read(), &[], true, &|_| (false, Vec::new()));
        assert!(c.what.contains_key(&Kind::System));
    }

    /// A change made by a nami that didn't keep what it read: known while no file was touched since.
    #[test]
    fn a_change_from_before_is_read_again_while_its_files_are_untouched() {
        let s = Setup::new("before");
        let f = s.0.join("me/user.nami");
        let text = std::fs::read_to_string(&f).unwrap();
        let since = |made: u64| Read::since(&text, &f.display().to_string(), &s.0.join("me"), made);
        let now = crate::profile::now();
        assert_eq!(since(now + 5), Some(s.read()));
        assert_eq!(since(now - 60), None, "touched after the change: what it said isn't known");
        // The file itself may change: its text is kept.
        assert!(change_between(None, &s.read(), &[], false, &|_| (false, Vec::new())).what.contains_key(&Kind::Install), "nothing known: all of it counts");
    }

    #[test]
    fn a_change_read_from_nami_files() {
        let d = std::env::temp_dir().join(format!("nami-policy-merged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("packages/dev")).unwrap();
        std::fs::write(d.join("packages/dev/package.nami"), "packages:\n  - jq\n").unwrap();
        let m = |t: &str| crate::config::merged(t, "user.nami", &d).unwrap();
        let old = "packages:\n  - ripgrep\nenv:\n  EDITOR: vi\n";
        for (new, want) in [
            ("packages:\n  - ripgrep\n  - htop\nenv:\n  EDITOR: vi\n", vec![Kind::Install]),
            ("packages:\n  - ripgrep\nenv:\n  EDITOR: nvim\n", vec![Kind::Settings]),
            ("packages:\n  - ripgrep\nenv:\n  EDITOR: vi\naliases:\n  ll: ls -l\n", vec![Kind::Settings]),
            ("packages:\n  - nixpkgs:\n      - ripgrep\nenv:\n  EDITOR: vi\n", vec![]),
            ("packages:\n  - ripgrep\n  - ./packages/dev\nenv:\n  EDITOR: vi\n", vec![Kind::Install]),
            ("packages:\n  - ripgrep\n  - zed-editor:\n      ~/.config/zed/settings.json: { text: hi }\nenv:\n  EDITOR: vi\n", vec![Kind::Install, Kind::Files]),
            ("packages: []\nenv:\n  EDITOR: vi\n", vec![Kind::Remove]),
        ] {
            let c = change_of(Some(&m(old)), &m(new), &[], &[], false, &|_| (false, Vec::new()));
            assert_eq!(c.what.keys().copied().collect::<Vec<_>>(), want, "{new}\n{:?}\n{}", c, serde_yaml::to_string(&m(new)).unwrap());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
