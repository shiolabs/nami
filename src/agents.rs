//! Agents: what one may change without a person, and who made each change.
//!
//! An agent says who it is with `NAMI_AGENT=<name>` (its harness sets it; nami's skill tells
//! agents to set it). Two markers that agents' harnesses document count too:
//! `CLAUDE_CODE_CHILD_SESSION=1` (Claude Code's tools and hooks: claude-code) and
//! `GEMINI_CLI=1` (Gemini CLI's shell tool: gemini-cli). `NAMI_AGENT=none` says a person
//! runs it.
//!
//! The rules are a small file of their own: `~/.config/nami/agents.nami.yaml` for the
//! person's setup, `/etc/nami/agents.nami.yaml` (an administrator's) for the computer's.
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

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_yaml::Value;

pub const FILE: &str = "agents.nami.yaml";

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
}

/// Each kind, its word in the file, and what it lets an agent do.
pub const KINDS: &[(Kind, &str, &str)] = &[
    (Kind::Install, "install", "Add packages."),
    (Kind::Remove, "remove", "Take packages out."),
    (Kind::Settings, "settings", "Change settings: env, aliases, shell, desktop settings, a package's setup."),
    (Kind::Files, "files", "Add or take out files nami links into place (home/, files:)."),
    (Kind::Services, "services", "Add, change or take out services."),
    (Kind::System, "system", "Change system.nami.yaml, the computer's file (only /etc/nami/agents.nami.yaml can allow it)."),
    (Kind::Unfree, "unfree", "Install software that isn't free software."),
    (Kind::Setuid, "setuid", "Add a program that runs as root for whoever starts it (setuid)."),
    (Kind::Login, "login", "Change login (PAM) rules."),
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

/// The problems in an agents.nami.yaml, each with its line: `nami check` says them.
pub fn problems(text: &str) -> Vec<(usize, String)> {
    match parse(text, None) {
        Ok(_) => Vec::new(),
        Err(list) => list,
    }
}

/// Reads an agents.nami.yaml: what it leaves out is the default.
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
        _ => return Err(vec![(1, "an agents.nami.yaml is keys: allow:, sources:, max-download:, try-first:".into())]),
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
            other => out.push((line(other), format!("{other}: isn't a key of agents.nami.yaml (allow:, sources:, max-download:, try-first:)"))),
        }
    }
    if out.is_empty() { Ok(policy) } else { Err(out) }
}

/// The person's: `~/.config/nami/agents.nami.yaml`.
pub fn person_file() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    crate::config::user_dir_with(&home, std::env::var_os("XDG_CONFIG_HOME").as_deref()).join(FILE)
}

/// The computer's: `/etc/nami/agents.nami.yaml`.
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
/// are /etc/nami/agents.nami.yaml's alone. The person's setup: their own file, else the
/// computer's, else the defaults.
pub fn policy_for(system: bool) -> anyhow::Result<Policy> {
    if !system
        && let Some(p) = read(&person_file())?
    {
        return Ok(p);
    }
    Ok(read(&computer_file())?.unwrap_or_default())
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
fn tidy(v: &str, max: usize) -> Option<String> {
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
    By { agent, person, session, why }
}

fn env_var(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

static WHY: Mutex<Option<String>> = Mutex::new(None);

/// `--why`, for the changes this run makes.
pub fn set_why(why: Option<String>) {
    *WHY.lock().unwrap() = why;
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
    by_in(&env_var, WHY.lock().unwrap().clone(), person)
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
        c.add(Kind::System, "system.nami.yaml");
    }
    c
}

/// What applying `text` (the nami file `file`) changes from the change in use: the files merged
/// with what they list, and the home files linked.
pub fn change_in(profiles: &crate::profile::Profiles, file: &Path, text: &str, base: &Path, index: Option<&crate::index::Index>) -> anyhow::Result<Change> {
    let name = file.display().to_string();
    let current = profiles.current()?;
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    // The file as it was last applied; one that doesn't read now counts as nothing before.
    let old = current.as_ref().and_then(|m| m.config.as_ref()).filter(|c| Path::new(&c.file) == abs).and_then(|c| crate::config::merged(&c.text, &name, base).ok());
    let new = crate::config::merged(text, &name, base)?;
    let old_files = current.and_then(|m| m.home).map(|h| h.files).unwrap_or_default();
    let new_files: Vec<String> = crate::config::load_text(text, &name, base)?
        .home
        .map(|h| h.files.keys().filter_map(|k| k.as_str().map(|k| k.trim_start_matches("~/").to_string())).collect())
        .unwrap_or_default();
    let catalog = |p: &str| {
        let unfree = index.and_then(|i| i.get(crate::index::split_version(p).0).ok()).is_some_and(|pkg| pkg.unfree);
        (unfree, crate::effects::of_catalog(p))
    };
    Ok(change_of(old.as_ref(), &new, &old_files, &new_files, profiles.is_system(), &catalog))
}

/// Going back on the computer's file (`nami undo --system`).
pub fn undoing_the_computer() -> Change {
    let mut c = Change::default();
    c.add(Kind::System, "undo system.nami.yaml");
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
        Kind::System => "change system.nami.yaml".to_string(),
        Kind::Unfree => format!("install software that isn't free ({list})"),
        Kind::Setuid => format!("add a setuid program ({list})"),
        Kind::Login => format!("change login rules ({list})"),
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
        format!("Ask the person to make the change, or to allow it with `allow:` or `sources:` in {}.", rules_said(policy, system))
    };
    crate::errors::coded_hint(crate::errors::Code::NeedsPerson, message, hint)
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

/// The schema of agents.nami.yaml, for editors.
pub fn schema() -> serde_json::Value {
    let kinds: Vec<&str> = KINDS.iter().map(|(_, w, _)| *w).collect();
    let about: String = KINDS.iter().map(|(_, w, a)| format!("- `{w}`: {a}\n")).collect();
    serde_json::json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "$id": crate::site::schema_url("agents"),
        "title": "agents.nami.yaml: what agents may change without a person",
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
        assert_eq!(by, By { agent: Some("test".into()), person: Some("ada".into()), session: Some("s-42".into()), why: Some("for the search".into()) });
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
        assert_eq!(refused(&Policy::default(), &c), ["change system.nami.yaml"]);
        assert!(change_of(Some(&base), &base, &[], &[], true, &none).what.is_empty(), "nothing changes: nothing to allow");
        // A package's setup changing is a setting.
        let c = change_of(Some(&yaml("packages: [{fish: {login-shell: false}}]\n")), &yaml("packages: [{fish: {login-shell: true}}]\n"), &[], &[], false, &none);
        assert_eq!(c.what.keys().copied().collect::<Vec<_>>(), [Kind::Settings]);
    }

    #[test]
    fn sources_are_checked() {
        for (entry, source) in [("ripgrep", "nixpkgs"), ("flathub:org.gimp.GIMP", "flathub"), ("cask:ghostty", "cask"), ("formula:jq", "formula"), ("appstore:Xcode", "appstore"), ("aur:yay", "aur"), ("npm:prettier", "npm"), ("github:ada/pkgs/packages/bat", "github"), ("./packages/dev", "folder"), ("bundle:github:ada/app", "bundle")] {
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
    fn needs_person_says_what_to_ask() {
        let e = needs_person("test", &["change system.nami.yaml".into()], &Policy::default(), true);
        let (code, hint) = crate::errors::classify(&e);
        assert_eq!(code, crate::errors::Code::NeedsPerson);
        assert!(hint.unwrap().contains("nami propose"));
        assert!(e.to_string().starts_with("test may not do this without a person: change system.nami.yaml"), "{e}");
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

    #[test]
    fn a_change_read_from_nami_files() {
        let d = std::env::temp_dir().join(format!("nami-policy-merged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("packages/dev")).unwrap();
        std::fs::write(d.join("packages/dev/package.nami.yaml"), "packages:\n  - jq\n").unwrap();
        let m = |t: &str| crate::config::merged(t, "user.nami.yaml", &d).unwrap();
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
