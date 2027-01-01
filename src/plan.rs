//! `nami apply --plan`: what an apply would do, as data, with a hash of it; and `nami apply
//! --plan-hash`, which applies only while the plan is still the one with that hash.
//!
//! The hash covers what decides the change: each file's own values, nami.lock, the catalog,
//! what's installed now and what would be, the services' and /etc files' steps and the
//! effects. What's downloaded or built to get there isn't in it: that's only how.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::effects::Effect;
use crate::errors;

/// A package the plan adds or removes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Package {
    /// As the file lists it: `ripgrep`, `github:ada/pkgs/packages/bat`, `flathub:org.gimp.GIMP`.
    pub entry: String,
    /// Its store name: `ripgrep-14.1.1`.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// nixpkgs, community, github, gitlab, forgejo, recipe, aur, a language's registry, flathub, cask, formula, appstore, bundle.
    pub source: String,
    /// The file that lists it, when nami knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

/// A package the plan moves to another build.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub entry: String,
    pub name: String,
    pub from: String,
    pub to: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Packages {
    pub add: Vec<Package>,
    pub remove: Vec<Package>,
    pub change: Vec<Change>,
}

/// What the apply downloads: store paths no binary cache had are built here instead.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Downloads {
    pub count: usize,
    /// Their size on disk, unpacked.
    pub bytes: u64,
}

/// One effect, with the file (and package) it comes from and nami's line for it. As data it's the
/// effect's own keys beside `file`, `package` and `text`; a setting's own `text` is `detail` there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "serde_json::Value", into = "serde_json::Value")]
pub struct Planned {
    pub file: String,
    pub package: Option<String>,
    pub text: String,
    pub effect: Effect,
}

impl From<Planned> for serde_json::Value {
    fn from(p: Planned) -> serde_json::Value {
        let mut v = serde_json::to_value(&p.effect).unwrap_or_default();
        if let Some(own) = v.get("text").cloned() {
            v["detail"] = own;
        }
        v["file"] = p.file.into();
        v["text"] = p.text.into();
        if let Some(package) = p.package {
            v["package"] = package.into();
        }
        v
    }
}

impl TryFrom<serde_json::Value> for Planned {
    type Error = String;

    fn try_from(mut v: serde_json::Value) -> Result<Planned, String> {
        let get = |k: &str| v.get(k).and_then(serde_json::Value::as_str).map(String::from);
        let (file, package, text, detail) = (get("file").ok_or("an effect without its file")?, get("package"), get("text").ok_or("an effect without its text")?, get("detail"));
        if let Some(d) = detail {
            v["text"] = d.into();
        }
        Ok(Planned { file, package, text, effect: serde_json::from_value(v).map_err(|e| e.to_string())? })
    }
}

/// What decides the plan besides its steps, kept with a plan to say what changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Inputs {
    /// Each file read, with the sha256 of its own values.
    pub files: BTreeMap<String, String>,
    /// nami.lock's sha256 (empty: none).
    pub lock: String,
    /// The catalog: its release, or its sha256.
    pub catalog: String,
    /// What's installed now: entry → store paths.
    pub installed: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The file it applies.
    pub file: String,
    /// `user` or `system`.
    pub scope: String,
    /// Whether applying it changes anything.
    pub changes: bool,
    /// What `nami apply --plan-hash` takes.
    pub hash: String,
    pub packages: Packages,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<Downloads>,
    /// The store paths built on this computer, as no binary cache has them.
    pub builds: Vec<String>,
    /// The services' steps: `start web.service`, `write /etc/systemd/system/web.service`.
    pub services: Vec<String>,
    /// The files in /etc it writes or removes.
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<String>,
    pub effects: Vec<Planned>,
    /// What it leaves out or warns about, each as `nami check --json` says a problem.
    pub warnings: Vec<serde_json::Value>,
    #[serde(default)]
    pub inputs: Inputs,
}

impl Plan {
    /// The plan's digest: its steps and their inputs, never how they're had.
    pub fn digest(&self) -> String {
        let mut v = serde_json::json!({
            "v": 1,
            "file": self.file,
            "scope": self.scope,
            "inputs": self.inputs,
            "packages": self.packages,
            "services": self.services,
            "files": self.files,
            "effects": self.effects,
        });
        if !self.settings.is_empty() {
            v["settings"] = serde_json::json!(self.settings);
        }
        crate::catalog::sha256_hex(v.to_string().as_bytes())
    }

    pub fn seal(mut self) -> Plan {
        self.changes = !(self.packages.add.is_empty() && self.packages.remove.is_empty() && self.packages.change.is_empty() && self.services.is_empty() && self.files.is_empty() && self.settings.is_empty());
        self.hash = self.digest();
        self
    }
}

/// The sha256 of a file's own values, as nami read them.
pub fn own_digest(v: &serde_yaml::Value) -> String {
    crate::catalog::sha256_hex(serde_json::to_string(v).unwrap_or_default().as_bytes())
}

/// Where an entry comes from, in one word.
pub fn source_of(entry: &str) -> String {
    let s = if crate::flathub::is_flathub(entry) {
        "flathub"
    } else if crate::aur::is_aur(entry) {
        "aur"
    } else if let Some(l) = crate::langs::lang_of(entry) {
        return l.source().to_string();
    } else if crate::casks::is_cask(entry) {
        "cask"
    } else if crate::formulae::is_formula(entry) {
        "formula"
    } else if crate::appstore::is_appstore(entry) {
        "appstore"
    } else if crate::bundle_app::is_entry(entry) {
        "bundle"
    } else if crate::community::is_recipe_address(entry) {
        "community"
    } else if let Some(f) = entry.split_once(':').and_then(|(s, _)| crate::releases::Forge::by_source(s)).filter(|_| crate::releases::is_release(entry)) {
        f.source()
    } else if crate::conda::is_conda(entry) {
        crate::conda::SOURCE
    } else if crate::ops::is_remote(entry) {
        "github"
    } else if crate::build::Builder::is_recipe(entry) {
        "recipe"
    } else {
        "nixpkgs"
    };
    s.to_string()
}

/// The heading over what a change sets up, in a plan and as it's applied.
pub const SETS_UP: &str = "What it sets up";

/// And over the packages of the desktop's roles.
pub const DESKTOP: &str = "Desktop";

/// What a package does besides installing its program: its package file's setup, from its
/// folder here, from its community repo as fetched in this run, or nami's own.
pub fn package_effects(entry: &str, base: &Path, system: bool) -> Vec<Effect> {
    let scope = if system { crate::effects::Scope::System } else { crate::effects::Scope::User };
    let read = |dir: &Path| std::fs::read_to_string(crate::oldnames::find_in(dir, crate::build::RECIPE_FILE)).ok();
    if crate::build::Builder::is_recipe(entry) {
        let at = base.join(entry);
        let (dir, text) = if at.is_dir() { (at.clone(), read(&at)) } else { (at.parent().unwrap_or(base).to_path_buf(), std::fs::read_to_string(&at).ok()) };
        return text.map(|t| with_components(&dir, &t, scope)).unwrap_or_default();
    }
    if crate::community::is_recipe_address(entry) {
        let Some((dir, rev)) = crate::community::fetched(entry) else { return Vec::new() };
        let mut out = read(&dir).map(|t| with_components(&dir, &t, scope)).unwrap_or_default();
        out.push(Effect::Source { address: entry.to_string(), commit: rev, reviewed: false });
        return out;
    }
    if crate::config::is_plain_entry(entry) {
        return crate::effects::of_catalog(entry);
    }
    Vec::new()
}

fn with_components(dir: &Path, text: &str, scope: crate::effects::Scope) -> Vec<Effect> {
    let mut out = crate::effects::of_text(text, scope, crate::index::MAC);
    out.extend(crate::components::effects(dir, text));
    out
}

/// The keys of a file's own values that set nothing up: nami's own bookkeeping.
const NOT_EFFECTS: &[&str] = &["packages", "include", "history", "cleanup", "keep"];

/// What a file's own values set up, by key.
pub fn file_effects(own: &serde_yaml::Value, system: bool) -> Vec<Effect> {
    let Some(m) = own.as_mapping() else { return Vec::new() };
    let kept: serde_yaml::Mapping = m.iter().filter(|(k, _)| k.as_str().is_none_or(|k| !NOT_EFFECTS.contains(&k))).map(|(k, v)| (k.clone(), v.clone())).collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let text = serde_yaml::to_string(&serde_yaml::Value::Mapping(kept)).unwrap_or_default();
    let scope = if system { crate::effects::Scope::System } else { crate::effects::Scope::User };
    crate::effects::of_text(&text, scope, crate::index::MAC)
}

/// Where plans are kept to say later what changed: the store's cache, the person's or root's.
pub fn dir(cache: &Path) -> PathBuf {
    cache.join("plans")
}

/// A hash as given: the whole one, or at least its first 12 characters.
fn matches(given: &str, hash: &str) -> bool {
    let g = given.trim().trim_start_matches("sha256:").to_ascii_lowercase();
    g.len() >= 12 && hash.starts_with(&g)
}

/// Keep `plan` to compare with later; the last few are kept.
pub fn keep(dir: &Path, plan: &Plan) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join(format!("{}.json", plan.hash)), serde_json::to_vec(plan).unwrap_or_default());
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    all.sort();
    let extra = all.len().saturating_sub(20);
    for (_, p) in all.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
}

fn kept(dir: &Path, given: &str) -> Option<Plan> {
    std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(String::from)).find(|h| matches(given, h)).and_then(|h| serde_json::from_slice(&std::fs::read(dir.join(format!("{h}.json"))).ok()?).ok())
}

/// What differs between the plan looked at and the one now, a part a line.
pub fn what_changed(old: &Plan, now: &Plan) -> Vec<String> {
    let mut out = Vec::new();
    let name = |f: &str| Path::new(f).file_name().map_or_else(|| f.to_string(), |n| n.to_string_lossy().into_owned());
    for (f, sha) in &now.inputs.files {
        match old.inputs.files.get(f) {
            Some(o) if o == sha => {}
            Some(_) => out.push(format!("{} changed", name(f))),
            None => out.push(format!("{} is new to the setup", name(f))),
        }
    }
    for f in old.inputs.files.keys().filter(|f| !now.inputs.files.contains_key(*f)) {
        out.push(format!("{} is no longer in the setup", name(f)));
    }
    if old.inputs.lock != now.inputs.lock {
        out.push("nami.lock changed".into());
    }
    if old.inputs.catalog != now.inputs.catalog {
        out.push(format!("the catalog changed ({} → {})", short(&old.inputs.catalog), short(&now.inputs.catalog)));
    }
    if old.inputs.installed != now.inputs.installed {
        out.push("what's installed changed (another apply, install or undo ran)".into());
    }
    let entries = |l: &[Package]| l.iter().map(|p| p.entry.clone()).collect::<Vec<_>>();
    for (verb, a, b) in [("adds", entries(&old.packages.add), entries(&now.packages.add)), ("removes", entries(&old.packages.remove), entries(&now.packages.remove))] {
        let more: Vec<&String> = b.iter().filter(|e| !a.contains(e)).collect();
        let fewer: Vec<&String> = a.iter().filter(|e| !b.contains(e)).collect();
        if !more.is_empty() {
            out.push(format!("now also {verb} {}", join(&more)));
        }
        if !fewer.is_empty() {
            out.push(format!("no longer {verb} {}", join(&fewer)));
        }
    }
    let changes = |l: &[Change]| l.iter().map(|c| format!("{} {} → {}", c.entry, c.from, c.to)).collect::<Vec<_>>();
    if changes(&old.packages.change) != changes(&now.packages.change) {
        let now_c = changes(&now.packages.change);
        out.push(if now_c.is_empty() { "updates nothing now".into() } else { format!("updates {}", now_c.join(", ")) });
    }
    if old.services != now.services {
        out.push("the services' steps changed".into());
    }
    if old.files != now.files {
        out.push("the files in /etc it writes changed".into());
    }
    if old.settings != now.settings {
        out.push("the macOS settings to change differ".into());
    }
    if old.effects != now.effects && out.is_empty() {
        out.push("what its packages set up changed".into());
    }
    if out.is_empty() {
        out.push("the packages' builds changed".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|l| seen.insert(l.clone()));
    out
}

fn short(s: &str) -> String {
    if s.is_empty() { "none".into() } else { s.chars().take(12).collect() }
}

fn join(v: &[&String]) -> String {
    crate::tell::and_list(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

/// `nami apply --plan-hash`: on only while `given` is the plan's hash now. Else the error says
/// what changed, from the plan kept when it was looked at.
pub fn check(dir: &Path, given: &str, now: &Plan) -> anyhow::Result<()> {
    if matches(given, &now.hash) {
        return Ok(());
    }
    let changed = match kept(dir, given) {
        Some(old) => what_changed(&old, now),
        None => vec![format!("no plan {} was made here", short(given.trim_start_matches("sha256:")))],
    };
    let again = if now.scope == "system" { "nami apply --system --plan --json" } else { "nami apply --plan --json" };
    Err(errors::reasoned(
        errors::Code::Conflict,
        "plan_changed",
        format!("the plan changed since you looked: {}; nothing was changed", changed.join("; ")),
        format!("Look at the plan again (`{again}`), then apply its hash: {}", now.hash),
        serde_json::json!({ "changed": changed, "hash": now.hash, "fix": { "description": "Read the new plan, then apply it", "command": format!("nami apply{} --plan-hash {}", if now.scope == "system" { " --system" } else { "" }, now.hash) } }),
    ))
}

/// The plan as people read it: what `--dry-run` says, then what's downloaded and built, the
/// effects, the warnings and the hash.
pub fn human(plan: &Plan) -> Vec<String> {
    let mut out = Vec::new();
    let apps: Vec<String> = plan
        .packages
        .add
        .iter()
        .map(|p| format!("+ {}", crate::tell::shown(&p.name)))
        .chain(plan.packages.remove.iter().map(|p| format!("− {}", crate::tell::shown(&p.name))))
        .chain(plan.packages.change.iter().map(|c| if c.from.is_empty() || c.to.is_empty() || c.from == c.to { format!("~ {}", c.entry) } else { format!("~ {} {} → {}", c.entry, c.from, c.to) }))
        .collect();
    let effects: Vec<String> = plan.effects.iter().map(|e| match &e.package {
        Some(p) => format!("{p}: {}", e.text),
        None => e.text.clone(),
    }).collect();
    let (services, notes): (Vec<String>, Vec<String>) = plan.services.iter().cloned().partition(|l| !l.starts_with('('));
    out.extend(crate::tell::grouped(&[("Apps", apps), ("Services", services), ("Files", plan.files.clone()), ("Settings", plan.settings.clone()), (SETS_UP, effects)]));
    out.extend(notes);
    if let Some(d) = plan.downloads.as_ref().filter(|d| d.count > 0) {
        out.push(format!("Downloads {} ({} unpacked)", crate::tell::count(d.count, "store path", "store paths"), crate::tell::size(d.bytes)));
    }
    if !plan.builds.is_empty() {
        out.push(format!("Builds here: {}", plan.builds.join(", ")));
    }
    for w in &plan.warnings {
        out.push(format!("warning: {}", w["message"].as_str().unwrap_or_default()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_plan() -> Plan {
        let mut inputs = Inputs { lock: "l1".into(), catalog: "55bfb4d7437b".into(), ..Default::default() };
        inputs.files.insert("/home/ada/.config/nami/user.nami".into(), own_digest(&serde_yaml::from_str("packages: [jq]").unwrap()));
        inputs.installed.insert("hello".into(), vec!["/nix/store/aaa-hello-2.12".into()]);
        Plan {
            file: "/home/ada/.config/nami/user.nami".into(),
            scope: "user".into(),
            packages: Packages { add: vec![Package { entry: "jq".into(), name: "jq-1.7.1".into(), version: "1.7.1".into(), source: "nixpkgs".into(), file: None, paths: vec!["/nix/store/bbb-jq-1.7.1-bin".into()] }], ..Default::default() },
            effects: vec![Planned { file: "user.nami".into(), package: Some("jq".into()), text: "group jq created".into(), effect: Effect::Group { name: "jq".into(), members: String::new() } }],
            inputs,
            ..Default::default()
        }
        .seal()
    }

    #[test]
    fn the_same_plan_has_the_same_hash() {
        let (a, b) = (a_plan(), a_plan());
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.hash.len(), 64);
        assert!(a.changes);
        // What's downloaded, built or warned about is how, not what: the hash stays.
        let mut c = a_plan();
        c.downloads = Some(Downloads { count: 3, bytes: 1 << 20 });
        c.builds = vec!["x".into()];
        c.warnings = vec![serde_json::json!({"message": "m"})];
        assert_eq!(c.seal().hash, a.hash);
    }

    /// Every kind of effect comes back from a kept plan's JSON as it was, with each key once.
    #[test]
    fn a_plan_reads_back_as_it_was_written() {
        let mut p = a_plan();
        p.effects.push(Planned { file: "system.nami".into(), package: None, text: "updates: manual".into(), effect: Effect::Setting { key: "updates".into(), text: "manual".into() } });
        p.effects.push(Planned { file: "system.nami".into(), package: Some("caddy".into()), text: "writes /etc/x (0644 root:root)".into(), effect: Effect::File { path: "/etc/x".into(), mode: "0644".into(), owner: "root:root".into(), dropin: false, source: None, format: None } });
        let p = p.seal();
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(text.matches("updates: manual").count(), 1);
        assert_eq!(serde_json::from_str::<Plan>(&text).unwrap(), p);
        assert_eq!(serde_json::from_value::<Plan>(serde_json::to_value(&p).unwrap()).unwrap().digest(), p.hash);
    }

    #[test]
    fn an_edit_or_a_new_catalog_changes_the_hash() {
        let a = a_plan();
        let mut edited = a_plan();
        edited.inputs.files.insert("/home/ada/.config/nami/user.nami".into(), own_digest(&serde_yaml::from_str("packages: [jq, tree]").unwrap()));
        let edited = edited.seal();
        assert_ne!(edited.hash, a.hash);
        let mut catalog = a_plan();
        catalog.inputs.catalog = "66c0ffee0000".into();
        let catalog = catalog.seal();
        assert_ne!(catalog.hash, a.hash);
        let mut lock = a_plan();
        lock.inputs.lock = "l2".into();
        assert_ne!(lock.seal().hash, a.hash);
        let mut built = a_plan();
        built.packages.add[0].paths = vec!["/nix/store/ccc-jq-1.7.1-bin".into()];
        assert_ne!(built.seal().hash, a.hash);
        assert_eq!(what_changed(&a, &edited), vec!["user.nami changed"]);
        assert_eq!(what_changed(&a, &catalog), vec!["the catalog changed (55bfb4d7437b → 66c0ffee0000)"]);
    }

    #[test]
    fn a_stale_hash_is_refused_with_what_changed() {
        let dir = std::env::temp_dir().join(format!("nami-plan-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = a_plan();
        keep(&dir, &old);
        assert_eq!(kept(&dir, &old.hash).as_ref(), Some(&old), "kept as it was made");
        assert!(check(&dir, &old.hash, &old).is_ok());
        assert!(check(&dir, &old.hash[..12], &old).is_ok(), "its first 12 characters do");
        assert!(check(&dir, &old.hash[..8], &old).is_err(), "fewer don't");
        let mut now = a_plan();
        now.packages.add.push(Package { entry: "tree".into(), name: "tree-2.1".into(), source: "nixpkgs".into(), ..Default::default() });
        now.inputs.files.insert("/home/ada/.config/nami/user.nami".into(), "other".into());
        let now = now.seal();
        let e = check(&dir, &old.hash, &now).unwrap_err();
        let v = errors::json_of(&e);
        assert_eq!(v["error"]["code"], "conflict");
        assert_eq!(v["error"]["reason"], "plan_changed");
        assert_eq!(v["error"]["changed"], serde_json::json!(["user.nami changed", "now also adds tree"]));
        assert_eq!(v["error"]["hash"], now.hash);
        assert!(v["error"]["fix"]["command"].as_str().unwrap().ends_with(&now.hash));
        assert!(v["error"]["message"].as_str().unwrap().starts_with("the plan changed since you looked: user.nami changed; now also adds tree"));
        let e = check(&dir, "0123456789abcdef", &now).unwrap_err();
        assert!(e.to_string().contains("no plan 0123456789ab was made here"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_entry_says_its_source() {
        assert_eq!(source_of("ripgrep"), "nixpkgs");
        assert_eq!(source_of("flathub:org.gimp.GIMP"), "flathub");
        assert_eq!(source_of("github:ada/pkgs/packages/bat"), "community");
        assert_eq!(source_of("./packages/site"), "recipe");
        assert_eq!(source_of("aur:yay"), "aur");
        assert_eq!((source_of("github:sharkdp/bat@0.27"), source_of("gitlab:gitlab-org/cli"), source_of("forgejo:codeberg.org/a/b")), ("github".into(), "gitlab".into(), "forgejo".into()));
    }

    #[test]
    fn a_package_folder_says_what_it_sets_up() {
        let dir = std::env::temp_dir().join(format!("nami-plan-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("packages/web")).unwrap();
        std::fs::write(dir.join("packages/web/package.nami"), "extends: caddy\nservices:\n  - caddy:\n      run: caddy run\nfiles:\n  /etc/caddy/Caddyfile:\n    content: x\n    mode: \"0640\"\n").unwrap();
        let lines: Vec<String> = package_effects("./packages/web", &dir, true).iter().map(crate::effects::line).collect();
        // (On a Mac a service is a launchd job.)
        let unit = if cfg!(target_os = "macos") { "launchd agent dev.namios.svc.caddy — started at boot" } else { "systemd system unit caddy.service — enabled, started at boot, runs as a dynamic user" };
        assert!(lines.contains(&unit.to_string()), "{lines:?}");
        assert!(lines.contains(&"writes /etc/caddy/Caddyfile (0640 root:root)".to_string()), "{lines:?}");
        assert!(package_effects("./packages/none", &dir, true).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn people_read_the_plan_in_groups() {
        let mut p = a_plan();
        p.packages.change.push(Change { entry: "hello".into(), name: "hello-2.12.2".into(), from: "2.12.1".into(), to: "2.12.2".into(), source: "nixpkgs".into(), ..Default::default() });
        p.services = vec!["start web.service".into(), "(services won't start or stop here: no running systemd)".into()];
        p.effects = vec![Planned { file: "user.nami".into(), package: None, text: "shell init (zsh): x".into(), effect: Effect::Shell { shells: vec!["zsh".into()], lines: Default::default() } }];
        p.downloads = Some(Downloads { count: 2, bytes: 3 << 20 });
        p.warnings = vec![serde_json::json!({ "message": "rigrep isn't in the catalog, so it's left out" })];
        let said = human(&p).join("\n");
        for line in ["+ jq", "~ hello 2.12.1 → 2.12.2", "start web.service", "shell init (zsh): x", "Downloads 2 store paths", "warning: rigrep isn't in the catalog, so it's left out", "(services won't start"] {
            assert!(said.contains(line), "{line}:\n{said}");
        }
    }

    #[test]
    fn a_files_own_setup_is_said_but_not_its_list() {
        let own: serde_yaml::Value = serde_yaml::from_str("packages: [jq]\nshell:\n  zsh: eval \"$(zoxide init zsh)\"\nhistory: 5\n").unwrap();
        let e = file_effects(&own, false);
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(matches!(&e[0], Effect::Shell { shells, .. } if shells == &["zsh".to_string()]));
        assert!(file_effects(&serde_yaml::from_str("packages: [jq]").unwrap(), false).is_empty());
    }
}
