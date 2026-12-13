//! `nami apply --try`: a plan's result put together in a scratch place and checked there,
//! before anything real changes.
//!
//! The packages are fetched or built into the store as an apply would: store paths are
//! content-addressed, so having them changes nothing. Then a scratch profile (bin/ of every
//! package the result has) and a scratch home (a copy of only the files the plan writes) are
//! made in nami's cache, the checks run against them, and the scratch place goes. The profile,
//! the home, the services and history stay as they were.
//!
//! The checks: each new or changed package's `checks.nami.yaml`, its program starting
//! (`--version`, then `--help`) without a missing library, each new unit file passing
//! `systemd-analyze verify`, and each file written parsing in its format. What can't be tried
//! without touching the computer (starting services, /etc, groups, Flathub's apps) is listed
//! under `not_tried`. With bubblewrap, the checks run in its sandbox: no network, the store
//! read-only, the scratch home as HOME.
//!
//! The result is kept beside the plans, by the plan's hash: `nami apply --plan-hash <hash>
//! --tried`, and an agent under `try-first: true`, apply only a plan whose try passed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::errors;
use crate::plan::Plan;
use crate::profile::{Entry, Profiles};
use crate::store::{STORE_DIR, Store};

/// What a plan's apply would switch to, as the plan built it.
#[derive(Default)]
pub struct Built {
    pub wanted: Vec<Entry>,
    pub home: Option<crate::home::HomeState>,
    pub units: Option<crate::services::ServicesState>,
    pub etc: Option<crate::etc::EtcState>,
    /// The nami file's folder, where package folders are found.
    pub base: PathBuf,
}

/// One check, as it ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// `program`, `package`, `unit` or `file`.
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub passed: bool,
    /// What it printed (its last 300 characters), or why it failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
}

/// A step of the plan the try leaves out, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotTried {
    pub what: String,
    pub why: String,
}

/// A plan's try.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tried {
    /// The plan's hash: what `--plan-hash` takes.
    pub hash: String,
    pub file: String,
    pub scope: String,
    /// Every check passed.
    pub passed: bool,
    /// `sandbox`: in bubblewrap's sandbox. `scratch`: in the scratch place, without one (no
    /// user namespaces here).
    pub ran_in: String,
    pub checks: Vec<Outcome>,
    pub not_tried: Vec<NotTried>,
    /// When, in seconds since 1970.
    pub at: u64,
}

/// A check to run.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// A program of the package starts.
    Program { package: String, program: String, path: String },
    /// A check from the package's checks.nami.yaml.
    Package { package: String, name: String, run: String, expect: String },
    /// A unit file passes `systemd-analyze verify`.
    Unit { unit: String, file: PathBuf, user: bool },
    /// A file the plan writes parses in its format. `rel`: its path in the home, or in /etc.
    File { shown: String, rel: String, path: PathBuf, format: &'static str },
}

/// How long a package's check may run, and a program's start.
const CHECK_TIME: Duration = Duration::from_secs(120);
const START_TIME: Duration = Duration::from_secs(30);

/// A checks.nami.yaml's checks: name, run, expect.
pub fn checks_of(text: &str) -> Result<Vec<(String, String, String)>, String> {
    let v: serde_yaml::Value = crate::yaml_text::from_str(text).map_err(|e| format!("{e:#}"))?;
    let Some(m) = v.as_mapping() else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for (k, c) in m {
        let Some(name) = k.as_str() else { continue };
        if name == "format" && c.is_number() {
            continue;
        }
        let get = |key: &str| c.get(key).and_then(serde_yaml::Value::as_str).map(String::from);
        match (get("run"), get("expect")) {
            (Some(run), Some(expect)) => out.push((name.to_string(), run, expect)),
            _ => return Err(format!("check {name:?} needs run: and expect:")),
        }
    }
    Ok(out)
}

/// Whether a package file sets something up besides its program: its checks then need a
/// computer it has set up, which a scratch place isn't.
pub fn sets_up(text: &str) -> bool {
    use crate::effects::Effect;
    crate::effects::of_text(text, crate::effects::Scope::System, crate::index::MAC).iter().any(|e| !matches!(e, Effect::Build { .. } | Effect::Download { .. } | Effect::Program { .. } | Effect::Source { .. }))
}

/// The programs to start of a package with these bin/ names: its main program, else the one
/// of its name, else its first three.
pub fn programs_of(bins: &[String], main: Option<&str>, pname: &str) -> Vec<String> {
    if let Some(m) = main.filter(|m| bins.iter().any(|b| b == m)) {
        return vec![m.to_string()];
    }
    if bins.iter().any(|b| b == pname) {
        return vec![pname.to_string()];
    }
    let mut all = bins.to_vec();
    all.sort();
    all.truncate(3);
    all
}

/// A file's format by its name, when nami reads it.
pub fn format_of(rel: &str) -> Option<&'static str> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    Some(match ext.as_str() {
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "kdl" => "kdl",
        "sh" | "bash" => "sh",
        _ => return None,
    })
}

/// Whether `text` reads as `format` (sh is read by bash -n, in the runner).
pub fn parses(format: &str, text: &str) -> Result<(), String> {
    match format {
        "json" => serde_json::from_str::<serde_json::Value>(text).map(drop).map_err(|e| e.to_string()),
        "toml" => text.parse::<toml::Table>().map(drop).map_err(|e| e.to_string().lines().next().unwrap_or_default().to_string()),
        "yaml" => serde_yaml::from_str::<serde_yaml::Value>(text).map(drop).map_err(|e| e.to_string()),
        "kdl" => kdl::KdlDocument::parse(text).map(drop).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// The words a program says when it can't find its libraries.
const MISSING_LIBRARY: &[&str] = &["error while loading shared libraries", "cannot open shared object file", "symbol lookup error", "Library not loaded", "version `GLIBC"];

/// Whether a program started, from each attempt's exit code and output (`--version`, then
/// `--help`). 124 is `timeout`'s: still running, so it started.
pub fn judge(attempts: &[(i32, String)]) -> Result<String, String> {
    for (rc, out) in attempts {
        if let Some(w) = MISSING_LIBRARY.iter().find(|w| out.contains(*w)) {
            let line = out.lines().find(|l| l.contains(w)).unwrap_or(w).trim().to_string();
            return Err(format!("a library is missing: {line}"));
        }
        if *rc == 0 {
            return Ok(first(out));
        }
    }
    let Some((rc, out)) = attempts.last() else { return Err("it didn't run".into()) };
    match rc {
        124 => Ok("still running after 10 s: it started".into()),
        126 | 127 => Err(format!("it can't start (exit {rc}): {}", last(out))),
        r if *r > 128 => Err(format!("it crashed (signal {}): {}", r - 128, last(out))),
        r => Ok(format!("exit {r}: {}", last(out))),
    }
}

/// What a program says first: its name and version, as --version prints them.
fn first(s: &str) -> String {
    s.trim().chars().take(300).collect()
}

fn last(s: &str) -> String {
    let t = s.trim();
    let n = t.chars().count();
    if n > 300 { t.chars().skip(n - 300).collect() } else { t.to_string() }
}

/// What a plan does that a try leaves out: the steps that touch the computer itself.
pub fn not_tried_of(plan: &Plan) -> Vec<NotTried> {
    use crate::effects::Effect;
    let mut out = Vec::new();
    for l in plan.services.iter().filter(|l| !l.starts_with('(')) {
        out.push(NotTried { what: l.clone(), why: "it starts, stops or writes a service on this computer".into() });
    }
    for f in &plan.files {
        out.push(NotTried { what: f.clone(), why: "it writes /etc, the computer's own".into() });
    }
    for e in &plan.effects {
        let why = match &e.effect {
            Effect::Group { .. } => "it changes the computer's groups",
            Effect::Launchd { .. } => "launchd starts it as the change applies",
            Effect::Setting { .. } if plan.scope == "system" => "it changes the computer as the change applies",
            Effect::Setting { .. } => "it takes effect as the change applies",
            _ => continue,
        };
        let what = match &e.package {
            Some(p) => format!("{p}: {}", e.text),
            None => e.text.clone(),
        };
        out.push(NotTried { what, why: why.into() });
    }
    let store = format!("{STORE_DIR}/");
    for (entry, source, paths) in plan.packages.add.iter().map(|p| (&p.entry, &p.source, &p.paths)).chain(plan.packages.change.iter().map(|c| (&c.entry, &c.source, &c.paths))) {
        if paths.is_empty() || !paths.iter().all(|p| p.starts_with(&store)) {
            out.push(NotTried { what: format!("install {entry}"), why: format!("{source} installs it only as the change applies") });
        }
    }
    out
}

/// The checks of a package the plan adds or changes, from its checks.nami.yaml: in its folder
/// here, in its community repo as fetched, or nami's own for a catalog name.
pub fn package_checks(entry: &str, base: &Path) -> Result<Vec<Want>, NotTried> {
    let read = |dir: &Path| -> Option<(String, String)> {
        let checks = std::fs::read_to_string(crate::oldnames::find_in(dir, "checks.nami.yaml")).ok()?;
        let package = std::fs::read_to_string(crate::oldnames::find_in(dir, crate::build::RECIPE_FILE)).unwrap_or_default();
        Some((checks, package))
    };
    let found = if let Some((_, dir)) = crate::config::folder_of(entry).filter(|_| crate::config::is_plain_entry(entry)) {
        // A folder that sets up the catalog's program (`extends: hello`): its checks.
        read(&dir)
    } else if crate::build::Builder::is_recipe(entry) {
        let at = base.join(entry);
        if at.is_dir() { read(&at) } else { None }
    } else if crate::community::is_recipe_address(entry) {
        crate::community::fetched(entry).and_then(|(dir, _)| read(&dir))
    } else if crate::config::is_plain_entry(entry) {
        let name = crate::index::split_version(entry).0;
        crate::new::checks_text(name).map(|c| (c.to_string(), crate::new::package_text(name).unwrap_or_default().to_string()))
    } else {
        None
    };
    let Some((checks, package)) = found else { return Ok(Vec::new()) };
    if sets_up(&package) {
        return Err(NotTried { what: format!("{entry}'s checks"), why: "its package sets up the computer (services, files, groups), so its checks need a computer it has set up".into() });
    }
    let list = checks_of(&checks).map_err(|e| NotTried { what: format!("{entry}'s checks"), why: format!("its checks.nami.yaml doesn't read: {e}") })?;
    // Named by the folder that has them, when a folder sets up the catalog's program.
    let label = crate::config::folder_of(entry).filter(|_| crate::config::is_plain_entry(entry)).map_or_else(|| entry.to_string(), |(path, _)| path);
    Ok(list.into_iter().map(|(name, run, expect)| Want::Package { package: label.clone(), name, run, expect }).collect())
}

/// The bin/ names in a store path, as the store keeps it.
fn bins_in(store: &Store, path: &str) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(store.phys(path).join("bin")).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str().map(String::from)).filter(|n| !n.starts_with('.')).collect();
    out.sort();
    out
}

/// A tree's content, following links, to tell whether a file the plan writes differs.
fn digest_tree(p: &Path) -> Option<String> {
    fn walk(p: &Path, h: &mut Vec<u8>, depth: usize) -> Option<()> {
        let meta = std::fs::metadata(p).ok()?;
        if meta.is_dir() {
            if depth > 16 {
                return Some(());
            }
            let mut names: Vec<_> = std::fs::read_dir(p).ok()?.flatten().map(|e| e.file_name()).collect();
            names.sort();
            for n in names {
                h.extend(n.as_encoded_bytes());
                h.push(0);
                walk(&p.join(&n), h, depth + 1)?;
            }
        } else {
            h.extend(crate::catalog::sha256_hex(&std::fs::read(p).ok()?).as_bytes());
        }
        Some(())
    }
    let mut h = Vec::new();
    walk(p, &mut h, 0)?;
    Some(crate::catalog::sha256_hex(&h))
}

/// The home entries the plan writes: new ones, and those whose content changes.
pub fn written_home(store: &Store, old: Option<&crate::home::HomeState>, new: &crate::home::HomeState) -> Vec<String> {
    new.files
        .iter()
        .filter(|rel| match old.filter(|o| o.files.contains(rel)) {
            None => true,
            Some(o) => digest_tree(&store.phys(&o.path).join(rel)) != digest_tree(&store.phys(&new.path).join(rel)),
        })
        .cloned()
        .collect()
}

/// Copies `src` to `dest`, following links: what the home would read.
fn copy_followed(src: &Path, dest: &Path) -> std::io::Result<()> {
    if std::fs::metadata(src)?.is_dir() {
        std::fs::create_dir_all(dest)?;
        for e in std::fs::read_dir(src)?.flatten() {
            copy_followed(&e.path(), &dest.join(e.file_name()))?;
        }
        return Ok(());
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::copy(src, dest)?;
    let mut perm = std::fs::metadata(dest)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(dest, perm)
}

/// The files under `p`, relative to `root`.
fn files_under(root: &Path, rel: &str) -> Vec<String> {
    let p = root.join(rel);
    if !p.is_dir() {
        return vec![rel.to_string()];
    }
    let mut out = Vec::new();
    for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
        if let Some(n) = e.file_name().to_str() {
            out.extend(files_under(root, &format!("{rel}/{n}")));
        }
    }
    out.sort();
    out
}

/// Where the checks run.
enum Runner {
    Sandbox(crate::community::CheckSandbox),
    /// No user namespaces here: the scratch place, without a sandbox.
    Plain { bash: String, path: String, home: PathBuf },
}

impl Runner {
    fn command(&self, script: &str, args: &[&str]) -> std::process::Command {
        match self {
            Runner::Sandbox(s) => s.command(script, args),
            Runner::Plain { bash, path, home } => {
                let mut cmd = std::process::Command::new(bash);
                cmd.args(["-c", script, "check"]).args(args);
                cmd.env_clear().env("PATH", path).env("HOME", home).env("LANG", "C.UTF-8").current_dir(home);
                cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
                cmd
            }
        }
    }

    /// The scratch home as the checks see it.
    fn home(&self) -> String {
        match self {
            Runner::Sandbox(_) => "/try/home".into(),
            Runner::Plain { home, .. } => home.display().to_string(),
        }
    }

    fn word(&self) -> &'static str {
        match self {
            Runner::Sandbox(_) => "sandbox",
            Runner::Plain { .. } => "scratch",
        }
    }
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain(["/usr/bin".into(), "/bin".into()]).map(|d| d.join(name)).find(|p| p.is_file())
}

/// The checks for what the plan adds or changes, and what it leaves out.
pub fn select(store: &Store, plan: &Plan, built: &Built, old: Option<&crate::profile::Manifest>, index: Option<&crate::index::Index>, scratch_home: &Path) -> (Vec<Want>, Vec<NotTried>) {
    let mut wants = Vec::new();
    let mut not_tried = not_tried_of(plan);
    let store_prefix = format!("{STORE_DIR}/");
    let new: Vec<&String> = plan.packages.add.iter().map(|p| &p.entry).chain(plan.packages.change.iter().map(|c| &c.entry)).collect();
    for entry in &new {
        let Some(e) = built.wanted.iter().find(|w| &&w.attr == entry) else { continue };
        let paths: Vec<&String> = e.paths.iter().filter(|p| p.starts_with(&store_prefix)).collect();
        if paths.is_empty() {
            continue;
        }
        let main = index.and_then(|i| i.get(crate::index::split_version(entry).0).ok()).and_then(|p| p.main_program.clone());
        let pname = crate::tell::name_version(&e.name).0;
        for p in &paths {
            let bins = bins_in(store, p);
            for prog in programs_of(&bins, main.as_deref(), &pname) {
                wants.push(Want::Program { package: entry.to_string(), path: format!("{p}/bin/{prog}"), program: prog });
            }
        }
        match package_checks(entry, &built.base) {
            Ok(w) => wants.extend(w),
            Err(n) => not_tried.push(n),
        }
    }
    // The unit files it adds or changes.
    if let Some(units) = &built.units {
        let had = old.and_then(|m| m.services.as_ref());
        let analyze = which("systemd-analyze");
        for u in &units.units {
            if had.is_some_and(|h| h.units.iter().any(|o| o.name == u.name && o.hash == u.hash)) {
                continue;
            }
            match (&analyze, crate::index::MAC) {
                (_, true) => not_tried.push(NotTried { what: format!("{} (launchd job)", u.name), why: "launchd has no check for a job's file".into() }),
                (None, false) => not_tried.push(NotTried { what: format!("{}'s unit file", u.name), why: "systemd-analyze isn't on this computer".into() }),
                (Some(_), false) => wants.push(Want::Unit { unit: u.name.clone(), file: store.phys(&units.path).join(&u.name), user: units.user }),
            }
        }
    }
    // The home's files it writes: copied into the scratch home, each read in its format.
    if let Some(home) = &built.home {
        let old_home = old.and_then(|m| m.home.as_ref());
        for rel in written_home(store, old_home, home) {
            let src = store.phys(&home.path).join(&rel);
            if let Err(e) = copy_followed(&src, &scratch_home.join(&rel)) {
                not_tried.push(NotTried { what: format!("~/{rel}"), why: format!("it doesn't copy into the scratch home: {e}") });
                continue;
            }
            for f in files_under(scratch_home, &rel) {
                match format_of(&f) {
                    Some(format) => wants.push(Want::File { shown: format!("~/{f}"), path: scratch_home.join(&f), rel: f, format }),
                    None => not_tried.push(NotTried { what: format!("~/{f}"), why: "nami reads no format for it: it's copied, not checked".into() }),
                }
            }
        }
        for s in &home.secret_files {
            not_tried.push(NotTried { what: format!("~/{}", s.rel), why: "it has a secret, opened only as the change applies".into() });
        }
    }
    // /etc's files it writes: each read in its format (writing them isn't tried).
    if let Some(etc) = &built.etc {
        let had = old.and_then(|m| m.etc.as_ref());
        for f in &etc.files {
            if had.is_some_and(|h| h.files.iter().any(|o| o.path == f.path && o.hash == f.hash)) {
                continue;
            }
            if let Some(format) = format_of(&f.path) {
                let rel = f.path.trim_start_matches("/etc/").trim_start_matches('/').to_string();
                wants.push(Want::File { shown: f.path.clone(), path: store.phys(&etc.path).join(&rel), rel: String::new(), format });
            }
        }
    }
    (wants, not_tried)
}

fn run_one(runner: &Runner, want: &Want) -> Outcome {
    let o = |kind: &str, name: String| Outcome { kind: kind.into(), name, package: None, command: None, expect: None, file: None, passed: false, output: String::new() };
    match want {
        Want::Program { package, program, path } => {
            let mut out = Outcome { package: Some(package.clone()), command: Some(format!("{program} --version")), ..o("program", format!("{program} starts")) };
            let script = "for a in --version --help; do out=$(timeout 10 \"$1\" \"$a\" </dev/null 2>&1); rc=$?; printf '%s\\n@rc=%s\\n' \"$out\" \"$rc\"; [ \"$rc\" = 0 ] && exit 0; done; exit 0";
            match crate::community::run_for(runner.command(script, &[path]), START_TIME) {
                Ok((_, said)) => {
                    let attempts = attempts_of(&said);
                    if attempts.len() > 1 {
                        out.command = Some(format!("{program} --help"));
                    }
                    match judge(&attempts) {
                        Ok(s) => (out.passed, out.output) = (true, s),
                        Err(s) => out.output = s,
                    }
                }
                Err(e) => out.output = format!("it didn't run: {e:#}"),
            }
            out
        }
        Want::Package { package, name, run, expect } => {
            let mut out = Outcome { package: Some(package.clone()), command: Some(run.clone()), expect: Some(expect.clone()), ..o("package", name.clone()) };
            let script = "out=$(sh -c \"$1\" 2>&1 </dev/null); printf '%s' \"$out\" | tail -c 300; printf '%s\\n' \"$out\" | grep -Eq -- \"$2\"";
            match crate::community::run_for(runner.command(script, &[run, expect]), CHECK_TIME) {
                Ok((ok, said)) => {
                    out.passed = ok;
                    out.output = if ok { last(&said) } else { format!("{} doesn't match {expect:?}", last(&said)) };
                }
                Err(e) => out.output = format!("it didn't run: {e:#}"),
            }
            out
        }
        Want::Unit { unit, file, user } => {
            let mut out = Outcome { file: Some(file.display().to_string()), command: Some(format!("systemd-analyze{} verify {unit}", if *user { " --user" } else { "" })), ..o("unit", format!("{unit} verifies")) };
            let mut cmd = std::process::Command::new(which("systemd-analyze").unwrap_or_else(|| "systemd-analyze".into()));
            if *user {
                cmd.arg("--user");
            }
            cmd.args(["verify", "--man=no"]).arg(file).stdin(std::process::Stdio::null());
            match cmd.output() {
                Ok(r) => {
                    let said = format!("{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
                    out.passed = r.status.success();
                    out.output = last(&said);
                }
                Err(e) => out.output = format!("systemd-analyze didn't run: {e}"),
            }
            out
        }
        Want::File { shown, rel, path, format } => {
            let mut out = Outcome { file: Some(shown.clone()), ..o("file", format!("{shown} reads as {}", format.to_uppercase())) };
            if *format == "sh" {
                let inside = if rel.is_empty() { path.display().to_string() } else { format!("{}/{rel}", runner.home()) };
                out.command = Some(format!("bash -n {shown}"));
                match crate::community::run_for(runner.command("bash -n \"$1\" 2>&1", &[&inside]), START_TIME) {
                    Ok((ok, said)) => (out.passed, out.output) = (ok, last(&said)),
                    Err(e) => out.output = format!("it didn't run: {e:#}"),
                }
                return out;
            }
            match std::fs::read_to_string(path) {
                Ok(text) => match parses(format, &text) {
                    Ok(()) => out.passed = true,
                    Err(e) => out.output = e,
                },
                Err(e) => out.output = format!("it doesn't read: {e}"),
            }
            out
        }
    }
}

/// `--version`'s and `--help`'s exit codes and output, as the script printed them.
fn attempts_of(said: &str) -> Vec<(i32, String)> {
    let mut out = Vec::new();
    let mut text = String::new();
    for line in said.split_inclusive('\n') {
        match line.trim_end().strip_prefix("@rc=").and_then(|r| r.parse().ok()) {
            Some(rc) => out.push((rc, std::mem::take(&mut text))),
            None => text.push_str(line),
        }
    }
    out
}

/// Builds the plan's result, puts it together in a scratch place, checks it there and keeps
/// the result. Nothing of the person's or the computer's changes.
pub fn run(store: &Store, profiles: &Profiles, plan: &Plan, built: &Built) -> Result<Tried> {
    let wanted: Vec<String> = built.wanted.iter().flat_map(|e| e.paths.iter()).filter(|p| p.starts_with(&format!("{STORE_DIR}/"))).cloned().collect();
    store.realise(&wanted)?;
    let scratch = dir(&store.cache_dir()).join(format!("{}-{}", &plan.hash[..12], std::process::id()));
    if scratch.exists() {
        crate::store::remove_tree(&scratch)?;
    }
    let (profile, home) = (scratch.join("profile"), scratch.join("home"));
    std::fs::create_dir_all(profile.join("bin"))?;
    std::fs::create_dir_all(&home)?;
    let result = (|| {
        // The scratch profile: every package's programs, the first of a name winning.
        for e in &built.wanted {
            for p in e.paths.iter().filter(|p| p.starts_with(STORE_DIR)) {
                for b in bins_in(store, p) {
                    let link = profile.join("bin").join(&b);
                    if link.symlink_metadata().is_err() {
                        std::os::unix::fs::symlink(format!("{p}/bin/{b}"), &link)?;
                    }
                }
            }
        }
        let index = crate::index::Index::load(store).ok();
        let sandbox = index.as_ref().and_then(|i| crate::community::CheckSandbox::for_try(store, i, &profile, &home).ok()).filter(|s| s.works());
        let runner = match sandbox {
            Some(s) => Runner::Sandbox(s),
            None => Runner::Plain {
                bash: which("bash").unwrap_or_else(|| "/bin/sh".into()).display().to_string(),
                path: format!("{}:/usr/bin:/bin", profile.join("bin").display()),
                home: home.clone(),
            },
        };
        let old = profiles.current()?;
        let (wants, not_tried) = select(store, plan, built, old.as_ref(), index.as_ref(), &home);
        let checks: Vec<Outcome> = wants.iter().map(|w| run_one(&runner, w)).collect();
        Ok::<_, anyhow::Error>(Tried {
            hash: plan.hash.clone(),
            file: plan.file.clone(),
            scope: plan.scope.clone(),
            passed: checks.iter().all(|c| c.passed),
            ran_in: runner.word().into(),
            checks,
            not_tried,
            at: crate::tell::now(),
        })
    })();
    let _ = crate::store::remove_tree(&scratch);
    let tried = result?;
    keep(&dir(&store.cache_dir()), &tried);
    Ok(tried)
}

/// Where tries are kept: beside the plans, in the store's cache.
pub fn dir(cache: &Path) -> PathBuf {
    cache.join("tries")
}

/// Keep a try, by its plan's hash; the last few are kept.
pub fn keep(dir: &Path, tried: &Tried) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join(format!("{}.json", tried.hash)), serde_json::to_vec(tried).unwrap_or_default());
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort();
    let extra = all.len().saturating_sub(20);
    for (_, p) in all.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
}

/// The try of the plan with this hash, if there was one.
pub fn kept(dir: &Path, hash: &str) -> Option<Tried> {
    let t: Tried = serde_json::from_slice(&std::fs::read(dir.join(format!("{hash}.json"))).ok()?).ok()?;
    (t.hash == hash).then_some(t)
}

/// What asks for a passing try before an apply.
pub enum Gate {
    /// `--tried`.
    Flag,
    /// An agent's rules: `try-first: true` in that file.
    TryFirst { agent: String, rules: Option<PathBuf>, editing: bool },
}

/// An apply of `plan` goes ahead only if its try passed. Else nothing changes, and the error
/// says how to try it, or which checks failed.
pub fn require(dir: &Path, plan: &Plan, gate: &Gate) -> Result<Tried> {
    let short = &plan.hash[..12.min(plan.hash.len())];
    let sys = if plan.scope == "system" { " --system" } else { "" };
    match kept(dir, &plan.hash) {
        Some(t) if t.passed => Ok(t),
        Some(t) => {
            let failed: Vec<String> = t.checks.iter().filter(|c| !c.passed).map(|c| c.name.clone()).collect();
            Err(errors::reasoned(
                errors::Code::Denied,
                "try_failed",
                format!("plan {short} failed its try: {}; nothing was changed", failed.join("; ")),
                format!("Change the setup so its checks pass, then plan and try again. `nami apply{sys} --try --plan-hash {}` shows each check.", plan.hash),
                serde_json::json!({ "hash": plan.hash, "failed": failed }),
            ))
        }
        None => {
            let why = match gate {
                Gate::Flag => "--tried asks for a passing try".to_string(),
                Gate::TryFirst { agent, rules, .. } => {
                    let file = rules.as_ref().map_or_else(|| crate::agents::person_file().display().to_string(), |f| f.display().to_string());
                    format!("{agent}'s rules ask for one (try-first: true in {file})")
                }
            };
            let command = format!("nami apply{sys} --try --plan-hash {}", plan.hash);
            let (hint, fix) = match gate {
                Gate::TryFirst { editing: true, .. } => (
                    format!("Make the change with `nami config`, then plan it with `nami apply{sys} --plan --json`, try the plan's hash with --try, and apply the hash."),
                    serde_json::json!({ "description": "Make the change with `nami config`, then plan it, try it and apply its hash", "command": format!("nami apply{sys} --plan --json") }),
                ),
                _ => (format!("Try it: `{command}`. If it passes, apply it again."), serde_json::json!({ "description": "Try the plan; apply it if it passes", "command": format!("{command} --json") })),
            };
            Err(errors::reasoned(errors::Code::Denied, "needs_try", format!("plan {short} hasn't been tried, and {why}; nothing was changed"), hint, serde_json::json!({ "hash": plan.hash, "fix": fix })))
        }
    }
}

/// The try as people read it.
pub fn human(t: &Tried) -> Vec<String> {
    let mut out = Vec::new();
    for c in &t.checks {
        let mark = if c.passed { "✓" } else { "✗" };
        let what = match (&c.package, c.kind.as_str()) {
            (Some(p), "package") => format!("{p}: {}", c.name),
            _ => c.name.clone(),
        };
        out.push(if c.passed || c.output.is_empty() { format!("{mark} {what}") } else { format!("{mark} {what}: {}", c.output.lines().last().unwrap_or_default()) });
    }
    for n in &t.not_tried {
        out.push(format!("· not tried: {} ({})", n.what, n.why));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Change, Package, Packages, Planned};

    fn a_plan() -> Plan {
        Plan {
            file: "/home/ada/.config/nami/user.nami.yaml".into(),
            scope: "user".into(),
            packages: Packages {
                add: vec![
                    Package { entry: "ripgrep".into(), name: "ripgrep-14.1.1".into(), source: "nixpkgs".into(), paths: vec!["/nix/store/aaa-ripgrep-14.1.1".into()], ..Default::default() },
                    Package { entry: "flathub:org.gimp.GIMP".into(), name: "org.gimp.GIMP".into(), source: "flathub".into(), ..Default::default() },
                ],
                change: vec![Change { entry: "cask:ghostty".into(), name: "ghostty".into(), source: "cask".into(), paths: vec!["/Applications/Ghostty.app".into()], ..Default::default() }],
                ..Default::default()
            },
            services: vec!["start web.service".into(), "(services won't start or stop here: no running systemd)".into()],
            files: vec!["write /etc/caddy/Caddyfile".into()],
            effects: vec![
                Planned { file: "user.nami.yaml".into(), package: Some("docker".into()), text: "group docker created".into(), effect: crate::effects::Effect::Group { name: "docker".into(), members: String::new() } },
                Planned { file: "user.nami.yaml".into(), package: None, text: "shell init (zsh): x".into(), effect: crate::effects::Effect::Shell { shells: vec!["zsh".into()], lines: Default::default() } },
            ],
            ..Default::default()
        }
        .seal()
    }

    #[test]
    fn what_a_try_leaves_out_is_said() {
        let n: Vec<String> = not_tried_of(&a_plan()).iter().map(|n| n.what.clone()).collect();
        assert_eq!(n, ["start web.service", "write /etc/caddy/Caddyfile", "docker: group docker created", "install flathub:org.gimp.GIMP", "install cask:ghostty"]);
        // A store path is tried; shell lines go into files that are.
        assert!(!n.iter().any(|w| w.contains("ripgrep") || w.contains("zsh")));
    }

    #[test]
    fn which_programs_start() {
        let bins = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(programs_of(&bins(&["rg"]), Some("rg"), "ripgrep"), ["rg"]);
        assert_eq!(programs_of(&bins(&["hello"]), None, "hello"), ["hello"]);
        assert_eq!(programs_of(&bins(&["z", "a", "c", "b"]), Some("missing"), "pkg"), ["a", "b", "c"]);
        assert!(programs_of(&[], None, "lib").is_empty(), "a library has no program to start");
    }

    #[test]
    fn a_program_starts_or_says_why_not() {
        assert!(judge(&[(0, "ripgrep 14.1.1\n".into())]).is_ok());
        // --version unknown, --help works.
        assert!(judge(&[(2, "unknown option".into()), (0, "usage".into())]).is_ok());
        let e = judge(&[(127, "rg: error while loading shared libraries: libpcre2-8.so.0: cannot open shared object file: No such file or directory\n".into())]).unwrap_err();
        assert!(e.starts_with("a library is missing: rg: error while loading shared libraries: libpcre2-8.so.0"), "{e}");
        assert!(judge(&[(127, "not found".into()), (127, "not found".into())]).unwrap_err().contains("can't start (exit 127)"));
        assert!(judge(&[(139, String::new()), (139, String::new())]).unwrap_err().contains("crashed (signal 11)"));
        assert!(judge(&[(1, "no".into()), (124, String::new())]).unwrap().contains("still running"));
        assert!(judge(&[(1, "bad flag".into()), (1, "bad flag".into())]).is_ok(), "it started and said no");
        assert_eq!(attempts_of("rg 14\n@rc=0\n"), vec![(0, "rg 14\n".to_string())]);
        assert_eq!(attempts_of("a\n@rc=2\nb\nc\n@rc=0\n"), vec![(2, "a\n".to_string()), (0, "b\nc\n".to_string())]);
    }

    #[test]
    fn written_files_are_read_in_their_format() {
        assert_eq!(format_of(".config/zed/settings.json"), Some("json"));
        assert_eq!(format_of(".config/starship.toml"), Some("toml"));
        assert_eq!(format_of(".config/niri/config.kdl"), Some("kdl"));
        assert_eq!(format_of(".config/nami/env.sh"), Some("sh"));
        assert_eq!(format_of(".gitconfig"), None);
        assert!(parses("json", "{\"a\": 1}").is_ok() && parses("json", "{a: 1}").is_err());
        assert!(parses("toml", "a = 1").is_ok() && parses("toml", "a = ").is_err());
        assert!(parses("yaml", "a: [1").is_err() && parses("yaml", "a: 1").is_ok());
        assert!(parses("kdl", "node 1").is_ok() && parses("kdl", "node {").is_err());
    }

    #[test]
    fn a_packages_checks_are_found_and_kept_to_what_a_scratch_place_can_try() {
        let d = std::env::temp_dir().join(format!("nami-try-checks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("packages/hi")).unwrap();
        std::fs::write(d.join("packages/hi/package.nami.yaml"), "extends: hello\n").unwrap();
        std::fs::write(d.join("packages/hi/checks.nami.yaml"), "format: 1\n\"says hello\":\n  run: hello\n  expect: ^Hello\n").unwrap();
        let w = package_checks("./packages/hi", &d).unwrap();
        assert_eq!(w, vec![Want::Package { package: "./packages/hi".into(), name: "says hello".into(), run: "hello".into(), expect: "^Hello".into() }]);
        // Listed by its folder, it's the catalog's hello: the folder's checks, by the folder's name.
        crate::config::merged("packages:\n  - ./packages/hi\n", "user.nami.yaml", &d).unwrap();
        assert_eq!(package_checks("hello", &d).unwrap(), vec![Want::Package { package: "./packages/hi".into(), name: "says hello".into(), run: "hello".into(), expect: "^Hello".into() }]);
        // One that sets up the computer: its checks need that computer.
        std::fs::create_dir_all(d.join("packages/web")).unwrap();
        std::fs::write(d.join("packages/web/package.nami.yaml"), "extends: caddy\nservices:\n  - caddy:\n      run: caddy run\n").unwrap();
        std::fs::write(d.join("packages/web/checks.nami.yaml"), "up:\n  run: curl localhost\n  expect: ok\n").unwrap();
        let n = package_checks("./packages/web", &d).unwrap_err();
        assert!(n.why.contains("sets up the computer"), "{n:?}");
        // No checks file: none.
        assert!(package_checks("./packages/none", &d).unwrap().is_empty());
        std::fs::write(d.join("packages/hi/checks.nami.yaml"), "broken:\n  run: x\n").unwrap();
        assert!(package_checks("./packages/hi", &d).unwrap_err().why.contains("needs run: and expect:"));
        // nami's own: the printing checks need a computer it has set up.
        assert!(package_checks("cups", &d).is_err());
        assert!(checks_of("a:\n  run: x\n  expect: y\nb:\n  run: z\n  expect: w\n").unwrap().len() == 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tries_are_kept_by_hash_and_the_gate_holds() {
        let d = std::env::temp_dir().join(format!("nami-try-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let plan = a_plan();
        let gate = Gate::Flag;
        // Never tried: needs_try, its fix the try.
        let e = require(&d, &plan, &gate).unwrap_err();
        let v = errors::json_of(&e);
        assert_eq!((v["error"]["code"].as_str(), v["error"]["reason"].as_str()), (Some("denied"), Some("needs_try")));
        assert_eq!(v["error"]["fix"]["command"], format!("nami apply --try --plan-hash {} --json", plan.hash));
        assert_eq!(v["error"]["hash"], plan.hash);
        // Through the daemon only its words come back: the same reason and fix.
        let (code, hint) = errors::classify(&e);
        let words = errors::coded_hint(errors::by_words(&e.to_string()), e.to_string(), hint.unwrap());
        assert_eq!(code, errors::by_words(&e.to_string()));
        let w = errors::json_with_args(&words, &["apply".into(), "--plan-hash".into(), plan.hash.clone()]);
        assert_eq!((w["error"]["reason"].as_str(), w["error"]["fix"]["command"].clone()), (Some("needs_try"), v["error"]["fix"]["command"].clone()));
        // Tried and failed: try_failed, with the checks that failed.
        let mut t = Tried { hash: plan.hash.clone(), file: plan.file.clone(), scope: "user".into(), passed: false, ran_in: "sandbox".into(), checks: vec![Outcome { kind: "package".into(), name: "says goodbye".into(), package: Some("./packages/hi".into()), command: Some("hello".into()), expect: Some("Goodbye".into()), file: None, passed: false, output: "Hello, world! doesn't match \"Goodbye\"".into() }], not_tried: vec![], at: 1 };
        keep(&d, &t);
        assert_eq!(kept(&d, &plan.hash).as_ref(), Some(&t));
        let v = errors::json_of(&require(&d, &plan, &gate).unwrap_err());
        assert_eq!(v["error"]["reason"], "try_failed");
        assert_eq!(v["error"]["failed"], serde_json::json!(["says goodbye"]));
        // Passed: on.
        t.passed = true;
        t.checks[0].passed = true;
        keep(&d, &t);
        assert!(require(&d, &plan, &gate).is_ok());
        // Another plan's try is no try of this one.
        let mut other = a_plan();
        other.files.push("write /etc/x".into());
        let other = other.seal();
        assert!(require(&d, &other, &gate).is_err());
        assert!(kept(&d, &plan.hash[..12]).is_none(), "the whole hash, as the plan is now");
        // Only the last 20 are kept.
        for i in 0..25 {
            keep(&d, &Tried { hash: format!("{i:064}"), ..t.clone() });
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 20);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn try_first_names_the_rules_and_says_how_when_editing() {
        let d = std::env::temp_dir().join(format!("nami-try-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let plan = a_plan();
        let gate = Gate::TryFirst { agent: "claude-code".into(), rules: Some("/home/ada/.config/nami/agents.nami.yaml".into()), editing: false };
        let e = require(&d, &plan, &gate).unwrap_err();
        assert!(e.to_string().contains("claude-code's rules ask for one (try-first: true in /home/ada/.config/nami/agents.nami.yaml)"), "{e}");
        // An install's edit is put back: the fix is to make it with nami config, then plan.
        let gate = Gate::TryFirst { agent: "claude-code".into(), rules: None, editing: true };
        let v = errors::json_of(&require(&d, &plan, &gate).unwrap_err());
        assert_eq!(v["error"]["fix"]["command"], "nami apply --plan --json");
        let mut sys = a_plan();
        sys.scope = "system".into();
        let sys = sys.seal();
        let v = errors::json_of(&require(&d, &sys, &Gate::Flag).unwrap_err());
        assert_eq!(v["error"]["fix"]["command"], format!("nami apply --system --try --plan-hash {} --json", sys.hash));
    }
}
