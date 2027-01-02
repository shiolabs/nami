//! Your setup on all your computers (`nami sync`): your user.nami, and the home/ folder beside
//! it (your dotfiles, their secrets sealed), kept the same on each through a
//! private git repo of your own. Nothing of ours in between, and no password in any file: git's
//! own sign-in (gh's, SSH keys, a credential helper) does that.
//!
//! A sync is a three-way merge, key by key, of the base (what both last agreed on), this
//! computer's file and the repo's. Where both changed one thing differently, the later change
//! wins and the other is in the log, to undo. Lists merge item by item. What's this computer's
//! alone (`LOCAL`) is never taken from another, nor a reason to sync.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use crate::config_edit::Op;

// ---------- the merge: values only, no files ----------

/// What's this computer's alone: never taken from another one, never a reason to sync.
pub const LOCAL: &[&[&str]] = &[
    &["namios", "displays"],
    &["namios", "nvidia"],
    &["namios", "backups"],
    &["namios", "sound"],
    &["namios", "airpods"],
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clash {
    pub path: String,
    /// None: it took it out.
    pub ours: Option<String>,
    pub theirs: Option<String>,
    pub took_theirs: bool,
}

#[derive(Debug)]
pub struct Merged {
    pub value: Value,
    pub clashes: Vec<Clash>,
}

fn said(v: &Option<&Value>) -> Option<String> {
    v.map(|v| match v {
        Value::String(s) => s.clone(),
        v if crate::secrets::written(v).is_some() => "(a secret)".into(),
        other => serde_yaml::to_string(other).unwrap_or_default().trim().replace('\n', " "),
    })
}

/// An empty file's value is an empty map, like a file of comments.
pub fn doc(text: &str) -> Result<Value> {
    // (With its `on` blocks, each under its condition: another computer's lines are a setting here
    // like any other.)
    let mut said = if crate::lang::is(text) { crate::lang::raw(text)? } else { crate::yaml_text::from_str(text)? };
    crate::lang::normal(&mut said);
    Ok(match said {
        Value::Null => Value::Mapping(Mapping::new()),
        v @ Value::Mapping(_) => v,
        _ => bail!("a nami file is a list of settings (key: value)"),
    })
}

/// `- firefox` and `- git: {...}` by their names; anything else by itself.
fn item_key(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Mapping(m) if m.len() == 1 && m.keys().next().is_some_and(Value::is_string) => m.keys().next().and_then(Value::as_str).unwrap_or_default().to_string(),
        other => format!("\u{0}{}", serde_yaml::to_string(other).unwrap_or_default()),
    }
}

/// None if two items have the same key: then the list is one value, not a set.
fn keyed(s: &[Value]) -> Option<Vec<(String, &Value)>> {
    let mut out: Vec<(String, &Value)> = Vec::with_capacity(s.len());
    for v in s {
        let k = item_key(v);
        if out.iter().any(|(o, _)| *o == k) {
            return None;
        }
        out.push((k, v));
    }
    Some(out)
}

/// The order of `packages:` means nothing, so a file whose apps are only reordered is the same.
pub fn norm(v: &Value) -> Value {
    let mut v = v.clone();
    let sort = |m: &mut Mapping| {
        if let Some(Value::Sequence(s)) = m.get_mut("packages") {
            s.sort_by_cached_key(item_key);
        }
    };
    if let Some(m) = v.as_mapping_mut() {
        sort(m);
        m.iter_mut().filter(|(k, _)| k.as_str().is_some_and(crate::lang::is_on)).filter_map(|(_, v)| v.as_mapping_mut()).for_each(sort);
    }
    v
}

pub fn same(a: &Value, b: &Value) -> bool {
    norm(a) == norm(b)
}

/// Three-way merge of a nami file's values. `base` None: they never agreed, so nothing's taken
/// out. `prefer_theirs` decides where both changed one thing differently.
pub fn merge(base: Option<&Value>, ours: &Value, theirs: &Value, prefer_theirs: bool) -> Merged {
    let (b, o, t) = (base.map(|b| norm(&strip_local(b))), norm(&strip_local(ours)), norm(&strip_local(theirs)));
    let mut clashes = Vec::new();
    let mut value = merge_at(&mut Vec::new(), b.as_ref(), Some(&o), Some(&t), prefer_theirs, base.is_none(), &mut clashes).unwrap_or_else(|| Value::Mapping(Mapping::new()));
    put_local(&mut value, ours);
    Merged { value, clashes }
}

fn merge_at(path: &mut Vec<String>, base: Option<&Value>, ours: Option<&Value>, theirs: Option<&Value>, prefer_theirs: bool, joining: bool, clashes: &mut Vec<Clash>) -> Option<Value> {
    if ours == theirs {
        return ours.cloned();
    }
    // A computer joining: what either has is kept.
    if joining {
        match (ours, theirs) {
            (Some(o), None) => return Some(o.clone()),
            (None, Some(t)) => return Some(t.clone()),
            _ => {}
        }
    } else {
        if base == ours {
            return theirs.cloned();
        }
        if base == theirs {
            return ours.cloned();
        }
    }
    match (ours, theirs) {
        (Some(Value::Mapping(o)), Some(Value::Mapping(t))) => {
            let bm = base.and_then(Value::as_mapping);
            let mut out = Mapping::new();
            let keys: Vec<&Value> = o.keys().chain(t.keys().filter(|k| !o.contains_key(*k))).collect();
            for k in keys {
                path.push(key_words(k));
                if let Some(v) = merge_at(path, bm.and_then(|m| m.get(k)), o.get(k), t.get(k), prefer_theirs, joining, clashes) {
                    out.insert(k.clone(), v);
                }
                path.pop();
            }
            Some(Value::Mapping(out))
        }
        (Some(Value::Sequence(o)), Some(Value::Sequence(t))) if keyed(o).is_some() && keyed(t).is_some() && base.and_then(Value::as_sequence).is_none_or(|b| keyed(b).is_some()) => {
            let (ok, tk) = (keyed(o).unwrap(), keyed(t).unwrap());
            let bk = base.and_then(Value::as_sequence).map(|b| keyed(b).unwrap()).unwrap_or_default();
            fn find<'a>(list: &[(String, &'a Value)], k: &str) -> Option<&'a Value> {
                list.iter().find(|(key, _)| key == k).map(|(_, v)| *v)
            }
            let mut out = Vec::new();
            let mut add = |k: &str, path: &mut Vec<String>, clashes: &mut Vec<Clash>| {
                path.push(k.trim_start_matches('\u{0}').to_string());
                // An item only one side has was added there, unless the base had it.
                let base_item = if base.is_some() { find(&bk, k) } else { None };
                if let Some(v) = merge_at(path, base_item, find(&ok, k), find(&tk, k), prefer_theirs, joining || base.is_none(), clashes) {
                    out.push(v);
                }
                path.pop();
            };
            for (k, _) in &ok {
                add(k, path, clashes);
            }
            for (k, _) in tk.iter().filter(|(k, _)| find(&ok, k).is_none()) {
                add(k, path, clashes);
            }
            Some(Value::Sequence(out))
        }
        _ => {
            clashes.push(Clash { path: path.join("."), ours: said(&ours), theirs: said(&theirs), took_theirs: prefer_theirs });
            if prefer_theirs { theirs.cloned() } else { ours.cloned() }
        }
    }
}

fn key_words(k: &Value) -> String {
    match k {
        Value::String(s) => s.clone(),
        other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
    }
}

fn get_path<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.as_mapping()?.get(*k))
}

pub fn strip_local(v: &Value) -> Value {
    fn remove(v: &mut Value, path: &[&str]) {
        let Some(m) = v.as_mapping_mut() else { return };
        match path {
            [last] => {
                m.remove(*last);
            }
            [first, rest @ ..] => {
                if let Some(next) = m.get_mut(*first) {
                    remove(next, rest);
                }
            }
            [] => {}
        }
    }
    let mut v = v.clone();
    for path in LOCAL {
        remove(&mut v, path);
    }
    v
}

fn put_local(v: &mut Value, ours: &Value) {
    for path in LOCAL {
        let Some(val) = get_path(ours, path) else { continue };
        let (last, parents) = path.split_last().unwrap();
        let mut at = &mut *v;
        for p in parents {
            let Some(m) = at.as_mapping_mut() else { return };
            if !m.get(*p).is_some_and(Value::is_mapping) {
                m.insert(Value::from(*p), Value::Mapping(Mapping::new()));
            }
            at = m.get_mut(*p).unwrap();
        }
        if let Some(m) = at.as_mapping_mut() {
            m.insert(Value::from(*last), val.clone());
        }
    }
}

/// `text` changed to say `to`, its comments and layout kept where they can be; else the keys
/// that differ written again, else the whole file.
pub fn rewrite(text: &str, to: &Value) -> String {
    let Ok(from) = doc(text) else { return render(text, to) };
    if same(&from, to) {
        return text.to_string();
    }
    // (`nami config`'s edits are of what one computer has.)
    let on = |v: &Value| v.as_mapping().is_some_and(|m| m.keys().filter_map(Value::as_str).any(crate::lang::is_on));
    if on(&from) || on(to) {
        return render(text, to);
    }
    let mut ops = Vec::new();
    if diff_ops(&from, to, &mut Vec::new(), &mut ops) {
        let mut t = text.to_string();
        let ok = ops.iter().all(|op| match crate::config_edit::apply(&t, op) {
            Ok(n) => {
                t = n;
                true
            }
            Err(_) => false,
        });
        if ok && doc(&t).is_ok_and(|d| same(&d, to)) {
            return t;
        }
    }
    if let (Some(f), Some(m)) = (from.as_mapping(), to.as_mapping()) {
        let mut t = text.to_string();
        let mut ok = true;
        for k in f.keys().filter(|k| !m.contains_key(*k)) {
            ok &= k.as_str().and_then(|k| crate::config_edit::apply(&t, &Op::Unset { path: vec![k.into()] }).ok()).map(|n| t = n).is_some();
        }
        for (k, v) in m.iter().filter(|(k, v)| f.get(*k) != Some(*v)) {
            ok &= k.as_str().and_then(|k| crate::config_edit::apply(&t, &Op::Set { path: vec![k.into()], value: v.clone() }).ok()).map(|n| t = n).is_some();
        }
        if ok && doc(&t).is_ok_and(|d| same(&d, to)) {
            return t;
        }
    }
    render(text, to)
}

/// Its first comment lines, then `to`.
fn render(text: &str, to: &Value) -> String {
    if crate::lang::is(text) {
        if let Ok(t) = crate::lang::put_raw(text, to) {
            return t;
        }
        // (YAML has no `on` blocks.)
        if crate::lang::has_on(text) || to.as_mapping().is_some_and(|m| m.keys().filter_map(Value::as_str).any(crate::lang::is_on)) {
            return text.to_string();
        }
    }
    let head: String = text.lines().take_while(|l| l.trim_start().starts_with('#') || l.trim().is_empty()).filter(|l| !l.trim().is_empty()).map(|l| format!("{l}\n")).collect();
    let body = if to.as_mapping().is_some_and(Mapping::is_empty) { String::new() } else { serde_yaml::to_string(to).unwrap_or_default() };
    head + &body
}

/// The edits from `from` to `to`, as `nami config` makes them. False when they can't be said
/// that way, such as a key that isn't text.
fn diff_ops(from: &Value, to: &Value, path: &mut Vec<String>, ops: &mut Vec<Op>) -> bool {
    match (from, to) {
        (Value::Mapping(a), Value::Mapping(b)) => {
            for k in a.keys().filter(|k| !b.contains_key(*k)) {
                let Some(k) = k.as_str().filter(|k| !k.starts_with("- ")) else { return false };
                ops.push(Op::Unset { path: path.iter().cloned().chain([k.to_string()]).collect() });
            }
            for (k, v) in b {
                let Some(ks) = k.as_str().filter(|k| !k.starts_with("- ")) else { return false };
                match a.get(k) {
                    None => ops.push(Op::Set { path: path.iter().cloned().chain([ks.to_string()]).collect(), value: v.clone() }),
                    Some(old) if old != v => {
                        path.push(ks.to_string());
                        let ok = diff_ops(old, v, path, ops);
                        path.pop();
                        if !ok {
                            return false;
                        }
                    }
                    _ => {}
                }
            }
            true
        }
        (Value::Sequence(a), Value::Sequence(b)) if path.len() == 1 && path[0] == "packages" && keyed(a).is_some() && keyed(b).is_some() => {
            for old in a.iter().filter(|o| !b.contains(o)) {
                ops.push(Op::Remove { path: path.clone(), value: old.clone() });
            }
            for new in b.iter().filter(|n| !a.contains(n)) {
                ops.push(Op::Add { path: path.clone(), value: new.clone() });
            }
            true
        }
        _ => {
            ops.push(Op::Set { path: path.clone(), value: to.clone() });
            true
        }
    }
}

/// In a few words: `added gimp, removed vlc`, `changed Dock and Appearance`.
pub fn summary(before: &str, after: &str) -> String {
    let Ok(sections) = crate::file_diff::changes(before, after) else { return "changed your settings".into() };
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for s in &sections {
        if s.key == ["packages"] {
            for r in s.rows.iter().filter(|r| r.item && r.path.len() == 2) {
                match r.mark {
                    crate::file_diff::Mark::Added => added.push(r.path[1].clone()),
                    crate::file_diff::Mark::Removed => removed.push(r.path[1].clone()),
                    crate::file_diff::Mark::Changed => changed.push(r.path[1].clone()),
                }
            }
            if s.rows.iter().any(|r| !(r.item && r.path.len() == 2)) && !s.rows.iter().any(|r| r.item && r.path.len() == 2) {
                changed.push("Apps".into());
            }
        } else if !changed.contains(&s.title) {
            changed.push(s.title.clone());
        }
    }
    let list = |v: &[String]| match v {
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
        [] => String::new(),
    };
    let mut parts = Vec::new();
    if !added.is_empty() {
        parts.push(format!("added {}", list(&added)));
    }
    if !removed.is_empty() {
        parts.push(format!("removed {}", list(&removed)));
    }
    if !changed.is_empty() {
        parts.push(format!("changed {}", list(&changed)));
    }
    if parts.is_empty() { "changed comments in your file".into() } else { parts.join(", ") }
}

// ---------- where things are ----------

#[derive(Clone, Debug)]
pub struct Place {
    pub user_file: PathBuf,
    pub state: PathBuf,
    /// Your home: where a file's version that lost a clash is kept.
    pub home: PathBuf,
    /// The system's configuration: /etc/nami.
    pub system: PathBuf,
    /// The age key to seal and open home/'s secrets with, instead of yours (tests).
    pub key: Option<PathBuf>,
}

impl Place {
    pub fn mine() -> Place {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/state"));
        Place { user_file: crate::config::user_file(), state: state.join("nami/setup-sync"), home, system: PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())).join("etc/nami"), key: None }
    }
    fn settings(&self) -> PathBuf {
        self.state.join("settings.json")
    }
    fn clone_dir(&self) -> PathBuf {
        self.state.join("repo")
    }
    fn base(&self) -> PathBuf {
        self.state.join("base.nami")
    }
    fn log(&self) -> PathBuf {
        self.state.join("log.json")
    }
    fn last(&self) -> PathBuf {
        self.state.join("last.json")
    }
    /// home/'s files as sync `id` found them (before/) and left them (after/).
    fn undo_dir(&self, id: u64) -> PathBuf {
        self.state.join("undo").join(id.to_string())
    }
}

/// What `nami sync on` said.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// `github:ada/nami-setup`, or a git URL.
    pub repo: String,
    pub url: String,
    pub branch: String,
    /// Its hostname; the file's is its machine ID.
    pub computer: String,
    pub id: String,
    /// Whether the repo has a copy of this computer's system configuration (`--system`).
    #[serde(default)]
    pub system: bool,
    /// The last commit synced with: computers are "new" since it.
    #[serde(default)]
    pub synced: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub when: u64,
    /// None: only this one's own, kept over another's.
    pub from: Vec<String>,
    pub summary: String,
    #[serde(default)]
    pub clashes: Vec<Clash>,
    pub before: String,
    pub after: String,
    #[serde(default)]
    pub undone: bool,
    /// home/'s files this sync changed here, by their path in home/. What each was before
    /// and after is kept in the state's undo/<id>/ (private: secrets are in them plainly).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub home: Vec<String>,
}

/// What undoing a sync did.
#[derive(Debug)]
pub struct Undone {
    pub summary: String,
    /// home/'s files that stayed, and why.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Last {
    pub tried: u64,
    #[serde(default)]
    pub ok: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub apply_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Computer {
    pub name: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub last: u64,
    #[serde(default)]
    pub this: bool,
    /// Whether its system configuration is in the repo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub saved: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub on: bool,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub computer: Option<String>,
    #[serde(default)]
    pub last: Last,
    #[serde(default)]
    pub computers: Vec<Computer>,
    #[serde(default)]
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub github_cli: bool,
}

fn read_json<T: for<'a> Deserialize<'a>>(p: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    write_file(p, serde_json::to_string_pretty(v)?.as_bytes())
}

/// Written whole or not at all; for a link, where it points.
fn write_file(p: &Path, bytes: &[u8]) -> Result<()> {
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_file_name(format!(".{}.sync-{}", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    std::fs::write(&tmp, bytes)?;
    if let Ok(m) = std::fs::metadata(&p) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, &p).with_context(|| format!("writing {}", p.display()))
}

fn epoch() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn this_computer() -> (String, String, String) {
    // Tests: two homes on one computer, as two computers.
    if let Some(n) = std::env::var("NAMI_SYNC_COMPUTER").ok().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
        return (n.clone(), n, std::env::var("NAMI_SYNC_SYSTEM").unwrap_or_else(|_| "Linux".into()));
    }
    let name = crate::config::hostname().unwrap_or_else(|| "computer".into());
    let id = std::fs::read_to_string("/etc/machine-id").ok().map(|s| s.trim().chars().take(12).collect::<String>()).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or_else(|| name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect());
    let system = if crate::nami_os::here() || Path::new("/etc/namios").exists() {
        crate::machine::distro_name().filter(|_| crate::nami_os::here()).unwrap_or_else(|| "namiOS".to_string())
    } else {
        std::fs::read_to_string("/etc/os-release").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))).unwrap_or_else(|| "Linux".into())
    };
    (name, id, system)
}


// ---------- home/: your dotfiles, file by file ----------

/// A file's bytes, or None: there's no file.
type Was = Option<Vec<u8>>;
/// A file of home/ a sync changed: its path in home/, what it was, what it is now.
type Changed = (String, Was, Was);

/// What syncing home/ decided for one file.
#[derive(Debug, Default)]
struct HomeSync {
    /// Files to write in the repo (sealed), or None to take out.
    send: Vec<(String, Option<Vec<u8>>)>,
    /// What changed here, said.
    took: Vec<String>,
    /// Each file changed here: what it was, and what it is now (None: there was none, or it's gone).
    changed: Vec<Changed>,
    /// What was sent, said.
    sent: Vec<String>,
    clashes: Vec<Clash>,
    notes: Vec<String>,
}

/// home/ beside the user file: the folder a sync carries.
fn home_dir_of(place: &Place) -> PathBuf {
    let real = std::fs::canonicalize(&place.user_file).unwrap_or_else(|_| place.user_file.clone());
    real.parent().unwrap_or(Path::new(".")).join(crate::dotfiles::HOME)
}

/// The keys that open secrets here, and who secrets are sealed for (made the first time one
/// is sealed: your key, as `nami secret seal` does it).
struct Sealing<'a> {
    place: &'a Place,
    keys: crate::secrets::Keys,
    recipients: std::cell::OnceCell<Result<Vec<(String, String)>, String>>,
}

impl Sealing<'_> {
    fn new(place: &Place) -> Sealing<'_> {
        let keys = match &place.key {
            Some(k) => crate::secrets::Keys::file(k).unwrap_or_else(|_| crate::secrets::Keys::without_asking().0),
            None => crate::secrets::Keys::without_asking().0,
        };
        Sealing { place, keys, recipients: std::cell::OnceCell::new() }
    }

    fn recipients(&self) -> Result<Vec<(String, String)>> {
        let r = self.recipients.get_or_init(|| match &self.place.key {
            Some(k) => crate::secrets::public_of(k).map(|p| vec![("me".to_string(), p)]).map_err(|e| format!("{e:#}")),
            None => crate::secrets::recipients_for_sealing(&self.place.user_file).map_err(|e| format!("{e:#}")),
        });
        r.clone().map_err(|e| anyhow::anyhow!(e))
    }
}

fn read_bytes(p: &Path) -> Option<Vec<u8>> {
    p.symlink_metadata().ok().filter(|m| m.is_file())?;
    std::fs::read(p).ok()
}

/// A file's time, in seconds.
fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// A free `<file>.nami-backup` beside ~/<rel>, for the version that lost.
fn kept_beside(home: &Path, rel: &str, bytes: &[u8]) -> Result<String> {
    let first = home.join(format!("{rel}.nami-backup"));
    let at = if first.symlink_metadata().is_err() { first } else { (1..).map(|n| home.join(format!("{rel}.nami-backup-{n}"))).find(|p| p.symlink_metadata().is_err()).unwrap() };
    std::fs::create_dir_all(at.parent().unwrap())?;
    crate::secrets::install_file(&at, bytes, 0o600)?;
    Ok(format!("~/{}", at.strip_prefix(home).unwrap_or(&at).display()))
}

/// Each file of home/ against the repo's and the last agreed one: one side's change is
/// taken; both sides' are merged setting by setting where nami reads the format, the newer
/// winning a setting both changed; any other file the newer wins whole. The version that lost
/// is kept beside your file (`~/<file>.nami-backup`). What goes to the repo is sealed.
fn sync_home(place: &Place, git: &Git, dir: &Path, remote: &str, head: Option<&str>, seal: &Sealing) -> Result<HomeSync> {
    let mine = home_dir_of(place);
    let base_dir = place.state.join("base-home");
    let mut out = HomeSync::default();
    let theirs_list: Vec<String> = match head {
        Some(_) => git.out(dir, &["ls-tree", "-r", "--name-only", remote, "--", &format!("{}/", crate::dotfiles::HOME)]).unwrap_or_default().lines().filter_map(|l| l.strip_prefix(&format!("{}/", crate::dotfiles::HOME)).map(String::from)).collect(),
        None => Vec::new(),
    };
    let mut all: Vec<String> = crate::dotfiles::files_in(&mine).into_iter().chain(theirs_list.iter().cloned()).chain(crate::dotfiles::files_in(&base_dir)).filter(|r| crate::home::check_rel(r).is_ok()).collect();
    all.sort();
    all.dedup();
    for rel in all {
        let here = mine.join(&rel);
        if here.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        let ours = read_bytes(&here);
        let base = read_bytes(&base_dir.join(&rel));
        let sealed: Option<Vec<u8>> = theirs_list.contains(&rel).then(|| git.bytes(dir, &["show", &format!("{remote}:{}/{rel}", crate::dotfiles::HOME)])).flatten();
        let theirs = match &sealed {
            None => None,
            Some(b) => match std::str::from_utf8(b) {
                Ok(t) if crate::home_secrets::has_sealed(t) => match crate::home_secrets::open(&rel, t, &seal.keys) {
                    Ok(o) => Some(o.into_bytes()),
                    Err(e) => {
                        // Never replaced by what can't be read: this one's stays, here and there.
                        out.notes.push(format!("~/{rel}: {e:#}; this computer's copy is unchanged ({})", crate::secrets::access_hint()));
                        continue;
                    }
                },
                _ => Some(b.clone()),
            },
        };
        let theirs_time = || git.out(dir, &["log", "-1", "--format=%ct", remote, "--", &format!("{}/{rel}", crate::dotfiles::HOME)]).and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
        let now: Option<Vec<u8>> = if ours == theirs {
            ours.clone()
        } else if ours == base {
            theirs.clone()
        } else if theirs == base {
            ours.clone()
        } else {
            // Both changed it. A change wins over taking it out.
            match (&ours, &theirs) {
                (Some(o), None) => Some(o.clone()),
                (None, Some(t)) => Some(t.clone()),
                (None, None) => None,
                (Some(o), Some(t)) => {
                    let ours_newer = mtime(&here) > theirs_time();
                    let (newer, older) = if ours_newer { (o, t) } else { (t, o) };
                    let merged = base.as_ref().and_then(|b| crate::home::merge_texts(&rel, b, newer, older));
                    match merged {
                        Some((text, conflicts)) => {
                            if !conflicts.is_empty() {
                                let at = kept_beside(&place.home, &rel, older)?;
                                for c in conflicts {
                                    out.clashes.push(Clash { path: format!("~/{rel}: {}", c.join(".")), ours: Some(if ours_newer { "this computer's" } else { "the other's" }.into()), theirs: Some(at.clone()), took_theirs: !ours_newer });
                                }
                            }
                            Some(text.into_bytes())
                        }
                        None => {
                            let at = kept_beside(&place.home, &rel, older)?;
                            out.clashes.push(Clash { path: format!("~/{rel}"), ours: Some(if ours_newer { "this computer's" } else { "the other's" }.into()), theirs: Some(at), took_theirs: !ours_newer });
                            Some(newer.clone())
                        }
                    }
                }
            }
        };
        if now != ours {
            match &now {
                Some(b) => write_file(&here, b)?,
                None => {
                    let _ = std::fs::remove_file(&here);
                }
            }
            out.took.push(rel.clone());
            out.changed.push((rel.clone(), ours.clone(), now.clone()));
        }
        if now != theirs {
            let send = match &now {
                None => None,
                Some(b) => {
                    let reuse = sealed.as_deref().and_then(|s| std::str::from_utf8(s).ok()).map(|s| crate::home_secrets::reuse_from(s, &seal.keys)).unwrap_or_default();
                    let needs = std::str::from_utf8(b).map(|t| !crate::home_secrets::find(&rel, t).is_empty()).unwrap_or(true);
                    let recipients = if needs { seal.recipients() } else { Ok(Vec::new()) };
                    match recipients.and_then(|r| crate::home_secrets::seal_bytes(&rel, b, &r, &reuse)) {
                        Ok((bytes, spots)) => {
                            if !spots.is_empty() && reuse.len() < spots.len() {
                                out.notes.push(format!("~/{rel}: {} sealed before it was sent ({}); this computer's file keeps it", if spots.len() == 1 { "a secret is" } else { "its secrets are" }, spots.iter().map(crate::home_secrets::Spot::said).collect::<Vec<_>>().join("; ")));
                            }
                            Some(bytes)
                        }
                        Err(e) => {
                            out.notes.push(format!("~/{rel} isn't sent: {e:#}"));
                            // The last agreed version stays what it was, so it's tried again.
                            continue;
                        }
                    }
                }
            };
            out.send.push((rel.clone(), send));
            out.sent.push(rel.clone());
        }
        // What both agree on now: private, it has secrets in it plainly.
        let b = base_dir.join(&rel);
        match &now {
            Some(bytes) => {
                std::fs::create_dir_all(&base_dir)?;
                std::fs::set_permissions(&base_dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
                crate::secrets::install_file(&b, bytes, 0o600)?;
            }
            None => {
                let _ = std::fs::remove_file(&b);
            }
        }
    }
    Ok(out)
}

// ---------- git ----------

/// git that never asks on a terminal, as a timer runs it, with gh's sign-in for GitHub.
pub struct Git {
    git: crate::machine::Git,
    gh: Option<PathBuf>,
}

impl Git {
    pub fn new(git: crate::machine::Git, gh: Option<PathBuf>) -> Git {
        Git { git, gh }
    }

    fn cmd_in(&self, dir: Option<&Path>) -> Command {
        let mut c = self.git.cmd(dir);
        c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_ASKPASS", "true").env("SSH_ASKPASS", "true");
        c.env("GIT_SSH_COMMAND", std::env::var("GIT_SSH_COMMAND").unwrap_or_else(|_| "ssh -o BatchMode=yes".into()));
        if let Some(gh) = &self.gh {
            c.arg("-c").arg("credential.https://github.com.helper=");
            c.arg("-c").arg(format!("credential.https://github.com.helper=!'{}' auth git-credential", gh.display()));
        }
        c
    }

    fn cmd(&self, dir: &Path) -> Command {
        self.cmd_in(Some(dir))
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Result<()> {
        let out = self.cmd(dir).args(args).stdin(Stdio::null()).output().context("running git")?;
        ensure!(out.status.success(), "git {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
        Ok(())
    }

    fn out(&self, dir: &Path, args: &[&str]) -> Option<String> {
        let o = self.cmd(dir).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    fn bytes(&self, dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
        let o = self.cmd(dir).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        o.status.success().then_some(o.stdout)
    }
}

pub fn url_of(repo: &str) -> Result<String> {
    if let Some(rest) = repo.strip_prefix("github:") {
        let ok = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        let parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
        ensure!(parts.len() == 2 && parts.iter().all(|p| ok(p)), "write it as github:you/repo");
        return Ok(format!("https://github.com/{}/{}.git", parts[0], parts[1]));
    }
    ensure!(crate::machine::is_repo(repo) || repo.starts_with('/'), "{repo}: a git repo's address (github:you/repo, https://..., git@host:path, or a folder)");
    Ok(repo.to_string())
}

/// An empty repo has none: main.
fn remote_branch(git: &Git, dir: &Path) -> String {
    if let Some(h) = git.out(dir, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        && let Some(b) = h.trim().strip_prefix("origin/") {
            return b.to_string();
        }
    let branches: Vec<String> = git.out(dir, &["branch", "-r", "--format=%(refname:short)"]).unwrap_or_default().lines().filter_map(|l| l.trim().strip_prefix("origin/").map(String::from)).filter(|b| b != "HEAD").collect();
    if branches.iter().any(|b| b == "main") || branches.is_empty() {
        return "main".into();
    }
    branches[0].clone()
}

// ---------- syncing ----------

#[derive(Debug, Default, Serialize)]
pub struct Done {
    pub came_in: Option<u64>,
    pub sent: bool,
    pub clashes: Vec<Clash>,
    /// home/'s files that came in, and that were sent, as paths in your home.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub home_in: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub home_out: Vec<String>,
    /// Said of home/'s files: secrets sealed, files not sent and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

struct Lock(#[allow(dead_code)] std::fs::File);

fn lock(place: &Place) -> Result<Lock> {
    use std::os::fd::AsRawFd;
    std::fs::create_dir_all(&place.state)?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(place.state.join("lock"))?;
    // SAFETY: flock on a file we own.
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
    ensure!(rc == 0, "can't lock {}", place.state.display());
    Ok(Lock(f))
}

pub fn settings(place: &Place) -> Option<Settings> {
    read_json(&place.settings())
}

pub fn on(place: &Place, git: &Git, repo: &str, computer: (&str, &str, &str), system: bool, apply: &dyn Fn(&Path) -> Result<()>) -> Result<Done> {
    let url = url_of(repo)?;
    let _l = lock(place)?;
    let dir = place.clone_dir();
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&place.state)?;
    let _ = std::fs::remove_file(place.base());
    let out = git.cmd_in(None).arg("clone").arg("--quiet").arg(&url).arg(&dir).stdin(Stdio::null()).output().context("running git")?;
    if !out.status.success() {
        bail!("couldn't reach {repo}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let branch = remote_branch(git, &dir);
    let s = Settings { repo: repo.to_string(), url, branch, computer: computer.0.to_string(), id: computer.1.to_string(), system, synced: None };
    write_json(&place.settings(), &s)?;
    sync_locked(place, git, computer.2, apply)
}

/// The repo, the other computers and this one's file stay as they are.
pub fn off(place: &Place) -> Result<()> {
    let _l = lock(place)?;
    for f in [place.settings(), place.base(), place.last()] {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_dir_all(place.clone_dir());
    Ok(())
}

pub fn now(place: &Place, git: &Git, system: &str, apply: &dyn Fn(&Path) -> Result<()>) -> Result<Done> {
    let _l = lock(place)?;
    sync_locked(place, git, system, apply)
}

fn sync_locked(place: &Place, git: &Git, system: &str, apply: &dyn Fn(&Path) -> Result<()>) -> Result<Done> {
    let mut last: Last = read_json(&place.last()).unwrap_or_default();
    last.tried = epoch();
    // Another computer sent something between fetching and sending: again, from it.
    let mut result = once(place, git, system, apply);
    for _ in 0..3 {
        match &result {
            Err(e) if ["[rejected]", "fetch first", "non-fast-forward"].iter().any(|r| format!("{e:#}").contains(r)) => result = once(place, git, system, apply),
            _ => break,
        }
    }
    match &result {
        Ok((_, apply_error)) => {
            last.ok = Some(last.tried);
            last.error = None;
            last.apply_error = apply_error.clone();
        }
        Err(e) => last.error = Some(format!("{e:#}")),
    }
    write_json(&place.last(), &last)?;
    result.map(|(d, _)| d)
}

fn once(place: &Place, git: &Git, system: &str, apply: &dyn Fn(&Path) -> Result<()>) -> Result<(Done, Option<String>)> {
    let mut s: Settings = settings(place).context("syncing your setup isn't on here: `nami sync on <repo>` turns it on")?;
    let dir = place.clone_dir();
    ensure!(dir.join(".git").exists(), "nami's copy of {} is gone: turn it on again (`nami sync on {}`)", s.repo, s.repo);
    git.run(&dir, &["fetch", "--quiet", "origin"]).with_context(|| format!("couldn't reach {}", s.repo))?;
    let remote = format!("origin/{}", s.branch);
    let head = git.out(&dir, &["rev-parse", "--verify", "--quiet", &format!("{remote}^{{commit}}")]).map(|h| h.trim().to_string());

    let ours_text = match std::fs::read(&place.user_file) {
        Ok(b) => String::from_utf8(b).context("your user.nami isn't text")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).context("reading your user.nami"),
    };
    let ours = doc(&ours_text).with_context(|| format!("{} can't be read, so it isn't synced until it's fixed", place.user_file.display()))?;
    // The repo's file keeps the name it has (user.nami from an older nami, tray's user.tray), for
    // computers that still read that one.
    let theirs_text = head.as_ref().and_then(|_| crate::oldnames::spellings(crate::config::USER_FILE).iter().find_map(|n| git.out(&dir, &["show", &format!("{remote}:{n}")])));
    let base_text = std::fs::read_to_string(place.base()).ok();
    let base = base_text.as_deref().and_then(|t| doc(t).ok());

    let mut done = Done::default();
    let mut apply_error = None;
    // home/, file by file, before the file: what comes in is linked by the apply.
    let sealing = Sealing::new(place);
    let home = sync_home(place, git, &dir, &remote, head.as_deref(), &sealing)?;
    done.clashes.extend(home.clashes.iter().cloned());
    done.home_in = home.took.clone();
    done.home_out = home.sent.clone();
    done.notes = home.notes.clone();
    let mut applied = false;
    // The file's new text and its clashes, when something came into it.
    let mut file_change: Option<(String, Vec<Clash>)> = None;
    let merged_text = match &theirs_text {
        None => ours_text.clone(),
        Some(tt) => {
            let theirs = doc(tt).context("the repo's user.nami can't be read")?;
            let ours_time = std::fs::metadata(&place.user_file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            let theirs_time: u64 = git.out(&dir, &["log", "-1", "--format=%ct", &remote]).and_then(|t| t.trim().parse().ok()).unwrap_or(0);
            let prefer_theirs = base.is_none() || theirs_time >= ours_time;
            let m = merge(base.as_ref(), &ours, &theirs, prefer_theirs);
            done.clashes.extend(m.clashes.iter().cloned());
            if same(&m.value, &ours) {
                ours_text.clone()
            } else {
                // The repo's file, comments and all, when nothing changed here; else this
                // one's, with what came in edited into it.
                let unchanged_here = base_text.as_deref().is_none_or(|b| doc(b).is_ok_and(|b| same(&strip_local(&b), &strip_local(&ours))));
                let text = if unchanged_here { rewrite(tt, &m.value) } else { rewrite(&ours_text, &m.value) };
                if let Ok(found) = crate::secrets::find(tt) {
                    ensure!(found.iter().all(|f| f.sealed), "a secret in the repo's user.nami isn't sealed, so nothing was taken from it: seal it there (`nami secret seal`)");
                }
                write_file(&place.user_file, text.as_bytes())?;
                file_change = Some((text.clone(), m.clashes.clone()));
                applied = true;
                if let Err(e) = apply(&place.user_file) {
                    apply_error = Some(format!("{e:#}"));
                }
                text
            }
        }
    };

    // What came in, logged to undo: the file's change and home/'s, as one.
    if file_change.is_some() || !home.changed.is_empty() {
        let from = computers_since(git, &dir, s.synced.as_deref(), &remote, &s.computer);
        let (after, mut clashes) = file_change.clone().unwrap_or_else(|| (ours_text.clone(), Vec::new()));
        clashes.extend(home.clashes.iter().cloned());
        let said: Vec<String> = file_change.as_ref().map(|_| summary(&ours_text, &after)).into_iter().chain(home_summary(&home.changed)).collect();
        let entry = Entry { id: 0, when: epoch(), from, summary: said.join("; "), clashes, before: ours_text.clone(), after, undone: false, home: home.changed.iter().map(|(rel, _, _)| rel.clone()).collect() };
        let id = log_entry(place, entry)?;
        keep_for_undo(place, id, &home.changed)?;
        done.came_in = Some(id);
    }
    if !home.took.is_empty() && !applied
        && let Err(e) = apply(&place.user_file)
    {
        apply_error = Some(format!("{e:#}"));
    }
    // This computer's own settings aren't a reason to send.
    let merged = doc(&merged_text)?;
    let theirs_now = theirs_text.as_deref().map(doc).transpose()?;
    let heartbeat_due = computer_line(git, &dir, &remote, &s.id).is_none_or(|c| c.last + 24 * 3600 < epoch() || c.name != s.computer || c.system != system);
    let file_differs = theirs_now.as_ref().is_none_or(|t| !same(&strip_local(t), &strip_local(&merged)));
    let copies = if s.system { system_copy(place, git, &dir, &remote, &s.id, &merged_text, &mut done.notes) } else { Vec::new() };
    let differs = file_differs || !home.send.is_empty() || !copies.is_empty();
    let shared_text = rewrite(&merged_text, &strip_local(&merged));
    if differs || heartbeat_due {
        if file_differs {
            let found = crate::secrets::find(&merged_text).unwrap_or_default();
            if let Some(f) = found.iter().find(|f| !f.sealed) {
                bail!("{} line {}: {} is a secret that isn't sealed, so your file isn't sent anywhere until it is (`nami secret seal {}`)", place.user_file.display(), f.line, f.path, place.user_file.display());
            }
        }
        match &head {
            Some(h) => git.run(&dir, &["checkout", "--quiet", "-B", &s.branch, h])?,
            None => {
                let _ = git.run(&dir, &["checkout", "--quiet", "--orphan", &s.branch]);
                let _ = git.run(&dir, &["rm", "-rfq", "--cached", "--ignore-unmatch", "."]);
            }
        }
        git.run(&dir, &["reset", "--quiet", "--hard"]).ok();
        if file_differs {
            // In the language, by the language's name, and the YAML it was goes.
            let at = if crate::lang::is(&shared_text) { dir.join(crate::config::USER_FILE) } else { crate::oldnames::find(&dir.join(crate::config::USER_FILE)) };
            std::fs::write(&at, &shared_text)?;
            for old in crate::oldnames::old_paths(&at).iter().filter(|_| crate::lang::is(&shared_text)) {
                let _ = std::fs::remove_file(old);
            }
        }
        let to_home = home.send.iter().map(|(rel, b)| (Path::new(crate::dotfiles::HOME).join(rel), b));
        for (rel, bytes) in to_home.chain(copies.iter().map(|(rel, b)| (PathBuf::from(rel), b))) {
            let at = dir.join(rel);
            match bytes {
                Some(b) => {
                    std::fs::create_dir_all(at.parent().unwrap())?;
                    std::fs::write(&at, b)?;
                }
                None => {
                    let _ = std::fs::remove_file(&at);
                }
            }
        }
        if !dir.join("README.md").exists() {
            std::fs::write(dir.join("README.md"), README)?;
        }
        let line = Computer { name: s.computer.clone(), system: system.to_string(), last: epoch(), this: false, saved: false };
        std::fs::create_dir_all(dir.join("computers"))?;
        std::fs::write(dir.join("computers").join(format!("{}.yaml", s.id)), format!("name: {}\nsystem: {}\nlast: {}\n", yaml_word(&line.name), yaml_word(&line.system), line.last))?;
        git.run(&dir, &["add", "-A"])?;
        // Nothing of home/ goes with a secret in it plainly: what's staged is checked again.
        for (rel, _) in home.send.iter().filter(|(_, b)| b.is_some()) {
            let staged = git.bytes(&dir, &["show", &format!(":{}/{rel}", crate::dotfiles::HOME)]).unwrap_or_default();
            if !crate::home_secrets::find(rel, &String::from_utf8_lossy(&staged)).is_empty() {
                let _ = git.run(&dir, &["reset", "--quiet", "--hard"]);
                bail!("~/{rel}: a secret would have been sent plainly (a bug); nothing was sent");
            }
        }
        let mut what = if file_differs { theirs_text.as_deref().map(|t| summary(t, &shared_text)).unwrap_or_else(|| "first copy of your setup".into()) } else if differs { String::new() } else { "still here".into() };
        if !home.sent.is_empty() {
            let files: Vec<String> = home.sent.iter().map(|r| format!("~/{r}")).collect();
            let said = format!("changed {}", crate::cmd::files::and_list(&files));
            what = if what.is_empty() { said } else { format!("{what}; {said}") };
        }
        if !copies.is_empty() {
            what = if what.is_empty() { "its system configuration".into() } else { format!("{what}; its system configuration") };
        }
        let message = format!("{}: {what}\n\nComputer: {}\n", s.computer, s.computer);
        let ident = format!("user.name={}", s.computer);
        let mail = format!("user.email=nami@{}.invalid", s.id);
        git.run(&dir, &["-c", &ident, "-c", &mail, "-c", "commit.gpgsign=false", "commit", "--quiet", "--allow-empty", "-m", &message])?;
        git.run(&dir, &["push", "--quiet", "origin", &format!("HEAD:refs/heads/{}", s.branch)])?;
        done.sent = differs;
    }
    let synced = git.out(&dir, &["rev-parse", "HEAD"]).map(|h| h.trim().to_string()).or(head);
    if synced != s.synced {
        s.synced = synced;
        write_json(&place.settings(), &s)?;
    }
    write_file(&place.base(), merged_text.as_bytes())?;
    Ok((done, apply_error))
}

/// The most one file of a system's configuration may be to be kept in the repo.
const COPIED: u64 = 1 << 20;

/// This computer's system configuration, for the repo's computers/<id>/: what of it changed since
/// the copy there. /etc/nami's files as they are, and the whole user.nami, with the settings that
/// are this computer's alone. Never read back by a sync: `nami sync system` writes it out.
fn system_copy(place: &Place, git: &Git, dir: &Path, remote: &str, id: &str, user: &str, notes: &mut Vec<String>) -> Vec<(String, Option<Vec<u8>>)> {
    let at = format!("computers/{id}");
    let notes = std::cell::RefCell::new(notes);
    let mut now = std::collections::BTreeMap::new();
    // (What can't be sent: the copy from before stays.)
    let mut kept = Vec::new();
    let mut take = |rel: String, bytes: Vec<u8>, from: &str| {
        let text = String::from_utf8_lossy(&bytes);
        match crate::home_secrets::plain_in(&rel, &text) {
            true => {
                notes.borrow_mut().push(format!("{from} isn't copied: it has a secret that isn't sealed, or can't be read (`nami secret seal`)"));
                kept.push(format!("{at}/{rel}"));
            }
            false => {
                now.insert(format!("{at}/{rel}"), bytes);
            }
        }
    };
    take(crate::config::USER_FILE.to_string(), user.as_bytes().to_vec(), "your user.nami");
    let mut todo = vec![(place.system.clone(), String::new())];
    while let Some((folder, rel)) = todo.pop() {
        let mut names: Vec<_> = std::fs::read_dir(&folder).into_iter().flatten().flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let Ok(name) = e.file_name().into_string() else { continue };
            let (path, rel) = (e.path(), format!("{rel}{name}"));
            let Ok(m) = path.symlink_metadata() else { continue };
            // (Its files and packages/, not backups and what else is kept there.)
            let wanted = rel.starts_with("packages/") || name == "nami.lock" || name.ends_with(".nami") || name.ends_with(".nami.yaml");
            if m.is_dir() && (rel == crate::config::PACKAGES_DIR || rel.starts_with("packages/")) && name != ".git" {
                todo.push((path, format!("{rel}/")));
            } else if m.is_file() && wanted {
                match std::fs::read(&path) {
                    Ok(b) if m.len() <= COPIED => take(format!("system/{rel}"), b, &path.display().to_string()),
                    Ok(_) => notes.borrow_mut().push(format!("{} isn't copied: it's over 1 MB", path.display())),
                    Err(e) => notes.borrow_mut().push(format!("{} isn't copied: {e}", path.display())),
                }
            }
        }
    }
    let there = git.out(dir, &["ls-tree", "-r", "--name-only", remote, &format!("{at}/")]).unwrap_or_default();
    let mut out: Vec<(String, Option<Vec<u8>>)> = there.lines().filter(|l| !now.contains_key(*l) && !kept.iter().any(|k| k == l)).map(|l| (l.to_string(), None)).collect();
    out.extend(now.into_iter().filter(|(rel, b)| git.bytes(dir, &["show", &format!("{remote}:{rel}")]).as_ref() != Some(b)).map(|(rel, b)| (rel, Some(b))));
    out
}

/// Writes the copy of `computer`'s system configuration to `to`, a folder that isn't there yet.
pub fn system_to(place: &Place, git: &Git, computer: &str, to: &Path) -> Result<()> {
    let s = settings(place).context("syncing your setup isn't on here: `nami sync on <repo>` turns it on")?;
    let (dir, remote) = (place.clone_dir(), format!("origin/{}", s.branch));
    git.run(&dir, &["fetch", "--quiet", "origin"]).with_context(|| format!("couldn't reach {}", s.repo))?;
    let all = status(place, Some(git)).computers;
    let names = || crate::tell::and_list(&all.iter().filter(|c| c.saved).map(|c| c.name.clone()).collect::<Vec<_>>());
    let ids = git.out(&dir, &["ls-tree", "-d", "--name-only", &format!("{remote}:computers")]).unwrap_or_default();
    // (Two of one name, as after a new installation: the last that synced.)
    let id = ids.lines().filter_map(|id| Some((computer_line(git, &dir, &remote, id)?, id))).filter(|(c, id)| c.name == computer || *id == computer).max_by_key(|(c, _)| c.last).map(|(_, id)| id.to_string());
    let Some(id) = id else {
        match all.iter().any(|c| c.saved) {
            true => bail!("no system configuration of {computer} is in {}: it has {}'s", s.repo, names()),
            false => bail!("no system configuration is in {}: `nami sync on --system`, on the computer it is of, puts it there", s.repo),
        }
    };
    ensure!(to.symlink_metadata().is_err(), "{} is there already: name another folder with --to", to.display());
    let at = format!("computers/{id}/");
    let files = git.out(&dir, &["ls-tree", "-r", "-z", "--name-only", &remote, &at]).unwrap_or_default();
    for f in files.split('\0').filter(|f| !f.is_empty()) {
        let rel = Path::new(f.strip_prefix(&at).unwrap_or(f));
        ensure!(rel.components().all(|c| matches!(c, std::path::Component::Normal(_))), "{f:?} isn't a path in a folder");
        let bytes = git.bytes(&dir, &["show", &format!("{remote}:{f}")]).with_context(|| format!("reading {f}"))?;
        let at = to.join(rel);
        std::fs::create_dir_all(at.parent().unwrap())?;
        std::fs::write(&at, bytes)?;
    }
    Ok(())
}

const README: &str = "# Your setup\n\nYour apps and settings (user.nami) and your settings files (home/), kept the same on each of\nyour computers by nami (Settings › Sync › Keep This Setup on All Your Computers, or `nami sync`).\nKeep this repository private. Secrets in it are sealed (`nami secret seal`; in home/, `nami-sealed:`).\n";

fn yaml_word(s: &str) -> String {
    serde_yaml::to_string(&Value::from(s)).unwrap_or_default().trim().to_string()
}

fn computers_since(git: &Git, dir: &Path, since: Option<&str>, remote: &str, me: &str) -> Vec<String> {
    let range = match since {
        Some(s) if git.out(dir, &["cat-file", "-e", &format!("{s}^{{commit}}")]).is_some() => format!("{s}..{remote}"),
        _ => remote.to_string(),
    };
    let said = git.out(dir, &["log", "--format=%(trailers:key=Computer,valueonly)", &range]).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for name in said.lines().map(str::trim).filter(|n| !n.is_empty() && *n != me) {
        if !out.iter().any(|o| o == name) {
            out.push(name.to_string());
        }
    }
    out
}

fn computer_line(git: &Git, dir: &Path, remote: &str, id: &str) -> Option<Computer> {
    let text = git.out(dir, &["show", &format!("{remote}:computers/{id}.yaml")])?;
    serde_yaml::from_str(&text).ok()
}

fn log_entry(place: &Place, mut e: Entry) -> Result<u64> {
    let mut log: Vec<Entry> = read_json(&place.log()).unwrap_or_default();
    e.id = log.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    let id = e.id;
    log.push(e);
    let keep = log.len().saturating_sub(200);
    log.drain(..keep);
    write_json(&place.log(), &log)?;
    // home/'s files of the syncs no longer in the log go with them.
    if let Ok(dirs) = std::fs::read_dir(place.state.join("undo")) {
        for d in dirs.flatten() {
            let n = d.file_name().to_string_lossy().parse::<u64>().ok();
            if !n.is_some_and(|n| log.iter().any(|e| e.id == n)) {
                let _ = std::fs::remove_dir_all(d.path());
            }
        }
    }
    Ok(id)
}

/// `added ~/.zshrc`, `changed ~/.vimrc and ~/.gitconfig`, `removed ~/.npmrc`.
fn home_summary(changed: &[Changed]) -> Vec<String> {
    let files = |pick: fn(&Was, &Was) -> bool| -> Vec<String> { changed.iter().filter(|(_, b, a)| pick(b, a)).map(|(rel, _, _)| format!("~/{rel}")).collect() };
    let mut out = Vec::new();
    for (word, list) in [("added", files(|b, a| b.is_none() && a.is_some())), ("changed", files(|b, a| b.is_some() && a.is_some())), ("removed", files(|b, a| b.is_some() && a.is_none()))] {
        if !list.is_empty() {
            out.push(format!("{word} {}", crate::cmd::files::and_list(&list)));
        }
    }
    out
}

/// home/'s files before and after sync `id`, for `nami sync undo`: private, like base-home/.
fn keep_for_undo(place: &Place, id: u64, changed: &[Changed]) -> Result<()> {
    if changed.is_empty() {
        return Ok(());
    }
    let undo = place.state.join("undo");
    let dir = place.undo_dir(id);
    let _ = std::fs::remove_dir_all(&dir);
    for d in [&undo, &dir] {
        std::fs::create_dir_all(d)?;
        std::fs::set_permissions(d, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    }
    for (rel, before, after) in changed {
        for (side, bytes) in [("before", before), ("after", after)] {
            if let Some(b) = bytes {
                crate::secrets::install_file(&dir.join(side).join(rel), b, 0o600)?;
            }
        }
    }
    Ok(())
}

pub fn entries(place: &Place) -> Vec<Entry> {
    read_json(&place.log()).unwrap_or_default()
}

/// Each thing entry `id` changed goes back, unless it's been changed again since: in the
/// file, setting by setting; in home/, file by file. A home/ file changed again since is
/// merged setting by setting, its change since winning; one nami can't merge stays.
pub fn undo(place: &Place, id: u64) -> Result<Undone> {
    let _l = lock(place)?;
    let mut log = entries(place);
    let e = log.iter_mut().find(|e| e.id == id).with_context(|| format!("there's no change {id} to undo (`nami sync status` lists them)"))?;
    ensure!(!e.undone, "change {id} is undone already");
    let current_text = std::fs::read_to_string(&place.user_file).unwrap_or_default();
    let (after, before, current) = (doc(&e.after)?, doc(&e.before)?, doc(&current_text)?);
    let back = merge(Some(&after), &current, &before, false).value;
    let text = rewrite(&current_text, &back);
    if text != current_text {
        write_file(&place.user_file, text.as_bytes())?;
    }
    let mut notes = Vec::new();
    let mine = home_dir_of(place);
    let kept = place.undo_dir(id);
    for rel in e.home.iter().filter(|r| crate::home::check_rel(r).is_ok()) {
        let here = mine.join(rel);
        if here.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            notes.push(format!("~/{rel} is a link in home/ now, so it stays"));
            continue;
        }
        let (was, left, now) = (read_bytes(&kept.join("before").join(rel)), read_bytes(&kept.join("after").join(rel)), read_bytes(&here));
        let back = if now == left {
            was
        } else if now == was {
            continue;
        } else {
            match (&left, &now, &was) {
                (Some(l), Some(n), Some(w)) => match crate::home::merge_texts(rel, l, n, w) {
                    Some((text, _)) => Some(text.into_bytes()),
                    None => {
                        notes.push(format!("~/{rel} changed again since, so it stays"));
                        continue;
                    }
                },
                _ => {
                    notes.push(format!("~/{rel} changed again since, so it stays"));
                    continue;
                }
            }
        };
        match &back {
            Some(b) => write_file(&here, b)?,
            None => {
                std::fs::remove_file(&here).with_context(|| format!("taking out {}", here.display()))?;
                // And the folders it leaves empty, up to home/.
                let mut d = here.parent();
                while let Some(p) = d.filter(|p| *p != mine && p.starts_with(&mine)) {
                    if std::fs::remove_dir(p).is_err() {
                        break;
                    }
                    d = p.parent();
                }
            }
        }
    }
    e.undone = true;
    let summary = e.summary.clone();
    write_json(&place.log(), &log)?;
    Ok(Undone { summary, notes })
}

pub fn status(place: &Place, git: Option<&Git>) -> Status {
    let s = settings(place);
    let mut st = Status { on: s.is_some(), last: read_json(&place.last()).unwrap_or_default(), ..Default::default() };
    let mut entries = entries(place);
    entries.reverse();
    entries.truncate(30);
    st.entries = entries;
    if let Some(s) = s {
        st.repo = Some(s.repo.clone());
        st.computer = Some(s.computer.clone());
        let dir = place.clone_dir();
        let remote = format!("origin/{}", s.branch);
        if let Some(git) = git {
            let names = git.out(&dir, &["ls-tree", "--name-only", &format!("{remote}:computers")]).unwrap_or_default();
            let folders = git.out(&dir, &["ls-tree", "-d", "--name-only", &format!("{remote}:computers")]).unwrap_or_default();
            for n in names.lines().filter(|n| n.ends_with(".yaml")) {
                let id = n.trim_end_matches(".yaml");
                if let Some(mut c) = computer_line(git, &dir, &remote, id) {
                    c.this = id == s.id;
                    c.saved = folders.lines().any(|f| f == id);
                    st.computers.push(c);
                }
            }
        }
        st.computers.sort_by(|a, b| b.this.cmp(&a.this).then(a.name.cmp(&b.name)));
    }
    st
}

// ---------- GitHub: signing in, and a private repo of your own ----------

pub fn gh(root: &Path, fetch: bool) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NAMI_GH").map(PathBuf::from) {
        return Some(p).filter(|p| p.is_file());
    }
    if let Some(bin) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join("gh")).find(|p| p.is_file()) {
        return Some(bin);
    }
    let store = crate::store::Store::open(root).ok()?;
    let index = crate::index::Index::load(&store).ok()?;
    let out = index.get("gh").ok()?.outputs.get("out").cloned().flatten()?;
    if !store.is_valid(crate::store::base_name(&out)) {
        if !fetch {
            return None;
        }
        crate::say!("fetching GitHub's command-line tool (once)");
        store.realise(std::slice::from_ref(&out)).ok()?;
    }
    Some(store.phys(&out).join("bin/gh")).filter(|p| p.is_file())
}

pub fn github_user(gh: &Path) -> Option<String> {
    let o = Command::new(gh).args(["api", "user", "--jq", ".login"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|u| o.status.success() && !u.is_empty())
}

/// In what gh says: "First copy your one-time code: 1A2B-3C4D", or, with a clipboard to copy it to
/// itself, "One-time code (1A2B-3C4D) copied to clipboard".
pub fn device_code(line: &str) -> Option<String> {
    let part = |p: &str| p.len() == 4 && p.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    line.contains("code")
        .then(|| line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).find(|w| w.split_once('-').is_some_and(|(a, b)| part(a) && part(b))))
        .flatten()
        .map(String::from)
}

/// GitHub's device sign-in, through gh: `told` hears the code to enter.
pub fn sign_in(gh: &Path, told: &mut dyn FnMut(&str)) -> Result<String> {
    if let Some(u) = github_user(gh) {
        return Ok(u);
    }
    let mut child = Command::new(gh)
        .args(["auth", "login", "--hostname", "github.com", "--git-protocol", "https", "--web", "--scopes", "repo"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {}", gh.display()))?;
    let mut stdin = child.stdin.take();
    let stderr = child.stderr.take().unwrap();
    let mut said = Vec::new();
    // gh says the code, then waits for Enter to open the browser.
    let mut reader = std::io::BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = std::io::BufRead::read_until(&mut reader, b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf).to_string();
        if let Some(code) = device_code(&line) {
            told(&code);
            if let Some(mut i) = stdin.take() {
                let _ = i.write_all(b"\n");
            }
        }
        said.push(line.trim().to_string());
    }
    let ok = child.wait()?.success();
    ensure!(ok, "GitHub sign-in didn't finish: {}", said.iter().rev().find(|l| !l.is_empty()).cloned().unwrap_or_default());
    github_user(gh).context("signed in, but GitHub doesn't say who")
}

pub fn github_repo(gh: &Path, user: &str) -> Result<String> {
    let name = format!("{user}/nami-setup");
    let there = Command::new(gh).args(["repo", "view", &name, "--json", "name"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?.success();
    if !there {
        let o = Command::new(gh).args(["repo", "create", &name, "--private", "--description", "My apps and settings, kept the same on my computers by nami"]).stdin(Stdio::null()).output()?;
        ensure!(o.status.success(), "couldn't make the private repository {name} on GitHub: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(format!("github:{name}"))
}

// ---------- the user timer ----------

const UNIT: &str = "nami-setup-sync";
/// tray's, replaced by nami's when syncing is turned on or off.
const OLD_UNIT: &str = "tray-setup-sync";

fn old_units_off() {
    if !units_dir().join(format!("{OLD_UNIT}.timer")).exists() {
        return;
    }
    if std::env::var_os("NAMI_SYNC_NO_UNITS").is_none() {
        let _ = Command::new("systemctl").args(["--user", "disable", "--now", &format!("{OLD_UNIT}.timer"), &format!("{OLD_UNIT}.path")]).stderr(Stdio::null()).status();
    }
    for kind in ["service", "timer", "path"] {
        let _ = std::fs::remove_file(units_dir().join(format!("{OLD_UNIT}.{kind}")));
    }
}

/// Your user.nami as the path unit names it: in your home, by %h, so the unit doesn't
/// depend on where the home is.
fn watched(file: &Path) -> String {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match file.strip_prefix(&home) {
        Ok(rel) if !home.as_os_str().is_empty() => format!("%h/{}", rel.display()),
        _ => file.display().to_string(),
    }
}

fn units_dir() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    config.join("systemd/user")
}

/// Without user systemd, said; syncing by hand still works.
pub fn units_on(nami: &Path) -> Result<()> {
    old_units_off();
    let dir = units_dir();
    std::fs::create_dir_all(&dir)?;
    let t = nami.display();
    std::fs::write(dir.join(format!("{UNIT}.service")), format!("[Unit]\nDescription=Keep your setup the same on your computers (nami sync)\nAfter=network-online.target\n\n[Service]\nType=oneshot\nExecStart={t} sync now --quiet --settle 5\nNice=10\n"))?;
    std::fs::write(dir.join(format!("{UNIT}.timer")), format!("[Unit]\nDescription=Keep your setup the same on your computers, every 15 minutes and at login\n\n[Timer]\nOnStartupSec=1min\nOnUnitActiveSec=15min\nRandomizedDelaySec=1min\n\n[Install]\nWantedBy=timers.target\n"))?;
    std::fs::write(dir.join(format!("{UNIT}.path")), format!("[Unit]\nDescription=Keep your setup the same on your computers, as soon as it changes\n\n[Path]\nPathChanged={}\nPathChanged={}\nUnit={UNIT}.service\nTriggerLimitIntervalSec=60\nTriggerLimitBurst=6\n\n[Install]\nWantedBy=default.target\n", watched(&crate::config::user_file()), watched(&home_dir_of(&Place::mine()))))?;
    if std::env::var_os("NAMI_SYNC_NO_UNITS").is_some() {
        return Ok(());
    }
    let ok = Command::new("systemctl").args(["--user", "daemon-reload"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        && Command::new("systemctl").args(["--user", "enable", "--now", &format!("{UNIT}.timer"), &format!("{UNIT}.path")]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        eprintln!("this computer has no user services running, so it syncs when you run `nami sync now`");
    }
    Ok(())
}

pub fn units_off() {
    old_units_off();
    if std::env::var_os("NAMI_SYNC_NO_UNITS").is_none() {
        let _ = Command::new("systemctl").args(["--user", "disable", "--now", &format!("{UNIT}.timer"), &format!("{UNIT}.path")]).stderr(Stdio::null()).status();
    }
    for kind in ["service", "timer", "path"] {
        let _ = std::fs::remove_file(units_dir().join(format!("{UNIT}.{kind}")));
    }
    if std::env::var_os("NAMI_SYNC_NO_UNITS").is_none() {
        let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).stderr(Stdio::null()).status();
    }
}

// ---------- nami sync ----------

#[derive(clap::Subcommand)]
pub enum SyncCommand {
    /// Turn it on: your user.nami and home/ kept in a private git repo of yours, and the
    /// same on each computer you turn it on on. No repo: your GitHub account's nami-setup (made private,
    /// signed in to in your browser, if need be)
    On {
        /// github:you/repo, a git URL (https://..., git@host:path), or a folder
        repo: Option<String>,
        /// Keep a copy of this computer's system configuration in the repo too: /etc/nami, and the
        /// settings of your user.nami that are this computer's alone (displays, graphics card,
        /// sound). It isn't applied to other computers: `nami sync system` writes it to a folder
        #[arg(long)]
        system: bool,
        /// Don't apply what comes in (tests)
        #[arg(long, hide = true)]
        no_apply: bool,
        /// Each step as a JSON line (for Settings)
        #[arg(long)]
        json: bool,
    },
    /// Sync now: what changed here goes to the repo, what changed on your other computers
    /// comes here (and is applied)
    Now {
        /// Say nothing unless something went wrong (the timer)
        #[arg(long)]
        quiet: bool,
        /// Wait this many seconds first, for a file still being written to settle
        #[arg(long, default_value_t = 0)]
        settle: u64,
        #[arg(long, hide = true)]
        no_apply: bool,
        #[arg(long)]
        json: bool,
    },
    /// Whether it's on, the last sync, your computers, and what came in
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Write a computer's saved system configuration to a folder (`nami sync on --system` saves it)
    System {
        /// Its name, as `nami sync status` has it
        computer: String,
        /// The folder to make [default: one of the computer's name, here]
        #[arg(long)]
        to: Option<PathBuf>,
    },
    /// Undo what one sync changed here (`nami sync status` numbers them); the undoing is synced too
    Undo {
        id: u64,
        #[arg(long, hide = true)]
        no_apply: bool,
    },
    /// Sign in to GitHub in your browser (through GitHub's own tool, gh)
    SignIn {
        #[arg(long)]
        json: bool,
    },
    /// Turn it off on this computer (nami doesn't change the repo, your file or your other computers)
    Off,
}

fn step(json: bool, step: &str, message: &str) {
    if json {
        println!("{}", serde_json::json!({ "step": step, "percent": null, "message": message }));
    } else if step != "done" {
        eprintln!("{message}");
    }
}

fn nami_exe() -> PathBuf {
    let fixed = crate::migrate::here().join("bin/nami");
    if fixed.is_file() {
        return fixed;
    }
    std::env::current_exe().unwrap_or(fixed)
}

fn applier(skip: bool) -> impl Fn(&Path) -> Result<()> {
    move |file: &Path| {
        if skip {
            return Ok(());
        }
        let exe = std::env::current_exe()?;
        let o = Command::new(exe).arg("apply").arg(file).stdin(Stdio::null()).output()?;
        ensure!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("nami apply failed"));
        Ok(())
    }
}

fn git_here(root: &Path, fetch_gh: bool) -> Result<Git> {
    Ok(Git::new(crate::machine::Git::get(root)?, gh(root, fetch_gh)))
}

pub fn cli(command: SyncCommand) -> Result<()> {
    ensure!(!crate::profile::is_root(), "syncing a setup is each person's own: run it as yourself, not root");
    let root = PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into()));
    let place = Place::mine();
    let (name, id, system) = this_computer();
    match command {
        SyncCommand::On { repo, system: copy, no_apply, json } => {
            let repo = match repo {
                Some(r) => r,
                None => {
                    step(json, "signing-in", "Signing in to GitHub…");
                    let gh = gh(&root, true).context("GitHub's command-line tool (gh) isn't here, and the catalog doesn't have it: name a git repo instead (`nami sync on git@host:you/setup.git`)")?;
                    let user = sign_in(&gh, &mut |code| {
                        if json {
                            println!("{}", serde_json::json!({ "step": "code", "percent": null, "message": code }));
                        } else {
                            eprintln!("Enter this code at https://github.com/login/device: {code}");
                        }
                    })?;
                    step(json, "repo", &format!("Signed in as {user}. Finding your private repository…"));
                    github_repo(&gh, &user)?
                }
            };
            step(json, "syncing", &format!("Bringing your setup together with {repo}…"));
            let git = git_here(&root, repo.starts_with("github:") || repo.contains("github.com"))?;
            let done = on(&place, &git, &repo, (&name, &id, &system), copy, &applier(no_apply))?;
            units_on(&nami_exe())?;
            let said = match (&done.came_in, done.sent) {
                (Some(_), _) => format!("On. Your setup from {repo} is on this computer now; it's kept the same from here on."),
                (None, true) => format!("On. Your setup is in {repo}; turn it on on your other computers too."),
                (None, false) => "On. This computer already had the same setup.".to_string(),
            };
            step(json, "done", &said);
            if !json {
                eprintln!("{said}");
            }
            Ok(())
        }
        SyncCommand::Now { quiet, settle, no_apply, json } => {
            std::thread::sleep(std::time::Duration::from_secs(settle.min(60)));
            let git = git_here(&root, false)?;
            if settings(&place).is_none() {
                ensure!(quiet, "syncing your setup isn't on here: `nami sync on <repo>` turns it on");
                return Ok(());
            }
            let done = now(&place, &git, &system, &applier(no_apply))?;
            if json {
                println!("{}", serde_json::to_string(&done)?);
            } else if !quiet {
                let log = entries(&place);
                match done.came_in.and_then(|id| log.iter().find(|e| e.id == id)) {
                    Some(e) if !e.from.is_empty() => eprintln!("From {}: {}", e.from.join(" and "), e.summary),
                    Some(e) => eprintln!("{}", e.summary),
                    None if done.sent => eprintln!("Sent this computer's changes."),
                    None => eprintln!("Up to date."),
                }
                for c in &done.clashes {
                    match c.path.starts_with("~/") {
                        // A settings file: the newer one won, the other is kept beside it.
                        true => eprintln!("  both computers changed {}: kept {}; the other version is in {}", c.path, if c.took_theirs { "the other's, the newer" } else { "this one's, the newer" }, c.theirs.clone().unwrap_or_default()),
                        false => eprintln!("  both computers changed {}: kept {} ({})", c.path, if c.took_theirs { "the other's" } else { "this one's" }, if c.took_theirs { c.theirs.clone() } else { c.ours.clone() }.unwrap_or_else(|| "taken out".into())),
                    }
                }
            }
            if !quiet {
                for n in &done.notes {
                    eprintln!("  {n}");
                }
            }
            if let Some(e) = read_json::<Last>(&place.last()).and_then(|l| l.apply_error) {
                eprintln!("what came in couldn't all be installed: {e}");
            }
            Ok(())
        }
        SyncCommand::System { computer, to } => {
            let to = to.unwrap_or_else(|| PathBuf::from(computer.replace('/', "-")));
            system_to(&place, &git_here(&root, false)?, &computer, &to)?;
            println!("{}: its system configuration is in {}, and its user.nami", to.display(), to.join("system").display());
            Ok(())
        }
        SyncCommand::Status { json } => {
            let git = git_here(&root, false).ok();
            let mut st = status(&place, git.as_ref());
            st.github_cli = gh(&root, false).is_some() || crate::store::Store::open(&root).ok().and_then(|s| crate::index::Index::load(&s).ok()).is_some_and(|i| i.get("gh").is_ok());
            if json {
                println!("{}", serde_json::to_string(&st)?);
                return Ok(());
            }
            if !st.on {
                println!("Off. `nami sync on` keeps your setup the same on all your computers.");
                return Ok(());
            }
            let paint = crate::style::out();
            let now = crate::tell::now();
            println!("{} {}", paint.bold("On"), paint.dim(&format!("· {} · this computer: {}", st.repo.unwrap_or_default(), st.computer.unwrap_or_default())));
            let say = |l: &str| println!("{}", paint.line(&format!("  {l}")));
            match (&st.last.ok, &st.last.error) {
                (_, Some(e)) => say(&format!("✗ Last sync failed: {e} · nami sync now")),
                (Some(t), None) => say(&format!("✓ Last synced {}", crate::tell::ago(*t, now))),
                _ => say("⚠ Not synced yet · nami sync now"),
            }
            if !st.computers.is_empty() {
                println!("\n{}", paint.bold("Computers"));
            }
            for c in &st.computers {
                println!("  {}{} {}", paint.bold(&c.name), if c.this { " (this one)" } else { "" }, paint.dim(&format!("· {} · last synced {}{}", c.system, crate::tell::ago(c.last, now), if c.saved { " · system configuration saved" } else { "" })));
            }
            if !st.entries.is_empty() {
                println!("\n{}", paint.bold("Lately"));
            }
            for e in st.entries.iter().take(10) {
                let from = if e.from.is_empty() { String::new() } else { format!("From {}: ", e.from.join(" and ")) };
                println!("  {}  {}  {from}{}{}", paint.dim(&format!("{:>3}", e.id)), paint.dim(&crate::tell::ago(e.when, now)), e.summary, if e.undone { paint.dim(" (undone)") } else { String::new() });
            }
            Ok(())
        }
        SyncCommand::Undo { id, no_apply } => {
            let undone = undo(&place, id)?;
            eprintln!("Undid: {}", undone.summary);
            for n in &undone.notes {
                eprintln!("  {n}");
            }
            applier(no_apply)(&place.user_file)?;
            if settings(&place).is_some() {
                let git = git_here(&root, false)?;
                if let Err(e) = now(&place, &git, &system, &applier(true)) {
                    eprintln!("not synced yet ({e:#}); it will be at the next sync");
                }
            }
            Ok(())
        }
        SyncCommand::SignIn { json } => {
            let gh = gh(&root, true).context("GitHub's command-line tool (gh) isn't here, and the catalog doesn't have it")?;
            let user = sign_in(&gh, &mut |code| {
                if json {
                    println!("{}", serde_json::json!({ "step": "code", "percent": null, "message": code }));
                } else {
                    eprintln!("Enter this code at https://github.com/login/device: {code}");
                }
            })?;
            step(json, "done", &format!("Signed in to GitHub as {user}."));
            if !json {
                eprintln!("Signed in to GitHub as {user}.");
            }
            Ok(())
        }
        SyncCommand::Off => {
            off(&place)?;
            units_off();
            eprintln!("Off on this computer. nami doesn't change your file.");
            Ok(())
        }
    }
}

#[cfg(test)]
#[allow(deprecated)] // age's x25519 keys
mod tests {
    use super::*;
    use age::secrecy::ExposeSecret;

    fn v(s: &str) -> Value {
        doc(s).unwrap()
    }

    #[test]
    fn what_one_side_changed_is_taken() {
        let base = v("packages: [jq]\nnamios: { dock: { size: medium }, appearance: { look: dark } }\n");
        let ours = v("packages: [jq, gimp]\nnamios: { dock: { size: medium }, appearance: { look: dark } }\n");
        let theirs = v("packages: [jq]\nnamios: { dock: { size: small }, appearance: { look: dark } }\n");
        let m = merge(Some(&base), &ours, &theirs, false);
        assert!(same(&m.value, &v("packages: [jq, gimp]\nnamios: { dock: { size: small }, appearance: { look: dark } }\n")), "{:?}", m.value);
        assert!(m.clashes.is_empty());
    }

    #[test]
    fn apps_added_on_both_are_both_kept_and_removals_go() {
        let base = v("packages: [jq, vlc]\n");
        let ours = v("packages: [jq, vlc, gimp]\n");
        let theirs = v("packages: [jq, firefox]\n");
        let m = merge(Some(&base), &ours, &theirs, true);
        assert!(same(&m.value, &v("packages: [jq, gimp, firefox]\n")), "{:?}", m.value);
        assert!(m.clashes.is_empty());
    }

    #[test]
    fn both_changed_one_thing_last_writer_wins_and_its_said() {
        let base = v("namios: { dock: { size: medium } }\n");
        let ours = v("namios: { dock: { size: large } }\n");
        let theirs = v("namios: { dock: { size: small } }\n");
        let m = merge(Some(&base), &ours, &theirs, true);
        assert!(same(&m.value, &theirs), "{:?}", m.value);
        assert_eq!(m.clashes, vec![Clash { path: "namios.dock.size".into(), ours: Some("large".into()), theirs: Some("small".into()), took_theirs: true }]);
        let m = merge(Some(&base), &ours, &theirs, false);
        assert!(same(&m.value, &ours), "{:?}", m.value);
        assert!(!m.clashes[0].took_theirs);
    }

    #[test]
    fn a_change_against_a_removal_is_a_clash_not_a_loss() {
        let base = v("env: { EDITOR: vim }\n");
        let ours = v("{}\n");
        let theirs = v("env: { EDITOR: nvim }\n");
        let m = merge(Some(&base), &ours, &theirs, true);
        assert!(same(&m.value, &theirs), "{:?}", m.value);
        assert_eq!(m.clashes.len(), 1);
        assert_eq!(m.clashes[0].ours, None);
    }

    #[test]
    fn this_computers_own_settings_stay_and_arent_a_difference() {
        let base = v("namios: { displays: { DP-1: { scale: 1 } }, dock: { size: medium } }\n");
        let ours = v("namios: { displays: { DP-1: { scale: 1 } }, dock: { size: medium } }\n");
        let theirs = v("namios: { displays: { eDP-1: { scale: 2 } }, dock: { size: small } }\n");
        let m = merge(Some(&base), &ours, &theirs, true);
        assert!(same(&m.value, &v("namios: { displays: { DP-1: { scale: 1 } }, dock: { size: small } }\n")), "{:?}", m.value);
        assert!(m.clashes.is_empty());
        assert_eq!(strip_local(&ours), v("namios: { dock: { size: medium } }\n"));
    }

    #[test]
    fn what_doesnt_apply_here_is_kept() {
        // Ubuntu's file never had namios:, the namiOS one's does: kept, on both.
        let base = v("packages: [jq]\n");
        let ours = v("packages: [jq, htop]\n");
        let theirs = v("packages: [jq]\nnamios: { dock: { on: true } }\n");
        let m = merge(Some(&base), &ours, &theirs, false);
        assert!(same(&m.value, &v("packages: [jq, htop]\nnamios: { dock: { on: true } }\n")), "{:?}", m.value);
    }

    #[test]
    fn joining_keeps_what_either_has_and_prefers_the_repos() {
        let ours = v("packages: [htop]\nenv: { EDITOR: nano, PAGER: less }\n");
        let theirs = v("packages: [gimp]\nenv: { EDITOR: vim }\n");
        let m = merge(None, &ours, &theirs, true);
        assert!(same(&m.value, &v("packages: [htop, gimp]\nenv: { EDITOR: vim, PAGER: less }\n")), "{:?}", m.value);
        assert_eq!(m.clashes.len(), 1);
        assert_eq!(m.clashes[0].path, "env.EDITOR");
    }

    #[test]
    fn an_apps_own_settings_merge_too() {
        let base = v("packages:\n  - git: { ~/.gitconfig: { user: { name: J } } }\n");
        let ours = v("packages:\n  - git: { ~/.gitconfig: { user: { name: J, email: j@x } } }\n");
        let theirs = v("packages:\n  - git: { ~/.gitconfig: { user: { name: Ada } } }\n");
        let m = merge(Some(&base), &ours, &theirs, false);
        assert!(same(&m.value, &v("packages:\n  - git: { ~/.gitconfig: { user: { name: Ada, email: j@x } } }\n")), "{:?}", m.value);
    }

    #[test]
    fn rewriting_keeps_comments() {
        let text = "# My setup\npackages:\n  - jq # json\n  - vlc\n# The look\nnamios:\n  dock:\n    size: medium\n";
        let to = v("packages: [jq, gimp]\nnamios: { dock: { size: small } }\n");
        let out = rewrite(text, &to);
        assert_eq!(doc(&out).unwrap(), to);
        assert!(out.contains("# My setup") && out.contains("- jq # json") && out.contains("# The look"), "{out}");
    }

    #[test]
    fn blocks_for_other_computers_are_merged_too() {
        let file = |on: &str| format!("from nixpkgs import git\nfrom cask import {{\n\trectangle\n{}}}\n\nuser ada {{\n\tpackages {{\n\t\tgit\n\t}}\n\n\t// The Mac's.\n\ton macos {{\n\t\tpackages {{\n\t\t\trectangle // windows\n{on}\t\t}}\n\t}}\n\ton linux {{\n\t\thistory 5\n\t}}\n}}\n", if on.is_empty() { "" } else { "\tzed\n" });
        // The Mac added zed to its block, and this computer an alias.
        let (base, theirs) = (file(""), file("\t\t\tzed\n"));
        let ours = base.replace("\n\t// The Mac", "\taliases {\n\t\tl \"ls\"\n\t}\n\n\t// The Mac");
        let m = merge(Some(&v(&base)), &v(&ours), &v(&theirs), false);
        assert!(m.clashes.is_empty(), "{:?}", m.clashes);
        let out = rewrite(&ours, &m.value);
        assert_eq!(out, theirs.replace("\n\t// The Mac", "\taliases {\n\t\tl \"ls\"\n\t}\n\n\t// The Mac"));
        // Both gave one key another value: a clash, by its block.
        let m = merge(Some(&v(&base)), &v(&base.replace("history 5", "history 6")), &v(&base.replace("history 5", "history 7")), false);
        assert_eq!(m.clashes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["on linux.history"]);
        assert!(!summary(&base, &theirs).is_empty());
    }

    #[test]
    fn summaries_in_words() {
        assert_eq!(summary("packages: [jq]\n", "packages: [jq, gimp]\n"), "added gimp");
        assert_eq!(summary("packages: [jq, vlc]\n", "packages: [jq]\nnamios: { dock: { size: small } }\n"), "removed vlc, changed Dock");
    }

    #[test]
    fn device_codes() {
        assert_eq!(device_code("! First copy your one-time code: 1A2B-3C4D\n").as_deref(), Some("1A2B-3C4D"));
        assert_eq!(device_code("! One-time code (1A2B-3C4D) copied to clipboard\n").as_deref(), Some("1A2B-3C4D"));
        assert_eq!(device_code("! Failed to copy one-time code to clipboard"), None);
        assert_eq!(device_code("Press Enter to open github.com in your browser..."), None);
    }

    /// Both ways gh words it: the code is told before the sign-in ends.
    #[test]
    fn signing_in_tells_the_code() {
        use std::os::unix::fs::PermissionsExt;
        for words in ["! First copy your one-time code: 1A2B-3C4D", "! One-time code (1A2B-3C4D) copied to clipboard"] {
            let tmp = std::env::temp_dir().join(format!("nami-sign-in-{}-{}", std::process::id(), words.len()));
            std::fs::create_dir_all(&tmp).unwrap();
            let (gh, done) = (tmp.join("gh"), tmp.join("done"));
            std::fs::write(&gh, format!("#!/bin/sh\ncase $1 in\n  api) [ -e '{0}' ] && echo ada ;;\n  auth) echo '{words}' >&2; : > '{0}' ;;\nesac\n", done.display())).unwrap();
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
            let mut told = Vec::new();
            assert_eq!(sign_in(&gh, &mut |c| told.push(c.to_string())).unwrap(), "ada");
            assert_eq!(told, ["1A2B-3C4D"], "{words}");
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }

    fn git_bin() -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join("git")).find(|p| p.is_file())
    }

    struct World {
        tmp: PathBuf,
        repo: String,
        git: Git,
    }

    impl World {
        fn new(name: &str) -> Option<World> {
            let bin = git_bin()?;
            let tmp = std::env::temp_dir().join(format!("nami-setup-sync-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).unwrap();
            assert!(Command::new(&bin).arg("init").arg("-q").arg("--bare").arg("-b").arg("main").arg(tmp.join("setup.git")).status().unwrap().success());
            // One key for both: the person's, copied to each computer.
            std::fs::write(tmp.join("age.key"), age::x25519::Identity::generate().to_string().expose_secret()).unwrap();
            Some(World { repo: tmp.join("setup.git").display().to_string(), tmp, git: Git::new(crate::machine::Git::at(bin), None) })
        }
        fn home(&self, name: &str) -> Place {
            let home = self.tmp.join(name);
            std::fs::create_dir_all(&home).unwrap();
            Place { user_file: home.join("user.nami"), state: home.join(".local/state/nami/setup-sync"), home: home.clone(), system: home.join("etc-nami"), key: Some(self.tmp.join("age.key")) }
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.tmp);
        }
    }

    fn write(p: &Place, text: &str) {
        std::fs::write(&p.user_file, text).unwrap();
    }

    fn read(p: &Place) -> Value {
        doc(&std::fs::read_to_string(&p.user_file).unwrap()).unwrap()
    }

    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "nami sync is Linux's for now")]
    fn a_copy_of_the_system_configuration() {
        let Some(w) = World::new("system") else { return };
        let apply = |_: &Path| -> Result<()> { Ok(()) };
        let (laptop, desktop) = (w.home("laptop"), w.home("desktop"));
        write(&laptop, "packages: [jq]\nnamios:\n  displays: { DP-1: { scale: 1.25 } }\n");
        write(&desktop, "packages: [jq]\n");
        let etc = |rel: &str, text: &str| {
            let at = laptop.system.join(rel);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        };
        etc("system.nami", "system laptop {\n\ttimezone \"Europe/Copenhagen\"\n}\n");
        etc("packages/fan/package.nami", "package fan {\n}\n");
        etc("packages/fan/curve.conf", "1 2 3\n");
        etc("nami.lock", "{\"version\": 1, \"hash\": \"sha256-K7gNU3sdo1OL0wNhqoVWhr3g6s1xYv72ol9pe2Unols8\"}\n");
        etc("system.nami.before", "old\n");
        etc("keys/host", "x\n");
        on(&laptop, &w.git, &w.repo, ("laptop", "aaa", "namiOS"), true, &apply).unwrap();
        on(&desktop, &w.git, &w.repo, ("desktop", "bbb", "namiOS"), false, &apply).unwrap();
        let saved = |p: &Place| status(p, Some(&w.git)).computers.iter().map(|c| (c.name.clone(), c.saved)).collect::<Vec<_>>();
        assert_eq!(saved(&desktop), [("desktop".to_string(), false), ("laptop".to_string(), true)]);
        // Nothing of it reaches the other computer but by asking.
        assert!(!desktop.system.exists() && get_path(&read(&desktop), &["namios", "displays"]).is_none());
        let to = desktop.home.join("old-laptop");
        system_to(&desktop, &w.git, "laptop", &to).unwrap();
        let got = |rel: &str| std::fs::read_to_string(to.join(rel)).unwrap();
        assert!(got("system/system.nami").contains("Copenhagen") && got("system/packages/fan/curve.conf") == "1 2 3\n" && got("user.nami").contains("1.25"));
        assert!(got("system/nami.lock").contains("sha256-"), "a hash is no secret");
        assert!(!to.join("system/keys").exists() && !to.join("system/system.nami.before").exists());
        assert!(system_to(&desktop, &w.git, "laptop", &to).is_err(), "never over what's there");
        assert!(format!("{:#}", system_to(&desktop, &w.git, "desktop", &to.join("x")).unwrap_err()).contains("laptop's"));
        // A change is sent, a file gone is gone, and the same again sends nothing.
        assert!(!now(&laptop, &w.git, "namiOS", &apply).unwrap().sent);
        etc("system.nami", "system laptop {\n\ttimezone \"Asia/Tokyo\"\n}\n");
        std::fs::remove_dir_all(laptop.system.join("packages")).unwrap();
        assert!(now(&laptop, &w.git, "namiOS", &apply).unwrap().sent);
        let to = desktop.home.join("again");
        system_to(&desktop, &w.git, "laptop", &to).unwrap();
        assert!(std::fs::read_to_string(to.join("system/system.nami")).unwrap().contains("Tokyo") && !to.join("system/packages").exists());
        // A secret that isn't sealed stays here, and it's said; the copy from before stays.
        let token = format!("ghp_{}", "0123456789".repeat(4));
        etc("system.nami", &format!("system laptop {{\n\tenvironment {{\n\t\tNOTE \"{token}\"\n\t}}\n}}\n"));
        let d = now(&laptop, &w.git, "namiOS", &apply).unwrap();
        assert!(d.notes.iter().any(|n| n.contains("system.nami isn't copied")), "{:?}", d.notes);
        let to = desktop.home.join("third");
        system_to(&desktop, &w.git, "laptop", &to).unwrap();
        assert!(std::fs::read_to_string(to.join("system/system.nami")).unwrap().contains("Tokyo"));
    }

    /// Two homes and a bare repo: the first one's file goes there, the second joins, changes
    /// reach the other, a clash goes to the later one, and each change is logged and undoable.
    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "nami sync is Linux's for now")]
    fn two_computers_kept_the_same() {
        let Some(w) = World::new("two") else { return };
        let applied = std::cell::RefCell::new(Vec::<String>::new());
        let apply = |f: &Path| -> Result<()> {
            applied.borrow_mut().push(f.display().to_string());
            Ok(())
        };
        let laptop = w.home("laptop");
        let desktop = w.home("desktop");
        write(&laptop, "# Ada's setup\npackages:\n  - jq\n  - git:\n      ~/.gitconfig: { user: { name: Ada } }\n");
        write(&desktop, "packages: [htop]\nnamios:\n  dock: { size: large }\n  displays: { DP-1: { scale: 1.25 } }\n");

        let d = on(&laptop, &w.git, &w.repo, ("laptop", "aaa", "Ubuntu 24.04"), false, &apply).unwrap();
        assert!(d.sent && d.came_in.is_none());

        let d = on(&desktop, &w.git, &w.repo, ("desktop", "bbb", "namiOS"), false, &apply).unwrap();
        assert!(d.came_in.is_some() && d.sent);
        let joined = read(&desktop);
        assert_eq!(joined["packages"].as_sequence().unwrap().len(), 3);
        assert_eq!(joined["namios"]["displays"]["DP-1"]["scale"], Value::from(1.25));
        assert_eq!(applied.borrow().len(), 1);

        // The laptop hears of htop and the desktop's dock (namios: kept on Ubuntu too).
        let d = now(&laptop, &w.git, "Ubuntu 24.04", &apply).unwrap();
        let id = d.came_in.unwrap();
        let l = read(&laptop);
        assert!(l["packages"].as_sequence().unwrap().contains(&Value::from("htop")));
        assert_eq!(l["namios"]["dock"]["size"], Value::from("large"));
        assert!(l["namios"].get("displays").is_none(), "the desktop's displays stay the desktop's");
        let lt = std::fs::read_to_string(&laptop.user_file).unwrap();
        assert!(lt.contains("# Ada's setup"), "its comments stay: {lt}");
        let e = entries(&laptop).into_iter().find(|e| e.id == id).unwrap();
        assert_eq!(e.from, vec!["desktop".to_string()]);
        assert!(e.summary.contains("added htop"), "{}", e.summary);

        let d = now(&laptop, &w.git, "Ubuntu 24.04", &apply).unwrap();
        assert!(d.came_in.is_none() && !d.sent);

        let text = std::fs::read_to_string(&laptop.user_file).unwrap();
        write(&laptop, &crate::config_edit::apply(&text, &Op::Add { path: vec!["packages".into()], value: "gimp".into() }).unwrap());
        assert!(now(&laptop, &w.git, "Ubuntu 24.04", &apply).unwrap().sent);
        let d = now(&desktop, &w.git, "namiOS", &apply).unwrap();
        let e = entries(&desktop).into_iter().find(|e| Some(e.id) == d.came_in).unwrap();
        assert_eq!(e.from, vec!["laptop".to_string()]);
        assert_eq!(e.summary, "added gimp");

        undo(&desktop, e.id).unwrap();
        assert!(!read(&desktop)["packages"].as_sequence().unwrap().contains(&Value::from("gimp")));
        now(&desktop, &w.git, "namiOS", &apply).unwrap();
        now(&laptop, &w.git, "Ubuntu 24.04", &apply).unwrap();
        assert!(!read(&laptop)["packages"].as_sequence().unwrap().contains(&Value::from("gimp")));

        // Both change the dock's size: the later one wins, the other's value is in the log.
        let set = |p: &Place, size: &str| {
            let text = std::fs::read_to_string(&p.user_file).unwrap();
            write(p, &crate::config_edit::apply(&text, &Op::Set { path: vec!["namios".into(), "dock".into(), "size".into()], value: size.into() }).unwrap());
        };
        set(&desktop, "small");
        now(&desktop, &w.git, "namiOS", &apply).unwrap();
        // The laptop's edit must be later than the desktop's commit.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        set(&laptop, "medium");
        let d = now(&laptop, &w.git, "Ubuntu 24.04", &apply).unwrap();
        assert_eq!(d.clashes.len(), 1);
        assert!(!d.clashes[0].took_theirs);
        assert_eq!(d.clashes[0].theirs.as_deref(), Some("small"));
        assert_eq!(read(&laptop)["namios"]["dock"]["size"], Value::from("medium"));
        now(&desktop, &w.git, "namiOS", &apply).unwrap();
        assert_eq!(read(&desktop)["namios"]["dock"]["size"], Value::from("medium"));

        // In step: syncing again sends nothing; each one's displays differ, and that's no reason.
        for (p, sys) in [(&laptop, "Ubuntu 24.04"), (&desktop, "namiOS"), (&laptop, "Ubuntu 24.04")] {
            let d = now(p, &w.git, sys, &apply).unwrap();
            assert!(!d.sent && d.came_in.is_none());
        }
        assert_eq!(read(&desktop)["namios"]["displays"]["DP-1"]["scale"], Value::from(1.25));

        let st = status(&desktop, Some(&w.git));
        assert_eq!(st.computers.iter().map(|c| (c.name.as_str(), c.this)).collect::<Vec<_>>(), vec![("desktop", true), ("laptop", false)]);
        assert_eq!(st.computers[1].system, "Ubuntu 24.04");

        off(&laptop).unwrap();
        assert!(settings(&laptop).is_none() && laptop.user_file.exists());
        assert!(now(&laptop, &w.git, "Ubuntu 24.04", &apply).is_err());
    }

    /// A secret that isn't sealed never leaves the computer.
    #[test]
    fn unsealed_secrets_stay_here() {
        let Some(w) = World::new("secret") else { return };
        let p = w.home("one");
        write(&p, "env:\n  TOKEN: !secret hunter2\n");
        let err = on(&p, &w.git, &w.repo, ("one", "111", "Linux"), false, &|_| Ok(())).unwrap_err();
        assert!(format!("{err:#}").contains("isn't sealed"), "{err:#}");
    }


    fn put(p: &Place, rel: &str, text: &str) {
        let at = p.user_file.parent().unwrap().join("home").join(rel);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn get(p: &Place, rel: &str) -> Option<String> {
        std::fs::read_to_string(p.user_file.parent().unwrap().join("home").join(rel)).ok()
    }

    /// Everything the bare repo has ever had, in every commit: what a leak would be in.
    fn everything_sent(w: &World) -> String {
        let bin = git_bin().unwrap();
        let out = Command::new(&bin).arg("-C").arg(&w.repo).args(["log", "--all", "-p", "--format=%H"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// home/ goes with the file: each computer's change reaches the other, both changing one
    /// file merge setting by setting (the newer wins a setting both changed, the other kept
    /// beside), a file nami can't merge goes to the newer whole, and secrets are never sent.
    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "nami sync is Linux's for now")]
    fn settings_files_go_with_it() {
        let Some(w) = World::new("home") else { return };
        let applied = std::cell::RefCell::new(0);
        let apply = |_: &Path| -> Result<()> {
            *applied.borrow_mut() += 1;
            Ok(())
        };
        let laptop = w.home("laptop");
        let desktop = w.home("desktop");
        write(&laptop, "packages: [jq]\n");
        put(&laptop, ".config/zed/settings.json", "{\n  \"vim_mode\": true,\n  \"theme\": \"One Dark\"\n}\n");
        put(&laptop, ".config/gh/hosts.yml", "github.com:\n    oauth_token: gh\x6f_16C7e42F292c6912E7710c838347Ae178B4a\n    user: ada\n");
        put(&laptop, ".vimrc", "set number\n");
        let d = on(&laptop, &w.git, &w.repo, ("laptop", "aaa", "Linux"), false, &apply).unwrap();
        assert!(d.sent && d.home_out.len() == 3, "{d:?}");
        assert!(d.notes.iter().any(|n| n.contains("~/.config/gh/hosts.yml: a secret is sealed")), "{:?}", d.notes);
        // The token never left: not in any commit, in any form git keeps.
        let sent = everything_sent(&w);
        assert!(sent.contains("oauth_token: nami-sealed:") && !sent.contains("gho_16C7e42F") && sent.contains("user: ada"), "{sent}");

        // The desktop joins: the files come in, opened, and it's applied to link them.
        on(&desktop, &w.git, &w.repo, ("desktop", "bbb", "Linux"), false, &apply).unwrap();
        assert_eq!(get(&desktop, ".config/gh/hosts.yml").unwrap(), "github.com:\n    oauth_token: gh\x6f_16C7e42F292c6912E7710c838347Ae178B4a\n    user: ada\n");
        assert_eq!(get(&desktop, ".vimrc").as_deref(), Some("set number\n"));
        assert!(*applied.borrow() >= 1);

        // One side's change is taken; nothing sent back for it.
        put(&desktop, ".vimrc", "set number\nset relativenumber\n");
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(d.home_out, [".vimrc"]);
        let d = now(&laptop, &w.git, "Linux", &apply).unwrap();
        assert_eq!((d.home_in.as_slice(), d.home_out.is_empty()), ([".vimrc".to_string()].as_slice(), true));
        assert_eq!(get(&laptop, ".vimrc").as_deref(), Some("set number\nset relativenumber\n"));

        // Both change settings.json, different settings: merged, on both.
        put(&laptop, ".config/zed/settings.json", "{\n  \"vim_mode\": false,\n  \"theme\": \"One Dark\"\n}\n");
        put(&desktop, ".config/zed/settings.json", "{\n  \"vim_mode\": true,\n  \"theme\": \"Ayu\"\n}\n");
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert!(d.clashes.is_empty(), "{:?}", d.clashes);
        // (Merged settings come out in the order nami reads JSON in: by name.)
        let merged = "{\n  \"theme\": \"Ayu\",\n  \"vim_mode\": false\n}\n";
        assert_eq!(get(&desktop, ".config/zed/settings.json").as_deref(), Some(merged));
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(get(&laptop, ".config/zed/settings.json").as_deref(), Some(merged));

        // Both change the same setting: the newer wins, the other is kept beside, and said.
        put(&laptop, ".config/zed/settings.json", "{\n  \"vim_mode\": false,\n  \"theme\": \"Light\"\n}\n");
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        put(&desktop, ".config/zed/settings.json", "{\n  \"vim_mode\": false,\n  \"theme\": \"Dark\"\n}\n");
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(d.clashes.len(), 1, "{:?}", d.clashes);
        assert_eq!(d.clashes[0].path, "~/.config/zed/settings.json: theme");
        assert!(!d.clashes[0].took_theirs);
        assert_eq!(get(&desktop, ".config/zed/settings.json").as_deref(), Some("{\n  \"theme\": \"Dark\",\n  \"vim_mode\": false\n}\n"));
        let beside = std::fs::read_to_string(w.tmp.join("desktop/.config/zed/settings.json.nami-backup")).unwrap();
        assert!(beside.contains("Light"), "{beside}");

        // A file nami can't merge, changed on both: the newer whole, the other beside.
        put(&laptop, ".vimrc", "set number\n\" laptop\n");
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        put(&desktop, ".vimrc", "set number\n\" desktop\n");
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(d.clashes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["~/.vimrc"]);
        assert_eq!(get(&desktop, ".vimrc").as_deref(), Some("set number\n\" desktop\n"));
        assert_eq!(std::fs::read_to_string(w.tmp.join("desktop/.vimrc.nami-backup")).unwrap(), "set number\n\" laptop\n");

        // A new token on one: sealed again, never sent plainly; a file taken out goes on both
        // (once the laptop has the desktop's version: a change wins over taking it out).
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(get(&laptop, ".vimrc").as_deref(), Some("set number\n\" desktop\n"));
        put(&laptop, ".npmrc", "//registry.npmjs.org/:_authToken=npm_abcdefghijklmnopqrstuvwxyz0123456789AB\n");
        std::fs::remove_file(laptop.user_file.parent().unwrap().join("home/.vimrc")).unwrap();
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert!(get(&desktop, ".vimrc").is_none());
        assert_eq!(get(&desktop, ".npmrc").as_deref(), Some("//registry.npmjs.org/:_authToken=npm_abcdefghijklmnopqrstuvwxyz0123456789AB\n"));
        let sent = everything_sent(&w);
        assert!(!sent.contains("npm_abcdefghij") && !sent.contains("gho_16C7e42F"), "{sent}");
        // In step: nothing more to send.
        for p in [&laptop, &desktop] {
            let d = now(p, &w.git, "Linux", &apply).unwrap();
            assert!(!d.sent && d.home_in.is_empty(), "{d:?}");
        }
    }

    /// Undoing a sync brings home/'s files back as they were before it, on both computers: a
    /// changed file's old text, a file it brought taken out again. One changed again since
    /// is merged, the change since winning.
    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "nami sync is Linux's for now")]
    fn undo_brings_home_files_back() {
        let Some(w) = World::new("undo-home") else { return };
        let apply = |_: &Path| -> Result<()> { Ok(()) };
        let laptop = w.home("laptop");
        let desktop = w.home("desktop");
        write(&laptop, "packages: [jq]\n");
        put(&laptop, ".vimrc", "set number\n");
        put(&laptop, ".config/zed/settings.json", "{\n  \"theme\": \"One Dark\",\n  \"vim_mode\": true\n}\n");
        on(&laptop, &w.git, &w.repo, ("laptop", "aaa", "Linux"), false, &apply).unwrap();
        on(&desktop, &w.git, &w.repo, ("desktop", "bbb", "Linux"), false, &apply).unwrap();

        // The laptop changes .vimrc and settings.json, adds niri's config and gimp.
        put(&laptop, ".vimrc", "set number\nset mouse=a\n");
        put(&laptop, ".config/zed/settings.json", "{\n  \"theme\": \"Ayu\",\n  \"vim_mode\": true\n}\n");
        put(&laptop, ".config/niri/config.kdl", "layout {\n    gaps 16\n}\n");
        write(&laptop, "packages: [jq, gimp]\n");
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        let e = entries(&desktop).into_iter().find(|e| Some(e.id) == d.came_in).unwrap();
        assert_eq!(e.summary, "added gimp; added ~/.config/niri/config.kdl; changed ~/.config/zed/settings.json and ~/.vimrc");
        assert_eq!(e.home, [".config/niri/config.kdl", ".config/zed/settings.json", ".vimrc"]);
        // What it kept to undo it is private.
        let kept = desktop.state.join("undo").join(e.id.to_string());
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&kept).unwrap().permissions()) & 0o777, 0o700);

        // Changed again since on the desktop: vim_mode, a setting the sync didn't touch.
        put(&desktop, ".config/zed/settings.json", "{\n  \"theme\": \"Ayu\",\n  \"vim_mode\": false\n}\n");
        let u = undo(&desktop, e.id).unwrap();
        assert!(u.notes.is_empty(), "{:?}", u.notes);
        assert_eq!(get(&desktop, ".vimrc").as_deref(), Some("set number\n"));
        assert!(get(&desktop, ".config/niri/config.kdl").is_none());
        assert!(!desktop.user_file.parent().unwrap().join("home/.config/niri").exists(), "its empty folder goes too");
        assert_eq!(get(&desktop, ".config/zed/settings.json").as_deref(), Some("{\n  \"theme\": \"One Dark\",\n  \"vim_mode\": false\n}\n"));
        assert!(!read(&desktop)["packages"].as_sequence().unwrap().contains(&Value::from("gimp")));
        assert!(undo(&desktop, e.id).is_err(), "undone once");

        // The undoing is synced: the laptop's files go back too.
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert!(d.sent, "{d:?}");
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(get(&laptop, ".vimrc").as_deref(), Some("set number\n"));
        assert!(get(&laptop, ".config/niri/config.kdl").is_none());
        assert_eq!(get(&laptop, ".config/zed/settings.json").as_deref(), Some("{\n  \"theme\": \"One Dark\",\n  \"vim_mode\": false\n}\n"));

        // A file nami can't merge, changed again since: it stays, and that's said.
        put(&laptop, ".vimrc", "set number\nset hlsearch\n");
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        put(&desktop, ".vimrc", "set number\nset hlsearch\nset ruler\n");
        let u = undo(&desktop, d.came_in.unwrap()).unwrap();
        assert_eq!(u.notes, ["~/.vimrc changed again since, so it stays"]);
        assert_eq!(get(&desktop, ".vimrc").as_deref(), Some("set number\nset hlsearch\nset ruler\n"));
    }

    /// Both computers change niri's config.kdl, different settings: merged, on both, comments
    /// kept; the same setting: the newer wins, the other kept beside.
    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "nami sync is Linux's for now")]
    fn kdl_files_merge_setting_by_setting() {
        let Some(w) = World::new("kdl") else { return };
        let apply = |_: &Path| -> Result<()> { Ok(()) };
        let laptop = w.home("laptop");
        let desktop = w.home("desktop");
        write(&laptop, "packages: []\n");
        let base = "// Ada's niri\nlayout {\n    gaps 16\n}\nbinds {\n    Mod+T { spawn \"alacritty\"; }\n}\n";
        put(&laptop, ".config/niri/config.kdl", base);
        on(&laptop, &w.git, &w.repo, ("laptop", "aaa", "Linux"), false, &apply).unwrap();
        on(&desktop, &w.git, &w.repo, ("desktop", "bbb", "Linux"), false, &apply).unwrap();
        put(&laptop, ".config/niri/config.kdl", &base.replace("gaps 16", "gaps 24"));
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        put(&desktop, ".config/niri/config.kdl", &base.replace("    Mod+T", "    Mod+Q { close-window; }\n    Mod+T"));
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert!(d.clashes.is_empty(), "{:?}", d.clashes);
        let merged = "// Ada's niri\nlayout {\n    gaps 24\n}\nbinds {\n    Mod+Q { close-window; }\n    Mod+T { spawn \"alacritty\"; }\n}\n";
        assert_eq!(get(&desktop, ".config/niri/config.kdl").as_deref(), Some(merged));
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(get(&laptop, ".config/niri/config.kdl").as_deref(), Some(merged));

        put(&laptop, ".config/niri/config.kdl", &merged.replace("gaps 24", "gaps 8"));
        now(&laptop, &w.git, "Linux", &apply).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        put(&desktop, ".config/niri/config.kdl", &merged.replace("gaps 24", "gaps 32"));
        let d = now(&desktop, &w.git, "Linux", &apply).unwrap();
        assert_eq!(d.clashes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["~/.config/niri/config.kdl: layout.gaps"]);
        assert_eq!(get(&desktop, ".config/niri/config.kdl").as_deref(), Some(merged.replace("gaps 24", "gaps 32").as_str()));
        assert!(std::fs::read_to_string(w.tmp.join("desktop/.config/niri/config.kdl.nami-backup")).unwrap().contains("gaps 8"));
    }

    /// A computer without the key: what it can't open never replaces its own file.
    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "nami sync is Linux's for now")]
    fn a_secret_it_cant_open_stays_sealed_there() {
        let Some(w) = World::new("nokey") else { return };
        let a = w.home("a");
        let mut b = w.home("b");
        std::fs::write(w.tmp.join("other.key"), age::x25519::Identity::generate().to_string().expose_secret()).unwrap();
        b.key = Some(w.tmp.join("other.key"));
        write(&a, "packages: [jq]\n");
        put(&a, ".config/gh/hosts.yml", "github.com:\n    oauth_token: gh\x6f_16C7e42F292c6912E7710c838347Ae178B4a\n");
        on(&a, &w.git, &w.repo, ("a", "aa", "Linux"), false, &|_| Ok(())).unwrap();
        let d = on(&b, &w.git, &w.repo, ("b", "bb", "Linux"), false, &|_| Ok(())).unwrap();
        assert!(get(&b, ".config/gh/hosts.yml").is_none());
        assert!(d.notes.iter().any(|n| n.contains("can't open its secret")), "{:?}", d.notes);
        // Nor does it send anything in its place.
        assert!(!d.home_out.contains(&".config/gh/hosts.yml".to_string()));
    }

    /// Apps added on each between syncs: both kept, on both.
    #[test]
    fn changes_on_both_are_merged_not_lost() {
        let Some(w) = World::new("race") else { return };
        let a = w.home("a");
        let b = w.home("b");
        write(&a, "packages: [jq]\n");
        on(&a, &w.git, &w.repo, ("a", "aa", "Linux"), false, &|_| Ok(())).unwrap();
        on(&b, &w.git, &w.repo, ("b", "bb", "Linux"), false, &|_| Ok(())).unwrap();
        write(&a, "packages: [jq, gimp]\n");
        write(&b, "packages: [jq, vlc]\n");
        now(&a, &w.git, "Linux", &|_| Ok(())).unwrap();
        now(&b, &w.git, "Linux", &|_| Ok(())).unwrap();
        now(&a, &w.git, "Linux", &|_| Ok(())).unwrap();
        for p in [&a, &b] {
            let mut apps: Vec<String> = read(p)["packages"].as_sequence().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
            apps.sort();
            assert_eq!(apps, ["gimp", "jq", "vlc"]);
        }
    }
}
