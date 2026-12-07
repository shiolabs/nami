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

fn without_ref(address: &str) -> &str {
    let a = address.split('#').next().unwrap_or(address);
    match a.rfind('@') {
        Some(i) if i > a.find(':').unwrap_or(0) => &a[..i],
        _ => a,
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
    let source = std::fs::read_to_string(store.var_dir().join("index-source")).ok()?;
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
        Ok(Some((data, sig))) => match verified(store, &data, &sig) {
            Ok(list) => {
                if !local && let Some(c) = &cache {
                    keep(c, &data, &sig);
                }
                Some(list)
            }
            Err(e) => {
                eprintln!("{}", crate::style::err().dim(&format!("Community packages left out: {e:#}")));
                None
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

pub fn item(r: &Recipe, installed: bool, index: Option<&crate::index::Index>) -> crate::query::Item {
    crate::query::Item {
        attr: r.address.clone(),
        name: r.name.clone(),
        version: r.version.clone(),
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
        effect_tags: r.effect_tags.clone(),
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
    /// In the community list (false: a repo nobody listed).
    pub listed: bool,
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
    anyhow::ensure!(is_recipe_address(address), "{address}: a community package is written github:owner/repo/packages/<name>");
    let (repo, path) = repo_and_path(address).ok_or_else(|| anyhow!("{address}: not a GitHub repo's folder"))?;
    let at = crate::gitref::parse(address, crate::gitref::Use::Repo)?.git_ref.map(|r| format!("@{r}")).unwrap_or_default();
    let (dir, sha, _) = crate::project::fetch_github(store, &format!("{repo}/{path}{at}"))?;
    let mut shown = read_folder(&dir).map_err(|e| anyhow!("{address}: {e:#}"))?;
    shown.address = address.to_string();
    shown.repo = repo;
    shown.commit = sha;
    shown.listed = load(store).is_some_and(|l| l.find(address).is_some());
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
    shown.effects = crate::effects::here(effects, crate::nami_os::here(), !matches!(crate::services::backend(store.root()), crate::services::Backend::Unsupported(_)));
    shown.effect_tags = crate::effects::tags(&shown.effects);
    shown.file = if system { crate::config::SYSTEM_FILE.into() } else { crate::config::USER_FILE.into() };
    Ok(shown)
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
        let trust = if s.listed { "Tested automatically, not reviewed by nami." } else { "Not in nami's catalog or the community list: nobody has tested it." };
        out += &format!("{}\n", p.dim(trust));
    }
    if s.effects.is_empty() {
        out += "Installs its program, and nothing else.\n";
    } else {
        out += &format!("{}\n", p.bold("Effects"));
        for e in &s.effects {
            out += &format!("  {}\n", crate::effects::line(e));
        }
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
    let mut bins = Vec::new();
    if shown.builds {
        match builder.build(dir) {
            Ok(b) => {
                passed.push("builds".into());
                bins.extend(b.outputs.values().map(|p| builder.store().phys(p).join("bin")));
            }
            Err(e) => return Tested { passed, failed: Some(short(&format!("doesn't build: {e:#}"))) },
        }
    }
    let checks = crate::oldnames::find_in(dir, "checks.nami.yaml");
    // A recipe that sets something up (services, files, shell lines...) is checked on a computer
    // it has set up, which a runner isn't: only a build's checks run here.
    let sets_up = !(shown.services.is_empty() && shown.files.is_empty() && shown.groups.is_empty() && shown.other.is_empty());
    if checks.is_file() && !sets_up {
        match run_checks(&checks, &bins) {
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

/// Each check's command, its output matched against `expect` (grep -E), with what it built first on PATH.
pub fn run_checks(file: &Path, bins: &[PathBuf]) -> Result<()> {
    let text = std::fs::read_to_string(file)?;
    let mut checks: BTreeMap<String, Value> = serde_yaml::from_str(&text).with_context(|| format!("{}", file.display()))?;
    checks.remove("format");
    let path = std::env::join_paths(bins.iter().cloned().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())))?;
    for (name, c) in checks {
        let run = c.get("run").and_then(Value::as_str).ok_or_else(|| anyhow!("check {name:?} has no run:"))?;
        let expect = c.get("expect").and_then(Value::as_str).ok_or_else(|| anyhow!("check {name:?} has no expect:"))?;
        let out = std::process::Command::new("timeout")
            .args(["120", "sh", "-c", "out=$(sh -c \"$1\" 2>&1); printf '%s\\n' \"$out\" | grep -Eq -- \"$2\" || { printf '%s' \"$out\" | tail -c 300; exit 1; }", "check", run, expect])
            .env("PATH", &path)
            .stdin(std::process::Stdio::null())
            .output()
            .context("running a check")?;
        if !out.status.success() {
            bail!("check “{name}” failed: {} doesn't match {expect:?}", String::from_utf8_lossy(&out.stdout).trim());
        }
    }
    Ok(())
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
}
