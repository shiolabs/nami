//! What passes between Settings and the desktop about installs, as files in $XDG_RUNTIME_DIR.
//! Settings does the installing, one app at a time (`jobs`).
//! - `nami-gui-installs`: a `<ms> <attr>` line per app asked for (e.g. from the launcher);
//!   the running Settings reads and empties it.
//! - `nami-gui-jobs.json`: how each of Settings' installs is going, rewritten on every change.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Told {
    pub attr: String,
    pub kind: String,
    /// "waiting", "going", "done" or "failed".
    pub state: String,
    #[serde(default)]
    pub said: String,
    /// ms since 1970.
    pub asked: u64,
    /// Kept so a later Settings can retry after this one has gone.
    #[serde(default)]
    pub file: PathBuf,
    #[serde(default)]
    pub ops: Vec<Value>,
    /// The Settings that does it; 0 from one before it was said.
    #[serde(default)]
    pub pid: u32,
}

/// What's said of an install whose Settings ended before it did.
pub const ENDED: &str = "Settings closed before it finished";

impl Told {
    /// Failed, when it's still to do and `alive` says its Settings is gone.
    fn settled(mut self, alive: impl Fn(u32) -> bool) -> Told {
        if matches!(self.state.as_str(), "waiting" | "going") && !alive(self.pid) {
            self.state = "failed".into();
            self.said = ENDED.into();
        }
        self
    }
}

/// Whether process `pid` is a Settings still: its number may be another program's by now.
fn is_settings(pid: u32) -> bool {
    pid != 0 && std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim().starts_with("nami-gui") || c.trim().starts_with(".nami-gui"))
}

/// An older line is from a Settings that never started, so it's dropped.
const FRESH_MS: u64 = 2 * 60 * 1000;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn runtime(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name))
}

pub fn ask(attr: &str) -> Result<(), String> {
    use std::io::Write;
    let file = runtime("nami-gui-installs").ok_or("no XDG_RUNTIME_DIR")?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    writeln!(f, "{} {attr}", now_ms()).map_err(|e| e.to_string())
}

/// Renamed away first, so each request is taken once.
pub fn take_asked() -> Vec<String> {
    let Some(file) = runtime("nami-gui-installs") else { return Vec::new() };
    let taking = file.with_extension("taking");
    if std::fs::rename(&file, &taking).is_err() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&taking).unwrap_or_default();
    let _ = std::fs::remove_file(&taking);
    asked_in(&text, now_ms())
}

fn asked_in(text: &str, now: u64) -> Vec<String> {
    let mut asked: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((at, attr)) = line.trim().split_once(' ') else { continue };
        let fresh = at.parse::<u64>().is_ok_and(|at| at + FRESH_MS >= now);
        // Flathub ids look like `flathub:org.example.App`.
        let name_ok = !attr.is_empty() && attr.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+:".contains(c));
        if fresh && name_ok && !asked.iter().any(|a| a == attr) {
            asked.push(attr.to_string());
        }
    }
    asked
}

pub fn read() -> Vec<Told> {
    let Some(file) = runtime("nami-gui-jobs.json") else { return Vec::new() };
    let all: Vec<Told> = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    all.into_iter().map(|t| t.settled(is_settings)).collect()
}

/// Written to a temporary file and renamed, so readers never see half.
pub fn write(all: &[Told]) {
    let Some(file) = runtime("nami-gui-jobs.json") else { return };
    let new = file.with_extension("new");
    if serde_json::to_vec(all).ok().is_some_and(|text| std::fs::write(&new, text).is_ok()) {
        let _ = std::fs::rename(&new, &file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_whose_settings_ended_failed() {
        let told = |state: &str, pid| Told { attr: "gimp".into(), kind: "install".into(), state: state.into(), said: String::new(), asked: 1, file: PathBuf::new(), ops: Vec::new(), pid };
        let alive = |pid| pid == 7;
        for state in ["waiting", "going"] {
            assert_eq!(told(state, 7).settled(alive).state, state);
            let t = told(state, 8).settled(alive);
            assert_eq!((t.state.as_str(), t.said.as_str()), ("failed", ENDED));
        }
        assert_eq!(told("done", 8).settled(alive).state, "done");
        assert!(!is_settings(0) && !is_settings(std::process::id()) || std::env::current_exe().is_ok_and(|e| e.file_name().is_some_and(|n| n.to_string_lossy().starts_with("nami"))));
        // One written before it said whose.
        let old: Told = serde_json::from_str(r#"{"attr":"gimp","kind":"install","state":"going","asked":1}"#).unwrap();
        assert_eq!(old.settled(alive).state, "failed");
    }

    #[test]
    fn only_whats_fresh_and_a_name_is_asked() {
        let now = 10_000_000;
        let text = format!("{} xterm\n{} geogebra\n{} old\n{} rm -rf\n{} xterm\nnonsense\n{} flathub:com.github.tchx84.Flatseal\n{} a;b\n", now - 5, now, now - FRESH_MS - 1, now, now, now, now);
        assert_eq!(asked_in(&text, now), vec!["xterm", "geogebra", "flathub:com.github.tchx84.Flatseal"]);
    }
}
