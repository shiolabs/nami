//! The catalog and builds: `nami update`, `catalog`, `keygen`, `push`, `build` and `recipe`.

use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::build::Builder;
use crate::index::Index;
use crate::profile::Profiles;
use crate::store::Store;
use crate::{catalog, daemon, import, index, push, recipe, store, style, tell};

/// Without Nix on this computer, Nix comes from the catalog when it's needed.
pub(crate) fn nix_from_catalog(root: &std::path::Path, why: &'static str) {
    let r = root.to_path_buf();
    import::set_nix_fetch(move || {
        let get = || -> Result<(PathBuf, Option<PathBuf>)> {
            let store = Store::open(&r)?;
            let index = Index::load(&store)?;
            let out = index.get("nix")?.outputs.get("out").cloned().flatten().context("the catalog's nix has no output")?;
            // A computer without certificates, like a bare container: the catalog's, for Nix's downloads.
            let certs = if crate::runtime::ca_bundle().is_none() { index.get("cacert")?.outputs.get("out").cloned().flatten() } else { None };
            let want: Vec<_> = std::iter::once(out.clone()).chain(certs.clone()).filter(|p| !store.is_valid(store::base_name(p))).collect();
            if !want.is_empty() {
                crate::say!("this computer has no Nix: fetching it {why} (once)");
                store.realise(&want)?;
            }
            Ok((store.phys(&out).join("bin/nix"), certs.map(|c| store.phys(&c).join("etc/ssl/certs/ca-bundle.crt"))))
        };
        get().map_err(|e| format!("{e:#}"))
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
    Ok(())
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
    Ok(())
}

/// How many of the catalog's packages this computer can install, as its compact form says.
fn installable(store: &Store) -> Option<usize> {
    Index::load(store).ok().and_then(|i| i.installable())
}

pub(crate) fn build(store: &Store, recipe: PathBuf, keep_failed: bool) -> Result<()> {
    let index = Index::load(&store)?;
    let mut builder = Builder::new(&store, &index);
    builder.keep_failed = keep_failed;
    for path in builder.build(&recipe)?.outputs.values() {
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
            print!("{}", crate::aur::question(&store, entry, commit, if system { crate::config::SYSTEM_FILE } else { crate::config::USER_FILE }, style::out())?.0);
        }
        return Ok(());
    }
    let shown = if crate::community::is_recipe_address(address) { crate::community::show(&store, address, system)? } else { crate::community::show_catalog(&store, address, system)? };
    if json {
        println!("{}", serde_json::to_string(&shown)?);
    } else {
        print!("{}", crate::community::said(&shown, style::out()));
    }
    Ok(())
}

/// The file `nami recipe fork` and `diff` mean: system.nami.yaml with sudo (or --system), else yours.
fn recipe_file(root: &std::path::Path, system: bool) -> PathBuf {
    if system {
        return crate::cmd::files::system_config();
    }
    Store::open_direct_readonly(root).ok().and_then(|s| Profiles::personal(&s).ok()?.managed_config().ok().flatten()).unwrap_or_else(crate::cmd::files::personal_config)
}

/// `nami recipe fork <name|address>`.
pub(crate) fn recipe_fork(root: &std::path::Path, what: &str, system: bool, json: bool) -> Result<()> {
    // Into the computer's own folder, as someone who isn't root: nami's daemon does it, after an
    // administrator's password, as it does every change for everyone.
    if system && !crate::profile::is_root() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let code = daemon::client::run(&store::daemon_socket(root), &args, &std::env::current_dir()?)?;
        std::process::exit(code);
    }
    let store = Store::open_to_look(root)?;
    let file = recipe_file(root, system);
    let forked = if crate::community::is_recipe_address(what) {
        let (repo, path) = crate::community::repo_and_path(what).context("a community package is github:owner/repo/packages/<name>")?;
        let at = crate::gitref::parse(what, crate::gitref::Use::Repo)?.git_ref.map(|r| format!("@{r}")).unwrap_or_default();
        let (dir, sha, _) = crate::project::fetch_github(&store, &format!("{repo}/{path}{at}"))?;
        recipe::fork::fork_into(&file, what, Some((&dir, &sha)), None)?
    } else {
        anyhow::ensure!(!what.contains(':') && !what.contains('/'), "{what}: fork a catalog package by its name, or a community package as github:owner/repo/packages/<name>");
        let index = Index::load(&store)?;
        let name = index::split_version(what).0;
        let pkg = index.get(name)?;
        recipe::fork::fork_into(&file, name, None, Some(&crate::query::version_of(&pkg.name)))?
    };
    if json {
        println!("{}", serde_json::to_string(&forked)?);
    } else {
        let o = style::out();
        println!("{}", o.line(&format!("✓ Copied to {} · {} lists {} now", forked.folder.display(), forked.file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), forked.listed)));
        println!("  {}", o.dim(&format!("Change it, then `nami apply`. `nami package diff {}` shows what changes where it came from.", forked.folder.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())));
    }
    Ok(())
}

/// `nami recipe diff <name>`: what changed upstream since the copy.
pub(crate) fn recipe_diff(root: &std::path::Path, name: &str, system: bool, json: bool) -> Result<()> {
    let store = Store::open_to_look(root)?;
    let file = recipe_file(root, system);
    let dir = recipe::fork::find_copy(name, &file)?;
    let index = Index::load(&store).ok();
    let up = recipe::fork::upstream(&dir, &store, |n| index.as_ref().and_then(|i| i.get(n).ok()).map(|p| crate::query::version_of(&p.name)))?;
    if json {
        println!("{}", serde_json::to_string(&up)?);
        return Ok(());
    }
    let o = style::out();
    if up.changes.is_empty() {
        println!("No changes since your copy: {} is where it came from, and it's the same there now.", up.forked_from);
        return Ok(());
    }
    println!("{}", o.bold(&format!("Changed since your copy of {}:", up.forked_from)));
    for c in &up.changes {
        println!("{}", c.trim_end());
    }
    if up.forked_from.starts_with("github:") {
        println!("\n  {}", o.dim(&format!("To take them: change your copy as above, then set forked-from: to @{}.", &up.now)));
    }
    Ok(())
}

/// `nami catalog community`: community.json from the repos found.
pub(crate) fn community(store: &Store, repos: PathBuf, out: PathBuf, previous: Option<PathBuf>, build: bool) -> Result<()> {
    let found: Vec<crate::community::Found> = serde_json::from_slice(&std::fs::read(&repos).with_context(|| format!("reading {}", repos.display()))?)?;
    let before: Option<crate::community::List> = previous.and_then(|p| std::fs::read(p).ok()).and_then(|d| serde_json::from_slice(&d).ok());
    let index = Index::load(store).ok();
    let builder = match (&index, build) {
        (Some(i), true) => Some(Builder::new(store, i)),
        (None, true) => anyhow::bail!("building needs a catalog here: nami update --from <catalog> first"),
        _ => None,
    };
    let made = std::process::Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%SZ"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let list = crate::community::make(&found, before.as_ref(), &made, index.as_ref(), builder.as_ref());
    std::fs::write(&out, serde_json::to_vec_pretty(&list)?)?;
    let listed = list.recipes.iter().filter(|r| r.listed()).count();
    println!("{} packages listed, {} left out, from {} repos", listed, list.recipes.len() - listed, found.len());
    for r in list.recipes.iter().filter(|r| !r.listed()) {
        println!("  left out: {}: {}", r.address, r.reason.as_deref().unwrap_or("?"));
    }
    Ok(())
}
