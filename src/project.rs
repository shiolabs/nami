//! Projects: per-project environments, like flakes' dev shells. A project's
//! nami file sits next to its code, pinned by `nami.lock`; its tools are on
//! PATH only inside `nami shell` / `nami run`, never in your profile, and
//! stay safe from `nami gc` while the project directory exists.
//!
//! The lock pins the catalog too, so the project resolves the same on every
//! computer until someone runs `--upgrade`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::build::Builder;
use crate::index::Index;
use crate::lock;
use crate::profile::{Entry, Profiles};
use crate::store::Store;

pub const FILE: &str = crate::config::PROJECT_FILE;

pub const KEYS: &[&str] = &["format", "packages", "env", "unfree", "develop", "tasks", "provides", "services", "replace", "replace-in", "bundle"];

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    #[serde(default)]
    pub packages: Vec<String>,
    #[serde(default, deserialize_with = "crate::yaml_text::text_map")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub unfree: Option<bool>,
    /// A full build environment, like `nix develop`. Unset: on when the
    /// project lists a compiler, build tool or library.
    #[serde(default)]
    pub develop: Option<bool>,
    #[serde(default)]
    pub tasks: BTreeMap<String, Task>,
    #[serde(default)]
    pub provides: BTreeMap<String, String>,
    /// Services it needs while you work on it; see up.rs.
    #[serde(default)]
    pub services: serde_yaml::Mapping,
    #[serde(default)]
    pub replace: BTreeMap<String, String>,
    #[serde(default, rename = "replace-in")]
    pub replace_in: BTreeMap<String, BTreeMap<String, String>>,
    /// How `nami bundle .` makes it one file (bundle_project.rs reads it).
    #[serde(default)]
    pub bundle: Option<serde_yaml::Value>,
}

/// `test: cargo test`, or `{ run, description, depends, inputs, outputs }`. One with only
/// `depends:` runs those; one with `inputs:` runs when something changed (uptodate.rs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Task {
    pub run: Option<String>,
    pub description: Option<String>,
    pub depends: Vec<String>,
    /// The files it reads and makes, from the project's folder: paths or globs.
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

const TASK_KEYS: &[&str] = &["run", "description", "depends", "inputs", "outputs"];

pub const TASK_FORM: &str = "a task is a command (`test \"cargo test\"`), or `run`, `description`, `depends`, `inputs` and `outputs` in its own `{ }`";

impl Task {
    pub fn from_value(v: &serde_yaml::Value) -> std::result::Result<Task, String> {
        use serde_yaml::Value;
        let text = |v: &Value| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        let list_of_tasks = "depends: is a list of the tasks to run first, like [build]";
        match v {
            Value::String(s) => Ok(Task { run: Some(s.clone()), ..Task::default() }),
            Value::Sequence(_) => Err(format!("{TASK_FORM}. For several commands, join them with && or write them under run: |")),
            Value::Mapping(m) => {
                let mut task = Task::default();
                for (k, v) in m {
                    match k.as_str() {
                        Some("run") => task.run = Some(text(v).ok_or("run: is one command. For several, join them with && or write them under run: |")?),
                        Some("description") => task.description = Some(text(v).ok_or("description: is a sentence about the task")?),
                        Some("depends") => {
                            task.depends = match v {
                                Value::String(s) => vec![s.clone()],
                                Value::Sequence(l) => l.iter().map(|d| d.as_str().map(String::from)).collect::<Option<Vec<_>>>().ok_or(list_of_tasks)?,
                                _ => return Err(list_of_tasks.into()),
                            };
                        }
                        Some(files @ ("inputs" | "outputs")) => {
                            let form = || format!("`{files}` is the files it {}, in {{ }}, one to a line: src/**", if files == "inputs" { "reads" } else { "makes" });
                            let list: Vec<String> = match v {
                                Value::String(s) => vec![s.clone()],
                                Value::Sequence(l) => l.iter().map(text).collect::<Option<Vec<_>>>().ok_or_else(form)?,
                                _ => return Err(form()),
                            };
                            if list.is_empty() {
                                return Err(form());
                            }
                            if let Some(why) = list.iter().find_map(|p| crate::uptodate::wrong(p)) {
                                return Err(format!("{files}: {why}"));
                            }
                            *(if files == "inputs" { &mut task.inputs } else { &mut task.outputs }) = list;
                        }
                        Some(other) => {
                            let hint = crate::config::closest(other, TASK_KEYS).map(|c| format!(" (did you mean `{c}`?)")).unwrap_or_default();
                            return Err(format!("`{other}` isn't part of a task{hint}. A task has `run`, `description`, `depends`, `inputs` and `outputs`"));
                        }
                        None => return Err(TASK_FORM.into()),
                    }
                }
                if task.run.is_none() && task.depends.is_empty() {
                    return Err("a task has run: (its command), depends: (tasks to run first), or both".into());
                }
                if task.run.is_none() && !(task.inputs.is_empty() && task.outputs.is_empty()) {
                    return Err("`inputs` and `outputs` are its command's: a task without `run` has none".into());
                }
                Ok(task)
            }
            _ => Err(TASK_FORM.into()),
        }
    }

    pub fn shown(&self) -> String {
        match (&self.description, &self.run) {
            (Some(d), _) => d.clone(),
            // (Of several lines, the first that says something.)
            (None, Some(r)) if r.trim_end().contains('\n') => format!("{} ...", r.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("set -")).unwrap_or_default()),
            (None, Some(r)) => r.trim_end().to_string(),
            (None, None) => format!("runs {}", self.depends.join(", ")),
        }
    }
}

impl<'de> Deserialize<'de> for Task {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Task, D::Error> {
        let v = serde_yaml::Value::deserialize(d)?;
        Task::from_value(&v).map_err(serde::de::Error::custom)
    }
}

/// Dependencies first, each once, depth first in the order listed.
pub fn task_order(tasks: &BTreeMap<String, Task>, name: &str) -> Result<Vec<String>> {
    fn visit(tasks: &BTreeMap<String, Task>, name: &str, path: &mut Vec<String>, out: &mut Vec<String>) -> Result<()> {
        if out.iter().any(|o| o == name) {
            return Ok(());
        }
        if let Some(at) = path.iter().position(|p| p == name) {
            let mut cycle = path[at..].to_vec();
            cycle.push(name.to_string());
            bail!("tasks: {} depend on each other in a circle ({}). Take one of them out of `depends`", path[at], cycle.join(" -> "));
        }
        let task = tasks.get(name).ok_or_else(|| match path.last() {
            Some(by) => anyhow!("tasks: {by}: depends on {name}, which isn't a task here"),
            None => anyhow!("there's no task {name} here"),
        })?;
        path.push(name.to_string());
        for d in &task.depends {
            visit(tasks, d, path, out)?;
        }
        path.pop();
        out.push(name.to_string());
        Ok(())
    }
    let mut out = Vec::new();
    visit(tasks, name, &mut Vec::new(), &mut out)?;
    Ok(out)
}

#[derive(Debug, serde::Serialize)]
pub struct Summary {
    pub dir: String,
    pub file: String,
    pub name: String,
    pub packages: Vec<String>,
    pub tasks: BTreeMap<String, String>,
    pub provides: Vec<String>,
    pub services: Vec<String>,
    pub build_env: bool,
    pub locked: bool,
}

pub fn summary(dir: &Path, index: Option<&Index>) -> Result<Summary> {
    let file = file_in(dir).ok_or_else(|| anyhow!("no project file in {}", dir.display()))?;
    let project = read(&file)?;
    Ok(Summary {
        dir: dir.display().to_string(),
        file: file.display().to_string(),
        name: dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        build_env: develop_reason(&project, index).is_some(),
        locked: lock_for(&file).is_file(),
        provides: project.provides.keys().cloned().collect(),
        services: project.services.keys().filter_map(|k| k.as_str().map(|e| crate::up::name_of(e).to_string())).collect(),
        packages: project.packages,
        tasks: project.tasks.into_iter().map(|(n, t)| (n, t.shown())).collect(),
    })
}

pub fn lock_for(file: &Path) -> PathBuf {
    crate::oldnames::find(&file.with_file_name("nami.lock"))
}

/// A project.nami always is. Another nami file isn't when it's the system or
/// user file, or reads like one. Unreadable YAML counts as a project's, so
/// its errors get shown.
pub fn is_project(file: &Path) -> bool {
    if file.file_name().is_some_and(|n| crate::oldnames::is_named(n, FILE)) {
        return true;
    }
    if file.file_name().is_some_and(|n| [crate::config::SYSTEM_FILE, crate::config::USER_FILE, "package.nami"].iter().any(|f| crate::oldnames::is_named(n, f))) {
        return false;
    }
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let this = canon(file);
    if [crate::config::system_file(), crate::config::user_file()].iter().any(|f| canon(f) == this) {
        return false;
    }
    fs::read_to_string(file).is_ok_and(|t| is_project_text(&t))
}

fn is_project_text(text: &str) -> bool {
    let Some((system_only, project_only)) = key_kinds(text) else { return true };
    project_only || !system_only
}

pub fn has_project_keys(text: &str) -> bool {
    key_kinds(text).is_some_and(|(_, project_only)| project_only)
}

/// (has keys only system/user files have, has keys only projects have). None: not YAML.
fn key_kinds(text: &str) -> Option<(bool, bool)> {
    let value = crate::lang::read::<serde_yaml::Value>(text).ok()?;
    let keys: Vec<&str> = value.as_mapping().map(|m| m.keys().filter_map(|k| k.as_str()).collect()).unwrap_or_default();
    let top: Vec<&str> = [crate::config::TOP_KEYS, crate::config::COMPUTER_KEYS, crate::config::USER_KEYS].concat();
    Some((keys.iter().any(|k| top.contains(k) && !KEYS.contains(k)), keys.iter().any(|k| KEYS.contains(k) && !top.contains(k))))
}

pub fn file_in(dir: &Path) -> Option<PathBuf> {
    Some(crate::oldnames::find_in(dir, FILE)).filter(|f| f.is_file())
}

pub fn read(file: &Path) -> Result<Project> {
    Ok(read_with_layers(file)?.0)
}

/// Includes are merged as a system file's are: lists joined, maps key by key,
/// the project's own file winning. Also returns the layers it used.
pub fn read_with_layers(file: &Path) -> Result<(Project, Vec<crate::layers::Used>)> {
    // (`prepare_for` corrects it.)
    crate::folder_rule::settle_project(file, crate::folder_rule::Write::Later);
    let text = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let base = file.parent().unwrap_or(Path::new("."));
    // What's wrong in an `on` block is said on every computer.
    for f in crate::config::other_computers(&text, base) {
        let read = crate::config::as_if_on(&f, || project_of(crate::config::load_project(&text, &file.display().to_string(), base)?.0, file).map(drop));
        // (A repository it lists that isn't here is fetched there.)
        read.or_else(|e| if crate::layers::isnt_here(&format!("{e:#}")) { Ok(()) } else { Err(anyhow!("on {f}: {e:#}")) })?;
    }
    let (value, used) = crate::config::load_project(&text, &file.display().to_string(), base)?;
    Ok((project_of(value, file)?, used))
}

fn project_of(value: serde_yaml::Value, file: &Path) -> Result<Project> {
    if value.is_null() {
        return Ok(Project::default());
    }
    if value.get("files").is_some() {
        bail!("{}: files: writes /etc, so it's for the system file, not a project's", file.display());
    }
    let project = serde_yaml::from_value(value).map_err(|e| {
        let msg = e.to_string();
        let hint = msg.starts_with("unknown field").then(|| format!(" ({})", crate::config::unknown_key_hint(msg.split('`').nth(1).and_then(|bad| crate::config::closest(bad, KEYS))))).unwrap_or_default();
        anyhow!("{}: {msg}{hint}", file.display())
    })?;
    check_env_names(file, &project)?;
    Ok(project)
}

/// Each env: name is one a shell can export, since they're written into shell code.
fn check_env_names(file: &Path, project: &Project) -> Result<()> {
    if let Some(bad) = project.env.keys().find(|k| !crate::up::valid_var(k)) {
        bail!("{}: environment: {bad:?} isn't a variable name (letters, digits and _, not starting with a digit)", file.display());
    }
    Ok(())
}

pub(crate) const BUILD_TOOLS: &[&str] = &[
    "gcc", "clang", "rustc", "cargo", "rustup", "go", "gnumake", "cmake", "meson", "ninja", "autoconf", "automake",
    "libtool", "pkg-config", "zig", "gfortran", "nasm", "yasm", "bazel", "scons", "gradle", "maven", "dotnet-sdk",
];

pub fn develop_reason(project: &Project, index: Option<&Index>) -> Option<String> {
    match project.develop {
        Some(true) => return Some("develop: true".into()),
        Some(false) => return None,
        None => {}
    }
    for name in &project.packages {
        let base = name.rsplit('.').next().unwrap_or(name);
        if BUILD_TOOLS.iter().any(|t| base == *t || base.starts_with(&format!("{t}_")) || base.starts_with(&format!("{t}-"))) {
            return Some(format!("{name} is listed"));
        }
        if let Some(pkg) = index.and_then(|i| i.get(name).ok()) {
            // Only once downloaded do programs show: postgresql has headers but is a tool.
            let has_programs = pkg.install_paths().iter().any(|p| Path::new(p).join("bin").is_dir());
            if pkg.outputs.contains_key("dev") && !pkg.outputs.contains_key("bin") && pkg.main_program.is_none() && pkg.apps.is_none() && !has_programs {
                return Some(format!("{name} is a library"));
            }
        }
    }
    None
}

pub fn find(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(file_in)
}

pub struct Env {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    pub vars: Vec<(String, String)>,
    /// Those the project itself sets, with `$PATH` in one as written: the same in every shell.
    pub own: Vec<(String, String)>,
    /// `develop: true`: a bash script that sets up the build environment.
    pub rc: Option<PathBuf>,
    pub services: Vec<crate::up::Service>,
    /// Also in `vars`; `rc` doesn't have them.
    pub secrets: Vec<(String, String)>,
}

impl Env {
    pub fn all_vars(&self) -> Result<Vec<(String, String)>> {
        match &self.rc {
            Some(rc) => {
                let mut v = develop_vars(rc)?;
                v.extend(self.secrets.iter().cloned());
                Ok(v)
            }
            None => Ok(self.vars.clone()),
        }
    }
}

/// Reports every name missing from the catalog at its line, as `nami check`
/// does, rather than failing on the first halfway through.
fn all_in_catalog(file: &Path, wanted: &[String], index: &Index, pinned: impl Fn(&str) -> bool) -> Result<()> {
    let unknown: Vec<&str> = wanted
        .iter()
        .map(String::as_str)
        .filter(|n| !crate::ops::is_remote(n) && !crate::releases::is_release(n) && !crate::conda::is_conda(n) && !crate::langs::is_lang(n) && !crate::aur::is_aur(n) && !Builder::is_recipe(n) && !pinned(n))
        .filter(|n| index.get(n).is_err())
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let problems = crate::config::not_in_catalog(&fs::read_to_string(file).unwrap_or_default(), &unknown, index);
    if problems.is_empty() {
        return Ok(());
    }
    Err(crate::config::file_problems(file, &problems))
}

/// A package no binary cache has (a failed nixpkgs build, or unfree): said
/// before anything is fetched, rather than "not in any binary cache"
/// halfway through. Built here when the catalog knows how.
fn no_cache_has(store: &Store, index: &Index, name: &str, pinned: Option<&[String]>) -> Result<()> {
    let Ok(pkg) = index.get(name) else { return Ok(()) };
    let paths = pkg.install_paths();
    if pinned.is_some_and(|p| p != paths.as_slice()) || pkg.cache.is_some() || !(pkg.uncached || pkg.unfree) || paths.iter().all(|p| store.is_valid(crate::store::base_name(p))) {
        return Ok(());
    }
    let why = if pkg.unfree { "it isn't free software, so no binary cache has it" } else { "no binary cache has nixpkgs' build of it (nixpkgs couldn't build it)" };
    ensure!(pkg.build_closure().is_some(), "{name}: {why}, and this catalog has no way to build it here; a later catalog may have it, or a recipe of your own (package.nami) can make it");
    crate::say!("building {name} on this computer ({why}): a few minutes or more");
    Ok(())
}

pub fn prepare(store: &Store, profiles: &Profiles, file: &Path, locked: bool, upgrade: bool) -> Result<Env> {
    prepare_for(store, profiles, file, locked, upgrade, false)
}

/// Only what `packages` lists, as nami.lock pins it (written where it isn't yet), and fetched. The
/// services' packages are pinned but not fetched, no secret is opened, and there's no build environment.
pub fn packages(store: &Store, profiles: &Profiles, file: &Path, locked: bool) -> Result<Vec<Entry>> {
    Ok(prepare_for(store, profiles, file, locked, false, true)?.entries)
}

fn prepare_for(store: &Store, profiles: &Profiles, file: &Path, locked: bool, upgrade: bool, only_packages: bool) -> Result<Env> {
    let trusted = allowed(&trust_file(), file);
    let settled = crate::folder_rule::settle_project(file, crate::folder_rule::Write::when(false, locked));
    for d in &settled.said {
        eprintln!("{}", d.shown(&file.display().to_string(), crate::style::err()));
    }
    // (The hook goes on loading it: the correction is nami's own.)
    if settled.corrected && trusted {
        allow(&trust_file(), file, true)?;
    }
    let project = read(file)?;
    let dir = fs::canonicalize(file.parent().unwrap_or(Path::new(".")))?;
    let services = crate::up::resolve(&project.services, &dir).with_context(|| format!("in {}", file.display()))?;
    let mut wanted = project.packages.clone();
    for p in services.iter().flat_map(|s| &s.packages) {
        if !wanted.contains(p) {
            wanted.push(p.clone());
        }
    }
    let lock_path = dir.join(lock_for(file).file_name().unwrap_or_default());
    let lock_name = lock_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let file_name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut old_lock = lock::load(&lock_path)?;
    // (Its `on` blocks for other computers keep their pins.)
    let others = fs::read_to_string(file).map(|t| crate::config::elsewhere(&t, &file.display().to_string(), file.parent().unwrap_or(Path::new(".")), true)).unwrap_or_default();
    old_lock.without_others(&others, &wanted.iter().cloned().collect());
    let pinned_catalog = old_lock.catalog.as_ref().filter(|_| !upgrade);
    let index = match pinned_catalog {
        Some(c) => match Index::load_pinned(store, &c.sha256, c.source_for(store).as_deref()) {
            Ok(i) => Some(i),
            Err(e) => {
                let missing: Vec<&String> = wanted.iter().filter(|n| !Builder::is_recipe(n) && !old_lock.packages.contains_key(*n)).collect();
                if !missing.is_empty() || project.develop == Some(true) {
                    bail!("this project's catalog isn't available here ({e:#}); `nami shell --upgrade` moves it to today's catalog");
                }
                Index::load(store).ok()
            }
        },
        None => Index::load(store).ok(),
    };
    if let (Some(index), false) = (index.as_ref(), locked) {
        all_in_catalog(file, &wanted, index, |n| !upgrade && old_lock.packages.contains_key(n))?;
    }

    let mut entries = Vec::new();
    let mut locked_now = BTreeMap::new();
    let mut followed_now = BTreeMap::new();
    let mut releases_now = BTreeMap::new();
    let mut conda_now = BTreeMap::new();
    let mut downloads_now = old_lock.downloads.clone();
    for name in &wanted {
        if crate::aur::is_aur(name) {
            // Built as said yes to (its commit, and what it needs, in this lock); anything else is
            // asked about in a terminal, else refused: trusting the project isn't a yes to it.
            let index = index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"))?;
            let b = { let mut b = Builder::new(store, index); b.allow_unfree = project.unfree.unwrap_or(true); b };
            let ask = crate::aur::Asking::here(&file_name, false, true);
            let pins = old_lock.downloads.get(name).cloned().unwrap_or_default();
            let mut said = old_lock.packages.get(name).filter(|l| l.rev.is_some()).cloned();
            if upgrade && !locked && let Some(a) = crate::aur::upgrade_asked(store, index, name, said.as_ref(), &pins, &ask)? {
                said = Some(a.locked());
            }
            let (entry, rev, inputs) = match said.as_ref() {
                Some(l) if !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(crate::store::base_name(p))) => (Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }, l.rev.clone(), l.inputs.clone()),
                Some(l) if locked => {
                    let (e, c) = crate::aur::resolve(&b, index, name, l.rev.as_deref(), &pins, &l.inputs)
                        .map_err(|e| if crate::aur::is_unapproved(&e) { anyhow!("{name}: {lock_name} doesn't have all it needs ({e}); run without --locked to say yes to it") } else { e })?;
                    (e, Some(c), l.inputs.clone())
                }
                _ => {
                    ensure!(!locked, "{name} isn't in {lock_name}; run without --locked to add it");
                    let (e, c, inputs) = crate::aur::resolve_asking(&b, index, name, said.as_ref(), &pins, &ask)?;
                    (e, Some(c), inputs)
                }
            };
            locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev, inputs });
            entries.push(entry);
            continue;
        }
        if crate::langs::is_lang(name) {
            // A registry's tool, built again from nami.lock's files where it isn't here.
            let pinned = old_lock.packages.get(name).filter(|_| !upgrade);
            let l = match pinned {
                Some(l) if !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(crate::store::base_name(p))) => l.clone(),
                _ => {
                    let pins = pinned.and_then(|_| old_lock.downloads.get(name).cloned()).unwrap_or_default();
                    ensure!(!locked || (pinned.is_some() && !pins.is_empty()), "{name} isn't in {lock_name} with its files; run without --locked to add them");
                    let index = index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"))?;
                    let b = { let mut b = Builder::new(store, index); b.allow_unfree = project.unfree.unwrap_or(true); b };
                    let (e, version) = crate::langs::resolve(&b, index, name, pinned.and_then(|l| l.rev.as_deref()), &pins)?;
                    downloads_now.insert(name.clone(), crate::keep::take_fetched());
                    entries.push(e.clone());
                    // (Made again with another nixpkgs its path differs: --locked leaves the lock.)
                    let l = match pinned.filter(|_| locked) {
                        Some(l) => l.clone(),
                        None => lock::Locked { name: e.name, paths: e.paths, rev: Some(version), inputs: Vec::new() },
                    };
                    locked_now.insert(name.clone(), l);
                    continue;
                }
            };
            entries.push(Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() });
            locked_now.insert(name.clone(), l);
            continue;
        }
        if crate::conda::is_conda(name) {
            let unfree = project.unfree.unwrap_or(true);
            let builder = |index| { let mut b = Builder::new(store, index); b.allow_unfree = unfree; b };
            let need_index = || index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"));
            let got = crate::conda::install(&builder, &need_index, store, name, &old_lock, locked, upgrade)?;
            if let Some(p) = got.pin {
                conda_now.insert(name.clone(), p);
            }
            locked_now.insert(name.clone(), got.locked);
            entries.push(got.entry);
            continue;
        }
        if crate::releases::is_release(name) && !crate::releases::was_a_package(old_lock.packages.get(name)) {
            let unfree = project.unfree.unwrap_or(true);
            let builder = |index| { let mut b = Builder::new(store, index); b.allow_unfree = unfree; b };
            let need_index = || index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"));
            let got = crate::releases::install(&builder, &need_index, store, name, &old_lock, locked, upgrade)?;
            if let Some(p) = got.pin {
                releases_now.insert(name.clone(), p);
            }
            locked_now.insert(name.clone(), got.locked);
            entries.push(got.entry);
            continue;
        }
        if crate::ops::is_remote(name) {
            if crate::releases::is_release(name) {
                crate::releases::say_package(name);
            }
            let index = index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"))?;
            let b = { let mut b = Builder::new(store, index); b.allow_unfree = project.unfree.unwrap_or(true); b.upgrade = upgrade; b };
            // (A recipe folder follows its repo's pin: `nami layers --update` moves it too.)
            let pinned = old_lock.packages.get(name).filter(|_| !upgrade).filter(|l| crate::community::fetched(name).is_none_or(|(_, at)| l.rev.as_deref() == Some(at.as_str())));
            // One that follows its releases builds the release this lock has it at.
            let followed = old_lock.followed.get(name);
            let (entry, rev, built) = match pinned {
                Some(l) if l.paths.iter().all(|p| store.is_valid(crate::store::base_name(p))) => (Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }, l.rev.clone(), false),
                Some(l) => {
                    crate::follow::seed(name, followed);
                    let (e, sha) = crate::ops::resolve_remote(&b, store, name, l.rev.as_deref())?;
                    ensure!(!locked || e.paths == l.paths, "{name} builds something different from what the lock says");
                    (e, Some(sha), true)
                }
                None => {
                    ensure!(!locked, "{name} isn't in the lock; run without --locked to add it");
                    crate::follow::seed(name, followed);
                    let (e, sha) = crate::ops::resolve_remote(&b, store, name, None)?;
                    (e, Some(sha), true)
                }
            };
            if let Some(f) = if built { crate::follow::taken(name) } else { followed.cloned() } {
                followed_now.insert(name.clone(), f);
            }
            locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev, inputs: Vec::new() });
            entries.push(entry);
            continue;
        }
        let pinned = old_lock.packages.get(name).filter(|_| !upgrade && !Builder::is_recipe(name));
        if let Some(index) = &index {
            no_cache_has(store, index, name, pinned.map(|l| l.paths.as_slice()))?;
        }
        let entry = match (pinned, &index) {
            (Some(l), Some(_)) if crate::python_env::parse(name).is_some() => crate::python_env::pinned(store, name, l, locked)?,
            (Some(l), Some(index)) => {
                if index.get(name).is_ok_and(|p| p.install_paths() == l.paths) {
                    let mut b = Builder::new(store, index);
                    b.allow_unfree = project.unfree.unwrap_or(true);
                    b.ensure_catalog(name)?;
                }
                Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }
            }
            (Some(l), None) if crate::python_env::parse(name).is_some() => crate::python_env::pinned(store, name, l, locked)?,
            (Some(l), None) => Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() },
            (None, _) => {
                ensure!(!locked || Builder::is_recipe(name), "{name} isn't in {lock_name}; run without --locked to add it");
                let index = index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"))?;
                let mut b = Builder::new(store, index);
                b.allow_unfree = project.unfree.unwrap_or(true);
                b.upgrade = upgrade;
                crate::ops::resolve(&b, index, &dir, name)?
            }
        };
        if locked && Builder::is_recipe(name)
            && let Some(l) = old_lock.packages.get(name) {
                ensure!(l.paths == entry.paths, "{name} builds something different from what {lock_name} says; run without --locked to update it");
            }
        let inputs = crate::python_env::inputs(store, &entry);
        locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev: None, inputs });
        entries.push(entry);
    }
    let plan = crate::replace::Plan { everywhere: project.replace.clone(), only: project.replace_in.clone() };
    if !plan.is_empty() {
        let index = index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"))?;
        let mut b = Builder::new(store, index);
        b.allow_unfree = project.unfree.unwrap_or(true);
        crate::replace::apply(&b, index, &dir, &plan, entries.iter_mut().map(|e| (e.attr.as_str(), &mut e.paths)).collect())?;
    }
    if only_packages {
        entries.truncate(project.packages.len()); // (The services' come after them.)
    }
    let mut paths: Vec<String> = entries.iter().flat_map(|e| e.paths.clone()).collect();
    store.realise(&paths)?;
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    let mut from: BTreeMap<String, &str> = BTreeMap::new();
    for s in services.iter().filter(|_| !only_packages) {
        for (k, v) in &s.exports {
            if env.insert(k.clone(), v.clone()).is_some_and(|old| &old != v) && !project.env.contains_key(k) {
                eprintln!("{k}: {} and {} both set it; {}'s is used (`{k}` in `environment` in {file_name} picks one)", from[k], s.name, s.name);
            }
            from.insert(k.clone(), &s.name);
        }
    }
    for (k, v) in project.env.iter().filter(|_| !only_packages) {
        // (A secret is sealed here still, and is never read for variables.)
        let v = if crate::secrets::marked(v).is_some() { v.clone() } else { expand(v, |n| if n == "NAMI_PROJECT" { Some(dir.display().to_string()) } else if LISTS.contains(&n) { None } else { std::env::var(n).ok() }) };
        env.insert(k.clone(), v);
    }
    // Secrets go into memory only, never a file: the develop script doesn't get them.
    let mut secret_env = BTreeMap::new();
    if env.values().any(|v| crate::secrets::marked(v).is_some()) {
        let keys = crate::secrets::Keys::mine();
        for (k, v) in env.iter().filter(|(_, v)| crate::secrets::marked(v).is_some()) {
            let where_ = if project.env.contains_key(k) { format!("env.{k}") } else { format!("services.{}.exports.{k}", from.get(k).copied().unwrap_or("?")) };
            let plain = keys.reveal(v).map_err(|e| anyhow!("{}: {where_}: can't open the secret: {e:#}; {}", file.display(), crate::secrets::access_hint()))?;
            secret_env.insert(k.clone(), plain);
        }
        env.retain(|k, _| !secret_env.contains_key(k));
    }
    let reason = develop_reason(&project, index.as_ref()).filter(|_| !only_packages);
    if let Some(r) = reason.as_ref().filter(|_| project.develop.is_none()) {
        eprintln!("build environment on ({r}); `develop false` in {file_name} turns it off");
    }
    let npm = crate::npm_global::for_project(store, &dir, &paths).filter(|_| !only_packages);
    let rc = if reason.is_some() {
        let index = index.as_ref().ok_or_else(|| anyhow!("no package catalog here yet; run `sudo nami update --from ...`"))?;
        Some(develop_rc(store, index, &dir, &project, npm.as_deref(), &env, &entries, &mut paths)?)
    } else {
        None
    };

    let mut new_lock = lock::Lock {
        moving: Vec::new(),
        version: 1,
        catalog: if pinned_catalog.is_none() { lock::catalog(&store.var_dir()) } else { old_lock.catalog.clone() },
        packages: locked_now,
        runtime: old_lock.runtime.clone(), // never a project's; kept rather than dropped
        layers: old_lock.layers.clone(),
        sources: lock::load(&lock_path).map(|l| l.sources).unwrap_or_else(|_| old_lock.sources.clone()),
        latest: lock::load(&lock_path).map(|l| l.latest).unwrap_or_else(|_| old_lock.latest.clone()),
        followed: followed_now,
        // A project's lock keeps no Flathub apps; what its packages were made from is kept as it was.
        flathub: old_lock.flathub.clone(),
        downloads: downloads_now,
        opened: old_lock.opened.clone(),
        releases: releases_now,
        conda: conda_now,
        elsewhere: old_lock.elsewhere.clone(),
        first: old_lock.first.clone(),
        by_import: old_lock.by_import,
    };
    new_lock.keep_others(&old_lock, &others);
    if locked {
        ensure!(new_lock.packages == old_lock.packages, "{lock_name} would change; run without --locked");
    } else if new_lock != old_lock {
        new_lock.by_import = !settled.waits();
        lock::save(&lock_path, &new_lock)?;
        eprintln!("wrote {}", lock_path.display());
    }
    if !only_packages {
        profiles.register_project(&dir, &paths)?;
    }

    let secrets: Vec<(String, String)> = secret_env.clone().into_iter().collect();
    env.extend(secret_env);
    let vars = env_vars(&dir, &paths, npm.as_deref(), &env);
    let own = env.into_iter().collect();
    Ok(Env { dir, entries, vars, own, rc, services, secrets })
}

/// The stdenv setup nixpkgs builds run, with the project's packages as inputs.
/// Returns the path of a bash script to source.
#[allow(clippy::too_many_arguments)]
fn develop_rc(store: &Store, index: &Index, dir: &Path, project: &Project, npm: Option<&Path>, env: &BTreeMap<String, String>, entries: &[Entry], roots: &mut Vec<String>) -> Result<PathBuf> {
    let out = |attr: &str, o: &str| index.get(attr).ok().and_then(|p| p.outputs.get(o).cloned().flatten());
    let stdenv = out("stdenv", "out").ok_or_else(|| anyhow!("the catalog has no stdenv"))?;
    let mut build_inputs = Vec::new();
    let mut native = Vec::new();
    for e in entries {
        if let Ok(pkg) = index.get(&e.attr) {
            for o in ["dev", "out", "lib", "bin"] {
                if let Some(Some(p)) = pkg.outputs.get(o) {
                    if o == "bin" || o == "out" && !pkg.outputs.contains_key("bin") {
                        native.push(p.clone());
                    }
                    if o != "bin" {
                        build_inputs.push(p.clone());
                    }
                }
            }
        } else {
            native.extend(e.paths.clone());
        }
    }
    if !project.packages.iter().any(|p| p == "pkg-config") {
        native.extend(out("pkg-config", "out")); // so `pkg-config --cflags` just works
    }
    let mut needed = vec![stdenv.clone()];
    // stdenv's setup needs bash 4 or newer; a Mac's own is 3.2.
    let bash = if crate::index::MAC { Some(out("bashInteractive", "out").or_else(|| out("bash", "out")).ok_or_else(|| anyhow!("the catalog has no bash, which a build environment needs on a Mac"))?) } else { None };
    needed.extend(bash.clone());
    needed.extend(build_inputs.iter().cloned());
    needed.extend(native.iter().cloned());
    needed.sort();
    needed.dedup();
    store.realise(&needed)?;
    roots.extend(needed);

    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let work = store.cache_dir().join("plates").join(key(dir));
    fs::create_dir_all(&work)?;
    let mut rc = String::from("# Written by nami for the project in ");
    rc += &format!("{}: nixpkgs' build environment, like `nix develop`.\n", dir.display());
    rc += "_nami_path=\"$PATH\"\n";
    rc += &format!("export stdenv={}\n", quote(&stdenv));
    rc += &format!("export buildInputs={}\n", quote(&build_inputs.join(" ")));
    rc += &format!("export nativeBuildInputs={}\n", quote(&native.join(" ")));
    rc += &format!("export out={} NIX_BUILD_TOP=\"${{TMPDIR:-/tmp}}\" NIX_BUILD_CORES=\"$(nproc 2>/dev/null || echo 1)\"\n", quote(&work.join("out").display().to_string()));
    rc += "export SHELL=\"${SHELL:-/bin/bash}\" NIX_STORE=/nix/store SOURCE_DATE_EPOCH=315532800 TERM=\"${TERM:-xterm-256color}\"\n";
    rc += &source_setup();
    // Back to an interactive shell: strict mode and exit trap off, your own
    // programs after the project's.
    rc += "set +eu; set +o pipefail; trap - EXIT; export PATH=\"$PATH:$_nami_path\"; unset _nami_path\n";
    if let Some(n) = npm {
        rc += &format!("export PATH={}:\"$PATH\"\n", quote(&n.display().to_string()));
    }
    // The project is outside the store: the compiler mustn't skip its paths (-I ~/code/x).
    rc += "export NIX_ENFORCE_PURITY=0\n";
    for (k, v) in env {
        ensure!(crate::up::valid_var(k), "environment: {k:?} isn't a variable name (letters, digits and _)");
        // (`$PATH` in PATH is the one of this environment.)
        let v = if LISTS.contains(&k.as_str()) { quote(v).replace(&format!("${{{k}}}"), &format!("'\"${k}\"'")).replace(&format!("${k}"), &format!("'\"${k}\"'")) } else { quote(v) };
        rc += &format!("export {k}={v}\n");
    }
    if let Some(certs) = crate::runtime::mac_certs() {
        rc += &format!("export NIX_SSL_CERT_FILE=\"${{NIX_SSL_CERT_FILE:-{certs}}}\"\n");
    }
    rc += &format!("export NAMI_PROJECT={}\n", quote(&dir.display().to_string()));
    let path = work.join("develop.sh");
    fs::write(&path, rc)?;
    let link = work.join("bash");
    let _ = fs::remove_file(&link);
    if let Some(bash) = bash {
        std::os::unix::fs::symlink(store.phys(&bash).join("bin/bash"), &link)?;
    }
    Ok(path)
}

/// nixpkgs' bash beside `rc` where it chose one (a Mac), else the computer's.
pub fn bash_for(rc: &Path) -> PathBuf {
    let own = rc.with_file_name("bash");
    if own.exists() {
        own
    } else {
        PathBuf::from("bash")
    }
}

/// Each package's setup hook sourced once. A package with no `bin` output
/// (zig, cmake) is both a tool and an input, so stdenv activates it twice,
/// and a hook not written to be sourced again (zig's `readonly
/// zigDefaultCpuFlag`) stops the whole setup.
const HOOKS_ONCE: &str = r#"declare -A _nami_hooks=()
source() {
    if [[ $# -eq 1 && $1 == */nix-support/setup-hook ]]; then
        [[ -n ${_nami_hooks[$1]-} ]] && return 0
        _nami_hooks[$1]=1
    fi
    builtin source "$@"
}
"#;

/// What stdenv sets for a build alone, put back: certificates that aren't there, since a build has
/// no network, and on a Mac the locale tables of nixpkgs' libc (PATH_LOCALE).
const BUILD_ONLY: &[&str] = &["SSL_CERT_FILE", "NIX_SSL_CERT_FILE", "PATH_LOCALE"];

fn source_setup() -> String {
    let (mut keep, mut back) = (String::new(), String::new());
    for k in BUILD_ONLY {
        keep += &format!("_nami_{k}=\"${{{k}-}}\"\n");
        back += &format!("if [ -n \"$_nami_{k}\" ]; then export {k}=\"$_nami_{k}\"; else unset {k}; fi; unset _nami_{k}\n");
    }
    format!("{keep}{HOOKS_ONCE}builtin source \"$stdenv/setup\"\nunset -f source; unset _nami_hooks\n{back}")
}

/// Variables that are lists, where a value can add to the environment's own (`$HOME/bin:$PATH`).
const LISTS: &[&str] = &["PATH", "XDG_DATA_DIRS", "MANPATH"];

/// `$NAME` and `${NAME}` in a value, as `value_of` has them. One it hasn't stays as written.
pub(crate) fn expand(text: &str, value_of: impl Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find('$') {
        out += &rest[..at];
        let after = &rest[at + 1..];
        let braced = after.starts_with('{');
        let name = if braced { after[1..].split_once('}').map_or("", |(n, _)| n) } else { &after[..after.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(after.len())] };
        let len = 1 + name.len() + if braced { 2 } else { 0 };
        match Some(name).filter(|n| crate::up::valid_var(n)).and_then(&value_of) {
            Some(v) => {
                out += &v;
                rest = &rest[at + len..];
            }
            None => {
                out.push('$');
                rest = after;
            }
        }
    }
    out + rest
}

pub fn develop_vars(rc: &Path) -> Result<Vec<(String, String)>> {
    let out = std::process::Command::new(bash_for(rc))
        .arg("-c")
        .arg(format!("source '{}' >/dev/null 2>&1; env -0", rc.display()))
        .output()
        .context("running bash")?;
    let before: BTreeMap<String, String> = std::env::vars().collect();
    let skip = ["_", "SHLVL", "PWD", "OLDPWD"];
    Ok(out
        .stdout
        .split(|&b| b == 0)
        .filter_map(|kv| String::from_utf8_lossy(kv).split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .filter(|(k, v)| !skip.contains(&k.as_str()) && before.get(k) != Some(v) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect())
}

fn env_vars(dir: &Path, paths: &[String], npm: Option<&Path>, env: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let join = |sub: &str, existing: &str, fallback: &str| -> String {
        let mut parts: Vec<String> = paths.iter().map(|p| format!("{p}/{sub}")).filter(|p| Path::new(p).exists()).collect();
        let rest = std::env::var(existing).unwrap_or_else(|_| fallback.to_string());
        if !rest.is_empty() {
            parts.push(rest);
        }
        parts.join(":")
    };
    let mut vars = vec![
        ("PATH".to_string(), format!("{}{}", npm.map(|n| format!("{}:", n.display())).unwrap_or_default(), join("bin", "PATH", "/usr/bin:/bin"))),
        ("XDG_DATA_DIRS".to_string(), join("share", "XDG_DATA_DIRS", "/usr/local/share:/usr/share")),
        ("MANPATH".to_string(), join("share/man", "MANPATH", "")),
        ("NAMI_PROJECT".to_string(), dir.display().to_string()),
    ];
    if let Some(certs) = crate::runtime::mac_certs().filter(|_| std::env::var_os("NIX_SSL_CERT_FILE").is_none_or(|v| v.is_empty())) {
        vars.push(("NIX_SSL_CERT_FILE".to_string(), certs.to_string()));
    }
    for (k, v) in env {
        let own = vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).filter(|_| LISTS.contains(&k.as_str()));
        let v = expand(v, |n| own.clone().filter(|_| n == k));
        vars.push((k.clone(), v));
    }
    vars
}

pub fn key(dir: &Path) -> String {
    Sha256::digest(dir.as_os_str().as_encoded_bytes()).iter().take(10).map(|b| format!("{b:02x}")).collect()
}

pub fn exports(vars: &[(String, String)], fish: bool) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let lists = ["PATH", "XDG_DATA_DIRS", "MANPATH"];
    vars.iter()
        // A name a shell can't export is shell code: never written.
        .filter(|(k, _)| crate::up::valid_var(k))
        .map(|(k, v)| match (fish, lists.contains(&k.as_str())) {
            (true, true) => format!("set -gx {k} {}\n", v.split(':').filter(|p| !p.is_empty()).map(quote).collect::<Vec<_>>().join(" ")),
            (true, false) => format!("set -gx {k} {}\n", quote(v)),
            (false, _) => format!("export {k}={}\n", quote(v)),
        })
        .collect()
}

pub fn locate(store: &Store, arg: Option<&str>) -> Result<PathBuf> {
    if let Some(spec) = arg.and_then(|a| a.strip_prefix("github:")) {
        return remote(store, spec);
    }
    let start = match arg.map(PathBuf::from) {
        Some(p) if p.is_file() => {
            ensure!(is_project(&p), "{} is a system or user file, not a project's; `nami apply {}` applies it", p.display(), p.display());
            return Ok(p);
        }
        Some(p) => p,
        None => std::env::current_dir()?,
    };
    match find(&start) {
        Some(f) => Ok(f),
        None => bail!("no {FILE} in {} or above; create one with the tools this project needs:\n\n  from nixpkgs import nodejs\n\n  project website {{\n    packages {{\n      nodejs\n    }}\n  }}\n", start.display()),
    }
}

/// A local project only: its services keep their data in its folder.
pub fn locate_local(arg: Option<&str>) -> Result<PathBuf> {
    ensure!(!arg.is_some_and(|a| a.starts_with("github:")), "services run in a project of yours: clone it, then `nami up` in its folder");
    let start = arg.map(PathBuf::from).unwrap_or(std::env::current_dir()?);
    if start.is_file() {
        return Ok(start);
    }
    find(&start).ok_or_else(|| anyhow!("no {FILE} in {} or above", start.display()))
}

/// Someone else's project at an exact commit, so its own nami.lock decides the tools.
fn remote(store: &Store, spec: &str) -> Result<PathBuf> {
    let (dir, sha, label) = fetch_github(store, spec)?;
    let file = file_in(&dir).ok_or_else(|| anyhow!("github:{label} has no {FILE}"))?;
    eprintln!("project from github:{label} at {}", &sha[..12]);
    Ok(file)
}

/// Download at the commit the ref points to, cached by commit. Returns the
/// directory, the commit and a label. NAMI_GITHUB_MIRROR=<dir> reads a local
/// mirror instead, for tests: `<owner>/<repo>/refs/<ref>` holds a commit,
/// `<owner>/<repo>/<commit>.tar.gz` its source.
pub fn fetch_github(store: &Store, spec: &str) -> Result<(PathBuf, String, String)> {
    let parsed = crate::gitref::parse(&format!("github:{spec}"), crate::gitref::Use::Repo)
        .ok()
        .filter(|r| r.name.is_none())
        .ok_or_else(|| anyhow!("write it as github:owner/repo, github:owner/repo/some/dir or github:owner/repo@v1.2"))?;
    let crate::gitref::Repo::GitHub { owner, repo } = &parsed.repo else { unreachable!() };
    let (owner, repo) = (owner.as_str(), repo.as_str());
    let sub = parsed.path.as_str();
    let git_ref = parsed.git_ref.as_deref().unwrap_or("HEAD");
    let mirror = std::env::var_os("NAMI_GITHUB_MIRROR").map(PathBuf::from);
    let sha = if git_ref.len() == 40 && git_ref.bytes().all(|b| b.is_ascii_hexdigit()) {
        git_ref.to_string()
    } else if let Some(m) = &mirror {
        fs::read_to_string(m.join(owner).join(repo).join("refs").join(git_ref)).with_context(|| format!("{owner}/{repo}@{git_ref} isn't in the mirror"))?.trim().to_string()
    } else {
        store
            .http()
            .get(&format!("https://api.github.com/repos/{owner}/{repo}/commits/{git_ref}"))
            .set("Accept", "application/vnd.github.sha")
            .set("User-Agent", "nami")
            .call()
            .with_context(|| format!("looking up {owner}/{repo}@{git_ref} on GitHub"))?
            .into_string()?
            .trim()
            .to_string()
    };
    ensure!(sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()), "GitHub didn't return a commit for {owner}/{repo}@{git_ref}");
    let dest = store.cache_dir().join("remote").join(format!("github-{owner}-{repo}-{}", &sha[..12]));
    if !dest.is_dir() {
        eprintln!("downloading github:{owner}/{repo} at {}", &sha[..12]);
        let tmp = dest.with_extension("tmp");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;
        let tarball = tmp.join("source.tar.gz");
        match &mirror {
            Some(m) => {
                fs::copy(m.join(owner).join(repo).join(format!("{sha}.tar.gz")), &tarball).with_context(|| format!("{owner}/{repo} at {sha} isn't in the mirror"))?;
            }
            None => {
                let mut body = store
                    .http()
                    .get(&format!("https://codeload.github.com/{owner}/{repo}/tar.gz/{sha}"))
                    .call()
                    .with_context(|| format!("downloading {owner}/{repo}"))?
                    .into_reader();
                std::io::copy(&mut body, &mut fs::File::create(&tarball)?)?;
            }
        }
        let status = std::process::Command::new("tar")
            .args(["-xzf", "source.tar.gz", "--strip-components=1", "--no-same-owner"])
            .current_dir(&tmp)
            .status()
            .context("running tar")?;
        ensure!(status.success(), "unpacking {owner}/{repo} failed");
        fs::remove_file(&tarball)?;
        fs::rename(&tmp, &dest)?;
    }
    let label = format!("{owner}/{repo}{}", if sub.is_empty() { String::new() } else { format!("/{sub}") });
    Ok((dest.join(sub), sha, label))
}

/// Variables before `nami hook` loaded the project (None: unset). Hex-encoded
/// in NAMI_HOOK_SAVED, so any value survives the shell.
fn saved_vars() -> BTreeMap<String, Option<String>> {
    let hex = hook_var("SAVED").unwrap_or_default();
    let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()).collect();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn stamp(file: &Path, trust: &Path) -> String {
    let m = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).map(|t| format!("{:?}", t)).unwrap_or_default();
    // The allowed list too: `nami allow` loads the project at the next prompt.
    format!("{}|{}|{}|{}", file.display(), m(file), m(&lock_for(file)), m(trust))
}

// ---- Projects you allowed (`nami allow`) ----
//
// The cd hook runs a project's setup in your shell: its env:, its tools on PATH. A folder
// you cloned or unpacked is someone else's, so the hook loads only a project you allowed,
// as it was when you allowed it: its file, its nami.lock and the local files it lists.

/// Where the projects you allowed are kept: `$XDG_DATA_HOME/nami/allowed-projects.json`.
pub fn trust_file() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/nonexistent"))
        .join("nami/allowed-projects.json")
}

fn allowed_list(trust: &Path) -> BTreeMap<String, String> {
    fs::read(trust).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn canonical(file: &Path) -> Result<PathBuf> {
    file.canonicalize().with_context(|| format!("reading {}", file.display()))
}

/// A SHA-256 over the project's file, its nami.lock, and the local files and package
/// folders it names (`./tools`, `../shared.nami`), and what those name in turn.
pub fn digest(file: &Path) -> Result<String> {
    let mut h = Sha256::new();
    let mut seen = std::collections::BTreeSet::new();
    fn add(h: &mut Sha256, path: &Path, seen: &mut std::collections::BTreeSet<PathBuf>, depth: usize) {
        let Ok(path) = path.canonicalize() else { return };
        if depth > 8 || !seen.insert(path.clone()) {
            return;
        }
        let Ok(data) = fs::read(&path) else { return };
        h.update(path.as_os_str().as_encoded_bytes());
        h.update([0]);
        h.update((data.len() as u64).to_le_bytes());
        h.update(&data);
        // What it names by a local path, wherever in it.
        let Ok(text) = std::str::from_utf8(&data) else { return };
        let Ok(value) = crate::lang::read::<serde_yaml::Value>(text) else { return };
        let base = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let mut named = Vec::new();
        fn strings(v: &serde_yaml::Value, out: &mut Vec<String>) {
            match v {
                serde_yaml::Value::String(s) => out.push(s.clone()),
                serde_yaml::Value::Sequence(l) => l.iter().for_each(|x| strings(x, out)),
                serde_yaml::Value::Mapping(m) => m.iter().for_each(|(k, x)| {
                    strings(k, out);
                    strings(x, out)
                }),
                serde_yaml::Value::Tagged(t) => strings(&t.value, out),
                _ => {}
            }
        }
        strings(&value, &mut named);
        // (nami's own services change with nami.)
        for text in named.iter().filter_map(|s| crate::new::service_text(s.strip_prefix(crate::config::OWN_PREFIX)?)) {
            h.update(text.as_bytes());
        }
        for s in named.iter().filter(|s| s.starts_with("./") || s.starts_with("../")) {
            let p = base.join(s);
            if p.is_dir() {
                for name in [crate::build::RECIPE_FILE, "checks.nami", "default.nami"] {
                    add(h, &crate::oldnames::find_in(&p, name), seen, depth + 1);
                }
            } else if crate::oldnames::has_nami_extension(&p) || p.extension().is_some_and(|e| e == "yaml" || e == "yml") {
                add(h, &p, seen, depth + 1);
            }
        }
    }
    let file = canonical(file)?;
    add(&mut h, &file, &mut seen, 0);
    let lock = lock_for(&file);
    if let Ok(data) = fs::read(&lock) {
        h.update(b"\0lock\0");
        h.update(&data);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether the project at `file` is one you allowed, unchanged since.
pub fn allowed(trust: &Path, file: &Path) -> bool {
    let Ok(path) = canonical(file) else { return false };
    allowed_list(trust).get(&path.display().to_string()).is_some_and(|d| digest(&path).is_ok_and(|now| &now == d))
}

/// `nami allow`: the hook loads this project, as it is now. `allow: false` forgets it.
pub fn allow(trust: &Path, file: &Path, allow: bool) -> Result<()> {
    let path = canonical(file)?;
    let mut list = allowed_list(trust);
    if allow {
        list.insert(path.display().to_string(), digest(&path)?);
    } else {
        list.remove(&path.display().to_string());
    }
    if let Some(d) = trust.parent() {
        fs::create_dir_all(d).with_context(|| format!("making {}", d.display()))?;
    }
    crate::store::write_atomic(trust, &serde_json::to_vec_pretty(&list)?)
}

/// A project file someone else could have put there: owned by another person (not you or
/// root), or in a folder anyone can write to (like /tmp). The hook passes it by.
pub fn planted(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let me = unsafe { libc::geteuid() };
    let owned = |p: &Path| fs::metadata(p).is_ok_and(|m| m.uid() == me || m.uid() == 0);
    let open = |p: &Path| fs::metadata(p).is_ok_and(|m| m.mode() & 0o002 != 0);
    let dir = file.parent().unwrap_or(Path::new("."));
    !owned(file) || !owned(dir) || open(dir) || fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink() && !owned(&canonical(file).unwrap_or_default()))
}

/// NAMI_PLATE_<name> is what an older nami set.
fn hook_var(name: &str) -> Option<String> {
    std::env::var(format!("NAMI_HOOK_{name}")).or_else(|_| std::env::var(format!("NAMI_PLATE_{name}"))).ok()
}

/// `nami hook-env`, run before every prompt. Silent, and doesn't touch the
/// store, when nothing changed.
pub fn hook_env(fish: bool, prepare: impl FnOnce(&Path) -> Result<Vec<(String, String)>>) -> Result<String> {
    hook_env_in(&std::env::current_dir()?, &trust_file(), fish, prepare)
}

fn hook_env_in(here: &Path, trust: &Path, fish: bool, prepare: impl FnOnce(&Path) -> Result<Vec<(String, String)>>) -> Result<String> {
    // One someone else could have put there isn't looked at.
    let target = find(here).filter(|f| !planted(f));
    let active = hook_var("DIR").filter(|s| !s.is_empty());
    let target_dir = target.as_ref().and_then(|f| f.parent()).map(|d| d.display().to_string());
    if target_dir == active && target.as_ref().map(|f| stamp(f, trust)) == hook_var("STAMP") {
        return Ok(String::new());
    }
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let set = |k: &str, v: &str| if fish { format!("set -gx {k} {}\n", quote(v)) } else { format!("export {k}={}\n", quote(v)) };
    let unset = |k: &str| if fish { format!("set -e {k}\n") } else { format!("unset {k}\n") };
    let saved = saved_vars();
    let mut out = String::new();
    for (k, v) in saved.iter().filter(|(k, _)| crate::up::valid_var(k)) {
        match v {
            Some(v) => {
                out += &set(k, v);
                // SAFETY: nami hook-env has one thread here (nothing before it starts another).
                unsafe { std::env::set_var(k, v) };
            }
            None => {
                out += &unset(k);
                // SAFETY: as above.
                unsafe { std::env::remove_var(k) };
            }
        }
    }
    for k in ["NAMI_HOOK_DIR", "NAMI_HOOK_STAMP", "NAMI_HOOK_SAVED", "NAMI_PLATE_DIR", "NAMI_PLATE_STAMP", "NAMI_PLATE_SAVED"] {
        out += &unset(k);
    }
    if active.is_some() && target.is_none() {
        eprintln!("nami: left the project in {}", active.unwrap_or_default());
    }
    let Some(file) = target else { return Ok(out) };
    let dir = file.parent().unwrap_or(Path::new("."));
    // Remember this project even if it fails, so it isn't retried at every prompt.
    out += &set("NAMI_HOOK_DIR", &dir.display().to_string());
    out += &set("NAMI_HOOK_STAMP", &stamp(&file, trust));
    // Only one you allowed, as it was then: nothing is fetched, built or opened before.
    if !allowed(trust, &file) {
        let again = if allowed_list(trust).contains_key(&canonical(&file).map(|f| f.display().to_string()).unwrap_or_default()) { " changed since you allowed it" } else { "" };
        eprintln!("nami: {} has a project{again}; `nami allow` loads it here", dir.display());
        return Ok(out);
    }
    match prepare(&file) {
        Ok(vars) => {
            let vars: Vec<(String, String)> = vars.into_iter().filter(|(k, _)| crate::up::valid_var(k)).collect();
            let before: BTreeMap<String, Option<String>> = vars.iter().map(|(k, _)| (k.clone(), std::env::var(k).ok())).collect();
            for (k, v) in &vars {
                out += &if fish && ["PATH", "XDG_DATA_DIRS", "MANPATH"].contains(&k.as_str()) {
                    format!("set -gx {k} {}\n", v.split(':').filter(|p| !p.is_empty()).map(&quote).collect::<Vec<_>>().join(" "))
                } else {
                    set(k, v)
                };
            }
            let hex: String = serde_json::to_vec(&before)?.iter().map(|b| format!("{b:02x}")).collect();
            out += &set("NAMI_HOOK_SAVED", &hex);
            eprintln!("nami: project loaded from {}", dir.display());
        }
        Err(e) if crate::style::is_said_as_check(&format!("{e:#}")) => eprintln!("nami: the project in {} didn't load:\n{e:#}", dir.display()),
        Err(e) => eprintln!("nami: the project in {} didn't load: {e:#}", dir.display()),
    }
    Ok(out)
}

pub fn hook_script(shell: &str) -> Result<&'static str> {
    Ok(match shell {
        "bash" => "_nami_hook() { local s=$?; eval \"$(nami hook-env)\"; return $s; }\ncase \";${PROMPT_COMMAND:-};\" in *\";_nami_hook;\"*) ;; *) PROMPT_COMMAND=\"_nami_hook${PROMPT_COMMAND:+;$PROMPT_COMMAND}\" ;; esac\n",
        "zsh" => "_nami_hook() { eval \"$(nami hook-env)\"; }\nautoload -Uz add-zsh-hook\nadd-zsh-hook precmd _nami_hook\nadd-zsh-hook chpwd _nami_hook\n",
        "fish" => "function _nami_hook --on-variable PWD --on-event fish_prompt\n    nami hook-env --fish | source\nend\n",
        other => bail!("nami hook knows bash, zsh and fish, not {other:?}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_a_command_or_a_map_and_run_what_they_depend_on_first() {
        let p: Project = serde_yaml::from_str("tasks:\n  build: make\n  lint: { run: lint ., description: Checks the style }\n  test: { run: make test, depends: [build, lint] }\n  all: { depends: [test, build] }\n").unwrap();
        assert_eq!(p.tasks["build"], Task { run: Some("make".into()), ..Task::default() });
        assert_eq!(p.tasks["lint"].shown(), "Checks the style");
        assert_eq!(p.tasks["build"].shown(), "make");
        assert_eq!(task_order(&p.tasks, "test").unwrap(), ["build", "lint", "test"]);
        assert_eq!(task_order(&p.tasks, "all").unwrap(), ["build", "lint", "test", "all"]);
        assert!(format!("{:#}", task_order(&p.tasks, "deploy").unwrap_err()).contains("no task deploy"));
        let e = serde_yaml::from_str::<Project>("tasks: { test: [a, b] }\n").unwrap_err().to_string();
        assert!(e.contains("a task is a command"), "{e}");
        let e = serde_yaml::from_str::<Project>("tasks: { test: { description: x } }\n").unwrap_err().to_string();
        assert!(e.contains("run:"), "{e}");
        let cyc: Project = serde_yaml::from_str("tasks: { a: { run: x, depends: b }, b: { run: y, depends: [a] } }\n").unwrap();
        assert!(format!("{:#}", task_order(&cyc.tasks, "a").unwrap_err()).contains("in a circle (a -> b -> a)"));
    }

    #[test]
    fn service_versions_as_written() {
        let text = "services:\n  - python-api:\n      use: postgres\n      version: 3.10\n  - redis: { version: 7 }\n  - db: { version: \"16\" }\n";
        let mut value: serde_yaml::Value = crate::yaml_text::from_str(text).unwrap();
        crate::config::package_map(&mut value, "t").unwrap();
        let v = |n: &str| value["services"][n]["version"].as_str().map(String::from).or_else(|| value["services"][n]["version"].as_u64().map(|n| n.to_string()));
        assert_eq!(v("python-api").as_deref(), Some("3.10"), "not 3.1");
        assert_eq!(v("redis").as_deref(), Some("7"));
        assert_eq!(v("db").as_deref(), Some("16"));
    }

    fn tree(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nami-project-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        dir
    }

    #[test]
    fn system_and_user_style_files_are_not_projects() {
        assert!(is_project_text("packages: [jq]\nenv: { A: b }\n"));
        assert!(is_project_text("packages: [jq]\n"));
        assert!(is_project_text("packages: [jq]\nunfree: false\n"));
        assert!(is_project_text("tasks: { test: cargo test }\nhostname: x\n")); // a mistake; its errors get shown
        assert!(is_project_text(": not yaml: [")); // so are these
        assert!(!is_project_text("packages: [jq]\naliases: { ll: ls -l }\n"));
        assert!(!is_project_text("history: 10\n"));
        assert!(!is_project_text("caches: []\nsecrets: { recipients: [] }\n"));
        assert!(has_project_keys("develop: true\n") && !has_project_keys("packages: [jq]\nhostname: x\n"));
    }

    #[test]
    fn a_package_no_cache_has_is_said_before_anything_is_fetched() {
        let root = std::env::temp_dir().join(format!("nami-project-uncached-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("nix/var/nami")).unwrap();
        let index = r#"{"firecracker":{"name":"firecracker-1.17.0","outputs":{"out":"/nix/store/hp3j28k0v0c3dpdap5i04z2cbgg8m9x4-firecracker-1.17.0"},"uncached":true},
            "buildable":{"name":"buildable-1","outputs":{"out":"/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-buildable-1"},"uncached":true,"closure":"0000"},
            "shellcheck":{"name":"shellcheck-0.11.0","outputs":{"bin":"/nix/store/yrynapygpcy20zxrwr15n1g769vk59ji-shellcheck-0.11.0-bin"}}}"#;
        fs::write(root.join("nix/var/nami/index.json"), index).unwrap();
        let store = Store::open_direct_readonly(&root).unwrap();
        let index = Index::load(&store).unwrap();
        let e = no_cache_has(&store, &index, "firecracker", None).unwrap_err().to_string();
        assert_eq!(e, "firecracker: no binary cache has nixpkgs' build of it (nixpkgs couldn't build it), and this catalog has no way to build it here; a later catalog may have it, or a recipe of your own (package.nami) can make it");
        // Built here (said), from the cache, a recipe, or pinned elsewhere: nothing to say.
        no_cache_has(&store, &index, "buildable", None).unwrap();
        no_cache_has(&store, &index, "shellcheck", None).unwrap();
        no_cache_has(&store, &index, "./vm/firecracker", None).unwrap();
        no_cache_has(&store, &index, "firecracker", Some(&["/nix/store/kw4sgn8pmd35jmpm302jq0ffkpk2ww1r-firecracker-1.17.0".to_string()])).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_name_not_in_the_catalog_is_said_as_check_says_it() {
        let root = std::env::temp_dir().join(format!("nami-project-typo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("nix/var/nami")).unwrap();
        let pkg = |n: &str| format!("\"{n}\":{{\"name\":\"{n}-1\",\"outputs\":{{\"out\":\"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-{n}-1\"}}}}");
        fs::write(root.join("nix/var/nami/index.json"), format!("{{{},{},{}}}", pkg("jq"), pkg("nodejs"), pkg("ripgrep"))).unwrap();
        let store = Store::open_direct_readonly(&root).unwrap();
        let index = Index::load(&store).unwrap();
        let file = root.join(FILE);
        fs::write(&file, "packages:\n  - nodejs\n  - ripgrpe\n  - jqq\n").unwrap();
        let wanted: Vec<String> = ["nodejs", "ripgrpe", "jqq"].map(String::from).to_vec();
        let shown = crate::config::path_from(&std::env::current_dir().unwrap(), &file).display().to_string();
        let e = all_in_catalog(&file, &wanted, &index, |_| false).unwrap_err().to_string();
        assert_eq!(
            e,
            format!("{shown}:3: error: ripgrpe isn't in the catalog (did you mean `ripgrep`?)\n{shown}:4: error: jqq isn't in the catalog (did you mean `jq`?)")
        );
        // Said as such, not after an `error: ` of its own.
        assert!(crate::style::is_said_as_check(&e));
        assert!(!crate::style::is_said_as_check("unknown package \"ripgrpe\""));
        // What the lock pins is taken as it is; names the catalog has, too.
        all_in_catalog(&file, &wanted, &index, |n| n != "nodejs").unwrap();
        all_in_catalog(&file, &wanted[..1], &index, |_| false).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn find_takes_the_nearest_project() {
        let dir = tree("find");
        let deep = dir.join("a/b");
        assert_eq!(find(&deep), None);
        fs::write(dir.join("a/user.nami"), "packages: [git]\naliases: { gs: git status }\n").unwrap();
        assert_eq!(find(&deep), None);
        fs::write(dir.join("project.nami"), "packages: [ripgrep]\ntasks: { t: rg --version }\n").unwrap();
        assert_eq!(find(&deep), Some(dir.join("project.nami")));
        assert_eq!(lock_for(&dir.join("project.nami")), dir.join("nami.lock"));
        assert_eq!(summary(&dir, None).unwrap().file, dir.join("project.nami").display().to_string());
        fs::write(dir.join("a/b/project.nami"), "packages: []\n").unwrap();
        assert_eq!(find(&deep), Some(deep.join("project.nami")));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "the computer's bash: a Mac's is 3.2, and its build environments use nixpkgs' bash")]
    fn a_setup_hook_sourced_twice_runs_once() {
        // As stdenv's setup does for zig: its hook from inside activatePackage, once per role.
        let dir = tree("hooks");
        fs::create_dir_all(dir.join("zig/nix-support")).unwrap();
        fs::write(dir.join("zig/nix-support/setup-hook"), "readonly zigDefaultCpuFlag=-Dcpu=baseline\nhooked=$((hooked + 1))\n").unwrap();
        fs::write(dir.join("other.sh"), "other=$((other + 1))\n").unwrap();
        fs::write(
            dir.join("setup"),
            "set -eu\ndeclare -a fromSetup=(a b)\nhooked=0 other=0\nactivatePackage() { local -r hostOffset=$2; source \"$1/nix-support/setup-hook\"; source \"$1/../other.sh\"; }\nactivatePackage \"$Z\" -1\nactivatePackage \"$Z\" 0\n",
        )
        .unwrap();
        let script = format!("stdenv={}\n{}\necho \"$hooked $other ${{#fromSetup[@]}} $zigDefaultCpuFlag $(type -t source)\"", dir.display(), source_setup());
        let out = std::process::Command::new("bash").arg("-c").arg(&script).env("Z", dir.join("zig")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        // The hook once, other scripts each time, setup's arrays global, and `source` the builtin again.
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1 2 2 -Dcpu=baseline builtin");
        // Without it, the second sourcing stops setup.
        let plain = format!("stdenv={}\nsource \"$stdenv/setup\"\necho ok", dir.display());
        let out = std::process::Command::new("bash").arg("-c").arg(&plain).env("Z", dir.join("zig")).output().unwrap();
        assert!(!out.status.success() || !String::from_utf8_lossy(&out.stdout).contains("ok"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_env_name_is_one_a_shell_can_export() {
        let p: Project = serde_yaml::from_str("env:\n  'X;touch /tmp/pwned;Y': v\n").unwrap();
        let e = check_env_names(Path::new("project.nami"), &p).unwrap_err().to_string();
        assert!(e.contains("isn't a variable name"), "{e}");
        let p: Project = serde_yaml::from_str("env:\n  RUST_LOG: debug\n  _X1: y\n").unwrap();
        assert!(check_env_names(Path::new("project.nami"), &p).is_ok());
        for bad in ["1X", "A-B", "$(id)", "A B", ""] {
            assert!(!crate::up::valid_var(bad), "{bad}");
        }
        // Written only when it's a name: never shell code.
        let out = exports(&[("$(id)".into(), "x".into()), ("OK".into(), "it's".into())], false);
        assert_eq!(out, "export OK='it'\\''s'\n");
    }

    #[test]
    fn the_hook_loads_only_a_project_you_allowed_as_it_was() {
        let dir = tree("allow");
        let trust = dir.join("data/allowed-projects.json");
        let file = dir.join("a/project.nami");
        fs::write(&file, "packages: [./tool]\nenv: { A: b }\n").unwrap();
        fs::create_dir_all(dir.join("a/tool")).unwrap();
        fs::write(dir.join("a/tool/package.nami"), "name: tool\n").unwrap();
        let deep = dir.join("a/b");
        let ran = std::cell::Cell::new(0);
        let run = |trust: &Path| {
            hook_env_in(&deep, trust, false, |_| {
                ran.set(ran.get() + 1);
                Ok(vec![("A".into(), "b".into())])
            })
            .unwrap()
        };
        // Not allowed: nothing prepared, no variable but the hook's own.
        let out = run(&trust);
        assert!(!out.contains("export A="), "{out}");
        assert!(!allowed(&trust, &file));
        allow(&trust, &file, true).unwrap();
        assert!(allowed(&trust, &file));
        assert!(run(&trust).contains("export A='b'"));
        // A changed file, lock or package folder it lists: asked again.
        fs::write(dir.join("a/tool/package.nami"), "name: tool\nshell: evil\n").unwrap();
        assert!(!allowed(&trust, &file));
        allow(&trust, &file, true).unwrap();
        fs::write(dir.join("a/nami.lock"), "{}\n").unwrap();
        assert!(!allowed(&trust, &file));
        allow(&trust, &file, true).unwrap();
        fs::write(&file, "packages: [./tool]\nenv: { A: c }\n").unwrap();
        assert!(!run(&trust).contains("export A="));
        allow(&trust, &file, false).unwrap();
        assert!(!allowed(&trust, &file));
        assert_eq!(ran.get(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_project_in_a_folder_anyone_can_write_to_is_passed_by() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tree("planted");
        let file = dir.join("a/project.nami");
        fs::write(&file, "packages: []\n").unwrap();
        assert!(!planted(&file));
        fs::set_permissions(dir.join("a"), fs::Permissions::from_mode(0o1777)).unwrap();
        assert!(planted(&file));
        fs::set_permissions(dir.join("a"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn variables_in_a_projects_environment() {
        let of = |n: &str| match n { "HOME" => Some("/home/ada".to_string()), "NAMI_PROJECT" => Some("/src/shop".to_string()), _ => None };
        for (text, want) in [
            ("$NAMI_PROJECT/data", "/src/shop/data"),
            ("${HOME}/bin:$PATH", "/home/ada/bin:$PATH"),
            ("$HOMEX $HOME", "$HOMEX /home/ada"),
            ("a$ $$ ${} ${x y} $1 ${HOME", "a$ $$ ${} ${x y} $1 ${HOME"),
            ("pa$$word", "pa$$word"),
        ] {
            assert_eq!(super::expand(text, of), want, "{text}");
        }
        let vars = super::env_vars(Path::new("/src/shop"), &[], None, &BTreeMap::from([("PATH".to_string(), "/mine:$PATH".to_string()), ("X".to_string(), "$PATH".to_string())]));
        let last = |k: &str| vars.iter().rfind(|(n, _)| n == k).unwrap().1.clone();
        assert!(last("PATH").starts_with("/mine:/") && !last("PATH").contains('$'), "{}", last("PATH"));
        assert_eq!(last("X"), "$PATH", "a list is only its own");
    }

    #[test]
    fn what_a_build_alone_needs_is_put_back() {
        let dir = std::env::temp_dir().join(format!("nami-build-only-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("setup"), "export SSL_CERT_FILE=/no-cert-file.crt NIX_SSL_CERT_FILE=/no-cert-file.crt PATH_LOCALE=/nix/store/x\n").unwrap();
        let script = format!("stdenv={}\n{}\necho \"${{SSL_CERT_FILE-none}} ${{NIX_SSL_CERT_FILE-none}} ${{PATH_LOCALE-none}} ${{_nami_SSL_CERT_FILE-none}}\"", dir.display(), super::source_setup());
        let out = std::process::Command::new("bash").arg("-c").arg(&script).env_remove("SSL_CERT_FILE").env_remove("PATH_LOCALE").env("NIX_SSL_CERT_FILE", "/mine.pem").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "none /mine.pem none none\n", "{}", String::from_utf8_lossy(&out.stderr));
        fs::remove_dir_all(&dir).unwrap();
    }
}
