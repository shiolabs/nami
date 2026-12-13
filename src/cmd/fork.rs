//! `nami package fork` and `nami package diff`: a copy of a package to change, in your
//! packages/ folder or your GitHub repo (`--github`), what changed where it came from, and
//! taking that in (`--apply`).

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};

use crate::index::Index;
use crate::profile::Profiles;
use crate::recipe::fork::{self as copies, Applied};
use crate::recipe::fork_github::{self as gh, Checkout, Gh};
use crate::recipe::merge::Took;
use crate::store::Store;
use crate::{community, daemon, index, profile, store, style};

/// The file `nami package fork` and `diff` mean: system.nami.yaml with sudo (or --system), else yours.
fn recipe_file(root: &Path, system: bool) -> PathBuf {
    if system {
        return crate::cmd::files::system_config();
    }
    Store::open_direct_readonly(root).ok().and_then(|s| Profiles::personal(&s).ok()?.managed_config().ok().flatten()).unwrap_or_else(crate::cmd::files::personal_config)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The same command, run by nami's daemon as root, after an administrator's password.
fn by_daemon(root: &Path, args: &[String]) -> Result<()> {
    let code = daemon::client::run(&store::daemon_socket(root), args, &std::env::current_dir()?)?;
    std::process::exit(code);
}

/// What's copied: an address's folder as fetched, at its commit; or a catalog package's version.
fn original(store: &Store, what: &str) -> Result<(Option<(PathBuf, String)>, Option<String>)> {
    if community::is_recipe_address(what) {
        let (repo, path) = community::repo_and_path(what).context("a community package is github:owner/repo/packages/<name>")?;
        let at = crate::gitref::parse(what, crate::gitref::Use::Repo)?.git_ref.map(|r| format!("@{r}")).unwrap_or_default();
        let (dir, sha, _) = crate::project::fetch_github(store, &format!("{repo}/{path}{at}"))?;
        return Ok((Some((dir, sha)), None));
    }
    ensure!(!what.contains(':') && !what.contains('/'), "{what}: fork a catalog package by its name, or a community package as github:owner/repo/packages/<name>");
    let index = Index::load(store)?;
    let pkg = index.get(index::split_version(what).0)?;
    Ok((None, Some(crate::query::version_of(&pkg.name))))
}

/// `nami package fork <name|address>`: the copy in your packages/ folder.
pub(crate) fn fork(root: &Path, what: &str, system: bool, json: bool) -> Result<()> {
    // Into the computer's own folder, as someone who isn't root: nami's daemon does it, after an
    // administrator's password, as it does every change for everyone.
    if system && !profile::is_root() {
        return by_daemon(root, &std::env::args().skip(1).collect::<Vec<_>>());
    }
    let store = Store::open_to_look(root)?;
    let file = recipe_file(root, system);
    let (fetched, version) = original(&store, what)?;
    let what = if fetched.is_some() { what.to_string() } else { index::split_version(what).0.to_string() };
    let forked = copies::fork_into(&file, &what, fetched.as_ref().map(|(d, s)| (d.as_path(), s.as_str())), version.as_deref())?;
    if json {
        println!("{}", serde_json::to_string(&forked)?);
    } else {
        let o = style::out();
        println!("{}", o.line(&format!("✓ Copied to {} · {} lists {} now", forked.folder.display(), file_name(&forked.file), forked.listed)));
        println!("  {}", o.dim(&format!("Change it, then `nami apply`. `nami package diff {}` shows what changes where it came from.", file_name(&forked.folder))));
    }
    Ok(())
}

/// What `--github` did, for --json.
#[derive(serde::Serialize)]
struct Pushed<'a> {
    repo: String,
    /// The repo was made for it.
    made: bool,
    commit: &'a str,
    listed: &'a str,
    file: &'a Path,
    forked_from: &'a str,
}

/// `file` lists the copy at `address` in place of `what`, pinned at `commit` in its nami.lock.
fn list_and_pin(file: &Path, what: &str, address: &str, commit: &str) -> Result<()> {
    let community = community::is_recipe_address(what);
    let name = copies::copy_name(what, community)?;
    if copies::listed_copy(file, address).as_deref() != Some(address) {
        copies::list_instead(file, what, &name, !community, address)?;
    }
    crate::layers::move_pin(&crate::lock::path_for(file), address, commit)
}

/// `nami package fork --github[=<repo>] <name|address>`: the copy in your GitHub repo.
pub(crate) fn fork_github(root: &Path, what: &str, repo: &str, system: bool, json: bool) -> Result<()> {
    let gh = Gh::logged_in()?;
    let login = gh.login()?;
    let (owner, repo) = gh::repo_for(repo, &login)?;
    let store = Store::open_to_look(root)?;
    let file = recipe_file(root, system);
    // The original first: nothing is made on GitHub when it can't be read.
    let (fetched, version) = original(&store, what)?;
    let what = if fetched.is_some() { what.to_string() } else { index::split_version(what).0.to_string() };
    let name = copies::copy_name(&what, fetched.is_some())?;
    let address = copies::copy_address(&owner, &repo, &name);
    let (co, made) = gh::open_repo(&gh, &store.cache_dir(), &owner, &repo)?;
    let rel = format!("{}/{name}", crate::config::PACKAGES_DIR);
    if co.dir.join(&rel).exists() {
        bail!("github.com/{owner}/{repo} has {rel} already: change that one (`nami install {address}` lists it), or pick another repo with --github=<repo>");
    }
    let pushed = (|| -> Result<(String, String)> {
        let from = copies::write_copy(&co.dir.join(&rel), &what, fetched.as_ref().map(|(d, s)| (d.as_path(), s.as_str())), version.as_deref())?;
        let mut paths = vec![rel.as_str()];
        if !co.dir.join("README.md").exists() && co.empty() {
            std::fs::write(co.dir.join("README.md"), gh::readme(&owner, &repo))?;
            paths.push("README.md");
        }
        let sha = co.commit_and_push(&paths, &format!("{name}: a copy of {from}"))?;
        Ok((from, sha))
    })();
    let (forked_from, sha) = match pushed {
        Ok(p) => p,
        Err(e) => {
            // The checkout is nami's own: the next run clones it again.
            let _ = std::fs::remove_dir_all(&co.dir);
            return Err(e);
        }
    };
    let o = style::out();
    if !json {
        println!("{}", o.line(&format!("✓ Copied to github.com/{owner}/{repo}/tree/{}/{rel}{} · commit {}", &sha[..12], if made { " (a new repo)" } else { "" }, &sha[..12])));
    }
    // For everyone, as someone who isn't root: nami's daemon lists it, already asked.
    if system && !profile::is_root() {
        let mut args = vec!["package".to_string(), "fork".into(), what.clone(), "--system".into(), "--yes".into(), "--listed".into(), format!("{address}@{sha}")];
        if json {
            args.push("--json".into());
        }
        return by_daemon(root, &args);
    }
    list_and_pin(&file, &what, &address, &sha)?;
    if json {
        println!("{}", serde_json::to_string(&Pushed { repo: format!("{owner}/{repo}"), made, commit: &sha, listed: &address, file: &file, forked_from: &forked_from })?);
    } else {
        println!("{}", o.line(&format!("✓ {} lists {address} now, pinned at {} in nami.lock", file_name(&file), &sha[..12])));
        println!("  {}", o.dim(&format!("`nami apply` sets it up. Change it on GitHub, then `nami layers --update` takes your newer commit. `nami package diff {name}` shows what changes where it came from.")));
    }
    Ok(())
}

/// `nami package fork <what> --listed <address>@<commit>` (nami's daemon, for --system --github):
/// the copy is pushed already; the file lists it, pinned.
pub(crate) fn list_pushed(root: &Path, what: &str, listed: &str, system: bool, json: bool) -> Result<()> {
    let (address, commit) = listed.rsplit_once('@').context("--listed is <address>@<commit>")?;
    ensure!(community::is_recipe_address(address) && commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()), "--listed is github:owner/repo/packages/<name>@<commit>");
    let file = recipe_file(root, system);
    list_and_pin(&file, what, address, commit)?;
    if json {
        println!("{}", serde_json::json!({ "listed": address, "commit": commit, "file": file }));
    } else {
        println!("{}", style::out().line(&format!("✓ {} lists {address} now, pinned at {} in nami.lock", file_name(&file), &commit[..12])));
    }
    Ok(())
}

/// The catalog's version of a package now, for a copy that extends it.
fn catalog_version(store: &Store) -> impl Fn(&str) -> Option<String> {
    let index = Index::load(store).ok();
    move |n| index.as_ref().and_then(|i| i.get(n).ok()).map(|p| crate::query::version_of(&p.name))
}

/// `nami package diff <name> [--apply]`.
pub(crate) fn diff(root: &Path, name: &str, apply: bool, system: bool, json: bool) -> Result<()> {
    let store = Store::open_to_look(root)?;
    let file = recipe_file(root, system);
    let local = copies::find_copy(name, &file);
    let listed = local.is_err().then(|| copies::listed_copy(&file, name)).flatten();
    let dir = match (local, listed) {
        (Ok(d), _) => d,
        // A copy in a GitHub repo: its folder at the commit nami.lock pins.
        (Err(_), Some(a)) => {
            if apply {
                return apply_github(root, &store, &file, &a, system, json);
            }
            let (repo, path) = community::repo_and_path(&a).context("which repo?")?;
            let at = crate::layers::pinned_rev(&crate::lock::path_for(&file), &a).map(|r| format!("@{r}")).unwrap_or_default();
            crate::project::fetch_github(&store, &format!("{repo}/{path}{at}"))?.0
        }
        (Err(e), None) => return Err(e),
    };
    if apply {
        if system && !profile::is_root() {
            return by_daemon(root, &std::env::args().skip(1).collect::<Vec<_>>());
        }
        let before = effects_of(&dir, system);
        let applied = copies::apply_upstream(&dir, &store, catalog_version(&store))?;
        let fixed = applied.as_ref().map(|a| format!("forked-from: says {} already", a.forked_from)).unwrap_or_default();
        return said_applied(applied.as_ref(), &dir.display().to_string(), &before, &effects_of(&dir, system), json, &fixed, None);
    }
    let up = copies::upstream(&dir, &store, catalog_version(&store))?;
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
        println!("\n  {}", o.dim(&format!("`nami package diff {name} --apply` takes them into your copy.")));
    }
    Ok(())
}

/// What a copy sets up, a line each: to say what a merge changed of it.
fn effects_of(dir: &Path, system: bool) -> Vec<String> {
    let text = std::fs::read_to_string(crate::oldnames::find_in(dir, crate::build::RECIPE_FILE)).unwrap_or_default();
    let scope = if system { crate::effects::Scope::System } else { crate::effects::Scope::User };
    crate::effects::of_text(&copies::without_forked_from(&text), scope, index::MAC).iter().map(crate::effects::line).collect()
}

/// Says what --apply did; an error when lines are left to fix (`fixed`: what then). `pushed`:
/// the commit made in your repo, and the address it's listed by.
fn said_applied(applied: Option<&Applied>, place: &str, before: &[String], after: &[String], json: bool, fixed: &str, pushed: Option<(&str, &str)>) -> Result<()> {
    let o = style::out();
    let Some(a) = applied else {
        if json {
            println!("{}", serde_json::json!({ "applied": null }));
        } else {
            println!("No changes to take: where your copy came from is the same now.");
        }
        return Ok(());
    };
    if json {
        println!("{}", serde_json::json!({ "applied": a, "commit": pushed.map(|p| p.0) }));
    } else {
        println!("{}", o.bold(&format!("From {} into {place}:", a.forked_from)));
        for (f, took) in &a.files {
            let what = match took {
                Took::Changed => "changed",
                Took::Added => "added",
                Took::Removed => "removed",
                Took::Conflict => "both changed",
            };
            println!("  {what:<13}{}", f.display());
        }
        if a.files.is_empty() {
            println!("  {}", o.dim("its new version comes with the catalog's package, which your copy extends"));
        }
        let (gone, new): (Vec<_>, Vec<_>) = (before.iter().filter(|l| !after.contains(l)).collect(), after.iter().filter(|l| !before.contains(l)).collect());
        if !gone.is_empty() || !new.is_empty() {
            println!("{}", o.bold("It sets up something else now:"));
            for l in gone {
                println!("  - {l}");
            }
            for l in new {
                println!("  + {l}");
            }
        }
    }
    if !a.conflicts.is_empty() {
        let mut marked = Vec::new();
        let mut kept = Vec::new();
        for f in &a.conflicts {
            let p = Path::new(place).join(f);
            if std::fs::read_to_string(&p).is_ok_and(|t| crate::recipe::merge::has_markers(&t)) {
                marked.push(p.display().to_string());
            } else {
                kept.push(f.display().to_string());
            }
        }
        let mut why = String::new();
        if !marked.is_empty() {
            why += &format!("You and the original both changed the same lines. Fix them between <<<<<<< and >>>>>>> in {}", marked.join(", "));
        }
        if !kept.is_empty() {
            why += &format!("{}{}: removed on one side, changed on the other; yours stays in place", if why.is_empty() { "" } else { ". " }, kept.join(", "));
        }
        bail!("{why}. {fixed}.");
    }
    if let Some((sha, address)) = pushed
        && !json
    {
        println!("{}", o.line(&format!("✓ Pushed {} · {address} pinned at it in nami.lock", &sha[..12])));
    } else if !json {
        println!("{}", o.line(&format!("✓ forked-from: says {} now", a.forked_from)));
    }
    Ok(())
}

/// --apply on a copy in your GitHub repo: merged in nami's checkout of it, committed under your
/// git name, pushed, and pinned. Stopped by lines to fix, it goes on from there the next time.
fn apply_github(root: &Path, store: &Store, file: &Path, address: &str, system: bool, json: bool) -> Result<()> {
    let gh = Gh::logged_in()?;
    let r = crate::gitref::parse(address, crate::gitref::Use::Repo)?;
    let crate::gitref::Repo::GitHub { owner, repo } = &r.repo else { bail!("{address}: not a GitHub repo") };
    let co = gh::checkout(&gh, &store.cache_dir(), owner, repo)?;
    let rel = r.path.clone();
    let dir = co.dir.join(&rel);
    let name = copies::copy_name(address, true)?;
    let again = format!("nami package diff {name} --apply");
    let changed = co.changed()?;
    let (applied, before) = if changed.is_empty() {
        co.reset()?;
        ensure!(dir.is_dir(), "github.com/{owner}/{repo} has no {rel}");
        let before = effects_of(&dir, system);
        (copies::apply_upstream(&dir, store, catalog_version(store))?, before)
    } else {
        // Lines fixed after the last time: committed now.
        let others: Vec<&String> = changed.iter().filter(|p| !p.starts_with(&format!("{rel}/"))).collect();
        ensure!(others.is_empty(), "{} has other changes not pushed ({}): push or remove them first", co.dir.display(), others.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
        let left: Vec<String> = changed.iter().filter(|p| std::fs::read_to_string(co.dir.join(p)).is_ok_and(|t| crate::recipe::merge::has_markers(&t))).map(|p| co.dir.join(p).display().to_string()).collect();
        ensure!(left.is_empty(), "Lines between <<<<<<< and >>>>>>> are still to fix in {}. Then run `{again}` again: it commits and pushes them", left.join(", "));
        let from = copies::forked_from(&dir)?;
        return push_and_pin(root, &co, file, address, &rel, &format!("{name}: changes from {from}"), system, json, None);
    };
    let Some(a) = applied else {
        return said_applied(None, "", &[], &[], json, "", None);
    };
    if !a.conflicts.is_empty() {
        return said_applied(Some(&a), &dir.display().to_string(), &before, &effects_of(&dir, system), json, &format!("Then run `{again}` again: it commits and pushes them"), None);
    }
    push_and_pin(root, &co, file, address, &rel, &format!("{name}: changes from {}", a.forked_from), system, json, Some((&a, &before, &effects_of(&dir, system))))
}

#[allow(clippy::too_many_arguments)]
fn push_and_pin(root: &Path, co: &Checkout, file: &Path, address: &str, rel: &str, message: &str, system: bool, json: bool, said: Option<(&Applied, &[String], &[String])>) -> Result<()> {
    let sha = co.commit_and_push(&[rel], message)?;
    if system && !profile::is_root() {
        if let Some((a, before, after)) = said {
            said_applied(Some(a), &co.dir.join(rel).display().to_string(), before, after, json, "", Some((&sha, address)))?;
        }
        let mut args = vec!["package".to_string(), "fork".into(), address.to_string(), "--system".into(), "--yes".into(), "--listed".into(), format!("{address}@{sha}")];
        if json {
            args.push("--json".into());
        }
        return by_daemon(root, &args);
    }
    crate::layers::move_pin(&crate::lock::path_for(file), address, &sha)?;
    match said {
        Some((a, before, after)) => said_applied(Some(a), &co.dir.join(rel).display().to_string(), before, after, json, "", Some((&sha, address))),
        None if json => {
            println!("{}", serde_json::json!({ "commit": sha, "listed": address }));
            Ok(())
        }
        None => {
            println!("{}", style::out().line(&format!("✓ Pushed {} · {address} pinned at it in nami.lock", &sha[..12])));
            Ok(())
        }
    }
}
