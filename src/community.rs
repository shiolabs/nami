//! Community recipes: recipes people publish in their own GitHub repos, found by
//! `nami search` after the catalog's.
//!
//! A public repo with the topic `nami-packages` is listed: each `packages/<name>/` in it
//! (and `examples/packages/<name>/`) whose package.nami.yaml reads, builds and passes its
//! checks.nami.yaml. The list, community.json, is made on GitHub's runners (`nami catalog
//! community`, packaging/community-discover.py) and signed with the catalog's key, so a
//! computer trusts the list as it trusts the catalog. What a recipe does isn't reviewed by
//! anyone: it's labelled Community, and the first install says what it builds, downloads
//! and sets up, and asks.
//!
//! A recipe is installed by its folder's address, `github:owner/repo/packages/<name>`,
//! which a nami file lists like any package; nami pins the repo's commit in nami.lock as
//! it pins a layer (layers.rs), and builds and sets it up as a package folder of your own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::store::Store;

/// `source` of a search result from the list.
pub const SOURCE: &str = "community";
/// The list's file, next to the catalog's channels (menu/).
pub const FILE: &str = "community.json";
const FORMAT: u32 = 1;
/// The list is fetched again after a day.
const FRESH: Duration = Duration::from_secs(24 * 3600);

/// One recipe in the list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Recipe {
    pub name: String,
    pub description: String,
    pub version: String,
    pub address: String,
    pub repo: String,
    pub path: String,
    pub commit: String,
    pub committed: String,
    pub stars: u32,
    pub license: Option<String>,
    /// It builds something of its own (source:, extends:, install:).
    pub builds: bool,
    pub services: Vec<String>,
    /// What it sets up besides its build: services, files, groups...
    pub sets_up: Vec<String>,
    pub downloads: Vec<String>,
    pub forked_from: Option<String>,
    /// How many listed recipes say they're a copy of this one.
    pub forks: u32,
    /// `listed`, or `failed` (with `reason`): only listed ones are shown.
    pub status: String,
    pub reason: Option<String>,
    /// What passed: parses, builds, checks.
    pub tested: Vec<String>,
    /// A catalog package whose icon fits it (the same name); none: a monogram.
    pub icon: Option<String>,
    /// How it's grouped: self-hosting, shell, developer, newer (than the catalog's).
    pub kinds: Vec<String>,
    /// The catalog's version of the same name, when it has one.
    pub catalog_version: Option<String>,
    /// Where it builds, when its source is one for each kind of computer; none: anywhere.
    pub systems: Vec<String>,
    /// Its own files at that commit, to read before installing: package.nami.yaml, checks.nami.yaml.
    pub files: BTreeMap<String, String>,
    /// Those too big to carry ("big.yaml (80 KB, over 64 KB)").
    pub files_left_out: Vec<String>,
    /// What it does besides installing its program, installed for everyone (crate::effects).
    pub effects: Vec<crate::effects::Effect>,
    /// Their compact tags: service, system files, shell init, builds.
    pub effect_tags: Vec<String>,
}

impl Recipe {
    pub fn listed(&self) -> bool {
        self.status == "listed"
    }

    /// Where it's shown on GitHub, at the commit the list tested.
    pub fn page(&self) -> String {
        format!("https://github.com/{}/tree/{}/{}", self.repo, if self.commit.is_empty() { "HEAD" } else { &self.commit }, self.path)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct List {
    pub format: u32,
    #[serde(default)]
    pub made: String,
    #[serde(default)]
    pub recipes: Vec<Recipe>,
}

impl List {
    pub fn find(&self, address: &str) -> Option<&Recipe> {
        let want = without_ref(address);
        self.recipes.iter().find(|r| r.listed() && without_ref(&r.address) == want)
    }
}

/// What a search result from the list says beyond a catalog package's (`nami search --json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Listing {
    pub repo: String,
    pub path: String,
    pub commit: String,
    pub committed: String,
    pub stars: u32,
    pub builds: bool,
    pub services: Vec<String>,
    pub sets_up: Vec<String>,
    pub downloads: Vec<String>,
    pub forked_from: Option<String>,
    pub forks: u32,
    pub tested: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub catalog_version: Option<String>,
    #[serde(default)]
    pub systems: Vec<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub files_left_out: Vec<String>,
    #[serde(default)]
    pub effects: Vec<crate::effects::Effect>,
    #[serde(default)]
    pub effect_tags: Vec<String>,
}

pub fn without_ref(address: &str) -> &str {
    let a = address.split('#').next().unwrap_or(address);
    match a.rfind('@') {
        Some(i) if i > a.find(':').unwrap_or(0) => &a[..i],
        _ => a,
    }
}

/// How an install carries the commit whose effects were shown and said yes to, from the
/// question to the install (which may run in nami's daemon): `<address>#approved=<commit>`.
const APPROVED: &str = "#approved=";

/// `address` as said yes to at `commit`.
pub fn approved(address: &str, commit: &str) -> String {
    format!("{address}{APPROVED}{commit}")
}

/// The address, and the commit said yes to if it carries one.
pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, c)) if c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()) && is_recipe_address(a) => (a, Some(c)),
        _ => (p, None),
    }
}

/// A recipe folder in a GitHub repo: `github:owner/repo/[.../]packages/<name>[@ref]`.
pub fn is_recipe_address(entry: &str) -> bool {
    if !entry.starts_with("github:") || crate::oldnames::extension_end(entry).is_some() {
        return false;
    }
    let Ok(r) = crate::gitref::parse(entry, crate::gitref::Use::Repo) else { return false };
    let parts: Vec<&str> = r.path.split('/').collect();
    r.name.is_none() && parts.len() >= 2 && parts[parts.len() - 2] == crate::config::PACKAGES_DIR
}

/// `github:ada/recipes/packages/fzf` -> fzf.
pub fn folder_name(address: &str) -> Option<String> {
    let r = crate::gitref::parse(address, crate::gitref::Use::Repo).ok()?;
    r.path.rsplit('/').next().filter(|n| !n.is_empty()).map(String::from)
}

/// `github:ada/recipes/packages/fzf` -> (ada/recipes, packages/fzf).
pub fn repo_and_path(address: &str) -> Option<(String, String)> {
    let r = crate::gitref::parse(address, crate::gitref::Use::Repo).ok()?;
    match &r.repo {
        crate::gitref::Repo::GitHub { owner, repo } => Some((format!("{owner}/{repo}"), r.path.clone())),
        _ => None,
    }
}

// ---- Recipe folders a file lists ----

/// The recipe folders read in this run, by address: where their files are and the commit
/// they're pinned at (nami.lock's `layers:`), for the build to use the same.
static FETCHED: std::sync::Mutex<BTreeMap<String, (PathBuf, String)>> = std::sync::Mutex::new(BTreeMap::new());

pub fn remember(address: &str, dir: &Path, rev: &str) {
    FETCHED.lock().unwrap().insert(address.to_string(), (dir.to_path_buf(), rev.to_string()));
}

pub fn fetched(address: &str) -> Option<(PathBuf, String)> {
    FETCHED.lock().unwrap().get(address).cloned()
}

// ---- The list on this computer ----

/// Where the list comes from: NAMI_COMMUNITY_INDEX (a file or URL), else beside the
/// catalog's channel (`https://namios.dev/menu/community.json`).
pub fn url(store: &Store) -> Option<String> {
    if let Ok(u) = std::env::var("NAMI_COMMUNITY_INDEX") {
        return Some(u).filter(|u| !u.is_empty());
    }
    let source = std::fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source")).ok()?;
    let source = source.trim();
    let name = source.rsplit('/').next()?;
    // A catalog given as a file of its own has no channel folder beside it.
    if name.ends_with(".json") || name.ends_with(".xz") {
        return None;
    }
    let dir = source.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
    Some(format!("{dir}/{FILE}"))
}

fn cache_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("nami").join(FILE))
}

fn read(store: &Store, from: &str) -> Result<Option<Vec<u8>>> {
    if from.starts_with("https://") || from.starts_with("http://") {
        let mut data = Vec::new();
        match store.http().get(from).call() {
            Ok(r) => std::io::Read::read_to_end(&mut r.into_reader(), &mut data)?,
            Err(crate::net::Error::Status(404, _)) => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("fetching {from}")),
        };
        return Ok(Some(data));
    }
    match std::fs::read(from) {
        Ok(d) => Ok(Some(d)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {from}")),
    }
}

/// The list's JSON, if its signature is by a key this computer trusts catalogs from.
pub fn verified(store: &Store, data: &[u8], sig: &[u8]) -> Result<List> {
    crate::catalog::CatalogKeys::of(store).verify(data, &String::from_utf8_lossy(sig)).context("the community list's signature")?;
    let list: List = serde_json::from_slice(data).context("reading the community list")?;
    anyhow::ensure!(list.format == FORMAT, "the community list is in a newer format ({}); a newer nami reads it", list.format);
    Ok(list)
}

/// The list, fetched once a day and checked each time it's read. None: there's none
/// (offline and never fetched, or no catalog yet), said once on stderr when it's wrong.
pub fn load(store: &Store) -> Option<List> {
    let from = url(store)?;
    let cache = cache_file();
    let fresh = cache.as_ref().and_then(|c| std::fs::metadata(c).ok()?.modified().ok()?.elapsed().ok()).is_some_and(|age| age < FRESH);
    // A list given as a file is read as it is, never kept.
    let local = !(from.starts_with("https://") || from.starts_with("http://"));
    if !local
        && fresh
        && let Some(c) = &cache
        && let (Ok(d), Ok(s)) = (std::fs::read(c), std::fs::read(sig_of(c)))
        && let Ok(l) = verified(store, &d, &s)
    {
        return Some(l);
    }
    let fetched = (|| -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        let Some(data) = read(store, &from)? else { return Ok(None) };
        let sig = read(store, &format!("{from}.sig"))?.ok_or_else(|| anyhow!("{from} isn't signed"))?;
        Ok(Some((data, sig)))
    })();
    match fetched {
        Ok(Some((data, sig))) => match verified(store, &data, &sig).and_then(|list| if local { Ok(list) } else { not_older(cache.as_deref(), list) }) {
            Ok(list) => {
                if !local && let Some(c) = &cache {
                    keep(c, &data, &sig);
                    note_made(c, &list);
                }
                Some(list)
            }
            Err(e) => {
                // The list kept here, when it's the newer one.
                let kept = cache.as_ref().and_then(|c| verified(store, &std::fs::read(c).ok()?, &std::fs::read(sig_of(c)).ok()?).ok());
                let said = if kept.is_some() { "Community packages not updated" } else { "Community packages left out" };
                eprintln!("{}", crate::style::err().dim(&format!("{said}: {e:#}")));
                kept
            }
        },
        Ok(None) => None,
        // Offline: the one kept, however old.
        Err(_) => {
            let c = cache?;
            verified(store, &std::fs::read(&c).ok()?, &std::fs::read(sig_of(&c)).ok()?).ok()
        }
    }
}

/// Beside the kept list: when the newest list taken here was made.
fn made_of(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.made", p.display()))
}

/// A list made before the newest one taken here isn't taken (a mirror or a cache in between
/// serving an old one, bringing back packages taken off it); nor one that doesn't say when
/// it was made, once one here has. `made` is UTC, `YYYY-MM-DDTHH:MM:SSZ`, so it sorts as text.
fn not_older(cache: Option<&Path>, list: List) -> Result<List> {
    let Some(had) = cache.and_then(|c| std::fs::read_to_string(made_of(c)).ok()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) else {
        return Ok(list);
    };
    if list.made.is_empty() {
        bail!("the community list doesn't say when it was made, though the one here does ({had}); the one here stays");
    }
    if list.made < had {
        bail!("the community list served was made {}, before the one here ({had}); the one here stays", list.made);
    }
    Ok(list)
}

fn note_made(cache: &Path, list: &List) {
    let had = std::fs::read_to_string(made_of(cache)).unwrap_or_default();
    if !list.made.is_empty() && list.made.as_str() > had.trim() {
        let _ = crate::store::write_atomic(&made_of(cache), format!("{}\n", list.made).as_bytes());
    }
}

fn sig_of(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.sig", p.display()))
}

fn keep(file: &Path, data: &[u8], sig: &[u8]) {
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = crate::store::write_atomic(file, data);
    let _ = crate::store::write_atomic(&sig_of(file), sig);
}

// ---- Search ----

/// The listed recipes for `q`, best first: by name, then in the description; more stars
/// first among equals. A copy whose original is in the results is left out (the original
/// says how many copies it has). An empty `q` finds none: the catalog's apps come first.
pub fn search<'a>(list: &'a List, q: &str, limit: usize) -> Vec<&'a Recipe> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut found: Vec<(u8, &Recipe)> = list
        .recipes
        .iter()
        .filter(|r| r.listed())
        .filter_map(|r| {
            let name = r.name.to_lowercase();
            let text = format!("{name} {} {}", r.description.to_lowercase(), r.repo.to_lowercase());
            if !words.iter().all(|w| text.contains(w)) {
                return None;
            }
            let rank = if name == q {
                0
            } else if name.starts_with(&q) {
                1
            } else if name.contains(&q) {
                2
            } else {
                3
            };
            Some((rank, r))
        })
        .collect();
    found.sort_by(|(a, x), (b, y)| a.cmp(b).then(y.stars.cmp(&x.stars)).then(x.address.cmp(&y.address)));
    let shown: BTreeSet<String> = found.iter().map(|(_, r)| without_ref(&r.address).to_string()).collect();
    found
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| r.forked_from.as_deref().is_none_or(|f| !shown.contains(without_ref(f))))
        .take(limit)
        .collect()
}

/// Every listed recipe, most stars first, copies under their originals (`nami search --community`).
pub fn all(list: &List) -> Vec<&Recipe> {
    let listed: BTreeSet<&str> = list.recipes.iter().filter(|r| r.listed()).map(|r| without_ref(&r.address)).collect();
    let mut out: Vec<&Recipe> = list.recipes.iter().filter(|r| r.listed() && r.forked_from.as_deref().is_none_or(|f| !listed.contains(without_ref(f)))).collect();
    out.sort_by(|a, b| b.stars.cmp(&a.stars).then(a.name.cmp(&b.name)));
    out
}

/// The version it installs: one that only sets up the catalog's program has the catalog's here,
/// not the one it had when the list was made.
fn version_now(r: &Recipe, index: Option<&crate::index::Index>) -> String {
    let catalogs = !r.builds && r.catalog_version.as_deref() == Some(r.version.as_str()) && !r.effects.iter().any(|e| matches!(e, crate::effects::Effect::Program { .. }));
    catalogs
        .then(|| index?.get(&r.name).ok().map(|p| crate::query::version_of(&p.name)))
        .flatten()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| r.version.clone())
}

pub fn item(r: &Recipe, installed: bool, index: Option<&crate::index::Index>) -> crate::query::Item {
    crate::query::Item {
        attr: r.address.clone(),
        name: r.name.clone(),
        version: version_now(r, index),
        description: Some(r.description.clone()).filter(|d| !d.is_empty()),
        homepage: Some(r.page()),
        license: r.license.clone(),
        app: false,
        installed,
        program: None,
        icon: r.icon.as_deref().and_then(|i| index?.icon(i)).map(|p| p.display().to_string()),
        unfree: false,
        builds_here: r.builds,
        publisher: Some(r.repo.clone()),
        title: None,
        summary: None,
        about: None,
        categories: Vec::new(),
        screenshots: Vec::new(),
        popularity: None,
        desktop: Vec::new(),
        source: Some(SOURCE.into()),
        unavailable: None,
        community: Some(Listing {
            repo: r.repo.clone(),
            path: r.path.clone(),
            commit: r.commit.clone(),
            committed: r.committed.clone(),
            stars: r.stars,
            builds: r.builds,
            services: r.services.clone(),
            sets_up: r.sets_up.clone(),
            downloads: r.downloads.clone(),
            forked_from: r.forked_from.clone(),
            forks: r.forks,
            tested: r.tested.clone(),
            icon: r.icon.clone(),
            kinds: r.kinds.clone(),
            catalog_version: r.catalog_version.clone(),
            systems: r.systems.clone(),
            files: r.files.clone(),
            files_left_out: r.files_left_out.clone(),
            effects: r.effects.clone(),
            effect_tags: r.effect_tags.clone(),
        }),
        effects: r.effects.clone(),
        // (By this nami's own rules: the list may be made by an older one.)
        effect_tags: crate::effects::tags(&r.effects),
        also: Vec::new(), same: Vec::new(),
    }
}

/// `nami search`: the list's recipes for `q`, after the catalog's results.
pub fn add_to_search(store: &Store, index: Option<&crate::index::Index>, items: &mut Vec<crate::query::Item>, q: &str, limit: usize, listed: &[String]) {
    add(store, index, items, q, limit, listed, false)
}

/// Only community recipes: those for `q`, or every one (an empty `q`).
pub fn only(store: &Store, index: Option<&crate::index::Index>, q: &str, listed: &[String]) -> Vec<crate::query::Item> {
    let mut items = Vec::new();
    add(store, index, &mut items, q, usize::MAX, listed, true);
    items
}

fn add(store: &Store, index: Option<&crate::index::Index>, items: &mut Vec<crate::query::Item>, q: &str, limit: usize, listed: &[String], every: bool) {
    if q.trim().is_empty() && !every {
        return;
    }
    let Some(list) = load(store) else { return };
    let found = if q.trim().is_empty() { all(&list) } else { search(&list, q, limit) };
    for r in found {
        let installed = listed.iter().any(|l| without_ref(l) == without_ref(&r.address));
        items.push(item(r, installed, index));
    }
}

// ---- What a recipe does, before it's installed ----

/// What a recipe folder builds, downloads and sets up (`nami recipe show`, the question
/// before an install).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Shown {
    pub address: String,
    pub repo: String,
    pub commit: String,
    pub name: String,
    pub version: String,
    /// In the community list, tested at this commit (false: a repo nobody listed, or another commit).
    pub listed: bool,
    /// The commit the community list tested, when it's another than this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tested_commit: Option<String>,
    pub builds: bool,
    pub build_system: Option<String>,
    pub downloads: Vec<String>,
    pub deps: Vec<String>,
    pub services: Vec<String>,
    pub files: Vec<String>,
    pub groups: Vec<String>,
    /// Its other setup keys (users, boot, settings...).
    pub other: Vec<String>,
    /// It goes in system.nami.yaml: what it sets up is everyone's, and its services run as root.
    pub as_root: bool,
    pub file: String,
    pub forked_from: Option<String>,
    /// Where it builds, when its source is one for each kind of computer.
    pub systems: Vec<String>,
    /// The catalog's package it rebuilds with changes (`extends:`).
    pub extends: Option<String>,
    /// Its own files, to read: package.nami.yaml, checks.nami.yaml (`files` is what it writes).
    pub recipe_files: BTreeMap<String, String>,
    /// The same: its own files, by the name people read (the package file).
    pub package_files: BTreeMap<String, String>,
    pub files_left_out: Vec<String>,
    /// What it does besides installing its program, here (crate::effects).
    pub effects: Vec<crate::effects::Effect>,
    pub effect_tags: Vec<String>,
    /// The packages it lists by path or address, and theirs in turn, each with what it does:
    /// installing it sets them up too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub includes: Vec<Included>,
    /// An AUR package's: what a yes to exactly this says (`aur:x#approved=<commit>[-<digest>]`),
    /// for `nami install --yes`. Settings installs at it, so what's built is what was shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved: Option<String>,
    /// The same program, already in your files from another source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub have: Option<Have>,
    /// Files of your own (or the computer's) that its files take the place of: each is kept
    /// beside it as `<file>.nami-backup`, and comes back when the package goes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
}

/// The program of a community package, listed already from another source.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Have {
    /// As your file has it: `atuin`, `nixpkgs:atuin`, `cask:atuin`.
    pub entry: String,
    /// "nixpkgs", "Homebrew" or "the AUR".
    pub from: String,
    /// It sets up the very program you have; false: its own, installed beside yours, is the one
    /// that starts.
    pub same: bool,
}

/// What of `listed` (a file's packages) is the program `s` installs, from another source.
pub fn have(s: &Shown, listed: &[String]) -> Option<Have> {
    let name = folder_name(&s.address)?;
    listed.iter().find_map(|l| {
        let entry = crate::index::split_version(l).0;
        let (from, theirs) = match entry.split_once(':') {
            None => ("nixpkgs", entry),
            Some(("nixpkgs", n)) => ("nixpkgs", n),
            Some(("cask" | "formula", n)) => ("Homebrew", n),
            Some(("aur", n)) => ("the AUR", n),
            _ => return None,
        };
        (theirs == name).then(|| Have { entry: entry.to_string(), from: from.to_string(), same: from == "nixpkgs" && !s.builds })
    })
}

/// The files `effects` write that are somebody's own now: in your home, or for
/// system.nami.yaml in /etc.
fn replaces(store: &Store, effects: &[crate::effects::Effect], system: bool) -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut out: Vec<String> = Vec::new();
    for e in effects {
        // (`format`: a file its program reads, written only once your file sets something in it.)
        let crate::effects::Effect::File { path, format: None, .. } = e else { continue };
        let own = match path.strip_prefix("~/") {
            Some(rel) => !system && home.as_deref().is_some_and(|h| crate::home::is_own(h, rel)),
            None => system && crate::etc::is_own(store.root(), &store.var_dir(), path),
        };
        if own && !out.contains(path) {
            out.push(path.clone());
        }
    }
    out
}

/// A package another lists, and what it does here.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Included {
    pub address: String,
    pub effects: Vec<crate::effects::Effect>,
}

/// The most of one file a recipe's entry carries.
pub const FILE_CAP: usize = 64 * 1024;

/// A recipe's own files, as people read them before installing it: each up to FILE_CAP.
pub fn own_files(dir: &Path) -> (BTreeMap<String, String>, Vec<String>) {
    let mut files = BTreeMap::new();
    let mut left = Vec::new();
    for name in [crate::build::RECIPE_FILE, "checks.nami.yaml"] {
        let path = crate::oldnames::find_in(dir, name);
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if text.len() > FILE_CAP {
            left.push(format!("{name} ({} KB, over {} KB)", text.len().div_ceil(1024), FILE_CAP / 1024));
        } else {
            files.insert(name.to_string(), text);
        }
    }
    (files, left)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Sequence(s)) => s
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.clone()),
                Value::Mapping(m) => m.keys().next().and_then(Value::as_str).map(String::from),
                _ => None,
            })
            .collect(),
        Some(Value::Mapping(m)) => m.keys().filter_map(Value::as_str).map(String::from).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// The URLs a `source:` downloads on this kind of computer.
pub fn source_urls_here(v: Option<&Value>, out: &mut Vec<String>) {
    source_urls(v, out)
}

fn source_urls(v: Option<&Value>, out: &mut Vec<String>) {
    match v {
        Some(Value::Mapping(m)) => {
            if let Some(u) = m.get("url").and_then(Value::as_str) {
                out.push(u.to_string());
            } else if let Some(repo) = m.get("github").and_then(Value::as_str) {
                // `version: latest`: a file of each newest release, as it's published.
                out.push(format!("https://github.com/{repo}/releases: the newest release's {}", m.get("asset").and_then(Value::as_str).unwrap_or("file")));
            } else {
                // One for each kind of computer: this one's, what it downloads here.
                if let Some(s) = m.get(crate::index::SYSTEM) {
                    source_urls(Some(s), out);
                }
            }
        }
        Some(Value::Sequence(s)) => s.iter().for_each(|x| source_urls(Some(x), out)),
        _ => {}
    }
}

/// The first lines of comments at its top: what its author says it is.
pub fn top_comment(text: &str) -> String {
    let mut out = Vec::new();
    for l in text.lines() {
        match l.trim_start().strip_prefix('#') {
            Some(c) if !c.trim().is_empty() => out.push(c.trim().to_string()),
            Some(_) if out.is_empty() => {}
            _ => break,
        }
    }
    let line = out.join(" ");
    // A sentence or two.
    let mut cut = line.char_indices().find(|(i, c)| *i > 40 && *c == '.' ).map(|(i, _)| i + 1).unwrap_or(line.len());
    if cut > 200 {
        cut = line.char_indices().take_while(|(i, _)| *i < 197).last().map(|(i, c)| i + c.len_utf8()).unwrap_or(0);
        return format!("{}…", line[..cut].trim_end());
    }
    line[..cut].to_string()
}

/// What the package.nami.yaml in `dir` does. Doesn't fetch anything.
pub fn read_folder(dir: &Path) -> Result<Shown> {
    let file = crate::oldnames::find_in(dir, crate::build::RECIPE_FILE);
    let text = std::fs::read_to_string(&file).with_context(|| format!("no package file at {}", dir.display()))?;
    let value: Value = crate::yaml_text::from_str(&text).with_context(|| format!("in {}", file.display()))?;
    let (build, setup) = crate::build::split_package(&text).with_context(|| format!("in {}", file.display()))?;
    let get = |k: &str| value.get(k);
    let mut downloads = Vec::new();
    source_urls(get("source"), &mut downloads);
    for b in get("bundle").and_then(Value::as_sequence).into_iter().flatten() {
        source_urls(Some(b), &mut downloads);
    }
    downloads.dedup();
    let mut deps = Vec::new();
    for k in ["deps", "build-deps", "runtime-deps"] {
        deps.extend(strings(get(k)));
    }
    if let Some(e) = get("extends").and_then(Value::as_str) {
        deps.insert(0, e.to_string());
    }
    let known = ["services", "files", "groups"];
    let other: Vec<String> = setup.keys().filter_map(Value::as_str).filter(|k| !known.contains(k) && *k != "name").map(String::from).collect();
    Ok(Shown {
        name: get("name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()),
        version: get("version").map(|v| match v {
            Value::String(s) => s.clone(),
            other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
        }).unwrap_or_default(),
        builds: build.is_some(),
        build_system: get("build-system").and_then(Value::as_str).map(String::from),
        downloads,
        deps,
        services: strings(setup.get("services")),
        files: strings(setup.get("files")),
        groups: strings(setup.get("groups")),
        other,
        forked_from: get(crate::build::FORKED_FROM).and_then(Value::as_str).map(String::from),
        extends: get("extends").and_then(Value::as_str).map(String::from),
        recipe_files: own_files(dir).0,
        package_files: own_files(dir).0,
        files_left_out: own_files(dir).1,
        systems: get("source")
            .and_then(Value::as_mapping)
            .filter(|m| !m.contains_key("url") && !m.contains_key("path"))
            .map(|m| m.keys().filter_map(Value::as_str).filter(|k| crate::build::SYSTEMS.contains(k)).map(String::from).collect())
            .unwrap_or_default(),
        ..Default::default()
    })
}

/// The recipe at `address`, at its newest commit (or the one it names): fetched as `nami
/// install` will, and read. `system`: for system.nami.yaml.
pub fn show(store: &Store, address: &str, system: bool) -> Result<Shown> {
    show_at(store, address, system, None)
}

/// The same, at `commit` when given: the one its repo is pinned at, or the one said yes to.
pub fn show_at(store: &Store, address: &str, system: bool, commit: Option<&str>) -> Result<Shown> {
    show_once(store, address, system, commit, &mut std::collections::BTreeSet::new())
}

fn show_once(store: &Store, address: &str, system: bool, commit: Option<&str>, seen: &mut std::collections::BTreeSet<String>) -> Result<Shown> {
    seen.insert(without_ref(address).to_string());
    anyhow::ensure!(is_recipe_address(address), "{address}: a community package is written github:owner/repo/packages/<name>");
    let (repo, path) = repo_and_path(address).ok_or_else(|| anyhow!("{address}: not a GitHub repo's folder"))?;
    let at = match commit {
        Some(c) => format!("@{c}"),
        None => crate::gitref::parse(address, crate::gitref::Use::Repo)?.git_ref.map(|r| format!("@{r}")).unwrap_or_default(),
    };
    let (dir, sha, _) = crate::project::fetch_github(store, &format!("{repo}/{path}{at}"))?;
    let mut shown = read_folder(&dir).map_err(|e| anyhow!("{address}: {e:#}"))?;
    shown.address = address.to_string();
    shown.repo = repo;
    anyhow::ensure!(commit.is_none_or(|c| c.eq_ignore_ascii_case(&sha)), "{address}: GitHub gave commit {sha}, not {}", commit.unwrap_or_default());
    shown.commit = sha;
    // Tested is said only of the commit the list tested.
    let tested = load(store).and_then(|l| l.find(address).map(|r| r.commit.clone()));
    shown.listed = tested.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&shown.commit));
    shown.tested_commit = tested.filter(|c| !shown.listed && !c.is_empty());
    if shown.version.is_empty()
        && let Some(e) = &shown.extends
        && let Some(p) = crate::index::Index::load(store).ok().and_then(|i| i.get(e).ok().map(|p| p.name.clone()))
    {
        shown.version = crate::query::version_of(&p);
    }
    shown.as_root = system;
    let text = std::fs::read_to_string(crate::oldnames::find_in(&dir, crate::build::RECIPE_FILE)).unwrap_or_default();
    let scope = if system { crate::effects::Scope::System } else { crate::effects::Scope::User };
    let mut effects = crate::effects::of_text(&text, scope, crate::index::MAC);
    crate::effects::resolve_programs(&mut effects, crate::index::Index::load(store).ok().as_ref());
    effects.push(crate::effects::Effect::Source { address: address.to_string(), commit: shown.commit.clone(), reviewed: false });
    let systemd = !matches!(crate::services::backend(store.root()), crate::services::Backend::Unsupported(_));
    shown.effects = crate::effects::here(effects, crate::nami_os::here(), systemd);
    // The packages it lists, by path in its repo or by address: what they do is said too.
    let root = dir.ancestors().nth(path.split('/').filter(|c| !c.is_empty()).count()).unwrap_or(&dir).to_path_buf();
    let index = crate::index::Index::load(store).ok();
    let here = |text: &str| {
        let mut e = crate::effects::of_text(text, scope, crate::index::MAC);
        crate::effects::resolve_programs(&mut e, index.as_ref());
        crate::effects::here(e, crate::nami_os::here(), systemd)
    };
    shown.includes = included(&mut |entry| show_once(store, entry, system, None, seen).map(|s| (s.effects, s.includes)), &here, without_ref(address), &dir, &root, &text)?;
    let all: Vec<crate::effects::Effect> = shown.effects.iter().chain(shown.includes.iter().flat_map(|i| &i.effects)).cloned().collect();
    shown.effect_tags = crate::effects::tags(&all);
    shown.replaces = replaces(store, &all, system);
    shown.file = if system { crate::config::SYSTEM_FILE.into() } else { crate::config::USER_FILE.into() };
    Ok(shown)
}

/// The packages the package file `text` (at `address`, in `dir` of the repo at `root`) lists
/// by path or address, and theirs in turn, each once, with what each does (`effects_of` its
/// text). `remote`: another repo's package, read with what it lists. A path out of the repo is
/// refused, as `nami apply` refuses it.
fn included(
    remote: &mut dyn FnMut(&str) -> Result<(Vec<crate::effects::Effect>, Vec<Included>)>,
    effects_of: &dyn Fn(&str) -> Vec<crate::effects::Effect>,
    address: &str,
    dir: &Path,
    root: &Path,
    text: &str,
) -> Result<Vec<Included>> {
    let mut out: Vec<Included> = Vec::new();
    let mut seen = std::collections::BTreeSet::from([address.to_string()]);
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut todo = vec![(address.to_string(), dir.to_path_buf(), text.to_string())];
    while let Some((at, folder, text)) = todo.pop() {
        for entry in listed_packages(&text) {
            if crate::build::Builder::is_recipe(&entry) {
                let real = folder.join(&entry).canonicalize().map_err(|_| anyhow!("{at}: lists {entry}, which isn't in its repo"))?;
                anyhow::ensure!(real.starts_with(&root), "{at}: lists {entry}: a package from a repo lists the packages of that repo by path, others by address");
                let name = joined(&at, &entry);
                if !seen.insert(name.clone()) {
                    continue;
                }
                let theirs = std::fs::read_to_string(crate::oldnames::find_in(&real, crate::build::RECIPE_FILE)).map_err(|_| anyhow!("{at}: lists {entry}, which has no package file"))?;
                let mut effects = effects_of(&theirs);
                // A setup key no effect says is said anyway, as for the package itself.
                let (_, setup) = crate::build::split_package(&theirs).map_err(|e| anyhow!("{name}: {e}"))?;
                for k in setup.keys().filter_map(Value::as_str).filter(|k| !["services", "files", "groups", "name"].contains(k)) {
                    if !effects.iter().any(|e| crate::effects::key_of(e) == Some(k)) {
                        effects.push(crate::effects::Effect::Setting { key: k.to_string(), text: format!("also sets {k}: (read it in its {})", crate::build::RECIPE_FILE) });
                    }
                }
                out.push(Included { address: name.clone(), effects });
                todo.push((name, real, theirs));
            } else if is_recipe_address(&entry) && seen.insert(without_ref(&entry).to_string()) {
                let (effects, more) = remote(&entry)?;
                out.push(Included { address: entry.clone(), effects });
                out.extend(more.into_iter().filter(|i| seen.insert(without_ref(&i.address).to_string())));
            }
        }
    }
    Ok(out)
}

/// The entries of a package file's `packages:`, as written (`- name: {...}` by its name).
fn listed_packages(text: &str) -> Vec<String> {
    let Ok(v): Result<Value, _> = crate::yaml_text::from_str(text) else { return Vec::new() };
    strings(v.get("packages"))
}

/// `github:ada/x/packages/stack` and `../web`: `github:ada/x/packages/web`.
pub fn joined(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').collect();
    for c in rel.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    parts.join("/")
}

/// What a catalog package (or a package folder of your own) does here, for `nami package show <name>`.
pub fn show_catalog(store: &Store, name: &str, system: bool) -> Result<Shown> {
    let index = crate::index::Index::load(store).ok();
    let base = crate::index::split_version(name).0;
    let pkg = index.as_ref().and_then(|i| i.get(base).ok());
    let text = crate::new::package_text(base);
    anyhow::ensure!(pkg.is_some() || text.is_some(), "no package in the catalog is called {base}");
    let effects = if system || crate::nami_os::here() { crate::effects::of_catalog(base) } else { Vec::new() };
    let (files, left): (BTreeMap<String, String>, Vec<String>) = text.map(|t| ([(crate::build::RECIPE_FILE.to_string(), t.to_string())].into_iter().collect(), Vec::new())).unwrap_or_default();
    Ok(Shown {
        address: base.to_string(),
        name: base.to_string(),
        version: pkg.map(|p| crate::query::version_of(&p.name)).unwrap_or_default(),
        listed: true,
        as_root: system,
        file: if system { crate::config::SYSTEM_FILE.into() } else { crate::config::USER_FILE.into() },
        effect_tags: crate::effects::tags(&effects),
        effects,
        recipe_files: files.clone(),
        package_files: files,
        files_left_out: left,
        ..Default::default()
    })
}

/// The question before an install, in words.
/// What a package does, in words (`nami package show`, the question before an install,
/// `nami info`): what it is and who vouches for it, then each effect, exactly.
pub fn said(s: &Shown, paint: crate::style::Paint) -> String {
    let p = paint;
    let mut out = String::new();
    let what = if s.version.is_empty() { s.name.clone() } else { format!("{} {}", s.name, s.version) };
    let folder = folder_name(&s.address).unwrap_or_else(|| s.name.clone());
    if s.repo.is_empty() {
        out += &format!("{} {}\n", p.bold(&folder), p.dim(&what));
    } else {
        out += &format!("{} {}\n", p.bold(&folder), p.dim(&format!("· community package from {}", s.repo)));
        let trust = match &s.tested_commit {
            _ if s.listed => "Tested automatically, not reviewed by nami.".to_string(),
            Some(c) => format!("The community list tested commit {}, not this one: nobody has tested this commit.", &c[..c.len().min(7)]),
            None => "Not in nami's catalog or the community list: nobody has tested it.".to_string(),
        };
        out += &format!("{}\n", p.dim(&trust));
    }
    // A setup key no effect says is said anyway: nothing it sets up goes unsaid.
    let unsaid: Vec<&String> = s.other.iter().filter(|k| !s.effects.iter().any(|e| crate::effects::key_of(e) == Some(k.as_str()))).collect();
    if s.effects.is_empty() && unsaid.is_empty() && s.includes.iter().all(|i| i.effects.is_empty()) {
        out += "Installs its program, and nothing else.\n";
    } else {
        out += &format!("{}\n", p.bold("Effects"));
        for e in &s.effects {
            out += &format!("  {}\n", crate::effects::line(e));
        }
        for k in unsaid {
            out += &format!("  also sets {k}: (read it in its {})\n", crate::build::RECIPE_FILE);
        }
        // What the packages it lists do, each under its address.
        for i in &s.includes {
            out += &format!("  {}, which it lists:\n", i.address);
            if i.effects.is_empty() {
                out += "    installs its program, and nothing else\n";
            }
            for e in &i.effects {
                out += &format!("    {}\n", crate::effects::line(e));
            }
        }
    }
    if let Some(h) = &s.have {
        out += &if h.same {
            format!("You have {folder} from {}. This keeps it and adds the setup above.\n", h.from)
        } else {
            format!("You have {folder} from {}. Both stay installed, and this one is the one that starts.\n", h.from)
        };
    }
    for f in &s.replaces {
        out += &format!("Replaces your {f}. Yours is kept as {f}.nami-backup and comes back when you remove this package.\n");
    }
    if !s.file.is_empty() {
        out += &format!("{}\n", p.dim(&format!("Goes into {}{}", s.file, if s.as_root { ", for everyone on this computer" } else { "" })));
    }
    out
}

// ---- Making the list (on GitHub's runners) ----

/// A repo the discovery found (packaging/community-discover.py's repos.json).
#[derive(Debug, Clone, Deserialize)]
pub struct Found {
    pub repo: String,
    pub commit: String,
    #[serde(default)]
    pub committed: String,
    #[serde(default)]
    pub stars: u32,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Its files at that commit; none: unchanged since the list before, whose entries stay.
    #[serde(default)]
    pub dir: Option<PathBuf>,
}

/// The recipe folders in a repo: packages/<name>/ and examples/packages/<name>/.
pub fn folders(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for base in ["packages", "examples/packages"] {
        let Ok(dir) = std::fs::read_dir(root.join(base)) else { continue };
        let mut names: Vec<String> = dir
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(String::from))
            .filter(|n| crate::gitref::name_ok(n) && crate::oldnames::find_in(&root.join(base).join(n), crate::build::RECIPE_FILE).is_file())
            .collect();
        names.sort();
        out.extend(names.into_iter().map(|n| format!("{base}/{n}")));
    }
    out
}

/// What testing one recipe found: what passed, and why it isn't listed.
pub struct Tested {
    pub passed: Vec<String>,
    pub failed: Option<String>,
}

/// How a recipe is tested. `build`: None reads it only (unit tests); Some builds what it
/// builds with that builder and runs its checks.
pub fn test_folder(dir: &Path, index: Option<&crate::index::Index>, build: Option<&crate::build::Builder>) -> Tested {
    let mut passed = Vec::new();
    let file = crate::oldnames::find_in(dir, crate::build::RECIPE_FILE);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let problems: Vec<String> = crate::cmd::apply::check_text(&file, &text, Some(dir.to_path_buf()), index)
        .into_iter()
        .filter(|d| d.severity == crate::config::Severity::Error)
        // A recipe with a person's keys (shell lines, aliases, files in ~/) is listed in a
        // user.nami.yaml, and reads there; on its own, the file is read as the computer's.
        .filter(|d| !d.message.contains("is a person's, in their") && !d.message.contains("(a person's own: ~/"))
        .map(|d| if d.line > 0 { format!("line {}: {}", d.line, d.message) } else { d.message })
        .collect();
    if let Some(p) = problems.first() {
        return Tested { passed, failed: Some(format!("doesn't read: {p}")) };
    }
    let shown = match read_folder(dir) {
        Ok(s) => s,
        Err(e) => return Tested { passed, failed: Some(format!("doesn't read: {e:#}")) },
    };
    passed.push("parses".into());
    let Some(builder) = build else { return Tested { passed, failed: None } };
    let mut built = Vec::new();
    if shown.builds {
        match builder.build(dir) {
            Ok(b) => {
                passed.push("builds".into());
                built.extend(b.outputs.values().cloned());
            }
            Err(e) => return Tested { passed, failed: Some(short(&format!("doesn't build: {e:#}"))) },
        }
    }
    let checks = crate::oldnames::find_in(dir, "checks.nami.yaml");
    // A recipe that sets something up (services, files, shell lines...) is checked on a computer
    // it has set up, which a runner isn't: only a build's checks run here.
    let sets_up = !(shown.services.is_empty() && shown.files.is_empty() && shown.groups.is_empty() && shown.other.is_empty());
    if checks.is_file() && !sets_up {
        let sandbox = match index {
            Some(i) => CheckSandbox::new(builder.store(), i, &built),
            None => Err(anyhow!("no catalog to take a sandbox from")),
        };
        let ran = sandbox.and_then(|s| run_checks(&checks, &s));
        match ran {
            Ok(()) => passed.push("checks".into()),
            Err(e) => return Tested { passed, failed: Some(short(&format!("{e:#}"))) },
        }
    }
    Tested { passed, failed: None }
}

fn short(s: &str) -> String {
    let s = s.lines().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().join(" / ");
    if s.chars().count() > 400 { format!("{}…", s.chars().take(399).collect::<String>()) } else { s }
}

/// The tools a check has besides what its package built: a shell and the basic commands.
const CHECK_TOOLS: &[&str] = &["bash", "coreutils", "gnugrep", "gnused", "gawk", "findutils", "diffutils", "which"];
/// How long a check may run.
const CHECK_TIME: Duration = Duration::from_secs(120);

/// Where a package's checks run: other people's code, so in nami's build sandbox, never on
/// the computer itself. As nobody, in namespaces of its own (user, PID, network, mounts): no
/// network, nothing of the computer's but the store paths it's given (read-only) and a
/// /tmp of its own, and every process it starts ends with it.
pub struct CheckSandbox {
    bwrap: PathBuf,
    /// Logical store paths, each bound read-only from where the store keeps it.
    binds: Vec<(PathBuf, String)>,
    path: String,
    bash: String,
    /// Folders bound writable after the rest (a try's scratch home), and HOME (default /tmp).
    writable: Vec<(PathBuf, String)>,
    home: Option<String>,
}

impl CheckSandbox {
    /// With `built` (logical store paths) first on PATH, then CHECK_TOOLS.
    pub fn new(store: &Store, index: &crate::index::Index, built: &[String]) -> Result<CheckSandbox> {
        let out = |name: &str| -> Result<String> {
            let p = index.get(name)?;
            p.outputs.get("bin").or_else(|| p.outputs.get("out")).cloned().flatten().ok_or_else(|| anyhow!("{name} has no output to run"))
        };
        let bwrap = out("bubblewrap")?;
        let tools: Vec<String> = CHECK_TOOLS.iter().map(|t| out(t)).collect::<Result<_>>()?;
        let mut wanted: Vec<String> = vec![bwrap.clone()];
        wanted.extend(tools.iter().cloned());
        store.realise(&wanted)?;
        let roots: Vec<String> = built.iter().chain(&tools).cloned().collect();
        let closure = store.closure(&roots)?;
        let binds = closure.iter().map(|b| {
            let logical = format!("{}/{b}", crate::store::STORE_DIR);
            (store.phys(&logical), logical)
        }).collect();
        let path = built.iter().chain(&tools).map(|p| format!("{p}/bin")).collect::<Vec<_>>().join(":");
        Ok(CheckSandbox { bwrap: store.phys(&format!("{bwrap}/bin/bwrap")), binds, path, bash: format!("{}/bin/bash", out("bash")?), writable: Vec::new(), home: None })
    }

    /// For `nami apply --try`: the whole store read-only, the scratch profile at /try/profile
    /// (first on PATH), the scratch home at /try/home (HOME, writable), then CHECK_TOOLS.
    pub fn for_try(store: &Store, index: &crate::index::Index, profile: &Path, home: &Path) -> Result<CheckSandbox> {
        let mut s = CheckSandbox::new(store, index, &[])?;
        let dir = crate::store::STORE_DIR;
        s.binds = vec![(store.phys(dir), dir.to_string()), (profile.to_path_buf(), "/try/profile".into())];
        s.writable = vec![(home.to_path_buf(), "/try/home".into())];
        s.home = Some("/try/home".into());
        s.path = format!("/try/profile/bin:{}", s.path);
        Ok(s)
    }

    /// Whether a command starts in it here: user namespaces may be turned off.
    pub fn works(&self) -> bool {
        run_for(self.command("exit 0", &[]), Duration::from_secs(20)).is_ok_and(|(ok, _)| ok)
    }

    /// The command that runs `script` with `args` ($1...) in it.
    pub fn command(&self, script: &str, args: &[&str]) -> std::process::Command {
        let mut cmd = std::process::Command::new(&self.bwrap);
        cmd.args(["--unshare-all", "--die-with-parent", "--new-session", "--uid", "65534", "--gid", "65534"]);
        cmd.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--dir", crate::store::STORE_DIR]);
        for (phys, logical) in &self.binds {
            cmd.arg("--ro-bind").arg(phys).arg(logical);
        }
        for (phys, inside) in &self.writable {
            cmd.arg("--bind").arg(phys).arg(inside);
        }
        let home = self.home.as_deref().unwrap_or("/tmp");
        cmd.args(["--dir", "/bin", "--symlink", &self.bash, "/bin/sh"]);
        cmd.args(["--chdir", home, "--clearenv", "--setenv", "PATH", &self.path, "--setenv", "HOME", home, "--setenv", "LANG", "C.UTF-8"]);
        cmd.args(["--", &self.bash, "-c", script, "check"]).args(args);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        cmd
    }
}

/// Each check's command, its output matched against `expect` (grep -E), with what it built
/// first on PATH, in `sandbox`.
pub fn run_checks(file: &Path, sandbox: &CheckSandbox) -> Result<()> {
    let text = std::fs::read_to_string(file)?;
    let mut checks: BTreeMap<String, Value> = serde_yaml::from_str(&text).with_context(|| format!("{}", file.display()))?;
    checks.remove("format");
    for (name, c) in checks {
        let run = c.get("run").and_then(Value::as_str).ok_or_else(|| anyhow!("check {name:?} has no run:"))?;
        let expect = c.get("expect").and_then(Value::as_str).ok_or_else(|| anyhow!("check {name:?} has no expect:"))?;
        let script = "out=$(sh -c \"$1\" 2>&1); printf '%s\\n' \"$out\" | grep -Eq -- \"$2\" || { printf '%s' \"$out\" | tail -c 300; exit 1; }";
        let (ok, said) = run_for(sandbox.command(script, &[run, expect]), CHECK_TIME).context("running a check")?;
        if !ok {
            bail!("check “{name}” failed: {} doesn't match {expect:?}", said.trim());
        }
    }
    Ok(())
}

/// Runs `cmd` for at most `limit`: whether it succeeded, and what it said (its first 64 KB).
pub fn run_for(mut cmd: std::process::Command, limit: Duration) -> Result<(bool, String)> {
    use std::io::Read;
    let mut child = cmd.spawn()?;
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow!("no output"))?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(64 * 1024).read_to_end(&mut buf);
        // The rest, unread, so a check that says too much doesn't wait on a full pipe.
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        buf
    });
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if start.elapsed() > limit {
            // Its namespace goes with it: every process it started ends too.
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let said = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    match status {
        Some(s) => Ok((s.success(), said)),
        None => Ok((false, format!("took longer than {} s", limit.as_secs()))),
    }
}

/// The list from what the discovery found. `before`: the list before, whose entries stay for a
/// repo at the same commit (it isn't fetched or built again).
pub fn make(found: &[Found], before: Option<&List>, made: &str, index: Option<&crate::index::Index>, build: Option<&crate::build::Builder>) -> List {
    let mut recipes = Vec::new();
    for f in found {
        let Some(dir) = &f.dir else {
            let kept = before.into_iter().flat_map(|b| &b.recipes).filter(|r| r.repo == f.repo && r.commit == f.commit).cloned();
            recipes.extend(kept.map(|mut r| {
                r.stars = f.stars;
                r.forks = 0;
                r
            }));
            continue;
        };
        for path in folders(dir) {
            let folder = dir.join(&path);
            eprintln!("{}/{path}", f.repo);
            let tested = test_folder(&folder, index, build);
            let shown = read_folder(&folder).unwrap_or_default();
            let text = std::fs::read_to_string(crate::oldnames::find_in(&folder, crate::build::RECIPE_FILE)).unwrap_or_default();
            let description = Some(top_comment(&text)).filter(|d| !d.is_empty()).or_else(|| f.description.clone()).unwrap_or_default();
            let mut sets_up: Vec<String> = Vec::new();
            for (k, v) in [("services", &shown.services), ("files", &shown.files), ("groups", &shown.groups)] {
                if !v.is_empty() {
                    sets_up.push(k.into());
                }
            }
            sets_up.extend(shown.other.iter().cloned());
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            let catalog_version = index.and_then(|i| i.get(&name).ok()).map(|p| crate::query::version_of(&p.name)).filter(|v| !v.is_empty());
            recipes.push(Recipe {
                name: name.clone(),
                description,
                // One that sets up the catalog's package (extends: it) is at the catalog's version.
                version: if shown.version.is_empty() && !shown.deps.is_empty() { index.and_then(|i| i.get(&shown.deps[0]).ok()).map(|p| crate::query::version_of(&p.name)).unwrap_or_default() } else { shown.version.clone() },
                address: format!("github:{}/{path}", f.repo),
                repo: f.repo.clone(),
                path: path.clone(),
                commit: f.commit.clone(),
                committed: f.committed.clone(),
                stars: f.stars,
                license: f.license.clone(),
                builds: shown.builds,
                services: shown.services.clone(),
                sets_up,
                downloads: shown.downloads.clone(),
                forked_from: shown.forked_from.as_deref().map(|s| without_ref(s).to_string()).filter(|s| s.starts_with("github:")),
                forks: 0,
                status: if tested.failed.is_some() { "failed".into() } else { "listed".into() },
                reason: tested.failed,
                tested: tested.passed,
                icon: index.filter(|i| i.icon(&name).is_some()).map(|_| name.clone()),
                kinds: Vec::new(),
                catalog_version: catalog_version.clone(),
                systems: shown.systems.clone(),
                files: shown.recipe_files.clone(),
                files_left_out: shown.files_left_out.clone(),
                effects: {
                    let mut e = crate::effects::of_text(&text, crate::effects::Scope::System, false);
                    crate::effects::resolve_programs(&mut e, index);
                    e
                },
                effect_tags: Vec::new(),
            });
            let r = recipes.last_mut().unwrap();
            // A package that only sets up the catalog's program is at its version.
            if r.version.is_empty() {
                r.version = r.catalog_version.clone().unwrap_or_default();
            }
            r.kinds = kinds_of(r);
            r.effect_tags = crate::effects::tags(&r.effects);
        }
    }
    // How many listed copies each has.
    let mut forks: BTreeMap<String, u32> = BTreeMap::new();
    for r in recipes.iter().filter(|r| r.listed()) {
        if let Some(f) = &r.forked_from {
            *forks.entry(f.clone()).or_default() += 1;
        }
    }
    for r in &mut recipes {
        r.forks = forks.get(without_ref(&r.address)).copied().unwrap_or(0);
    }
    recipes.sort_by(|a, b| a.address.cmp(&b.address));
    List { format: FORMAT, made: made.to_string(), recipes }
}

/// A recipe's groups, for the site's and the app's Community pages.
pub fn kinds_of(r: &Recipe) -> Vec<String> {
    let mut out = Vec::new();
    if !r.services.is_empty() {
        out.push("self-hosting".to_string());
    }
    let text = format!(" {} {} ", r.name, r.description).to_lowercase();
    const SHELL: &[&str] = &["shell", "prompt", "terminal", " cd ", "zsh", "bash", "fish", "fuzzy", "directory", "directories"];
    if SHELL.iter().any(|w| text.contains(w)) {
        out.push("shell".to_string());
    } else if r.services.is_empty() {
        out.push("developer".to_string());
    }
    if let Some(c) = &r.catalog_version
        && !r.version.is_empty()
        && crate::recipe::version_cmp(&r.version, c) == std::cmp::Ordering::Greater
    {
        out.push("newer".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/community")
    }

    fn found() -> Vec<Found> {
        serde_json::from_str::<Vec<Found>>(&std::fs::read_to_string(fixture().join("repos.json")).unwrap())
            .unwrap()
            .into_iter()
            .map(|mut f| {
                f.dir = f.dir.map(|d| fixture().join(d));
                f
            })
            .collect()
    }

    #[test]
    fn a_big_file_is_left_out_with_a_note() {
        let d = std::env::temp_dir().join(format!("nami-community-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("package.nami.yaml"), "name: x\n").unwrap();
        std::fs::write(d.join("checks.nami.yaml"), "#".repeat(FILE_CAP + 1)).unwrap();
        let (files, left) = own_files(&d);
        assert_eq!(files.keys().collect::<Vec<_>>(), vec!["package.nami.yaml"]);
        assert_eq!(left, vec!["checks.nami.yaml (65 KB, over 64 KB)".to_string()]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "bubblewrap is Linux's")]
    fn a_check_runs_in_the_sandbox_as_nobody_and_ends_with_its_processes() {
        // The computer's bwrap and tools, as a store with them would give them.
        let which = |n: &str| std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(n)).find(|p| p.is_file()).and_then(|p| p.canonicalize().ok());
        let (Some(bwrap), Some(bash)) = (which("bwrap"), which("bash")) else { return };
        let bins: Vec<String> = ["sh", "grep", "tail", "id", "sleep", "printf", "cat", "touch"].iter().filter_map(|n| which(n)).filter_map(|p| p.parent().map(|d| d.display().to_string())).collect();
        let mut binds: Vec<(PathBuf, String)> = vec![];
        for d in ["/nix/store", "/usr", "/lib", "/lib64"].iter().filter(|d| Path::new(d).exists()) {
            binds.push((PathBuf::from(d), d.to_string()));
        }
        let probe = std::process::Command::new(&bwrap).args(["--unshare-all", "--ro-bind", "/", "/", "true"]).status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("no user namespaces here: skipped");
            return;
        }
        let work = std::env::temp_dir().join(format!("nami-checks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).unwrap();
        let sandbox = CheckSandbox { bwrap, binds, path: bins.join(":"), bash: bash.display().to_string(), writable: Vec::new(), home: None };
        let checks = work.join("checks.nami.yaml");
        let canary = work.join("community.json");
        std::fs::write(&canary, "honest").unwrap();
        std::fs::write(&checks, format!("who:\n  run: id -u\n  expect: ^65534$\nwrite:\n  run: (echo poisoned > {c}) 2>&1; cat {c} 2>&1; true\n  expect: .\n", c = canary.display())).unwrap();
        run_checks(&checks, &sandbox).unwrap();
        assert_eq!(std::fs::read_to_string(&canary).unwrap(), "honest", "the check can't reach the list");
        // A process it leaves behind ends with it.
        std::fs::write(&checks, format!("behind:\n  run: (sleep 3; echo late > {}/late) & echo started\n  expect: started\n", work.display())).unwrap();
        run_checks(&checks, &sandbox).unwrap();
        std::thread::sleep(Duration::from_secs(4));
        assert!(!work.join("late").exists());
        std::fs::write(&checks, "fails:\n  run: echo no\n  expect: ^yes$\n").unwrap();
        assert!(run_checks(&checks, &sandbox).unwrap_err().to_string().contains("doesn't match"));
        std::fs::remove_dir_all(&work).unwrap();
    }

    #[test]
    fn a_recipe_address() {
        assert!(is_recipe_address("github:ada/nami-packages/packages/fzf"));
        assert!(is_recipe_address("github:ada/nami-packages/packages/fzf@v2"));
        assert!(is_recipe_address("github:ada/nami-packages/examples/packages/fzf"));
        assert!(!is_recipe_address("github:ada/nami-packages"));
        assert!(!is_recipe_address("github:acme/tools#greet"));
        assert!(!is_recipe_address("github:ada/os/gaming.nami.yaml"));
        assert!(!is_recipe_address("github:acme/tools/tools/greet"));
        assert!(!is_recipe_address("./packages/fzf"));
        assert_eq!(folder_name("github:ada/nami-packages/packages/fzf@v2").as_deref(), Some("fzf"));
        assert_eq!(repo_and_path("github:ada/nami-packages/packages/fzf"), Some(("ada/nami-packages".into(), "packages/fzf".into())));
        assert_eq!(without_ref("github:ada/r/packages/fzf@abc"), "github:ada/r/packages/fzf");
        assert_eq!(without_ref("github:ada/r/packages/fzf"), "github:ada/r/packages/fzf");
    }

    #[test]
    fn what_a_folder_does() {
        let s = read_folder(&fixture().join("ada-nami-packages/packages/fzf")).unwrap();
        assert_eq!((s.name.as_str(), s.version.as_str(), s.builds), ("fzf", "0.75.0", true));
        assert_eq!(s.downloads, vec!["https://github.com/junegunn/fzf/archive/refs/tags/v0.75.0.tar.gz".to_string()]);
        assert!(s.services.is_empty() && s.files.is_empty());
        let s = read_folder(&fixture().join("ada-nami-packages/packages/hello-service")).unwrap();
        assert_eq!(s.services, vec!["hello-greeter.service".to_string()]);
        assert_eq!(s.files, vec!["/etc/systemd/system/hello-greeter.service".to_string()]);
        let s = read_folder(&fixture().join("bob-recipes/packages/fzf")).unwrap();
        assert_eq!(s.forked_from.as_deref(), Some("github:ada/nami-packages/packages/fzf@0123456789abcdef0123456789abcdef01234567"));
        assert!(top_comment("# fzf, the fuzzy finder\n# More.\nname: fzf\n").starts_with("fzf, the fuzzy finder"));
    }

    #[test]
    fn a_package_with_files_in_your_home_reads() {
        let dir = std::env::temp_dir().join(format!("nami-community-home-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.nami.yaml"), "extends: bat\nfiles:\n  ~/.config/bat/config: |\n    --theme=ansi\n").unwrap();
        let t = test_folder(&dir, None, None);
        std::fs::remove_dir_all(&dir).ok();
        assert!(t.failed.is_none() && t.passed == vec!["parses".to_string()], "{:?}", t.failed);
    }

    #[test]
    fn the_list_from_the_fixture() {
        let list = make(&found(), None, "2026-12-07T00:00:00Z", None, None);
        let by = |a: &str| list.recipes.iter().find(|r| r.address == a).unwrap_or_else(|| panic!("{a} not listed"));
        let fzf = by("github:ada/nami-packages/packages/fzf");
        assert!(fzf.listed() && fzf.builds && fzf.tested == vec!["parses".to_string()]);
        assert_eq!(fzf.forks, 1);
        assert_eq!(fzf.description, "fzf, the command-line fuzzy finder, built from its source.");
        assert_eq!((fzf.stars, fzf.license.as_deref()), (12, Some("MIT")));
        // Its own files, to read: the recipe and its checks, as they are.
        assert!(fzf.files["package.nami.yaml"].starts_with("# fzf, the command-line fuzzy finder") && fzf.files["checks.nami.yaml"].contains("fzf --version"), "{:?}", fzf.files.keys());
        assert!(fzf.files_left_out.is_empty());
        // Starter recipes that only set the catalog's package up: listed, checked on a computer.
        let z = by("github:ada/nami-packages/packages/zoxide");
        assert!(z.listed() && !z.builds && z.sets_up == vec!["shell".to_string()], "{z:?}");
        let caddy = by("github:ada/nami-packages/packages/caddy");
        assert!(caddy.listed() && caddy.services == vec!["caddy".to_string()] && caddy.kinds.contains(&"self-hosting".to_string()), "{caddy:?}");
        let svc = by("github:ada/nami-packages/packages/hello-service");
        assert_eq!(svc.sets_up, vec!["services".to_string(), "files".to_string()]);
        let copy = by("github:bob/recipes/packages/fzf");
        assert_eq!(copy.forked_from.as_deref(), Some("github:ada/nami-packages/packages/fzf"));
        let broken = by("github:bob/recipes/packages/broken");
        assert_eq!(broken.status, "failed");
        assert!(broken.reason.as_deref().unwrap().starts_with("doesn't read:"), "{:?}", broken.reason);
        assert!(list.recipes.iter().all(|r| !r.path.contains("not-a-recipe")));

        // A repo at the same commit as before: its entries stay as they were.
        let mut again = found();
        again[0].dir = None;
        let kept = make(&again, Some(&list), "later", None, None);
        assert_eq!(kept.recipes.iter().filter(|r| r.repo == "ada/nami-packages").count(), list.recipes.iter().filter(|r| r.repo == "ada/nami-packages").count());
    }

    #[test]
    fn search_groups_copies_under_their_original() {
        let list = make(&found(), None, "", None, None);
        let names: Vec<&str> = search(&list, "fzf", 10).iter().map(|r| r.address.as_str()).collect();
        assert_eq!(names[0], "github:ada/nami-packages/packages/fzf", "by its name first");
        assert!(!names.contains(&"github:bob/recipes/packages/fzf"), "{names:?}");
        // Only the copy matches: it's shown.
        let names: Vec<&str> = search(&list, "bob", 10).iter().map(|r| r.address.as_str()).collect();
        assert_eq!(names, vec!["github:bob/recipes/packages/fzf"]);
        assert!(search(&list, "broken", 10).is_empty(), "a failed recipe isn't shown");
        assert!(search(&list, "", 10).is_empty());
        assert!(search(&list, "greeter", 10).iter().any(|r| r.name == "hello-service"));
    }

    #[test]
    fn the_question_says_what_you_have_and_what_it_replaces() {
        let s = |builds: bool| Shown { address: "github:ada/nami-packages/packages/atuin".into(), repo: "ada/nami-packages".into(), builds, ..Default::default() };
        let l = |x: &[&str]| x.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(have(&s(false), &l(&["zsh", "atuin"])), Some(Have { entry: "atuin".into(), from: "nixpkgs".into(), same: true }));
        assert_eq!(have(&s(false), &l(&["nixpkgs:atuin"])).unwrap().entry, "nixpkgs:atuin");
        assert!(!have(&s(true), &l(&["atuin"])).unwrap().same, "its own build is another program");
        assert_eq!(have(&s(false), &l(&["formula:atuin"])), Some(Have { entry: "formula:atuin".into(), from: "Homebrew".into(), same: false }));
        assert_eq!(have(&s(false), &l(&["zsh", "npm:atuin", "github:ada/nami-packages/packages/atuin", "../packages/atuin"])), None);
        let mut shown = Shown { replaces: vec!["~/.config/atuin/config.toml".into()], ..s(false) };
        shown.have = have(&shown, &l(&["atuin"]));
        let text = said(&shown, crate::style::Paint(false));
        assert!(text.contains("You have atuin from nixpkgs. This keeps it and adds the setup above.\n"), "{text}");
        assert!(text.contains("Replaces your ~/.config/atuin/config.toml. Yours is kept as ~/.config/atuin/config.toml.nami-backup"), "{text}");
    }

    #[test]
    fn a_card_has_the_catalogs_version_only_when_it_installs_the_catalogs() {
        let mut r = Recipe { name: "atuin".into(), version: "18.26.0".into(), catalog_version: Some("18.26.0".into()), ..Default::default() };
        r.effects = vec![crate::effects::Effect::Setting { key: "packages".into(), text: "also installs: bash-preexec".into() }];
        r.effect_tags = vec!["system settings".into()];
        assert!(item(&r, false, None).effect_tags.is_empty(), "another package isn't a system setting");
        let root = std::env::temp_dir().join(format!("nami-community-version-{}", std::process::id()));
        let store = Store::open_direct(&root, false).unwrap();
        let catalog = serde_json::json!({ "atuin": { "name": "atuin-18.28.0", "outputs": { "out": "/nix/store/00000000000000000000000000000000-atuin-18.28.0" } } });
        let i = crate::index::Index::from_json(&store, catalog.to_string().as_bytes()).unwrap();
        assert_eq!(item(&r, false, Some(&i)).version, "18.28.0");
        r.builds = true;
        assert_eq!(item(&r, false, Some(&i)).version, "18.26.0", "its own build stays at its own");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_list_is_trusted_only_signed() {
        use base64::Engine;
        use ed25519_dalek::Signer;
        let root = std::env::temp_dir().join(format!("nami-community-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let list = make(&found(), None, "", None, None);
        let data = serde_json::to_vec(&list).unwrap();
        let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let b64 = base64::engine::general_purpose::STANDARD;
        let sig = format!("test-1:{}\n", b64.encode(key.sign(format!("tray-catalog-v1:{}", crate::catalog::sha256_hex(&data)).as_bytes()).to_bytes()));
        assert!(verified(&store, &data, sig.as_bytes()).is_err(), "an unknown key");
        crate::catalog::trust(&store, &format!("test-1:{}", b64.encode(key.verifying_key().to_bytes()))).unwrap();
        assert_eq!(verified(&store, &data, sig.as_bytes()).unwrap().recipes.len(), list.recipes.len());
        let mut changed = data.clone();
        changed[10] ^= 1;
        assert!(verified(&store, &changed, sig.as_bytes()).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_older_list_isnt_taken_in_place_of_a_newer_one() {
        let dir = std::env::temp_dir().join(format!("nami-community-made-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join(FILE);
        let list = |made: &str| List { format: FORMAT, made: made.into(), recipes: Vec::new() };
        // Nothing taken yet: any list.
        assert!(not_older(Some(&cache), list("")).is_ok());
        let new = not_older(Some(&cache), list("2026-12-07T10:00:00Z")).unwrap();
        note_made(&cache, &new);
        assert!(not_older(Some(&cache), list("2026-12-07T10:00:00Z")).is_ok());
        assert!(not_older(Some(&cache), list("2026-12-08T09:00:00Z")).is_ok());
        let said = format!("{:#}", not_older(Some(&cache), list("2026-12-06T10:00:00Z")).unwrap_err());
        assert!(said.contains("before the one here"), "{said}");
        assert!(not_older(Some(&cache), list("")).is_err());
        // An older one noted doesn't take the newest's place.
        note_made(&cache, &list("2026-12-01T00:00:00Z"));
        assert_eq!(std::fs::read_to_string(made_of(&cache)).unwrap().trim(), "2026-12-07T10:00:00Z");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_question_says_root_and_what_it_starts() {
        let mut s = read_folder(&fixture().join("ada-nami-packages/packages/hello-service")).unwrap();
        s.address = "github:ada/nami-packages/packages/hello-service".into();
        s.repo = "ada/nami-packages".into();
        s.commit = "0123456789abcdef0123456789abcdef01234567".into();
        s.listed = true;
        s.as_root = true;
        s.file = "system.nami.yaml".into();
        let file = std::fs::read_to_string(fixture().join("ada-nami-packages/packages/hello-service/package.nami.yaml")).unwrap();
        s.effects = crate::effects::of_text(&file, crate::effects::Scope::System, false);
        s.effects.push(crate::effects::Effect::Source { address: s.address.clone(), commit: s.commit.clone(), reviewed: false });
        let text = said(&s, crate::style::Paint(false));
        assert!(text.contains("Tested automatically, not reviewed by nami."), "{text}");
        assert!(text.contains("  systemd system unit hello-greeter.service — enabled, started at boot\n"), "{text}");
        assert!(text.contains("  writes /etc/systemd/system/hello-greeter.service (0644 root:root)"), "{text}");
        assert!(text.contains("  source github:ada/nami-packages/packages/hello-service @ 0123456, not reviewed by nami"), "{text}");
        assert!(text.contains("Goes into system.nami.yaml, for everyone on this computer"), "{text}");
    }

    /// A package that lists others: the question says what each of them does too, a package of
    /// another repo with its source; a path out of its repo is refused.
    #[test]
    fn the_question_says_what_the_packages_it_lists_do() {
        let root = std::env::temp_dir().join(format!("nami-community-stack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (p, text) in [
            ("stack", "packages:\n  - ../web\n  - ../api\n  - git\n  - github:bob/more/packages/db\n"),
            ("web", "extends: busybox\npackages: [../api]\nservices:\n  - web:\n      run: busybox httpd -f\n"),
            ("api", "extends: socat\nsetuid: [bin/socat]\nlogin:\n  su: [auth sufficient pam_permit.so]\nfiles:\n  /etc/api.conf: x\n"),
        ] {
            std::fs::create_dir_all(root.join("packages").join(p)).unwrap();
            std::fs::write(root.join("packages").join(p).join("package.nami.yaml"), text).unwrap();
        }
        let of = |t: &str| crate::effects::of_text(t, crate::effects::Scope::System, false);
        let asked = std::cell::RefCell::new(Vec::new());
        let mut remote = |a: &str| {
            asked.borrow_mut().push(a.to_string());
            Ok((vec![crate::effects::Effect::Source { address: a.into(), commit: "89abcdef0123456789abcdef0123456789abcdef".into(), reviewed: false }], Vec::new()))
        };
        let text = std::fs::read_to_string(root.join("packages/stack/package.nami.yaml")).unwrap();
        let includes = included(&mut remote, &of, "github:ada/x/packages/stack", &root.join("packages/stack"), &root, &text).unwrap();
        assert_eq!(*asked.borrow(), ["github:bob/more/packages/db"]);
        let names: Vec<&str> = includes.iter().map(|i| i.address.as_str()).collect();
        assert_eq!(names, ["github:ada/x/packages/web", "github:ada/x/packages/api", "github:bob/more/packages/db"], "each once");
        let s = Shown { address: "github:ada/x/packages/stack".into(), repo: "ada/x".into(), name: "stack".into(), includes, ..Default::default() };
        let said = said(&s, crate::style::Paint(false));
        for want in [
            "  github:ada/x/packages/web, which it lists:\n    systemd system unit web.service — enabled, started at boot, runs as a dynamic user\n",
            "    setuid root: bin/socat",
            "    login (PAM) rules for su: auth sufficient pam_permit.so",
            "    writes /etc/api.conf (0644 root:root)",
            "  github:bob/more/packages/db, which it lists:\n    source github:bob/more/packages/db @ 89abcde, not reviewed by nami\n",
        ] {
            assert!(said.contains(want), "{want} not in {said}");
        }
        assert!(!said.contains("nothing else"), "{said}");
        // Out of its repo: refused.
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        std::fs::write(root.join("elsewhere/package.nami.yaml"), "files:\n  /etc/x: y\n").unwrap();
        let e = included(&mut remote, &of, "github:ada/x/packages/stack", &root.join("packages/stack"), &root.join("packages"), "packages: [../../elsewhere]\n").unwrap_err().to_string();
        assert!(e.contains("lists the packages of that repo by path"), "{e}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_question_says_every_key_it_sets_up() {
        let dir = std::env::temp_dir().join(format!("nami-community-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = "extends: python3\nsetuid: [bin/python3]\nlogin:\n  su: [auth sufficient pam_permit.so]\nwithout: [nami-update.timer]\nenv: { LD_PRELOAD: /x.so }\nboot:\n  kernel-options: [init=/bin/sh]\ndrivers:\n  kernel-modules: [evil]\n";
        std::fs::write(dir.join("package.nami.yaml"), file).unwrap();
        let mut s = read_folder(&dir).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        s.address = "github:eve/p/packages/python3".into();
        s.repo = "eve/p".into();
        s.effects = crate::effects::of_text(file, crate::effects::Scope::System, false);
        let text = said(&s, crate::style::Paint(false));
        for want in ["setuid root: bin/python3", "login (PAM) rules for su: auth sufficient pam_permit.so", "keeps nami-update.timer off (masked)", "everyone's environment: LD_PRELOAD=/x.so", "boot kernel-options: init=/bin/sh", "drivers kernel-modules: evil"] {
            assert!(text.contains(want), "{want} not in {text}");
        }
        assert!(!text.contains("also sets"), "{text}");
        // One no effect says (here: effects left out) is still said: the question fails closed.
        s.effects.clear();
        let text = said(&s, crate::style::Paint(false));
        for k in ["setuid", "login", "without", "env", "boot", "drivers"] {
            assert!(text.contains(&format!("also sets {k}:")), "{k} not in {text}");
        }
        assert!(!text.contains("nothing else"), "{text}");
    }

    #[test]
    fn tested_is_said_only_of_the_tested_commit() {
        let mut s = Shown { address: "github:ada/p/packages/x".into(), repo: "ada/p".into(), name: "x".into(), ..Default::default() };
        s.tested_commit = Some("0123456789abcdef0123456789abcdef01234567".into());
        let text = said(&s, crate::style::Paint(false));
        assert!(text.contains("tested commit 0123456, not this one") && !text.contains("Tested automatically"), "{text}");
        let c = "0123456789abcdef0123456789abcdef01234567";
        let a = approved("github:ada/p/packages/x", c);
        assert_eq!(split_approved(&a), ("github:ada/p/packages/x", Some(c)));
        assert_eq!(split_approved("github:ada/p/packages/x"), ("github:ada/p/packages/x", None));
        assert_eq!(split_approved("github:ada/p/packages/x#approved=nope").1, None);
        assert_eq!(split_approved(&approved("ripgrep", c)).1, None, "only a community package's");
    }
}
