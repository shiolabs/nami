//! `nami apply`, `check`, `show`, `options`, `layers`, `status` and `export`, and what an apply says when done.

use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::build::Builder;
use crate::config::Config;
use crate::index::Index;
use crate::profile::{Entry, Profiles};
use crate::store::Store;
use crate::cmd::files::{CHILD_APPS, base_of, default_config, ensure_system_config, is_system_config, personal_config, system_config};
use crate::cmd::generations::clean_up_early;
use crate::cmd::setup::{repo_note_seen, repo_note_set_seen, repo_system_file, sha256_hex, system_use};
use crate::{folder_rule, appstore, auto_update, bundle_app, casks, formulae, cleanup, config, config_edit, errors, etc, flathub, foreign, hardware, home, import, index, lock, log, machine, oldnames, ops, profile, project, python_env, replace, schema, services, store, style, tell};

pub(crate) fn check_default(cwd: &std::path::Path) -> Option<PathBuf> {
    project::find(cwd).map(|f| config::path_from(cwd, &f))
}

fn check_file(file: &std::path::Path, base: Option<PathBuf>, index: Option<&Index>) -> Result<(Vec<config::Diagnostic>, String)> {
    let text = if file.as_os_str() == "-" {
        let mut t = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut t)?;
        t
    } else {
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?
    };
    Ok((check_text(file, &text, base, index), text))
}

/// All that's wrong with `text`, at its line and column.
pub(crate) fn check_text(file: &std::path::Path, text: &str, base: Option<PathBuf>, index: Option<&Index>) -> Vec<config::Diagnostic> {
    if !crate::lang::is(text) {
        return check_once(file, text, base, index);
    }
    let mut diags = crate::lang::all::mistakes(text, |t| check_once(file, t, base.clone(), index));
    for d in &mut diags {
        if let Some(row) = d.line.checked_sub(1).and_then(|l| text.lines().nth(l)) {
            d.column = crate::lang::all::column(row, &d.message);
        }
    }
    diags.sort_by_key(|d| d.line);
    diags
}

fn check_once(file: &std::path::Path, text: &str, base: Option<PathBuf>, index: Option<&Index>) -> Vec<config::Diagnostic> {
    // What agents may do: a small file of its own (crate::agents).
    if file.file_name().is_some_and(|n| n == crate::agents::FILE) {
        return crate::agents::problems(text).into_iter().map(|(line, message)| config::Diagnostic { line, column: 0, severity: config::Severity::Error, message, hint: None }).collect();
    }
    // A package's checks: each a command, and what it says.
    if file.file_name().is_some_and(|n| oldnames::is_named(n, "checks.nami")) {
        return match crate::yaml_text::from_str(text) {
            Err(m) => vec![config::Diagnostic { line: m.line, column: m.column, severity: config::Severity::Error, message: m.message, hint: m.hint }],
            Ok(v) if v.is_null() => Vec::new(),
            Ok(v) => serde_yaml::from_value::<std::collections::BTreeMap<String, config::computer::Check>>(v).err().map(|e| config::Diagnostic { line: 0, column: 0, severity: config::Severity::Error, message: e.to_string(), hint: None }).into_iter().collect(),
        };
    }
    // A component says no more than that it reads (`nami component check` knows the rest); a
    // project's service is read as `nami up` does.
    let service = file.parent().and_then(|p| p.file_name()).is_some_and(|d| d == "services");
    match crate::lang::kind(text) {
        Some("component") => return Vec::new(),
        Some(kind @ ("theme" | "style" | "design")) => return crate::look_files::problems(kind, text),
        kind if kind == Some("service") || kind.is_none() && service && file.is_file() => {
            let base = file.parent().and_then(std::path::Path::parent).unwrap_or(std::path::Path::new("."));
            let at = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf()).display().to_string();
            return crate::up::parse(&at, &serde_yaml::Value::Null, base).err().map(|e| config::Diagnostic { line: 0, column: 0, severity: config::Severity::Error, message: format!("{e:#}").replace(&format!("services.{at}: "), ""), hint: None }).into_iter().collect();
        }
        _ => {}
    }
    let text = text.to_string();
    let base = base.unwrap_or_else(|| file.parent().filter(|p| !p.as_os_str().is_empty() && file.as_os_str() != "-").unwrap_or(std::path::Path::new(".")).to_path_buf());
    let system = is_system_config(file) || file.file_name().is_some_and(|n| oldnames::is_named(n, config::SYSTEM_FILE));
    let mut diags = if system {
        config::check_tier(&text, &base, index, config::Tier::System)
    } else if file == personal_config() {
        config::check_tier(&text, &base, index, config::Tier::User)
    } else if project::is_project(file) {
        config::check_project(&text, &base, index)
    } else {
        config::check(&text, &file.display().to_string(), &base, index)
    };
    diags.extend(config::secret_notes(&text, system));
    // Off namiOS, say what only namiOS acts on, except for another computer's folder in a config repo.
    let another = config::in_config_repo(&base) && std::fs::canonicalize(&base).ok().and_then(|b| b.file_name().map(|f| f.to_string_lossy().into_owned())) != config::hostname();
    let here = !config::another_kind();
    if system && here && !crate::nami_os::here() && (is_system_config(file) || !another) {
        diags.extend(config::not_on_this_distro(&text, crate::machine::distro_name().as_deref(), index));
    }
    if is_system_config(file) && here {
        let file = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        diags.extend(hardware::unmatched(&hardware::sys_root(), &file).into_iter().map(|m| config::Diagnostic { line: 0, column: 0, severity: config::Severity::Note, message: m, hint: None }));
    }
    diags.sort_by_key(|d| d.line);
    diags
}

/// The file `nami layers` reads: the one named, else the project you're in, else the default file.
pub(crate) fn layers_file(file: Option<PathBuf>) -> PathBuf {
    match file {
        Some(f) if f.is_dir() => project::file_in(&f).unwrap_or(f),
        Some(f) => f,
        None => std::env::current_dir().ok().and_then(|d| project::find(&d)).unwrap_or_else(default_config),
    }
}

pub(crate) fn layers_command(file: Option<PathBuf>, update: bool, json: bool) -> Result<()> {
    let file = layers_file(file);
    let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let used = if project::is_project(&file) {
        project::read_with_layers(&file)?.1
    } else {
        config::load_with_layers(&text, &file.display().to_string(), &base_of(&file))?.1
    };
    if json {
        let mut seen = std::collections::BTreeSet::new();
        let layers: Vec<serde_json::Value> = used.iter().filter(|u| seen.insert(u.include.clone())).map(|u| serde_json::json!({ "include": u.include, "rev": u.pin.rev, "url": u.pin.url })).collect();
        println!("{}", serde_json::json!({ "file": file, "lock": lock::path_for(&file), "layers": layers }));
        return Ok(());
    }
    // Packages of a repository are at a commit too: forgotten here, the next apply takes the newest.
    let mut moved = Vec::new();
    if update {
        let at = lock::path_for(&file);
        let mut l = lock::load(&at)?;
        moved = l.packages.iter().filter(|(n, p)| ops::is_remote(n) && p.rev.is_some() && !crate::releases::is_release(n)).map(|(n, _)| n.clone()).collect();
        if !moved.is_empty() {
            l.packages.retain(|n, _| !moved.contains(n));
            l.moving = moved.iter().filter(|n| crate::flake::imported(n).is_some()).cloned().collect();
            lock::save(&at, &l)?;
        }
    }
    for n in &moved {
        println!("{n}  the next `nami apply` takes the newest commit");
    }
    if used.is_empty() && !moved.is_empty() {
        return Ok(());
    }
    if used.is_empty() {
        println!("{} includes no layers from repos", file.display());
        return Ok(());
    }
    let mut seen = std::collections::BTreeSet::new();
    for u in used.iter().filter(|u| seen.insert(u.include.clone())) {
        println!("{}  {}  {}", u.include, &u.pin.rev[..12], u.pin.url);
    }
    println!("pinned in {}{}", lock::path_for(&file).display(), if update { "" } else { "; `nami layers --update` moves them to the newest commits" });
    Ok(())
}

/// Instead of `new`, a catalog package's newest version that can't be had: the newest that can, or
/// the one installed (by nami.lock, or in the profile when the lock has moved on) if that's as new.
fn instead_of(store: &Store, index: &Index, new: &Entry, old_lock: &lock::Lock, installed: &[Entry]) -> Option<lock::Locked> {
    let here = |name: &str, paths: &[String]| name != new.name && !paths.is_empty() && paths.iter().all(|p| store.is_valid(store::base_name(p)));
    let version = |name: &str| index::version_key(&crate::query::version_of(name));
    let locked = old_lock.packages.get(&new.attr).filter(|l| here(&l.name, &l.paths)).cloned();
    let had = installed.iter().find(|e| e.attr == new.attr && here(&e.name, &e.paths)).map(|e| lock::Locked { name: e.name.clone(), paths: e.paths.clone(), rev: None, inputs: Vec::new() });
    let had = locked.into_iter().chain(had).max_by_key(|l| version(&l.name));
    let than = had.as_ref().map(|l| crate::query::version_of(&l.name));
    let newer = index.newest_had(store, &new.attr, than.as_deref()).map(|p| lock::Locked { name: p.name.clone(), paths: p.install_paths(), rev: None, inputs: Vec::new() });
    newer.or(had)
}

/// Whether an apply goes on without `name`, which gave `e`, and nobody asked for it by name: on a
/// Mac when it can't be built (not when a download failed, which another try may bring), and
/// anywhere in an upgrade, when its new version can't be built or downloaded: the version there
/// is stays (`Without::go_on`), and the rest is upgraded.
fn goes_without(name: &str, base: &std::path::Path, e: &anyhow::Error, locked: bool, upgrade: bool) -> bool {
    let not_built = crate::build::is_failed_build(e) || format!("{e:#}").contains(casks::NOT_READY_BUILT);
    !locked && (index::MAC && not_built || upgrade && (not_built || crate::build::is_not_had(e))) && !asked_for(name, base, &tell::installing())
}

/// Whether `name`, as the file in `base` has it, is one of those `nami install` was given: a
/// package of one's own by its folder, which the file may name another way.
fn asked_for(name: &str, base: &std::path::Path, given: &[String]) -> bool {
    let folder = |p: PathBuf| std::fs::canonicalize(p).ok();
    given.iter().any(|g| g == name || Builder::is_recipe(name) && Builder::is_recipe(g) && folder(base.join(name)).is_some_and(|f| Some(f) == folder(PathBuf::from(g))))
}

/// A package that isn't the catalog's as it was built before, when its new build failed.
fn kept_of(store: &Store, name: &str, old_lock: &lock::Lock, installed: &[Entry]) -> Option<lock::Locked> {
    let here = |paths: &[String]| !paths.is_empty() && paths.iter().all(|p| store.is_valid(store::base_name(p)));
    let locked = old_lock.packages.get(name).filter(|l| here(&l.paths)).cloned();
    locked.or_else(|| installed.iter().find(|e| e.attr == name && here(&e.paths)).map(|e| lock::Locked { name: e.name.clone(), paths: e.paths.clone(), rev: None, inputs: Vec::new() }))
}

/// nami.lock's version of a package that was built on another computer: no cache has it, and the
/// catalog now can build its own version alone, which is taken instead.
fn only_newer_builds(store: &Store, index: &Index, name: &str, l: &lock::Locked) -> bool {
    index.get(name).is_ok_and(|p| p.build_closure().is_some() && p.install_paths() != l.paths)
        && l.paths.iter().any(|p| !store.is_valid(store::base_name(p)) && matches!(store.in_a_cache(store::base_name(p)), Ok(false)))
}

/// What an apply goes on without, as it can't be built.
#[derive(Default)]
struct Without {
    unavailable: Vec<String>,
    /// Said in the plan: the version that stays.
    held: Vec<String>,
    /// Their names.
    stays: Vec<String>,
}

impl Without {
    /// `name` can't be built: the version there is (`had`) stays, else it's left out on a Mac, and
    /// the apply fails elsewhere.
    fn go_on(&mut self, file: &std::path::Path, name: &str, e: anyhow::Error, had: Option<lock::Locked>, wanted: &mut Vec<Entry>, locked_now: &mut std::collections::BTreeMap<String, lock::Locked>) -> Result<()> {
        let Some(l) = had else {
            if !index::MAC {
                return Err(e);
            }
            eprintln!("{}: leaving out {name}: {e:#}", file.display());
            self.unavailable.push(name.to_string());
            return Ok(());
        };
        let said = format!("{name} stays at {}: its new version wasn't built", crate::query::version_of(&l.name));
        eprintln!("{}: {said}: {e:#}", file.display());
        self.held.push(said);
        wanted.push(Entry { attr: name.to_string(), name: l.name.clone(), paths: l.paths.clone() });
        locked_now.insert(name.to_string(), l);
        self.stays.push(name.to_string());
        Ok(())
    }
}

/// What `name` was made from outside nixpkgs, for nami.lock: what it fetched now, else (made
/// before, the same) what the lock had.
fn record_downloads(now: &mut std::collections::BTreeMap<String, Vec<lock::Download>>, name: &str, paths: &[String], old: &lock::Lock) {
    let fetched = crate::keep::take_fetched();
    let files = if !fetched.is_empty() {
        fetched
    } else if old.packages.get(name).is_some_and(|l| l.paths == paths) {
        old.downloads.get(name).cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    if !files.is_empty() {
        now.insert(name.to_string(), files);
    }
}

/// What nami.lock had of `name`, in the new one too.
fn keep_known<T: Clone>(now: &mut std::collections::BTreeMap<String, T>, was: &std::collections::BTreeMap<String, T>, name: &str) {
    if let Some(v) = was.get(name) {
        now.insert(name.to_string(), v.clone());
    }
}

/// Whether a source with this sha256 is in the store already (build.rs' fetch_url's record).
fn source_here(store: &Store, sha256: &str) -> bool {
    std::fs::read_dir(store.cache_dir().join("sources")).into_iter().flatten().flatten().any(|e| {
        e.file_name().to_string_lossy().strip_prefix(sha256).is_some_and(|rest| rest.starts_with('-'))
            && std::fs::read_to_string(e.path()).is_ok_and(|p| store.is_valid(store::base_name(p.trim())))
    })
}

/// `nami apply --locked`, before it changes anything: everything the file lists from outside
/// nixpkgs can be had, here, from the keep or from where it came from. Else it says which.
fn check_can_be_had(store: &Store, lock: &lock::Lock, listed: &[String], file: &std::path::Path, mine: bool) -> Result<()> {
    use crate::keep::Need;
    let mut out: Vec<String> = listed.iter().filter_map(|p| flathub::id(p)).filter(|i| !lock.flathub.contains_key(*i)).map(|i| format!("{}{i}: isn't in nami.lock (apply without --locked to add it)", flathub::PREFIX)).collect();
    let mut needs = crate::keep::needs(lock, Some(listed));
    // The downloads you installed: your own file's lock has them.
    let places = foreign::Places::here();
    let opened: Vec<(String, lock::Download)> = if mine { crate::keep::opened_needs(lock) } else { Vec::new() };
    let installed = |sha: &str| foreign::records(&places).iter().any(|r| r.sha256 == sha);
    needs.extend(opened.iter().filter(|(_, d)| !installed(&d.sha256)).map(|(n, d)| (n.clone(), Need::File(d.clone()))));
    let built = |name: &str| {
        lock.packages.get(name).is_some_and(|l| !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(store::base_name(p)) || store.in_a_cache(store::base_name(p)).unwrap_or(false)))
    };
    let here = |name: &str, need: &Need| match need {
        Need::File(d) => built(name) || source_here(store, &d.sha256),
        Need::Flatpak { reference, commit, .. } => flathub::is_at(reference, commit),
    };
    out.extend(crate::keep::missing(&needs, &here, &flathub::remote_has));
    if out.is_empty() {
        return Ok(());
    }
    for l in &out {
        eprintln!("  {l}");
    }
    Err(errors::coded_hint(
        errors::Code::NotFound,
        format!("{} can't be set up exactly as nami.lock has it: {} can't be had, so nothing was changed", file.display(), tell::count(out.len(), "thing", "things")),
        "`nami keep --check` lists what your keep lacks; on a computer that has them, `nami keep` adds them.".to_string(),
    ))
}

/// A person's apply: a settings file an installed program wrote as a file of its own moves
/// into home/ and is linked on this apply (unless `keep-settings: false`), and the repo's git
/// seals the secrets of home/'s files.
fn keep_settings(config: Config, file: &std::path::Path, text: &str, base: &std::path::Path) -> Result<(Config, bool)> {
    let Some(home_dir) = std::env::var_os("HOME").map(PathBuf::from) else { return Ok((config, false)) };
    let (own, shared) = crate::dotfiles::home_dirs(file);
    for dir in shared.iter().chain([&own]).filter(|d| d.is_dir()) {
        if let Err(e) = crate::home_secrets::guard_repo(dir) {
            eprintln!("{}", style::err().dim(&format!("{}: git can't be set up to seal its secrets: {e:#}", dir.display())));
        }
    }
    if config.home.as_ref().and_then(|h| h.keep_settings) == Some(false) {
        return Ok((config, false));
    }
    match crate::home_keep::auto_keep(&home_dir, file, &config.packages, &crate::dotfiles::home_dir_for(file, false)) {
        Ok(moved) if !moved.is_empty() => {
            if let Some(dir) = shared.as_ref().filter(|d| d.is_dir()).or(Some(&own)).filter(|d| d.is_dir()) {
                let _ = crate::home_secrets::guard_repo(dir);
            }
            Ok((config::load_text(text, &file.display().to_string(), base)?, true))
        }
        Ok(_) => Ok((config, false)),
        Err(e) => {
            eprintln!("{}", style::err().dim(&format!("programs' settings files: {e:#}")));
            Ok((config, false))
        }
    }
}

pub(crate) fn apply_config(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool) -> Result<()> {
    apply_config_with(store, profiles, file, locked, upgrade, false)
}

/// `a, b and c`.
fn and_list(parts: &[String]) -> String {
    match parts.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => parts.join(""),
    }
}

pub(crate) fn services_status(profiles: &Profiles) -> Result<Vec<serde_json::Value>> {
    let Some(s) = profiles.current()?.and_then(|m| m.services) else { return Ok(Vec::new()) };
    let Some(target) = profiles.services_target() else { return Ok(Vec::new()) };
    let names: Vec<String> = s.units.iter().map(|u| u.name.clone()).collect();
    let states = services::states(&target, &names);
    Ok(s.units.iter().zip(states).map(|(u, state)| serde_json::json!({ "name": u.service, "unit": u.name, "user": s.user, "enable": u.enable, "state": state })).collect())
}

/// The daily update's apply: all of it at the newest with `everything`, else only a Mac's
/// casks. An app that's open now is left for the next day.
pub(crate) fn apply_config_daily(store: &Store, profiles: &Profiles, file: &std::path::Path, everything: bool) -> Result<()> {
    apply_config_as(store, profiles, file, false, everything, casks::Upgrade::NewestClosed, false, false).map(drop)
}

pub(crate) fn apply_config_with(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool, dry_run: bool) -> Result<()> {
    // An agent whose rules say try-first: only a plan whose try passed.
    if !dry_run
        && let Some((agent, rules)) = crate::agents::try_first(profiles.is_system())?
    {
        let now = plan_config(store, profiles, file, locked, upgrade)?;
        if now.changes {
            let gate = crate::plan_try::Gate::TryFirst { agent, rules, editing: EDITING.with(|e| e.get()) };
            crate::plan_try::require(&crate::plan_try::dir(&store.cache_dir()), &now, &gate)?;
        }
    }
    apply_unchecked(store, profiles, file, locked, upgrade, dry_run)
}

fn apply_unchecked(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool, dry_run: bool) -> Result<()> {
    apply_config_as(store, profiles, file, locked, upgrade, if upgrade { casks::Upgrade::Newest } else { casks::Upgrade::No }, dry_run, false).map(drop)
}

thread_local! {
    /// An install's or removal's edit of the file is being applied (it's put back if that fails).
    static EDITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What applying `file` would do, changing nothing: what `--dry-run` finds, as a plan with its
/// hash. What's needed to find it may be downloaded, as a dry run does.
pub(crate) fn plan_config(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool) -> Result<crate::plan::Plan> {
    plan_built(store, profiles, file, locked, upgrade).map(|(p, _)| p)
}

/// The plan, with what it built to get there.
pub(crate) fn plan_built(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool) -> Result<(crate::plan::Plan, crate::plan_try::Built)> {
    let cask_upgrade = if upgrade { casks::Upgrade::Newest } else { casks::Upgrade::No };
    apply_config_as(store, profiles, file, locked, upgrade, cask_upgrade, true, true)?.ok_or_else(|| {
        errors::coded_hint(errors::Code::Unsupported, format!("{}: on namiOS the system's file is the whole system, and --plan doesn't cover it yet; nothing was changed", file.display()), "`nami apply --system --dry-run` shows what would change.")
    })
}

/// `nami apply --plan-hash`: the plan made again, compared with the one looked at, then applied
/// only if they're the same. The plan is made as `--plan` makes it, so nothing differs but time.
/// With `tried` (or an agent's `try-first: true`), only if that plan's try passed.
pub(crate) fn apply_planned(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool, hash: &str, tried: bool) -> Result<()> {
    let now = plan_config(store, profiles, file, locked, upgrade)?;
    crate::plan::check(&crate::plan::dir(&store.cache_dir()), hash, &now)?;
    let gate = match crate::agents::try_first(profiles.is_system())? {
        Some((agent, rules)) => Some(crate::plan_try::Gate::TryFirst { agent, rules, editing: false }),
        None => tried.then_some(crate::plan_try::Gate::Flag),
    };
    if let Some(gate) = gate.filter(|_| now.changes || tried) {
        crate::plan_try::require(&crate::plan_try::dir(&store.cache_dir()), &now, &gate)?;
    }
    apply_unchecked(store, profiles, file, locked, upgrade, false)
}

/// `nami apply --try`: the plan made (and, given a hash, the one with that hash), its result
/// built and checked in a scratch place, the outcome kept. Nothing else changes.
pub(crate) fn try_planned(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool, hash: Option<&str>) -> Result<crate::plan_try::Tried> {
    let (now, built) = plan_built(store, profiles, file, locked, upgrade)?;
    if let Some(h) = hash {
        crate::plan::check(&crate::plan::dir(&store.cache_dir()), h, &now)?;
    }
    crate::plan_try::run(store, profiles, &now, &built)
}

/// `nami apply --try`'s outcome: as data with --json, else a line a check. A failed try exits 1.
fn print_tried(t: &crate::plan_try::Tried) -> Result<()> {
    if errors::json() {
        println!("{}", serde_json::to_string(t)?);
    } else {
        let paint = style::out();
        for l in crate::plan_try::human(t) {
            println!("{}", paint.line(&l));
        }
        let failed = t.checks.iter().filter(|c| !c.passed).count();
        let again = if t.scope == "system" { "nami apply --system" } else { "nami apply" };
        let counted = tell::count(t.checks.len(), "check", "checks");
        if failed == 0 {
            println!("{}", paint.line(&format!("✓ Plan {} passed its try: {counted} · nothing was changed · {again} --plan-hash {}", &t.hash[..12], t.hash)));
        } else {
            println!("{}", paint.line(&format!("✗ Plan {} failed its try: {failed} of {counted} failed · nothing was changed", &t.hash[..12])));
        }
    }
    if !t.passed {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }
    Ok(())
}

/// [`folder_rule`]'s correction of `file`, before it's read.
pub(crate) fn settle(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, dry_run: bool) -> folder_rule::Settled {
    folder_rule::settle_setup(profiles, file, folder_rule::Write::when(dry_run, locked || crate::deploy::active()), store.root())
}

#[allow(clippy::too_many_arguments)]
fn apply_config_as(store: &Store, profiles: &Profiles, file: &std::path::Path, locked: bool, upgrade: bool, cask_upgrade: casks::Upgrade, dry_run: bool, planning: bool) -> Result<Option<(crate::plan::Plan, crate::plan_try::Built)>> {
    // One apply of a profile at a time, the file read once it's this one's turn.
    let _turn = if dry_run { None } else { profiles.apply_turn() };
    let settled = settle(store, profiles, file, locked, dry_run);
    let text = std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    anyhow::ensure!(
        !project::has_project_keys(&text) && file.file_name().is_none_or(|n| !crate::oldnames::is_named(n, project::FILE)),
        "{} is a project's file (its tools are for `nami shell` and `nami run` there); `nami apply` is for system.nami and user.nami",
        file.display()
    );
    let base = base_of(file);
    // ~/.config/nami may be a config repo's checkout: this computer's own files stay out of it.
    if !dry_run && file == personal_config() {
        if let Some(dir) = lock::path_for(file).parent().filter(|d| d.is_dir()) {
            machine::ignore_own_files(dir);
        }
        // Your user.nami linked from the top of a checkout (~/.config/nami/user.nami): the link too.
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Some(top) = file.parent().filter(|d| d.join(".git").is_dir() && lock::path_for(file).parent() != Some(*d) && home.as_deref() != Some(*d)) {
            machine::ignore_own_files(top);
        }
    }
    let lock_path = lock::path_for(file);
    let mut old_lock = lock::load(&lock_path)?;
    // (A deploy's packages are from the catalog its nami.lock names, on every server.)
    let index = if crate::deploy::active() { crate::deploy::server::pinned_index(store, &old_lock, locked)? } else { Index::load(&store).ok() };
    // Lint first: better to say what's wrong than to fail halfway.
    let tier = if profiles.is_system() { config::Tier::System } else { config::Tier::User };
    // Your own file: its lock has the downloads you installed too.
    let mine = !profiles.is_system() && !profile::is_root() && same_file(file, &personal_config());
    // A name the catalog no longer has is left out, loudly, so a setup from a years-old repo
    // still comes up. What nami.lock pins is installed as pinned.
    let mut left_out: Vec<(String, String)> = Vec::new();
    let mut said = Vec::new();
    let problems: Vec<_> = config::check_tier(&text, &base, if locked { None } else { index.as_ref() }, tier)
        .into_iter()
        .filter(|d| d.severity == config::Severity::Error)
        .filter(|d| match d.message.strip_suffix(" isn't in the catalog").or_else(|| d.message.strip_suffix(casks::NOT_A_CASK)).or_else(|| d.message.strip_suffix(formulae::NOT_A_FORMULA)) {
            Some(p) if old_lock.packages.contains_key(p) => false,
            Some(p) => {
                left_out.push((p.to_string(), d.hint.clone().unwrap_or_default()));
                said.push(config::Diagnostic { severity: config::Severity::Warning, message: format!("{}, so it's left out", d.message), hint: d.hint.clone(), ..*d });
                false
            }
            None => true,
        })
        .collect();
    // The ways of writing YAML a nami file leaves out: it applies as it did, and says the plain way.
    let shown_file = file.display().to_string();
    let mut warnings: Vec<serde_json::Value> = Vec::new();
    for d in config::strict_yaml(&text).iter().chain(&config::folder_notes(&text, &base)).chain(&settled.said).chain(&said) {
        eprintln!("{}", d.shown(&shown_file, style::err()));
        warnings.push(crate::fixes::diagnostic(d, &shown_file, &text));
    }
    if !problems.is_empty() {
        for d in &problems {
            eprintln!("{}", d.shown(&shown_file, style::err()));
        }
        let listed: Vec<serde_json::Value> = problems.iter().map(|d| crate::fixes::diagnostic(d, &shown_file, &text)).collect();
        let mut data = serde_json::json!({ "file": shown_file, "line": problems[0].line, "problems": listed });
        for k in ["pointer", "fix", "choices"] {
            if let Some(v) = listed[0].get(k) {
                data[k] = v.clone();
            }
        }
        return Err(errors::reasoned(errors::Code::InvalidFile, "invalid_file", format!("{} has {} problem(s); nothing was changed", file.display(), problems.len()), format!("`nami check {} --json` lists them, by line.", file.display()), data));
    }
    // An agent's change: only what its rules allow, before anything changes (crate::agents).
    crate::agents::check_change(tier == config::Tier::System, || crate::agents::change_in(profiles, file, None, &text, &base, index.as_ref()))?;
    // What it all says as it's applied, kept with the change: its sets may change after.
    let mut read = if dry_run { None } else { crate::agents::Read::of(&text, &shown_file, &base).ok() };
    let (loaded, sources) = if planning { crate::flat::recorded(|| config::load_text(&text, &shown_file, &base)) } else { (config::load_text(&text, &shown_file, &base), Vec::new()) };
    let mut config: Config = loaded?;
    // What its `on` blocks have for other computers keeps its pins in nami.lock.
    let others = config::elsewhere(&text, &shown_file, &base, false);
    old_lock.without_others(&others, &config.packages.iter().cloned().chain(services::parse_all(&config.services).map(|l| services::packages(&l)).unwrap_or_default()).collect());
    for (path, package) in crate::dotfiles::waiting() {
        eprintln!("{}: leaving out {path} while {package} isn't installed", file.display());
    }
    if tier == config::Tier::User && !dry_run && !profile::is_root() {
        // A file an app saved over its link: what it saved goes into your setup's file first.
        if let Some(home) = std::env::var_os("HOME")
            && let Err(e) = crate::home::relink(std::path::Path::new(&home), &profiles.home_link_base(), None)
        {
            eprintln!("{}", style::err().dim(&format!("your linked settings files: {e:#}")));
        }
        let (kept, moved) = keep_settings(config, file, &text, &base)?;
        config = kept;
        if moved {
            read = crate::agents::Read::of(&text, &shown_file, &base).ok();
            config = config::load_text(&text, &shown_file, &base)?;
        }
    }
    // Community packages it has that have been blocked since: said, never removed by itself.
    for h in crate::blocked::found() {
        let (said, _) = h.said(&text, &shown_file, tier == config::Tier::System);
        eprintln!("{}", style::err().line(&format!("⚠ {said}")));
        warnings.push(serde_json::json!({ "reason": "warning", "file": shown_file, "severity": "warning", "message": said }));
    }
    // keep: copies of what's from outside nixpkgs, taken before the websites and added to.
    crate::keep::set_current(config.keep.as_deref().map(|k| crate::keep::Keep::open(k, &base)).transpose().with_context(|| format!("{}: keep:", file.display()))?);
    if locked {
        // The lock pins Arch's packages, so the package lists on hand do.
        crate::aur::arch::use_cached_lists();
    }
    if locked && !dry_run {
        check_can_be_had(store, &old_lock, &config.packages, file, mine)?;
    }
    // Off namiOS, the recipes the file lists itself set up their files and services here too.
    if !crate::nami_os::here() && tier == config::Tier::System {
        for said in config::own_setup() {
            let (recipe, what) = said.rsplit_once(": ").unwrap_or((&said, ""));
            let recipe = recipe.trim_end_matches("/package.nami");
            match what.strip_suffix(" (only on namiOS)") {
                Some(left) => {
                    let keys: Vec<String> = left.split(", ").map(String::from).collect();
                    eprintln!("{}: {recipe}: leaving out its {}: only namiOS sets them up", file.display(), and_list(&keys))
                }
                None => eprintln!("{}: {recipe}: its {what} too, as the file's own", file.display()),
            }
        }
    }
    if !index::MAC && let Some(s) = &mut config.settings {
        let theirs: Vec<String> = s.keys().filter(|d| crate::mac_defaults::is_apples(d)).cloned().collect();
        if !theirs.is_empty() {
            eprintln!("{}: leaving out settings of {}: a Mac's, not on Linux", file.display(), tell::and_list(&theirs));
            s.retain(|d, _| !crate::mac_defaults::is_apples(d));
        }
    }
    let config = if index::MAC { mac_only(config, file, profiles.is_system()) } else { config };
    let (config, cask_wanted) = casks_of(config, index.as_ref(), file, &left_out, profiles.is_system());
    let (config, appstore_listed, formula_wanted) = mac_sources_of(config, file, &left_out, profiles.is_system());
    // An App Store app by name is the id nami.lock has for it, else the one Apple's search finds.
    let (appstore_wanted, appstore_unfound) = if appstore_listed.is_empty() { (Vec::new(), Vec::new()) } else { appstore::want(&appstore_listed, &old_lock, locked) };
    tell::set_cleanup(config.cleanup.unwrap_or_default().words(), profiles.is_system() && profile::is_root());
    if !dry_run && cleanup::space_low(&store.phys(store::STORE_DIR)) {
        clean_up_early(store, profiles, &config);
    }
    if tier == config::Tier::System && !dry_run && profile::is_root() && !crate::nami_os::here() && is_system_config(file)
        && let Err(e) = auto_update::set_up(store.root(), config::updates_itself(&text)) {
            eprintln!("{}: updates: the daily update's timer is unchanged ({e:#})", file.display());
        }
    if tier == config::Tier::User && profile::is_child() && (!config.packages.is_empty() || !config.services.is_empty()) {
        anyhow::bail!("{}: {CHILD_APPS}; take `packages` and `services` out of it", file.display());
    }
    if config.os.is_some() && tier == config::Tier::System {
        // On namiOS the file is the whole system.
        if crate::nami_os::here() {
            anyhow::ensure!(profile::is_root(), "changing the system takes root (an admin's `nami apply` goes through the daemon)");
            if planning {
                return Ok(None);
            }
            return crate::nami_os::require()?.switch(store, file, &config, dry_run).map(|_| None);
        }
        if let Some(keys) = config::only_on_nami_os(&text) {
            let work = if keys.contains(" and ") { "work" } else { "works" };
            let distro = crate::machine::distro_name().unwrap_or_else(|| "This distribution".into());
            eprintln!("{}: {keys} only {work} on namiOS. {distro} keeps its own (`nami check` says each line)", file.display());
        }
    }
    // A folder that lists packages was also the catalog's program of the folder's name, before.
    for (name, path) in config::groups() {
        let listed = config.packages.iter().any(|p| *p == name || index::split_version(p).0 == name || p.strip_suffix(name.as_str()).is_some_and(|s| s.ends_with(':')));
        if old_lock.packages.contains_key(&name) && !listed && !cask_wanted.iter().any(|c| c.listed.ends_with(&format!(":{name}"))) && !formula_wanted.iter().any(|f| f.name == name) {
            eprintln!("{}: {path} is the packages it lists, so {name} from the catalog goes; to keep it, add `{name}` to {path}/package.nami", file.display());
        }
    }
    // A set isn't in the lock, so a locked apply knows it by its folder.
    if locked {
        left_out.extend(config.packages.iter().filter(|p| config::is_plain_entry(p) && config::is_package_file(p) && !old_lock.packages.contains_key(*p)).map(|p| (p.clone(), String::new())));
    }
    // Check what its sets list. A namiOS set is a whole computer: elsewhere the system stays as it is.
    if let (Some(index), false) = (index.as_ref(), locked) {
        for p in &config.packages {
            let plain = config::is_plain_entry(p);
            if plain && config::is_set(p, index) && !left_out.iter().any(|(l, _)| l == p) {
                // No program of its name to install. Its services and files apply here when
                // its folder is listed by path (what's left out was said above); nami's own
                // packages' setup is namiOS's.
                if !config::set_up_here(p) {
                    let parts = config::package_setup(p);
                    let distro = crate::machine::distro_name().unwrap_or_else(|| "this distribution".into());
                    if !parts.is_empty() {
                        eprintln!("{}: leaving out {p} ({}): only namiOS sets it up; {distro} keeps its own system", file.display(), and_list(&parts));
                    }
                }
                left_out.push((p.clone(), String::new()));
            } else if plain && index.get(p).is_err() && !old_lock.packages.contains_key(p) && !left_out.iter().any(|(l, _)| l == p) {
                eprintln!("{}: leaving out {p}: it isn't in the catalog (a set lists it)", file.display());
                left_out.push((p.clone(), String::new()));
            } else if plain && !left_out.iter().any(|(l, _)| l == p) && !config::set_up_here(p) {
                // nami sets this program up on its own computers; here it comes alone.
                let parts = config::package_setup(p);
                if !parts.is_empty() {
                    let name = index::split_version(p).0;
                    let own = match import::deb_name(name) {
                        Some(deb) if std::path::Path::new("/usr/bin/apt").exists() => format!("for those, this system's own: sudo apt install {deb}"),
                        _ => "for those, this system's own package".to_string(),
                    };
                    let parts = and_list(&parts);
                    eprintln!("{}: {p}: the program alone here; on a computer nami makes (`nami usb`) it also gets {parts}; {own}", file.display());
                }
            }
        }
    }
    anyhow::ensure!(
        !is_system_config(file) || (config.home.is_none() && config.settings.is_none()),
        "{}: home settings are each person's own; put them in your user.nami (this is system.nami)",
        file.display()
    );
    let mut service_list = services::parse_all(&config.services)?;
    let mut services_skipped = Vec::new();
    if !service_list.is_empty()
        && let services::Backend::Unsupported(why) = services::backend(store.root()) {
            // Everything else still comes up; the services wait for a systemd.
            services_skipped = std::mem::take(&mut service_list).into_iter().map(|s| s.name).collect();
            eprintln!("{}: leaving out the services ({}): {why}", file.display(), services_skipped.join(", "));
        }
    anyhow::ensure!(config.files.is_empty() || profiles.is_system(), "{}: files: writes /etc, so it's only for system.nami", file.display());
    // Caches first: recipes below may be downloadable from them.
    if profiles.is_system() {
        store.set_caches(&config.caches)?;
    } else {
        store.check_user_caches(&config.caches)?;
    }

    let need_index = || index.as_ref().ok_or_else(|| anyhow::anyhow!("no package catalog here yet; run `sudo nami update --from ...` (or use --locked with a complete nami.lock)"));
    let mut wanted = Vec::new();
    let mut locked_now = std::collections::BTreeMap::new();
    let builder_for = |index| {
        let mut b = Builder::new(&store, index);
        b.allow_unfree = config.allow_unfree();
        b.upgrade = upgrade;
        b
    };
    let mut followed_now = std::collections::BTreeMap::new();
    let mut releases_now = std::collections::BTreeMap::new();
    let mut conda_now = std::collections::BTreeMap::new();
    let mut downloads_now: std::collections::BTreeMap<String, Vec<lock::Download>> = std::collections::BTreeMap::new();
    let from_flathub: Vec<String> = config.packages.iter().filter_map(|p| flathub::id(p)).map(String::from).collect();
    anyhow::ensure!(
        from_flathub.is_empty() || !profiles.is_system(),
        "{}: Flathub's apps are each person's own (flatpak --user): list them in your user.nami",
        file.display()
    );
    let bundles: Vec<String> = config.packages.iter().filter(|p| bundle_app::is_entry(p)).cloned().collect();
    anyhow::ensure!(bundles.is_empty() || !profiles.is_system(), "{}: bundles are each person's own apps: list them in your user.nami", file.display());
    let mut names: Vec<String> = config.packages.iter().filter(|p| !left_out.iter().any(|(l, _)| l == *p) && !flathub::is_flathub(p) && !bundle_app::is_entry(p)).cloned().collect();
    names.extend(services::packages(&service_list).into_iter().filter(|p| !config.packages.contains(p)));
    // On a Mac, what can't be built: left out, or kept at the version there is, with the rest applied.
    let mut without = Without::default();
    let installed_now = profiles.current_packages().unwrap_or_default();
    // The version there is of a catalog package, for one whose new build failed.
    let version_there = |index: &Index, name: &str| -> Result<Option<lock::Locked>> {
        let new = index.get(name)?;
        let new = Entry { attr: name.to_string(), name: new.name.clone(), paths: new.install_paths() };
        Ok(instead_of(store, index, &new, &old_lock, &installed_now))
    };
    for name in &names {
        crate::keep::take_fetched();
        if crate::aur::is_aur(name) {
            // Pinned to its AUR commit and what was said yes to with it; built again (from
            // nami.lock's files) only where it isn't here. Anything not said yes to is asked about.
            let ask = crate::aur::Asking::here(&file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), profiles.is_system(), false);
            let mut said = old_lock.packages.get(name).filter(|l| l.rev.is_some()).cloned();
            let mut pins = old_lock.downloads.get(name).cloned().unwrap_or_default();
            // An upgrade builds newer commits only once they're said yes to.
            if upgrade && !locked && let Some(a) = crate::aur::upgrade_asked(&store, need_index()?, name, said.as_ref(), &pins, &ask)? {
                said = Some(a.locked());
                pins = Vec::new();
            }
            let (entry, rev, inputs) = match said.as_ref() {
                Some(l) if !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(store::base_name(p))) => (Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }, l.rev.clone(), l.inputs.clone()),
                Some(l) => {
                    let index = need_index()?;
                    // (Nothing to build it from offline: said before anything is built.)
                    anyhow::ensure!(!locked || !pins.is_empty(), "{name}: nami.lock has no files for it; apply without --locked to add them");
                    let (e, commit, inputs) = if locked {
                        let (e, c) = crate::aur::resolve(&builder_for(index), index, name, l.rev.as_deref(), &pins, &l.inputs)
                            .map_err(|e| if crate::aur::is_unapproved(&e) { anyhow::anyhow!("{name}: nami.lock doesn't have all it needs ({e}); apply without --locked to say yes to it") } else { e })?;
                        (e, c, l.inputs.clone())
                    } else {
                        match crate::aur::resolve_asking(&builder_for(index), index, name, Some(l), &pins, &ask) {
                            Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                                without.go_on(file, name, e, kept_of(store, name, &old_lock, &installed_now), &mut wanted, &mut locked_now)?;
                                continue;
                            }
                            r => r?,
                        }
                    };
                    if locked && e.paths != l.paths {
                        // Built again from the very files nami.lock has: a PKGBUILD's build needn't
                        // be the same to the bit (a date in a man page), so its path can differ.
                        // The lock stays as it is; anything else fetched is refused (a commit is
                        // the same commit however git packed it).
                        let used = crate::keep::take_fetched();
                        let other: Vec<&lock::Download> = used.iter().filter(|d| !crate::aur::pinned_in(d, &pins)).collect();
                        anyhow::ensure!(other.is_empty(), "{name} needed {} that nami.lock doesn't have; apply without --locked to update the lock", other.iter().map(|d| d.url.as_str()).collect::<Vec<_>>().join(", "));
                        used.iter().for_each(|d| crate::keep::note_fetched(&d.url, &d.sha256));
                        locked_now.insert(name.clone(), l.clone());
                        record_downloads(&mut downloads_now, name, &l.paths, &old_lock);
                        wanted.push(e);
                        continue;
                    }
                    (e, Some(commit), inputs)
                }
                None => {
                    anyhow::ensure!(!locked, "{name} isn't in nami.lock; apply without --locked to add it");
                    let index = need_index()?;
                    let (e, commit, inputs) = crate::aur::resolve_asking(&builder_for(index), index, name, None, &pins, &ask)?;
                    (e, Some(commit), inputs)
                }
            };
            locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev, inputs });
            record_downloads(&mut downloads_now, name, &entry.paths, &old_lock);
            wanted.push(entry);
            continue;
        }
        if crate::langs::is_lang(name) {
            // Pinned to its version and files; built again (from nami.lock's files) only where it isn't here.
            let pinned = old_lock.packages.get(name).filter(|_| !upgrade);
            let (entry, rev) = match pinned {
                Some(l) if !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(store::base_name(p))) => (Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }, l.rev.clone()),
                Some(l) => {
                    let index = need_index()?;
                    let pins = old_lock.downloads.get(name).cloned().unwrap_or_default();
                    anyhow::ensure!(!locked || (!pins.is_empty() && l.rev.is_some()), "{name}: nami.lock has no files for it; apply without --locked to add them");
                    let (e, version) = crate::langs::resolve(&builder_for(index), index, name, l.rev.as_deref(), &pins)?;
                    if locked && e.paths != l.paths {
                        // Built again from the very files nami.lock has: a build needn't be the
                        // same to the bit (a time stamp), so its path can differ. The lock stays.
                        let used = crate::keep::take_fetched();
                        let other: Vec<&lock::Download> = used.iter().filter(|d| !pins.contains(d)).collect();
                        anyhow::ensure!(other.is_empty(), "{name} needed {} that nami.lock doesn't have; apply without --locked to update the lock", other.iter().map(|d| d.url.as_str()).collect::<Vec<_>>().join(", "));
                        used.iter().for_each(|d| crate::keep::note_fetched(&d.url, &d.sha256));
                        locked_now.insert(name.clone(), l.clone());
                        record_downloads(&mut downloads_now, name, &l.paths, &old_lock);
                        wanted.push(e);
                        continue;
                    }
                    (e, Some(version))
                }
                None => {
                    anyhow::ensure!(!locked, "{name} isn't in nami.lock; apply without --locked to add it");
                    let index = need_index()?;
                    let (e, version) = match crate::langs::resolve(&builder_for(index), index, name, None, &[]) {
                        Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                            without.go_on(file, name, e, kept_of(store, name, &old_lock, &installed_now), &mut wanted, &mut locked_now)?;
                            continue;
                        }
                        r => r?,
                    };
                    (e, Some(version))
                }
            };
            locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev, inputs: Vec::new() });
            record_downloads(&mut downloads_now, name, &entry.paths, &old_lock);
            wanted.push(entry);
            continue;
        }
        if crate::conda::is_conda(name) {
            // The packages nami.lock has for this kind of computer, or the newest that fit together.
            let got = match crate::conda::install(&builder_for, &need_index, &store, name, &old_lock, locked, upgrade) {
                Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                    without.go_on(file, name, e, kept_of(store, name, &old_lock, &installed_now), &mut wanted, &mut locked_now)?;
                    continue;
                }
                r => r?,
            };
            if let Some(p) = got.pin {
                conda_now.insert(name.clone(), p);
            }
            locked_now.insert(name.clone(), got.locked);
            record_downloads(&mut downloads_now, name, &got.entry.paths, &old_lock);
            wanted.push(got.entry);
            continue;
        }
        if crate::releases::is_release(name) && !crate::releases::was_a_package(old_lock.packages.get(name)) {
            // The release nami.lock has, with its file for this kind of computer.
            let got = match crate::releases::install(&builder_for, &need_index, &store, name, &old_lock, locked, upgrade) {
                Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                    without.go_on(file, name, e, kept_of(store, name, &old_lock, &installed_now), &mut wanted, &mut locked_now)?;
                    continue;
                }
                r => r?,
            };
            if let Some(p) = got.pin {
                releases_now.insert(name.clone(), p);
            }
            locked_now.insert(name.clone(), got.locked);
            record_downloads(&mut downloads_now, name, &got.entry.paths, &old_lock);
            wanted.push(got.entry);
            continue;
        }
        if ops::is_remote(name) {
            if crate::releases::is_release(name) {
                crate::releases::say_package(name);
            }
            let index = need_index()?;
            let b = builder_for(index);
            // (A recipe folder follows its repo's pin: `nami layers --update` moves it too.)
            let pinned = old_lock.packages.get(name).filter(|l| !crate::flake::moves(&store, name, l.rev.as_deref(), upgrade)).filter(|l| crate::community::fetched(name).is_none_or(|(_, at)| l.rev.as_deref() == Some(at.as_str())));
            // One that follows its releases builds the release this file's lock has it at.
            let followed = old_lock.followed.get(name);
            let (entry, rev, built) = match pinned {
                Some(l) if l.paths.iter().all(|p| store.is_valid(store::base_name(p))) => (Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }, l.rev.clone(), false),
                Some(l) => {
                    crate::follow::seed(name, followed);
                    let (e, sha) = ops::resolve_remote(&b, &store, name, l.rev.as_deref())?;
                    anyhow::ensure!(!locked || e.paths == l.paths, "{name} builds something different from what the lock says");
                    (e, Some(sha), true)
                }
                None => {
                    anyhow::ensure!(!locked, "{name} isn't in the lock; run without --locked to add it");
                    crate::follow::seed(name, followed);
                    match ops::resolve_remote(&b, &store, name, None) {
                        Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                            without.go_on(file, name, e, kept_of(store, name, &old_lock, &installed_now), &mut wanted, &mut locked_now)?;
                            continue;
                        }
                        r => r.map(|(e, sha)| (e, Some(sha), true))?,
                    }
                }
            };
            if let Some(f) = if built { crate::follow::taken(name) } else { followed.cloned() } {
                followed_now.insert(name.clone(), f);
            }
            locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev, inputs: Vec::new() });
            record_downloads(&mut downloads_now, name, &entry.paths, &old_lock);
            wanted.push(entry);
            continue;
        }
        let entry = if Builder::is_recipe(name) {
            let index = need_index()?;
            let e = match ops::resolve(&builder_for(index), index, &base, name) {
                Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                    without.go_on(file, name, e, kept_of(store, name, &old_lock, &installed_now), &mut wanted, &mut locked_now)?;
                    continue;
                }
                e => e?,
            };
            if locked && old_lock.packages.get(name).map(|l| &l.paths) != Some(&e.paths) {
                anyhow::bail!("{name} builds something different from what nami.lock says (the package file or its inputs changed); apply without --locked to update the lock");
            }
            e
        } else if let (false, Some(l), true) = (upgrade, old_lock.packages.get(name), python_env::parse(name).is_some()) {
            python_env::pinned(&store, name, l, locked)?
        } else if let (false, Some(l)) = (upgrade, old_lock.packages.get(name).filter(|l| locked || !index.as_ref().is_some_and(|i| only_newer_builds(store, i, name, l)))) {
            if let Some(index) = index.as_ref().filter(|i| i.get(name).is_ok_and(|p| p.install_paths() == l.paths)) {
                // Unfree policy; build what the cache lacks.
                match builder_for(index).ensure_catalog(name) {
                    Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                        without.go_on(file, name, e, version_there(index, name)?, &mut wanted, &mut locked_now)?;
                        continue;
                    }
                    e => e?,
                }
            }
            Entry { attr: name.clone(), name: l.name.clone(), paths: l.paths.clone() }
        } else {
            anyhow::ensure!(!locked, "{name} isn't in nami.lock; apply without --locked to add it");
            let index = need_index()?;
            match ops::resolve(&builder_for(index), index, &base, name) {
                Err(e) if goes_without(name, &base, &e, locked, upgrade) => {
                    without.go_on(file, name, e, version_there(index, name)?, &mut wanted, &mut locked_now)?;
                    continue;
                }
                e => e?,
            }
        };
        let inputs = python_env::inputs(&store, &entry);
        locked_now.insert(name.clone(), lock::Locked { name: entry.name.clone(), paths: entry.paths.clone(), rev: None, inputs });
        record_downloads(&mut downloads_now, name, &entry.paths, &old_lock);
        wanted.push(entry);
    }
    let Without { mut unavailable, mut held, stays } = without;
    // One that stays as nami.lock has it keeps all nami.lock knows of it.
    for name in stays.iter().filter(|n| old_lock.packages.get(*n).zip(locked_now.get(*n)).is_some_and(|(was, now)| was.paths == now.paths)) {
        keep_known(&mut downloads_now, &old_lock.downloads, name);
        keep_known(&mut followed_now, &old_lock.followed, name);
        keep_known(&mut releases_now, &old_lock.releases, name);
        keep_known(&mut conda_now, &old_lock.conda, name);
    }
    // What can be neither downloaded nor built here isn't put in: the version there is stays, or
    // the newest that can be had is taken. With neither it's left out, not the whole setup.
    if let Some(index) = index.as_ref() {
        // A cache that can't be asked, or answers badly signed, stops here: leaving the package
        // out would hide that.
        let mut keep = Vec::with_capacity(wanted.len());
        for e in &mut wanted {
            let from_catalog = !Builder::is_recipe(&e.attr) && !ops::is_remote(&e.attr) && !crate::aur::is_aur(&e.attr) && !crate::langs::is_lang(&e.attr) && !crate::releases::is_release(&e.attr) && !crate::conda::is_conda(&e.attr);
            let buildable = index.get(&e.attr).is_ok_and(|p| p.build_closure().is_some());
            let mut ok = !from_catalog || buildable;
            if !ok {
                ok = true;
                for p in &e.paths {
                    if !store.is_valid(store::base_name(p)) && !store.in_a_cache(store::base_name(p)).with_context(|| format!("checking {} can be downloaded", e.attr))? {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok && !locked && let Some(l) = instead_of(store, index, e, &old_lock, &installed_now) {
                let version = |name: &str| crate::query::version_of(name);
                let said = format!("{} is at {}: {} can't be downloaded yet (no binary cache has it), and nami can't build it here", e.attr, version(&l.name), version(&e.name));
                eprintln!("{}: {said}", file.display());
                held.push(said);
                (e.name, e.paths) = (l.name.clone(), l.paths.clone());
                locked_now.insert(e.attr.clone(), l);
                ok = true;
            }
            if !ok {
                // `nami install` of it fails, and puts the file back.
                if tell::installing().contains(&e.attr) {
                    anyhow::bail!("{} wasn't installed: no binary cache has {} (nixpkgs couldn't build it), and the catalog has no way to build it here", e.attr, e.name);
                }
                eprintln!("{}: leaving out {}: no binary cache has {} (nixpkgs couldn't build it), and the catalog has no way to build it here", file.display(), e.attr, e.name);
                // (Not locked to what can't be had: the next apply looks again.)
                locked_now.remove(&e.attr);
                unavailable.push(e.attr.clone());
            }
            keep.push(ok);
        }
        let mut keep = keep.into_iter();
        wanted.retain(|_| keep.next().unwrap_or(true));
    }
    // replace: swaps a library inside what uses it; the lock keeps what was asked for.
    let plan = config.replace_plan();
    if !plan.is_empty() {
        let index = need_index()?;
        let packages = wanted.iter_mut().map(|e| (e.attr.as_str(), &mut e.paths)).collect();
        replace::apply(&builder_for(index), index, &base, &plan, packages)?;
    }
    let home = if config.home.is_some() || config.settings.is_some() {
        let empty = home::Home::default();
        Some(home::build(store, config.home.as_ref().unwrap_or(&empty), &base, config.settings.clone().unwrap_or_default())?)
    } else {
        None
    };
    let source = crate::deploy::seen_as(&std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf())).display().to_string();
    let units = if service_list.is_empty() {
        None
    } else {
        // Units are read out of the packages, so they must be here first.
        store.realise(&wanted.iter().flat_map(|e| e.paths.clone()).collect::<Vec<_>>())?;
        if index::MAC {
            let built = crate::launchd::build(store, &service_list, &wanted, !profiles.is_system(), &source)?;
            for l in &built.left_out {
                eprintln!("{}: {l}", file.display());
            }
            // Said once, as the job first starts.
            let had = profiles.services_target().map(|t| t.installed()).unwrap_or_default();
            for (label, l) in &built.first {
                if !had.units.contains_key(label) {
                    eprintln!("{}: {l}", file.display());
                }
            }
            Some(built.state)
        } else {
            Some(services::build(store, &service_list, &wanted, !profiles.is_system(), &source)?)
        }
    };
    let etc_files = if config.files.is_empty() { None } else { Some(etc::build(store, &config.files, &base)?) };
    if dry_run {
        wanted.extend(flathub::entries(&from_flathub));
        wanted.extend(bundle_app::entries(&foreign::Places::here(), &bundles));
        // (One installed before it was refused stays, as an apply keeps it.)
        let mut refused: Vec<(String, String)> = casks::refused(&cask_wanted).into_iter().chain(formulae::refused(&formula_wanted)).collect();
        refused.retain(|(p, _)| !old_lock.packages.contains_key(p));
        for (p, why) in &refused {
            eprintln!("{}: leaving out {p}: {why}", file.display());
            warnings.push(serde_json::json!({ "reason": "warning", "file": shown_file, "severity": "warning", "message": format!("leaving out {p}: {why}") }));
        }
        let kept = |e: &Entry| !refused.iter().any(|(p, _)| *p == e.attr);
        wanted.extend(casks::entries(&cask_wanted, &old_lock).into_iter().filter(kept));
        wanted.extend(formulae::entries(&formula_wanted, &old_lock).into_iter().filter(kept));
        wanted.extend(appstore::entries(&appstore_wanted, &old_lock));
        for (p, why) in &appstore_unfound {
            eprintln!("{}: leaving out {p}: {why}", file.display());
            warnings.push(serde_json::json!({ "reason": "warning", "file": shown_file, "severity": "warning", "message": format!("leaving out {p}: {why}") }));
        }
        let defaults = profiles.defaults(home.as_ref(), false)?;
        if planning {
            for said in &held {
                warnings.push(serde_json::json!({ "reason": "warning", "file": shown_file, "severity": "warning", "message": said }));
            }
            for p in &unavailable {
                warnings.push(serde_json::json!({ "reason": "warning", "file": shown_file, "severity": "warning", "message": format!("leaving out {p}: no binary cache has it, and the catalog has no way to build it here") }));
            }
            if !services_skipped.is_empty() {
                warnings.push(serde_json::json!({ "reason": "warning", "file": shown_file, "severity": "warning", "message": format!("leaving out the services ({}): they need systemd, which isn't running here", services_skipped.join(", ")) }));
            }
            if crate::deploy::active() {
                let unlocked: Vec<String> = cask_wanted.iter().map(|c| c.listed.clone()).chain(formula_wanted.iter().map(|f| f.name.clone())).filter(|p| !old_lock.packages.contains_key(p)).collect();
                anyhow::ensure!(unlocked.is_empty(), "{}: {}: nami deploy doesn't lock Homebrew's casks and formulae", crate::deploy::seen_as(file).display(), tell::and_list(&unlocked));
            }
            let now = lock::load(&lock_path)?;
            let mut lock = lock::Lock {
                version: 1,
                catalog: if upgrade || old_lock.catalog.is_none() { lock::catalog(&store.var_dir()) } else { old_lock.catalog.clone() },
                packages: locked_now,
                followed: followed_now,
                downloads: downloads_now,
                releases: releases_now,
                conda: conda_now,
                layers: now.layers,
                sources: now.sources,
                latest: now.latest,
                ..old_lock.clone()
            };
            lock.keep_others(&old_lock, &others);
            let context = PlanContext { file, text: &text, base: &base, sources: &sources, warnings };
            let plan = plan_of(store, profiles, &context, &wanted, units.as_ref(), etc_files.as_ref(), defaults)?;
            return Ok(Some((plan, crate::plan_try::Built { wanted, home, units, etc: etc_files, lock, base: base.clone() })));
        }
        dry_run_report(store, profiles, file, &wanted, units.as_ref(), etc_files.as_ref(), defaults)?;
        return Ok(None);
    }
    // The file is as it was, or an agent was held to its rules above: but nami.lock may say other
    // versions, or lack one.
    if profiles.is_system() {
        let had = profiles.current_packages()?;
        if wanted.iter().any(|w| !had.iter().any(|h| h.attr == w.attr && h.paths == w.paths)) {
            crate::agents::may_upgrade_system()?;
        }
    }
    let (from_flathub, flathub_left, flathub_now) = flathub::install_pinned(&from_flathub, &old_lock.flathub, upgrade);
    wanted.extend(from_flathub);
    for (p, why) in &flathub_left {
        eprintln!("{}: leaving out {p}: {why}", file.display());
    }
    let (from_casks, casks_left) = if cask_wanted.is_empty() { (Vec::new(), Vec::new()) } else { casks::install(store, &cask_wanted, &old_lock, cask_upgrade, locked, profiles.is_system()) };
    for c in from_casks {
        let carried = old_lock.packages.get(&c.entry.attr).is_some_and(|l| l.paths == c.lock.paths);
        match (c.downloads.is_empty(), carried) {
            (false, _) => drop(downloads_now.insert(c.entry.attr.clone(), c.downloads)),
            (true, true) => drop(old_lock.downloads.get(&c.entry.attr).map(|d| downloads_now.insert(c.entry.attr.clone(), d.clone()))),
            (true, false) => {}
        }
        locked_now.insert(c.entry.attr.clone(), c.lock);
        wanted.push(c.entry);
    }
    // `nami install` of a cask that can't be had fails and puts the file back; an apply goes on without it.
    if let Some((p, why)) = casks_left.iter().find(|(p, _)| tell::installing().contains(p)) {
        anyhow::bail!("{p} wasn't installed: {why}");
    }
    for (p, why) in &casks_left {
        eprintln!("{}: leaving out {p}: {why}", file.display());
    }
    // Homebrew's formulae, poured into its prefix; the App Store's apps, installed by it.
    let (from_formulae, formulae_left) = formulae::install(store, &formula_wanted, &old_lock, upgrade, locked, profiles.is_system());
    for f in from_formulae {
        let carried = old_lock.packages.get(&f.entry.attr).is_some_and(|l| l.paths == f.lock.paths);
        match (f.downloads.is_empty(), carried) {
            (false, _) => drop(downloads_now.insert(f.entry.attr.clone(), f.downloads)),
            (true, true) => drop(old_lock.downloads.get(&f.entry.attr).map(|d| downloads_now.insert(f.entry.attr.clone(), d.clone()))),
            (true, false) => {}
        }
        locked_now.insert(f.entry.attr.clone(), f.lock);
        wanted.push(f.entry);
    }
    let (from_appstore, mut appstore_left) = appstore::install(store, &appstore_wanted, &old_lock, upgrade, locked);
    appstore_left.extend(appstore_unfound);
    for a in from_appstore {
        locked_now.insert(a.entry.attr.clone(), a.lock);
        wanted.push(a.entry);
    }
    if let Some((p, why)) = formulae_left.iter().chain(&appstore_left).find(|(p, _)| tell::installing().contains(p)) {
        anyhow::bail!("{p} wasn't installed: {why}");
    }
    for (p, why) in formulae_left.iter().chain(&appstore_left) {
        eprintln!("{}: leaving out {p}: {why}", file.display());
    }
    // One no longer listed comes off as the profile switches (bundle_app::follow).
    if !bundles.is_empty() && !profile::is_root() {
        let (from_bundles, bundles_left) = bundle_app::install_listed(&foreign::Places::here(), &bundles);
        wanted.extend(from_bundles);
        for (p, why) in &bundles_left {
            eprintln!("{}: leaving out {p}: {why}", file.display());
        }
    }
    let runtime_lock = (!upgrade).then(|| old_lock.runtime.clone());
    let before = profiles.current_generation();
    let extras = profile::Extras { services: units, etc: etc_files };
    let after = profiles.commit_with(index.as_ref(), wanted, Some(config.caches), Some(home), Some(extras), runtime_lock)?;
    report(profiles, before, after)?;
    crate::after_apply::check(profiles, before, after)?;
    // The downloads you installed, as nami.lock has them: back from the keep (checked above).
    let opened_left = if mine && locked { crate::keep::reinstall_opened(store.root(), &old_lock.opened) } else { Vec::new() };
    for (p, why) in &opened_left {
        eprintln!("{}: leaving out {p}: {why}", file.display());
    }

    let now = lock::load(&lock_path)?;
    let opened_now = if mine { crate::keep::opened_now(&now.opened, &foreign::records(&foreign::Places::here())) } else { old_lock.opened.clone() };
    let mut new_lock = lock::Lock {
        moving: Vec::new(),
        version: 1,
        catalog: if upgrade || old_lock.catalog.is_none() { lock::catalog(&store.var_dir()) } else { old_lock.catalog.clone() },
        packages: locked_now,
        runtime: profiles.current()?.map(|m| m.runtime).unwrap_or_default(),
        layers: now.layers,
        sources: now.sources,
        latest: now.latest,
        followed: followed_now,
        flathub: flathub_now,
        downloads: downloads_now,
        opened: opened_now,
        releases: releases_now,
        conda: conda_now,
        elsewhere: old_lock.elsewhere.clone(),
        first: old_lock.first.clone(),
        by_import: old_lock.by_import,
    };
    new_lock.keep_others(&old_lock, &others);
    if locked && crate::deploy::active() {
        // (The repo's lock may still have a package its file no longer lists.)
        anyhow::ensure!(new_lock.packages.iter().all(|(n, l)| old_lock.packages.get(n) == Some(l)), "nami.lock would change on this server");
    } else if locked {
        anyhow::ensure!(new_lock.packages == old_lock.packages, "nami.lock would change; apply without --locked");
    } else if new_lock != old_lock {
        // (Not a change by itself.)
        new_lock.by_import = !settled.waits();
        lock::save(&lock_path, &new_lock)?;
        let shown = if lock_path.parent() == file.parent() { lock::path_for(file).file_name().map_or_else(|| lock_path.display().to_string(), |n| n.to_string_lossy().into_owned()) } else { lock_path.display().to_string() };
        println!("{}", style::out().dim(&format!("Versions saved in {shown}")));
    }
    // Remember the config for install/remove and rollback; secrets are only names in it.
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    profiles.record_config(profile::ConfigSnapshot {
        file: abs.display().to_string(),
        text: text.clone(),
        lock: std::fs::read_to_string(&lock_path).ok(),
        read,
    })?;
    // Steps from before a person's file was kept theirs alone move there now; the computer's
    // move as it updates or starts.
    if !profiles.is_system()
        && let Err(e) = profiles.seal_snapshots() {
            eprintln!("your earlier changes still have your file in them: {e:#}");
        }
    if let Some(keep) = config.history {
        let removed = profiles.prune(profile::Prune { keep: Some(keep.max(1)), ..Default::default() })?;
        if !removed.is_empty() {
            let list: Vec<String> = removed.iter().map(u64::to_string).collect();
            println!("{}", style::out().dim(&format!("Keeping the last {keep} changes (history: {keep}): {} went", tell::and_list(&list))));
        }
    }
    // (A set has no program of its name: nothing of it is missing.)
    let missing: Vec<&str> = left_out.iter().map(|(p, _)| p.as_str()).filter(|p| !config::is_package_file(p)).collect();
    if !missing.is_empty() {
        let names = missing;
        eprintln!("everything else is set up; left out (not in the catalog): {}. Fix their names in {}", names.join(", "), file.display());
    }
    if !unavailable.is_empty() {
        eprintln!("everything else is set up; left out (can't be downloaded or built right now): {}. A later catalog may have them: `nami update --refresh`, then `nami apply` again", unavailable.join(", "));
    }
    if !flathub_left.is_empty() {
        let names: Vec<&str> = flathub_left.iter().map(|(p, _)| p.as_str()).collect();
        eprintln!("everything else is set up; left out (Flathub's, not installed): {}. `nami apply` again tries again", names.join(", "));
    }
    if !casks_left.is_empty() {
        let names: Vec<&str> = casks_left.iter().map(|(p, _)| p.as_str()).collect();
        eprintln!("everything else is set up; left out (Homebrew's casks, not installed): {}. `nami apply` again tries again", names.join(", "));
    }
    if !formulae_left.is_empty() {
        let names: Vec<&str> = formulae_left.iter().map(|(p, _)| p.as_str()).collect();
        eprintln!("everything else is set up; left out (Homebrew's formulae, not installed): {}. `nami apply` again tries again", names.join(", "));
    }
    if !appstore_left.is_empty() {
        let names: Vec<&str> = appstore_left.iter().map(|(p, _)| p.as_str()).collect();
        eprintln!("everything else is set up; left out (the App Store's, not installed): {}. Each says what to do above; then `nami apply` again", names.join(", "));
    }
    if !services_skipped.is_empty() {
        eprintln!("everything else is set up; the services ({}) need systemd, which isn't running here", services_skipped.join(", "));
    }
    finish(file, profiles);
    Ok(None)
}

/// What a plan is made from besides the packages and services.
struct PlanContext<'a> {
    file: &'a std::path::Path,
    text: &'a str,
    base: &'a std::path::Path,
    sources: &'a [crate::flat::Source],
    warnings: Vec<serde_json::Value>,
}

/// The services' steps and /etc's files a change takes, as `--dry-run` says them.
fn service_and_file_lines(store: &Store, profiles: &Profiles, units: Option<&services::ServicesState>, etc_files: Option<&etc::EtcState>) -> (Vec<String>, Vec<String>) {
    let mut lines = Vec::new();
    if let Some(target) = profiles.services_target() {
        let etc_changed = if profiles.is_system() { etc::changes(store.root(), &store.var_dir(), etc_files) } else { Vec::new() };
        let (dir, live) = (target.logical.clone(), target.live);
        let activation = services::Activation::new(target, std::path::Path::new(""), units, &etc_changed);
        lines.extend(activation.overrides());
        let plan = &activation.plan;
        lines.extend(plan.describe().into_iter().map(|l| match l.split_once(' ') {
            Some((verb @ ("write" | "delete"), f)) => format!("{verb} {dir}/{f}"),
            _ => l,
        }));
        if !plan.is_empty() && !live {
            lines.push(format!("(services won't start or stop here: no running {})", if index::MAC { "launchd" } else { "systemd" }));
        }
    }
    let files = if profiles.is_system() { etc::describe(store.root(), &store.var_dir(), etc_files) } else { Vec::new() };
    (lines, files)
}

/// The plan: what's added, removed and changed, with where each comes from, what it sets up,
/// what's downloaded and built, and the hash of it all. It's kept, to say later what changed.
fn plan_of(store: &Store, profiles: &Profiles, cx: &PlanContext, wanted: &[Entry], units: Option<&services::ServicesState>, etc_files: Option<&etc::EtcState>, defaults: Vec<String>) -> Result<crate::plan::Plan> {
    use crate::plan::{Change, Downloads, Inputs, Package, Plan, Planned};
    let system = profiles.is_system();
    let have = profiles.current_packages()?;
    // The file whose packages: lists it: the last one read that has it.
    let lister = |entry: &str| -> Option<String> {
        cx.sources.iter().rev().find(|s| s.listed.written.iter().any(|(n, _)| n == entry) || s.own.get("packages").and_then(serde_yaml::Value::as_sequence).is_some_and(|l| l.iter().any(|p| p.as_str() == Some(entry) || p.as_mapping().is_some_and(|m| m.values().any(|g| g.as_sequence().is_some_and(|g| g.iter().any(|x| x.as_str() == Some(entry)))))))).map(|s| crate::deploy::seen_as(std::path::Path::new(&s.name)).display().to_string())
    };
    let package = |e: &Entry| Package { entry: e.attr.clone(), name: e.name.clone(), version: tell::name_version(&e.name).1, source: crate::plan::source_of(&e.attr), file: lister(&e.attr), paths: e.paths.clone() };
    // (A deployed file by its place once it's the computer's: the plan is the same wherever it was unpacked.)
    let place = |f: &str| crate::deploy::seen_as(std::path::Path::new(f)).display().to_string();
    let mut plan = Plan { settings: defaults, file: place(&cx.file.display().to_string()), scope: if system { "system" } else { "user" }.into(), ..Default::default() };
    for e in &have {
        match wanted.iter().find(|w| w.attr == e.attr) {
            None => plan.packages.remove.push(Package { file: None, ..package(e) }),
            Some(w) if w.paths != e.paths => plan.packages.change.push(Change {
                entry: w.attr.clone(),
                name: w.name.clone(),
                from: tell::name_version(&e.name).1,
                to: tell::name_version(&w.name).1,
                source: crate::plan::source_of(&w.attr),
                file: lister(&w.attr),
                paths: w.paths.clone(),
            }),
            _ => {}
        }
    }
    plan.packages.add = wanted.iter().filter(|w| !have.iter().any(|e| e.attr == w.attr)).map(package).collect();
    (plan.services, plan.files) = service_and_file_lines(store, profiles, units, etc_files);
    // What each file and each new package sets up, once each.
    let mut effects: Vec<Planned> = Vec::new();
    let mut add = |file: String, package: Option<String>, list: Vec<crate::effects::Effect>| {
        for effect in list {
            if !effects.iter().any(|p| p.effect == effect) {
                effects.push(Planned { file: file.clone(), package: package.clone(), text: crate::effects::line(&effect), effect });
            }
        }
    };
    let top = place(&cx.file.display().to_string());
    for s in cx.sources {
        add(place(&s.name), None, crate::plan::file_effects(&s.own, system));
    }
    let systemd = !matches!(services::backend(store.root()), services::Backend::Unsupported(_));
    for p in plan.packages.add.iter().map(|p| (&p.entry, &p.file)).chain(plan.packages.change.iter().map(|c| (&c.entry, &c.file))) {
        let list = crate::effects::here(crate::plan::package_effects(p.0, cx.base, system), crate::nami_os::here(), systemd);
        add(p.1.clone().unwrap_or_else(|| top.clone()), Some(p.0.clone()), list);
    }
    plan.effects = effects;
    // What's downloaded and built for what's new; how, so not in the hash.
    let new: Vec<String> = plan.packages.add.iter().flat_map(|p| p.paths.clone()).chain(plan.packages.change.iter().flat_map(|c| c.paths.clone())).filter(|p| p.starts_with('/')).collect();
    if let Ok((count, bytes, built)) = store.to_fetch(&new) {
        plan.downloads = Some(Downloads { count, bytes });
        plan.builds = built;
    }
    plan.warnings = cx.warnings.clone();
    let lock_text = std::fs::read(lock::path_for(cx.file)).unwrap_or_default();
    let catalog = if crate::deploy::active() { lock::load(&lock::path_for(cx.file))?.catalog } else { lock::catalog(&store.var_dir()) };
    let catalog = catalog.map(|c| c.release.clone().or(c.source.clone().map(|s| format!("{s} {}", c.sha256))).unwrap_or(c.sha256)).unwrap_or_default();
    let mut files: std::collections::BTreeMap<String, String> = cx.sources.iter().map(|s| (place(&s.name), crate::plan::own_digest(&s.own))).collect();
    files.insert(top, crate::catalog::sha256_hex(cx.text.as_bytes()));
    plan.inputs = Inputs {
        files,
        lock: if lock_text.is_empty() { String::new() } else { crate::catalog::sha256_hex(&lock_text) },
        catalog,
        installed: have.iter().map(|e| (e.attr.clone(), e.paths.clone())).collect(),
    };
    let plan = plan.seal();
    crate::plan::keep(&crate::plan::dir(&store.cache_dir()), &plan);
    Ok(plan)
}

/// `nami apply --plan`: the plan, as data with --json, else as a summary with its hash.
fn print_plan(plan: &crate::plan::Plan) -> Result<()> {
    if errors::json() {
        println!("{}", serde_json::to_string(plan)?);
        return Ok(());
    }
    let paint = style::out();
    let name = std::path::Path::new(&plan.file).file_name().map_or_else(|| plan.file.clone(), |n| n.to_string_lossy().into_owned());
    if !plan.changes {
        println!("{}", paint.line(&format!("✓ Nothing to change · {name} is in effect")));
    }
    for l in crate::plan::human(plan) {
        println!("{}", paint.line(&l));
    }
    let again = if plan.scope == "system" { "nami apply --system" } else { "nami apply" };
    println!("{}", paint.line(&format!("Plan {} · nothing was changed yet · {again} --plan-hash {}", &plan.hash[..12], plan.hash)));
    Ok(())
}

fn dry_run_report(store: &Store, profiles: &Profiles, file: &std::path::Path, wanted: &[Entry], units: Option<&services::ServicesState>, etc_files: Option<&etc::EtcState>, defaults: Vec<String>) -> Result<()> {
    let have = profiles.current_packages()?;
    let mut lines = Vec::new();
    for e in &have {
        match wanted.iter().find(|w| w.attr == e.attr) {
            None => lines.push(format!("- {}", e.name)),
            Some(w) if w.paths != e.paths => lines.push(format!("~ {}: {} -> {}", e.attr, e.name, w.name)),
            _ => {}
        }
    }
    lines.extend(wanted.iter().filter(|w| !have.iter().any(|e| e.attr == w.attr)).map(|w| format!("+ {}", w.name)));
    let apps = lines.len();
    let (service_lines, files) = service_and_file_lines(store, profiles, units, etc_files);
    lines.extend(service_lines);
    let n = lines.len() + files.len() + defaults.len();
    if errors::json() {
        let (mut add, mut remove, mut change, mut services) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for l in &lines {
            if let Some(n) = l.strip_prefix("+ ") {
                add.push(serde_json::json!(n));
            } else if let Some(n) = l.strip_prefix("- ") {
                remove.push(serde_json::json!(n));
            } else if let Some((attr, rest)) = l.strip_prefix("~ ").and_then(|r| r.split_once(": ")) {
                let (from, to) = rest.split_once(" -> ").unwrap_or((rest, ""));
                change.push(serde_json::json!({ "attr": attr, "from": from, "to": to }));
            } else {
                services.push(serde_json::json!(l));
            }
        }
        let mut report = serde_json::json!({ "dry_run": true, "changes": n != 0, "packages": { "add": add, "remove": remove, "change": change }, "services": services, "files": files });
        if !defaults.is_empty() {
            report["settings"] = serde_json::json!(defaults);
        }
        println!("{report}");
        return Ok(());
    }
    let paint = style::out();
    let name = file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
    if n == 0 {
        println!("{}", paint.line(&format!("✓ Nothing to change · {name} is in effect")));
        return Ok(());
    }
    let app_lines: Vec<String> = lines[..apps].iter().map(|l| match (l.strip_prefix("+ "), l.strip_prefix("- "), l.strip_prefix("~ ").and_then(|r| r.split_once(": "))) {
        (Some(n), _, _) => format!("+ {}", tell::shown(n)),
        (_, Some(n), _) => format!("− {}", tell::shown(n)),
        (_, _, Some((attr, rest))) => {
            let (a, b) = rest.split_once(" -> ").unwrap_or((rest, ""));
            let ((_, a), (_, b)) = (tell::name_version(a), tell::name_version(b));
            if a.is_empty() || b.is_empty() || a == b { format!("~ {attr}") } else { format!("~ {attr} {a} → {b}") }
        }
        _ => l.clone(),
    }).collect();
    let (services, notes): (Vec<String>, Vec<String>) = lines[apps..].iter().cloned().partition(|l| !l.starts_with('('));
    for l in tell::grouped(&[("Apps", app_lines), ("Services", services), ("Files", files), ("Settings", defaults)]) {
        println!("{}", paint.line(&l));
    }
    for n in notes {
        println!("{}", paint.dim(&n));
    }
    let again = if profiles.is_system() { "sudo nami apply" } else { "nami apply" };
    println!("{}", paint.line(&format!("Dry run · {} · nothing was changed yet · {again}", tell::count(n, "change", "changes"))));
    Ok(())
}

/// Change the nami file, keeping its comments, and apply it, so the file stays the one
/// source of truth. If the apply fails, the file is put back.
pub(crate) fn edit_and_apply(store: &Store, profiles: &Profiles, file: &std::path::Path, ops: &[config_edit::Op], upgrade: bool) -> Result<()> {
    // Before the edit: put back, it's the corrected file.
    for d in settle(store, profiles, file, false, false).said.iter().filter(|d| d.severity == config::Severity::Note) {
        eprintln!("{}", d.shown(&file.display().to_string(), style::err()));
    }
    let repo = repo_system_file().filter(|_| is_system_config(file));
    let mut files = vec![file.to_path_buf()];
    files.extend(repo.clone());
    let mut changed = Vec::new();
    for f in &files {
        let original = std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
        let text = crate::convert::edited(f, &original, ops).with_context(|| format!("editing {}", f.display()))?;
        if text != original {
            // tray's computer.tray outside a repo becomes system.nami as it changes.
            let f = &oldnames::for_writing(f);
            std::fs::write(f, &text)?;
            // An install's or removal's last line already names the file.
            if !tell::has_intent() {
                println!("{}", style::out().line(&format!("updated {}", f.display())));
            }
            changed.push((f.clone(), original));
        }
    }
    EDITING.with(|e| e.set(true));
    let applied = apply_config(store, profiles, file, false, upgrade);
    EDITING.with(|e| e.set(false));
    if let Err(e) = applied {
        for (f, original) in &changed {
            std::fs::write(f, original)?;
            log::settle();
            eprintln!("{}", style::err().dim(&format!("{} is unchanged", f.display())));
        }
        return Err(e);
    }
    // Both match now, so this is when they were last the same.
    if let Some(r) = &repo {
        let (ours, theirs) = (std::fs::read_to_string(file).ok(), std::fs::read_to_string(r).ok());
        if ours.is_some() && ours == theirs {
            repo_note_set_seen(ours.as_deref().unwrap_or_default())?;
        }
    }
    if let Some(r) = repo.filter(|r| changed.iter().any(|(f, _)| f == r)) {
        let dir = r.parent().and_then(|d| d.parent()).unwrap_or(&r);
        println!("{}", style::out().line(&format!("note: {} is your config repo's: commit and push it there (git -C {} commit -am ...)", r.display(), dir.display())));
    }
    Ok(())
}

/// Print what a change did. The apps a command named are said by its last line, `tell::finish`.
pub(crate) fn report(profiles: &Profiles, before: Option<u64>, after: Option<u64>) -> Result<()> {
    log::settle();
    let Some(g) = after else { return Ok(()) };
    let d = match before {
        Some(b) => profiles.diff(b, g)?,
        None => {
            let m = profiles.manifest(g)?;
            profile::Diff { added: m.packages.iter().map(|e| e.name.clone()).collect(), runtime_added: m.runtime.iter().map(|e| e.name.clone()).collect(), ..Default::default() }
        }
    };
    let named = tell::named();
    let skip: Vec<String> = d.added.iter().chain(&d.removed).chain(d.changed.iter().map(|(_, _, new)| new)).filter(|n| named.iter().any(|a| tell::same(n, a))).cloned().collect();
    d.print_but(&skip);
    let m = profiles.manifest(g)?;
    let opens = m.packages.iter().filter(|e| d.added.contains(&e.name) && skip.contains(&e.name)).map(|e| (e.attr.clone(), tell::opens(&e.attr, &e.paths, |p| profiles.store().phys(p)))).collect();
    tell::set_outcome(tell::Outcome {
        generation: Some(g),
        added: d.added.clone(),
        removed: d.removed.clone(),
        changed: d.changed.len(),
        updated: d.changed.iter().map(|(_, old, new)| (old.clone(), new.clone())).collect(),
        size_added: d.size_added,
        size_removed: d.size_removed,
        opens,
    });
    Ok(())
}

/// A nami file as a Mac takes it. Linux's own parts are left out and said, so one
/// user.nami does for both.
fn mac_only(mut config: Config, file: &std::path::Path, system: bool) -> Config {
    let mut out: Vec<String> = Vec::new();
    // services: are launchd's jobs on a Mac, and files: go in its /etc (crate::launchd).
    // A person's settings are macOS preferences, but for the GSettings ones.
    let (gsettings, preferences): (crate::settings::Settings, crate::settings::Settings) = config.settings.take().unwrap_or_default().into_iter().partition(|(d, _)| system || crate::mac_defaults::is_gsettings(d));
    if system && gsettings.keys().any(|d| !crate::mac_defaults::is_gsettings(d)) {
        eprintln!("{}: leaving out settings: on a Mac they're each person's own, in their user.nami", file.display());
    } else if !gsettings.is_empty() {
        out.push("settings (desktop settings)".into());
    }
    if !preferences.is_empty() {
        config.home.get_or_insert_default().defaults = preferences;
    }
    if config.os.take().is_some() {
        out.push("namios".into());
    }
    let (linux, packages): (Vec<String>, Vec<String>) = config.packages.into_iter().partition(|p| flathub::is_flathub(p) || bundle_app::is_entry(p));
    config.packages = packages;
    out.extend(linux);
    if !out.is_empty() {
        eprintln!("{}: leaving out {}: Linux's, not on a Mac", file.display(), tell::and_list(&out));
    }
    config
}

/// Take the file's casks out of its packages, to be installed as casks; on Linux those that are a
/// Mac's apps are left out with a line.
fn casks_of(mut config: Config, index: Option<&Index>, file: &std::path::Path, left_out: &[(String, String)], system: bool) -> (Config, Vec<casks::Wanted>) {
    if !index::MAC {
        // Those with a version for Linux are installed; a Mac's alone are left out, in one line.
        let (theirs, packages): (Vec<String>, Vec<String>) = config.packages.into_iter().partition(|p| casks::is_cask(p));
        config.packages = packages;
        let theirs: Vec<String> = theirs.into_iter().filter(|p| !left_out.iter().any(|(l, _)| l == p)).collect();
        let (macs, casks): (Vec<String>, Vec<String>) = theirs.into_iter().partition(|p| casks::token(p).and_then(casks::find).is_some_and(|s| s.mac_only));
        if !macs.is_empty() {
            eprintln!("{}: leaving out {}: Mac apps from Homebrew's casks, not on Linux", file.display(), tell::and_list(&macs));
        }
        if system && crate::nami_os::here() && !casks.is_empty() {
            eprintln!("{}: leaving out {}: on namiOS, Homebrew's casks are each person's: list them in your user.nami", file.display(), tell::and_list(&casks));
            return (config, Vec::new());
        }
        return (config, casks::want(&casks, None, |_| false));
    }
    let wanted: Vec<casks::Wanted> = casks::want(&config.packages, index, |t| casks::known(t) == Some(true)).into_iter().filter(|w| !left_out.iter().any(|(l, _)| *l == w.listed)).collect();
    config.packages.retain(|p| !wanted.iter().any(|w| w.listed == *p) && !(casks::is_cask(p) && left_out.iter().any(|(l, _)| l == p)));
    (config, wanted)
}

/// Take the file's App Store apps and Homebrew formulae out of its packages: formulae are poured
/// here (but not into the system namiOS builds), App Store apps are a Mac's. Those left out are
/// said. App Store apps are a person's (their Apple Account's).
fn mac_sources_of(mut config: Config, file: &std::path::Path, left_out: &[(String, String)], system: bool) -> (Config, Vec<String>, Vec<formulae::Wanted>) {
    let ours = |p: &String| appstore::is_appstore(p) || formulae::is_formula(p);
    if !index::MAC {
        let (theirs, packages): (Vec<String>, Vec<String>) = config.packages.into_iter().partition(ours);
        config.packages = packages;
        let (stores, formulae): (Vec<String>, Vec<String>) = theirs.into_iter().filter(|p| !left_out.iter().any(|(l, _)| l == p)).partition(|p| appstore::is_appstore(p));
        if !stores.is_empty() {
            eprintln!("{}: leaving out {}: the App Store's apps are for Macs", file.display(), tell::and_list(&stores));
        }
        if system && crate::nami_os::here() && !formulae.is_empty() {
            eprintln!("{}: leaving out {}: on namiOS, Homebrew's formulae are each person's: list them in your user.nami", file.display(), tell::and_list(&formulae));
            return (config, Vec::new(), Vec::new());
        }
        return (config, Vec::new(), formulae::want(&formulae));
    }
    let (macs, packages): (Vec<String>, Vec<String>) = config.packages.into_iter().partition(ours);
    config.packages = packages;
    let macs: Vec<String> = macs.into_iter().filter(|p| !left_out.iter().any(|(l, _)| l == p)).collect();
    let (stores, formulae): (Vec<String>, Vec<String>) = macs.into_iter().partition(|p| appstore::is_appstore(p));
    if system && !stores.is_empty() {
        eprintln!("{}: leaving out {}: App Store apps are each person's (their Apple Account's): list them in your user.nami", file.display(), tell::and_list(&stores));
        return (config, Vec::new(), formulae::want(&formulae));
    }
    (config, stores, formulae::want(&formulae))
}

/// A nami file as a change's last line names it: `your user.nami`, `system.nami`.

pub(crate) fn said_file(file: &std::path::Path, profiles: &Profiles) -> String {
    let name = file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
    if profiles.is_system() { name } else { format!("your {name}") }
}

/// The same file, by its path or where it leads (a ~/.config/nami that's a link to a dotfiles repo).
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

pub(crate) fn finish(file: &std::path::Path, profiles: &Profiles) {
    log::settle();
    let paint = style::out();
    for l in tell::finish(&applied_file(file, profiles), profiles.is_system()) {
        println!("{}", paint.line(&l));
    }
}

/// A nami file as an apply names it: `system.nami`, `your user.nami` (the person's own,
/// as nami install says it), or where it is (`~/Projects/website/project.nami`).
pub(crate) fn applied_file(file: &std::path::Path, profiles: &Profiles) -> String {
    if !profiles.is_system() && same_file(file, &crate::cmd::files::personal_config()) {
        return said_file(file, profiles);
    }
    if profiles.is_system() {
        // By the name it has (system.nami until it's renamed).
        return file.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| oldnames::is_named(n, crate::config::SYSTEM_FILE)).unwrap_or_else(|| crate::config::SYSTEM_FILE.to_string());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    match file.strip_prefix(&home) {
        Ok(rel) if !home.as_os_str().is_empty() => format!("~/{}", rel.display()),
        _ => file.display().to_string(),
    }
}

pub(crate) fn check(root: &std::path::Path, file: Option<PathBuf>, base: Option<PathBuf>, computer: Option<crate::lang::Facts>, json: bool) -> Result<()> {
    let nearest = file.is_none().then(|| std::env::current_dir().ok().and_then(|d| check_default(&d))).flatten();
    if let (Some(f), false) = (&nearest, json) {
        eprintln!("{}", style::err().dim(&format!("checking {}, the nearest project's file", f.display())));
    }
    let file = file.or(nearest).unwrap_or_else(default_config);
    let store = Store::open_direct_readonly(&root).ok();
    let index = match &computer {
        // Another's: with the catalog of its kind.
        Some(f) => {
            f.clone().everywhere();
            let found = store.as_ref().ok_or_else(|| anyhow::anyhow!("no package catalog here yet")).and_then(|s| crate::cmd::plan_for::catalog(s, f));
            found.map_err(|e| eprintln!("{}", style::err().line(&format!("warning: no catalog for {f} ({e:#}): the names of nixpkgs' packages aren't checked")))).ok()
        }
        None => store.as_ref().and_then(|s| Index::load(s).ok()),
    };
    // A config repo: each computer's files; a computer's folder: its
    // system.nami and each person's <login>/user.nami.
    let both = |d: &std::path::Path| -> Vec<PathBuf> { std::iter::once(oldnames::find_in(d, config::SYSTEM_FILE)).chain(config::people(d).iter().map(|p| config::person_file(d, p))).collect() };
    let files: Vec<PathBuf> = if let Some(p) = file.is_dir().then(|| project::file_in(&file)).flatten() {
        vec![p]
    } else if file.is_dir() && both(&file).iter().any(|f| f.is_file()) {
        both(&file).into_iter().filter(|f| f.is_file()).collect()
    } else if file.is_dir() {
        // Two names: a computer's folder, or shared/, holds system.nami and user.nami.
        let namis = |d: &std::path::Path| -> Vec<String> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| oldnames::ends_with_extension(n)).collect() };
        // Your user.nami at the top of ~/.config/nami, nami's checkout of your repo: yours, not the repo's.
        let yours = std::fs::canonicalize(&file).ok() == personal_config().parent().and_then(|d| std::fs::canonicalize(d).ok());
        let loose: Vec<String> = namis(&file).into_iter().filter(|n| !(yours && oldnames::is_named(n, config::USER_FILE))).collect();
        anyhow::ensure!(loose.is_empty(), "{}: {} at its top: what the computers share goes in {}/ as {} or {} (each lists ../{}/{})", file.display(), loose.join(", "), config::SHARED_DIR, config::SYSTEM_FILE, config::USER_FILE, config::SHARED_DIR, config::USER_FILE);
        let shared = file.join(config::SHARED_DIR);
        // A set of any other name (shared/web.nami) says that it's one.
        let odd: Vec<String> = namis(&shared).into_iter().filter(|n| !oldnames::is_named(n, config::SYSTEM_FILE) && !oldnames::is_named(n, config::USER_FILE)).filter(|n| std::fs::read_to_string(shared.join(n)).is_ok_and(|t| crate::lang::is(&t) && crate::lang::kind(&t) != Some("setup"))).collect();
        anyhow::ensure!(odd.is_empty(), "{}: {}: what's shared is {} (the computers'), {} (yours), and sets (`setup web {{`)", shared.display(), odd.join(", "), config::SYSTEM_FILE, config::USER_FILE);
        let f: Vec<PathBuf> = config::computers(&file).iter().flat_map(|c| both(&file.join(c))).filter(|f| f.is_file()).collect();
        anyhow::ensure!(!f.is_empty(), "{}: no computers there (a folder per computer, named after it: <hostname>/system.nami and each person's <hostname>/<login>/user.nami)", file.display());
        f
    } else {
        vec![file]
    };
    let mut all = serde_json::Map::new();
    let mut failed = false;
    for file in &files {
        // What applying it would correct, where it's the file in use here.
        let settled = match file {
            f if project::is_project(f) => folder_rule::settle_project(f, folder_rule::Write::Later),
            f => match &store {
                Some(s) if is_system_config(f) => settle(s, &Profiles::system(s), f, false, true),
                Some(s) if *f == personal_config() => Profiles::personal(s).map(|p| settle(s, &p, f, false, true)).unwrap_or_default(),
                _ => Default::default(),
            },
        };
        let (mut diags, text) = check_file(file, base.clone(), index.as_ref())?;
        diags.extend(settled.said);
        failed |= diags.iter().any(|d| d.severity == config::Severity::Error);
        if json {
            // Each with its reason, JSON Pointer and fix, as an error says them.
            let shown = file.display().to_string();
            all.insert(shown.clone(), diags.iter().map(|d| crate::fixes::diagnostic(d, &shown, &text)).collect());
            continue;
        }
        let paint = style::out();
        for d in &diags {
            println!("{}", d.shown(&file.display().to_string(), paint));
        }
        if diags.iter().all(|d| d.severity == config::Severity::Note) {
            println!("{}", paint.line(&format!("✓ No problems in {}{}", file.display(), computer.as_ref().map(|f| format!(" on {f}")).unwrap_or_default())));
            // (With another package for a role, one line can change several: who does what now.)
            for l in crate::tell::grouped(&[(crate::plan::DESKTOP, picked_roles(file, &text))]) {
                println!("{}", paint.line(&l));
            }
        }
    }
    if json {
        let out = if files.len() == 1 { all.into_iter().next().map(|(_, v)| v).unwrap_or_default() } else { serde_json::Value::Object(all) };
        println!("{out}");
    }
    if failed {
        std::process::exit(errors::Code::InvalidFile.exit_code());
    }
    Ok(())
}

pub(crate) fn show(root: &std::path::Path, file: Option<String>, json: bool) -> Result<()> {
    let file = match file {
        Some(f) => crate::machine::locate_computer(&root, &f)?,
        None => system_config(),
    };
    let flat = config::flat(&file)?;
    if json {
        let v: serde_json::Value = serde_yaml::from_str(&flat).map_err(|e| errors::coded(errors::Code::InvalidFile, format!("{}: {e}", file.display())))?;
        println!("{v}");
    } else {
        print!("{}", config::flat_shown(&flat, &file.display().to_string()));
    }
    Ok(())
}

pub(crate) fn options(json: bool, schema: Option<String>) -> Result<()> {
    if let Some(kind) = schema {
        let s = schema::schema(&kind).ok_or_else(|| anyhow::anyhow!("--schema {kind}: one of {}", schema::KINDS.join(", ")))?;
        println!("{}", serde_json::to_string_pretty(&s)?);
    } else if json {
        println!("{}", serde_json::to_string(config::OPTIONS)?);
    } else {
        for o in config::OPTIONS {
            println!("{}  ({})\n  {}\n\n{}\n", o.key, o.kind, o.summary, o.example.lines().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n"));
        }
    }
    Ok(())
}

pub(crate) fn export(profiles: &Profiles) -> Result<()> {
    match profiles.current()? {
        Some(m) => print!("{}", config::export(&m, profiles.is_system())),
        None => print!("{}", crate::convert::started(std::path::Path::new(if profiles.is_system() { config::SYSTEM_FILE } else { config::USER_FILE }), "")),
    }
    Ok(())
}

/// What `nami apply` does: apply, show what would change, or plan, or apply a plan by its hash.
pub(crate) enum Mode {
    Apply,
    DryRun,
    Plan,
    /// `--plan-hash`, and whether `--tried` asks for a passing try.
    PlanHash(String, bool),
    /// `--try`, of the plan with this hash if one is given.
    Try(Option<String>),
}

pub(crate) fn apply(store: &Store, profiles: &Profiles, file: Option<PathBuf>, locked: bool, upgrade: bool, mode: Mode, password_stdin: bool) -> Result<()> {
    if password_stdin {
        config::computer::password_from_stdin()?;
    }
    let file = match file {
        Some(f) => f,
        // A plan changes nothing, not even a config repo's copy.
        None if matches!(mode, Mode::Plan | Mode::Try(_)) && profiles.is_system() && system_config().exists() => system_config(),
        // A config repo's system.nami: whichever copy changed since the last apply. A hand edit
        // here goes into the repo's copy too.
        None if profiles.is_system() && profile::is_root() => match repo_system_file() {
            Some(r) => {
                let (theirs, ours) = (std::fs::read_to_string(&r).ok(), std::fs::read_to_string(system_config()).ok());
                let last = repo_note_seen();
                let seen = |t: &Option<String>| last.as_deref() == Some(sha256_hex(t.as_deref().unwrap_or_default().as_bytes()).as_str());
                let (ours_changed, theirs_changed) = (last.is_some() && !seen(&ours), !seen(&theirs));
                if theirs == ours {
                    repo_note_set_seen(ours.as_deref().unwrap_or_default())?;
                    ensure_system_config(&profiles)?
                } else if ours_changed && !theirs_changed {
                    std::fs::write(&r, ours.as_deref().unwrap_or_default()).with_context(|| format!("writing {}", r.display()))?;
                    repo_note_set_seen(ours.as_deref().unwrap_or_default())?;
                    eprintln!("{}", style::err().line(&format!("note: {} changed here, and your config repo's copy with it ({}): commit and push it there", system_config().display(), r.display())));
                    ensure_system_config(&profiles)?
                } else if ours_changed {
                    anyhow::bail!("{} and {} (your config repo's) both changed since the last apply: make them the same, then apply", system_config().display(), r.display());
                } else {
                    eprintln!("system.nami: {} (your config repo's)", r.display());
                    crate::cmd::setup::agent_may_use(store, profiles, &r)?;
                    system_use(r.parent().unwrap())?
                }
            }
            None => ensure_system_config(&profiles)?,
        },
        // Without sudo, your own; the system's is `sudo nami apply`, or --system through the daemon.
        None => personal_config(),
    };
    let mine;
    let target = if is_system_config(&file) || profile::is_root() {
        &profiles
    } else {
        mine = Profiles::personal(&store)?;
        &mine
    };
    match mode {
        Mode::Apply => apply_config_with(store, target, &file, locked, upgrade, false),
        Mode::DryRun => apply_config_with(store, target, &file, locked, upgrade, true),
        Mode::Plan => print_plan(&plan_config(store, target, &file, locked, upgrade)?),
        Mode::PlanHash(h, tried) => apply_planned(store, target, &file, locked, upgrade, &h, tried),
        Mode::Try(h) => print_tried(&try_planned(store, target, &file, locked, upgrade, h.as_deref())?),
    }
}

/// Each role of the desktop and its package, when `file` (`text`) picks another for one.
fn picked_roles(file: &std::path::Path, text: &str) -> Vec<String> {
    let picks = crate::yaml_text::from_str(text).is_ok_and(|v| ["compositor", "shell", "lock-screen", "notifications"].iter().any(|r| v.get(r).is_some_and(serde_yaml::Value::is_string)));
    let os = if picks { config::load_quietly(file).ok().and_then(|c| c.os) } else { None };
    os.map(|os| os.replaced()).unwrap_or_default()
}

/// The files the applied file leaves out while their program isn't installed, as it reads now.
fn waiting_files(profiles: &Profiles) -> Vec<serde_json::Value> {
    let file = match profiles.managed_config().ok().flatten() {
        Some(f) => f,
        None if profiles.is_system() => return Vec::new(),
        None => personal_config(),
    };
    if !file.is_file() || config::load_quietly(&file).is_err() {
        return Vec::new();
    }
    crate::dotfiles::waiting().into_iter().map(|(path, package)| serde_json::json!({ "path": path, "package": package })).collect()
}

pub(crate) fn status(store: &Store, profiles: &Profiles, json: bool) -> Result<()> {
    let index_file = crate::layout::catalog(&store.var_dir()).join("index.json");
    // A catalog that came with the system has the image's 1970 date: nothing to show.
    let catalog_time = std::fs::metadata(&index_file).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).filter(|d| d.as_secs() > 86400 * 365).map(|d| profile::format_time(d.as_secs()));
    let index = Index::load(&store).ok();
    let (packages, installable) = index.as_ref().map(|i| (i.len(), i.installable())).unzip();
    let installable = installable.flatten();
    let outside = crate::state::outside(store, index.as_ref());
    let personal = Profiles::personal(&store).ok();
    // A file linked from your repo that an app saved over: its changes go into the repo's file.
    if !profile::is_root()
        && let (Some(p), Some(home)) = (&personal, std::env::var_os("HOME"))
        && let Err(e) = crate::home::relink(std::path::Path::new(&home), &p.home_link_base(), None)
    {
        eprintln!("{}", style::err().dim(&format!("your linked settings files: {e:#}")));
    }
    let mut pending: Vec<serde_json::Value> = Vec::new();
    for p in [Some(profiles), personal.as_ref()].into_iter().flatten() {
        let Some(snap) = p.current().ok().flatten().and_then(|m| m.config) else { continue };
        let now = std::fs::read_to_string(&snap.file).ok();
        if now.as_deref() != Some(snap.text.as_str()) && !pending.iter().any(|v| v["path"] == snap.file.as_str()) {
            pending.push(serde_json::json!({ "path": snap.file, "applied": snap.text }));
        }
    }
    let v = serde_json::json!({
        "pending": pending,
        "from_stick": crate::nami_os::plugin().is_some_and(|os| os.started_from_stick()),
        "nami_os": crate::nami_os::here(),
        "user": std::env::var("USER").unwrap_or_default(),
        "system": profiles.is_system(),
        "generation": profiles.current_generation(),
        "installed": profiles.current_packages()?.len(),
        "catalog": { "packages": packages, "installable": installable, "updated": catalog_time },
        "daemon": store.daemon().is_some(),
        "admin": profile::is_admin() || profile::is_root(),
        "config": default_config(),
        "personal": personal_config(),
        "services": services_status(&profiles)?,
        "files": if profiles.is_system() { etc::status(store.root(), profiles.current()?.and_then(|m| m.etc).as_ref()) } else { Vec::new() }
            .into_iter().map(|(path, changed)| serde_json::json!({ "path": path, "changed": changed })).collect::<Vec<_>>(),
        "waiting": waiting_files(profiles),
        "outside": outside,
    });
    if json {
        println!("{v}");
    } else {
        let paint = style::out();
        let now = tell::now();
        let mut card: Vec<String> = Vec::new();
        let installed = v["installed"].as_u64().unwrap_or(0) as usize;
        match profiles.current_generation() {
            Some(g) => card.push(format!("✓ Change {g} is in use · {}", tell::count(installed, "app", "apps"))),
            None if profiles.is_system() => card.push("Nothing installed for the system yet · nami install --system <app>".into()),
            None => card.push("⚠ Nothing installed yet · nami install <app>".into()),
        }
        let catalog_secs = std::fs::metadata(&index_file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).filter(|s| *s > 86400 * 365);
        match (packages, catalog_secs) {
            (None, _) => card.push("✗ No catalog yet: nothing to install from · nami update --refresh".into()),
            (Some(n), Some(t)) if now.saturating_sub(t) > 30 * 86400 => card.push(format!("⚠ Catalog · {} · from {} · nami update --refresh", tell::catalog_size(n, installable), tell::ago(t, now))),
            (Some(n), Some(t)) => card.push(format!("✓ Catalog · {} · updated {}", tell::catalog_size(n, installable), tell::ago(t, now))),
            (Some(n), None) => card.push(format!("✓ Catalog · {} · as it came with the system", tell::catalog_size(n, installable))),
        }
        for f in &pending {
            let path = f["path"].as_str().unwrap_or("");
            let name = std::path::Path::new(path).file_name().map_or(path.to_string(), |n| n.to_string_lossy().into_owned());
            let apply = if crate::cmd::files::is_system_config(std::path::Path::new(path)) { "sudo nami apply" } else { "nami apply" };
            card.push(format!("⚠ {name} has changes not applied yet · {apply}"));
        }
        for s in v["services"].as_array().into_iter().flatten() {
            let unit = s["unit"].as_str().unwrap_or("");
            let state = s["state"].as_str().unwrap_or("");
            let journal = if s["user"].as_bool() == Some(true) { format!("journalctl --user -u {unit}") } else { format!("journalctl -u {unit}") };
            card.push(match state {
                _ if s["enable"].as_bool() == Some(false) => format!("✓ {unit} · {state} · not started by itself"),
                "active" => format!("✓ {unit} is running"),
                "failed" => format!("✗ {unit} failed · its log: {journal}"),
                "activating" | "reloading" => format!("⚠ {unit} is starting"),
                other => format!("⚠ {unit} isn't running ({other}) · its log: {journal}"),
            });
        }
        for f in v["files"].as_array().into_iter().flatten() {
            if f["changed"].as_bool() == Some(true) {
                card.push(format!("⚠ {} was changed by hand · nami apply puts it back", f["path"].as_str().unwrap_or("")));
            }
        }
        for w in v["waiting"].as_array().into_iter().flatten() {
            card.push(format!("○ {} isn't there while {} isn't installed", w["path"].as_str().unwrap_or(""), w["package"].as_str().unwrap_or("")));
        }
        let can = crate::outside::can_adopt(&outside);
        if !can.is_empty() {
            card.push(format!("○ {} from outside nami: {} · nami adopt", tell::count(can.len(), "program", "programs"), crate::outside::in_words(&can)));
        }
        let files = v["files"].as_array().map_or(0, |a| a.iter().filter(|f| f["changed"].as_bool() != Some(true)).count());
        if files > 0 {
            card.push(format!("✓ {} in /etc as system.nami says", tell::count(files, "file", "files")));
        }
        let me = v["user"].as_str().filter(|u| !u.is_empty()).unwrap_or("you").to_string();
        let who = |system: bool| if system { "System · for everyone on this computer".to_string() } else { format!("{me} · only you") };
        let say = |who: String, card: &[String]| {
            let (head, place) = who.split_once(" · ").unwrap_or((&who, ""));
            println!("{} {}", paint.bold(head), paint.dim(&format!("· {place}")));
            for l in card {
                println!("{}", paint.line(&format!("  {l}")));
            }
        };
        say(who(profiles.is_system()), &card);
        // Then the other profile's change; root has only the computer's.
        let other = if profiles.is_system() { personal.filter(|p| !p.is_system()) } else { Some(Profiles::system(store)) };
        if let Some(o) = other {
            let line = match o.current_generation() {
                Some(g) => format!("✓ Change {g} is in use · {}", tell::count(o.current_packages().map(|p| p.len()).unwrap_or(0), "app", "apps")),
                None if o.is_system() => "Nothing installed for everyone yet".to_string(),
                None => "⚠ Nothing installed yet · nami install <app>".to_string(),
            };
            println!();
            say(who(o.is_system()), &[line]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One user.nami for a Mac and Linux.
    #[test]
    fn casks_are_taken_apart() {
        let text = "packages:\n  - ripgrep\n  - cask:rectangle\n  - flathub:org.gnome.Calculator\n  - cask:google-chrome\n";
        let config = config::load_text(text, "user.nami", std::path::Path::new(".")).unwrap();
        let (config, wanted) = casks_of(config, None, std::path::Path::new("user.nami"), &[("cask:nosuch".to_string(), String::new())], false);
        if index::MAC {
            assert_eq!(wanted.iter().map(|w| w.token.as_str()).collect::<Vec<_>>(), ["rectangle", "google-chrome"]);
        } else {
            // (With no list to tell by, as here, each is tried, and left out saying why.)
            assert_eq!(wanted.len(), 2);
        }
        assert_eq!(config.packages, ["ripgrep", "flathub:org.gnome.Calculator"]);
    }

    /// App Store apps and Homebrew's formulae come out of the packages: a Mac installs them, Linux
    /// leaves them out; an App Store app in system.nami is left out on a Mac too.
    #[test]
    fn app_store_apps_and_formulae_are_taken_apart() {
        let text = "packages:\n  - ripgrep\n  - appstore:497799835\n  - appstore:final-cut-pro\n  - formula:blueutil\n  - formula:ada/tools/hello-cli\n";
        let config = config::load_text(text, "user.nami", std::path::Path::new(".")).unwrap();
        let (left, stores, formulae) = mac_sources_of(config, std::path::Path::new("user.nami"), &[], false);
        assert_eq!(left.packages, ["ripgrep"]);
        if index::MAC {
            assert_eq!(stores, ["appstore:497799835", "appstore:final-cut-pro"]);
            assert_eq!(formulae.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["blueutil", "ada/tools/hello-cli"]);
            let config = config::load_text(text, "system.nami", std::path::Path::new(".")).unwrap();
            let (_, stores, formulae) = mac_sources_of(config, std::path::Path::new("system.nami"), &[], true);
            assert!(stores.is_empty() && formulae.len() == 2);
        } else {
            assert!(stores.is_empty() && formulae.len() == 2);
        }
    }

    /// `nami install ./packages/greet` asks for the package the file has at that folder, however
    /// it names it: one that doesn't build is an error then, not left out.
    #[test]
    fn a_package_asked_for_by_its_folder() {
        let dir = std::env::temp_dir().join(format!("nami-asked-for-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("packages/greet")).unwrap();
        std::fs::create_dir_all(dir.join("packages/other")).unwrap();
        let given = [dir.join("packages/greet").display().to_string(), "jq".to_string()];
        assert!(asked_for("./packages/greet", &dir, &given) && asked_for(&given[0], &dir, &given) && asked_for("jq", &dir, &given));
        assert!(!asked_for("./packages/other", &dir, &given) && !asked_for("fd", &dir, &given) && !asked_for("./packages/gone", &dir, &given));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What didn't build: the version there is stays, in nami.lock too, else it's left out.
    #[test]
    fn an_apply_goes_on_without_what_didnt_build() {
        let (mut without, mut wanted, mut locked) = (Without::default(), Vec::new(), std::collections::BTreeMap::new());
        let e = anyhow::anyhow!("x-2 didn't build (exit status: 1); full log: /l");
        let had = lock::Locked { name: "x-1".into(), paths: vec!["/nix/store/x-1".into()], rev: None, inputs: Vec::new() };
        without.go_on(std::path::Path::new("user.nami"), "x", e, Some(had), &mut wanted, &mut locked).unwrap();
        // With no version to keep, only a Mac goes on.
        let e = anyhow::anyhow!("y-1 didn't build (exit status: 1); full log: /l");
        assert_eq!(without.go_on(std::path::Path::new("user.nami"), "y", e, None, &mut wanted, &mut locked).is_ok(), index::MAC);
        assert_eq!(wanted.iter().map(|e| (e.attr.as_str(), e.name.as_str())).collect::<Vec<_>>(), [("x", "x-1")]);
        assert_eq!(locked.keys().collect::<Vec<_>>(), ["x"]);
        assert_eq!((without.unavailable, without.held), (if index::MAC { vec!["y".to_string()] } else { vec![] }, vec!["x stays at 1: its new version wasn't built".to_string()]));
    }

    /// Anywhere, an upgrade goes on without a new version that can't be built or downloaded; an
    /// apply of the file, a locked one and what was refused don't.
    #[test]
    fn an_upgrade_goes_on_without_one_new_version() {
        let base = std::path::Path::new("/nowhere");
        let built = anyhow::anyhow!("build failed (exit status: 1); full log: /l").context("geogebra");
        let fetched = anyhow::anyhow!("status 429").context("fetching https://example.org/x.svg");
        let refused = anyhow::anyhow!("geogebra has an unfree licence");
        assert!(goes_without("geogebra", base, &built, false, true) && goes_without("geogebra", base, &fetched, false, true));
        assert!(!goes_without("geogebra", base, &refused, false, true) && !goes_without("geogebra", base, &built, true, true));
        assert_eq!(goes_without("geogebra", base, &built, false, false), index::MAC);
        assert!(!goes_without("geogebra", base, &fetched, false, false));
    }
}
