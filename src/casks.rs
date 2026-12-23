//! Mac apps from Homebrew's casks: `- cask:rectangle` in a nami file's packages. Homebrew itself
//! isn't used: nami reads the casks' JSON (formulae.brew.sh/api), downloads the app from its
//! developer, checks it, and keeps it on the Mac's own volume with a store path that links to it.
//!
//! A cask's apps go in Applications (nami Apps), a suite (a folder of apps) too; its programs
//! (`binary`) are linked into the profile's bin, so they're in PATH, and a `command_wrapper` is
//! a script there that runs its program; its fonts are copied into
//! ~/Library/Fonts (/Library/Fonts for everyone's); an installer package (`pkg`) runs as root
//! only after a question that shows what runs (pkg.rs). Removing the cask removes each of them.
//! One that needs another installer, steps run as it's installed, other casks or formulae is
//! refused, saying why (`plan`). A cask without a sha256 (`no_check`) is installed only if
//! Gatekeeper accepts its apps as notarized by Apple. `cask:owner/tap/token` is a cask from
//! someone's tap (tap.rs); one nami can't read as data is installed by running its file, as
//! Homebrew does, once someone said yes to that file (ruby.rs). On Linux, cask entries are left
//! out so one user.nami.yaml does for both.

pub mod brewfile;
pub mod on_linux;
pub mod pkg;
pub mod ruby;
pub mod steps;
pub mod tap;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::profile::Entry;

pub const PREFIX: &str = "cask:";
pub const SOURCE: &str = "cask";
pub const FROM: &str = "from Homebrew's casks";
const API: &str = "https://formulae.brew.sh/api";
const LIST_FOR: Duration = Duration::from_secs(24 * 3600);
const MAX_DOWNLOAD: u64 = 16 << 30;
const MAX_JSON: u64 = 256 << 20;
/// The `com.apple.quarantine` flags for a cask's app in nami Apps. 0x0081 is what browsers set;
/// 0x0100 is what Finder adds when moving an app into Applications. Without it macOS runs the
/// app from a read-only copy (App Translocation), where it can't update itself.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const QUARANTINE_FLAGS: &str = "0181";

pub fn is_cask(p: &str) -> bool {
    p.starts_with(PREFIX)
}

pub fn token(p: &str) -> Option<&str> {
    p.strip_prefix(PREFIX)
}

pub fn valid_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 128 && t.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-+.@_".contains(c))
}

/// `rectangle@0.80` is rectangle at 0.80, unless that's a token itself.
pub fn split_version<'a>(t: &'a str, is_token: impl Fn(&str) -> bool) -> (&'a str, Option<&'a str>) {
    if is_token(t) {
        return (t, None);
    }
    match t.rsplit_once('@') {
        Some((a, v)) if !a.is_empty() && v.starts_with(|c: char| c.is_ascii_digit()) => (a, Some(v)),
        _ => (t, None),
    }
}

pub fn newest_only(token: &str) -> String {
    format!("Homebrew's casks have only the newest version of an app: write cask:{token} (or `nami install cask:{token}`)")
}

/// How `nami check` ends what it says of a `cask:` entry Homebrew hasn't got.
pub const NOT_A_CASK: &str = " isn't one of Homebrew's casks";

pub fn check_entry(p: &str) -> Option<(crate::config::Severity, String, Option<String>)> {
    use crate::config::Severity;
    let t = token(p)?;
    // Someone's tap: read from it as it's installed.
    if tap::parse(t).is_some() {
        return None;
    }
    let (tok, version) = split_version(t, |x| find(x).is_some());
    if version.is_some() && tap::is_tap(tok) {
        return Some((Severity::Error, format!("{p}: a tap's cask is the version its tap has: write {PREFIX}{tok}"), None));
    }
    if t.contains('/') {
        return Some((Severity::Error, format!("{p}: a cask from a tap is written cask:owner/tap/token"), None));
    }
    if !valid_token(tok) {
        return Some((Severity::Error, format!("{p}: a cask is named by its token, as cask:rectangle"), Some("`nami search --source homebrew <word>` finds them".into())));
    }
    if find(tok).is_some_and(|s| s.mac_only) {
        return Some((Severity::Note, format!("{p}: a Mac app from Homebrew's casks, left out on Linux"), None));
    }
    if version.is_some() {
        return Some((Severity::Error, format!("{p}: {}", newest_only(tok)), None));
    }
    match (known(tok), find(tok)) {
        (Some(false), _) => Some((Severity::Error, format!("{p}{NOT_A_CASK}"), Some(format!("`nami search {tok}` looks for it")))),
        (_, Some(s)) => s.refusal.as_ref().map(|r| (Severity::Warning, format!("{p}: it'll be left out: {r}"), None)),
        _ => None,
    }
}

/// What `nami check` says, on a Mac, of a plain name nixpkgs has no ready-built Mac build of
/// but Homebrew has a cask for.
pub fn check_name(index: &crate::index::Index, p: &str, name: &str, version: Option<&str>) -> Option<(crate::config::Severity, String, Option<String>)> {
    use crate::config::Severity;
    if !crate::index::MAC || !valid_token(name) {
        return None;
    }
    let pkg = index.get(name).ok();
    if pkg.is_some_and(ready_built) {
        return None;
    }
    let s = find(name)?;
    if version.is_some() && index.get(p).is_err() {
        return Some((Severity::Error, format!("{p}: nixpkgs has no ready-built Mac build of it, and {}", newest_only(name)), None));
    }
    let why = if pkg.is_some() { "nixpkgs has no ready-built Mac build of it" } else { "nixpkgs has no package of that name for a Mac" };
    Some(match &s.refusal {
        Some(r) => (Severity::Warning, format!("{p}: it'll be left out: {why}, and of Homebrew's cask, {r}"), None),
        None => (Severity::Note, format!("{p}: {} {FROM} ({why})", s.name), None),
    })
}

/// A profile entry's name: `cask:rectangle-2.0.5`, whether the file says `rectangle` or
/// `cask:rectangle`. It's what tells a cask's entry from a catalog's.
pub fn entry_name(token: &str, version: &str) -> String {
    format!("{PREFIX}{token}-{version}")
}

pub fn is_cask_entry(e: &Entry) -> bool {
    e.name.starts_with(PREFIX)
}

pub fn entry_token(e: &Entry) -> Option<&str> {
    is_cask_entry(e).then(|| e.attr.strip_prefix(PREFIX).unwrap_or(&e.attr))
}

pub fn entry_version(e: &Entry) -> String {
    let token = entry_token(e).unwrap_or_default();
    e.name.strip_prefix(&format!("{PREFIX}{token}-")).map(String::from).unwrap_or_else(|| crate::query::version_of(&e.name))
}

pub fn store_name(token: &str, version: &str) -> String {
    let name: String = format!("cask-{token}-{version}").chars().map(|c| if c.is_ascii_alphanumeric() || "+-._?=".contains(c) { c } else { '_' }).collect();
    name.chars().take(200).collect()
}

// ---------- This Mac: its processor and macOS, as Homebrew names them ----------

const CODENAMES: &[((u32, u32), &str)] = &[
    ((10, 14), "mojave"),
    ((10, 15), "catalina"),
    ((11, 0), "big_sur"),
    ((12, 0), "monterey"),
    ((13, 0), "ventura"),
    ((14, 0), "sonoma"),
    ((15, 0), "sequoia"),
    ((26, 0), "tahoe"),
    ((27, 0), "golden_gate"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub arm: bool,
    /// (0, 0) when it isn't known.
    pub macos: (u32, u32),
    /// Linux: Homebrew's formulae, and the casks that have a version for it.
    pub linux: bool,
}

impl Platform {
    pub fn here() -> Platform {
        static HERE: OnceLock<Platform> = OnceLock::new();
        *HERE.get_or_init(|| Platform { arm: cfg!(target_arch = "aarch64"), macos: macos_version().unwrap_or((0, 0)), linux: !crate::index::MAC })
    }

    /// From macOS 11 on, named by the first number alone.
    fn codename(&self) -> Option<&'static str> {
        let key = if self.macos.0 >= 11 { (self.macos.0, 0) } else { self.macos };
        CODENAMES.iter().find(|(v, _)| *v == key).map(|(_, n)| *n)
    }

    pub fn tag(&self) -> Option<String> {
        if self.linux {
            return Some(if self.arm { "arm64_linux" } else { "x86_64_linux" }.into());
        }
        let c = self.codename()?;
        Some(if self.arm { format!("arm64_{c}") } else { c.to_string() })
    }

    /// This Mac's tag, then its processor's for each older macOS, newest first: a bottle made for
    /// an older macOS runs on a newer one.
    pub fn tags_down(&self) -> Vec<String> {
        if self.linux {
            return self.tag().into_iter().collect();
        }
        let mut out: Vec<String> = CODENAMES.iter().rev().filter(|(v, _)| self.macos != (0, 0) && cmp_macos(*v, self.macos) != std::cmp::Ordering::Greater).map(|(_, c)| if self.arm { format!("arm64_{c}") } else { c.to_string() }).collect();
        out.dedup();
        out
    }
}

pub fn macos_version() -> Option<(u32, u32)> {
    if !crate::index::MAC {
        return None;
    }
    let out = Command::new("/usr/bin/sw_vers").arg("-productVersion").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    parse_macos(String::from_utf8_lossy(&out.stdout).trim())
}

pub fn parse_macos(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().trim_start_matches(':');
    if let Some((v, _)) = CODENAMES.iter().find(|(_, n)| *n == s) {
        return Some(*v);
    }
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().map(|m| m.parse().unwrap_or(0)).unwrap_or(0);
    Some((major, minor))
}

/// From 11 on, macOS versions compare by the first number alone.
pub fn cmp_macos(a: (u32, u32), b: (u32, u32)) -> std::cmp::Ordering {
    if a.0 >= 11 || b.0 >= 11 {
        a.0.cmp(&b.0)
    } else {
        a.cmp(&b)
    }
}

fn shown_macos(v: (u32, u32)) -> String {
    if v.0 >= 11 && v.1 == 0 {
        v.0.to_string()
    } else {
        format!("{}.{}", v.0, v.1)
    }
}

// ---------- A cask, read ----------

/// The fields nami uses of a cask's JSON, for one Mac. Nothing in it is run: it's read as data.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Cask {
    pub token: String,
    #[serde(default)]
    pub name: Vec<String>,
    #[serde(default)]
    pub desc: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub url_specs: Option<Value>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<Value>,
    #[serde(default)]
    pub depends_on: Option<Value>,
    #[serde(default)]
    pub container: Option<Value>,
    #[serde(default)]
    pub auto_updates: Option<bool>,
    #[serde(default)]
    pub deprecated: Option<bool>,
    #[serde(default)]
    pub deprecation_reason: Option<String>,
    #[serde(default)]
    pub disabled: Option<bool>,
    #[serde(default)]
    pub disable_reason: Option<String>,
    /// The computers it has a version for, by their tags (`arm64_tahoe`, `x86_64_linux`).
    #[serde(default)]
    pub supported_platforms: Option<Vec<String>>,
    /// Made by running a tap's cask file (ruby.rs), not read from Homebrew's JSON: its
    /// preflight and postflight run too, as the file was said yes to.
    #[serde(skip)]
    pub runs_code: bool,
}

impl Cask {
    /// The cask's variation for this Mac (`arm64_sequoia`) applied over the rest, as Homebrew does.
    pub fn read(v: &Value, here: &Platform) -> Result<Cask> {
        let mut v = v.clone();
        if let (Some(tag), Some(Value::Object(vars))) = (here.tag(), v.get("variations").cloned())
            && let (Some(Value::Object(over)), Some(top)) = (vars.get(&tag), v.as_object_mut()) {
                for (k, x) in over {
                    top.insert(k.clone(), x.clone());
                }
            }
        let cask: Cask = serde_json::from_value(v).context("a cask Homebrew's JSON has in a shape nami doesn't know")?;
        ensure!(valid_token(&cask.token), "{:?} isn't a cask's name", cask.token);
        Ok(cask)
    }

    pub fn shown(&self) -> String {
        self.name.first().cloned().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| self.token.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppPart {
    pub source: String,
    pub target: String,
}

/// A program inside the cask's app, linked into the profile's bin: a wrapper script when the
/// cask has a `command_wrapper`, else a symlink.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub name: String,
    pub app: String,
    pub rest: String,
    pub wrapper: Option<Wrap>,
}

/// A program from the download, outside any app, in the profile's bin as `name`: a symlink, or
/// a wrapper script when the cask has a `command_wrapper`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub name: String,
    /// Where it is in the download; for a wrapper of macOS's own program (`/usr/bin/open`) or
    /// one found in PATH (`java`), that program.
    pub source: String,
    pub wrapper: Option<Wrap>,
    /// The wrapper runs macOS's program or one in PATH, not one from the download.
    pub system: bool,
}

/// What a `command_wrapper` script sets and passes: Homebrew's `env:` and `args:`. Its
/// arguments come before the person's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wrap {
    pub args: Vec<Word>,
    pub env: Vec<(String, Word)>,
}

/// A word of a wrapper's script: as it's written, or a file in the cask's download after what
/// comes before it (`-Djava.library.path=`, then `DynamoDBLocal_lib`).
#[derive(Debug, Clone, PartialEq)]
pub enum Word {
    Lit(String),
    File { before: String, path: String },
}

impl Word {
    fn shown(&self) -> String {
        match self {
            Word::Lit(s) => s.clone(),
            Word::File { before, path } => format!("{before}{path}"),
        }
    }
}

impl Wrap {
    /// ` with --cli` and ` (AGY_CLI_DISABLE_AUTO_UPDATE=true)`, or nothing.
    fn shown(&self) -> String {
        let mut s = String::new();
        if !self.args.is_empty() {
            s += &format!(" with {}", self.args.iter().map(Word::shown).collect::<Vec<_>>().join(" "));
        }
        if !self.env.is_empty() {
            s += &format!(" ({})", self.env.iter().map(|(k, v)| format!("{k}={}", v.shown())).collect::<Vec<_>>().join(" "));
        }
        s
    }
}

/// A wrapper's script: it sets the variables, then runs `program` with the arguments and the
/// person's own. Every word is quoted, so the shell reads nothing in it.
fn wrapper_script(program: &str, w: &Wrap, files: &Path) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let word = |w: &Word| match w {
        Word::Lit(s) => q(s),
        Word::File { before, path } => q(&format!("{before}{}", files.join(path).display())),
    };
    let mut s = String::from("#!/bin/sh\n");
    for (k, v) in &w.env {
        s += &format!("export {k}={}\n", word(v));
    }
    s += &format!("exec {}", q(program));
    for a in &w.args {
        s += " ";
        s += &word(a);
    }
    s += " \"$@\"\n";
    s
}

fn write_script(at: &Path, text: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(at, text)?;
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub token: String,
    pub name: String,
    pub version: String,
    pub url: String,
    /// None: `no_check`.
    pub sha256: Option<String>,
    /// Headers from url_specs (a browser's User-Agent, a Referer).
    pub headers: Vec<(String, String)>,
    pub nested: Option<String>,
    pub apps: Vec<AppPart>,
    pub links: Vec<Link>,
    /// Folders of apps, put in Applications whole.
    pub suites: Vec<AppPart>,
    pub programs: Vec<Program>,
    /// Font files in the download.
    pub fonts: Vec<String>,
    /// Installer packages in the download (pkg.rs).
    pub pkgs: Vec<String>,
    pub auto_updates: bool,
    pub notes: Vec<String>,
    /// A cask that runs code as it's installed (`runs_code`): its `preflight`,
    /// `preflight_steps`, `postflight` and `postflight_steps` that run in nami's sandbox (ruby.rs),
    /// as it has them.
    pub flights: Vec<String>,
    /// Those steps (of each `*_steps`), for a cask without a file to run them from (Homebrew's).
    pub steps: Vec<(String, Vec<Value>)>,
    /// The steps nami does itself (steps.rs): before it's installed (false), or after (true).
    pub own: Vec<(bool, steps::Own)>,
    /// What only a cask on Linux has: its AppImages, menu entries and the rest.
    pub linux: on_linux::Parts,
    /// Planned for Linux.
    pub on_linux: bool,
}

/// In a cask's kept folder, beside its apps: the rest of its download, where its programs,
/// fonts and installer packages are. No app or suite has this name.
pub const FILES: &str = "nami-files";

impl Plan {
    /// Whatever it puts in place besides apps comes from the rest of its download.
    pub fn keeps_files(&self) -> bool {
        !self.programs.is_empty() || !self.fonts.is_empty() || !self.pkgs.is_empty()
    }

    /// Where each part is in the download.
    fn sources(&self) -> impl Iterator<Item = &str> {
        self.apps.iter().chain(&self.suites).chain(self.linux.images.iter().map(|i| &i.file)).map(|a| a.source.as_str()).chain(self.programs.iter().filter(|p| !p.system).map(|p| p.source.as_str())).chain(self.fonts.iter().map(String::as_str)).chain(self.pkgs.iter().map(String::as_str))
    }
}

/// What a cask puts in place, each part said plainly: the question before an install, and `nami
/// info`, say these.
pub fn effects(plan: &Plan, system: bool) -> Vec<String> {
    if plan.on_linux {
        return on_linux::effects(plan, system);
    }
    let (path, fonts) = if system { ("everyone's PATH", "/Library/Fonts") } else { ("your PATH", "~/Library/Fonts") };
    let mut out = Vec::new();
    for a in &plan.apps {
        out.push(format!("puts {} in Applications (nami Apps)", a.target));
    }
    for s in &plan.suites {
        out.push(format!("puts the folder {}, with its apps, in Applications (nami Apps)", s.target));
    }
    for l in &plan.links {
        match &l.wrapper {
            Some(w) => out.push(format!("puts the command {} in {path}: a script that runs {} from {}{}", l.name, file_name(&l.rest), l.app, w.shown())),
            None => out.push(format!("links the program {} into {path}, from {}", l.name, l.app)),
        }
    }
    for p in &plan.programs {
        match &p.wrapper {
            Some(w) if p.system && p.source.contains('/') => out.push(format!("puts the command {} in {path}: a script that runs this Mac's {}{}", p.name, p.source, w.shown())),
            Some(w) if p.system => out.push(format!("puts the command {} in {path}: a script that runs the {} found in PATH{}", p.name, p.source, w.shown())),
            Some(w) => out.push(format!("puts the command {} in {path}: a script that runs {} from its download{}", p.name, p.source, w.shown())),
            None => out.push(format!("links the program {} into {path}", p.name)),
        }
    }
    for f in &plan.fonts {
        out.push(format!("copies the font {} into {fonts}", file_name(f)));
    }
    for k in &plan.pkgs {
        out.push(format!("runs Apple's installer as root with {} (asks first, showing what it runs and puts in place)", file_name(k)));
    }
    for f in &plan.flights {
        out.push(match f.as_str() {
            "preflight" => "runs its preflight (Ruby from its file) on its download, as you, before its apps are put in place".to_string(),
            "preflight_steps" => "runs its preflight steps on its download, as you, before its apps are put in place".to_string(),
            "postflight" => "runs its postflight (Ruby from its file) on its download and apps, as you, before they're put in place".to_string(),
            _ => "runs its postflight steps on its download and apps, as you, before they're put in place".to_string(),
        });
    }
    for (after, o) in &plan.own {
        out.push(o.said(match (after, plan.pkgs.is_empty()) {
            (false, _) => "before it's installed",
            (true, false) => "after its installer runs",
            (true, true) => "once it's installed",
        }));
    }
    out
}

/// What a cask from Homebrew's API runs as it's installed: its steps (data in the JSON, a yes
/// to their sha256), or its file (Ruby blocks: the file at the commit the JSON was made from).
#[derive(Debug, Clone, PartialEq)]
pub enum ApiRuns {
    Steps { sha: String, text: String },
    File { path: String, sha: String },
}

/// The kinds of artifact that run as it's installed.
const FLIGHTS: &[&str] = &["preflight", "postflight", "preflight_steps", "postflight_steps"];

/// What `v` (Homebrew's JSON of a cask) runs on this Mac as it's installed, if anything.
pub fn api_runs(v: &Value, here: &Platform) -> Option<ApiRuns> {
    let c = Cask::read(v, here).ok()?;
    if here.linux {
        return None; // on_linux.rs does the few steps it can itself, and refuses the rest
    }
    let flights: Vec<&Value> = c.artifacts.iter().filter(|a| a.as_object().is_some_and(|o| o.keys().any(|k| FLIGHTS.contains(&k.as_str())))).collect();
    if flights.is_empty() {
        return None;
    }
    if flights.iter().any(|a| a.get("preflight").is_some() || a.get("postflight").is_some()) {
        let path = v.get("ruby_source_path").and_then(Value::as_str).unwrap_or_default().to_string();
        let sha = v.get("ruby_source_checksum").and_then(|s| s.get("sha256")).and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
        return Some(ApiRuns::File { path, sha });
    }
    // The steps as JSON with its keys sorted (serde_json's maps are): the same steps, the same text.
    let only: Vec<Value> = flights.iter().map(|a| Value::Object(a.as_object().map(|o| o.iter().filter(|(k, _)| FLIGHTS.contains(&k.as_str())).map(|(k, x)| (k.clone(), x.clone())).collect()).unwrap_or_default())).collect();
    let text = serde_json::to_string(&only).unwrap_or_default();
    Some(ApiRuns::Steps { sha: crate::catalog::sha256_hex(text.as_bytes()), text })
}

/// The commit of Homebrew/homebrew-cask its JSON was made at (`tap_git_head`), for the yes.
fn api_commit(v: &Value) -> String {
    v.get("tap_git_head").and_then(Value::as_str).filter(|c| tap::is_commit(c)).map(str::to_ascii_lowercase).unwrap_or_else(|| "0".repeat(40))
}

/// Homebrew's own tap, where its casks' files are.
fn homebrew_cask(token: &str) -> tap::Tap {
    tap::Tap { owner: "Homebrew".into(), tap: "cask".into(), repo: "homebrew-cask".into(), token: token.into() }
}

/// A cask's file from Homebrew/homebrew-cask at `commit`, checked against its JSON's sha256.
fn fetch_api_file(token: &str, commit: &str, path: &str, sha: &str) -> Result<String> {
    ensure!(path.starts_with("Casks/") && inside(path) && path.ends_with(".rb"), "Homebrew's JSON of {token} doesn't say where its file is");
    let text = tap::fetch_one_of(&homebrew_cask(token), commit, &[path.to_string()], "cask")?;
    ensure!(ruby::digest(&text) == sha, "{token}'s file in Homebrew/homebrew-cask at {} isn't the one Homebrew's JSON was made from, so nami doesn't run it", &commit[..12]);
    Ok(text)
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}

const BROWSER: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";

const APP_ONLY: &str = "nami installs casks of apps, command-line programs, fonts and installer packages (.pkg).";

fn needs(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "installer" => "its developer's own installer, run as it's installed",
        "qlplugin" => "a Quick Look plug-in",
        "prefpane" => "a System Settings pane",
        "screen_saver" => "a screen saver",
        "service" => "a Services menu item",
        "input_method" => "an input method",
        "keyboard_layout" => "a keyboard layout",
        "colorpicker" => "a color picker",
        "dictionary" => "a dictionary",
        "mdimporter" => "a Spotlight importer",
        "audio_unit_plugin" | "vst_plugin" | "vst3_plugin" => "an audio plug-in",
        "internet_plugin" => "a browser plug-in",
        "artifact" | "stage_only" => "files put outside Applications",
        "app_image" => "an AppImage",
        "preflight" | "postflight" | "preflight_steps" | "postflight_steps" => "steps run as it's installed",
        "generated_script" => "a shell script the cask spells out, written into its download",
        "binary" => "programs from its download outside its app, put in your PATH",
        _ => return None,
    })
}

const IGNORED: &[&str] = &[
    "uninstall", "zap", "uninstall_preflight", "uninstall_postflight", "uninstall_preflight_steps", "uninstall_postflight_steps", "manpage", "bash_completion",
    "zsh_completion", "fish_completion", "generate_completions_from_executable", "target",
];

fn inside(p: &str) -> bool {
    !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))
}

fn option<'a>(list: &'a [Value], key: &str) -> Option<&'a str> {
    list.iter().skip(1).find_map(|o| o.get(key)?.as_str())
}

pub fn plan(c: &Cask, here: &Platform) -> std::result::Result<Plan, String> {
    let name = c.shown();
    if c.disabled == Some(true) {
        let why = c.disable_reason.as_deref().map(|r| format!(" ({})", r.replace('_', " "))).unwrap_or_default();
        return Err(format!("{name} is disabled in Homebrew's casks{why}, so nami doesn't install it"));
    }
    if here.linux {
        on_linux::has_version(c, here)?;
    }
    let machine = if here.linux { "computer" } else { "Mac" };
    let version = c.version.clone().filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("{name}: Homebrew's cask has no version of it for this {machine}"))?;
    let url = c.url.clone().filter(|u| !u.trim().is_empty()).ok_or_else(|| format!("{name}: Homebrew's cask has no download of it for this {machine}"))?;
    // (Plain http only from this computer itself: it never crosses a network, as a test site's.)
    let here_only = ["http://127.0.0.1:", "http://127.0.0.1/", "http://localhost:", "http://localhost/", "http://[::1]:", "http://[::1]/"].iter().any(|p| url.starts_with(p));
    if url.starts_with("http://") && !here_only {
        return Err(format!("{name}'s download isn't on https, so nami doesn't download it"));
    }
    if !url.starts_with("https://") && !here_only {
        return Err(format!("{name}'s download isn't a web address nami downloads ({})", url.split(':').next().unwrap_or_default()));
    }
    let sha256 = match c.sha256.as_deref().map(str::trim) {
        Some("no_check") => None,
        Some(s) if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) => Some(s.to_ascii_lowercase()),
        _ => return Err(format!("{name}: Homebrew's cask has no checksum nami can read")),
    };
    if let Some(dep) = c.depends_on.as_ref().and_then(Value::as_object) {
        for (k, v) in dep {
            match k.as_str() {
                "macos" | "maximum_macos" if here.linux => {}
                "macos" => {
                    if let Some(why) = macos_needed(v, here) {
                        return Err(format!("{name} {version} needs {why}"));
                    }
                }
                "maximum_macos" => {
                    if let (Some(max), true) = (v.as_str().and_then(parse_macos), here.macos.0 > 0)
                        && cmp_macos(here.macos, max).is_gt() {
                            return Err(format!("{name} {version} needs macOS {} or older; this Mac has macOS {}", shown_macos(max), shown_macos(here.macos)));
                        }
                }
                "arch" => {
                    let arches: Vec<&str> = v.as_array().into_iter().flatten().filter_map(|a| a.get("type")?.as_str()).collect();
                    let ours = if here.arm { "arm" } else { "intel" };
                    if !arches.is_empty() && !arches.contains(&ours) && here.linux {
                        return Err(format!("{name} is for {} computers; this one is {}", if here.arm { "x86_64" } else { "ARM" }, if here.arm { "ARM" } else { "x86_64" }));
                    }
                    if !arches.is_empty() && !arches.contains(&ours) {
                        return Err(if here.arm { format!("{name} is for Intel Macs; this one has Apple silicon") } else { format!("{name} is for Macs with Apple silicon; this one has an Intel processor") });
                    }
                }
                "cask" | "formula" => {
                    let what: Vec<String> = match v {
                        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                        Value::String(s) => vec![s.clone()],
                        _ => Vec::new(),
                    };
                    if !what.is_empty() {
                        let kind = if k == "cask" { "cask" } else { "formula" };
                        return Err(format!("{name} needs Homebrew's {kind} {} too, which nami doesn't install. {APP_ONLY}", crate::tell::and_list(&what)));
                    }
                }
                _ => {}
            }
        }
    }
    let mut headers = Vec::new();
    if let Some(specs) = c.url_specs.as_ref().and_then(Value::as_object) {
        for (k, v) in specs {
            match (k.as_str(), v) {
                ("user_agent", Value::String(ua)) => headers.push(("User-Agent".to_string(), match ua.as_str() { ":curl" => "curl/8.7.1".to_string(), u if u.starts_with(':') => BROWSER.to_string(), u => u.to_string() })),
                ("referer", Value::String(r)) => headers.push(("Referer".to_string(), r.clone())),
                ("cookies", Value::Object(m)) => headers.push(("Cookie".to_string(), m.iter().map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or_default())).collect::<Vec<_>>().join("; "))),
                ("header", h) => {
                    let lines: Vec<&str> = match h {
                        Value::String(s) => vec![s.as_str()],
                        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
                        _ => Vec::new(),
                    };
                    for l in lines {
                        if let Some((k, v)) = l.split_once(':') {
                            headers.push((k.trim().to_string(), v.trim().to_string()));
                        }
                    }
                }
                ("using", Value::String(u)) if u.trim_start_matches(':') == "homebrew_curl" || u.trim_start_matches(':') == "curl" => {}
                ("verified", _) | ("using", Value::Null) => {}
                (other, _) => return Err(format!("{name}'s download needs what nami doesn't ask with ({other})")),
            }
        }
    }
    let nested = match c.container.as_ref() {
        None | Some(Value::Null) => None,
        Some(Value::Object(o)) => {
            if let Some(t) = o.get("type").and_then(Value::as_str)
                && !matches!(t.trim_start_matches(':'), "zip" | "dmg" | "tar" | "gzip" | "bz2" | "xz")
                && !(here.linux && t.trim_start_matches(':') == "naked") {
                    return Err(format!("{name}'s download is an archive nami doesn't unpack ({})", t.trim_start_matches(':')));
                }
            match o.get("nested").and_then(Value::as_str) {
                Some(n) if inside(n) => Some(n.to_string()),
                Some(n) => return Err(format!("{name}: its archive inside the download is somewhere nami doesn't go ({n})")),
                None => None,
            }
        }
        Some(_) => None,
    };
    let (mut apps, mut wants, mut programs, mut suites, mut fonts, mut pkgs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut flights: Vec<String> = Vec::new();
    let mut step_lists: Vec<(String, Vec<Value>)> = Vec::new();
    let mut own: Vec<(bool, steps::Own)> = Vec::new();
    // Wrappers nami doesn't set up, each said: the rest of the cask is installed without them.
    let mut wrappers_left: Vec<String> = Vec::new();
    let mut linux = on_linux::Parts::default();
    let named = |source: &str, target: Option<&str>| -> String {
        target.and_then(|t| Path::new(t).file_name()).or_else(|| Path::new(source).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    };
    for a in &c.artifacts {
        let Some(o) = a.as_object() else { continue };
        for (kind, v) in o {
            let list: Vec<Value> = match v {
                Value::Array(l) => l.clone(),
                Value::Null => Vec::new(),
                other => vec![other.clone()],
            };
            if here.linux && linux.take(&name, &c.token, &version, kind, &list)? {
                continue;
            }
            match kind.as_str() {
                "app" => {
                    let Some(source) = list.first().and_then(Value::as_str) else { continue };
                    if !inside(source) || !source.ends_with(".app") {
                        return Err(format!("{name}: its app is somewhere nami doesn't go ({source})"));
                    }
                    let target = named(source, option(&list, "target"));
                    if !target.ends_with(".app") || target.starts_with('.') || target.contains(['/', '\t', '\n']) {
                        return Err(format!("{name}: its app's name isn't one nami puts in Applications ({target})"));
                    }
                    apps.push(AppPart { source: source.to_string(), target });
                }
                "suite" => {
                    let Some(source) = list.first().and_then(Value::as_str) else { continue };
                    if !inside(source) {
                        return Err(format!("{name}: its folder of apps is somewhere nami doesn't go ({source})"));
                    }
                    let target = named(source, option(&list, "target"));
                    if target.is_empty() || target.ends_with(".app") || target.starts_with('.') || target == FILES || target.contains(['/', '\t', '\n']) {
                        return Err(format!("{name}: its folder of apps has a name nami doesn't put in Applications ({target})"));
                    }
                    suites.push(AppPart { source: source.to_string(), target });
                }
                "binary" => {
                    let Some(source) = list.first().and_then(Value::as_str) else { continue };
                    let target = option(&list, "target").map(String::from);
                    // A shell's completions or a manual page put elsewhere in Homebrew's prefix
                    // aren't programs.
                    if target.as_deref().is_some_and(|t| t.starts_with("$HOMEBREW_PREFIX/") && !t.starts_with("$HOMEBREW_PREFIX/bin/")) {
                        continue;
                    }
                    programs.push((source.to_string(), target, None));
                }
                // Homebrew writes a script into its bin that runs a program (`executable`), with
                // `args` and `env`; or one the cask spells out whole (`content`).
                "command_wrapper" => {
                    let Some(command) = list.first().and_then(Value::as_str) else { continue };
                    let opts = list.get(1).and_then(Value::as_object);
                    if opts.and_then(|o| o.get("content")).is_some_and(|c| !c.is_null()) {
                        wrappers_left.push(format!("its command {command} is a shell script the cask spells out (a command_wrapper with content:), which nami doesn't write"));
                        continue;
                    }
                    let Some(exe) = option(&list, "executable") else { continue };
                    let strings = |v: Option<&Value>| -> Vec<String> {
                        match v {
                            Some(Value::Array(a)) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect(),
                            Some(Value::String(s)) => vec![s.clone()],
                            _ => Vec::new(),
                        }
                    };
                    let args = strings(opts.and_then(|o| o.get("args")));
                    let env: Vec<(String, String)> = opts.and_then(|o| o.get("env")).and_then(Value::as_object).into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect();
                    programs.push((exe.to_string(), Some(command.to_string()), Some((args, env))));
                }
                "font" => {
                    let Some(source) = list.first().and_then(Value::as_str) else { continue };
                    if !inside(source) || file_name(source).starts_with('.') {
                        return Err(format!("{name}: its font is somewhere nami doesn't go ({source})"));
                    }
                    if !fonts.iter().any(|f: &String| file_name(f) == file_name(source)) {
                        fonts.push(source.to_string());
                    }
                }
                "pkg" => {
                    let Some(source) = list.first().and_then(Value::as_str) else { continue };
                    if !inside(source) || !source.ends_with(".pkg") {
                        return Err(format!("{name}: its installer package is somewhere nami doesn't go ({source})"));
                    }
                    let opts = |k: &str| list.iter().skip(1).find_map(|o| o.get(k).filter(|v| !v.is_null() && *v != &Value::Bool(false)));
                    if opts("allow_untrusted").is_some() {
                        return Err(format!("{name}'s installer package isn't signed in a way macOS trusts (allow_untrusted), and it runs as root, so nami doesn't install it"));
                    }
                    if opts("choices").is_some() {
                        return Err(format!("nami can't install {name} yet: its installer package is run with choices of what to install, which nami doesn't make"));
                    }
                    pkgs.push(source.to_string());
                }
                // A cask whose file runs: its preflight and postflight run too (ruby.rs), never
                // as root.
                k @ ("preflight" | "postflight") if c.runs_code => {
                    if !flights.iter().any(|f| f == k) {
                        flights.push(k.to_string());
                    }
                }
                // Steps: nami's own, those run in the sandbox, or refused by name (steps.rs).
                k @ ("preflight_steps" | "postflight_steps") if c.runs_code => {
                    let (sandboxed, mine) = steps::sort(k, v).map_err(|why| format!("nami can't install {name}: {why}"))?;
                    own.extend(mine.into_iter().map(|o| (k.starts_with("post"), o)));
                    if !sandboxed.is_empty() {
                        if !flights.iter().any(|f| f == k) {
                            flights.push(k.to_string());
                        }
                        match step_lists.iter_mut().find(|(f, _): &&mut (String, Vec<Value>)| f == k) {
                            Some((_, l)) => l.extend(sandboxed),
                            None => step_lists.push((k.to_string(), sandboxed)),
                        }
                    }
                }
                k if IGNORED.contains(&k) => {}
                k => wants.push(match needs(k) { Some(n) => format!("{n} ({k})"), None => format!("what Homebrew calls {k}") }),
            }
        }
    }
    if !wants.is_empty() {
        wants.dedup();
        return Err(format!("nami can't install {name} yet: it needs {}. {APP_ONLY}", crate::tell::and_list(&wants)));
    }
    // A program's place: in one of its apps (`$APPDIR/X.app/...`, or `X.app/...` in the download),
    // else in the download (Homebrew's staged path, `$HOMEBREW_PREFIX/Caskroom/<token>/<version>/`).
    let staged = format!("$HOMEBREW_PREFIX/Caskroom/{}/{version}/", c.token);
    let (mut links, mut outside) = (Vec::new(), Vec::new());
    for (exe, target, wrapper) in programs {
        let source = exe.strip_prefix(&staged).unwrap_or(&exe).to_string();
        // A wrapper's words: as written, or a file in the download. One that names any other
        // place of Homebrew's (`$APPDIR`, `$HOMEBREW_PREFIX/etc`) leaves the wrapper out.
        let wrap = match &wrapper {
            None => None,
            Some((args, env)) => {
                let command = target.clone().unwrap_or_default();
                let word = |s: &str| -> std::result::Result<Word, String> {
                    if s.contains(['\n', '\0']) {
                        return Err(format!("its command {command} runs with a word over more than one line"));
                    }
                    match s.find(&staged).map(|at| (&s[..at], &s[at + staged.len()..])) {
                        Some((before, path)) if inside(path) && !before.contains('$') && !path.contains('$') => Ok(Word::File { before: before.to_string(), path: path.to_string() }),
                        _ if s.contains('$') => Err(format!("its command {command} runs with {s}, a place nami doesn't set up")),
                        _ => Ok(Word::Lit(s.to_string())),
                    }
                };
                let made = (|| -> std::result::Result<Wrap, String> {
                    let mut w = Wrap::default();
                    for a in args {
                        w.args.push(word(a)?);
                    }
                    for (k, v) in env {
                        let name_ok = k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                        if !name_ok {
                            return Err(format!("its command {command} sets {k:?}, which isn't a variable's name"));
                        }
                        w.env.push((k.clone(), word(v)?));
                    }
                    Ok(w)
                })();
                match made {
                    Ok(w) => Some(w),
                    Err(why) => {
                        wrappers_left.push(why);
                        continue;
                    }
                }
            }
        };
        let in_app = |rest: &str, by_source: bool| -> Option<(String, String)> {
            // In a suite: the folder is what's in nami Apps.
            if let Some((s, inner)) = suites.iter().find_map(|s: &AppPart| Some((s, rest.strip_prefix(&format!("{}/", if by_source { &s.source } else { &s.target }))?))) {
                return inside(inner).then(|| (s.target.clone(), inner.to_string()));
            }
            let (app, inner) = rest.split_once(".app/")?;
            let app = format!("{app}.app");
            let a = apps.iter().find(|a| if by_source { a.source == app } else { a.target == app })?;
            inside(inner).then(|| (a.target.clone(), inner.to_string()))
        };
        let within = match source.strip_prefix("$APPDIR/") {
            Some(rest) => in_app(rest, false),
            None => in_app(&source, true),
        };
        let program = named(within.as_ref().map(|(_, r)| r.as_str()).unwrap_or(&source), target.as_deref());
        if program.is_empty() || program.starts_with('.') || program.contains(['/', '\n', '\'']) {
            continue;
        }
        let taken = |links: &[Link], outside: &[Program]| links.iter().any(|l| l.name == program) || outside.iter().any(|p| p.name == program);
        match within {
            // (A script in an app runs it from nami Apps: a file of the download isn't kept.)
            Some(_) if wrap.as_ref().is_some_and(|w| w.args.iter().chain(w.env.iter().map(|(_, v)| v)).any(|w| matches!(w, Word::File { .. }))) => {
                wrappers_left.push(format!("its command {program} runs its app with a file of its download, which nami doesn't keep beside an app"));
            }
            Some((app, rest)) => {
                if !taken(&links, &outside) {
                    links.push(Link { name: program, app, rest, wrapper: wrap });
                }
            }
            None if inside(&source) && !source.starts_with('$') && (wrap.is_none() || exe.starts_with(&staged)) => {
                if !taken(&links, &outside) {
                    outside.push(Program { name: program, source, wrapper: wrap, system: false });
                }
            }
            // A wrapper of macOS's own program (`/usr/bin/open -na GoLand.app`), or of one in PATH.
            None if wrap.is_some() && (["/usr/bin/", "/bin/", "/usr/sbin/", "/sbin/"].iter().any(|d| exe.strip_prefix(d).is_some_and(inside)) || (!exe.is_empty() && exe.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) && !exe.starts_with('.'))) => {
                if !taken(&links, &outside) {
                    outside.push(Program { name: program, source: exe, wrapper: wrap, system: true });
                }
            }
            None if wrap.is_some() => wrappers_left.push(format!("its command {program} runs {exe}, somewhere nami doesn't go")),
            None => return Err(format!("nami can't install {name} yet: its program {program} is somewhere nami doesn't go ({source})")),
        }
    }
    wrappers_left.dedup();
    if here.linux {
        linux.name_images(&c.token, &mut outside);
    }
    if linux.images.is_empty() && apps.is_empty() && suites.is_empty() && links.is_empty() && outside.is_empty() && fonts.is_empty() && pkgs.is_empty() {
        if !wrappers_left.is_empty() {
            return Err(format!("nami can't install {name} yet: {}", crate::tell::and_list(&wrappers_left)));
        }
        return Err(format!("nami can't install {name} yet: it has nothing nami puts in place. {APP_ONLY}"));
    }
    if here.linux && sha256.is_none() {
        return Err(format!("Homebrew's cask of {name} has no checksum, so nothing vouches for its download and nami doesn't install it"));
    }
    // Without a checksum, only an app Apple has notarized vouches for the download; programs and
    // fonts beside it have nothing to vouch for them.
    if sha256.is_none() && (!outside.is_empty() || !fonts.is_empty()) {
        return Err(format!("Homebrew's cask of {name} has no checksum, and its programs or fonts aren't an app Apple's notarization vouches for, so nami doesn't install it"));
    }
    let mut notes = Vec::new();
    if c.deprecated == Some(true) {
        let why = c.deprecation_reason.as_deref().map(|r| format!(" ({})", r.replace('_', " "))).unwrap_or_default();
        notes.push(format!("Homebrew has deprecated its cask of {name}{why}: it may go from Homebrew's casks"));
    }
    for w in &wrappers_left {
        notes.push(format!("{name} is installed without one of its commands: {w}"));
    }
    Ok(Plan { token: c.token.clone(), name, version, url, sha256, headers, nested, apps, links, suites, programs: outside, fonts, pkgs, auto_updates: c.auto_updates == Some(true) && !here.linux, notes, flights, steps: step_lists, own, linux, on_linux: here.linux })
}

fn macos_needed(v: &Value, here: &Platform) -> Option<String> {
    if here.macos.0 == 0 {
        return None;
    }
    let o = v.as_object()?;
    for (op, list) in o {
        let wanted: Vec<(u32, u32)> = match list {
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().and_then(parse_macos)).collect(),
            Value::String(s) => parse_macos(s).into_iter().collect(),
            _ => Vec::new(),
        };
        let Some(first) = wanted.first().copied() else { continue };
        let has = shown_macos(here.macos);
        let ord = cmp_macos(here.macos, first);
        let ok = match op.as_str() {
            ">=" => ord.is_ge(),
            ">" => ord.is_gt(),
            "<=" => ord.is_le(),
            "<" => ord.is_lt(),
            "==" => wanted.iter().any(|w| cmp_macos(here.macos, *w).is_eq()),
            _ => true,
        };
        if !ok {
            let needs = match op.as_str() {
                ">=" | ">" => format!("macOS {} or newer", shown_macos(first)),
                "<=" | "<" => format!("macOS {} or older", shown_macos(first)),
                _ => format!("macOS {}", wanted.iter().map(|w| shown_macos(*w)).collect::<Vec<_>>().join(" or ")),
            };
            return Some(format!("{needs}; this Mac has macOS {has}"));
        }
    }
    None
}

// ---------- The list of casks, kept ----------

/// A cask as the kept list has it: what search and info show, and `refusal` when nami can't
/// install it here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub token: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub installs: u64,
    #[serde(default)]
    pub auto_updates: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    /// Looked at on Linux, and it has no version for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mac_only: bool,
    #[serde(default)]
    pub no_check: bool,
    /// What it puts in place besides apps (`effects`), said for a person's install.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
    /// It runs steps (or its file) as it's installed: a yes to them comes first (`api_runs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
}

pub fn summarize(v: &Value, here: &Platform, installs: &BTreeMap<String, u64>) -> Option<Summary> {
    let mut c = Cask::read(v, here).ok()?;
    // One that runs steps or its file as it's installed asks first, then runs them.
    let asks = api_runs(v, here).is_some();
    c.runs_code = asks;
    let plan = plan(&c, here);
    Some(Summary {
        asks,
        name: c.shown(),
        desc: c.desc.clone().filter(|d| !d.trim().is_empty()),
        homepage: c.homepage.clone(),
        version: c.version.clone().unwrap_or_default(),
        installs: installs.get(&c.token).copied().unwrap_or(0),
        // (On Linux nami keeps them, in its store: they can't change themselves there.)
        auto_updates: c.auto_updates == Some(true) && !here.linux,
        mac_only: here.linux && on_linux::has_version(&c, here).is_err(),
        apps: plan.as_ref().map(|p| p.apps.iter().chain(&p.suites).chain(p.linux.images.iter().map(|i| &i.file)).map(|a| a.target.clone()).collect()).unwrap_or_default(),
        no_check: c.sha256.as_deref() == Some("no_check"),
        effects: plan.as_ref().map(|p| if p.suites.is_empty() && p.programs.is_empty() && p.fonts.is_empty() && p.pkgs.is_empty() && !asks { Vec::new() } else { effects(p, false) }).unwrap_or_default(),
        refusal: plan.err(),
        token: c.token,
    })
}

pub fn read_installs(v: &Value) -> BTreeMap<String, u64> {
    v.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(|i| {
        let token = i.get("cask")?.as_str()?.to_string();
        let count = match i.get("count")? {
            Value::String(s) => s.replace(',', "").parse().ok()?,
            Value::Number(n) => n.as_u64()?,
            _ => return None,
        };
        Some((token, count))
    }).collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    platform: String,
    fetched: u64,
    casks: Vec<Summary>,
}

fn cache_dir() -> Option<PathBuf> {
    if crate::profile::is_root() {
        return Some(crate::layout::cache(&crate::migrate::var_dir(&root())).join("homebrew"));
    }
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("nami/casks"))
}

fn api() -> String {
    std::env::var("NAMI_CASKS_API").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| API.to_string())
}

fn http() -> crate::net::Agent {
    crate::net::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("nami/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn fetch_json(url: &str) -> Result<Value> {
    let answer = http().get(url).set("Accept-Encoding", "gzip").call().map_err(|e| match e {
        crate::net::Error::Status(code, _) => anyhow::anyhow!("Homebrew answered {code} for {url}"),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't reach Homebrew ({t})"),
    })?;
    let gzipped = answer.header("Content-Encoding").is_some_and(|e| e.eq_ignore_ascii_case("gzip"));
    let mut data = Vec::new();
    let reader = answer.into_reader().take(MAX_JSON);
    if gzipped {
        flate2::read::GzDecoder::new(reader).take(MAX_JSON).read_to_end(&mut data)?;
    } else {
        let mut r = reader;
        r.read_to_end(&mut data)?;
    }
    serde_json::from_slice(&data).with_context(|| format!("reading {url}"))
}

fn fetch_list(here: &Platform) -> Result<Vec<Summary>> {
    let all = fetch_json(&format!("{}/cask.json", api()))?;
    let installs = fetch_json(&format!("{}/analytics/cask-install/30d.json", api())).map(|v| read_installs(&v)).unwrap_or_default();
    let list = all.as_array().context("Homebrew's list of casks isn't a list")?;
    Ok(list.iter().filter_map(|v| summarize(v, here, &installs)).collect())
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn list_file() -> Option<PathBuf> {
    cache_dir().map(|d| d.join("list.json"))
}

fn read_kept() -> Option<Kept> {
    serde_json::from_slice(&std::fs::read(list_file()?).ok()?).ok()
}

fn keep(list: &[Summary], here: &Platform) {
    let Some(file) = list_file() else { return };
    let kept = Kept { platform: here.tag().unwrap_or_default(), fetched: now(), casks: list.to_vec() };
    if let (Some(dir), Ok(data)) = (file.parent(), serde_json::to_vec(&kept)) {
        let _ = std::fs::create_dir_all(dir);
        let part = file.with_extension("part");
        if std::fs::write(&part, data).is_ok() {
            let _ = std::fs::rename(&part, &file);
        }
    }
}

pub fn refresh() -> Result<usize> {
    let here = Platform::here();
    let list = fetch_list(&here)?;
    keep(&list, &here);
    Ok(list.len())
}

/// Whether nami has the list: always on a Mac, on Linux once someone asked for a cask.
pub fn list_kept() -> bool {
    crate::index::MAC || list_file().is_some_and(|f| f.exists())
}

/// The list of casks, fetched again when a day old. Without the network the kept one is used,
/// however old.
pub fn list() -> Option<&'static [Summary]> {
    static LIST: OnceLock<Option<Vec<Summary>>> = OnceLock::new();
    LIST.get_or_init(|| {
        // Unit tests don't ask Homebrew: they give the list themselves.
        if cfg!(test) {
            return None;
        }
        let here = Platform::here();
        let kept = read_kept();
        let fresh = kept.as_ref().is_some_and(|k| k.platform == here.tag().unwrap_or_default() && now().saturating_sub(k.fetched) < LIST_FOR.as_secs());
        if fresh {
            return kept.map(|k| k.casks);
        }
        match fetch_list(&here) {
            Ok(list) => {
                keep(&list, &here);
                Some(list)
            }
            Err(e) => {
                if kept.is_none() {
                    eprintln!("Homebrew's casks: {e:#}");
                }
                kept.map(|k| k.casks)
            }
        }
    })
    .as_deref()
}

pub fn find(token: &str) -> Option<&'static Summary> {
    static BY: OnceLock<BTreeMap<String, usize>> = OnceLock::new();
    let list = list()?;
    let by = BY.get_or_init(|| list.iter().enumerate().map(|(i, s)| (s.token.clone(), i)).collect());
    by.get(token).map(|&i| &list[i])
}

/// None: no list to tell by.
pub fn known(token: &str) -> Option<bool> {
    list().map(|_| find(token).is_some())
}

/// From Homebrew now: what's installed is always the newest.
pub fn page(token: &str) -> Result<Value> {
    ensure!(valid_token(token), "{token:?} isn't a cask's name");
    fetch_json(&format!("{}/cask/{token}.json", api())).with_context(|| format!("asking Homebrew for its cask {token}"))
}

// ---------- Which of a file's packages are casks ----------

/// What a Mac says of a nixpkgs package no binary cache has: nothing is built on a Mac, and
/// where Homebrew may have it. `name` as it was asked for, `nixpkgs:` or not.
pub fn not_built_on_a_mac(name: &str) -> String {
    let name = crate::index::split_version(crate::index::strip_nixpkgs(name)).0;
    let found = match (valid_token(name).then(|| known(name)).flatten(), crate::formulae::known(name)) {
        (Some(true), _) => format!("Homebrew has a cask of it: nami install {PREFIX}{name}"),
        (_, Some(true)) => format!("Homebrew has a formula of it: nami install {}{name}", crate::formulae::PREFIX),
        _ => format!("Homebrew's casks and formulae may have it: nami search {name}, then cask:<name> or formula:<name>"),
    };
    format!("nami builds only unfree packages on a Mac, from their makers' downloads. {found}")
}

/// What a Mac can install: a ready-built package, or one its catalog has build definitions
/// for (its unfree packages: mac_build.rs builds them).
pub fn ready_built(pkg: &crate::index::Package) -> bool {
    pkg.cache.is_some() || !pkg.uncached || pkg.closure.is_some()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub listed: String,
    pub token: String,
    pub why: Option<String>,
}

/// Which of `packages` are casks on a Mac: every `cask:` entry, and a plain name that nixpkgs
/// has no ready-built Mac build of when there's a cask of that name.
pub fn want(packages: &[String], index: Option<&crate::index::Index>, is_cask: impl Fn(&str) -> bool) -> Vec<Wanted> {
    let mut out = Vec::new();
    for p in packages {
        if let Some(t) = token(p) {
            out.push(Wanted { listed: p.clone(), token: t.to_string(), why: None });
            continue;
        }
        if !crate::config::is_plain_entry(p) || crate::index::split_version(p).1.is_some() || !valid_token(p) {
            continue;
        }
        let why = match index.map(|i| i.get(p)) {
            Some(Ok(pkg)) if ready_built(pkg) => continue,
            Some(Ok(_)) => "nixpkgs has no ready-built Mac build of it",
            _ => "nixpkgs has no package of that name for a Mac",
        };
        if is_cask(p) {
            out.push(Wanted { listed: p.clone(), token: p.clone(), why: Some(why.to_string()) });
        }
    }
    out
}

// ---------- Installing ----------

pub struct Installed {
    pub entry: Entry,
    pub lock: crate::lock::Locked,
    /// What it was made from, when it was made now: the download and the cask (keep.rs).
    pub downloads: Vec<crate::lock::Download>,
}

/// How nami.lock names a cask's definition, kept beside its download: `cask:<token>@<version>`.
fn cask_json_of(token: &str, version: &str) -> String {
    format!("{PREFIX}{token}@{version}")
}

/// The cask at nami.lock's version, from the keep: its definition kept as it was installed
/// (Homebrew's has only the newest), its download kept by its sha256.
fn kept_cask(old: &crate::lock::Lock, w: &Wanted) -> Option<Value> {
    let l = old.packages.get(&w.listed)?;
    let version = l.name.strip_prefix(&format!("{PREFIX}{}-", w.token))?;
    let json = old.downloads.get(&w.listed)?.iter().find(|d| d.url == cask_json_of(&w.token, version))?;
    let dir = cache_dir()?.join(format!("kept-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join("cask.json");
    let got = crate::keep::take_kept(&json.sha256, &file).and_then(|_| serde_json::from_slice(&std::fs::read(&file).ok()?).ok());
    let _ = std::fs::remove_dir_all(&dir);
    got
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Upgrade {
    No,
    /// Each at the cask's newest (`nami upgrade`), except an app that updates itself.
    Newest,
    /// The same, but an open app stays as it is until the next day's run: nobody asked for
    /// this update, and nobody's there to open it again.
    NewestClosed,
}

/// Installs the casks a file lists, from the lock where the store still has them, else from
/// Homebrew now. Those that fail come back with why, so the rest of a setup still comes up.
pub fn install(store: &crate::store::Store, wanted: &[Wanted], old: &crate::lock::Lock, upgrade: Upgrade, locked: bool, system: bool) -> (Vec<Installed>, Vec<(String, String)>) {
    let (mut done, mut left) = (Vec::new(), Vec::new());
    let folder = crate::mac_apps::folder(system, store.root());
    for w in wanted {
        // The file may have called it `cask:x` or `x` before.
        let other = if w.listed == w.token { format!("{PREFIX}{}", w.token) } else { w.token.clone() };
        let had = [&w.listed, &other].into_iter().filter_map(|n| old.packages.get(n)).find(|l| l.name.starts_with(&format!("{PREFIX}{}-", w.token)) && !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(crate::store::base_name(p))));
        let from_tap = tap::parse(&w.token);
        // A tap's cask: at the commit said yes to, else at nami.lock's.
        let pinned = approved_commit(&w.token).or_else(|| [&w.listed, &other].into_iter().filter_map(|n| old.packages.get(n)).find_map(|l| l.rev.clone()));
        // The cask file nami.lock says yes to, for a tap's cask whose file runs.
        let locked_sha = [&w.listed, &other].into_iter().filter_map(|n| old.packages.get(n)).find_map(|l| locked_file(l).map(String::from));
        if let (Some(l), Some(t)) = (had, &from_tap) {
            // A yes to another commit (an upgrade's file, said yes to) moves it there; else
            // `nami upgrade` alone moves it to the tap's newest; the daily update leaves it.
            let said = approved_commit(&w.token).filter(|c| l.rev.as_deref().is_none_or(|r| !r.eq_ignore_ascii_case(c)));
            let newer = if said.is_some() { said } else if upgrade == Upgrade::Newest { tap_moved(t, l.rev.as_deref()) } else { None };
            match newer {
                Some(commit) => match install_one(store, w, system, Some(&commit), locked_sha.as_deref()) {
                    Ok(i) => done.push(i),
                    Err(e) => {
                        crate::say!("warning: {} stays unchanged: {e:#}", w.listed);
                        done.push(Installed { entry: Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() }, lock: l.clone(), downloads: Vec::new() });
                    }
                },
                None => done.push(Installed { entry: Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() }, lock: l.clone(), downloads: Vec::new() }),
            }
            continue;
        }
        if let Some(l) = had {
            let version = l.name.strip_prefix(&format!("{PREFIX}{}-", w.token)).unwrap_or_default().to_string();
            let newest = find(&w.token);
            let mut keep = kept(&version, newest, upgrade, || newest.zip(folder.as_deref()).is_some_and(|(s, f)| is_open(s, f)));
            // An installer that runs as root is run only when someone's there to ask.
            if keep == Keep::Newer && upgrade == Upgrade::NewestClosed && newest.is_some_and(|s| s.effects.iter().any(|e| e.contains(" as root"))) {
                keep = Keep::AsksFirst;
            }
            match (&keep, newest) {
                (Keep::UpdatesItself, Some(s)) => crate::say!("{} updates itself, so nami upgrade leaves it at {version} (Homebrew's cask has {})", s.name, s.version),
                (Keep::Open, Some(s)) => crate::say!("{} is open, so it stays at {version} for now: {} comes once it's quit", s.name, s.version),
                (Keep::AsksFirst, Some(s)) => crate::say!("{} {} runs Apple's installer as root, so it stays at {version} until you run nami upgrade", s.name, s.version),
                _ => {}
            }
            if keep != Keep::Newer {
                done.push(Installed { entry: Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() }, lock: l.clone(), downloads: Vec::new() });
                continue;
            }
            // The newer one can't be had: the one there stays, rather than going.
            match install_one(store, w, system, None, None) {
                Ok(i) => done.push(i),
                Err(e) => {
                    crate::say!("warning: {} stays at {version}: {e:#}", w.listed);
                    done.push(Installed { entry: Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() }, lock: l.clone(), downloads: Vec::new() });
                }
            }
            continue;
        }
        // nami.lock's version, from your keep: before Homebrew's newest, as nixpkgs' are kept.
        // (A cask whose file runs runs it again, at nami.lock's commit.)
        if upgrade == Upgrade::No
            && locked_sha.is_none()
            && let Some(v) = kept_cask(old, w) {
                let rev = [&w.listed, &other].into_iter().filter_map(|n| old.packages.get(n)).find_map(|l| l.rev.clone());
                match install_from(store, w, system, v, rev, None) {
                    Ok(i) => {
                        done.push(i);
                        continue;
                    }
                    Err(e) => crate::say!("warning: {} from your keep: {e:#}", w.listed),
                }
            }
        // A tap's cask pinned at a commit is the same cask again; Homebrew's has only its newest.
        if locked && !(from_tap.is_some() && pinned.is_some()) {
            left.push((w.listed.clone(), format!("nami.lock's {} isn't here, and {}", w.token, newest_only(&w.token))));
            continue;
        }
        match install_one(store, w, system, pinned.as_deref(), locked_sha.as_deref()) {
            Ok(i) => done.push(i),
            Err(e) => left.push((w.listed.clone(), format!("{e:#}"))),
        }
    }
    (done, left)
}

/// The commit a tap's cask is at now, when that's not `at`; what changed in the cask is said.
fn tap_moved(t: &tap::Tap, at: Option<&str>) -> Option<String> {
    let newest = match tap::newest_commit(t) {
        Ok(c) => c,
        Err(e) => {
            crate::say!("warning: cask:{} stays unchanged: {e:#}", t.address());
            return None;
        }
    };
    if at == Some(newest.as_str()) {
        return None;
    }
    let here = Platform::here();
    let files = (at.and_then(|c| tap::fetch(t, c).ok()), tap::fetch(t, &newest).ok());
    let from = at.map(|c| format!(" since {}", &c[..c.len().min(12)])).unwrap_or_default();
    // A cask whose file runs: the same file is the same cask; another file is asked about
    // as it's installed (install_one).
    if let Some(new_file) = files.1.as_deref().filter(|f| read_tap(f, &t.token, &Platform::here()).is_ok_and(|v| v.is_none())) {
        if files.0.as_deref() == Some(new_file) {
            crate::say!("The tap {} changed{from} (now at {}); cask:{} didn't change", t.name(), &newest[..12], t.address());
            return None;
        }
        crate::say!("The tap {} changed cask:{}'s file{from} (now at {})", t.name(), t.address(), &newest[..12]);
        return Some(newest);
    }
    let read = |file: Option<&str>| -> Option<Plan> {
        let v = tap::read(file?, &t.token, &Platform::here()).ok()?;
        plan(&Cask::read(&v, &here).ok()?, &here).ok()
    };
    let (old, new) = (read(files.0.as_deref()), read(files.1.as_deref()));
    let changed = match (&old, &new) {
        (Some(o), Some(n)) => tap_changes(o, n),
        _ => Vec::new(),
    };
    if changed.is_empty() {
        crate::say!("The tap {} changed{from} (now at {}); cask:{} didn't change", t.name(), &newest[..12], t.address());
        // The same cask: nothing to download again, the lock keeps its commit.
        if old.is_some() && old == new {
            return None;
        }
    } else {
        crate::say!("The tap {} changed cask:{}{from} (now at {}):", t.name(), t.address(), &newest[..12]);
        for c in &changed {
            crate::say!("  {c}");
        }
    }
    Some(newest)
}

/// What changed in a tap's cask between two commits, said plainly.
pub fn tap_changes(old: &Plan, new: &Plan) -> Vec<String> {
    let mut out = Vec::new();
    if old.version != new.version {
        out.push(format!("version {} → {}", old.version, new.version));
    }
    let host = |u: &str| u.split('/').nth(2).unwrap_or_default().to_string();
    if host(&old.url) != host(&new.url) {
        out.push(format!("downloads from {} now, not {}", host(&new.url), host(&old.url)));
    } else if old.url != new.url && old.version == new.version {
        out.push(format!("downloads {}", new.url));
    }
    if old.sha256 != new.sha256 && old.version == new.version {
        out.push("its checksum changed, for the same version".into());
    }
    if old.sha256.is_some() && new.sha256.is_none() {
        out.push("it has no checksum now".into());
    }
    let (was, now) = (effects(old, false), effects(new, false));
    out.extend(now.iter().filter(|e| !was.contains(e)).map(|e| format!("now {e}")));
    out.extend(was.iter().filter(|e| !now.contains(e)).map(|e| format!("no longer {e}")));
    out
}

// ---------- Taps said yes to ----------

/// How an install carries what was shown and said yes to, from the question to the install:
/// `cask:owner/tap/token#approved=<commit>`; for a cask whose file runs (ruby.rs),
/// `#approved=<commit>-<the first 16 hex digits of its file's sha256>`; for one of Homebrew's that runs
/// steps or its file (`api_runs`), `cask:<token>#approved=<tap_git_head>-<their sha256's first 16>`.
const APPROVED: &str = "#approved=";

/// nami.lock's record of the file said yes to, in a cask's `inputs`: `cask-file:<sha256>`. A
/// file that's the same at a newer commit goes on; another file asks again.
pub const CASK_FILE: &str = "cask-file:";
/// The same for the steps of a cask from Homebrew's API (`api_runs`): `cask-steps:<sha256>`.
pub const CASK_STEPS: &str = "cask-steps:";

/// A yes, as carried: the commit, and for a cask whose file runs, its file's digest.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub commit: String,
    pub file: Option<String>,
}

impl Said {
    /// `<commit>` or `<commit>-<16 hex>`.
    pub fn parse(s: &str) -> Option<Said> {
        let (c, d) = match s.split_once('-') {
            Some((c, d)) => (c, Some(d)),
            None => (s, None),
        };
        let digest_ok = d.is_none_or(|d| d.len() == 16 && d.bytes().all(|b| b.is_ascii_hexdigit()));
        (tap::is_commit(c) && digest_ok).then(|| Said { commit: c.to_ascii_lowercase(), file: d.map(str::to_ascii_lowercase) })
    }

    /// Whether this yes is to the file whose sha256 is `sha` at `commit`.
    pub fn covers(&self, commit: &str, sha: &str) -> bool {
        self.commit.eq_ignore_ascii_case(commit) && self.file.as_deref().is_some_and(|d| sha.get(..16).is_some_and(|s| s.eq_ignore_ascii_case(d)))
    }
}

static APPROVALS: std::sync::Mutex<BTreeMap<String, Said>> = std::sync::Mutex::new(BTreeMap::new());

pub fn approved(p: &str, commit: &str) -> String {
    format!("{p}{APPROVED}{commit}")
}

/// A yes to the file whose sha256 is `sha`, at `commit`.
pub fn approved_file(p: &str, commit: &str, sha: &str) -> String {
    format!("{p}{APPROVED}{commit}-{}", &sha[..16.min(sha.len())])
}

/// A tap's cask entry, and what was said yes to if it carries it (`<commit>[-<digest>]`).
pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, c)) if Said::parse(c).is_some_and(|s| token(a).is_some_and(|t| tap::is_tap(t) || (valid_token(t) && s.file.is_some()))) => (a, Some(c)),
        _ => (p, None),
    }
}

/// The install that follows sets the tap's cask up at this commit (and runs this file).
pub fn approve(p: &str, said: &str) {
    if let (Some(t), Some(s)) = (token(p), Said::parse(said)) {
        APPROVALS.lock().unwrap().insert(t.to_string(), s);
    }
}

fn approved_said(token: &str) -> Option<Said> {
    APPROVALS.lock().unwrap().get(token).cloned()
}

fn approved_commit(token: &str) -> Option<String> {
    approved_said(token).map(|s| s.commit)
}

/// The sha256 of the cask file nami.lock says yes to, if it has one.
pub fn locked_file(l: &crate::lock::Locked) -> Option<&str> {
    l.inputs.iter().find_map(|i| i.strip_prefix(CASK_FILE).or_else(|| i.strip_prefix(CASK_STEPS)))
}

/// Whether the file whose sha256 is `sha`, at `commit`, was said yes to: by this run's yes, or
/// by nami.lock's (the same file at any commit).
fn file_said_yes(token: &str, commit: &str, sha: &str, locked: Option<&str>) -> bool {
    approved_said(token).is_some_and(|s| s.covers(commit, sha)) || locked.is_some_and(|l| l.eq_ignore_ascii_case(sha))
}

/// A tap's cask file, read: as data (the JSON Homebrew's API would have), or None when nami
/// can't read it so and installs it by running it (ruby.rs). Anything else is an error.
pub fn read_tap(text: &str, token: &str, here: &Platform) -> Result<Option<Value>> {
    match tap::read(text, token, here) {
        Ok(v) => Ok(Some(v)),
        Err(e) if tap::is_unread(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Why nami can't read a cask file as data, said short (`it has Ruby's `Dir``).
fn unread_why(text: &str, token: &str, here: &Platform) -> String {
    match tap::read(text, token, here) {
        Err(e) => e.to_string().replace("nami reads only a plain cask, and this one has ", "it has "),
        Ok(_) => String::new(),
    }
}

/// Whether `p` is a cask from someone's tap: `cask:owner/tap/token`.
pub fn is_tap_entry(p: &str) -> bool {
    token(split_approved(p).0).is_some_and(tap::is_tap)
}

/// The tap a listed entry is from, `owner/tap`.
pub fn tap_of(p: &str) -> Option<String> {
    token(split_approved(p).0).and_then(tap::parse).map(|t| t.name())
}

/// A tap's cask, as shown before it's installed.
#[derive(Debug, Clone)]
pub struct TapShown {
    /// What's said before the question.
    pub text: String,
    pub commit: String,
    /// What a yes carries (`approved`, `approved_file`).
    pub approved: String,
    /// nami installs it by running its file, `file`.
    pub runs_code: bool,
    pub file: String,
    /// What it does, a line each (for a cask from Homebrew's API; a tap's says them in `text`).
    pub effects: Vec<String>,
}

/// Before a tap's cask is first installed: what it is and does, read at `commit` (else the
/// tap's newest). Nobody reviewed it: its tap's owner is trusted from here, for casks nami reads
/// as data. One whose file runs is shown whole, and a yes is to that file.
pub fn show_tap(p: &str, commit: Option<&str>, system: bool) -> Result<TapShown> {
    let t = token(p).and_then(tap::parse).with_context(|| format!("{p} isn't a cask from a tap (cask:owner/tap/token)"))?;
    let commit = match commit {
        Some(c) => c.to_string(),
        None => tap::newest_commit(&t)?,
    };
    let file = tap::fetch(&t, &commit)?;
    shown_tap(p, &t, &commit, file, &Platform::here(), system)
}

fn shown_tap(p: &str, t: &tap::Tap, commit: &str, file: String, here: &Platform, system: bool) -> Result<TapShown> {
    let runs_code = read_tap(&file, &t.token, here).with_context(|| format!("nami can't install {p}: reading {}'s cask {} (at {}), nothing was changed", t.name(), t.token, &commit[..12]))?.is_none();
    let (text, approved) = if runs_code {
        (file_preview(p, t, commit, &file, here, system)?, approved_file(p, commit, &ruby::digest(&file)))
    } else {
        (tap_preview(p, t, commit, &file, here, system)?, approved(p, commit))
    };
    Ok(TapShown { text, commit: commit.to_string(), approved, runs_code, file, effects: Vec::new() })
}

/// The same, as `nami package show --json` says it (Settings' question): what it does, one by
/// one; for a cask whose file runs, its file and what a yes to it carries (`approved`), which
/// Settings installs at.
pub fn tap_shown_json(p: &str, s: &TapShown, system: bool) -> Result<crate::community::Shown> {
    use crate::effects::Effect;
    let t = token(p).and_then(tap::parse).with_context(|| format!("{p} isn't a cask from a tap (cask:owner/tap/token)"))?;
    let mut out = crate::community::Shown {
        address: p.to_string(),
        repo: format!("{}/{}", t.owner, t.repo),
        commit: s.commit.clone(),
        name: t.token.clone(),
        file: if system { crate::config::SYSTEM_FILE.into() } else { crate::config::USER_FILE.into() },
        as_root: system,
        ..Default::default()
    };
    out.effects.push(Effect::Source { address: format!("github.com/{}/{}", t.owner, t.repo), commit: s.commit.clone(), reviewed: false });
    if s.runs_code {
        out.effects.push(Effect::Setting { key: "runs".into(), text: "runs its cask file (Ruby from the tap) as you, without network access, to install it".into() });
        out.package_files.insert(format!("{}.rb", t.token), s.file.clone());
        out.approved = Some(s.approved.clone());
        return Ok(out);
    }
    let here = Platform::here();
    if let Some(v) = read_tap(&s.file, &t.token, &Platform::here())?
        && let Ok(c) = Cask::read(&v, &here)
        && let Ok(plan) = plan(&c, &here)
    {
        out.name = plan.name.clone();
        out.version = plan.version.clone();
        out.downloads.push(plan.url.clone());
        for e in effects(&plan, system) {
            out.effects.push(Effect::Setting { key: "cask".into(), text: e });
        }
    }
    Ok(out)
}

/// What's shown of a cask whose file runs: where it's from, what running it may do, and the
/// file itself, whole. Nothing of it runs before the yes, so what it installs is said as it's
/// installed.
fn file_preview(p: &str, t: &tap::Tap, commit: &str, file: &str, here: &Platform, system: bool) -> Result<String> {
    if system && !here.linux {
        bail!("{}", for_everyone(p));
    }
    let mut out = format!("{p}: a cask from the tap {}\n", t.name());
    out += &format!("  from github.com/{}/{} at {}, not reviewed by nami or Homebrew\n", t.owner, t.repo, &commit[..12]);
    out += &format!("  nami can't read it as data ({}), so it runs this file to install it: Ruby from the tap, with Homebrew's cask code.\n", unread_why(file, &t.token, here));
    if here.linux {
        out += "  It runs in a sandbox without network access, only to say what to download and put in place. It can't read or change anything on this computer, and its own steps don't run.\n";
    } else {
        out += "  It runs as you, without network access. It can change only its own download and apps before nami puts them in place. It can't read your home folder.\n";
        out += "  If it takes macOS's download mark off its apps or programs, macOS won't check them before they first run.\n";
    }
    out += &format!("  Its file ({} lines, sha256 {}):\n", file.lines().count(), &ruby::digest(file)[..16]);
    for l in file.lines() {
        out += &format!("    │{}{}\n", if l.is_empty() { "" } else { " " }, as_written(l));
    }
    Ok(out)
}

/// A line of someone's file as it is, for reading before a yes: what would move the cursor,
/// colour or turn the text around in a terminal, and so hide a part of it, is shown as `�`.
pub fn as_written(line: &str) -> String {
    line.replace(|c: char| (c.is_control() && c != '\t') || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'), "\u{fffd}")
}

/// What's shown of a cask from Homebrew's API that runs code as it's installed: what it is and
/// does, said plainly, and its steps (or its file), whole. Nothing of it runs before the yes.
fn api_preview(p: &str, v: &Value, runs: &ApiRuns, file: Option<&str>, plan: &Plan, system: bool) -> Result<String> {
    let sandboxed = file.is_some() || !plan.flights.is_empty();
    if system && sandboxed {
        bail!("{}", for_everyone(p));
    }
    let mut out = format!("{p}: {} {}, {FROM}\n", plan.name, plan.version);
    if let Some(d) = v.get("desc").and_then(Value::as_str).filter(|d| !d.trim().is_empty()) {
        out += &format!("  {d}\n");
    }
    match runs {
        ApiRuns::Steps { .. } => out += "  It runs steps as it's installed, shown here. A yes is to these steps: changed ones ask again.\n",
        ApiRuns::File { .. } => out += &format!("  It runs its cask file as it's installed (Ruby), from github.com/Homebrew/homebrew-cask at {}. A yes is to this file.\n", &api_commit(v)[..12]),
    }
    if sandboxed {
        out += "  What it runs runs as you, without network access. It can change only its own download and apps before nami puts them in place. It can't read your home folder.\n";
    }
    for e in effects(plan, system) {
        out += &format!("  {e}\n");
    }
    for n in &plan.notes {
        out += &format!("  {n}\n");
    }
    let (what, text) = match runs {
        ApiRuns::Steps { text, .. } => ("Its steps".to_string(), serde_json::from_str::<Value>(text).and_then(|j| serde_json::to_string_pretty(&j)).unwrap_or_else(|_| text.clone())),
        ApiRuns::File { sha, .. } => {
            let f = file.unwrap_or_default();
            (format!("Its file ({} lines, sha256 {})", f.lines().count(), &sha[..16.min(sha.len())]), f.to_string())
        }
    };
    out += &format!("  {what}:\n");
    for l in text.lines() {
        out += &format!("    │{}{}\n", if l.is_empty() { "" } else { " " }, as_written(l));
    }
    Ok(out)
}

/// Before a cask from Homebrew's API runs its steps or file, if they weren't said yes to: shown,
/// then a yes in a terminal (No by default), else refused with the command that says yes.
fn ask_api(p: &str, v: &Value, runs: &ApiRuns, file: Option<&str>, plan: &Plan, system: bool) -> Result<()> {
    use std::io::{IsTerminal, Write};
    let sha = match runs {
        ApiRuns::Steps { sha, .. } | ApiRuns::File { sha, .. } => sha,
    };
    let token = approved_file(p, &api_commit(v), sha);
    eprint!("{}", api_preview(p, v, runs, file, plan, system)?);
    let terminal = !crate::errors::json() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if !terminal {
        return Err(crate::errors::coded(crate::errors::Code::NeedsInput, format!("{p} runs {} as it's installed, and nobody said yes to {}; nothing was changed. Read {} above, then: nami install --yes {token}", runs_what(runs), them(runs), them(runs))));
    }
    eprint!("Run {} and install it? [y/N] ", if matches!(runs, ApiRuns::Steps { .. }) { "its steps" } else { "its file" });
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        bail!("{p} not installed; nothing was changed");
    }
    approve(p, token.rsplit_once(APPROVED).map(|(_, s)| s).unwrap_or_default());
    Ok(())
}

fn runs_what(runs: &ApiRuns) -> &'static str {
    if matches!(runs, ApiRuns::Steps { .. }) { "steps" } else { "its cask file" }
}

fn them(runs: &ApiRuns) -> &'static str {
    if matches!(runs, ApiRuns::Steps { .. }) { "them" } else { "it" }
}

/// A cask from Homebrew's API, before it's installed: what it is and does, and for one that
/// runs code as it's installed, what a yes carries. None: it runs nothing, so nothing's asked.
pub fn show_api(p: &str, system: bool) -> Result<Option<TapShown>> {
    let t = token(p).filter(|t| valid_token(t)).with_context(|| format!("{p} isn't one of Homebrew's casks"))?;
    let v = page(t)?;
    shown_api(p, &v, &Platform::here(), system)
}

fn shown_api(p: &str, v: &Value, here: &Platform, system: bool) -> Result<Option<TapShown>> {
    let t = token(p).unwrap_or(p);
    let Some(runs) = api_runs(v, here) else { return Ok(None) };
    let commit = api_commit(v);
    let (file, sha) = match &runs {
        ApiRuns::Steps { sha, .. } => (None, sha.clone()),
        ApiRuns::File { path, sha } => (Some(fetch_api_file(t, &commit, path, sha)?), sha.clone()),
    };
    let mut c = Cask::read(v, here)?;
    c.runs_code = true;
    let planned = plan(&c, here).map_err(|e| anyhow::anyhow!("{e}; nothing was changed"))?;
    let text = api_preview(p, v, &runs, file.as_deref(), &planned, system)?;
    let shown = match &runs {
        ApiRuns::Steps { text, .. } => serde_json::from_str::<Value>(text).and_then(|j| serde_json::to_string_pretty(&j)).unwrap_or_else(|_| text.clone()),
        ApiRuns::File { .. } => file.clone().unwrap_or_default(),
    };
    Ok(Some(TapShown { text, commit: commit.clone(), approved: approved_file(p, &commit, &sha), runs_code: true, file: shown, effects: effects(&planned, system) }))
}

/// The same, as `nami package show --json` says it: its steps (`steps.json`) or file shown,
/// and what a yes carries.
pub fn api_shown_json(p: &str, s: &TapShown, system: bool) -> crate::community::Shown {
    use crate::effects::Effect;
    let t = token(p).unwrap_or(p);
    let mut out = crate::community::Shown {
        address: p.to_string(),
        repo: "Homebrew/homebrew-cask".into(),
        commit: s.commit.clone(),
        name: t.to_string(),
        file: if system { crate::config::SYSTEM_FILE.into() } else { crate::config::USER_FILE.into() },
        as_root: system,
        approved: Some(s.approved.clone()),
        ..Default::default()
    };
    let is_file = s.file.trim_start().starts_with("cask ");
    out.effects.push(Effect::Setting { key: "runs".into(), text: if is_file { "runs its cask file (Ruby) as it's installed".into() } else { "runs the steps shown as it's installed".into() } });
    for e in &s.effects {
        out.effects.push(Effect::Setting { key: "cask".into(), text: e.clone() });
    }
    out.package_files.insert(if is_file { format!("{t}.rb") } else { "steps.json".into() }, s.file.clone());
    out
}

/// `nami install --yes cask:<token>` of one of Homebrew's casks that runs code as it's installed,
/// without the yes to it: shown and refused, with the command that says yes. One whose list
/// entry runs nothing (or with no list here) goes on: the install itself asks then. For
/// everyone (`system`): refused if what it runs runs in the sandbox, which is never root's.
pub fn refuse_unshown_api(given: &str, listed: bool, locked: Option<&str>, system: bool) -> Result<()> {
    let (p, carried) = split_approved(given);
    let yes = carried.and_then(Said::parse).is_some_and(|s| s.file.is_some()) || (listed && locked.is_some());
    if (yes && !system) || !token(p).and_then(find).is_some_and(|s| s.asks) {
        return Ok(());
    }
    let Some(s) = show_api(p, system)? else { return Ok(()) };
    if yes {
        return Ok(());
    }
    eprint!("{}", s.text);
    Err(crate::errors::coded_hint(
        crate::errors::Code::NeedsInput,
        format!("{p} runs {} as it's installed: --yes needs the yes to what's shown above; nothing was changed", if s.file.trim_start().starts_with("cask ") { "its cask file" } else { "steps" }),
        format!("Read it above, then: nami install --yes {}", s.approved),
    ))
}

/// Why a cask whose file runs isn't installed for everyone (`--system`, as root).
fn for_everyone(p: &str) -> String {
    format!("nami installs {p} by running its file, which it does only as you, never for everyone on this computer; nothing was changed. Install it as yours: nami install {p}")
}

/// Before a cask whose file wasn't said yes to runs: its file shown, then a yes in a terminal
/// (No by default), else refused with the command that says yes to exactly this file.
fn ask_file(p: &str, t: &tap::Tap, commit: &str, file: &str) -> Result<()> {
    use std::io::{IsTerminal, Write};
    let sha = ruby::digest(file);
    let token = approved_file(p, commit, &sha);
    eprint!("{}", file_preview(p, t, commit, file, &Platform::here(), false)?);
    let terminal = !crate::errors::json() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if !terminal {
        // (An apply's or upgrade's: its reason is all that's said, so the command is in it.)
        return Err(crate::errors::coded(crate::errors::Code::NeedsInput, format!("{p} is installed by running its file, and nobody said yes to this one; nothing was changed. Read it above, then: nami install --yes {token}")));
    }
    eprint!("Run its file and install it? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        bail!("{p} not installed; nothing was changed");
    }
    approve(p, token.rsplit_once(APPROVED).map(|(_, s)| s).unwrap_or_default());
    Ok(())
}

/// A cask whose file runs, not installed for want of a yes to that file (`yes`: `--yes`
/// without it), with the command that says yes to the file shown (`approved`).
pub fn file_refusal(p: &str, approved: &str, yes: bool) -> anyhow::Error {
    let why = if yes { ": --yes needs the commit and file shown above" } else { "" };
    crate::errors::coded_hint(
        crate::errors::Code::NeedsInput,
        format!("{p} is a cask from someone's tap that nami installs by running its file{why}; nothing was changed"),
        format!("Read its file above, then: nami install --yes {approved}"),
    )
}

/// `nami install --yes cask:owner/tap/token` without the file said yes to: a cask whose file
/// runs is shown and refused, with the command that says yes to it. One read as data goes on,
/// as does one listed already whose file nami.lock says yes to.
pub fn refuse_unshown(given: &str, listed: bool, locked: Option<&str>, system: bool) -> Result<()> {
    let (p, carried) = split_approved(given);
    let said = carried.and_then(Said::parse);
    // For everyone (as root): never, refused before anything changes.
    if system && !Platform::here().linux && (said.as_ref().is_some_and(|s| s.file.is_some()) || locked.is_some()) {
        bail!("{}", for_everyone(p));
    }
    if said.as_ref().is_some_and(|s| s.file.is_some()) || (listed && locked.is_some()) {
        return Ok(());
    }
    let t = token(p).and_then(tap::parse).with_context(|| format!("{p} isn't a cask from a tap (cask:owner/tap/token)"))?;
    let commit = match said {
        Some(s) => s.commit,
        None => tap::newest_commit(&t)?,
    };
    let file = tap::fetch(&t, &commit)?;
    if read_tap(&file, &t.token, &Platform::here())?.is_some() {
        return Ok(());
    }
    eprint!("{}", file_preview(p, &t, &commit, &file, &Platform::here(), system)?);
    Err(file_refusal(p, &approved_file(p, &commit, &ruby::digest(&file)), true))
}

/// What's shown of a tap's cask, read from its file at `commit`, before the question. A cask
/// nami can't read or install is refused here, saying why: nothing is asked.
fn tap_preview(p: &str, t: &tap::Tap, commit: &str, text: &str, here: &Platform, system: bool) -> Result<String> {
    let v = tap::read(text, &t.token, here).with_context(|| format!("nami can't install {p}: reading {}'s cask {} (at {}), nothing was changed", t.name(), t.token, &commit[..12]))?;
    let c = Cask::read(&v, here)?;
    let plan = plan(&c, here).map_err(|e| anyhow::anyhow!("{e} (the tap {}'s cask, at {}); nothing was changed", t.name(), &commit[..12]))?;
    let mut out = format!("{p}: {} {}, from the tap {}\n", plan.name, plan.version, t.name());
    if let Some(d) = c.desc.as_deref().filter(|d| !d.trim().is_empty()) {
        out += &format!("  {d}\n");
    }
    out += &format!("  from github.com/{}/{} at {}, not reviewed by nami or Homebrew\n", t.owner, t.repo, &commit[..12]);
    out += &format!("  downloads from {}{}\n", plan.url.split('/').nth(2).unwrap_or_default(), if plan.sha256.is_none() { " (no checksum: its apps must be notarized by Apple)" } else { "" });
    for e in effects(&plan, system) {
        out += &format!("  {e}\n");
    }
    for n in &plan.notes {
        out += &format!("  {n}\n");
    }
    Ok(out)
}

/// Whether one of the cask's apps runs from nami Apps: that copy is what Spotlight and the
/// Dock open.
fn is_open(s: &Summary, folder: &Path) -> bool {
    s.apps.iter().any(|a| crate::mac_apps::is_open(&folder.join(a)))
}

#[derive(Debug, PartialEq)]
enum Keep {
    As,
    UpdatesItself,
    Open,
    /// Its newer one runs an installer as root: not without someone to ask.
    AsksFirst,
    Newer,
}

/// `open` is asked only when it matters.
fn kept(version: &str, newest: Option<&Summary>, upgrade: Upgrade, open: impl FnOnce() -> bool) -> Keep {
    match newest {
        _ if upgrade == Upgrade::No => Keep::As,
        None => Keep::As,
        Some(s) if s.version == version || s.refusal.is_some() => Keep::As,
        Some(s) if s.auto_updates => Keep::UpdatesItself,
        Some(_) if upgrade == Upgrade::NewestClosed && open() => Keep::Open,
        Some(_) => Keep::Newer,
    }
}

pub fn entries(wanted: &[Wanted], old: &crate::lock::Lock) -> Vec<Entry> {
    wanted.iter().map(|w| match old.packages.get(&w.listed).filter(|l| l.name.starts_with(PREFIX)) {
        Some(l) => Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() },
        None => Entry { attr: w.listed.clone(), name: entry_name(&w.token, find(&w.token).map(|s| s.version.as_str()).unwrap_or("newest")), paths: Vec::new() },
    }).collect()
}

fn work_dir() -> Result<PathBuf> {
    cache_dir().context("no home folder to download into")
}

/// A cask that runs code as it's installed, as said yes to: a file (a tap's, or Homebrew's for
/// Ruby blocks) or Homebrew's steps, its sha256 (what nami.lock keeps), and what runs it (none
/// when nami does all its steps itself).
struct Code {
    tools: Option<ruby::Tools>,
    file: Option<String>,
    sha: String,
}

impl Code {
    fn lock_input(&self) -> String {
        format!("{}{}", if self.file.is_some() { CASK_FILE } else { CASK_STEPS }, self.sha)
    }
}

/// A cask from Homebrew's API, with what it runs as it's installed said yes to first (`api_runs`):
/// its steps, or its file from Homebrew/homebrew-cask. `locked`: nami.lock's sha256 of them.
fn install_api(store: &crate::store::Store, w: &Wanted, system: bool, locked: Option<&str>) -> Result<Installed> {
    let v = page(&w.token)?;
    let here = Platform::here();
    let Some(runs) = api_runs(&v, &here) else { return install_from(store, w, system, v, None, None) };
    let p = format!("{PREFIX}{}", w.token);
    let commit = api_commit(&v);
    let (file, sha) = match &runs {
        ApiRuns::Steps { sha, .. } => (None, sha.clone()),
        ApiRuns::File { path, sha } => (Some(fetch_api_file(&w.token, &commit, path, sha)?), sha.clone()),
    };
    // Refused before anything's asked, by name.
    let mut c = Cask::read(&v, &here)?;
    c.runs_code = true;
    let planned = plan(&c, &here).map_err(|e| anyhow::anyhow!("{e}; nothing was changed"))?;
    let sandboxed = file.is_some() || !planned.flights.is_empty();
    let said = approved_said(&w.token).is_some_and(|s| s.file.as_deref().is_some_and(|d| sha.starts_with(d))) || locked.is_some_and(|l| l.eq_ignore_ascii_case(&sha));
    if !said {
        if sandboxed {
            ruby::as_person().map_err(|e| anyhow::anyhow!("{e}; nothing was changed"))?;
        }
        ask_api(&p, &v, &runs, file.as_deref(), &planned, system)?;
    }
    let tools = if sandboxed {
        ruby::as_person()?;
        Some(ruby::tools()?)
    } else {
        None
    };
    install_from(store, w, system, v, None, Some(Code { tools, file, sha }))
}

/// `locked`: the sha256 of the cask file (or steps) nami.lock says yes to (`locked_file`).
fn install_one(store: &crate::store::Store, w: &Wanted, system: bool, commit: Option<&str>, locked: Option<&str>) -> Result<Installed> {
    let Some(t) = tap::parse(&w.token) else {
        ensure!(valid_token(&w.token), "{:?} isn't a cask's name", w.token);
        return install_api(store, w, system, locked);
    };
    let commit = match commit {
        Some(c) => c.to_string(),
        None => tap::newest_commit(&t)?,
    };
    let file = tap::fetch(&t, &commit)?;
    let at = || format!("reading {}'s cask {} (at {})", t.name(), t.token, &commit[..12]);
    if let Some(v) = read_tap(&file, &t.token, &Platform::here()).with_context(at)? {
        return install_from(store, w, system, v, Some(commit), None);
    }
    // nami can't read it as data: its file runs, once it's said yes to, as you.
    let p = format!("{PREFIX}{}", w.token);
    let sha = ruby::digest(&file);
    let linux = Platform::here().linux;
    if !file_said_yes(&w.token, &commit, &sha, locked) {
        if !linux {
            ruby::as_person().map_err(|e| anyhow::anyhow!("{e}; nothing was changed"))?;
        }
        ask_file(&p, &t, &commit, &file)?;
    }
    if linux {
        let v = on_linux::evaluate(store, &file, &t.token).with_context(at)?;
        return install_from(store, w, system, v, Some(commit), Some(Code { tools: None, file: Some(file), sha }));
    }
    ruby::as_person()?;
    let tools = ruby::tools()?;
    let dir = work_dir()?.join(format!("{}-{}", store_name(&w.token, "file"), std::process::id()));
    let _ = crate::store::remove_tree(&dir);
    std::fs::create_dir_all(&dir)?;
    let v = ruby::evaluate(&tools, &file, &t.token, &dir).with_context(at);
    let _ = crate::store::remove_tree(&dir);
    install_from(store, w, system, v?, Some(commit), Some(Code { tools: Some(tools), file: Some(file), sha }))
}

/// Installs the cask `v` defines (Homebrew's, a tap's at `rev`, or one kept); `code`: a tap's
/// cask file that runs, whose preflight and postflight run here too.
fn install_from(store: &crate::store::Store, w: &Wanted, system: bool, v: Value, rev: Option<String>, code: Option<Code>) -> Result<Installed> {
    let here = Platform::here();
    if here.linux {
        return on_linux::install(store, w, system, v, rev, code.map(|c| c.sha));
    }
    let mut cask = Cask::read(&v, &here)?;
    cask.runs_code = code.is_some();
    let mut plan = plan(&cask, &here).map_err(anyhow::Error::msg)?;
    if let Some(c) = &code {
        crate::say!("{}: {} {}, {}:", w.listed, plan.name, plan.version, if c.file.is_some() { "from its file" } else { "with its steps" });
        for e in effects(&plan, system) {
            crate::say!("  {e}");
        }
    }
    // A tap's cask is named by its whole address, so it's never taken for Homebrew's own.
    plan.token = w.token.clone();
    if let Some(why) = &w.why {
        crate::say!("{}: {} {FROM} ({why})", w.listed, plan.name);
    }
    for n in &plan.notes {
        crate::say!("warning: {n}");
    }
    let folder = crate::mac_apps::folder(system, store.root()).context("no home folder for nami Apps")?;
    let work = work_dir()?.join(format!("{}-{}", store_name(&plan.token, "work"), std::process::id()));
    if work.symlink_metadata().is_ok() {
        crate::store::remove_tree(&work)?;
    }
    std::fs::create_dir_all(&work).with_context(|| format!("can't make {}", work.display()))?;
    let mut downloaded = None;
    let made = (|| -> Result<String> {
        let (file, sha) = download(&plan, &work.join("download"))?;
        downloaded = Some(sha);
        let unpacked = work.join("unpacked");
        // An installer package downloaded as it is: it's the download's one file.
        if kind_of(&file)? == Kind::Pkg && let [pkg] = plan.pkgs.as_slice() && !pkg.contains('/') {
            std::fs::create_dir_all(&unpacked)?;
            std::fs::rename(&file, unpacked.join(pkg))?;
        } else {
            unpack(&file, &unpacked, &work)?;
            let _ = std::fs::remove_file(&file);
        }
        let root = match &plan.nested {
            Some(n) => {
                let inner = work.join("nested");
                unpack(&unpacked.join(n), &inner, &work).with_context(|| format!("unpacking {n}, in {}'s download", plan.name))?;
                inner
            }
            None => unpacked,
        };
        let root = inner_disk_image(&plan, root, &work)?;
        let stage = work.join("stage");
        // A cask that runs code (a file, or Homebrew's steps): its preflight on the download, its postflight on the
        // download and apps once they're staged, before anything is kept (ruby.rs). It can
        // change only those. What the postflight takes macOS's download mark off stays so.
        let flight = |phase: ruby::Phase, staged: &Path| -> Result<bool> {
            let Some(c) = &code else { return Ok(false) };
            if !plan.flights.iter().any(|f| f.starts_with(phase.word())) {
                return Ok(false);
            }
            std::fs::create_dir_all(stage.join("Applications"))?;
            let tools = c.tools.as_ref().context("nothing to run its steps with")?;
            let apps = stage.join("Applications");
            let ran = match &c.file {
                Some(file) => ruby::run_phase(tools, file, file_token(&plan.token), phase, staged, &apps, &work),
                None => {
                    let list: Vec<Value> = plan.steps.iter().filter(|(k, _)| k.starts_with(phase.word())).flat_map(|(_, l)| l.clone()).collect();
                    ruby::run_steps(tools, &ruby::StepsContext { name: plan.name.clone(), token: file_token(&plan.token).to_string(), version: plan.version.clone() }, phase, &list, staged, &apps, &work)
                }
            };
            ran.with_context(|| format!("{} wasn't installed", plan.name))?;
            Ok(true)
        };
        // nami's own steps (steps.rs): before, then after it's installed (after its installer runs).
        let own = |after: bool| -> Result<()> {
            for (_, o) in plan.own.iter().filter(|(a, _)| *a == after) {
                match o {
                    steps::Own::Say(m) => crate::say!("{}: {m}", plan.name),
                    steps::Own::Quit { app, attempts, must, failure } => {
                        if let Err(why) = steps::quit_app(app, *attempts) {
                            if *must {
                                bail!("{} wasn't installed: {why}, and its cask needs it quit{}", plan.name, if plan.pkgs.is_empty() { "" } else { " (its installer ran already)" });
                            }
                            crate::say!("warning: {}", failure.clone().unwrap_or(why));
                        }
                    }
                }
            }
            Ok(())
        };
        own(false)?;
        flight(ruby::Phase::Preflight, &root)?;
        stage_apps(&plan, &root, &stage, &folder)?;
        let posts = code.is_some() && plan.flights.iter().any(|f| f.starts_with("postflight"));
        let marked = if posts { mark_for_postflight(&stage.join("Applications"), &plan) } else { Vec::new() };
        if flight(ruby::Phase::Postflight, &if plan.keeps_files() { stage.join("Applications").join(FILES) } else { root.clone() })? {
            unmarked_by_postflight(&stage.join("Applications"), &marked, &plan.name)?;
        } else if code.is_some() {
            let _ = crate::store::remove_tree(&stage.join("Applications").join(NOT_QUARANTINED));
        }
        let bundles = bundles_of(&plan, &stage.join("Applications"));
        for b in &bundles {
            check(&plan, b)?;
        }
        // Gatekeeper stops an app on its first open unless its signature holds: note which hold
        // before nami copies them, to catch a copy that breaks one.
        let signed: Vec<bool> = bundles.iter().map(|b| !crate::index::MAC || codesign_verify(b).is_ok()).collect();
        let name = store_name(&plan.token, &plan.version);
        let kept = keep_apps(store, &stage.join("Applications"), &name, &work)?;
        link_apps(&plan, &stage, &kept)?;
        // An installer package runs from nami's kept copy, which only root can change: what's
        // shown is what runs.
        let mut records = Vec::new();
        for p in &plan.pkgs {
            records.push(run_pkg(&plan, &w.listed, &kept.join(FILES).join(p), &work, system)?);
        }
        own(true)?;
        if !records.is_empty() {
            let dir = stage.join(pkg::RECORDS);
            std::fs::create_dir_all(&dir)?;
            let mut all = pkg::Record { cask: w.listed.clone(), receipts: Vec::new() };
            for r in records {
                all.receipts.extend(r.receipts);
            }
            std::fs::write(dir.join(pkg::record_name(&w.listed)), serde_json::to_vec_pretty(&all)?)?;
        }
        let path = store.add_path(&stage, &name)?;
        if crate::index::MAC {
            for (b, signed) in bundles.iter().zip(&signed) {
                let rel = b.strip_prefix(stage.join("Applications")).unwrap_or(b);
                match codesign_verify(&kept.join(rel)) {
                    Ok(()) => {}
                    // nami's copy lost what the developer's had: macOS would refuse it.
                    Err(why) if *signed => bail!("{}'s signature didn't hold in nami's copy ({why}), so it isn't installed. Please tell us: nami report", plan.name),
                    Err(_) => crate::say!(
                        "{} isn't signed in a way macOS accepts, so macOS stops it the first time it opens. To open it anyway: System Settings › Privacy & Security, then Open Anyway.",
                        plan.name
                    ),
                }
            }
        }
        Ok(path)
    })();
    // What it was made from, for nami.lock and the keep: the download, and the cask as it was.
    let mut downloads = Vec::new();
    if let (Ok(_), Some(sha)) = (&made, downloaded) {
        downloads.push(crate::lock::Download { url: plan.url.clone(), sha256: sha });
        downloads.extend(keep_definition(&plan, &v, &work));
    }
    let _ = crate::store::remove_tree(&work);
    let path = made?;
    let name = entry_name(&plan.token, &plan.version);
    let entry = Entry { attr: w.listed.clone(), name: name.clone(), paths: vec![path.clone()] };
    // The file said yes to, so an apply with this nami.lock (here or on another Mac) runs it again.
    let inputs = code.map(|c| vec![c.lock_input()]).unwrap_or_default();
    Ok(Installed { entry, lock: crate::lock::Locked { name, paths: vec![path], rev, inputs }, downloads })
}

/// The cask as it was installed, for the keep, and how nami.lock names it: Homebrew's has only
/// its newest.
fn keep_definition(plan: &Plan, v: &Value, work: &Path) -> Option<crate::lock::Download> {
    let (json, text) = (work.join("cask.json"), serde_json::to_vec(v).ok()?);
    std::fs::write(&json, &text).ok()?;
    let sha = crate::catalog::sha256_hex(&text);
    let of = cask_json_of(&plan.token, &plan.version);
    crate::keep::keep_file(&json, &sha, &of, "cask-json", &format!("{}.json", plan.token));
    Some(crate::lock::Download { url: of, sha256: sha })
}

/// The cask's own token, in a tap's `owner/tap/token`: its file's name.
fn file_token(t: &str) -> &str {
    t.rsplit('/').next().unwrap_or(t)
}

/// The apps a staged cask has: each app, and each app at a suite's top.
fn bundles_of(plan: &Plan, apps: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = plan.apps.iter().map(|a| apps.join(&a.target)).collect();
    for s in &plan.suites {
        let mut inner: Vec<PathBuf> = std::fs::read_dir(apps.join(&s.target)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "app") && p.symlink_metadata().is_ok_and(|m| m.is_dir())).collect();
        inner.sort();
        out.extend(inner);
    }
    out
}

/// An installer package: checked by Gatekeeper, shown, asked about, then run as root.
fn run_pkg(plan: &Plan, cask: &str, pkg: &Path, work: &Path, system: bool) -> Result<pkg::Record> {
    let root = crate::profile::is_root();
    let verdict = assess_as(pkg, "install");
    let notarized = verdict == Verdict::Notarized;
    match (&verdict, plan.sha256.is_some()) {
        (Verdict::Notarized, _) | (Verdict::Accepted(_), true) => {}
        (Verdict::Accepted(s), false) => bail!("{}'s installer package isn't notarized by Apple (Gatekeeper: {s}), and the cask has no checksum; it runs as root, so nami doesn't run it", plan.name),
        (Verdict::Rejected(why), _) => bail!("Gatekeeper doesn't accept {}'s installer package ({why}); it runs as root, so nami doesn't run it", plan.name),
    }
    let shown = pkg::expand(pkg, &work.join("pkg-expanded")).unwrap_or_default();
    let signer = pkg::check_signature(pkg);
    if system && !root {
        crate::say!("(For everyone's apps, the installer runs as it would for anyone.)");
    }
    pkg::ask(&pkg::question(&plan.name, pkg, signer.as_deref(), notarized, &shown, root), cask)?;
    pkg::run(cask, pkg, &shown, root)
}

/// Some zips hold a disk image the cask doesn't mention (Homebrew opens it anyway): when the
/// cask's apps aren't in what was unpacked but one disk image is, use that image's files.
fn inner_disk_image(plan: &Plan, root: PathBuf, work: &Path) -> Result<PathBuf> {
    if plan.sources().all(|s| root.join(s).symlink_metadata().is_ok()) {
        return Ok(root);
    }
    let images = disk_images_in(&root);
    let [image] = images.as_slice() else { return Ok(root) };
    let inner = work.join("inner");
    unpack(image, &inner, work).with_context(|| format!("opening {}, in {}'s download", image.file_name().unwrap_or_default().to_string_lossy(), plan.name))?;
    Ok(inner)
}

fn disk_images_in(root: &Path) -> Vec<PathBuf> {
    let is_dmg = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dmg")) && p.is_file();
    let mut found = Vec::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path();
        if is_dmg(&p) {
            found.push(p);
        } else if p.is_dir() && !p.extension().is_some_and(|e| e == "app") && p.file_name().is_some_and(|n| n != "__MACOSX") {
            found.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_dmg(p)));
        }
    }
    found
}

/// The cask's download, and its sha256: your keep's copy when it has one, else from its address
/// (and then kept).
fn download(plan: &Plan, dest: &Path) -> Result<(PathBuf, String)> {
    if let Some(sha) = &plan.sha256
        && crate::keep::take_kept(sha, dest).is_some() {
            crate::say!("{} {}, from your keep", plan.name, plan.version);
            return Ok((dest.to_path_buf(), sha.clone()));
        }
    let mut req = http().get(&plan.url);
    for (k, v) in &plan.headers {
        req = req.set(k, v);
    }
    let answer = req.call().map_err(|e| match e {
        crate::net::Error::Status(code, _) => anyhow::anyhow!("{}'s download answered {code} ({})", plan.name, plan.url),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't download {} ({t})", plan.name),
    })?;
    // Without a checksum the download is only trusted through Gatekeeper, so it must come over
    // https.
    if plan.sha256.is_none() {
        ensure!(answer.get_url().starts_with("https://"), "{}'s download went to an address that isn't https ({}), and the cask has no checksum", plan.name, answer.get_url());
    }
    let host = answer.get_url().split('/').nth(2).unwrap_or_default().to_string();
    let size = answer.header("Content-Length").and_then(|l| l.parse::<u64>().ok());
    let shown = size.map(|s| format!(", {}", crate::tell::size(s))).unwrap_or_default();
    // Not a `…` line: those are for a terminal, and this is said in a pipe too.
    crate::say!("Downloading {} {} from {host}{shown}", plan.name, plan.version);
    let mut file = std::io::BufWriter::new(std::fs::File::create(dest).with_context(|| format!("can't write {}", dest.display()))?);
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    let mut reader = answer.into_reader().take(MAX_DOWNLOAD);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf).with_context(|| format!("downloading {}", plan.name))?;
        if n == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &buf[..n]);
        file.write_all(&buf[..n])?;
    }
    file.flush()?;
    let got: String = sha2::Digest::finalize(hasher).iter().map(|b| format!("{b:02x}")).collect();
    if let Some(want) = &plan.sha256 {
        ensure!(got == *want, "{}'s download isn't what Homebrew's cask says it is (its sha256 is {got}, the cask's {want}), so nami didn't install it", plan.name);
    }
    crate::keep::keep_file(dest, &got, &plan.url, "cask", &plan.name);
    Ok((dest.to_path_buf(), got))
}

#[derive(Debug, PartialEq)]
enum Kind {
    Zip,
    Tar,
    Dmg,
    Pkg,
    Other,
}

fn kind_of(file: &Path) -> Result<Kind> {
    let mut f = std::fs::File::open(file).with_context(|| format!("reading {}", file.display()))?;
    let mut head = [0u8; 512];
    let n = f.read(&mut head)?;
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Ok(Kind::Zip);
    }
    if head.starts_with(b"xar!") {
        return Ok(Kind::Pkg);
    }
    // A disk image has its `koly` trailer in the last 512 bytes. Check it first: its first bytes
    // are a compressed block (bzip2's `BZh` in Chrome's), which would look like a tar.
    use std::io::{Seek, SeekFrom};
    let len = f.metadata()?.len();
    if len >= 512 {
        f.seek(SeekFrom::Start(len - 512))?;
        let mut tail = [0u8; 4];
        f.read_exact(&mut tail)?;
        if &tail == b"koly" {
            return Ok(Kind::Dmg);
        }
    }
    if head.starts_with(&[0x1f, 0x8b]) || head.starts_with(b"BZh") || head.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) || head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) || head.get(257..262) == Some(b"ustar") {
        return Ok(Kind::Tar);
    }
    Ok(Kind::Other)
}

/// On a Mac with Finder's tools (`ditto`, `tar`, `hdiutil`); elsewhere, in tests, by nami's own.
fn unpack(file: &Path, dest: &Path, work: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let kind = kind_of(file)?;
    let run = |cmd: &mut Command, what: &str| -> Result<()> {
        let out = cmd.stdin(Stdio::null()).output().with_context(|| format!("running {what}"))?;
        ensure!(out.status.success(), "{what} couldn't unpack it: {}", String::from_utf8_lossy(&out.stderr).trim());
        Ok(())
    };
    match kind {
        Kind::Zip if crate::index::MAC => run(Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(file).arg(dest), "ditto"),
        Kind::Tar if crate::index::MAC => run(Command::new("/usr/bin/tar").arg("-xf").arg(file).arg("-C").arg(dest), "tar"),
        Kind::Zip | Kind::Tar => crate::archive::unpack_bytes(&std::fs::read(file)?, dest, false),
        Kind::Dmg if crate::index::MAC => from_disk_image(file, dest, work),
        Kind::Dmg => bail!("a disk image is unpacked on a Mac"),
        Kind::Pkg => bail!("the download is an installer package (.pkg), and the cask doesn't say to run it"),
        Kind::Other => bail!("the download isn't a zip, a tar or a disk image (.dmg), which is what nami unpacks"),
    }
}

/// A disk image's files, copied out. One that asks to agree to a licence is converted and
/// attached again, as Homebrew does.
fn from_disk_image(file: &Path, dest: &Path, work: &Path) -> Result<()> {
    let mounts = work.join("mnt");
    std::fs::create_dir_all(&mounts)?;
    let attach = |image: &Path| -> std::io::Result<std::process::Output> {
        let mut child = Command::new("/usr/bin/hdiutil")
            .args(["attach", "-plist", "-nobrowse", "-readonly", "-noautoopen", "-noverify", "-mountrandom"])
            .arg(&mounts)
            .arg(image)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // A licence's pager: quit it without agreeing, then convert.
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(b"qn\n");
        }
        child.wait_with_output()
    };
    let mut out = attach(file).context("running hdiutil")?;
    if !out.status.success() {
        let cdr = work.join("image.cdr");
        let conv = Command::new("/usr/bin/hdiutil").args(["convert", "-quiet", "-format", "UDTO", "-o"]).arg(&cdr).arg(file).stdin(Stdio::null()).output().context("running hdiutil")?;
        ensure!(conv.status.success(), "hdiutil couldn't open the disk image: {}", String::from_utf8_lossy(&out.stderr).trim());
        out = attach(&cdr).context("running hdiutil")?;
        ensure!(out.status.success(), "hdiutil couldn't open the disk image: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let points = mount_points(&String::from_utf8_lossy(&out.stdout));
    ensure!(!points.is_empty(), "the disk image has nothing to open");
    let mut copied = Ok(());
    for p in &points {
        if copied.is_ok() {
            let o = Command::new("/usr/bin/ditto").arg(p).arg(dest).stdin(Stdio::null()).output().context("running ditto");
            copied = match o {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => Err(anyhow::anyhow!("couldn't copy from the disk image: {}", String::from_utf8_lossy(&o.stderr).trim())),
                Err(e) => Err(e),
            };
        }
    }
    for p in &points {
        let gone = Command::new("/usr/bin/hdiutil").arg("detach").arg(p).arg("-quiet").stdin(Stdio::null()).status().is_ok_and(|s| s.success());
        if !gone {
            let _ = Command::new("/usr/bin/hdiutil").arg("detach").arg(p).arg("-force").arg("-quiet").stdin(Stdio::null()).status();
        }
    }
    copied
}

fn mount_points(plist: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut rest = plist;
    while let Some(i) = rest.find("<key>mount-point</key>") {
        rest = &rest[i + "<key>mount-point</key>".len()..];
        let Some(open) = rest.find("<string>") else { break };
        let Some(close) = rest[open..].find("</string>") else { break };
        let p = &rest[open + "<string>".len()..open + close];
        out.push(PathBuf::from(p.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&apos;", "'").replace("&quot;", "\"")));
        rest = &rest[open + close..];
    }
    out
}

/// `rel` in `root`, through links only where they stay inside it: what a program, a font or an
/// installer package is in the download. None when it isn't there, or leads out.
fn within_download(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut at = PathBuf::new();
    let mut todo: std::collections::VecDeque<String> = Path::new(rel).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let mut hops = 0;
    while let Some(c) = todo.pop_front() {
        match c.as_str() {
            "." => continue,
            ".." => {
                if !at.pop() {
                    return None;
                }
                continue;
            }
            _ => {}
        }
        let next = at.join(&c);
        let meta = root.join(&next).symlink_metadata().ok()?;
        if !meta.file_type().is_symlink() {
            at = next;
            continue;
        }
        hops += 1;
        let target = std::fs::read_link(root.join(&next)).ok()?;
        if hops > 16 || target.is_absolute() {
            return None;
        }
        for c in target.components().rev() {
            todo.push_front(c.as_os_str().to_string_lossy().into_owned());
        }
    }
    (!at.as_os_str().is_empty()).then(|| root.join(at))
}

/// The store path's tree: the apps and suites in `Applications/`, and programs in `bin/` that
/// lead to the copies in nami Apps, so Terminal runs the same app Spotlight opens, updates
/// included. The rest of the download, when it has programs, fonts or installer packages, goes
/// beside the apps as `nami-files`, to be kept with them.
fn stage_apps(plan: &Plan, root: &Path, stage: &Path, folder: &Path) -> Result<()> {
    let apps = stage.join("Applications");
    std::fs::create_dir_all(&apps)?;
    for a in plan.apps.iter().chain(&plan.suites) {
        let from = root.join(&a.source);
        let found = from.symlink_metadata().is_ok_and(|m| m.is_dir());
        ensure!(found, "{}'s download has no {}", plan.name, a.source);
        let to = apps.join(&a.target);
        ensure!(to.symlink_metadata().is_err(), "{} has two apps named {}", plan.name, a.target);
        std::fs::rename(&from, &to).with_context(|| format!("moving {}", a.source))?;
    }
    if plan.keeps_files() {
        for p in plan.programs.iter().filter(|p| !p.system) {
            let found = within_download(root, &p.source).filter(|f| f.is_file());
            ensure!(found.is_some(), "{}'s download has no program {} (or it leads out of the download)", plan.name, p.source);
            // A program runs, whatever its archive said (Homebrew makes it so too). Its folder
            // is read-only once kept, so it's now.
            if let Some(f) = found {
                use std::os::unix::fs::PermissionsExt;
                let mode = f.metadata()?.permissions().mode();
                if mode & 0o111 != 0o111 {
                    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode | 0o555))?;
                }
            }
        }
        // A font and an installer package are files of their own, not links.
        for f in plan.fonts.iter().chain(&plan.pkgs) {
            let found = within_download(root, f).is_some_and(|at| at == root.join(f.trim_start_matches("./")) && at.symlink_metadata().is_ok_and(|m| m.is_file()));
            ensure!(found, "{}'s download has no {f}", plan.name);
        }
        std::fs::rename(root, apps.join(FILES)).context("keeping the rest of the download")?;
    }
    if plan.links.is_empty() {
        return Ok(());
    }
    let bin = stage.join("bin");
    std::fs::create_dir_all(&bin)?;
    for l in &plan.links {
        if !apps.join(&l.app).join(&l.rest).exists() {
            crate::say!("warning: {} has no {} in {}, so there's no {} command", plan.name, l.rest, l.app, l.name);
            continue;
        }
        let there = folder.join(&l.app).join(&l.rest);
        match &l.wrapper {
            // (Its words are as written: a file of the download isn't kept beside an app, `plan`.)
            Some(w) => write_script(&bin.join(&l.name), &wrapper_script(&there.display().to_string(), w, Path::new("/")))?,
            None => std::os::unix::fs::symlink(&there, bin.join(&l.name))?,
        }
    }
    Ok(())
}

// ---------- Where a cask's apps are kept: on the Mac's own volume ----------
//
// /nix is its own APFS volume, and APFS clones only within one, so an app kept in the store and
// copied into nami Apps would take its size twice. So the apps live in
// /Library/Application Support/nami/casks/ on the Data volume, nami Apps has clones of them, and
// the store path only links to them. `nami gc` takes the folders nothing links to (`sweep`).

pub const DIR: &str = "Library/Application Support/nami/casks";

pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

/// Puts the apps into nami's casks folder: directly as root, else through the daemon (the folder
/// is root's). The folder name has the archive's hash, so other contents get another folder.
fn keep_apps(store: &crate::store::Store, apps: &Path, name: &str, work: &Path) -> Result<PathBuf> {
    // (nami's own file: whatever a cask's file left under its name isn't kept.)
    let _ = crate::store::remove_tree(&apps.join(SIGNATURES));
    let signatures = take_signatures(apps)?;
    if !signatures.is_empty() {
        std::fs::write(apps.join(SIGNATURES), serde_json::to_vec(&signatures)?)?;
    }
    let nar = work.join("apps.nar");
    let mut w = crate::nar::HashingWriter::new(std::io::BufWriter::new(std::fs::File::create(&nar)?));
    crate::nar::dump(apps, &mut w).with_context(|| format!("archiving {}", apps.display()))?;
    w.flush()?;
    let hash = w.finish();
    let kept = match store.daemon() {
        Some(socket) => crate::daemon::client::add_cask(socket, &nar, name).map(PathBuf::from),
        None => add_folder(store.root(), &nar, &hash, name),
    };
    let _ = std::fs::remove_file(&nar);
    kept
}

/// macOS keeps some signatures beside a file as `com.apple.cs.*` xattrs (VLC's plug-in .jar,
/// Slack's sounds). A nar has no room for them, and without them macOS calls the app unsigned,
/// so they go in a file of their own at the archive's top, put back as it's unpacked.
const SIGNATURES: &str = ".nami-signatures";
const SIGNATURE_PREFIX: &str = "com.apple.cs.";
/// The most a signature may be, and all of an app's together.
const SIGNATURE_MAX: usize = 1 << 20;
const SIGNATURES_MAX: usize = 64 << 20;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Signature {
    path: String,
    name: String,
    /// base64.
    value: String,
}

fn take_signatures(apps: &Path) -> Result<Vec<Signature>> {
    // (Only a Mac's code below adds to it: on Linux it stays empty, so `mut` is a Mac's.)
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut found = Vec::new();
    #[cfg(target_os = "macos")]
    {
        use base64::Engine;
        let mut todo = vec![apps.to_path_buf()];
        while let Some(p) = todo.pop() {
            let meta = std::fs::symlink_metadata(&p)?;
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                for e in std::fs::read_dir(&p)? {
                    todo.push(e?.path());
                }
            }
            if p == apps {
                continue;
            }
            let rel = p.strip_prefix(apps)?.to_string_lossy().into_owned();
            for name in xattr_names(&p)? {
                if name.starts_with(SIGNATURE_PREFIX) {
                    let value = xattr_get(&p, &name)?;
                    found.push(Signature { path: rel.clone(), name, value: base64::engine::general_purpose::STANDARD.encode(value) });
                }
            }
        }
    }
    let _ = apps;
    Ok(found)
}

/// Where a signature goes: inside `folder`, not through a link, a signature's name, and not too
/// big. The daemon puts them back as root, from a user's archive.
fn signature_place(folder: &Path, s: &Signature, total: &mut usize) -> Result<(PathBuf, String, Vec<u8>)> {
    use base64::Engine;
    let rel = Path::new(&s.path);
    ensure!(!s.path.is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_))), "a signature's path isn't inside the app: {:?}", s.path);
    ensure!(s.name.starts_with(SIGNATURE_PREFIX) && s.name.len() <= 127 && !s.name.contains('\0') && !s.name.contains('/'), "not a signature: {:?}", s.name);
    let value = base64::engine::general_purpose::STANDARD.decode(&s.value).context("a signature's value isn't base64")?;
    ensure!(value.len() <= SIGNATURE_MAX, "a signature of {} bytes", value.len());
    *total += value.len();
    ensure!(*total <= SIGNATURES_MAX, "more signatures than an app has");
    let mut at = folder.to_path_buf();
    for c in rel.components() {
        at.push(c);
        let m = std::fs::symlink_metadata(&at).with_context(|| format!("a signature for {}, which isn't there", s.path))?;
        ensure!(!m.file_type().is_symlink(), "a signature for {}, through a link", s.path);
    }
    Ok((at, s.name.clone(), value))
}

fn put_signatures(folder: &Path) -> Result<()> {
    let file = folder.join(SIGNATURES);
    let Ok(text) = std::fs::read(&file) else { return Ok(()) };
    let _ = std::fs::remove_file(&file);
    let list: Vec<Signature> = serde_json::from_slice(&text).context("the app's signatures")?;
    let mut total = 0;
    for s in &list {
        let (at, name, value) = signature_place(folder, s, &mut total)?;
        #[cfg(target_os = "macos")]
        xattr_set(&at, &name, &value).with_context(|| format!("putting back {}'s signature", s.path))?;
        let _ = (&at, &name, &value);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn c_path(p: &Path) -> Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    Ok(std::ffi::CString::new(p.as_os_str().as_bytes())?)
}

#[cfg(target_os = "macos")]
fn xattr_names(p: &Path) -> Result<Vec<String>> {
    let c = c_path(p)?;
    // SAFETY: c is NUL-terminated; a null buffer of size 0 asks for the size alone.
    let n = unsafe { libc::listxattr(c.as_ptr(), std::ptr::null_mut(), 0, libc::XATTR_NOFOLLOW) };
    if n <= 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![0u8; n as usize];
    // SAFETY: buf is buf.len() bytes, which listxattr writes no more than.
    let n = unsafe { libc::listxattr(c.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), libc::XATTR_NOFOLLOW) };
    ensure!(n >= 0, "listing {}'s attributes: {}", p.display(), std::io::Error::last_os_error());
    buf.truncate(n as usize);
    Ok(buf.split(|&b| b == 0).filter(|n| !n.is_empty()).map(|n| String::from_utf8_lossy(n).into_owned()).collect())
}

#[cfg(target_os = "macos")]
fn xattr_get(p: &Path, name: &str) -> Result<Vec<u8>> {
    let (c, cn) = (c_path(p)?, std::ffi::CString::new(name)?);
    // SAFETY: both NUL-terminated; a null buffer of size 0 asks for the size alone.
    let n = unsafe { libc::getxattr(c.as_ptr(), cn.as_ptr(), std::ptr::null_mut(), 0, 0, libc::XATTR_NOFOLLOW) };
    ensure!(n >= 0, "reading {} of {}: {}", name, p.display(), std::io::Error::last_os_error());
    ensure!(n as usize <= SIGNATURE_MAX, "{} of {} is {} bytes", name, p.display(), n);
    let mut buf = vec![0u8; n as usize];
    // SAFETY: buf is buf.len() bytes, which getxattr writes no more than.
    let n = unsafe { libc::getxattr(c.as_ptr(), cn.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, libc::XATTR_NOFOLLOW) };
    ensure!(n >= 0, "reading {} of {}: {}", name, p.display(), std::io::Error::last_os_error());
    buf.truncate(n as usize);
    Ok(buf)
}

#[cfg(target_os = "macos")]
fn xattr_set(p: &Path, name: &str, value: &[u8]) -> Result<()> {
    let (c, cn) = (c_path(p)?, std::ffi::CString::new(name)?);
    // SAFETY: both NUL-terminated, and value is value.len() bytes.
    let rc = unsafe { libc::setxattr(c.as_ptr(), cn.as_ptr(), value.as_ptr().cast(), value.len(), 0, libc::XATTR_NOFOLLOW) };
    ensure!(rc == 0, "{}", std::io::Error::last_os_error());
    Ok(())
}

/// Every file in `dir`, marked as downloaded (`com.apple.quarantine`), as Homebrew marks what it
/// unpacks, but those in `except` (their paths in the kept folder, `not_quarantined`). Links
/// aren't followed.
fn quarantine_files(dir: &Path, except: &[PathBuf]) {
    #[cfg(target_os = "macos")]
    {
        let value = format!("{QUARANTINE_FLAGS};{:08x};nami;", now());
        let mut todo = vec![dir.to_path_buf()];
        let mut failed = 0;
        while let Some(p) = todo.pop() {
            let Ok(meta) = p.symlink_metadata() else { continue };
            if meta.is_dir() {
                todo.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()));
            } else if meta.is_file() && !except.contains(&p) && xattr_set(&p, "com.apple.quarantine", value.as_bytes()).is_err() {
                failed += 1;
            }
        }
        if failed > 0 {
            crate::say!("warning: couldn't mark {failed} of a cask's files as downloaded");
        }
    }
    let _ = (dir, except);
}

/// What a cask's postflight took `com.apple.quarantine` off, as Homebrew's casks do for an app
/// or program its developer didn't notarize: listed in its kept folder, a path a line, so nami
/// doesn't mark them as downloaded again (in nami Apps, or among its programs).
pub const NOT_QUARANTINED: &str = ".nami-not-quarantined";

/// Before a postflight: its apps and the rest of its download in `apps` (the staged
/// Applications), marked as downloaded, as nami marks its copies. What was marked.
fn mark_for_postflight(apps: &Path, plan: &Plan) -> Vec<PathBuf> {
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut marked = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let value = format!("{QUARANTINE_FLAGS};{:08x};nami;", now());
        let mut todo: Vec<PathBuf> = vec![apps.join(FILES)];
        for b in bundles_of(plan, apps) {
            if xattr_set(&b, "com.apple.quarantine", value.as_bytes()).is_ok() {
                marked.push(b);
            }
        }
        while let Some(p) = todo.pop() {
            let Ok(meta) = p.symlink_metadata() else { continue };
            if meta.is_dir() {
                todo.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()));
            } else if meta.is_file() && xattr_set(&p, "com.apple.quarantine", value.as_bytes()).is_ok() {
                marked.push(p);
            }
        }
    }
    let _ = (apps, plan);
    marked
}

/// After it: what it took the mark off, written to NOT_QUARANTINED in `apps` (by its path
/// there), and said. Nothing else of the postflight's choosing goes in that file.
fn unmarked_by_postflight(apps: &Path, marked: &[PathBuf], name: &str) -> Result<()> {
    let list = apps.join(NOT_QUARANTINED);
    let _ = crate::store::remove_tree(&list);
    #[cfg(target_os = "macos")]
    {
        let off: Vec<String> = marked
            .iter()
            .filter(|p| p.symlink_metadata().is_ok() && xattr_get(p.as_path(), "com.apple.quarantine").is_err())
            .filter_map(|p| p.strip_prefix(apps).ok().map(|r| r.to_string_lossy().into_owned()))
            .filter(|r| !r.contains('\n'))
            .collect();
        if !off.is_empty() {
            let (them, they) = if off.len() == 1 { ("it", "it runs") } else { ("them", "they run") };
            crate::say!("{name}'s postflight took macOS's download mark off {}: macOS won't check {them} before {they} the first time", crate::tell::and_list(&off));
            std::fs::write(&list, off.join("\n") + "\n")?;
        }
    }
    let _ = (marked, name);
    Ok(())
}

/// What a kept folder lists in NOT_QUARANTINED, as paths in it.
pub fn not_quarantined(kept: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(kept.join(NOT_QUARANTINED)) else { return Vec::new() };
    text.lines().filter(|l| inside(l)).map(|l| kept.join(l)).collect()
}

/// Unpacks an archive of a cask's apps into nami's casks folder, unless it's there. Read-only,
/// as the store is. The folder is named by the archive's whole hash: anyone may add one through
/// the daemon, so a folder that's there is reused only when it's the very same contents.
pub fn add_folder(root: &Path, nar: &Path, nar_hash: &str, name: &str) -> Result<PathBuf> {
    let token_version = name.strip_prefix("cask-").filter(|_| crate::store::valid_store_name(name)).with_context(|| format!("{name:?} isn't a cask's name"))?;
    let hash = nar_hash.trim_start_matches("sha256:");
    ensure!(hash.len() == 52 && hash.chars().all(|c| c.is_ascii_alphanumeric()), "a cask's archive without its hash");
    let dir = dir(root);
    std::fs::create_dir_all(&dir).with_context(|| format!("can't make {}", dir.display()))?;
    let folder = dir.join(format!("{token_version}-{hash}"));
    if folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Ok(folder);
    }
    let new = dir.join(format!(".new-{}-{token_version}", std::process::id()));
    if new.symlink_metadata().is_ok() {
        crate::store::remove_tree(&new)?;
    }
    crate::nar::unpack(&mut std::io::BufReader::new(std::fs::File::open(nar)?), &new).with_context(|| format!("unpacking into {}", new.display()))?;
    if let Err(e) = put_signatures(&new) {
        let _ = crate::store::remove_tree(&new);
        return Err(e);
    }
    // Its mtime is when it was kept, which `sweep` spares a while; an archive's has none.
    let _ = std::fs::File::open(&new).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    // A Mac refuses to move a folder its owner can't write to unless it's root's, so it's
    // writable while it's renamed.
    use std::os::unix::fs::PermissionsExt;
    let mode = |m: u32| std::fs::Permissions::from_mode(m);
    let _ = std::fs::set_permissions(&new, mode(0o755));
    // A cask's programs and the rest of its download are marked as downloaded, as its apps are in
    // nami Apps: Gatekeeper checks a program the first time it runs.
    quarantine_files(&new.join(FILES), &not_quarantined(&new));
    if let Err(e) = std::fs::rename(&new, &folder) {
        let _ = crate::store::remove_tree(&new);
        if !folder.is_dir() {
            return Err(e).with_context(|| format!("can't put {}", folder.display()));
        }
        return Ok(folder);
    }
    let _ = std::fs::set_permissions(&folder, mode(0o555));
    Ok(folder)
}

/// The store path's links to what's kept: its apps and suites, its programs (in `bin/`, so in
/// PATH) and its fonts (in `Library/Fonts/`, copied from there as the profile changes).
fn link_apps(plan: &Plan, stage: &Path, kept: &Path) -> Result<()> {
    let apps = stage.join("Applications");
    crate::store::remove_tree(&apps)?;
    std::fs::create_dir_all(&apps)?;
    for a in plan.apps.iter().chain(&plan.suites) {
        std::os::unix::fs::symlink(kept.join(&a.target), apps.join(&a.target))?;
    }
    let files = kept.join(FILES);
    if !plan.programs.is_empty() {
        let bin = stage.join("bin");
        std::fs::create_dir_all(&bin)?;
        for p in &plan.programs {
            let to = bin.join(&p.name);
            if to.symlink_metadata().is_ok() {
                crate::say!("warning: {} has two programs named {}; PATH has the first", plan.name, p.name);
                continue;
            }
            match &p.wrapper {
                Some(w) if p.system => write_script(&to, &wrapper_script(&p.source, w, &files))?,
                Some(w) => write_script(&to, &wrapper_script(&files.join(&p.source).display().to_string(), w, &files))?,
                None => std::os::unix::fs::symlink(files.join(&p.source), &to)?,
            }
        }
    }
    if !plan.fonts.is_empty() {
        let fonts = stage.join("Library/Fonts");
        std::fs::create_dir_all(&fonts)?;
        for f in &plan.fonts {
            std::os::unix::fs::symlink(files.join(f), fonts.join(file_name(f)))?;
        }
    }
    Ok(())
}

/// As a profile changes (a Mac's): its casks' fonts copied in, or taken away, and what an
/// installer package put in place removed once no cask of the profile has it. Never fails a change.
pub fn follow(store: &crate::store::Store, system: bool, packages: &[Entry]) {
    let dirs: Vec<PathBuf> = packages.iter().filter(|e| is_cask_entry(e)).flat_map(|e| e.paths.iter().map(|p| store.phys(p))).collect();
    let root = store.root();
    if let (Some(folder), Some(list)) = (crate::mac_apps::fonts_folder(system, root), crate::mac_apps::fonts_list(system, root))
        && let Err(e) = crate::mac_apps::sync_fonts(&folder, &list, &fonts_in(&dirs)) {
            crate::say!("warning: couldn't update the fonts in {}: {e:#}", folder.display());
        }
    if let Some(list) = pkgs_list(system, root) {
        pkg::sync(&list, &pkg::records_in(&dirs), crate::profile::is_root());
    }
}

/// The fonts of casks' store paths (on disk at `dirs`), by file name, and the kept file each is.
fn fonts_in(dirs: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for d in dirs {
        let mut names: Vec<_> = std::fs::read_dir(d.join("Library/Fonts")).into_iter().flatten().flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let name = e.file_name().to_string_lossy().into_owned();
            if out.iter().any(|(n, _)| *n == name) {
                crate::say!("warning: two casks have the font {name}; the first one's is used");
                continue;
            }
            let at = std::fs::read_link(e.path()).ok().filter(|t| t.is_absolute()).unwrap_or_else(|| e.path());
            out.push((name, at));
        }
    }
    out
}

/// Which installer packages' files are nami's to remove: a person's, or the computer's (in
/// nami's folder, layout.rs; /Library/Application Support/nami/pkgs.json before, a link now).
fn pkgs_list(system: bool, root: &Path) -> Option<PathBuf> {
    if system {
        let var = crate::migrate::var_dir(root);
        if !crate::layout::moved(&var) {
            return Some(root.join("Library/Application Support/nami/pkgs.json"));
        }
        let at = crate::layout::backend(&var, "homebrew");
        let _ = std::fs::create_dir_all(&at);
        return Some(at.join("pkgs.json"));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join("Library/Application Support/nami/pkgs.json"))
}

/// A new folder nothing links to yet, between keeping its apps and adding its store path, is
/// spared this long.
const SPARE_FOR: u64 = 3600;

/// Takes away the cask folders no kept store path links to. How many went, and their size.
pub fn sweep(store: &crate::store::Store) -> (usize, u64) {
    let dir = dir(store.root());
    let Ok(entries) = std::fs::read_dir(&dir) else { return (0, 0) };
    let mut live = std::collections::BTreeSet::new();
    for e in std::fs::read_dir(store.db_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(base) = name.strip_suffix(".json").filter(|b| b.contains("-cask-")) else { continue };
        // Its apps, programs and fonts link into its folder.
        for part in ["Applications", "bin", "Library/Fonts"] {
            let links = store.phys(&format!("{}/{base}/{part}", crate::store::STORE_DIR));
            for a in std::fs::read_dir(&links).into_iter().flatten().flatten() {
                if let Ok(to) = std::fs::read_link(a.path())
                    && let Some(folder) = to.strip_prefix(&dir).ok().and_then(|r| r.components().next()) {
                        live.insert(folder.as_os_str().to_os_string());
                    }
            }
        }
    }
    let (mut n, mut size) = (0, 0);
    for e in entries.flatten() {
        let young = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() < SPARE_FOR);
        if live.contains(&e.file_name()) || young {
            continue;
        }
        let bytes = size_of(&e.path());
        if crate::store::remove_tree(&e.path()).is_ok() {
            n += 1;
            size += bytes;
        }
    }
    (n, size)
}

fn size_of(p: &Path) -> u64 {
    match p.symlink_metadata() {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| size_of(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Notarized,
    Accepted(String),
    Rejected(String),
}

/// With a checksum any app is installed (macOS asks on first open, as for any download);
/// without one, only an app Gatekeeper accepts as notarized.
fn check(plan: &Plan, app: &Path) -> Result<()> {
    if !crate::index::MAC {
        return Ok(());
    }
    let verdict = assess(app);
    match (&verdict, plan.sha256.is_some()) {
        (Verdict::Notarized, _) => Ok(()),
        (_, false) => bail!(
            "Homebrew's cask of {} has no checksum (its developer's link always has the newest), so nami installs it only if Apple has notarized it, and Gatekeeper says: {}",
            plan.name,
            match verdict {
                Verdict::Accepted(s) => format!("accepted, from {s}, not notarized"),
                Verdict::Rejected(why) => why,
                Verdict::Notarized => unreachable!(),
            }
        ),
        (Verdict::Accepted(_), true) => Ok(()),
        (Verdict::Rejected(why), true) => {
            crate::say!("warning: Gatekeeper doesn't accept {} ({why}): macOS will block it the first time. To open it then: System Settings > Privacy & Security > Open Anyway.", plan.name);
            Ok(())
        }
    }
}

/// Gatekeeper's assessment. With Gatekeeper turned off, the same rule checked with codesign.
pub fn assess(app: &Path) -> Verdict {
    assess_as(app, "execute")
}

/// `install`: an installer package's.
fn assess_as(app: &Path, kind: &str) -> Verdict {
    let out = Command::new("/usr/sbin/spctl").args(["--assess", "--type", kind, "-vv"]).arg(app).stdin(Stdio::null()).output();
    let Ok(out) = out else { return Verdict::Rejected("spctl couldn't run".into()) };
    let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    read_assessment(out.status.success(), &text, app).unwrap_or_else(|| {
        let rule = "=notarized and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists";
        let o = Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", "-R", rule]).arg(app).stdin(Stdio::null()).output();
        match o {
            Ok(o) if o.status.success() => Verdict::Notarized,
            Ok(o) => Verdict::Rejected(format!("Gatekeeper is off, and codesign says: {}", last_line(&String::from_utf8_lossy(&o.stderr), app))),
            Err(_) => Verdict::Rejected("codesign couldn't run".into()),
        }
    })
}

/// None when Gatekeeper is off (`override=security disabled`).
fn read_assessment(ok: bool, text: &str, app: &Path) -> Option<Verdict> {
    if text.contains("override=security disabled") {
        return None;
    }
    let source = text.lines().find_map(|l| l.trim().strip_prefix("source=")).map(str::trim);
    Some(match (ok, source) {
        (true, Some("Notarized Developer ID")) => Verdict::Notarized,
        (true, s) => Verdict::Accepted(s.unwrap_or("an unknown source").to_string()),
        (false, _) => Verdict::Rejected(last_line(text, app)),
    })
}

fn last_line(text: &str, app: &Path) -> String {
    let at = format!("{}: ", app.display());
    let line = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("source=") && !l.starts_with("origin=")).last().unwrap_or("rejected");
    line.strip_prefix(&at).unwrap_or(line).to_string()
}

fn codesign_verify(app: &Path) -> std::result::Result<(), String> {
    let o = Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(app).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(last_line(&String::from_utf8_lossy(&o.stderr), app))
    }
}

// ---------- Icons ----------
//
// Homebrew's JSON has no icons. packaging/cask-icons.py makes them for every cask nami installs,
// and the signed Mac catalog names each one's sha256 (`ICONS_ENTRY`). The most installed come
// with `nami update`; the rest are fetched as each app is first shown. An installed cask outside
// the set uses its app's own icon, converted once with `sips`.

/// The catalog's entry that names the icons. It isn't a package (no outputs, `uncached`), so an
/// older nami reads it as such and leaves it be.
pub const ICONS_ENTRY: &str = "nami:cask-icons";

#[derive(Deserialize)]
struct IconSet {
    #[serde(default)]
    cask_icons: BTreeMap<String, String>,
    #[serde(default)]
    cask_icons_later: BTreeMap<String, String>,
    /// The Mac App Store's screenshots of the apps it sells: token -> their sha256s.
    #[serde(default)]
    cask_screenshots: BTreeMap<String, Vec<String>>,
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A name no cask could have, or a sha256 of another shape, is left out.
pub fn named_icons(entry: &[u8]) -> Vec<(String, String)> {
    let Ok(set) = serde_json::from_slice::<IconSet>(entry) else { return Vec::new() };
    set.cask_icons.into_iter().filter(|(t, sha)| valid_token(t) && is_sha256(sha)).map(|(t, sha)| (format!("{PREFIX}{t}"), sha)).collect()
}

pub fn named_screenshots(entry: &[u8], token: &str) -> Vec<String> {
    let Ok(mut set) = serde_json::from_slice::<IconSet>(entry) else { return Vec::new() };
    set.cask_screenshots.remove(token).unwrap_or_default().into_iter().filter(|s| is_sha256(s)).take(8).collect()
}

/// A cask's screenshots from the Mac App Store, among the catalog's objects. Each is kept only
/// if it has the sha256 the signed catalog names.
pub fn screenshots(index: &crate::index::Index, token: &str) -> Vec<String> {
    let Some(entry) = index.raw(ICONS_ENTRY) else { return Vec::new() };
    let shas = named_screenshots(entry, token);
    if shas.is_empty() {
        return Vec::new();
    }
    let Some(objects) = crate::index::objects_url(&crate::migrate::var_dir(&root())) else { return Vec::new() };
    shas.into_iter().map(|s| format!("{objects}/{s}")).collect()
}

pub fn named_later(entry: &[u8], tokens: &[&str]) -> BTreeMap<String, String> {
    let Ok(set) = serde_json::from_slice::<IconSet>(entry) else { return BTreeMap::new() };
    tokens.iter().filter(|t| valid_token(t)).filter_map(|t| set.cask_icons_later.get(*t).filter(|sha| is_sha256(sha)).map(|sha| (t.to_string(), sha.clone()))).collect()
}

/// The icons of `tokens` that don't come with `nami update`, fetched from the catalog's objects
/// and kept only if they match their sha256.
pub fn later_icons(index: &crate::index::Index, tokens: &[&str]) -> BTreeMap<String, PathBuf> {
    let Some(entry) = index.raw(ICONS_ENTRY) else { return BTreeMap::new() };
    let Some(dir) = cache_dir().map(|d| d.join("icons")) else { return BTreeMap::new() };
    later_icons_in(entry, tokens, || crate::index::objects_url(&crate::migrate::var_dir(&root())), &dir)
}

fn later_icons_in(entry: &[u8], tokens: &[&str], objects: impl FnOnce() -> Option<String>, dir: &Path) -> BTreeMap<String, PathBuf> {
    let named = named_later(entry, tokens);
    let file = |sha: &str| dir.join(format!("{sha}.png"));
    let missing: Vec<&String> = named.values().filter(|sha| !file(sha).is_file()).collect();
    if !missing.is_empty()
        && let Some(objects) = objects() {
            let _ = std::fs::create_dir_all(dir);
            fetch_objects(&objects, &missing, &file);
        }
    named.into_iter().map(|(t, sha)| (t, file(&sha))).filter(|(_, f)| f.is_file()).collect()
}

fn fetch_objects(objects: &str, shas: &[&String], file: &(dyn Fn(&str) -> PathBuf + Sync)) {
    let agent = http();
    std::thread::scope(|s| {
        for chunk in shas.chunks(shas.len().div_ceil(8).max(1)) {
            let agent = &agent;
            s.spawn(move || {
                for sha in chunk {
                    let mut data = Vec::new();
                    let got = agent.get(&format!("{objects}/{sha}")).call().ok().and_then(|r| r.into_reader().take(1 << 20).read_to_end(&mut data).ok());
                    if got.is_some() && crate::catalog::sha256_hex(&data) == **sha {
                        let _ = crate::store::write_atomic(&file(sha), &data);
                    }
                }
            });
        }
    });
}

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into()))
}

pub fn icon(token: &str, installed: Option<&Entry>) -> Option<PathBuf> {
    if !valid_token(token) {
        return None;
    }
    let set = crate::layout::cache(&crate::migrate::var_dir(&root())).join("icons").join(format!("{PREFIX}{token}.png"));
    if set.is_file() {
        return Some(set);
    }
    installed.and_then(app_icon)
}

/// An installed cask's app's own icon as a PNG, made once; an app without one isn't tried again.
#[cfg(target_os = "macos")]
fn app_icon(e: &Entry) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let token = entry_token(e)?;
    let root = root();
    let dir = cache_dir()?.join("icons");
    for p in &e.paths {
        let path = if root == Path::new("/") { PathBuf::from(p) } else { root.join(p.trim_start_matches('/')) };
        let Ok(list) = std::fs::read_dir(path.join("Applications")) else { continue };
        let mut apps: Vec<PathBuf> = list.flatten().map(|d| d.path()).filter(|a| a.extension().is_some_and(|x| x == "app")).collect();
        apps.sort();
        for app in apps {
            let Ok(app) = std::fs::canonicalize(&app) else { continue };
            let made = dir.join(format!("{token}-{}.png", &crate::catalog::sha256_hex(app.as_os_str().as_bytes())[..16]));
            if made.is_file() {
                return Some(made);
            }
            let none = made.with_extension("none");
            if none.exists() {
                continue;
            }
            if make_app_icon(&app, &made).is_some() {
                return Some(made);
            }
            let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&none, b""));
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn app_icon(_: &Entry) -> Option<PathBuf> {
    None
}

#[cfg(target_os = "macos")]
fn make_app_icon(app: &Path, out: &Path) -> Option<()> {
    let contents = app.join("Contents");
    let plist = Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-"]).arg(contents.join("Info.plist")).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
    let xml = String::from_utf8_lossy(&plist.stdout);
    let resources: Vec<String> = std::fs::read_dir(contents.join("Resources")).ok()?.flatten().map(|d| d.file_name().to_string_lossy().into_owned()).collect();
    let file = app_icon_file(plist_string(&xml, "CFBundleIconFile").as_deref(), plist_string(&xml, "CFBundleIconName").as_deref(), &resources);
    std::fs::create_dir_all(out.parent()?).ok()?;
    let part = out.with_file_name(format!(".{}.{}.png", out.file_stem()?.to_string_lossy(), std::process::id()));
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let made = match file {
        Some(file) => quiet(Command::new("/usr/bin/sips").args(["-s", "format", "png", "-Z", "256"]).arg(contents.join("Resources").join(&file)).arg("--out").arg(&part)),
        // Its icon only in Assets.car, no .icns: use Quick Look's picture of the app.
        None => {
            let dir = out.with_file_name(format!(".{}.{}.ql", out.file_stem()?.to_string_lossy(), std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            let ok = quiet(Command::new("/usr/bin/qlmanage").args(["-t", "-s", "256", "-o"]).arg(&dir).arg(app));
            let got = dir.join(format!("{}.png", app.file_name()?.to_string_lossy()));
            let ok = ok && std::fs::rename(&got, &part).is_ok();
            let _ = std::fs::remove_dir_all(&dir);
            ok
        }
    };
    if !made || !std::fs::read(&part).is_ok_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    std::fs::rename(&part, out).ok()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn plist_string(xml: &str, key: &str) -> Option<String> {
    let at = xml.find(&format!("<key>{key}</key>"))? + key.len() + "<key></key>".len();
    let v = xml[at..].trim_start().strip_prefix("<string>")?;
    let v = &v[..v.find("</string>")?];
    let v = v.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// Which of an app's Resources is its icon: CFBundleIconFile, else CFBundleIconName's .icns,
/// else AppIcon.icns. packaging/cask-icons.py must choose the same way.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn app_icon_file(icon_file: Option<&str>, icon_name: Option<&str>, resources: &[String]) -> Option<String> {
    let has = |n: &str| resources.iter().find(|r| r.eq_ignore_ascii_case(n)).cloned();
    let named = |n: &str| {
        let n = n.trim().rsplit('/').next().unwrap_or_default();
        if n.is_empty() || n.starts_with('.') {
            return None;
        }
        has(n).filter(|f| [".icns", ".png", ".tiff", ".tif"].iter().any(|x| f.to_ascii_lowercase().ends_with(x))).or_else(|| has(&format!("{n}.icns")))
    };
    icon_file.and_then(named).or_else(|| icon_name.and_then(named)).or_else(|| has("AppIcon.icns"))
}

/// The Macs the icon set is made for.
const ICON_MACS: [Platform; 3] = [Platform { arm: true, macos: (26, 0), linux: false }, Platform { arm: true, macos: (15, 0), linux: false }, Platform { arm: false, macos: (15, 0), linux: false }];

/// The casks the icon set is for: the `top` most installed that nami installs, then each of
/// `also` (Discover's) that it installs too.
pub fn for_icons(all: &[Value], installs: &BTreeMap<String, u64>, top: usize, also: &[String]) -> Vec<(Plan, u64)> {
    let by: BTreeMap<&str, &Value> = all.iter().filter_map(|v| Some((v.get("token")?.as_str()?, v))).collect();
    let mut ranked: Vec<(&str, u64)> = by.keys().map(|t| (*t, installs.get(*t).copied().unwrap_or(0))).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let planned = |t: &str| -> Option<Plan> {
        let v = by.get(t)?;
        ICON_MACS.iter().find_map(|here| plan(&Cask::read(v, here).ok()?, here).ok())
    };
    let mut out: Vec<(Plan, u64)> = Vec::new();
    for (t, n) in ranked {
        if out.len() >= top {
            break;
        }
        if let Some(p) = planned(t) {
            out.push((p, n));
        }
    }
    for t in also {
        let t = token(t).unwrap_or(t);
        if out.iter().all(|(p, _)| p.token != t)
            && let Some(p) = planned(t) {
                out.push((p, installs.get(t).copied().unwrap_or(0)));
            }
    }
    out
}

pub fn icon_job(p: &Plan, installs: u64) -> Value {
    serde_json::json!({
        "token": p.token,
        "name": p.name,
        "version": p.version,
        "installs": installs,
        "url": p.url,
        "sha256": p.sha256,
        "headers": p.headers,
        "nested": p.nested,
        "apps": p.apps.iter().map(|a| a.source.clone()).collect::<Vec<_>>(),
    })
}

// ---------- Search, info and list ----------

pub fn item(s: &Summary, installed: Option<&str>) -> crate::query::Item {
    let version = installed.unwrap_or(&s.version).to_string();
    let mut about = Vec::new();
    if s.auto_updates {
        about.push(format!("{} updates itself.", s.name));
    }
    crate::query::Item {
        attr: format!("{PREFIX}{}", s.token),
        name: entry_name(&s.token, &version),
        version,
        description: s.desc.clone(),
        homepage: s.homepage.clone(),
        license: None,
        // A cask of programs or fonts alone has no app to open.
        app: !s.apps.is_empty() || s.effects.is_empty(),
        installed: installed.is_some(),
        program: None,
        icon: None,
        unfree: false,
        builds_here: false,
        publisher: None,
        title: Some(s.name.clone()),
        summary: s.desc.clone(),
        about: (!about.is_empty()).then(|| about.join(" ")),
        categories: Vec::new(),
        screenshots: Vec::new(),
        popularity: None,
        desktop: Vec::new(),
        source: Some(SOURCE.to_string()),
        unavailable: s.refusal.clone(),
        community: None,
        effects: s.effects.iter().map(|t| crate::effects::Effect::Setting { key: "cask".into(), text: t.clone() }).collect(),
        effect_tags: if s.effects.iter().any(|e| e.contains(" as root")) { vec!["installer as root".into()] } else { Vec::new() },
        also: Vec::new(), same: Vec::new(),
    }
}

fn score(s: &Summary, q: &str) -> i32 {
    let (t, n) = (s.token.as_str(), s.name.to_lowercase());
    let starts = |text: &str| text.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q));
    let base = if t == q || n == q {
        100
    } else if t.starts_with(q) || starts(&n) {
        70
    } else if q.len() >= 4 && (t.contains(q) || n.contains(q)) {
        60
    } else if q.len() >= 3 && s.desc.as_deref().is_some_and(|d| starts(&d.to_lowercase())) {
        40
    } else {
        return 0;
    };
    base + ((s.installs.max(1) as f64).log10() * 4.0) as i32
}

pub fn search_list<'a>(list: &'a [Summary], q: &str, limit: usize) -> Vec<&'a Summary> {
    let q = q.trim().to_lowercase();
    if q.chars().count() < 2 {
        return Vec::new();
    }
    let mut hits: Vec<(i32, &Summary)> = list.iter().filter(|s| s.refusal.is_none()).map(|s| (score(s, &q), s)).filter(|(n, _)| *n > 0).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.installs.cmp(&a.1.installs)).then(a.1.token.cmp(&b.1.token)));
    hits.into_iter().take(limit).map(|(_, s)| s).collect()
}

pub fn installed_versions(installed: &[Entry]) -> BTreeMap<String, String> {
    installed.iter().filter_map(|e| Some((entry_token(e)?.to_string(), entry_version(e)))).collect()
}

/// A catalog package of the same name that a Mac hasn't ready-built is dropped, as installing
/// that name gives the cask.
pub fn add_to_search(items: &mut Vec<crate::query::Item>, q: &str, limit: usize, index: &crate::index::Index, installed: &[Entry], everyone: &[Entry]) {
    let Some(list) = list() else { return };
    let hits = search_list(list, q, limit);
    if hits.is_empty() {
        return;
    }
    items.retain(|i| !(hits.iter().any(|s| s.token == i.attr) && index.get(&i.attr).is_ok_and(|p| !ready_built(p))));
    // Both kept: each says the other has it too, so an app's page offers either.
    for i in items.iter_mut().filter(|i| i.source.is_none() && hits.iter().any(|s| s.token == i.attr)) {
        i.also.push(format!("{PREFIX}{}", i.attr));
    }
    let catalog: Vec<String> = items.iter().filter(|i| i.source.is_none()).map(|i| i.attr.clone()).collect();
    let have = installed_versions(installed);
    let both: Vec<Entry> = installed.iter().chain(everyone).cloned().collect();
    later_icons(index, &hits.iter().map(|s| s.token.as_str()).collect::<Vec<_>>());
    items.extend(hits.into_iter().map(|s| {
        let mut it = dressed(item(s, have.get(&s.token).map(String::as_str)), &s.token, &both, Some(index));
        if catalog.contains(&s.token) {
            it.also.push(s.token.clone());
        }
        it
    }));
}

pub fn info(token: &str, installed: &[Entry], everyone: &[Entry], index: Option<&crate::index::Index>) -> Option<crate::query::Item> {
    let s = find(token)?;
    let both: Vec<Entry> = installed.iter().chain(everyone).cloned().collect();
    Some(dressed(item(s, installed_versions(installed).get(token).map(String::as_str)), token, &both, index))
}

pub fn list_item(e: &Entry) -> Option<crate::query::Item> {
    let token = entry_token(e)?;
    let version = entry_version(e);
    let s = find(token).cloned().unwrap_or_else(|| Summary { token: token.to_string(), name: token.to_string(), ..Default::default() });
    let mut it = dressed(item(&s, Some(&version)), token, std::slice::from_ref(e), None);
    it.attr = e.attr.clone();
    Some(it)
}

fn dressed(mut it: crate::query::Item, token: &str, installed: &[Entry], index: Option<&crate::index::Index>) -> crate::query::Item {
    let entry = installed.iter().find(|e| entry_token(e) == Some(token));
    let set = crate::layout::cache(&crate::migrate::var_dir(&root())).join("icons").join(format!("{PREFIX}{token}.png"));
    let later = || index.and_then(|i| later_icons(i, &[token]).remove(token));
    let shown = if set.is_file() { Some(set) } else { later().or_else(|| icon(token, entry)) };
    it.icon = shown.map(|p| p.display().to_string());
    if let Some(index) = index {
        it.screenshots = screenshots(index, token);
    }
    it
}

/// The listed casks' newer versions, except apps that update themselves.
pub fn updates(installed: &[Entry]) -> Vec<(String, String, String)> {
    updates_from(installed, find)
}

fn updates_from<'a>(installed: &[Entry], find: impl Fn(&str) -> Option<&'a Summary>) -> Vec<(String, String, String)> {
    installed.iter().filter_map(|e| {
        let s = find(entry_token(e)?)?;
        let now = entry_version(e);
        (kept(&now, Some(s), Upgrade::Newest, || false) == Keep::Newer).then(|| (e.attr.clone(), now, s.version.clone()))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_image_inside_a_zip_is_found() {
        let d = std::env::temp_dir().join(format!("nami-dmgzip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Switch/sub")).unwrap();
        std::fs::create_dir_all(d.join("__MACOSX")).unwrap();
        std::fs::create_dir_all(d.join("Other.app/Contents")).unwrap();
        std::fs::write(d.join("Switch/Switch.dmg"), b"x").unwrap();
        std::fs::write(d.join("__MACOSX/._Switch.dmg"), b"x").unwrap();
        std::fs::write(d.join("Other.app/Contents/x.dmg"), b"x").unwrap();
        std::fs::write(d.join("Switch/sub/deeper.dmg"), b"x").unwrap();
        assert_eq!(disk_images_in(&d), vec![d.join("Switch/Switch.dmg")]);
        std::fs::write(d.join("Top.DMG"), b"x").unwrap();
        assert_eq!(disk_images_in(&d).len(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn signatures_go_back_only_inside_the_app_and_by_their_names() {
        use base64::Engine;
        let d = std::env::temp_dir().join(format!("nami-sig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("VLC.app/Contents/MacOS/plugins")).unwrap();
        std::fs::write(d.join("VLC.app/Contents/MacOS/plugins/a.jar"), b"jar").unwrap();
        std::os::unix::fs::symlink("/etc", d.join("VLC.app/Contents/out")).unwrap();
        let v = base64::engine::general_purpose::STANDARD.encode(b"sig");
        let sig = |path: &str, name: &str| Signature { path: path.into(), name: name.into(), value: v.clone() };
        let mut total = 0;
        let (at, name, value) = signature_place(&d, &sig("VLC.app/Contents/MacOS/plugins/a.jar", "com.apple.cs.CodeDirectory"), &mut total).unwrap();
        assert_eq!((at, name.as_str(), value.as_slice()), (d.join("VLC.app/Contents/MacOS/plugins/a.jar"), "com.apple.cs.CodeDirectory", &b"sig"[..]));
        // Not outside it, not through a link, not anything but a signature, not what isn't there.
        for (path, name) in [
            ("../x", "com.apple.cs.CodeDirectory"),
            ("/etc/passwd", "com.apple.cs.CodeDirectory"),
            ("VLC.app/Contents/out/hosts", "com.apple.cs.CodeDirectory"),
            ("VLC.app/Contents/out", "com.apple.cs.CodeDirectory"),
            ("VLC.app/Contents/MacOS/plugins/a.jar", "com.apple.quarantine"),
            ("VLC.app/Contents/MacOS/plugins/a.jar", "com.apple.ResourceFork"),
            ("VLC.app/none", "com.apple.cs.CodeDirectory"),
            ("", "com.apple.cs.CodeDirectory"),
        ] {
            assert!(signature_place(&d, &sig(path, name), &mut total).is_err(), "{path} {name}");
        }
        let big = Signature { path: "VLC.app/Contents/MacOS/plugins/a.jar".into(), name: "com.apple.cs.CodeSignature".into(), value: base64::engine::general_purpose::STANDARD.encode(vec![0u8; SIGNATURE_MAX + 1]) };
        assert!(signature_place(&d, &big, &mut total).is_err());
        std::fs::write(d.join(SIGNATURES), serde_json::to_vec(&vec![sig("VLC.app/Contents/MacOS/plugins/a.jar", "com.apple.cs.CodeDirectory")]).unwrap()).unwrap();
        put_signatures(&d).unwrap();
        assert!(!d.join(SIGNATURES).exists());
        std::fs::write(d.join(SIGNATURES), serde_json::to_vec(&vec![sig("../x", "com.apple.cs.CodeDirectory")]).unwrap()).unwrap();
        assert!(put_signatures(&d).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn fixture(name: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/casks").join(format!("{name}.json"));
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    const ARM_SEQUOIA: Platform = Platform { arm: true, macos: (15, 1), linux: false };
    const INTEL_SEQUOIA: Platform = Platform { arm: false, macos: (15, 3), linux: false };
    const ARM_TAHOE: Platform = Platform { arm: true, macos: (26, 0), linux: false };

    fn planned(name: &str, here: &Platform) -> std::result::Result<Plan, String> {
        plan(&Cask::read(&fixture(name), here).unwrap(), here)
    }

    #[test]
    fn tokens_and_entries() {
        assert!(valid_token("rectangle") && valid_token("google-chrome@beta") && valid_token("1password") && valid_token("visual-studio-code"));
        assert!(!valid_token("Rectangle") && !valid_token("-x") && !valid_token("a b") && !valid_token("../x") && !valid_token(""));
        assert_eq!(token("cask:rectangle"), Some("rectangle"));
        assert_eq!(token("rectangle"), None);
        let known = |t: &str| t == "google-chrome@beta";
        assert_eq!(split_version("rectangle@0.80", known), ("rectangle", Some("0.80")));
        assert_eq!(split_version("google-chrome@beta", known), ("google-chrome@beta", None));
        assert_eq!(split_version("rectangle", known), ("rectangle", None));
        let e = Entry { attr: "iterm2".into(), name: entry_name("iterm2", "3.7.9"), paths: vec!["/nix/store/x-cask-iterm2-3.7.9".into()] };
        assert!(is_cask_entry(&e));
        assert_eq!((entry_token(&e), entry_version(&e).as_str()), (Some("iterm2"), "3.7.9"));
        let e = Entry { attr: "cask:docker-desktop".into(), name: entry_name("docker-desktop", "4.99.0,245822"), paths: vec![] };
        assert_eq!((entry_token(&e), entry_version(&e).as_str()), (Some("docker-desktop"), "4.99.0,245822"));
        assert_eq!(store_name("docker-desktop", "4.99.0,245822"), "cask-docker-desktop-4.99.0_245822");
        assert!(crate::store::valid_store_name(&store_name("google-chrome@beta", "1 2")));
        assert!(!is_cask_entry(&Entry { attr: "ripgrep".into(), name: "ripgrep-15".into(), paths: vec![] }));
    }

    #[test]
    fn this_macs_names() {
        assert_eq!(ARM_SEQUOIA.tag().as_deref(), Some("arm64_sequoia"));
        assert_eq!(INTEL_SEQUOIA.tag().as_deref(), Some("sequoia"));
        assert_eq!(ARM_TAHOE.tag().as_deref(), Some("arm64_tahoe"));
        assert_eq!(Platform { arm: false, macos: (10, 15), linux: false }.tag().as_deref(), Some("catalina"));
        assert_eq!(Platform { arm: true, macos: (0, 0), linux: false }.tag(), None);
        assert_eq!(parse_macos("14"), Some((14, 0)));
        assert_eq!(parse_macos("10.15"), Some((10, 15)));
        assert_eq!(parse_macos("15.1.1"), Some((15, 1)));
        assert_eq!(parse_macos(":sonoma"), Some((14, 0)));
        assert_eq!(parse_macos("nonsense"), None);
        assert!(cmp_macos((15, 3), (15, 0)).is_eq());
        assert!(cmp_macos((10, 15), (11, 0)).is_lt());
    }

    #[test]
    fn an_app_alone() {
        let p = planned("rectangle", &ARM_SEQUOIA).unwrap();
        assert_eq!((p.token.as_str(), p.name.as_str(), p.version.as_str()), ("rectangle", "Rectangle", "2.0.5"));
        assert_eq!(p.url, "https://github.com/rxhanson/Rectangle/releases/download/v2.0.5/Rectangle2.0.5.dmg");
        assert_eq!(p.sha256.as_deref(), Some("4dec773a2f550d64147d88e07d987ce8119bdff045f1c6993a9a5eeb9f68496c"));
        assert_eq!(p.apps, vec![AppPart { source: "Rectangle.app".into(), target: "Rectangle.app".into() }]);
        assert!(p.links.is_empty() && p.headers.is_empty() && p.nested.is_none() && p.auto_updates);
        let old = Platform { arm: true, macos: (13, 6), linux: false };
        assert_eq!(planned("rectangle", &old).unwrap_err(), "Rectangle 2.0.5 needs macOS 14 or newer; this Mac has macOS 13.6");
        let it = planned("iterm2", &INTEL_SEQUOIA).unwrap();
        assert_eq!((it.name.as_str(), it.apps[0].target.as_str()), ("iTerm2", "iTerm.app"));
    }

    #[test]
    fn each_mac_its_own_download() {
        // Raycast: Apple silicon's newest by default; Intel's own (an older version) as its variation says.
        let arm = planned("raycast", &ARM_SEQUOIA).unwrap();
        let intel = planned("raycast", &INTEL_SEQUOIA).unwrap();
        assert!(arm.url.contains("arm") && intel.url.contains("x86_64"), "{} {}", arm.url, intel.url);
        assert_ne!(arm.sha256, intel.sha256);
        assert_eq!(intel.version, "1.104.38");
        // On a macOS no variation names, the cask's own: there, it's for Apple silicon alone.
        let intel_tahoe = Platform { arm: false, macos: (26, 1), linux: false };
        assert_eq!(planned("raycast", &intel_tahoe).unwrap_err(), "Raycast is for Macs with Apple silicon; this one has an Intel processor");
        assert!(planned("slack", &INTEL_SEQUOIA).unwrap().url.contains("/x64/"));
        assert!(planned("slack", &ARM_SEQUOIA).unwrap().url.contains("/arm64/"));
        // Itsycal: an older one where a newer macOS is needed for the newest.
        assert_eq!(planned("itsycal", &ARM_SEQUOIA).unwrap().version, "0.15.15");
    }

    #[test]
    fn no_checksum_and_programs_inside_the_app() {
        let chrome = planned("google-chrome", &ARM_SEQUOIA).unwrap();
        assert_eq!(chrome.sha256, None);
        assert_eq!(chrome.apps[0].target, "Google Chrome.app");
        let code = planned("visual-studio-code", &ARM_SEQUOIA).unwrap();
        assert_eq!(code.links, vec![
            Link { name: "code".into(), app: "Visual Studio Code.app".into(), rest: "Contents/Resources/app/bin/code".into(), wrapper: None },
            Link { name: "code-tunnel".into(), app: "Visual Studio Code.app".into(), rest: "Contents/Resources/app/bin/code-tunnel".into(), wrapper: None },
        ]);
    }

    #[test]
    fn what_nami_doesnt_install_yet() {
        // Zoom's installer package would do; the steps it runs after aren't.
        let zoom = planned("zoom", &ARM_SEQUOIA).unwrap_err();
        assert_eq!(zoom, "nami can't install Zoom yet: it needs steps run as it's installed (postflight_steps). nami installs casks of apps, command-line programs, fonts and installer packages (.pkg).");
        let docker = planned("docker-desktop", &ARM_SEQUOIA).unwrap_err();
        assert_eq!(docker, format!("nami can't install Docker Desktop yet: it needs steps run as it's installed (postflight_steps). {APP_ONLY}"));
        // A cask that needs another, or Homebrew's formulae; one that's disabled.
        let mut v = fixture("rectangle");
        v["depends_on"] = serde_json::json!({ "cask": ["some-helper"] });
        assert_eq!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err(), format!("Rectangle needs Homebrew's cask some-helper too, which nami doesn't install. {APP_ONLY}"));
        let mut v = fixture("rectangle");
        v["disabled"] = Value::Bool(true);
        v["disable_reason"] = Value::String("fails_gatekeeper_check".into());
        assert_eq!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err(), "Rectangle is disabled in Homebrew's casks (fails gatekeeper check), so nami doesn't install it");
        // A git repo's; no checksum on http; nothing to put in place.
        let mut v = fixture("rectangle");
        v["artifacts"] = serde_json::json!([{ "zap": [{ "trash": ["~/x"] }] }]);
        assert_eq!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err(), format!("nami can't install Rectangle yet: it has nothing nami puts in place. {APP_ONLY}"));
        let mut v = fixture("rectangle");
        v["url"] = Value::String("git+https://example.org/x.git".into());
        assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err().contains("isn't a web address"));
        for cask in ["google-chrome", "rectangle"] {
            let mut v = fixture(cask);
            v["url"] = Value::String("http://dl.google.com/chrome.dmg".into());
            assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err().contains("isn't on https"), "{cask}");
            for far in ["http://127.0.0.1.example.org/x.dmg", "http://localhost.example.org/x.dmg", "http://localhostx/x.dmg"] {
                v["url"] = Value::String(far.into());
                assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err().contains("isn't on https"), "{far}");
            }
        }
        let mut v = fixture("rectangle");
        v["artifacts"] = serde_json::json!([{ "app": ["../../Evil.app"] }]);
        assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).is_err());
        let mut v = fixture("rectangle");
        v["artifacts"] = serde_json::json!([{ "app": ["Rectangle.app", { "target": "/Applications/Utilities/Rect.app" }] }]);
        assert_eq!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap().apps[0].target, "Rect.app");
    }

    #[test]
    fn programs_fonts_suites_and_installers() {
        let cli = planned("antigravity-cli", &ARM_SEQUOIA).unwrap();
        assert!(cli.apps.is_empty() && cli.links.is_empty() && cli.keeps_files());
        assert_eq!(cli.programs, vec![
            Program { name: "antigravity".into(), source: "antigravity-cli-1.0.0/bin/agy".into(), ..Default::default() },
            Program { name: "agy-helper".into(), source: "antigravity-cli-1.0.0/bin/agy-helper".into(), ..Default::default() },
        ]);
        assert_eq!(effects(&cli, false), ["links the program antigravity into your PATH", "links the program agy-helper into your PATH"]);
        assert_eq!(effects(&cli, true)[0], "links the program antigravity into everyone's PATH");
        let font = planned("font-fira-code", &ARM_SEQUOIA).unwrap();
        assert_eq!(font.fonts, ["ttf/FiraCode-Bold.ttf", "ttf/FiraCode-Regular.ttf", "variable_ttf/FiraCode-VF.ttf"]);
        assert_eq!(effects(&font, false)[0], "copies the font FiraCode-Bold.ttf into ~/Library/Fonts");
        assert_eq!(effects(&font, true)[2], "copies the font FiraCode-VF.ttf into /Library/Fonts");
        let pkg = planned("example-pkg", &ARM_SEQUOIA).unwrap();
        assert_eq!(pkg.pkgs, ["Example-2.0.pkg"]);
        assert_eq!(effects(&pkg, false), ["runs Apple's installer as root with Example-2.0.pkg (asks first, showing what it runs and puts in place)"]);
        let suite = planned("example-suite", &ARM_SEQUOIA).unwrap();
        assert_eq!(suite.suites, vec![AppPart { source: "Example Suite".into(), target: "Example Suite".into() }]);
        assert_eq!(suite.links, vec![Link { name: "writer".into(), app: "Example Suite".into(), rest: "Example Writer.app/Contents/MacOS/writer".into(), wrapper: None }]);
        assert!(!suite.keeps_files());
        // What it does is in the list's summary, and so in `nami info`.
        let s = summarize(&fixture("example-pkg"), &ARM_SEQUOIA, &BTreeMap::new()).unwrap();
        assert!(s.refusal.is_none() && s.effects.len() == 1);
        let it = item(&s, None);
        assert_eq!((it.effects.len(), it.effect_tags.as_slice()), (1, ["installer as root".to_string()].as_slice()));
        assert!(summarize(&fixture("rectangle"), &ARM_SEQUOIA, &BTreeMap::new()).unwrap().effects.is_empty());

        let with = |cask: &str, artifacts: Value| {
            let mut v = fixture(cask);
            v["artifacts"] = artifacts;
            plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA)
        };
        for outside in ["/usr/local/bin/x", "../x", "$HOME/x", "$APPDIR/Other.app/x", "$HOMEBREW_PREFIX/bin/x"] {
            let e = with("antigravity-cli", serde_json::json!([{ "binary": [outside] }])).unwrap_err();
            assert!(e.contains("is somewhere nami doesn't go"), "{outside}: {e}");
        }
        assert!(with("font-fira-code", serde_json::json!([{ "font": ["../x.ttf"] }])).is_err());
        assert!(with("font-fira-code", serde_json::json!([{ "font": [".hidden.ttf"] }])).is_err());
        assert!(with("example-pkg", serde_json::json!([{ "pkg": ["X.pkg", { "allow_untrusted": true }] }])).unwrap_err().contains("allow_untrusted"));
        assert!(with("example-pkg", serde_json::json!([{ "pkg": ["X.pkg", { "choices": [{ "choiceIdentifier": "x" }] }] }])).unwrap_err().contains("choices"));
        assert!(with("example-pkg", serde_json::json!([{ "pkg": ["../X.pkg"] }])).is_err());
        assert!(with("example-pkg", serde_json::json!([{ "pkg": ["X.dmg"] }])).is_err());
        for name in [FILES, "X.app", ".x"] {
            assert!(with("example-suite", serde_json::json!([{ "suite": ["S", { "target": name }] }])).is_err(), "{name}");
        }
        // Without a checksum only an app Apple has notarized vouches for the download.
        let mut v = fixture("antigravity-cli");
        v["sha256"] = Value::String("no_check".into());
        assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err().contains("has no checksum"));
        let mut v = fixture("google-chrome");
        v["artifacts"] = serde_json::json!([{ "app": ["Google Chrome.app"] }, { "font": ["x.ttf"] }]);
        assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err().contains("has no checksum"));
    }

    #[test]
    fn casks_from_taps() {
        assert!(is_tap_entry("cask:ada/tools/agy") && !is_tap_entry("cask:agy") && !is_tap_entry("agy") && !is_tap_entry("cask:ada/agy"));
        assert_eq!(tap_of("cask:ada/homebrew-tools/agy").as_deref(), Some("ada/tools"));
        let c = "0123456789abcdef0123456789abcdef01234567";
        let a = approved("cask:ada/tools/agy", c);
        assert_eq!(split_approved(&a), ("cask:ada/tools/agy", Some(c)));
        assert!(is_tap_entry(&a));
        assert_eq!(split_approved(&approved("cask:rectangle", c)).1, None, "only a tap's");
        assert_eq!(split_approved("cask:ada/tools/agy#approved=nope").1, None);
        approve("cask:ada/tools/agy", c);
        assert_eq!(approved_commit("ada/tools/agy").as_deref(), Some(c));
        // `nami check` of one; a wrong shape isn't one.
        if !crate::index::MAC {
            assert!(check_entry("cask:ada/tools/agy").is_none(), "read from its tap as it's installed");
        }
        assert_eq!(check_entry("cask:ada/agy").unwrap().0, crate::config::Severity::Error);
        // An entry and its store name.
        assert_eq!(store_name("ada/tools/agy", "1.0"), "cask-ada_tools_agy-1.0");
        let e = Entry { attr: "cask:ada/tools/agy".into(), name: entry_name("ada/tools/agy", "1.4.2"), paths: vec![] };
        assert_eq!((entry_token(&e), entry_version(&e).as_str()), (Some("ada/tools/agy"), "1.4.2"));
        // What changed between two commits, said.
        let old = planned("antigravity-cli", &ARM_SEQUOIA).unwrap();
        let mut new = old.clone();
        new.version = "1.1.0".into();
        new.url = "https://elsewhere.example/agy.tar.gz".into();
        new.fonts.push("x.ttf".into());
        new.programs.pop();
        assert_eq!(tap_changes(&old, &new), [
            "version 1.0.0 → 1.1.0",
            "downloads from elsewhere.example now, not example.org",
            "now copies the font x.ttf into ~/Library/Fonts",
            "no longer links the program agy-helper into your PATH",
        ]);
        let mut same = old.clone();
        same.sha256 = Some("0".repeat(64));
        assert_eq!(tap_changes(&old, &same), ["its checksum changed, for the same version"]);
        assert!(tap_changes(&old, &old).is_empty());
    }

    /// A cask's programs and fonts: the rest of its download kept with it, its programs linked
    /// into bin, its fonts copied as the profile changes, and its folder kept while it's linked.
    #[test]
    fn programs_and_fonts_kept_and_followed() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("nami-casks-files-{}", std::process::id()));
        let _ = crate::store::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let store = crate::store::Store::open_direct(&root, false).unwrap();
        let work = root.join("work");
        let download = work.join("unpacked");
        let bin = download.join("antigravity-cli-1.0.0/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("agy"), "#!/bin/sh
echo agy
").unwrap();
        std::fs::set_permissions(bin.join("agy"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("agy", bin.join("agy-helper")).unwrap();
        std::fs::create_dir_all(download.join("fonts")).unwrap();
        std::fs::write(download.join("fonts/Agy Mono.ttf"), "font").unwrap();
        let mut plan = planned("antigravity-cli", &ARM_SEQUOIA).unwrap();
        plan.fonts = vec!["fonts/Agy Mono.ttf".into()];
        let folder = root.join("home/Applications/nami Apps");
        let stage = work.join("stage");
        stage_apps(&plan, &download, &stage, &folder).unwrap();
        assert!(stage.join("Applications").join(FILES).join("antigravity-cli-1.0.0/bin/agy").is_file());
        assert!(!download.exists());
        let kept = keep_apps(&store, &stage.join("Applications"), &store_name("antigravity-cli", "1.0.0"), &work).unwrap();
        link_apps(&plan, &stage, &kept).unwrap();
        assert_eq!(std::fs::read_link(stage.join("bin/antigravity")).unwrap(), kept.join(FILES).join("antigravity-cli-1.0.0/bin/agy"));
        assert_eq!(std::fs::read_link(stage.join("bin/agy-helper")).unwrap(), kept.join(FILES).join("antigravity-cli-1.0.0/bin/agy-helper"));
        assert_eq!(std::fs::read_to_string(stage.join("bin/agy-helper")).unwrap(), "#!/bin/sh
echo agy
");
        assert_eq!(std::fs::read_link(stage.join("Library/Fonts/Agy Mono.ttf")).unwrap(), kept.join(FILES).join("fonts/Agy Mono.ttf"));
        let path = store.add_path(&stage, &store_name("antigravity-cli", "1.0.0")).unwrap();
        // The profile has it: its font is copied into the fonts folder, and taken away with it.
        let fonts = fonts_in(&[store.phys(&path)]);
        assert_eq!(fonts, vec![("Agy Mono.ttf".to_string(), kept.join(FILES).join("fonts/Agy Mono.ttf"))]);
        let (into, list) = (root.join("home/Library/Fonts"), root.join("home/Library/Application Support/nami/fonts"));
        crate::mac_apps::sync_fonts(&into, &list, &fonts).unwrap();
        assert_eq!(std::fs::read_to_string(into.join("Agy Mono.ttf")).unwrap(), "font");
        crate::mac_apps::sync_fonts(&into, &list, &[]).unwrap();
        assert!(!into.join("Agy Mono.ttf").exists());
        // Linked from bin alone, the folder stays through gc.
        std::fs::File::open(&kept).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(2 * SPARE_FOR)).unwrap();
        assert_eq!(sweep(&store), (0, 0));
        assert!(kept.exists());

        // A program that leads out of the download, or a font that's a link, isn't staged.
        let other = work.join("other");
        std::fs::create_dir_all(other.join("antigravity-cli-1.0.0/bin")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", other.join("antigravity-cli-1.0.0/bin/agy")).unwrap();
        std::os::unix::fs::symlink("agy", other.join("antigravity-cli-1.0.0/bin/agy-helper")).unwrap();
        let e = stage_apps(&planned("antigravity-cli", &ARM_SEQUOIA).unwrap(), &other, &work.join("stage2"), &folder).unwrap_err();
        assert!(e.to_string().contains("leads out of the download"), "{e}");
        std::fs::create_dir_all(work.join("third/fonts")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", work.join("third/fonts/x.ttf")).unwrap();
        let fonts_only = Plan { name: "X".into(), fonts: vec!["fonts/x.ttf".into()], ..Default::default() };
        assert!(stage_apps(&fonts_only, &work.join("third"), &work.join("stage3"), &folder).is_err());
        assert_eq!(within_download(&work.join("third"), "fonts/../fonts/x.ttf"), None);
        assert_eq!(within_download(&work.join("third"), "../third/fonts"), None);
        crate::store::remove_tree(&root).unwrap();
    }

    /// What's shown of a tap's cask before the question, and a refusal before it: nothing asked.
    #[test]
    fn a_taps_cask_shown_before_its_question() {
        let t = tap::parse("steipete/tap/codexbar").unwrap();
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taps/steipete-codexbar.rb")).unwrap();
        let commit = "dc1e29347c9c9a155f6a8dbc59dc86bcd862be7e";
        let shown = tap_preview("cask:steipete/tap/codexbar", &t, commit, &text, &ARM_SEQUOIA, false).unwrap();
        assert_eq!(shown, "cask:steipete/tap/codexbar: CodexBar 0.87.0, from the tap steipete/tap\n  Menu bar usage monitor for Codex and Claude\n  from github.com/steipete/homebrew-tap at dc1e29347c9c, not reviewed by nami or Homebrew\n  downloads from github.com\n  puts CodexBar.app in Applications (nami Apps)\n  links the program codexbar into your PATH, from CodexBar.app\n");
        let old = Platform { arm: true, macos: (13, 6), linux: false };
        let e = tap_preview("cask:steipete/tap/codexbar", &t, commit, &text, &old, false).unwrap_err();
        assert_eq!(format!("{e:#}"), "CodexBar 0.87.0 needs macOS 14 or newer; this Mac has macOS 13.6 (the tap steipete/tap's cask, at dc1e29347c9c); nothing was changed");
        // Read as data: what a yes carries is the commit alone.
        let s = shown_tap("cask:steipete/tap/codexbar", &t, commit, text.clone(), &ARM_SEQUOIA, false).unwrap();
        assert!(!s.runs_code && s.text == shown);
        assert_eq!(s.approved, format!("cask:steipete/tap/codexbar#approved={commit}"));
        // A file that isn't the cask it's said to be: refused, nothing asked.
        let e = shown_tap("cask:steipete/tap/other", &tap::parse("steipete/tap/other").unwrap(), commit, text, &ARM_SEQUOIA, false).unwrap_err();
        assert!(format!("{e:#}").contains("the file is the cask \"codexbar\", not \"other\""), "{e:#}");
    }

    fn aerospace_file() -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taps/nikitabobko-aerospace.rb")).unwrap()
    }

    /// A tap's cask nami can't read as data runs its file: shown whole, with what running it may
    /// do, and a yes to that file (its commit and digest). Never for everyone (--system).
    #[test]
    fn a_cask_whose_file_runs_is_shown_whole() {
        let t = tap::parse("nikitabobko/tap/aerospace").unwrap();
        let commit = "dc1e29347c9c9a155f6a8dbc59dc86bcd862be7e";
        let file = aerospace_file();
        // Data, or a file that runs: AeroSpace's `Dir[…]` and `postflight_steps` aren't data.
        assert!(read_tap(&file, "aerospace", &ARM_SEQUOIA).unwrap().is_none());
        assert!(read_tap(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taps/steipete-codexbar.rb")).unwrap(), "codexbar", &ARM_SEQUOIA).unwrap().is_some());
        assert!(read_tap("cask \"x\" do\n  version \"1\"\nend\n", "y", &ARM_SEQUOIA).is_err(), "another cask isn't code to run");
        assert!(read_tap("", "x", &ARM_SEQUOIA).is_err(), "nor is an empty file");
        let s = shown_tap("cask:nikitabobko/tap/aerospace", &t, commit, file.clone(), &ARM_SEQUOIA, false).unwrap();
        assert!(s.runs_code);
        let sha = ruby::digest(&file);
        assert_eq!(s.approved, format!("cask:nikitabobko/tap/aerospace#approved={commit}-{}", &sha[..16]));
        assert!(s.text.starts_with("cask:nikitabobko/tap/aerospace: a cask from the tap nikitabobko/tap\n  from github.com/nikitabobko/homebrew-tap at dc1e29347c9c, not reviewed by nami or Homebrew\n  nami can't read it as data (it has Ruby's `Dir`), so it runs this file to install it: Ruby from the tap, with Homebrew's cask code.\n  It runs as you, without network access."), "{}", s.text);
        // The whole file, every line.
        for l in file.lines() {
            assert!(s.text.contains(&format!("    │{}{l}\n", if l.is_empty() { "" } else { " " })), "{l}");
        }
        let e = shown_tap("cask:nikitabobko/tap/aerospace", &t, commit, file.clone(), &ARM_SEQUOIA, true).unwrap_err();
        assert_eq!(e.to_string(), "nami installs cask:nikitabobko/tap/aerospace by running its file, which it does only as you, never for everyone on this computer; nothing was changed. Install it as yours: nami install cask:nikitabobko/tap/aerospace");
        // As `nami package show --json` has it, for Settings' question.
        let j = tap_shown_json("cask:nikitabobko/tap/aerospace", &s, false).unwrap();
        assert_eq!(j.approved.as_deref(), Some(s.approved.as_str()));
        assert_eq!(j.package_files.get("aerospace.rb"), Some(&file));
        assert!(j.effects.iter().any(|e| matches!(e, crate::effects::Effect::Setting { text, .. } if text.starts_with("runs its cask file"))));
    }

    /// What a yes to a cask's file carries, from the question to the install, and what
    /// nami.lock keeps of it.
    #[test]
    fn a_yes_to_a_casks_file() {
        let c = "0123456789abcdef0123456789abcdef01234567";
        let sha = ruby::digest("cask \"x\" do\nend\n");
        let a = approved_file("cask:ada/files/x", c, &sha);
        assert_eq!(a, format!("cask:ada/files/x#approved={c}-{}", &sha[..16]));
        let (entry, said) = split_approved(&a);
        assert_eq!(entry, "cask:ada/files/x");
        let said = Said::parse(said.unwrap()).unwrap();
        assert!(said.covers(c, &sha));
        assert!(!said.covers(c, &ruby::digest("another file")));
        assert!(!said.covers(&"f".repeat(40), &sha), "the same file at another commit isn't this yes");
        assert!(Said::parse(c).is_some_and(|s| s.file.is_none() && !s.covers(c, &sha)), "a commit alone is no yes to a file");
        for bad in ["nope", &format!("{c}-short"), &format!("{c}-{}", "g".repeat(16)), &c[..39]] {
            assert_eq!(Said::parse(bad), None, "{bad}");
            assert_eq!(split_approved(&format!("cask:ada/files/x#approved={bad}")).1, None);
        }
        // Only the AUR's own `#approved=` is the AUR's (packages.rs guards with is_aur).
        assert!(!crate::aur::is_aur(&a) && crate::aur::split_approved(&a).1.is_some());
        assert_eq!(crate::community::split_approved(&a).1, None);
        assert_eq!(crate::langs::split_approved(&a).1, None);
        assert_eq!(crate::formulae::split_approved(&a).1, None);
        // Said yes to in this run, or in nami.lock (the same file, at any commit).
        assert!(!file_said_yes("ada/files/x", c, &sha, None));
        approve("cask:ada/files/x", &format!("{c}-{}", &sha[..16]));
        assert!(file_said_yes("ada/files/x", c, &sha, None));
        assert!(!file_said_yes("ada/files/x", c, &ruby::digest("changed"), None));
        let l = crate::lock::Locked { name: "cask:ada/files/x-1.0".into(), paths: vec![], rev: Some("e".repeat(40)), inputs: vec![format!("{CASK_FILE}{sha}")] };
        assert_eq!(locked_file(&l), Some(sha.as_str()));
        assert!(file_said_yes("ada/files/y", &"e".repeat(40), &sha, locked_file(&l)));
        assert!(file_said_yes("ada/files/y", &"d".repeat(40), &sha, locked_file(&l)), "the same file at a newer commit goes on");
        assert!(!file_said_yes("ada/files/y", &"d".repeat(40), &ruby::digest("changed"), locked_file(&l)), "another file asks again");
        assert_eq!(locked_file(&crate::lock::Locked { inputs: vec![], ..l }), None);
    }

    /// Without a yes to its file, an install is refused with the command that says yes to it,
    /// as data an agent reads.
    #[test]
    fn a_casks_file_without_a_yes_is_refused() {
        let token = format!("cask:nikitabobko/tap/aerospace#approved={}-{}", "a".repeat(40), "b".repeat(16));
        let e = file_refusal("cask:nikitabobko/tap/aerospace", &token, true);
        assert_eq!(e.to_string(), "cask:nikitabobko/tap/aerospace is a cask from someone's tap that nami installs by running its file: --yes needs the commit and file shown above; nothing was changed");
        let args: Vec<String> = ["install", "--yes", "--json", "cask:nikitabobko/tap/aerospace"].map(String::from).to_vec();
        let v = crate::errors::json_with_args(&e, &args);
        assert_eq!(v["error"]["reason"], "needs_approval");
        let fix = v["error"]["fix"]["command"].as_str().unwrap_or_default();
        assert!(fix.starts_with("nami install --yes --json ") && fix.contains(&token), "{fix}");
        // Carrying a yes to a file: nothing's fetched, nothing refused.
        refuse_unshown(&token, false, None, false).unwrap();
        // Listed, with nami.lock's yes to its file: it goes on as it is.
        refuse_unshown("cask:nikitabobko/tap/aerospace", true, Some(&"c".repeat(64)), false).unwrap();
        // For everyone (as root): never on a Mac, where its steps run as you.
        if crate::index::MAC {
            let e = refuse_unshown(&token, false, None, true).unwrap_err().to_string();
            assert!(e.contains("only as you, never for everyone on this computer; nothing was changed"), "{e}");
        }
    }

    /// Nothing in a file can hide a line of it from who reads it before a yes.
    #[test]
    fn a_shown_file_hides_nothing() {
        assert_eq!(as_written("  system \"x\"\u{1b}[2K\u{1b}[1A\r"), "  system \"x\"\u{fffd}[2K\u{fffd}[1A\u{fffd}");
        assert_eq!(as_written("a\u{202e}b\tc é 日本"), "a\u{fffd}b\tc é 日本");
    }

    /// Homebrew's own casks: those that run steps (Zoom: quitting its app after its installer
    /// opens it) or a file as they're installed, and those that run nothing.
    #[test]
    fn what_homebrews_casks_run_as_theyre_installed() {
        let mut zoom = fixture("zoom");
        let Some(ApiRuns::Steps { sha, text }) = api_runs(&zoom, &ARM_SEQUOIA) else { panic!("Zoom runs steps") };
        assert_eq!(sha, crate::catalog::sha256_hex(text.as_bytes()));
        assert!(text.starts_with("[{\"postflight_steps\":[{\"steps\":[{\"attempts\":3,"), "{text}");
        assert_eq!(api_runs(&fixture("google-chrome"), &ARM_SEQUOIA), None);
        // The same steps, the same yes; other steps, another.
        let mut other = zoom.clone();
        other["artifacts"][2]["postflight_steps"][0]["steps"][0]["attempts"] = serde_json::json!(4);
        assert_ne!(api_runs(&other, &ARM_SEQUOIA), api_runs(&zoom, &ARM_SEQUOIA));
        other["artifacts"][2]["postflight_steps"][0]["steps"][0]["attempts"] = serde_json::json!(3);
        other["version"] = serde_json::json!("7.3");
        assert_eq!(api_runs(&other, &ARM_SEQUOIA), api_runs(&zoom, &ARM_SEQUOIA), "a new version with the same steps asks nothing");
        // Ruby blocks: its file, at the commit the JSON was made from.
        let mut blocks = fixture("google-chrome");
        blocks["artifacts"] = serde_json::json!([{ "app": ["Google Chrome.app"] }, { "postflight": null }]);
        blocks["ruby_source_path"] = serde_json::json!("Casks/g/google-chrome.rb");
        blocks["ruby_source_checksum"] = serde_json::json!({ "sha256": "AB".repeat(32) });
        assert_eq!(api_runs(&blocks, &ARM_SEQUOIA), Some(ApiRuns::File { path: "Casks/g/google-chrome.rb".into(), sha: "ab".repeat(32) }));
        assert!(fetch_api_file("google-chrome", &"a".repeat(40), "../x.rb", &"ab".repeat(32)).unwrap_err().to_string().contains("doesn't say where its file is"));
        // Shown: what it does, the steps whole; the yes is to them, at the commit of Homebrew's.
        zoom["tap_git_head"] = serde_json::json!("6160b347e611ca457a53ab1d68c5fa3e36de00a5");
        let s = shown_api("cask:zoom", &zoom, &ARM_SEQUOIA, false).unwrap().unwrap();
        assert_eq!(s.approved, format!("cask:zoom#approved=6160b347e611ca457a53ab1d68c5fa3e36de00a5-{}", &sha[..16]));
        assert!(s.text.starts_with("cask:zoom: Zoom 7.2.5.90525, from Homebrew's casks\n"), "{}", s.text);
        assert!(s.text.contains("  It runs steps as it's installed, shown here. A yes is to these steps: changed ones ask again.\n"));
        assert!(s.text.contains("  quits /Applications/zoom.us.app if it's open (your own), after its installer runs\n"));
        assert!(s.text.contains("    │             \"name\": \"/Applications/zoom.us.app\",\n"), "{}", s.text);
        assert!(!s.text.contains("without network access"), "nami quits it itself: nothing runs in the sandbox");
        // For everyone too: nothing of it runs in the sandbox.
        assert!(shown_api("cask:zoom", &zoom, &ARM_SEQUOIA, true).is_ok());
        let j = api_shown_json("cask:zoom", &s, false);
        assert_eq!(j.approved.as_deref(), Some(s.approved.as_str()));
        assert!(j.package_files.contains_key("steps.json"));
        // Steps that run in the sandbox: never for everyone.
        let mut sandboxed = zoom.clone();
        sandboxed["artifacts"][2]["postflight_steps"][0]["steps"][0] = serde_json::json!({ "type": "run", "command": { "path": "/usr/bin/true" } });
        let s = shown_api("cask:zoom", &sandboxed, &ARM_SEQUOIA, false).unwrap().unwrap();
        assert!(s.text.contains("without network access") && s.text.contains("runs its postflight steps on its download and apps"));
        assert!(shown_api("cask:zoom", &sandboxed, &ARM_SEQUOIA, true).unwrap_err().to_string().contains("only as you"));
        // Steps nami doesn't run: refused before anything's asked, by name.
        let mut refused = zoom.clone();
        refused["artifacts"][2]["postflight_steps"][0]["steps"][0] = serde_json::json!({ "type": "set_ownership", "paths": [] });
        let e = shown_api("cask:zoom", &refused, &ARM_SEQUOIA, false).unwrap_err().to_string();
        assert_eq!(e, "nami can't install Zoom: its postflight_steps change who owns files, which needs root; nothing was changed");
        // The yes, carried and kept.
        let (entry, said) = split_approved(&s.approved);
        assert_eq!(entry, "cask:zoom");
        assert!(Said::parse(said.unwrap()).unwrap().file.is_some());
        assert_eq!(split_approved(&format!("cask:zoom#approved={}", "a".repeat(40))).1, None, "Homebrew's own: only with a yes to steps or a file");
        let c = Code { tools: None, file: None, sha: sha.clone() };
        assert_eq!(c.lock_input(), format!("{CASK_STEPS}{sha}"));
        let l = crate::lock::Locked { name: "cask:zoom-7.2".into(), paths: vec![], rev: None, inputs: vec![c.lock_input()] };
        assert_eq!(locked_file(&l), Some(sha.as_str()));
        // Not in Homebrew's list here as one that asks: `--yes` goes on, and the install asks.
        refuse_unshown_api("cask:not-a-listed-cask", false, None, false).unwrap();
    }

    /// What a postflight took macOS's download mark off, as its kept folder lists it: paths in
    /// that folder, nothing outside it.
    #[test]
    fn what_a_postflight_left_unmarked() {
        let kept = std::env::temp_dir().join(format!("nami-casks-unmarked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&kept);
        std::fs::create_dir_all(&kept).unwrap();
        assert!(not_quarantined(&kept).is_empty());
        std::fs::write(kept.join(NOT_QUARANTINED), "AeroSpace.app\nnami-files/AeroSpace-v0.22.1-Beta/bin/aerospace\n../elsewhere\n/etc/passwd\n\n").unwrap();
        assert_eq!(not_quarantined(&kept), [kept.join("AeroSpace.app"), kept.join("nami-files/AeroSpace-v0.22.1-Beta/bin/aerospace")]);
        // Before a postflight runs, whatever a cask's file wrote under that name goes.
        unmarked_by_postflight(&kept, &[], "AeroSpace").unwrap();
        assert!(!kept.join(NOT_QUARANTINED).exists());
        std::fs::remove_dir_all(&kept).unwrap();
    }

    /// A cask whose file runs: its preflight and postflight are planned and said; Homebrew's
    /// JSON of one (no file run) is refused as before; steps run as root are refused.
    #[test]
    fn flights_only_for_a_file_that_runs() {
        let mut v = fixture("google-chrome");
        v["artifacts"] = serde_json::json!([{ "app": ["Google Chrome.app"] }, { "preflight": null }, { "postflight_steps": [{ "steps": [{ "type": "run", "command": { "path": "/usr/bin/xattr" }, "allow_failure": true }] }] }]);
        let mut c = Cask::read(&v, &ARM_SEQUOIA).unwrap();
        assert!(plan(&c, &ARM_SEQUOIA).unwrap_err().contains("steps run as it's installed"));
        c.runs_code = true;
        let p = plan(&c, &ARM_SEQUOIA).unwrap();
        assert_eq!(p.flights, ["preflight", "postflight_steps"]);
        assert_eq!(&effects(&p, false)[1..], [
            "runs its preflight (Ruby from its file) on its download, as you, before its apps are put in place",
            "runs its postflight steps on its download and apps, as you, before they're put in place",
        ]);
        v["artifacts"][2]["postflight_steps"][0]["steps"][0]["sudo"] = serde_json::json!(true);
        let mut c = Cask::read(&v, &ARM_SEQUOIA).unwrap();
        c.runs_code = true;
        assert!(plan(&c, &ARM_SEQUOIA).unwrap_err().contains("step as root (sudo)"));
    }

    /// Every cask Homebrew has, planned for an Apple silicon Mac: how many nami installs, and why
    /// the rest aren't. `NAMI_CASKS_JSON=<formulae.brew.sh/api/cask.json, downloaded> cargo test
    /// every_cask -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn every_cask_homebrew_has() {
        let Some(file) = std::env::var_os("NAMI_CASKS_JSON") else { return };
        let all: Vec<Value> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let mut why: BTreeMap<String, usize> = BTreeMap::new();
        let mut ok = 0;
        for v in &all {
            let Ok(c) = Cask::read(v, &ARM_TAHOE) else {
                *why.entry("Homebrew's JSON in a shape nami doesn't know".into()).or_default() += 1;
                continue;
            };
            match plan(&c, &ARM_TAHOE) {
                Ok(_) => ok += 1,
                Err(e) => {
                    // What it says, without the cask's own name, version and paths.
                    let mut key = e.replace(&c.shown(), "<cask>").replace(c.version.as_deref().unwrap_or("\0"), "<version>");
                    key = key.split(" (").next().unwrap_or(&key).split(". nami installs").next().unwrap_or(&key).to_string();
                    if let Some(at) = key.find("its program ").or_else(|| key.find("its command ")) {
                        key = format!("{}{}", &key[..at], key[at..].split_once(' ').map(|(a, b)| format!("{a} … {}", b.split_once(' ').map_or("", |(_, r)| r))).unwrap_or_default());
                    }
                    *why.entry(key.chars().take(120).collect()).or_default() += 1;
                }
            }
        }
        println!("{ok} of {} casks install", all.len());
        let mut list: Vec<_> = why.into_iter().collect();
        list.sort_by(|a, b| b.1.cmp(&a.1));
        for (k, n) in list {
            println!("{n:6}  {k}");
        }
    }

    /// Homebrew's cask of the Antigravity CLI (as its API had it): a `command_wrapper`, nothing
    /// else. Its script sets the variable and runs the program from the download.
    #[test]
    fn a_command_wrapper_of_a_program_in_the_download() {
        let cli = planned("antigravity-cli-wrapper", &ARM_SEQUOIA).unwrap();
        let env = vec![("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), Word::Lit("true".into()))];
        assert_eq!(cli.programs, vec![Program { name: "agy".into(), source: "antigravity".into(), wrapper: Some(Wrap { args: vec![], env }), system: false }]);
        assert!(cli.apps.is_empty() && cli.links.is_empty() && cli.keeps_files() && cli.notes.is_empty());
        assert_eq!(effects(&cli, false), ["puts the command agy in your PATH: a script that runs antigravity from its download (AGY_CLI_DISABLE_AUTO_UPDATE=true)"]);
        assert!(cli.url.ends_with("/darwin-arm/cli_mac_arm64.tar.gz"));
        assert!(planned("antigravity-cli-wrapper", &INTEL_SEQUOIA).unwrap().url.ends_with("/darwin-x64/cli_mac_x64.tar.gz"));

        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("nami-casks-wrapper-{}", std::process::id()));
        let _ = crate::store::remove_tree(&root);
        let store = crate::store::Store::open_direct(&root, false).unwrap();
        let (work, folder) = (root.join("work"), root.join("home/Applications/nami Apps"));
        let download = work.join("unpacked");
        std::fs::create_dir_all(&download).unwrap();
        // (Not executable as unpacked: it's made so, as Homebrew does.)
        std::fs::write(download.join("antigravity"), "#!/bin/sh\necho \"agy $AGY_CLI_DISABLE_AUTO_UPDATE $*\"\n").unwrap();
        std::fs::set_permissions(download.join("antigravity"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let stage = work.join("stage");
        stage_apps(&cli, &download, &stage, &folder).unwrap();
        let kept = keep_apps(&store, &stage.join("Applications"), &store_name("antigravity-cli", &cli.version), &work).unwrap();
        link_apps(&cli, &stage, &kept).unwrap();
        let script = stage.join("bin/agy");
        let program = kept.join(FILES).join("antigravity");
        assert_eq!(std::fs::read_to_string(&script).unwrap(), format!("#!/bin/sh\nexport AGY_CLI_DISABLE_AUTO_UPDATE='true'\nexec '{}' \"$@\"\n", program.display()));
        assert_eq!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::metadata(&program).unwrap().permissions().mode() & 0o111, 0o111);
        let out = std::process::Command::new(&script).args(["chat", "it's"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "agy true chat it's\n");
        crate::store::remove_tree(&root).unwrap();
    }

    /// Homebrew's other wrappers: of an app's program with its arguments (Keka, XLD), of macOS's
    /// `open` (GoLand), of a program in PATH with files of the download (DynamoDB Local), of one
    /// with a file of its download (Prince). One spelled out whole, or of a program outside the
    /// download, is left out, saying so; the rest of the cask is installed.
    #[test]
    fn the_wrappers_homebrew_has() {
        let with = |cask: &str, artifacts: Value| {
            let mut v = fixture(cask);
            v["artifacts"] = artifacts;
            plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA)
        };
        let keka = with("rectangle", serde_json::json!([{ "app": ["Keka.app"] }, { "command_wrapper": ["keka", { "executable": "$APPDIR/Keka.app/Contents/MacOS/Keka", "args": ["--cli"] }], "target": "$HOMEBREW_PREFIX/bin/keka" }])).unwrap();
        assert_eq!(keka.links, vec![Link { name: "keka".into(), app: "Keka.app".into(), rest: "Contents/MacOS/Keka".into(), wrapper: Some(Wrap { args: vec![Word::Lit("--cli".into())], env: vec![] }) }]);
        assert_eq!(effects(&keka, false)[1], "puts the command keka in your PATH: a script that runs Keka from Keka.app with --cli");
        let goland = with("rectangle", serde_json::json!([{ "app": ["GoLand.app"] }, { "command_wrapper": ["goland", { "executable": "/usr/bin/open", "args": ["-na", "GoLand.app", "--args"] }] }])).unwrap();
        assert_eq!(goland.programs, vec![Program { name: "goland".into(), source: "/usr/bin/open".into(), wrapper: Some(Wrap { args: ["-na", "GoLand.app", "--args"].map(|a| Word::Lit(a.into())).to_vec(), env: vec![] }), system: true }]);
        assert_eq!(effects(&goland, false)[1], "puts the command goland in your PATH: a script that runs this Mac's /usr/bin/open with -na GoLand.app --args");
        assert_eq!(wrapper_script("/usr/bin/open", goland.programs[0].wrapper.as_ref().unwrap(), Path::new("/k/nami-files")), "#!/bin/sh\nexec '/usr/bin/open' '-na' 'GoLand.app' '--args' \"$@\"\n");
        let staged = "$HOMEBREW_PREFIX/Caskroom/rectangle/2.0.5";
        let dynamo = with("rectangle", serde_json::json!([{ "command_wrapper": ["dynamodb-local", { "executable": "java", "args": [format!("-Djava.library.path={staged}/DynamoDBLocal_lib"), "-jar", format!("{staged}/DynamoDBLocal.jar")] }] }]));
        let dynamo = dynamo.unwrap();
        let w = dynamo.programs[0].wrapper.as_ref().unwrap();
        assert!(dynamo.programs[0].system && w.args[2] == Word::File { before: String::new(), path: "DynamoDBLocal.jar".into() }, "{dynamo:?}");
        assert_eq!(effects(&dynamo, false), ["puts the command dynamodb-local in your PATH: a script that runs the java found in PATH with -Djava.library.path=DynamoDBLocal_lib -jar DynamoDBLocal.jar"]);
        let prince = with("rectangle", serde_json::json!([{ "command_wrapper": ["prince", { "executable": format!("{staged}/prince-17/lib/prince/bin/prince"), "args": ["--prefix", format!("{staged}/prince-17/lib/prince")] }] }])).unwrap();
        assert_eq!(prince.programs[0].source, "prince-17/lib/prince/bin/prince");
        assert_eq!(wrapper_script("/k/nami-files/prince-17/lib/prince/bin/prince", prince.programs[0].wrapper.as_ref().unwrap(), Path::new("/k/nami-files")), "#!/bin/sh\nexec '/k/nami-files/prince-17/lib/prince/bin/prince' '--prefix' '/k/nami-files/prince-17/lib/prince' \"$@\"\n");
        // Left out, said by what it is.
        let gogs = with("rectangle", serde_json::json!([{ "command_wrapper": ["gogs", { "content": "#!/bin/sh\ncd x && ./gogs \"$@\"\n" }] }])).unwrap_err();
        assert_eq!(gogs, "nami can't install Rectangle yet: its command gogs is a shell script the cask spells out (a command_wrapper with content:), which nami doesn't write");
        let nudge = with("rectangle", serde_json::json!([{ "app": ["Rectangle.app"] }, { "command_wrapper": ["nudge", { "executable": "/Applications/Utilities/Nudge.app/Contents/MacOS/Nudge" }] }])).unwrap();
        assert!(nudge.programs.is_empty() && nudge.links.is_empty());
        assert_eq!(nudge.notes, ["Rectangle is installed without one of its commands: its command nudge runs /Applications/Utilities/Nudge.app/Contents/MacOS/Nudge, somewhere nami doesn't go"]);
        let ndk = with("rectangle", serde_json::json!([{ "command_wrapper": ["ndk-gdb", { "executable": "$HOMEBREW_PREFIX/share/android-ndk/ndk-gdb" }] }])).unwrap_err();
        assert!(ndk.contains("its command ndk-gdb runs $HOMEBREW_PREFIX/share/android-ndk/ndk-gdb, somewhere nami doesn't go"), "{ndk}");
        let args = with("rectangle", serde_json::json!([{ "command_wrapper": ["x", { "executable": format!("{staged}/x"), "args": ["$HOME/.x"] }] }])).unwrap_err();
        assert!(args.contains("its command x runs with $HOME/.x, a place nami doesn't set up"), "{args}");
        let env = with("rectangle", serde_json::json!([{ "command_wrapper": ["x", { "executable": format!("{staged}/x"), "env": { "A B": "1" } }] }])).unwrap_err();
        assert!(env.contains("isn't a variable's name"), "{env}");
        // A script's words are quoted: the shell reads nothing in them.
        let odd = Wrap { args: vec![Word::Lit("it's $(id)".into())], env: vec![("X".into(), Word::Lit("`id`".into()))] };
        assert_eq!(wrapper_script("/a b/c", &odd, Path::new("/f")), "#!/bin/sh\nexport X='`id`'\nexec '/a b/c' 'it'\\''s $(id)' \"$@\"\n");
        // A program's completions put in Homebrew's prefix aren't programs.
        let comp = with("rectangle", serde_json::json!([{ "app": ["Rectangle.app"] }, { "binary": ["x/_rect", { "target": "$HOMEBREW_PREFIX/share/zsh/site-functions/_rect" }] }])).unwrap();
        assert!(comp.programs.is_empty());
    }

    #[test]
    fn how_a_download_is_asked_for() {
        let mut v = fixture("rectangle");
        v["url_specs"] = serde_json::json!({ "user_agent": ":fake", "referer": "https://example.org/", "cookies": { "a": "1", "b": "2" }, "verified": "github.com" });
        let p = plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap();
        assert_eq!(p.headers, vec![("Cookie".to_string(), "a=1; b=2".to_string()), ("Referer".into(), "https://example.org/".into()), ("User-Agent".into(), BROWSER.into())]);
        v["url_specs"] = serde_json::json!({ "using": ":post", "data": { "x": "1" } });
        assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).is_err());
        let mut v = fixture("rectangle");
        v["container"] = serde_json::json!({ "nested": "Inner/Rectangle.dmg" });
        assert_eq!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap().nested.as_deref(), Some("Inner/Rectangle.dmg"));
        v["container"] = serde_json::json!({ "type": ":rar" });
        assert!(plan(&Cask::read(&v, &ARM_SEQUOIA).unwrap(), &ARM_SEQUOIA).unwrap_err().contains("(rar)"));
    }

    fn list() -> Vec<Summary> {
        let installs = read_installs(&serde_json::json!({ "items": [
            { "number": 1, "cask": "google-chrome", "count": "120,000" }, { "number": 2, "cask": "rectangle", "count": "15,751" },
            { "number": 3, "cask": "zoom", "count": "90,000" }, { "number": 4, "cask": "iterm2", "count": "30,000" },
        ]}));
        assert_eq!(installs.get("google-chrome"), Some(&120_000));
        ["rectangle", "google-chrome", "zoom", "raycast", "visual-studio-code", "docker-desktop", "itsycal", "slack", "iterm2"].iter().filter_map(|n| summarize(&fixture(n), &ARM_SEQUOIA, &installs)).collect()
    }

    #[test]
    fn the_list_and_a_search() {
        let list = list();
        assert_eq!(list.len(), 9);
        let zoom = list.iter().find(|s| s.token == "zoom").unwrap();
        assert!(zoom.refusal.is_none() && zoom.asks && zoom.apps.is_empty(), "{zoom:?}");
        assert_eq!(zoom.effects.last().map(String::as_str), Some("quits /Applications/zoom.us.app if it's open (your own), after its installer runs"));
        let chrome = list.iter().find(|s| s.token == "google-chrome").unwrap();
        assert!(chrome.no_check && chrome.refusal.is_none() && chrome.apps == ["Google Chrome.app"] && chrome.installs == 120_000);
        // What nami can't install isn't found (Zoom runs steps, asked about first); the most used first among those as good.
        let names = |q: &str| search_list(&list, q, 10).iter().map(|s| s.token.clone()).collect::<Vec<_>>();
        assert_eq!(names("zoom"), ["zoom"]);
        assert_eq!(names("rect"), ["rectangle"]);
        assert_eq!(names("iterm"), ["iterm2"]);
        assert_eq!(names("chrome")[0], "google-chrome");
        assert_eq!(names("windows"), ["rectangle"], "{:?}", names("windows"));
        assert!(names("x").is_empty());
        let it = item(list.iter().find(|s| s.token == "rectangle").unwrap(), Some("2.0.4"));
        assert_eq!((it.attr.as_str(), it.name.as_str(), it.version.as_str()), ("cask:rectangle", "cask:rectangle-2.0.4", "2.0.4"));
        assert!(it.installed && it.app && it.source.as_deref() == Some("cask") && it.about.as_deref() == Some("Rectangle updates itself."));
        assert_eq!(it.title.as_deref(), Some("Rectangle"));
        let z = item(zoom, None);
        assert!(z.unavailable.is_none() && !z.installed && z.effects.iter().any(|e| matches!(e, crate::effects::Effect::Setting { text, .. } if text.starts_with("quits /Applications/zoom.us.app"))));
    }

    #[test]
    fn the_icons_are_made_for_the_most_installed_that_nami_installs() {
        let all: Vec<Value> = ["rectangle", "google-chrome", "zoom", "raycast", "visual-studio-code", "docker-desktop", "itsycal", "slack", "iterm2"].iter().map(|n| fixture(n)).collect();
        let installs = read_installs(&serde_json::json!({ "items": [
            { "cask": "google-chrome", "count": "1,200,000" }, { "cask": "zoom", "count": "900,000" },
            { "cask": "iterm2", "count": "300,000" }, { "cask": "rectangle", "count": "157,510" },
        ]}));
        let tokens = |set: &[(Plan, u64)]| set.iter().map(|(p, _)| p.token.as_str()).collect::<Vec<_>>().join(" ");
        // Zoom is a .pkg, so it gets no icon; the next one does.
        let set = for_icons(&all, &installs, 2, &[]);
        assert_eq!(tokens(&set), "google-chrome iterm2");
        assert_eq!(set[0].1, 1_200_000);
        // Discover's too, once each, and only those nami installs.
        let set = for_icons(&all, &installs, 2, &["cask:itsycal".into(), "cask:zoom".into(), "cask:google-chrome".into(), "no-such-cask".into()]);
        assert_eq!(tokens(&set), "google-chrome iterm2 itsycal");
        assert_eq!(for_icons(&all, &installs, 100, &[]).len(), 7, "{}", tokens(&for_icons(&all, &installs, 100, &[])));
        let job = icon_job(&set[0].0, set[0].1);
        assert_eq!(job["token"], "google-chrome");
        assert_eq!(job["name"], "Google Chrome");
        assert_eq!(job["apps"], serde_json::json!(["Google Chrome.app"]));
        assert!(job["sha256"].is_null() && job["url"].as_str().unwrap().starts_with("https://") && job["installs"] == 1_200_000);
        let job = icon_job(&set[1].0, 0);
        assert_eq!(job["sha256"].as_str().map(str::len), Some(64));
    }

    #[test]
    fn the_catalog_names_the_icons() {
        let sha = "a".repeat(64);
        let entry = serde_json::json!({ "name": "nami-cask-icons", "outputs": {}, "uncached": true, "cask_icons": {
            "google-chrome": sha, "iterm2": "b".repeat(64), "../etc": sha, "Upper": sha, "short": "abc", "caps": "A".repeat(64),
        }});
        let named = named_icons(entry.to_string().as_bytes());
        assert_eq!(named, [("cask:google-chrome".to_string(), sha.clone()), ("cask:iterm2".to_string(), "b".repeat(64))]);
        assert!(named_icons(b"{\"cask_icons\": [1]}").is_empty());
        assert!(named_icons(b"not json").is_empty());
        let mut entry = entry;
        entry["cask_screenshots"] = serde_json::json!({ "slack": ["c".repeat(64), "not one", "d".repeat(64)], "rectangle": [] });
        let e = entry.to_string();
        assert_eq!(named_screenshots(e.as_bytes(), "slack"), ["c".repeat(64), "d".repeat(64)]);
        assert!(named_screenshots(e.as_bytes(), "rectangle").is_empty() && named_screenshots(e.as_bytes(), "zoom").is_empty());
        assert_eq!(named_icons(e.as_bytes()).len(), 2);
        // The rest come as they're shown: by token, never with `nami update` (named_icons).
        entry["cask_icons_later"] = serde_json::json!({ "clocker": "e".repeat(64), "bad": "nope", "Upper": "e".repeat(64) });
        let e = entry.to_string();
        let later = named_later(e.as_bytes(), &["clocker", "bad", "Upper", "slack"]);
        assert_eq!(later.into_iter().collect::<Vec<_>>(), [("clocker".to_string(), "e".repeat(64))]);
        assert_eq!(named_icons(e.as_bytes()).len(), 2);
        // And it reads as a package to a nami from before it: no outputs, not ready-built.
        let pkg: crate::index::Package = serde_json::from_value(entry).unwrap();
        assert!(pkg.outputs.is_empty() && !ready_built(&pkg) && pkg.apps.is_none() && pkg.icon.is_none());
    }

    #[test]
    fn an_icon_comes_as_its_app_is_shown() {
        use std::io::{BufRead, BufReader};
        let (good, bad) = (b"\x89PNG\r\n\x1a\nclocker".to_vec(), b"\x89PNG\r\n\x1a\nkeka".to_vec());
        let (good_sha, bad_sha) = (crate::catalog::sha256_hex(&good), "f".repeat(64));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (g, b, s, n) = (good.clone(), bad.clone(), good_sha.clone(), asked.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut r = BufReader::new(&stream);
                r.read_line(&mut line).unwrap();
                while { let mut h = String::new(); r.read_line(&mut h).unwrap() > 2 } {}
                n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let body = if line.contains(&format!("/objects/{s} ")) { &g } else { &b };
                let mut w = &stream;
                let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = w.write_all(body);
            }
        });
        let dir = std::env::temp_dir().join(format!("nami-later-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let entry = serde_json::json!({ "cask_icons_later": { "clocker": good_sha, "keka": bad_sha } }).to_string();
        let objects = || Some(format!("http://127.0.0.1:{port}/objects"));
        let got = later_icons_in(entry.as_bytes(), &["clocker", "keka", "slack"], objects, &dir);
        assert_eq!(got.keys().collect::<Vec<_>>(), ["clocker"]);
        assert_eq!(std::fs::read(&got["clocker"]).unwrap(), good);
        assert_eq!(got["clocker"], dir.join(format!("{good_sha}.png")));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
        let got = later_icons_in(entry.as_bytes(), &["clocker"], || None, &dir);
        assert_eq!(got.len(), 1);
        later_icons_in(entry.as_bytes(), &["clocker"], objects, &dir);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_apps_icon_by_its_info_plist() {
        let xml = "<?xml version=\"1.0\"?><plist><dict>\n\t<key>CFBundleName</key>\n\t<string>Rectangle</string>\n\t<key>CFBundleIconFile</key>\n\t<string>AppIcon</string>\n\t<key>CFBundleIconName</key> <string>AppIcon &amp; more</string>\n</dict></plist>";
        assert_eq!(plist_string(xml, "CFBundleIconFile").as_deref(), Some("AppIcon"));
        assert_eq!(plist_string(xml, "CFBundleIconName").as_deref(), Some("AppIcon & more"));
        assert_eq!(plist_string(xml, "CFBundleName").as_deref(), Some("Rectangle"));
        assert_eq!(plist_string(xml, "CFBundleExecutable"), None);
        assert_eq!(plist_string("<key>CFBundleIconFile</key><true/>", "CFBundleIconFile"), None);
        let res = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let r = res(&["app.icns", "document.icns", "AppIcon.icns", "Assets.car"]);
        assert_eq!(app_icon_file(Some("app"), None, &r).as_deref(), Some("app.icns"));
        assert_eq!(app_icon_file(Some("app.icns"), Some("x"), &r).as_deref(), Some("app.icns"));
        assert_eq!(app_icon_file(Some("App.ICNS"), None, &r).as_deref(), Some("app.icns"));
        assert_eq!(app_icon_file(Some("missing"), Some("document"), &r).as_deref(), Some("document.icns"));
        assert_eq!(app_icon_file(None, None, &r).as_deref(), Some("AppIcon.icns"));
        // Only an .icns, never a path out of Resources or another kind of file.
        assert_eq!(app_icon_file(Some("../../x"), None, &res(&["x.icns"])).as_deref(), Some("x.icns"));
        assert_eq!(app_icon_file(Some("Assets.car"), None, &res(&["Assets.car"])), None);
        // A PNG or TIFF it names as its icon, by its whole name (AltTab's app.png).
        assert_eq!(app_icon_file(Some("app.png"), None, &res(&["app.png", "pro-rabbit.png"])).as_deref(), Some("app.png"));
        assert_eq!(app_icon_file(Some("app"), None, &res(&["app.png"])), None);
        assert_eq!(app_icon_file(Some("."), None, &res(&[".icns"])), None);
        assert_eq!(app_icon_file(Some("icon"), Some("AppIcon"), &res(&["Assets.car"])), None);
    }

    #[test]
    fn which_names_are_casks() {
        let root = std::env::temp_dir().join(format!("nami-casks-want-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("nix/var/nami")).unwrap();
        let out = |n: &str| format!("/nix/store/{}-{n}", "0".repeat(32));
        let index = serde_json::json!({
            "ripgrep": { "name": "ripgrep-15", "outputs": { "out": out("ripgrep-15") } },
            "iterm2": { "name": "iterm2-3.5", "outputs": { "out": out("iterm2-3.5") }, "uncached": true },
            "firefox": { "name": "firefox-150", "outputs": { "out": out("firefox-150") } },
            // Unfree, with build definitions: built on the Mac (mac_build.rs), not a cask.
            "antigravity-cli": { "name": "antigravity-cli-1.5", "outputs": { "out": out("antigravity-cli-1.5") }, "uncached": true, "unfree": true, "closure": "a".repeat(64) },
        });
        std::fs::write(root.join("nix/var/nami/index.json"), index.to_string()).unwrap();
        let store = crate::store::Store::open_direct_readonly(&root).unwrap();
        let index = crate::index::Index::load(&store).unwrap();
        let casks = ["iterm2", "rectangle", "firefox", "google-chrome", "antigravity-cli"];
        let packages: Vec<String> = ["ripgrep", "antigravity-cli", "iterm2", "rectangle", "firefox", "cask:google-chrome", "nosuchthing", "rectangle@0.8", "./mine", "flathub:org.x.Y"].iter().map(|s| s.to_string()).collect();
        let got = want(&packages, Some(&index), |t| casks.contains(&t));
        assert_eq!(got, vec![
            Wanted { listed: "iterm2".into(), token: "iterm2".into(), why: Some("nixpkgs has no ready-built Mac build of it".into()) },
            Wanted { listed: "rectangle".into(), token: "rectangle".into(), why: Some("nixpkgs has no package of that name for a Mac".into()) },
            Wanted { listed: "cask:google-chrome".into(), token: "google-chrome".into(), why: None },
        ]);
        assert_eq!(want(&packages, None, |t| casks.contains(&t)).len(), 5);
        std::fs::remove_dir_all(&root).unwrap();
        // A package no cache has a Mac build of: what's said, and where else to look.
        assert_eq!(not_built_on_a_mac("nixpkgs:nami-no-such-tool@1.0"), "nami builds only unfree packages on a Mac, from their makers' downloads. Homebrew's casks and formulae may have it: nami search nami-no-such-tool, then cask:<name> or formula:<name>");
    }

    #[test]
    fn gatekeepers_answers() {
        let app = Path::new("/x/Rectangle.app");
        assert_eq!(read_assessment(true, "/x/Rectangle.app: accepted\nsource=Notarized Developer ID\norigin=Developer ID Application: Ryan Hanson (XSYZ3E4B7D)\n", app), Some(Verdict::Notarized));
        assert_eq!(read_assessment(true, "/x/Rectangle.app: accepted\nsource=Developer ID\n", app), Some(Verdict::Accepted("Developer ID".into())));
        assert_eq!(read_assessment(false, "/x/Rectangle.app: rejected\nsource=Unnotarized Developer ID\n", app), Some(Verdict::Rejected("rejected".into())));
        assert_eq!(read_assessment(true, "/x/Rectangle.app: accepted\noverride=security disabled\n", app), None);
        let plist = "<dict>\n<key>mount-point</key>\n<string>/private/tmp/m/dmg.Ab12</string>\n</dict><dict><key>mount-point</key><string>/tmp/m/R &amp; D</string></dict>";
        assert_eq!(mount_points(plist), vec![PathBuf::from("/private/tmp/m/dmg.Ab12"), PathBuf::from("/tmp/m/R & D")]);
    }

    #[test]
    fn a_download_unpacked_and_staged() {
        let dir = std::env::temp_dir().join(format!("nami-casks-stage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("code.zip");
        {
            let mut z = Vec::new();
            let files: &[(&str, &[u8], u32)] = &[
                ("Visual Studio Code.app/Contents/Info.plist", b"<plist/>", 0o100644),
                ("Visual Studio Code.app/Contents/MacOS/Electron", b"electron", 0o100755),
                ("Visual Studio Code.app/Contents/Resources/app/bin/code", b"#!/bin/sh\n", 0o100755),
            ];
            let mut central = Vec::new();
            for (name, data, mode) in files {
                let at = z.len() as u32;
                let crc = crc32(data);
                z.extend_from_slice(b"PK\x03\x04\x14\x00\x00\x00\x00\x00\x00\x00\x00\x00");
                z.extend_from_slice(&crc.to_le_bytes());
                z.extend_from_slice(&(data.len() as u32).to_le_bytes());
                z.extend_from_slice(&(data.len() as u32).to_le_bytes());
                z.extend_from_slice(&(name.len() as u16).to_le_bytes());
                z.extend_from_slice(&0u16.to_le_bytes());
                z.extend_from_slice(name.as_bytes());
                z.extend_from_slice(data);
                central.extend_from_slice(b"PK\x01\x02\x14\x03\x14\x00\x00\x00\x00\x00\x00\x00\x00\x00");
                central.extend_from_slice(&crc.to_le_bytes());
                central.extend_from_slice(&(data.len() as u32).to_le_bytes());
                central.extend_from_slice(&(data.len() as u32).to_le_bytes());
                central.extend_from_slice(&(name.len() as u16).to_le_bytes());
                central.extend_from_slice(&[0u8; 8]);
                central.extend_from_slice(&(mode << 16).to_le_bytes());
                central.extend_from_slice(&at.to_le_bytes());
                central.extend_from_slice(name.as_bytes());
            }
            let start = z.len() as u32;
            let size = central.len() as u32;
            z.extend_from_slice(&central);
            z.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00");
            z.extend_from_slice(&(files.len() as u16).to_le_bytes());
            z.extend_from_slice(&(files.len() as u16).to_le_bytes());
            z.extend_from_slice(&size.to_le_bytes());
            z.extend_from_slice(&start.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            std::fs::write(&zip, z).unwrap();
        }
        assert_eq!(kind_of(&zip).unwrap(), Kind::Zip);
        std::fs::write(dir.join("x.pkg"), b"xar!\x00\x1c").unwrap();
        assert_eq!(kind_of(&dir.join("x.pkg")).unwrap(), Kind::Pkg);
        assert!(unpack(&dir.join("x.pkg"), &dir.join("p"), &dir).unwrap_err().to_string().contains(".pkg"));
        // A disk image starts with a compressed block, bzip2's BZh in Chrome's, not a tar.
        let mut dmg = b"BZh91AY&SY".to_vec();
        dmg.resize(2048, 0);
        dmg[2048 - 512..2048 - 508].copy_from_slice(b"koly");
        std::fs::write(dir.join("x.dmg"), dmg).unwrap();
        assert_eq!(kind_of(&dir.join("x.dmg")).unwrap(), Kind::Dmg);
        unpack(&zip, &dir.join("unpacked"), &dir).unwrap();
        let plan = planned("visual-studio-code", &ARM_SEQUOIA).unwrap();
        let folder = Path::new("/Users/ada/Applications/nami Apps");
        stage_apps(&plan, &dir.join("unpacked"), &dir.join("stage"), folder).unwrap();
        let stage = dir.join("stage");
        assert_eq!(std::fs::read_to_string(stage.join("Applications/Visual Studio Code.app/Contents/MacOS/Electron")).unwrap(), "electron");
        // `code` leads to the copy in nami Apps; code-tunnel isn't in this app, so there's none.
        assert_eq!(std::fs::read_link(stage.join("bin/code")).unwrap(), folder.join("Visual Studio Code.app/Contents/Resources/app/bin/code"));
        assert!(stage.join("bin/code-tunnel").symlink_metadata().is_err());
        let wrapped = Plan { links: vec![Link { name: "vsc".into(), app: "Visual Studio Code.app".into(), rest: "Contents/MacOS/Electron".into(), wrapper: Some(Wrap::default()) }], ..plan.clone() };
        let _ = std::fs::remove_dir_all(&dir.join("unpacked"));
        unpack(&zip, &dir.join("unpacked"), &dir).unwrap();
        stage_apps(&wrapped, &dir.join("unpacked"), &dir.join("stage2"), folder).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("stage2/bin/vsc")).unwrap(), "#!/bin/sh\nexec '/Users/ada/Applications/nami Apps/Visual Studio Code.app/Contents/MacOS/Electron' \"$@\"\n");
        let missing = Plan { apps: vec![AppPart { source: "Other.app".into(), target: "Other.app".into() }], links: vec![], ..plan };
        assert!(stage_apps(&missing, &dir.join("unpacked"), &dir.join("stage3"), folder).unwrap_err().to_string().contains("has no Other.app"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// gc takes a cask folder once no store path links to it, but spares a new one.
    #[test]
    fn apps_kept_beside_the_store_and_gc() {
        let root = std::env::temp_dir().join(format!("nami-casks-kept-{}", std::process::id()));
        let _ = crate::store::remove_tree(&root);
        std::fs::create_dir_all(&root).unwrap();
        let store = crate::store::Store::open_direct(&root, false).unwrap();
        let work = root.join("work");
        let stage = work.join("stage");
        let exe = stage.join("Applications/Foo.app/Contents/MacOS/foo");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "foo 1").unwrap();
        let kept = keep_apps(&store, &stage.join("Applications"), "cask-foo-1.0", &work).unwrap();
        assert!(kept.starts_with(dir(&root)), "{}", kept.display());
        let name = kept.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("foo-1.0-") && name.len() == "foo-1.0-".len() + 52, "{name}");
        assert_eq!(std::fs::read_to_string(kept.join("Foo.app/Contents/MacOS/foo")).unwrap(), "foo 1");
        assert_eq!(keep_apps(&store, &stage.join("Applications"), "cask-foo-1.0", &work).unwrap(), kept);
        let plan = Plan { token: "foo".into(), name: "Foo".into(), version: "1.0".into(), url: String::new(), sha256: None, headers: vec![], nested: None, apps: vec![AppPart { source: "Foo.app".into(), target: "Foo.app".into() }], ..Default::default() };
        link_apps(&plan, &stage, &kept).unwrap();
        assert_eq!(std::fs::read_link(stage.join("Applications/Foo.app")).unwrap(), kept.join("Foo.app"));
        let path = store.add_path(&stage, "cask-foo-1.0").unwrap();
        let apps = crate::mac_apps::of(&root, &[path.clone()]);
        assert_eq!(apps.len(), 1);
        let folder = root.join("home/Applications/nami Apps");
        crate::mac_apps::sync(&folder, &apps, &root, true).unwrap();
        assert_eq!(std::fs::read_to_string(folder.join("Foo.app/Contents/MacOS/foo")).unwrap(), "foo 1");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(folder.join("Foo.app/Contents")).unwrap().permissions().mode() & 0o700, 0o700);
        // Another version, kept, linked to by nothing: spared while it's new, then taken.
        let stage2 = work.join("stage2");
        std::fs::create_dir_all(stage2.join("Bar.app")).unwrap();
        std::fs::write(stage2.join("Bar.app/x"), "bar").unwrap();
        let orphan = keep_apps(&store, &stage2, "cask-bar-2.0", &work).unwrap();
        assert_eq!(sweep(&store), (0, 0));
        let age = |p: &Path| std::fs::File::open(p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(2 * SPARE_FOR)).unwrap();
        age(&orphan);
        age(&kept);
        assert_eq!(sweep(&store), (1, 3));
        assert!(!orphan.exists() && kept.exists());
        store.gc(&[]).unwrap();
        assert!(!kept.exists());
        crate::store::remove_tree(&root).unwrap();
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    #[test]
    fn upgrades_leave_what_updates_itself() {
        let mut list = list();
        list.iter_mut().find(|s| s.token == "slack").unwrap().auto_updates = false;
        let find = |t: &str| list.iter().find(|s| s.token == t);
        let e = |attr: &str, token: &str, v: &str| Entry { attr: attr.into(), name: entry_name(token, v), paths: vec![] };
        let mine = vec![e("cask:slack", "slack", "4.0"), e("iterm2", "iterm2", "3.6"), e("cask:rectangle", "rectangle", "2.0.5"), Entry { attr: "ripgrep".into(), name: "ripgrep-15".into(), paths: vec![] }];
        assert_eq!(updates_from(&mine, find), vec![("cask:slack".to_string(), "4.0".to_string(), "4.53.292".to_string())]);
        let closed = || false;
        assert_eq!(kept("3.6", find("iterm2"), Upgrade::Newest, closed), Keep::UpdatesItself);
        assert_eq!(kept("3.6", find("iterm2"), Upgrade::No, closed), Keep::As);
        assert_eq!(kept("4.0", find("slack"), Upgrade::Newest, closed), Keep::Newer);
        assert_eq!(kept("2.0.5", find("rectangle"), Upgrade::Newest, closed), Keep::As);
        assert_eq!(kept("7.0", find("zoom"), Upgrade::Newest, closed), Keep::UpdatesItself);
        assert_eq!(kept("1.0", None, Upgrade::Newest, closed), Keep::As);
        assert_eq!(installed_versions(&mine).get("iterm2").map(String::as_str), Some("3.6"));
    }

    /// Anyone may add a folder through the daemon: one is reused only for the very same
    /// archive, by its whole hash, never by the start of it.
    #[test]
    fn a_kept_folder_is_named_by_the_whole_hash() {
        let d = std::env::temp_dir().join(format!("nami-cask-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("apps/X.app")).unwrap();
        std::fs::write(d.join("apps/X.app/x"), "x").unwrap();
        let nar = d.join("apps.nar");
        let mut w = crate::nar::HashingWriter::new(std::fs::File::create(&nar).unwrap());
        crate::nar::dump(&d.join("apps"), &mut w).unwrap();
        let hash = w.finish();
        let full = hash.trim_start_matches("sha256:");
        // Someone else's folder under the short name of the same hash isn't taken.
        std::fs::create_dir_all(dir(&d.join("root")).join(format!("x-1.0-{}", &full[..12]))).unwrap();
        let folder = add_folder(&d.join("root"), &nar, &hash, "cask-x-1.0").unwrap();
        assert_eq!(folder.file_name().unwrap().to_str().unwrap(), format!("x-1.0-{full}"));
        assert_eq!(std::fs::read_to_string(folder.join("X.app/x")).unwrap(), "x");
        assert_eq!(add_folder(&d.join("root"), &nar, &hash, "cask-x-1.0").unwrap(), folder);
        assert!(add_folder(&d.join("root"), &nar, &format!("sha256:{}", &full[..12]), "cask-x-1.0").is_err());
        crate::store::make_writable(&d).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The daily update leaves an open app as it is; `nami upgrade` doesn't.
    #[test]
    fn the_daily_update_leaves_an_open_app() {
        let mut list = list();
        list.iter_mut().find(|s| s.token == "slack").unwrap().auto_updates = false;
        let find = |t: &str| list.iter().find(|s| s.token == t);
        let (closed, open) = (|| false, || true);
        let never = || -> bool { panic!("asked whether it's open") };
        assert_eq!(kept("4.0", find("slack"), Upgrade::NewestClosed, open), Keep::Open);
        assert_eq!(kept("4.0", find("slack"), Upgrade::NewestClosed, closed), Keep::Newer);
        assert_eq!(kept("4.0", find("slack"), Upgrade::Newest, never), Keep::Newer);
        let newest = find("slack").unwrap().version.clone();
        assert_eq!(kept(&newest, find("slack"), Upgrade::NewestClosed, never), Keep::As);
        assert_eq!(kept("3.6", find("iterm2"), Upgrade::NewestClosed, never), Keep::UpdatesItself);
        assert_eq!(kept("4.0", find("slack"), Upgrade::No, never), Keep::As);
        let e = Entry { attr: "cask:slack".into(), name: entry_name("slack", "4.0"), paths: vec![] };
        assert_eq!(updates_from(&[e], find).len(), 1);
    }

    /// Open means a program runs from inside its copy in nami Apps, not one of the same name
    /// elsewhere.
    #[test]
    fn an_app_is_open_by_its_copy_in_nami_apps() {
        let s = Summary { token: "slack".into(), apps: vec!["Slack.app".into()], ..Default::default() };
        // macOS reports where a program runs without links: /private/var, not /var.
        let d = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("nami-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let folder = d.join("nami Apps");
        assert!(!is_open(&s, &folder));
        if !crate::index::MAC {
            return;
        }
        let program = folder.join("Slack.app/Contents/MacOS/Slack");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::copy("/bin/sleep", &program).unwrap();
        std::fs::create_dir_all(d.join("Other/Slack.app/Contents/MacOS")).unwrap();
        let mut running = Command::new(&program).arg("30").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let elsewhere = Summary { apps: vec!["Slack.app".into()], ..Default::default() };
        let other = Summary { apps: vec!["Discord.app".into()], ..Default::default() };
        let (here, there, not) = (is_open(&s, &folder), is_open(&elsewhere, &d.join("Other")), is_open(&other, &folder));
        running.kill().unwrap();
        let _ = running.wait();
        std::fs::remove_dir_all(&d).unwrap();
        assert!(here, "Slack runs from nami Apps");
        assert!(!there && !not);
    }
}
