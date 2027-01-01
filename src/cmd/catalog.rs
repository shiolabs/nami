//! The catalog and builds: `nami update`, `catalog`, `keygen`, `push`, `build` and `recipe`.

use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::build::Builder;
use crate::index::Index;
use crate::profile::Profiles;
use crate::store::Store;
use crate::{catalog, daemon, import, index, push, recipe, store, style, tell};

/// `nami import` asks whether a binary cache has a store path: then it's a package's. And
/// for Git, for a flake's inputs.
pub(crate) fn caches_for_import(root: &std::path::Path) {
    let (store, at) = (std::sync::OnceLock::new(), root.to_path_buf());
    import::set_cached(move |base| store.get_or_init(|| Store::open_direct_readonly(&at).ok()).as_ref().is_some_and(|s| s.in_a_cache(base).unwrap_or(false)));
    let at = root.to_path_buf();
    import::set_git(move || {
        let store = Store::open(&at).ok()?;
        crate::flake_git::program(&store, &Index::load(&store).ok()?).ok()
    });
}

pub(crate) fn refresh(store: &Store) -> Result<()> {
    let n = match store.daemon() {
        Some(socket) => daemon::client::refresh_index(socket)?,
        None => Index::refresh(&store)?,
    };
    println!("{}", style::out().line(&format!("✓ Catalog refreshed · {}", tell::catalog_size(n, installable(store)))));
    // Homebrew's cask list too; it's kept a day otherwise.
    if crate::index::MAC {
        match crate::casks::refresh() {
            Ok(n) => println!("{}", style::out().line(&format!("✓ Homebrew's casks refreshed · {} casks", tell::thousands(n)))),
            Err(e) => eprintln!("Homebrew's casks weren't refreshed: {e:#}"),
        }
    }
    if crate::formulae::list_kept() {
        match crate::formulae::refresh() {
            Ok(n) => println!("{}", style::out().line(&format!("✓ Homebrew's formulae refreshed · {} formulae", tell::thousands(n)))),
            Err(e) => eprintln!("Homebrew's formulae weren't refreshed: {e:#}"),
        }
    }
    say_blocked(store);
    Ok(())
}

/// The community list too, and what's blocked by it that this computer has.
fn say_blocked(store: &Store) {
    crate::blocked::refresh(store);
    for (said, _) in crate::cmd::packages::blocked_here(store.root()) {
        eprintln!("{}", style::err().line(&format!("⚠ {said}")));
    }
}

pub(crate) fn update(store: &Store, profiles: &Profiles, from: Option<String>, drvs: Option<String>, icons: Option<String>, trust: Option<String>, unsigned: bool) -> Result<()> {
    anyhow::ensure!(profiles.is_system(), "setting the package index needs root (sudo nami update --from ...); users can run `nami update --refresh`");
    let from = from.context("--from is required")?;
    if let Some(key) = trust {
        let name = key.split(':').next().unwrap_or(&key);
        match catalog::trust(&store, &key)? {
            catalog::Trusted::BuiltIn => println!("trusting catalogs signed by {name}: nami does already (it's namios.dev's catalog key)"),
            _ => println!("trusting catalogs signed by {}", catalog::signer_words(name, &[key.clone()])),
        }
    }
    if let Some(icons) = icons {
        let icons = if icons.contains("://") { icons } else { std::fs::canonicalize(&icons)?.display().to_string() };
        std::fs::write(crate::layout::catalog(&store.var_dir()).join("icons-source"), icons)?;
    }
    let n = Index::update(&store, &from, unsigned)?;
    if let Some(drvs) = drvs {
        let drvs = if drvs.contains("://") { drvs } else { std::fs::canonicalize(&drvs)?.display().to_string() };
        std::fs::write(crate::layout::catalog(&store.var_dir()).join("drvs-source"), drvs)?;
        let _ = std::fs::remove_dir_all(crate::layout::cache(&store.var_dir()).join("drvs")); // cached definitions are per index
    }
    println!("{}", style::out().line(&format!("✓ Catalog updated · {}", tell::catalog_size(n, installable(store)))));
    say_blocked(store);
    Ok(())
}

/// How many of the catalog's packages this computer can install, as its compact form says.
fn installable(store: &Store) -> Option<usize> {
    Index::load(store).ok().and_then(|i| i.installable())
}

/// How `nami build` is asked.
#[derive(Default)]
pub(crate) struct How {
    pub keep_failed: bool,
    pub plan: bool,
    pub json: bool,
    pub compare: Option<String>,
    pub check: bool,
}

pub(crate) fn build(store: &Store, recipe: PathBuf, how: How) -> Result<()> {
    use crate::build_plan::{self, Plan};
    let index = Index::load(&store)?;
    let mut builder = Builder::new(&store, &index);
    builder.keep_failed = how.keep_failed;
    builder.check = how.check;
    let read = |p: &std::path::Path| -> Result<Plan> { Plan::read(&std::fs::read_to_string(p)?).with_context(|| p.display().to_string()) };
    let planned = |p: &std::path::Path| -> Result<Plan> { if Plan::is_file(p) { read(p) } else { builder.plan_of(p) } };
    if let Some(other) = &how.compare {
        // (The other is what it was.)
        let was = match other.starts_with(crate::store::STORE_DIR) {
            true => build_plan::kept(store, other).with_context(|| format!("{other} wasn't built on this computer (or by an older nami), so how it was isn't known here"))?,
            false => planned(std::path::Path::new(other))?.top()?.job.clone(),
        };
        let now = planned(&recipe)?;
        let said = build_plan::compare(&was, &now.top()?.job);
        if said.is_empty() {
            println!("The same build.");
        }
        for l in said {
            println!("{l}");
        }
        return Ok(());
    }
    if how.plan {
        let plan = planned(&recipe)?;
        if how.json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
            return Ok(());
        }
        print!("{}", plan.said(|p| store.is_valid(crate::store::base_name(p)))?);
        if let Some((was, when)) = build_plan::last(store, &plan.top()?.job) {
            let when = when.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            println!("\nSince it was last built here ({}):", crate::profile::format_time(when));
            for l in build_plan::compare(&was, &plan.top()?.job) {
                println!("  {l}");
            }
        }
        return Ok(());
    }
    let built = if Plan::is_file(&recipe) { builder.build_plan(&read(&recipe)?)? } else { builder.build(&recipe)? };
    for path in built.outputs.values() {
        println!("{path}");
    }
    Ok(())
}

pub(crate) fn recipe_from_deb(store: &Store, what: String, out: Option<PathBuf>, release: String) -> Result<()> {
    let index = Index::load(&store)?;
    let file = recipe::from_deb(&store, &index, &what, out.as_deref(), &release)?;
    let dir = file.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let p = style::out();
    println!("{}", p.line(&format!("✓ Wrote {}", file.display())));
    println!("{}", p.line(&format!("  Check it, then build it: nami build {}", if dir.starts_with('/') || dir.starts_with('.') { dir } else { format!("./{dir}") })));
    Ok(())
}

pub(crate) fn recipe_from_source(store: &Store, how: &str, what: String, version: Option<String>, out: Option<PathBuf>) -> Result<()> {
    let index = Index::load(store)?;
    let mut command = format!("nami package {how} {what}");
    if let Some(v) = &version {
        command += &format!(" --version {v}");
    }
    let file = recipe::from_source(store, &index, &what, &recipe::Options { version, out, command })?;
    let dir = file.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let p = style::out();
    println!("{}", p.line(&format!("✓ Wrote {}", file.display())));
    println!("{}", p.line(&format!("  Check it, then build it: nami build {}", if dir.starts_with('/') || dir.starts_with('.') { dir } else { format!("./{dir}") })));
    Ok(())
}

pub(crate) fn recipe_update(store: &Store, dir: PathBuf, version: Option<String>, refetch: bool) -> Result<()> {
    let said = recipe::update(store, &dir, version.as_deref(), refetch)?;
    let p = style::out();
    if said.is_empty() {
        println!("{}", p.line(&format!("✓ {} is at its newest release", recipe::shown_dir(&std::fs::canonicalize(&dir).unwrap_or(dir)))));
    }
    for line in said {
        println!("{}", p.line(&format!("✓ {line}")));
    }
    Ok(())
}

pub(crate) fn patch(old: PathBuf, new: PathBuf, out: PathBuf) -> Result<()> {
    let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("reading {}", p.display()));
    let (old, new) = (read(&old)?, read(&new)?);
    let patch = index::make_patch(&old, &new)?;
    store::write_atomic(&out, &patch)?;
    println!("{}", style::out().line(&format!("✓ {} · {} · the catalog is {}", out.display(), tell::size(patch.len() as u64), tell::size(new.len() as u64))));
    Ok(())
}

/// Runs on any computer, like a GitHub runner, from Homebrew's files.
pub(crate) fn cask_icons(casks: PathBuf, installs: PathBuf, top: Option<usize>, also: Vec<String>) -> Result<()> {
    let read = |p: &PathBuf| -> Result<serde_json::Value> { serde_json::from_slice(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?).with_context(|| format!("reading {}", p.display())) };
    let all = read(&casks)?;
    let all = all.as_array().context("Homebrew's list of casks isn't a list")?;
    let installs = crate::casks::read_installs(&read(&installs)?);
    let top = top.unwrap_or(usize::MAX);
    let set = crate::casks::for_icons(all, &installs, top, &also);
    eprintln!("{} casks: {} of the most installed that nami installs, and {} more", set.len(), set.len().min(top), set.len().saturating_sub(top));
    println!("{}", serde_json::to_string_pretty(&set.iter().map(|(p, n)| crate::casks::icon_job(p, *n)).collect::<Vec<_>>())?);
    Ok(())
}

/// Needs no store: it checks what a nami trusts before anything is added (its
/// own catalog keys), not this computer's keys.
pub(crate) fn verify(path: &std::path::Path, keys: &[String]) -> Result<()> {
    let trusted = if keys.is_empty() { catalog::CatalogKeys::built_in() } else { catalog::CatalogKeys::only(keys.to_vec()) };
    let by = catalog::verify_tree(path, &trusted)?;
    let said: Vec<String> = by.iter().map(|(k, n)| format!("{n} by {k}")).collect();
    println!("{}", style::out().line(&format!("✓ Signatures check · {}", said.join(", "))));
    Ok(())
}

pub(crate) fn sign(store: &Store, path: PathBuf, key: Option<String>) -> Result<()> {
    for f in catalog::sign(&store, &path, key.as_deref())? {
        println!("{}", style::out().line(&format!("✓ Signed {}", f.display())));
    }
    Ok(())
}

pub(crate) fn keygen(store: &Store, name: String) -> Result<()> {
    let public = push::keygen(&store, &name)?;
    println!("{public}");
    let p = style::err();
    eprintln!("{}", p.line(&format!("✓ Made the signing key {name}")));
    eprintln!("{}", p.dim("  Put this in your nami file on other machines:"));
    eprintln!("    caches:\n      - url: <where you serve the pushed folder>\n        key: {public}");
    Ok(())
}

pub(crate) fn push(store: &Store, profiles: &Profiles, dest: PathBuf, targets: Vec<String>, key: Option<String>) -> Result<()> {
    let roots: Vec<String> = if targets.is_empty() {
        let m = profiles.current()?.context("nothing installed yet")?;
        m.packages.into_iter().chain(m.runtime).flat_map(|e| e.paths).collect()
    } else {
        let index = Index::load(&store)?;
        let builder = Builder::new(&store, &index);
        let mut roots = Vec::new();
        for t in &targets {
            if t.starts_with("/nix/store/") {
                roots.push(t.clone());
            } else {
                roots.extend(builder.build(std::path::Path::new(t))?.outputs.into_values());
            }
        }
        roots
    };
    let n = push::push(&store, &dest, key.as_deref(), &roots)?;
    println!("{}", style::out().line(&format!("✓ Pushed {} · to {}", tell::count(n, "path", "paths"), dest.display())));
    Ok(())
}

/// `nami recipe show <address>`: what a recipe in a repo does, before it's installed.
pub(crate) fn recipe_show(root: &std::path::Path, address: &str, system: bool, json: bool) -> Result<()> {
    let store = Store::open_to_look(root)?;
    // An AUR package: its PKGBUILD at its newest commit (or the one said yes to), as the
    // install asks about it.
    if crate::aur::is_aur(address) {
        let (entry, commit) = crate::aur::split_approved(address);
        if json {
            println!("{}", serde_json::to_string(&crate::aur::shown(&store, entry, commit, system)?)?);
        } else {
            let index = crate::index::Index::load(&store).ok();
            let commit = commit.map(|c| c.split('-').next().unwrap_or(c));
            print!("{}", crate::aur::question(&store, index.as_ref(), entry, commit, &crate::aur::Known::default(), if system { crate::config::SYSTEM_FILE } else { crate::config::USER_FILE }, style::out())?.0);
        }
        return Ok(());
    }
    // A tap's cask: what it does, read at the tap's newest commit (or the one said yes to); one
    // nami installs by running its file, that file, whole.
    // One of Homebrew's casks that runs steps (or its file) as it's installed: those, whole.
    if crate::casks::is_cask(address) && !crate::casks::is_tap_entry(address) {
        let entry = crate::casks::split_approved(address).0;
        if crate::casks::token(entry).and_then(crate::casks::find).is_some_and(|s| s.asks)
            && let Some(shown) = crate::casks::show_api(entry, system)?
        {
            if json {
                println!("{}", serde_json::to_string(&crate::casks::api_shown_json(entry, &shown, system))?);
            } else {
                print!("{}", shown.text);
            }
            return Ok(());
        }
    }
    if crate::casks::is_tap_entry(address) {
        let (entry, said) = crate::casks::split_approved(address);
        let commit = said.and_then(crate::casks::Said::parse).map(|s| s.commit);
        let shown = crate::casks::show_tap(entry, commit.as_deref(), system)?;
        if json {
            println!("{}", serde_json::to_string(&crate::casks::tap_shown_json(entry, &shown, system)?)?);
        } else {
            print!("{}", shown.text);
        }
        return Ok(());
    }
    let shown = if crate::community::is_recipe_address(address) {
        let mut shown = crate::community::show_at(&store, address, system, None, Some(&crate::cmd::packages::asked_file(root, system).2))?;
        let listed = crate::profile::Profiles::for_current_user(&store).map(|p| crate::cmd::packages::listed_in_files(&p)).unwrap_or_default();
        shown.have = crate::community::have(&shown, &listed);
        shown
    } else { crate::community::show_catalog(&store, address, system)? };
    if json {
        println!("{}", serde_json::to_string(&shown)?);
    } else {
        print!("{}", crate::community::said(&shown, style::out()));
    }
    Ok(())
}

/// `nami catalog community`: community.json from the repos found.
pub(crate) fn community(store: &Store, repos: PathBuf, out: PathBuf, previous: Option<PathBuf>, failed: Option<PathBuf>, build: bool, tested: Option<PathBuf>) -> Result<()> {
    let found: Vec<crate::community::Found> = serde_json::from_slice(&std::fs::read(&repos).with_context(|| format!("reading {}", repos.display()))?)?;
    let before: Option<crate::community::List> = previous.and_then(|p| std::fs::read(p).ok()).and_then(|d| serde_json::from_slice(&d).ok());
    let index = Index::load(store).ok();
    let builder = match (&index, build) {
        (Some(i), true) => Some(Builder::new(store, i)),
        (None, true) => anyhow::bail!("building needs a catalog here: nami update --from <catalog> first"),
        _ => None,
    };
    let made = std::process::Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%SZ"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let mut save = |l: &crate::community::List, f: &crate::community::failed::Failures| {
        if let Ok(data) = serde_json::to_vec_pretty(l) {
            let _ = crate::store::write_atomic(&out, &data);
        }
        if let (Some(to), Ok(data)) = (&failed, serde_json::to_vec_pretty(f)) {
            let _ = crate::store::write_atomic(to, &data);
        }
    };
    let (mut list, failures) = crate::community::make_saving(&found, before.as_ref(), &made, index.as_ref(), builder.as_ref(), &mut save);
    if let Some(to) = &failed {
        std::fs::write(to, serde_json::to_vec_pretty(&failures)?)?;
    }
    if let Some(t) = tested {
        let results: crate::community::List = serde_json::from_slice(&std::fs::read(&t).with_context(|| format!("reading {}", t.display()))?)?;
        crate::community::with_results(&mut list, &found, &results, before.as_ref());
    }
    std::fs::write(&out, serde_json::to_vec_pretty(&list)?)?;
    let listed = list.recipes.iter().filter(|r| r.listed()).count();
    println!("{} packages listed, {} left out, from {} repos", listed, list.recipes.len() - listed, found.len());
    for r in list.recipes.iter().filter(|r| !r.listed()) {
        println!("  left out: {}: {}", r.address, r.reason.as_deref().unwrap_or("?"));
    }
    Ok(())
}
