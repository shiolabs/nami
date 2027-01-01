//! A tool from a repo's flake.nix, when the repo has no nami recipe for it. An evaluator only works
//! out its derivations (flake_read.rs); nami builds what the binary cache doesn't have, in its own
//! sandbox, at the paths Nix gives them: the package, and what the flake reads to say what it is.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::build::{Builder, Closure};
use crate::import::stored;
use crate::flake_read::{Made, Object, Output};
use crate::store::{base_name, STORE_DIR};

/// Its paths: `bin`, else `out`.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Built {
    pub name: String,
    pub paths: Vec<String>,
}

const SYSTEM: &str = crate::index::SYSTEM;

/// A flake's package said yes to at a commit: `github:o/r#x#approved=<commit>`.
const APPROVED: &str = "#approved=";

static APPROVALS: std::sync::Mutex<BTreeMap<String, String>> = std::sync::Mutex::new(BTreeMap::new());

/// An entry that may be a flake's package: a repository's, and neither its releases nor a
/// package folder in it.
pub fn may_be(entry: &str) -> bool {
    crate::ops::is_remote(entry) && !crate::releases::is_release(entry) && !crate::community::is_recipe_address(entry)
}

/// The entry, and the commit said yes to if it carries one.
pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, c)) if may_be(a) && c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()) => (a, Some(c)),
        _ => (p, None),
    }
}

pub use crate::lang::{imported, name_in_repo, of_import};

/// Whether `names`, as a file has them, have `entry`.
pub fn is_listed(names: &[String], entry: &str) -> bool {
    let import = imported(entry);
    names.iter().any(|n| n == entry || Some(n) == import.as_ref())
}

static GIVEN: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// This run was given `entry` by this name: its import isn't looked for among the repository's
/// package folders.
pub fn give(entry: &str) {
    GIVEN.lock().unwrap().insert(entry.to_string());
}

pub fn given(entry: &str) -> bool {
    GIVEN.lock().unwrap().contains(entry) || approved(entry).is_some()
}

/// Whether the repository at `root` has the package `name` in its project.nami or its flake.
pub fn has(root: &Path, name: &str) -> Result<bool> {
    let provides = crate::project::file_in(root).map(|f| crate::project::read(&f)).transpose()?.map(|p| p.provides).unwrap_or_default();
    Ok(provides.contains_key(name) || root.join("flake.nix").is_file())
}

/// This run installs `entry` at `commit`.
pub fn approve(entry: &str, commit: &str) {
    APPROVALS.lock().unwrap().insert(entry.to_string(), commit.to_string());
}

pub fn approved(entry: &str) -> Option<String> {
    APPROVALS.lock().unwrap().get(entry).cloned()
}

/// What an install from a flake is asked about, and at which commit; None when the repository's
/// own package file provides it (or it has no flake).
pub struct Asked {
    pub commit: String,
    pub said: String,
}

pub fn asked(store: &crate::store::Store, entry: &str) -> Result<Option<Asked>> {
    let mut r = crate::gitref::parse(entry, crate::gitref::Use::Repo)?;
    let name = r.name.take();
    let repo = r.to_string();
    let (dir, commit, label) = crate::project::fetch_github(store, repo.strip_prefix("github:").unwrap_or(&repo))?;
    // (Its import would be that one: one name, one package.)
    if let Some(a) = imported(entry).filter(|_| name.as_deref().is_some_and(|n| crate::oldnames::find_in(&dir.join(crate::config::PACKAGES_DIR).join(n), crate::build::RECIPE_FILE).is_file())) {
        return Err(crate::errors::coded_hint(crate::errors::Code::InvalidArgs, format!("{label} has a nami package named {}, which is installed instead of its flake's; nothing was changed", name.as_deref().unwrap_or_default()), format!("nami install {a}")));
    }
    let provides = crate::project::file_in(&dir).map(|f| crate::project::read(&f)).transpose()?.map(|p| p.provides).unwrap_or_default();
    let own = name.as_deref().map_or(!provides.is_empty(), |n| provides.contains_key(n));
    if own || !dir.join("flake.nix").is_file() {
        return Ok(None);
    }
    let said = format!(
        "{} · a package of the flake in github.com/{label}\nAt commit {}, not reviewed by nami.\nEffects\n  reads flake.nix as an account of its own, without your files\n  downloads the flake's inputs, each at the commit its flake.lock has\n  builds what no binary cache of this computer has, in nami's build sandbox\n  source https://github.com/{}/tree/{commit}\n",
        name.as_deref().unwrap_or("default"),
        &commit[..12],
        label.splitn(3, '/').take(2).collect::<Vec<_>>().join("/"),
    );
    Ok(Some(Asked { commit, said }))
}

/// Not installed without a terminal, or with `--yes` alone: the command that says yes to `a`.
pub fn refusal(entry: &str, a: &Asked, yes: bool) -> anyhow::Error {
    let why = if yes { ": --yes needs the commit shown above" } else { "" };
    crate::errors::coded_hint(crate::errors::Code::NeedsInput, format!("{entry} is built from someone's flake{why}; nothing was changed"), format!("Read what it does above, then: nami install --yes {entry}{APPROVED}{}", a.commit))
}

/// Where flakes' sources are kept: a cache.
fn read_at(store: &crate::store::Store) -> std::path::PathBuf {
    store.cache_dir().join("flakes")
}

/// The bytes that cache takes.
pub fn cached(store: &crate::store::Store) -> u64 {
    stored::size(&read_at(store), std::time::Instant::now() + std::time::Duration::from_secs(20))
}

/// `nami gc` empties it, holding the store, as a build from a flake does: none reads it then.
pub fn clear(store: &crate::store::Store) -> u64 {
    let (at, bytes) = (read_at(store), cached(store));
    if at.symlink_metadata().is_err() {
        return 0;
    }
    match crate::store::remove_tree(&at) {
        Ok(()) => bytes,
        Err(e) => {
            crate::say!("couldn't empty {}: {e:#}", at.display());
            0
        }
    }
}

/// Whether an apply builds `entry` anew rather than as nami.lock has it, at `rev`: at a commit
/// said yes to just now, or in an upgrade. An upgrade asks about a flake's newer commit, and
/// without a terminal (the daily update's) the package stays where it is, said with the command
/// that moves it.
pub fn moves(store: &crate::store::Store, entry: &str, rev: Option<&str>, upgrade: bool) -> bool {
    if !may_be(entry) {
        return upgrade;
    }
    if let Some(c) = approved(entry) {
        return Some(c.as_str()) != rev;
    }
    if !upgrade {
        return false;
    }
    let a = match asked(store, entry) {
        Ok(Some(a)) => a,
        Ok(None) => return true,
        Err(e) => {
            crate::say!("{entry} stays at its commit: its newest couldn't be looked up: {e:#}");
            return false;
        }
    };
    if Some(a.commit.as_str()) == rev {
        return false;
    }
    use std::io::{IsTerminal, Write};
    let silent = crate::errors::noninteractive() || crate::errors::json();
    let yes = !silent && std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && {
        eprint!("{}Move {entry} to this commit? [y/N] ", a.said);
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer).is_ok() && matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
    };
    if yes {
        approve(entry, &a.commit);
    } else {
        crate::say!("{entry} stays at {}; its newest commit: nami install --yes {entry}{APPROVED}{}", &rev.unwrap_or_default().chars().take(12).collect::<String>(), a.commit);
    }
    yes
}

/// Builds `packages.<system>.<name>`, or `default`.
/// `label` is `owner/repo[/dir]`, `rev` its commit.
pub fn build(builder: &Builder, name: Option<&str>, label: &str, rev: &str) -> Result<Built> {
    // For a person, the daemon reads it itself: told a derivation, it couldn't check that its
    // paths are its own.
    if let Some(socket) = builder.store().daemon() {
        return crate::daemon::client::build_flake(socket, label, rev, name);
    }
    crate::say!("github:{label} has no nami package file: building its flake (packages.{SYSTEM}.{})", name.unwrap_or("default"));
    let (all, top, closure) = read(builder, name, label, rev)?;
    let outputs = crate::build::drv_outputs(&all[&top])?;
    builder.build_closure(&closure, &format!("github:{label}"))?;
    let o = if outputs.contains_key("bin") { "bin" } else { "out" };
    let paths: Vec<String> = outputs.get(o).or_else(|| outputs.values().next()).into_iter().cloned().collect();
    let name = all[&top]["name"].as_str().map(|n| n.rsplit_once('-').filter(|(_, v)| v.starts_with(|c: char| c.is_ascii_digit())).map_or(n, |(n, _)| n)).unwrap_or("flake").to_string();
    Ok(Built { name, paths })
}

/// Its derivations, the package's own, and what's built or taken from a cache.
type Plan = (BTreeMap<String, Value>, String, Closure);

fn read(builder: &Builder, name: Option<&str>, label: &str, rev: &str) -> Result<Plan> {
    let store = builder.store();
    let mut parts = label.splitn(3, '/');
    let (Some(owner), Some(repo)) = (parts.next(), parts.next()) else { bail!("{label:?} isn't a repository") };
    let at = read_at(store);
    let apart = crate::profile::is_root();
    crate::flake_read::folder(&at, apart).with_context(|| format!("making {}", at.display()))?;
    let request = crate::flake_read::Request {
        owner: owner.to_string(),
        repo: repo.to_string(),
        rev: rev.to_string(),
        dir: parts.next().unwrap_or_default().to_string(),
        name: format!("packages.{SYSTEM}.{}", name.unwrap_or("default")),
        system: SYSTEM.to_string(),
        cache: at,
        archive: std::env::var_os("NAMI_GITHUB_MIRROR").map(|m| Path::new(&m).join(owner).join(repo).join(format!("{rev}.tar.gz"))),
    };
    let mut c = Closure::default();
    let (made, nars) = crate::flake_read::read(&request, apart, &Helping { builder, label }, |made| {
        let sources;
        (c, sources) = closure(builder, &made.derivations, &made.top)?;
        Ok(sources)
    })
    .with_context(|| format!("reading github:{label}'s flake"))?;
    c.srcs = encoded(nars);
    Ok((made.derivations, made.top, c))
}

fn encoded(nars: crate::flake_read::Nars) -> BTreeMap<String, String> {
    nars.into_iter().map(|(n, nar)| (n, base64(&nar))).collect()
}

/// What nami does for the process that reads a flake.
struct Helping<'a> {
    builder: &'a Builder<'a>,
    label: &'a str,
}

impl crate::flake_read::Helps for Helping<'_> {
    fn git(&self) -> Result<std::path::PathBuf> {
        crate::flake_git::program(self.builder.store(), self.builder.index())
    }

    /// Import from derivation: the flake reads a file of a package, which is taken from a binary
    /// cache or built, in nami's sandbox, as the package itself is.
    fn build(&self, made: Made, sources: &mut dyn FnMut(&[String]) -> Result<crate::flake_read::Nars>) -> Result<Output> {
        let store = self.builder.store();
        let drv = made.derivations.get(&made.top).context("the flake doesn't say what it builds")?;
        let name = drv["name"].as_str().unwrap_or(&made.top);
        let output = made.output.as_deref().unwrap_or("out");
        let path = crate::build::drv_outputs(drv)?.remove(output).with_context(|| format!("{name} has no output {output}"))?;
        let mut built = || -> Result<()> {
            if store.is_valid(base_name(&path)) || store.in_a_cache(base_name(&path))? && store.realise(std::slice::from_ref(&path)).is_ok() {
                return Ok(());
            }
            crate::say!("github:{}: its flake reads {name}, which is built first", self.label);
            let (mut c, wanted) = closure(self.builder, &made.derivations, &made.top)?;
            c.srcs = encoded(sources(&wanted)?);
            self.builder.build_closure(&c, name)
        };
        built().with_context(|| format!("{name}, which the flake reads, wasn't built"))?;
        let mut all = BTreeMap::new();
        for base in store.closure(std::slice::from_ref(&path))? {
            let info = store.path_info(&base)?;
            let logical = format!("{STORE_DIR}/{base}");
            let references = info.references.iter().map(|r| format!("{STORE_DIR}/{}", base_name(r))).collect();
            all.insert(logical.clone(), Object { at: store.phys(&logical), nar_hash: info.nar_hash, references });
        }
        Ok(Output { path, closure: all })
    }
}

fn base64(nar: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(nar)
}

/// The walk stops at derivations whose outputs the binary cache has, as closures.py does.
/// Also the sources they take that neither the store nor a cache has.
fn closure(builder: &Builder, all: &BTreeMap<String, Value>, top: &str) -> Result<(Closure, Vec<String>)> {
    let store = builder.store();
    let mut c = Closure { top: top.to_string(), ..Default::default() };
    let mut todo = vec![top.to_string()];
    let mut sources = std::collections::BTreeSet::new();
    while let Some(d) = todo.pop() {
        if c.drvs.contains_key(&d) {
            continue;
        }
        let drv = all.get(&d).with_context(|| format!("the flake names no {d}"))?;
        for s in drv["inputs"]["srcs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(base_name) {
            if !sources.contains(s) && !store.is_valid(s) && !store.in_a_cache(s)? {
                sources.insert(s.to_string());
            }
        }
        for (dep, uses) in drv["inputs"]["drvs"].as_object().into_iter().flatten() {
            let dep = base_name(dep).to_string();
            if c.drvs.contains_key(&dep) || c.cached.contains_key(&dep) {
                continue;
            }
            let outs = crate::build::drv_outputs(all.get(&dep).with_context(|| format!("the flake names no {dep}"))?)?;
            let wanted: Vec<&String> = uses["outputs"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|o| outs.get(o)).collect();
            let mut cached = true;
            for p in &wanted {
                if !store.is_valid(base_name(p)) && !store.in_a_cache(base_name(p))? {
                    cached = false;
                    break;
                }
            }
            if cached {
                c.cached.insert(dep, outs.into_iter().map(|(o, p)| (o, base_name(&p).to_string())).collect());
            } else {
                todo.push(dep);
            }
        }
        c.drvs.insert(d, drv.clone());
    }
    Ok((c, sources.into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_import() {
        assert_eq!(imported("github:numtide/llm-agents.nix#orca").as_deref(), Some("github:numtide/llm-agents.nix/packages/orca"));
        assert_eq!(of_import("github:numtide/llm-agents.nix/packages/orca").as_deref(), Some("github:numtide/llm-agents.nix#orca"));
        for by_address in ["github:ada/tools@v2#greet", "github:ada/tools/sub#greet", "github:ada/tools", "github:ada/tools#a/b", "ripgrep"] {
            assert_eq!(imported(by_address), None, "{by_address}");
        }
        for folder in ["github:ada/tools/examples/packages/x", "github:ada/tools/packages/x@v2", "github:ada/os/gaming.nami"] {
            assert_eq!(of_import(folder), None, "{folder}");
        }
        assert_eq!([name_in_repo("github:ada/tools#greet"), name_in_repo("github:ada/tools/packages/greet"), name_in_repo("github:sharkdp/bat")], [Some("greet"), Some("greet"), None]);
        let has = ["github:ada/tools/packages/greet".to_string()];
        assert!(is_listed(&has, "github:ada/tools#greet") && !is_listed(&has, "github:ada/tools#hi"));
    }

    #[test]
    fn its_name_alone_removes_it() {
        let text = |more: &str| format!("from nixpkgs import git\nfrom github.com/ada/tools import orca\n\nuser ada {{\n\tpackages {{\n\t\tgit\n\t\torca{more}\n\t}}\n}}\n");
        let removed = |t: &str, n: &str| crate::config::remove_package_in(t, n, Path::new("/nowhere")).len();
        assert_eq!([removed(&text(""), "orca"), removed(&text(""), "github:ada/tools#orca"), removed(&text(""), "orc")], [1, 1, 0]);
        // Another package has the name: that one alone.
        assert_eq!(removed(&text("\n\t\tnpm:orca"), "npm:orca"), 1);
    }

    #[test]
    fn a_yes_is_to_a_commit() {
        let c = "a".repeat(40);
        assert_eq!(split_approved(&format!("github:ada/tools#greet#approved={c}")), ("github:ada/tools#greet", Some(c.as_str())));
        assert_eq!(split_approved("github:ada/tools#greet#approved=main").1, None);
        assert_eq!(split_approved(&format!("github:ada/tools/packages/x#approved={c}")).1, None, "a community package's own");
        assert!(may_be("github:ada/tools#greet") && !may_be("github:ada/tools") && !may_be("aur:x"));
    }

    #[test]
    fn a_package_moves_only_to_a_commit_said_yes_to() {
        let store = crate::store::Store::open_direct_readonly(&std::env::temp_dir().join(format!("nami-flake-moves-{}", std::process::id()))).unwrap();
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        let e = "github:ada/moves#greet";
        assert!(!moves(&store, e, Some(&old), false));
        approve(e, &new);
        assert!(moves(&store, e, Some(&old), false) && !moves(&store, e, Some(&new), true));
        assert!(moves(&store, "github:ada/p/packages/x", Some(&old), true), "a community package follows its repo's pin");
    }

    #[test]
    fn gc_empties_what_flakes_were_read_from() {
        let d = std::env::temp_dir().join(format!("nami-flake-clear-{}", std::process::id()));
        let store = crate::store::Store::open_direct_readonly(&d).unwrap();
        assert_eq!(clear(&store), 0);
        let source = read_at(&store).join("nix/store/x-source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("flake.nix"), vec![b'x'; 20_000]).unwrap();
        // (A folder nobody may write to.)
        std::fs::set_permissions(&source, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
        assert!(cached(&store) >= 20_000 && clear(&store) >= 20_000 && !read_at(&store).exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
