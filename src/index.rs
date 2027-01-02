//! The package index: nixpkgs attribute name -> store paths.
//!
//! Produced once per channel release by `index/build-index.sh` (the only place
//! Nix ever runs) and downloaded by users.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;

use crate::index_file::Catalog;
use crate::store::{write_atomic, Cache, Store};

/// The platform catalogs are built for: the one nami runs on. An x86_64 catalog also
/// has the ARM one beside it, for `nami bundle --arch aarch64` (docs/arm.md).
pub const SYSTEM: &str = if cfg!(target_os = "macos") {
    if cfg!(target_arch = "aarch64") {
        "aarch64-darwin"
    } else {
        "x86_64-darwin"
    }
} else if cfg!(target_arch = "aarch64") {
    "aarch64-linux"
} else {
    "x86_64-linux"
};

/// ARM Linux has a catalog of its own, with no build definitions yet (docs/arm.md).
pub const ARM_LINUX: bool = cfg!(all(target_os = "linux", target_arch = "aarch64"));

/// A Mac has no systemd services, desktop, namiOS or bundles.
pub const MAC: bool = cfg!(target_os = "macos");

/// A catalog's folders beside its index. Other platforms share the release folder,
/// so theirs carry the system: `versions-aarch64-linux`.
pub fn beside(folder: &str) -> String {
    if SYSTEM == "x86_64-linux" {
        folder.to_string()
    } else {
        format!("{folder}-{SYSTEM}")
    }
}

/// A channel's file for this platform, when it's not x86_64 Linux: each platform's
/// catalog is made in its own run and may follow later.
pub fn channel_for_system(channel: &str) -> Option<String> {
    (SYSTEM != "x86_64-linux").then(|| format!("{channel}.{SYSTEM}"))
}

#[derive(Debug, Clone, Deserialize)]
pub struct Package {
    pub name: String,
    #[serde(rename = "outputName", default)]
    pub output_name: Option<String>,
    pub outputs: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(rename = "mainProgram", default)]
    pub main_program: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    /// .desktop files it ships: it's an app, not just a command or library.
    #[serde(default)]
    pub apps: Option<Vec<String>>,
    /// sha256 of drvs/<attr>.json, so the signed index vouches for it too.
    #[serde(default)]
    pub drv: Option<String>,
    /// sha256 of its icon in icons.tar, for the same reason.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub unfree: bool,
    /// sha256 of drvs/<attr>.closure.json: to build it here, as Hydra doesn't
    /// build unfree software.
    #[serde(default)]
    pub closure: Option<String>,
    /// The same for free software, in a Mac's catalog: it's compiled here, for minutes or
    /// hours. A key of its own, as a name with this one alone still gives Homebrew's cask of
    /// that name (casks::want), and as nami 0.43 and before took a `closure` for ready-built.
    #[serde(rename = "sourceClosure", default)]
    pub source_closure: Option<String>,
    /// Free software Hydra didn't build. With a closure nami builds it here;
    /// without, this catalog can't give it.
    #[serde(default)]
    pub uncached: bool,
    /// An extra app built from packaging/apps/ and served from the catalog's
    /// own cache, trusted because the catalog is signed (see `catalog_caches`).
    #[serde(default)]
    pub cache: Option<CatalogCache>,
    /// Who makes it, for extra apps (AppStream's developer name).
    #[serde(default)]
    pub publisher: Option<String>,
    /// What people see of an app, from AppStream (index/meta.py).
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub about: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub screenshots: Vec<String>,
    /// 0-1000: how many people use it, as its rank among the apps.
    #[serde(default)]
    pub popularity: Option<u16>,
}

impl Package {
    /// The sha256 of what it's built here from, unfree or free.
    pub fn build_closure(&self) -> Option<&String> {
        self.closure.as_ref().or(self.source_closure.as_ref())
    }
}

/// [version, date, nixpkgs revision, {output: store path}], newest first.
#[derive(Debug, Clone, Deserialize)]
pub struct Version(pub String, pub String, pub String, pub BTreeMap<String, String>);

/// Numbers compared part by part; trailing letters count: 1.1.1w > 1.1.1s > 1.1.1.
pub(crate) fn version_key(v: &str) -> Vec<(u64, String)> {
    v.split(['.', '-'])
        .enumerate()
        .map(|(i, p)| {
            let digits = p.len() - p.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            // A date after the first number is a snapshot (gcc 14-20241116),
            // older than any release of that line.
            if i > 0 && digits >= 8 {
                return (0, String::new());
            }
            (p[..digits].parse().unwrap_or(0), p[digits..].to_string())
        })
        .collect()
}

#[cfg(test)]
#[test]
fn a_snapshot_is_older_than_its_releases() {
    assert!(version_key("14.4.0") > version_key("14-20241116"));
    assert!(version_key("14.2.1.20250322") > version_key("14.2.1"));
    assert!(version_key("20241116") > version_key("20240101"));
}

/// Major versions (25, 24, 22), or minor ones when they share a major (3.13, 3.12).
fn version_lines(mut have: Vec<String>) -> String {
    have.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
    have.dedup();
    let major = |v: &String| v.split('.').next().unwrap_or("").to_string();
    let depth = if have.iter().all(|v| major(v) == major(&have[0])) { 2 } else { 1 };
    let mut lines: Vec<String> = have.iter().map(|v| v.split('.').take(depth).collect::<Vec<_>>().join(".")).collect();
    lines.dedup();
    let more = if lines.len() > 8 { format!(" and {} more", lines.len() - 8) } else { String::new() };
    lines.truncate(8);
    format!("{}{more}, {} versions in all", lines.join(", "), have.len())
}

fn newest_fitting<'v>(versions: &'v [Version], wanted: &str) -> Option<&'v Version> {
    versions.iter().filter(|v| version_matches(&v.0, wanted)).max_by_key(|v| version_key(&v.0))
}

/// A package the catalog doesn't describe (nixpkgs has since removed it).
fn bare(attr: &str) -> Package {
    serde_json::from_value(serde_json::json!({ "name": attr, "outputs": {} })).expect("a package")
}

/// `base` at a version from its history. Build definitions are the catalog's,
/// for its own version, so they're left out.
fn from_history(base: &Package, found: &Version) -> Result<&'static Package> {
    let mut p = base.clone();
    let out = found.3.get("out").or_else(|| found.3.values().next()).ok_or_else(|| anyhow!("no files listed"))?;
    p.name = store_name(out).to_string();
    p.outputs = found.3.iter().map(|(o, path)| (o.clone(), Some(path.clone()))).collect();
    if !p.outputs.contains_key(p.output_name.as_deref().unwrap_or("out")) {
        p.output_name = None;
    }
    (p.drv, p.closure, p.source_closure) = (None, None, None);
    // (Said of the catalog's own version, not of this one.)
    p.uncached = false;
    Ok(Box::leak(Box::new(p)))
}

/// What `nixpkgs:` starts a catalog package's name with when it's written explicitly.
pub const NIXPKGS: &str = "nixpkgs:";

pub use crate::lang::strip_nixpkgs;

/// `firefox@150` -> ("firefox", Some("150")). Only for a version starting with a
/// digit: `github:o/r@v2` and `@angular/cli` are something else.
pub fn split_version(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('@') {
        Some((a, v)) if !a.is_empty() && !a.contains([':', '/']) && !a.starts_with('.') && v.starts_with(|c: char| c.is_ascii_digit()) => (a, Some(v)),
        _ => (name, None),
    }
}

/// `150` matches 150, 150.0.1 and 150.1; `3.12.4` matches 3.12.4.1 but not 3.12.40.
pub fn version_matches(version: &str, wanted: &str) -> bool {
    version == wanted || version.strip_prefix(wanted).is_some_and(|rest| rest.starts_with(['.', '-', '+']))
}

/// A catalog's version histories, fetched a shard at a time when asked for:
/// 4096 signed shards, versions/<first 3 hex of sha256(attr)>.json.
struct History {
    source: Option<String>,
    cache: PathBuf,
    /// The computer's own cache of them (root's), when this one is a person's: what a namiOS
    /// image came with is there, so a package at an earlier version is found offline, and
    /// once its catalog's folder is gone from the server.
    shared: PathBuf,
    http: crate::net::Agent,
    trusted: crate::catalog::CatalogKeys,
    /// Accepted with `nami update --unsigned`: so are its histories.
    unsigned_ok: bool,
    picked: std::sync::Mutex<BTreeMap<String, &'static Package>>,
}

impl History {
    fn new(store: &Store) -> Self {
        let var = crate::layout::catalog(&store.var_dir());
        let read = |f: &str| fs::read_to_string(var.join(f)).ok().map(|s| s.trim().to_string());
        // A computer from an image before 0.18.1 has no record.
        let source = read("versions-source").or_else(|| read("index-resolved").and_then(|i| versions_next_to(&i)));
        let unsigned_ok = read("index-unsigned-ok").is_some_and(|u| Some(u) == read("index-source"));
        // Cached per catalog: another catalog's shards are other shards.
        let of = |dir: PathBuf| dir.join("versions").join(&crate::catalog::sha256_hex(source.as_deref().unwrap_or("").as_bytes())[..16]);
        let (cache, shared) = (of(store.cache_dir()), of(crate::layout::cache(&store.var_dir())));
        History { source, cache, shared, http: store.http().clone(), trusted: crate::catalog::CatalogKeys::of(store), unsigned_ok, picked: Default::default() }
    }

    /// None to look in: another platform's catalog.
    fn none(store: &Store) -> Self {
        let nowhere = PathBuf::from("/nonexistent/nami-versions");
        History { source: None, cache: nowhere.clone(), shared: nowhere, http: store.http().clone(), trusted: crate::catalog::CatalogKeys::of(store), unsigned_ok: false, picked: Default::default() }
    }

    /// Without the network: None when not cached yet.
    fn list_here(&self, attr: &str) -> Option<Vec<Version>> {
        let shard = format!("{}.json", &crate::catalog::sha256_hex(attr.as_bytes())[..3]);
        let data = self.cached(&shard).or_else(|| {
            let source = self.source.as_deref().filter(|s| !s.starts_with("https://") && !s.starts_with("http://"))?;
            fs::read(Path::new(source).join(&shard)).ok()
        })?;
        let mut shard: BTreeMap<String, Vec<Version>> = serde_json::from_slice(&data).ok()?;
        Some(shard.remove(attr).unwrap_or_default())
    }

    fn list(&self, attr: &str) -> Result<Vec<Version>> {
        let shard = &crate::catalog::sha256_hex(attr.as_bytes())[..3];
        let cached = self.cache.join(format!("{shard}.json"));
        let data = match self.cached(&format!("{shard}.json")) {
            Some(d) => d,
            None => {
                let source = self.source.as_deref().ok_or_else(|| anyhow!("this catalog has no version history to look in (nami update fetches it)"))?;
                let Some(data) = self.fetch(source, &format!("{shard}.json"))? else { return Ok(Vec::new()) };
                match self.fetch(source, &format!("{shard}.json.sig"))? {
                    Some(sig) => {
                        self.trusted.verify(&data, &String::from_utf8_lossy(&sig)).with_context(|| format!("{source}/{shard}.json: signature check failed"))?;
                    }
                    None => ensure!(self.unsigned_ok, "{source}/{shard}.json isn't signed"),
                }
                // Root's cache may not be writable by this user: then it's for this run only.
                let _ = fs::create_dir_all(&self.cache).map_err(anyhow::Error::from).and_then(|_| write_atomic(&cached, &data).map_err(anyhow::Error::from));
                data
            }
        };
        let mut shard: BTreeMap<String, Vec<Version>> = serde_json::from_slice(&data).context("reading the version history")?;
        Ok(shard.remove(attr).unwrap_or_default())
    }

    /// A shard fetched before: by whoever runs this, or by the computer.
    fn cached(&self, shard: &str) -> Option<Vec<u8>> {
        fs::read(self.cache.join(shard)).or_else(|_| fs::read(self.shared.join(shard))).ok()
    }

    fn fetch(&self, source: &str, file: &str) -> Result<Option<Vec<u8>>> {
        let mut data = Vec::new();
        if source.starts_with("https://") || source.starts_with("http://") {
            match self.http.get(&format!("{source}/{file}")).call() {
                Ok(r) => r.into_reader().read_to_end(&mut data)?,
                Err(crate::net::Error::Status(404, _)) => return Ok(None),
                Err(e) => return Err(e).with_context(|| format!("fetching {source}/{file}")),
            };
            Ok(Some(data))
        } else {
            Ok(fs::read(Path::new(source).join(file)).ok())
        }
    }
}

/// The catalog's version histories fetched so far (the shards' folders: whoever runs this'
/// and the computer's): a namiOS image takes them along, so the computer finds a package at
/// an earlier version (`fuse: 2`) as the image did, offline or once the catalog's folder is
/// gone from the server.
pub fn fetched_histories(store: &Store) -> Vec<PathBuf> {
    let h = History::new(store);
    let mut dirs = vec![h.cache];
    if h.shared != dirs[0] {
        dirs.push(h.shared);
    }
    dirs
}

fn versions_next_to(index: &str) -> Option<String> {
    index.trim().rsplit_once('/').map(|(dir, _)| format!("{dir}/{}", beside("versions")))
}

fn store_name(path: &str) -> &str {
    path.rsplit('/').next().and_then(|b| b.get(33..)).unwrap_or(path)
}

/// nixpkgs names can hold quotes.
pub(crate) fn url_encode(name: &str) -> String {
    name.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._+".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Unknown fields are ignored, unlike in `caches:`, so a newer catalog still loads.
#[derive(Debug, Clone, Deserialize)]
pub struct CatalogCache {
    pub url: String,
    pub key: String,
}

/// Binary caches besides cache.nixos.org; only web caches with a well-formed key.
pub fn catalog_caches<'a>(packages: impl IntoIterator<Item = &'a Package>) -> Vec<Cache> {
    let mut out: Vec<Cache> = Vec::new();
    for c in packages.into_iter().filter_map(|p| p.cache.as_ref()) {
        let web = c.url.starts_with("https://") || c.url.starts_with("http://");
        let key_ok = c.key.split_once(':').is_some_and(|(n, k)| !n.is_empty() && k.len() == 44);
        let cache = Cache { url: c.url.trim_end_matches('/').to_string(), key: c.key.clone() };
        if web && key_ok && !out.contains(&cache) {
            out.push(cache);
        }
    }
    out
}

impl Package {
    pub fn install_paths(&self) -> Vec<String> {
        let wanted = if self.outputs.contains_key("bin") {
            "bin"
        } else {
            self.output_name.as_deref().unwrap_or("out")
        };
        self.outputs.get(wanted).cloned().flatten().into_iter().collect()
    }
}

pub struct Index {
    /// Read in place; each package is parsed when first asked for.
    catalog: Catalog,
    parsed: Vec<OnceLock<Option<Box<Package>>>>,
    icons: std::path::PathBuf,
    history: History,
}

/// More icons to fetch than this, and icons-128.tar comes down in one piece.
const ICONS_ONE_BY_ONE: usize = 400;

/// The catalogs' shared objects, by sha256, beside this computer's release folder.
/// None when the catalog came from a file.
pub fn objects_url(var_dir: &Path) -> Option<String> {
    let resolved = fs::read_to_string(crate::layout::catalog(var_dir).join("index-resolved")).ok()?;
    let resolved = resolved.trim();
    if !(resolved.starts_with("https://") || resolved.starts_with("http://")) {
        return None;
    }
    let menu = resolved.rsplit_once('/')?.0.rsplit_once('/')?.0;
    Some(format!("{menu}/objects"))
}

/// Other platforms' icons tar carries the system, as the release folder may be Linux's too.
fn icons_tar() -> String {
    if SYSTEM == "x86_64-linux" { "icons-128.tar".to_string() } else { format!("icons-{SYSTEM}.tar") }
}

/// A pinned catalog its server no longer has isn't asked for again for this long.
const GONE_FOR: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// What this computer has taken of the catalog, so an older one served again (by a mirror, a
/// cache in between, or a server that lost it) isn't taken in its place: holding back updates,
/// or bringing back a cache a newer catalog dropped. In the var folder, as catalog-seen.json.
#[derive(Debug, Default, serde::Serialize, Deserialize)]
struct Seen {
    /// The newest time a trusted key vouched a catalog here was made (unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    made: Option<u64>,
    /// Each signed catalog's sha256 as it was taken, newest last.
    #[serde(default)]
    took: Vec<String>,
}

const SEEN_FILE: &str = "catalog-seen.json";
/// How many catalogs taken are remembered: years of daily ones.
const SEEN_KEEP: usize = 2000;

/// What a catalog's `.sig` signs to say when the catalog was made: a line
/// `made <unix seconds> <key name>:<base64>`, the key's catalog signature of this text's
/// sha256. A nami from before reads it as a key it doesn't know and goes on to the next line.
pub fn freshness_statement(json_sha256: &str, made: u64) -> String {
    format!("nami-catalog-made-v1:{json_sha256}:{made}")
}

/// The `.sig` line saying the catalog with this sha256 was `made`, signed by catalog key
/// `key` named `name`: for whoever signs catalogs (`nami catalog sign`).
pub fn made_line(name: &str, key: &ed25519_dalek::SigningKey, json_sha256: &str, made: u64) -> String {
    use base64::Engine;
    use ed25519_dalek::Signer;
    let said = crate::catalog::sha256_hex(freshness_statement(json_sha256, made).as_bytes());
    let sig = key.sign(format!("tray-catalog-v1:{said}").as_bytes());
    format!("made {made} {name}:{}", base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()))
}

/// When a trusted key says the catalog with this sha256 was made: the newest such line.
fn signed_made(keys: &crate::catalog::CatalogKeys, json_sha256: &str, sig_text: &str) -> Option<u64> {
    sig_text.lines().filter_map(|l| {
        let (t, sig) = l.trim().strip_prefix("made ")?.split_once(' ')?;
        let t: u64 = t.parse().ok()?;
        let said = crate::catalog::sha256_hex(freshness_statement(json_sha256, t).as_bytes());
        keys.verify_sha256(&said, sig.trim()).ok().map(|_| t)
    }).max()
}

fn read_seen(store: &Store) -> Seen {
    fs::read(crate::layout::catalog(&store.var_dir()).join(SEEN_FILE)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// A signed catalog is taken only if it's not older than the one here: made no earlier, by
/// the time its signature vouches for; with no such time, not one taken before and since
/// replaced. Once catalogs here have said when they were made, one that doesn't isn't taken.
fn check_fresh(store: &Store, from: &str, sha: &str, made: Option<u64>) -> Result<()> {
    let seen = read_seen(store);
    let held = "the catalog wasn't updated";
    match (made, seen.made) {
        (Some(m), Some(had)) if m < had => bail!(
            "{held}: {from} serves one made {}, older than the one this computer has ({}). The one here stays; nami tries again at the next update.",
            crate::openpgp::date(m),
            crate::openpgp::date(had)
        ),
        (Some(_), _) => return Ok(()),
        (None, Some(had)) => bail!("{held}: {from} doesn't say when it was made, though the one here does ({}). The one here stays.", crate::openpgp::date(had)),
        (None, None) => {}
    }
    if seen.took.last().map(String::as_str) != Some(sha) && seen.took.iter().any(|t| t == sha) {
        bail!("{held}: {from} serves an older catalog, one this computer had before the one it has now. The one here stays; nami tries again at the next update.");
    }
    Ok(())
}

fn note_taken(store: &Store, sha: &str, made: Option<u64>) -> Result<()> {
    let mut seen = read_seen(store);
    if seen.took.last().map(String::as_str) != Some(sha) {
        seen.took.push(sha.to_string());
    }
    let extra = seen.took.len().saturating_sub(SEEN_KEEP);
    seen.took.drain(..extra);
    seen.made = seen.made.max(made);
    write_atomic(&crate::layout::catalog(&store.var_dir()).join(SEEN_FILE), &serde_json::to_vec_pretty(&seen)?)
}

impl Index {
    fn signed_words(signer: &str, keys: &crate::catalog::CatalogKeys, more: &str) -> String {
        match keys.signer_words(signer).as_str() {
            "namios.dev" => format!("✓ Catalog verified{more}"),
            who => format!("catalog signed by {who}{more}"),
        }
    }

    pub fn load(store: &Store) -> Result<Self> {
        let path = crate::layout::catalog(&store.var_dir()).join("index.json");
        if !path.exists() {
            bail!("no package index yet; run `nami update --from <index-url-or-file>`");
        }
        let catalog = Catalog::open(&path, Some(&Self::idx_cache(store))).context("reading the package index")?;
        Ok(Self::with(store, catalog))
    }

    fn idx_cache(store: &Store) -> PathBuf {
        store.cache_dir().join("catalogs")
    }

    fn with(store: &Store, catalog: Catalog) -> Self {
        let parsed = vec![OnceLock::new(); catalog.len()];
        Index { catalog, parsed, icons: crate::layout::cache(&store.var_dir()).join("icons"), history: History::new(store) }
    }

    /// Another platform's catalog, already checked (`nami bundle --arch`). Without version
    /// histories: this computer's name its own platform's builds.
    pub fn from_json(store: &Store, data: &[u8]) -> Result<Self> {
        let mut index = Self::with(store, Catalog::from_vec(data.to_vec()).context("parsing package index")?);
        index.history = History::none(store);
        Ok(index)
    }

    /// The same, with the versions its own release has beside it.
    pub fn from_json_with_versions(store: &Store, data: &[u8], from: &str, system: &str) -> Result<Self> {
        let mut index = Self::from_json(store, data)?;
        if from.starts_with("https://") && let Some((dir, _)) = from.rsplit_once('/') {
            let folder = if system == "x86_64-linux" { "versions".to_string() } else { format!("versions-{system}") };
            let source = format!("{dir}/{folder}");
            let of = |dir: PathBuf| dir.join("versions").join(&crate::catalog::sha256_hex(source.as_bytes())[..16]);
            index.history = History { cache: of(store.cache_dir()), shared: of(crate::layout::cache(&store.var_dir())), source: Some(source), ..History::none(store) };
        }
        Ok(index)
    }

    /// Fetch an index (URL or file), check `<from>.sig` against the trusted
    /// keys, and install it. `unsigned` is for local builds.
    pub fn update(store: &Store, from: &str, unsigned: bool) -> Result<usize> {
        let n = Self::fetch_resolved(store, from, unsigned)?;
        write_atomic(&crate::layout::catalog(&store.var_dir()).join("index-source"), from.as_bytes())?;
        let marker = crate::layout::catalog(&store.var_dir()).join("index-unsigned-ok");
        if unsigned {
            write_atomic(&marker, from.as_bytes())?;
        } else {
            let _ = fs::remove_file(marker);
        }
        Ok(n)
    }

    pub fn refresh(store: &Store) -> Result<usize> {
        let from = std::fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source"))
            .map_err(|_| anyhow!("no index source recorded; root has to run `nami update --from ...` once"))?;
        let from = from.trim();
        let unsigned = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-unsigned-ok")).is_ok_and(|s| s.trim() == from);
        Self::fetch_resolved(store, from, unsigned)
    }

    /// `from` is an index, or a channel file naming the current release folder.
    /// The exact release is recorded (`index-resolved`) for projects' locks.
    fn fetch_resolved(store: &Store, from: &str, unsigned: bool) -> Result<usize> {
        let release = Self::channel_release(store, from, false)?;
        let index = release.as_deref().map_or_else(|| from.to_string(), Self::index_in);
        let n = Self::fetch(store, &index, unsigned)?;
        // Only once the new catalog is here: an older one's builds aren't in the new release.
        if let Some(dir) = release {
            write_atomic(&crate::layout::catalog(&store.var_dir()).join("drvs-source"), format!("{dir}/{}", beside("drvs")).as_bytes())?;
            let _ = fs::remove_dir_all(crate::layout::cache(&store.var_dir()).join("drvs")); // cached definitions are per index
        }
        write_atomic(&crate::layout::catalog(&store.var_dir()).join("index-resolved"), index.as_bytes())?;
        let dir = index.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        write_atomic(&crate::layout::catalog(&store.var_dir()).join("versions-source"), format!("{dir}/{}", beside("versions")).as_bytes())?;
        Ok(n)
    }

    fn index_in(release: &str) -> String {
        format!("{release}/index-{}.json.xz", crate::index::SYSTEM)
    }

    /// The exact release the catalog here is from.
    pub fn resolved(store: &Store) -> Option<String> {
        fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-resolved")).ok().map(|s| s.trim().to_string())
    }

    /// When the newest catalog taken here was made, as its signature says.
    pub fn made(store: &Store) -> Option<u64> {
        read_seen(store).made
    }

    /// The channel's release, when it isn't the one here. None for a catalog that isn't a
    /// channel's (a file, or one exact release).
    pub fn newer_release(store: &Store) -> Result<Option<String>> {
        let Ok(from) = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source")) else { return Ok(None) };
        let Some(dir) = Self::channel_release(store, from.trim(), true)? else { return Ok(None) };
        Ok((Self::resolved(store) != Some(Self::index_in(&dir))).then_some(dir))
    }

    /// `checking`: only whether there's a newer one. It waits a few seconds at most, and the
    /// site doesn't count it as the day's update check (`via=fresh`, site/worker.js).
    fn channel_release(store: &Store, from: &str, checking: bool) -> Result<Option<String>> {
        let name = from.rsplit('/').next().unwrap_or(from);
        if name.ends_with(".json") || name.ends_with(".json.xz") || name.ends_with(".xz") {
            return Ok(None);
        }
        // This platform's own channel file first. The update check counts
        // test computers by it (site::counted).
        let read = |url: &str| -> Result<Option<Vec<u8>>> {
            let url = crate::site::counted(store, url);
            if !checking || !url.starts_with("http") {
                return Self::read_source(store, &url);
            }
            let url = format!("{url}{}via=fresh", if url.contains('?') { '&' } else { '?' });
            match store.http().get(&url).timeout(std::time::Duration::from_secs(4)).call() {
                Ok(r) => {
                    let mut data = Vec::new();
                    r.into_reader().take(4096).read_to_end(&mut data)?;
                    Ok(Some(data))
                }
                Err(crate::net::Error::Status(404, _)) => Ok(None),
                Err(e) => Err(e).with_context(|| format!("fetching {from}")),
            }
        };
        let own = match channel_for_system(from) {
            Some(own) => read(&own)?,
            None => None,
        };
        let text = match own {
            Some(t) => t,
            None => read(from)?.ok_or_else(|| anyhow!("{from} doesn't exist"))?,
        };
        let release = String::from_utf8_lossy(&text).trim().to_string();
        anyhow::ensure!(
            !release.is_empty() && release.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
            "{from} isn't a channel (it should name a release directory)"
        );
        let parent = from.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        Ok(Some(format!("{parent}/{release}")))
    }

    fn read_source(store: &Store, from: &str) -> Result<Option<Vec<u8>>> {
        let mut data = Vec::new();
        if from.starts_with("https://") || from.starts_with("http://") {
            match store.http().get(from).call() {
                Ok(r) => r.into_reader().read_to_end(&mut data)?,
                Err(crate::net::Error::Status(404, _)) => return Ok(None),
                Err(e) => return Err(e).with_context(|| format!("fetching {from}")),
            };
        } else {
            match fs::File::open(Path::new(from)) {
                Ok(mut f) => f.read_to_end(&mut data)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e).with_context(|| format!("opening {from}")),
            };
        }
        Ok(Some(data))
    }

    fn fetch(store: &Store, from: &str, unsigned: bool) -> Result<usize> {
        match Self::fetch_patched(store, from) {
            Ok(Some(n)) => return Ok(n),
            Ok(None) => {}
            Err(e) if e.downcast_ref::<crate::catalog::Untrusted>().is_some() => return Err(Self::untrusted(store, from, e)),
            Err(e) => crate::say!("note: {e:#}; downloading the whole catalog"),
        }
        let raw = Self::read_source(store, from)?.ok_or_else(|| anyhow!("{from} doesn't exist"))?;
        let signed = match Self::read_source(store, &format!("{from}.sig"))? {
            Some(sig) => {
                let keys = crate::catalog::CatalogKeys::of(store);
                let sig = String::from_utf8_lossy(&sig).into_owned();
                let signer = match keys.verify(&raw, &sig) {
                    Ok(signer) => signer,
                    Err(e) if e.downcast_ref::<crate::catalog::Untrusted>().is_some() => return Err(Self::untrusted(store, from, e)),
                    Err(e) => return Err(e.context(format!("{from}: signature check failed"))),
                };
                crate::say!("{}", Self::signed_words(&signer, &keys, ""));
                Some(sig)
            }
            None if unsigned => {
                crate::say!("warning: {from} isn't signed; accepted because of --unsigned");
                None
            }
            None => anyhow::bail!("{from} isn't signed ({from}.sig is missing); use a signed catalog, or pass --unsigned for one you built yourself"),
        };
        let mut reader: Box<dyn Read> = if from.ends_with(".xz") { Box::new(liblzma::read::XzDecoder::new(&raw[..])) } else { Box::new(&raw[..]) };
        let mut data = Vec::new();
        reader.read_to_end(&mut data)?;
        Self::install(store, from, &data, signed.as_deref())
    }

    /// When the server signed the new catalog's JSON: nothing to download if
    /// it's the same, else a zstd patch from the one here, checked against
    /// that signature. None: download the whole catalog.
    fn fetch_patched(store: &Store, from: &str) -> Result<Option<usize>> {
        let Some(json_from) = from.strip_suffix(".xz").filter(|f| f.ends_with(".json")) else { return Ok(None) };
        let Ok(have) = Catalog::open(&crate::layout::catalog(&store.var_dir()).join("index.json"), None) else { return Ok(None) };
        let Some(sig) = Self::read_source(store, &format!("{json_from}.sig"))? else { return Ok(None) };
        let sig = String::from_utf8_lossy(&sig).into_owned();
        let keys = crate::catalog::CatalogKeys::of(store);
        let same = match keys.verify_sha256(&have.sha256(), &sig) {
            // Signed by a key not trusted here: neither a patch nor the whole catalog will do.
            Err(e) if e.downcast_ref::<crate::catalog::Untrusted>().is_some() => return Err(e),
            same => same,
        };
        if let Ok(signer) = same {
            crate::say!("{}", Self::signed_words(&signer, &keys, "; it hasn't changed"));
            // Its caches are trusted now, if it was taken unsigned before.
            let named: Vec<Package> = (0..have.len())
                .filter(|i| have.record(*i).flags & crate::index_file::NAMES_CACHE != 0)
                .filter_map(|i| serde_json::from_slice(have.value(i)).ok())
                .collect();
            Self::trust_caches(store, catalog_caches(named.iter()), !named.is_empty(), true)?;
            let icons = Self::icons_named(&have);
            let n = have.len();
            drop(have);
            Self::fetch_icons(store, from, &icons)?;
            return Ok(Some(n));
        }
        let dir = from.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        let Some(patch) = Self::read_source(store, &format!("{dir}/patches/{}.zst", have.sha256()))? else { return Ok(None) };
        let data = apply_patch(have.json(), &patch).context("applying the catalog's patch")?;
        drop(have);
        let signer = keys.verify(&data, &sig).context("the patched catalog isn't the one signed")?;
        crate::say!("{}", Self::signed_words(&signer, &keys, &format!("; {} KB of changes", patch.len().div_ceil(1024))));
        Self::install(store, from, &data, Some(&sig)).map(Some)
    }

    /// A catalog signed by a key this computer doesn't trust: the one here
    /// stays, and what to do about it. Any other error as it is.
    fn untrusted(store: &Store, from: &str, e: anyhow::Error) -> anyhow::Error {
        let Some(u) = e.downcast_ref::<crate::catalog::Untrusted>() else { return e };
        let source = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source")).map(|s| s.trim().to_string()).unwrap_or_else(|_| from.to_string());
        anyhow!(
            "the catalog wasn't updated: it's signed by {:?}, a key this computer doesn't trust. A newer nami may know it: sudo nami self-update. To trust the key yourself: sudo nami update --from {source} --trust {}:<key>",
            u.signer,
            u.signer
        )
    }

    /// `sig`: the signature it came with, checked already; None when taken unsigned.
    fn install(store: &Store, from: &str, data: &[u8], sig: Option<&str>) -> Result<usize> {
        let signed = sig.is_some();
        let sha = crate::catalog::sha256_hex(data);
        let stamp = sig.and_then(|s| signed_made(&crate::catalog::CatalogKeys::of(store), &sha, s));
        if signed {
            check_fresh(store, from, &sha, stamp)?;
        }
        let made = crate::index_file::make(data)?;
        let path = crate::layout::catalog(&store.var_dir()).join("index.json");
        write_atomic(&path, data)?;
        if signed {
            note_taken(store, &sha, stamp)?;
        }
        // If it can't be kept, the next reader makes it again.
        let _ = crate::index_file::keep(&path, &made.idx);
        Self::trust_caches(store, made.caches.clone(), made.any_cache, signed)?;
        Self::keep_catalog(&crate::layout::cache(&store.var_dir()).join("menus"), Some(&path), data, &made.idx)?;
        let catalog = Catalog::open(&path, None)?;
        let icons = Self::icons_named(&catalog);
        Self::fetch_icons(store, from, &icons)?;
        Ok(made.count)
    }

    /// Use the caches a signed catalog names: whoever signs it already decides
    /// what `nami install <name>` means, so their cache adds no trust.
    /// An unsigned catalog names no caches.
    fn trust_caches(store: &Store, named: Vec<Cache>, any_cache: bool, signed: bool) -> Result<()> {
        let file = crate::layout::catalog_caches(&store.var_dir());
        let caches = if signed { named } else { Vec::new() };
        if caches.is_empty() {
            if !signed && any_cache {
                crate::say!("warning: the catalog isn't signed, so the binary caches it names aren't used");
            }
            if file.exists() {
                fs::remove_file(&file)?;
            }
        } else {
            write_atomic(&file, &serde_json::to_vec_pretty(&caches)?)?;
        }
        store.reload_caches()
    }

    /// Keep a copy of each catalog by sha256, so pinned projects work after
    /// the catalog moves on. The newest few are kept.
    fn keep_catalog(dir: &Path, linked: Option<&Path>, data: &[u8], idx: &[u8]) -> Result<()> {
        fs::create_dir_all(dir)?;
        let sha = crate::catalog::sha256_hex(data);
        let kept = dir.join(format!("{sha}.json"));
        let tmp = dir.join(format!("{sha}.json.{}.tmp", std::process::id()));
        let _ = fs::remove_file(&tmp);
        match linked.map(|l| fs::hard_link(l, &tmp)) {
            Some(Ok(())) => fs::rename(&tmp, &kept)?,
            _ => write_atomic(&kept, data)?,
        }
        crate::index_file::keep(&kept, idx)?;
        let _ = fs::remove_file(dir.join(format!("{sha}.gone")));
        let mut kept: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(dir)?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        kept.sort();
        for (_, old) in kept.iter().rev().skip(6) {
            let _ = fs::remove_file(old);
            let _ = fs::remove_file(old.with_extension("idx"));
            let _ = fs::remove_file(old.with_extension("idx-tie"));
        }
        Ok(())
    }

    /// The catalog with this sha256: current, kept, or fetched again from
    /// `source` and checked by signature, then sha256.
    pub fn load_pinned(store: &Store, sha256: &str, source: Option<&str>) -> Result<Self> {
        ensure!(sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()), "bad catalog hash in the lock");
        let cache = Self::idx_cache(store);
        let candidates = [
            crate::layout::catalog(&store.var_dir()).join("index.json"),
            crate::layout::cache(&store.var_dir()).join("menus").join(format!("{sha256}.json")),
            store.cache_dir().join("menus").join(format!("{sha256}.json")),
        ];
        for c in candidates.iter().filter(|c| c.exists()) {
            if let Ok(catalog) = Catalog::open(c, Some(&cache))
                && catalog.sha256() == sha256 {
                    return Ok(Self::with(store, catalog));
                }
        }
        let source = source.ok_or_else(|| anyhow!("the pinned catalog isn't on this computer, and the lock doesn't say where it came from"))?;
        // The server had another under that name lately: don't ask again,
        // or every `nami run` would download it.
        let gone = store.cache_dir().join("menus").join(format!("{sha256}.gone"));
        let recent = fs::metadata(&gone).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < GONE_FOR));
        if recent && fs::read_to_string(&gone).is_ok_and(|s| s == source) {
            bail!("{source} now serves a different catalog than the one pinned");
        }
        let raw = Self::read_source(store, source)?.ok_or_else(|| anyhow!("{source} doesn't exist any more"))?;
        let system_source = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-source")).unwrap_or_default();
        let resolved = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-resolved")).unwrap_or_default();
        let from_system = system_source.trim() == source || resolved.trim() == source;
        let unsigned_ok = from_system && fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("index-unsigned-ok")).is_ok_and(|s| s.trim() == system_source.trim());
        match Self::read_source(store, &format!("{source}.sig"))? {
            Some(sig) => {
                crate::catalog::CatalogKeys::of(store).verify(&raw, &String::from_utf8_lossy(&sig)).with_context(|| format!("{source}: signature check failed"))?;
            }
            None => ensure!(unsigned_ok, "{source} isn't signed, and this computer doesn't accept it unsigned"),
        }
        let mut reader: Box<dyn Read> = if source.ends_with(".xz") { Box::new(liblzma::read::XzDecoder::new(&raw[..])) } else { Box::new(&raw[..]) };
        let mut data = Vec::new();
        reader.read_to_end(&mut data)?;
        if crate::catalog::sha256_hex(&data) != sha256 {
            let _ = fs::create_dir_all(store.cache_dir().join("menus")).and_then(|_| fs::write(&gone, source));
            bail!("{source} now serves a different catalog than the one pinned");
        }
        let made = crate::index_file::make(&data)?;
        let dir = store.cache_dir().join("menus");
        Self::keep_catalog(&dir, None, &data, &made.idx)?;
        Ok(Self::with(store, Catalog::open(&dir.join(format!("{sha256}.json")), Some(&cache))?))
    }

    /// (name in the icons folder, sha256). A Mac's catalog adds Homebrew's casks.
    fn icons_named(catalog: &Catalog) -> Vec<(String, String)> {
        let mut icons: Vec<(String, String)> = catalog.icons().into_iter().filter(|(a, _)| *a != crate::casks::ICONS_ENTRY).map(|(a, s)| (a.to_string(), s.to_string())).collect();
        if let Some(i) = catalog.find(crate::casks::ICONS_ENTRY) {
            icons.extend(crate::casks::named_icons(catalog.value(i)));
        }
        icons
    }

    /// Each icon is kept only if its sha256 matches the signed index, so the
    /// server needn't be trusted. A few missing ones come one at a time from
    /// `menu/objects/`; many, or an older server, means one icons.tar.
    fn fetch_icons(store: &Store, from: &str, icons: &[(String, String)]) -> Result<()> {
        if icons.is_empty() {
            return Ok(());
        }
        let dest = crate::layout::cache(&store.var_dir()).join("icons");
        let have = |attr: &str, sha: &str| {
            ["png", "svg"].iter().any(|ext| fs::read(dest.join(format!("{attr}.{ext}"))).is_ok_and(|b| crate::catalog::sha256_hex(&b) == sha))
        };
        let missing: Vec<&(String, String)> = icons.iter().filter(|(a, sha)| !have(a, sha)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        let own_source = fs::read_to_string(crate::layout::catalog(&store.var_dir()).join("icons-source")).ok();
        let dir = from.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        if own_source.is_none() && missing.len() <= ICONS_ONE_BY_ONE && dest.is_dir() {
            let objects = format!("{}/objects", dir.rsplit_once('/').map(|(d, _)| d).unwrap_or(".."));
            if Self::fetch_icons_one_by_one(store, &objects, &dest, icons, &missing) {
                crate::say!("{} app icons, {} new", icons.len(), missing.len());
                return Ok(());
            }
        }
        let source = match own_source {
            Some(s) => s.trim().to_string(),
            // The release folder may be Linux's too.
            None if SYSTEM != "x86_64-linux" => format!("{dir}/{}", icons_tar()),
            None => {
                // Next to the index: 128px icons (published), else the full set.
                match Self::read_source(store, &format!("{dir}/icons-128.tar")) {
                    Ok(Some(_)) => format!("{dir}/icons-128.tar"),
                    _ => format!("{dir}/icons.tar"),
                }
            }
        };
        let tar = match Self::read_source(store, &source) {
            Ok(Some(tar)) => tar,
            Ok(None) => {
                crate::say!("warning: {source} is missing; apps show without icons");
                return Ok(());
            }
            Err(e) => {
                crate::say!("warning: no app icons ({e:#}); `nami update --refresh` tries again");
                return Ok(());
            }
        };
        let wanted: std::collections::HashMap<&str, &str> = icons.iter().map(|(a, s)| (a.as_str(), s.as_str())).collect();
        let fresh = crate::layout::cache(&store.var_dir()).join("icons.new");
        let _ = fs::remove_dir_all(&fresh);
        fs::create_dir_all(&fresh)?;
        let mut kept = 0;
        for (name, body) in tar_entries(&tar) {
            let Some(attr) = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")) else { continue };
            let want = wanted.get(attr).copied();
            if attr.contains('/') || attr.starts_with('.') || want.is_none() {
                continue;
            }
            if want == Some(crate::catalog::sha256_hex(body).as_str()) {
                fs::write(fresh.join(&name), body)?;
                kept += 1;
            } else {
                crate::say!("warning: icon for {attr} doesn't match the catalog; skipped");
            }
        }
        let _ = fs::remove_dir_all(&dest);
        fs::rename(&fresh, &dest)?;
        crate::say!("{kept} app icons");
        Ok(())
    }

    /// False if any can't be had (a server without objects): then the whole tar.
    fn fetch_icons_one_by_one(store: &Store, objects: &str, dest: &Path, icons: &[(String, String)], missing: &[&(String, String)]) -> bool {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let failed = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..8.min(missing.len()) {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((attr, sha)) = missing.get(i) else { break };
                    if failed.load(std::sync::atomic::Ordering::Relaxed) || attr.contains('/') || attr.starts_with('.') {
                        failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    let ok = Self::read_source(store, &format!("{objects}/{sha}")).ok().flatten().filter(|b| crate::catalog::sha256_hex(b) == *sha).is_some_and(|body| {
                        let ext = if body.starts_with(b"\x89PNG\r\n\x1a\n") { "png" } else { "svg" };
                        let other = if ext == "png" { "svg" } else { "png" };
                        let _ = fs::remove_file(dest.join(format!("{attr}.{other}")));
                        write_atomic(&dest.join(format!("{attr}.{ext}")), &body).is_ok()
                    });
                    if !ok {
                        failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        });
        if failed.into_inner() {
            return false;
        }
        let wanted: HashSet<&str> = icons.iter().map(|(a, _)| a.as_str()).collect();
        for e in fs::read_dir(dest).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let attr = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")).unwrap_or(&name);
            if !wanted.contains(attr) {
                let _ = fs::remove_file(e.path());
            }
        }
        true
    }

    /// The raw JSON of an entry, including fields no `Package` reads.
    pub fn raw(&self, name: &str) -> Option<&[u8]> {
        self.catalog.find(name).map(|i| self.catalog.value(i))
    }

    pub fn icon(&self, attr: &str) -> Option<std::path::PathBuf> {
        let i = self.catalog.find(attr)?;
        if self.catalog.record(i).icon.is_empty() {
            return None;
        }
        ["png", "svg"].iter().map(|ext| self.icons.join(format!("{attr}.{ext}"))).find(|p| p.exists())
    }

    /// A package, or `firefox@150`: the newest ready-built 150.x.
    pub fn get(&self, attr: &str) -> Result<&Package> {
        let (name, wanted) = split_version(attr);
        let Some(wanted) = wanted else { return self.get_plain(name) };
        if let Some(p) = self.history.picked.lock().unwrap().get(attr) {
            return Ok(p);
        }
        let catalog = self.get_plain(name);
        // Candidates: the catalog's version, its history (a removed package has
        // only that), and siblings: nixpkgs keeps some versions under their own
        // names, and nodejs_16's 16.20 is newer than nodejs' 16.17.
        let mut found: Vec<&Package> = Vec::new();
        if let Ok(base) = catalog
            && version_matches(&crate::query::version_of(&base.name), wanted) {
                found.push(base);
            }
        let versions = match catalog {
            Ok(_) => self.history.list(name)?,
            Err(_) => self.history.list(name).unwrap_or_default(),
        };
        if let Some(v) = newest_fitting(&versions, wanted) {
            let base = catalog.as_ref().map_or_else(|_| bare(name), |b| (*b).clone());
            found.push(from_history(&base, v).with_context(|| format!("{name} {wanted}"))?);
        }
        found.extend(self.sibling(name, wanted));
        if let Some(p) = found.into_iter().max_by_key(|p| version_key(&crate::query::version_of(&p.name))) {
            let p: &'static Package = Box::leak(Box::new(p.clone()));
            self.history.picked.lock().unwrap().insert(attr.to_string(), p);
            return Ok(p);
        }
        let base = catalog?;
        let mut have: Vec<String> = vec![crate::query::version_of(&base.name)];
        have.extend(versions.iter().map(|v| v.0.clone()));
        have.extend(self.siblings(name).iter().filter_map(|s| self.get_plain(s).ok()).map(|p| crate::query::version_of(&p.name)));
        bail!("{name} {wanted}: not a version the catalog has (it has {}); `nami versions {name}` lists them", version_lines(have))
    }

    /// Versioned siblings: nodejs -> nodejs_20, nodejs_22; python3 -> python312.
    pub fn siblings(&self, name: &str) -> Vec<&str> {
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let c = &self.catalog;
        (c.first_from(stem)..c.len())
            .map(|i| c.name(i))
            .take_while(|a| a.starts_with(stem))
            .filter(|a| *a != name)
            .filter(|a| a.strip_prefix(stem).is_some_and(|rest| {
                let rest = rest.strip_prefix('_').unwrap_or(rest);
                rest.starts_with(|c: char| c.is_ascii_digit()) && rest.chars().all(|c| c.is_ascii_digit() || c == '_')
            }))
            .collect()
    }

    /// The newest fitting sibling, including ones nixpkgs has since removed
    /// (nodejs_16, python38).
    fn sibling(&self, name: &str, wanted: &str) -> Option<&Package> {
        let siblings = self.siblings(name);
        let mut found: Vec<&Package> = siblings
            .iter()
            .filter_map(|s| self.get_plain(s).ok())
            .filter(|p| version_matches(&crate::query::version_of(&p.name), wanted))
            .collect();
        let digits: String = wanted.chars().filter(char::is_ascii_digit).collect();
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let parts: Vec<&str> = wanted.split('.').collect();
        let mut candidates: Vec<String> = siblings
            .iter()
            .filter(|s| digits.starts_with(&s[stem.len()..].chars().filter(char::is_ascii_digit).collect::<String>()))
            .map(|s| s.to_string())
            .collect();
        let (major, minor) = (parts[0], parts.get(1).copied());
        candidates.extend([format!("{name}_{major}"), format!("{stem}_{major}"), format!("{stem}{major}")]);
        if let Some(minor) = minor {
            candidates.extend([format!("{stem}{major}{minor}"), format!("{stem}_{major}_{minor}"), format!("{stem}{major}_{minor}")]);
        }
        let mut tried = HashSet::new();
        for c in candidates {
            if c == name || !tried.insert(c.clone()) {
                continue;
            }
            let Ok(versions) = self.history.list(&c) else { continue };
            if let Some(v) = newest_fitting(&versions, wanted) {
                let base = self.get_plain(&c).or_else(|_| self.get_plain(name)).cloned().unwrap_or_else(|_| bare(&c));
                found.extend(from_history(&base, v).ok());
            }
        }
        found.into_iter().max_by_key(|p| version_key(&crate::query::version_of(&p.name)))
    }

    /// Newest first; the catalog's own version has no date or revision.
    pub fn versions(&self, attr: &str) -> Result<Vec<Version>> {
        let mut out = Vec::new();
        match self.get_plain(attr) {
            Ok(base) => out.push(Version(crate::query::version_of(&base.name), String::new(), String::new(), BTreeMap::new())),
            Err(e) if self.history.list(attr).map_or(true, |h| h.is_empty()) => return Err(e),
            Err(_) => {}
        }
        for v in self.history.list(attr)? {
            if !out.iter().any(|have| have.0 == v.0) {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// The newest version of `name` before the catalog's own that is here or in a binary cache: for
    /// one whose newest nixpkgs couldn't build. Within its version constraint (`nodejs@22`), newer
    /// than `than`. None when there is none, or its earlier versions can't be looked up.
    pub fn newest_had(&self, store: &Store, name: &str, than: Option<&str>) -> Option<&Package> {
        /// (Each asks the caches: a package that hasn't been built for this long isn't worth more.)
        const TRIES: usize = 30;
        let name = strip_nixpkgs(name);
        let (attr, wanted) = split_version(name);
        let own = crate::query::version_of(&self.get(name).ok()?.name);
        let versions = self.versions(attr).ok()?;
        let mut earlier: Vec<&Version> = versions
            .iter()
            .filter(|v| !v.3.is_empty() && v.0 != own && version_key(&v.0) < version_key(&own))
            .filter(|v| wanted.is_none_or(|w| version_matches(&v.0, w)))
            .filter(|v| than.is_none_or(|t| version_key(&v.0) > version_key(t)))
            .collect();
        // (A history is by date, and an older line can have the newest date.)
        earlier.sort_by_key(|v| std::cmp::Reverse(version_key(&v.0)));
        for v in earlier.into_iter().take(TRIES) {
            let Ok(p) = self.get(&format!("{attr}@{}", v.0)) else { continue };
            let paths = p.install_paths();
            if !paths.is_empty() && paths.iter().all(|p| store.is_valid(crate::store::base_name(p)) || store.in_a_cache(crate::store::base_name(p)).unwrap_or(false)) {
                return Some(p);
            }
        }
        None
    }

    /// Without the network, for tab completion.
    pub fn versions_here(&self, attr: &str) -> Option<Vec<Version>> {
        let earlier = self.history.list_here(attr)?;
        let mut out: Vec<Version> = self.find(attr).map(|base| Version(crate::query::version_of(&base.name), String::new(), String::new(), BTreeMap::new())).into_iter().collect();
        for v in earlier {
            if !out.iter().any(|have| have.0 == v.0) {
                out.push(v);
            }
        }
        Some(out)
    }

    pub fn package_at(&self, i: usize) -> Option<&Package> {
        self.parsed.get(i)?.get_or_init(|| serde_json::from_slice(self.catalog.value(i)).ok().map(Box::new)).as_deref()
    }

    pub fn find(&self, attr: &str) -> Option<&Package> {
        self.package_at(self.catalog.find(attr)?)
    }

    fn get_plain(&self, attr: &str) -> Result<&Package> {
        self.find(attr).ok_or_else(|| {
            let close: Vec<&str> = self.search(attr).take(5).map(|(a, _)| a).collect();
            let hint = format!("`nami search {attr}` looks for it.");
            if close.is_empty() {
                crate::errors::coded_hint(crate::errors::Code::NotFound, format!("unknown package {attr:?}"), hint)
            } else {
                crate::errors::coded_hint(crate::errors::Code::NotFound, format!("unknown package {attr:?}; did you mean: {}", close.join(", ")), hint)
            }
        })
    }

    pub fn len(&self) -> usize {
        self.catalog.len()
    }

    /// None when the compact form was made by an older nami.
    pub fn installable(&self) -> Option<usize> {
        self.catalog.installable()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        (0..self.catalog.len()).map(|i| self.catalog.name(i))
    }

    pub fn records(&self) -> impl Iterator<Item = (usize, &str, crate::index_file::Record<'_>)> {
        (0..self.catalog.len()).map(|i| (i, self.catalog.name(i), self.catalog.record(i)))
    }

    /// Parses every package: slow; `names` and `records` aren't.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Package)> {
        (0..self.catalog.len()).filter_map(|i| Some((self.catalog.name(i), self.package_at(i)?)))
    }

    pub fn search<'a>(&'a self, term: &'a str) -> impl Iterator<Item = (&'a str, &'a Package)> + 'a {
        let term = term.to_lowercase();
        (0..self.catalog.len())
            .filter(move |i| self.catalog.name(*i).to_lowercase().contains(&term))
            .filter_map(|i| Some((self.catalog.name(i), self.package_at(i)?)))
    }
}

/// Applies a zstd `--patch-from` patch, using no more memory than the new catalog.
fn apply_patch(old: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    use zstd::zstd_safe::{DCtx, DParameter};
    let size = zstd::zstd_safe::get_frame_content_size(patch).ok().flatten().ok_or_else(|| anyhow!("the patch doesn't say how big the catalog is"))?;
    ensure!(size < 1 << 32, "the patched catalog would be too big");
    let mut out: Vec<u8> = Vec::with_capacity(size as usize);
    let mut dctx = DCtx::create();
    dctx.set_parameter(DParameter::WindowLogMax(31)).map_err(|e| anyhow!("zstd: {}", zstd::zstd_safe::get_error_name(e)))?;
    dctx.ref_prefix(old).map_err(|e| anyhow!("zstd: {}", zstd::zstd_safe::get_error_name(e)))?;
    dctx.decompress(&mut out, patch).map_err(|e| anyhow!("zstd: {}", zstd::zstd_safe::get_error_name(e)))?;
    ensure!(out.len() as u64 == size, "the patch made a catalog of the wrong size");
    Ok(out)
}

/// For `nami catalog patch`, which packaging/publish.sh runs.
pub fn make_patch(old: &[u8], new: &[u8]) -> Result<Vec<u8>> {
    Ok(crate::bundle_delta::make(old, new, 19)?)
}

fn tar_entries(data: &[u8]) -> Vec<(String, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 512 <= data.len() {
        let h = &data[at..at + 512];
        if h.iter().all(|&b| b == 0) {
            break;
        }
        let field = |r: std::ops::Range<usize>| String::from_utf8_lossy(&h[r]).trim_end_matches('\0').trim().to_string();
        let (name, prefix) = (field(0..100), field(345..500));
        let size = usize::from_str_radix(&field(124..136), 8).unwrap_or(0);
        let start = at + 512;
        let Some(body) = data.get(start..start + size) else { break };
        if matches!(h[156], b'0' | 0) {
            out.push((if prefix.is_empty() { name } else { format!("{prefix}/{name}") }, body));
        }
        at = start + size.div_ceil(512) * 512;
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_version_histories_are_next_to_the_catalog() {
        assert_eq!(super::versions_next_to(&format!("https://x/menu/abc/index-{}.json.xz\n", crate::index::SYSTEM)), Some(format!("https://x/menu/abc/{}", super::beside("versions"))));
        assert_eq!(super::versions_next_to("index.json"), None);
    }

    use super::*;

    fn catalog(cache_url: &str, key: &str) -> String {
        serde_json::json!({
            "hello": {"name": "hello-2.12", "outputs": {"out": "/nix/store/00000000000000000000000000000000-hello-2.12"}},
            "wordcraft": {"name": "wordcraft-0.5.0", "outputs": {"out": "/nix/store/11111111111111111111111111111111-wordcraft-0.5.0"},
                "apps": ["wordcraft.desktop"], "publisher": "Storytold", "cache": {"url": cache_url, "key": key, "priority": 50}},
        })
        .to_string()
    }

    #[test]
    fn versions() {
        assert_eq!(split_version("firefox@150"), ("firefox", Some("150")));
        assert_eq!(split_version("github:o/r@v2"), ("github:o/r@v2", None));
        assert_eq!(split_version("@angular/cli"), ("@angular/cli", None));
        assert_eq!(split_version("./tool@1"), ("./tool@1", None));
        assert!(version_matches("150.0.1", "150") && version_matches("150", "150") && version_matches("3.12.4", "3.12.4"));
        assert!(!version_matches("1500", "150") && !version_matches("3.12.40", "3.12.4"));
        let s = |v: &[&str]| version_lines(v.iter().map(|v| v.to_string()).collect());
        assert_eq!(s(&["24.21.0", "18.14.1", "22.1.0", "24.20.0", "22.1.0"]), "24, 22, 18, 4 versions in all");
        assert_eq!(s(&["3.12.11", "3.13.7", "3.13.6"]), "3.13, 3.12, 3 versions in all");

        // hello has had 2.12.1 and 2.10; its history is one signed shard.
        let root = std::env::temp_dir().join(format!("nami-versions-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let history = serde_json::json!({"hello": [
            ["2.12.1", "2026-05-31", "aaaa", {"out": "/nix/store/22222222222222222222222222222222-hello-2.12.1"}],
            ["2.10", "2025-01-31", "bbbb", {"out": "/nix/store/33333333333333333333333333333333-hello-2.10"}],
        ]})
        .to_string();
        let shard = &crate::catalog::sha256_hex(b"hello")[..3];
        fs::create_dir_all(root.join(format!("cat/{}", crate::index::beside("versions")))).unwrap();
        fs::write(root.join(format!("cat/{}/{shard}.json", crate::index::beside("versions"))), &history).unwrap();
        fs::write(root.join(format!("cat/{}/abc.json", crate::index::beside("versions"))), "{}").unwrap();
        let node20 = &crate::catalog::sha256_hex(b"nodejs_20")[..3];
        assert_ne!(node20, shard);
        fs::write(
            root.join(format!("cat/{}/{node20}.json", crate::index::beside("versions"))),
            serde_json::json!({"nodejs_20": [["20.19.5", "2026-04-30", "cccc", {"out": "/nix/store/55555555555555555555555555555555-nodejs-20.19.5"}]]}).to_string(),
        )
        .unwrap();
        crate::catalog::sign(&store, &root.join(format!("cat/{}", crate::index::beside("versions"))), Some("tray-1")).unwrap();
        let catalog = serde_json::json!({
            "hello": {"name": "hello-2.12.3", "outputs": {"out": "/nix/store/00000000000000000000000000000000-hello-2.12.3"}},
            "jq": {"name": "jq-1.8", "outputs": {"out": "/nix/store/44444444444444444444444444444444-jq-1.8"}},
            "nodejs": {"name": "nodejs-24.1.0", "mainProgram": "node", "outputs": {"out": "/nix/store/66666666666666666666666666666666-nodejs-24.1.0"}},
            "nodejs_22": {"name": "nodejs-22.5.0", "outputs": {"out": "/nix/store/77777777777777777777777777777777-nodejs-22.5.0"}},
        });
        let file = root.join(&format!("cat/index-{}.json", crate::index::SYSTEM));
        fs::write(&file, catalog.to_string()).unwrap();
        crate::catalog::sign(&store, &file, Some("tray-1")).unwrap();
        Index::update(&store, file.to_str().unwrap(), false).unwrap();
        let index = Index::load(&store).unwrap();

        assert_eq!(index.get("hello@2.12").unwrap().name, "hello-2.12.3", "the catalog's own, when it fits");
        assert_eq!(index.get("hello@2.12.1").unwrap().name, "hello-2.12.1");
        assert_eq!(index.get("hello@2.12.1").unwrap().install_paths(), ["/nix/store/22222222222222222222222222222222-hello-2.12.1"]);
        assert_eq!(index.get("hello@2").unwrap().name, "hello-2.12.3", "the newest 2.x");
        assert_eq!(index.get("hello@2.10").unwrap().name, "hello-2.10");
        let err = format!("{:#}", index.get("hello@3").unwrap_err());
        assert!(err.contains("it has 2.12, 2.10, 3 versions in all"), "{err}");
        assert!(index.get("jq@1.7").is_err(), "no history: only its own version");
        // nodejs_22 from the catalog, nodejs_20 from its history only.
        assert_eq!(index.get("nodejs@22").unwrap().name, "nodejs-22.5.0");
        let n20 = index.get("nodejs@20").unwrap();
        assert_eq!((n20.name.as_str(), n20.main_program.as_deref()), ("nodejs-20.19.5", Some("node")), "described as nodejs");
        assert_eq!(index.get("nodejs_20@20.19").unwrap().name, "nodejs-20.19.5");
        assert!(index.get("nodejs_20").is_err(), "not in the catalog without a version");
        assert_eq!(index.versions("nodejs_20").unwrap().len(), 1);
        assert_eq!(index.siblings("nodejs"), ["nodejs_22"]);
        assert!(version_key("1.1.1w") > version_key("1.1.1s") && version_key("1.1.1s") > version_key("1.1.1"));
        assert!(version_key("16.20.0") > version_key("16.9.1"));
        let listed: Vec<String> = index.versions("hello").unwrap().into_iter().map(|v| v.0).collect();
        assert_eq!(listed, ["2.12.3", "2.12.1", "2.10"]);
        let cached: Vec<String> = fs::read_dir(store.cache_dir().join("versions")).unwrap().flatten()
            .flat_map(|d| fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned())).collect();
        assert!(cached.contains(&format!("{shard}.json")) && !cached.contains(&"abc.json".to_string()), "{cached:?}");

        // A shard changed after signing is refused.
        fs::write(root.join(format!("cat/{}/{shard}.json", crate::index::beside("versions"))), history.replace("2.10", "6.66")).unwrap();
        let _ = fs::remove_dir_all(store.cache_dir().join("versions"));
        let index = Index::load(&store).unwrap();
        assert!(format!("{:#}", index.get("hello@2.10").unwrap_err()).contains("signature check failed"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_newest_that_can_be_had() {
        let root = std::env::temp_dir().join(format!("nami-newest-had-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        // No cache has 16.0 (the catalog's) or 15.9; 15.2.0 is in one, and 14.0 in none.
        let path = |hash: &str, v: &str| format!("/nix/store/{hash}-ripgrep-{v}");
        let (b, c, d) = ("b".repeat(32), "c".repeat(32), "d".repeat(32));
        let versions = root.join(format!("cat/{}", crate::index::beside("versions")));
        fs::create_dir_all(&versions).unwrap();
        let history = serde_json::json!({"ripgrep": [
            ["14.0", "2026-06-30", "cccc", {"out": path(&d, "14.0")}],
            ["15.9", "2026-05-31", "aaaa", {"out": path(&c, "15.9")}],
            ["15.2.0", "2026-01-31", "bbbb", {"out": path("knhpzwcavw3d68lcq14f71d4ag8ykgz1", "15.2.0")}],
        ]});
        fs::write(versions.join(format!("{}.json", &crate::catalog::sha256_hex(b"ripgrep")[..3])), history.to_string()).unwrap();
        crate::catalog::sign(&store, &versions, Some("tray-1")).unwrap();
        let file = root.join(format!("cat/index-{}.json", crate::index::SYSTEM));
        fs::write(&file, serde_json::json!({"ripgrep": {"name": "ripgrep-16.0", "uncached": true, "outputs": {"out": path(&b, "16.0")}}}).to_string()).unwrap();
        crate::catalog::sign(&store, &file, Some("tray-1")).unwrap();
        Index::update(&store, file.to_str().unwrap(), false).unwrap();
        let mirror = root.join("mirror");
        fs::create_dir_all(&mirror).unwrap();
        fs::write(mirror.join("knhpzwcavw3d68lcq14f71d4ag8ykgz1.narinfo"), crate::narinfo::tests::RIPGREP).unwrap();
        fs::write(crate::layout::nixos_mirror(&store.var_dir()), format!("file://{}", mirror.display())).unwrap();
        store.reload_caches().unwrap();
        let index = Index::load(&store).unwrap();
        let had = |name: &str, than: Option<&str>| index.newest_had(&store, name, than).map(|p| (p.name.clone(), p.uncached));
        assert_eq!(had("ripgrep", None), Some(("ripgrep-15.2.0".into(), false)));
        assert_eq!(had("nixpkgs:ripgrep", Some("15.1")), Some(("ripgrep-15.2.0".into(), false)));
        assert_eq!(had("ripgrep", Some("15.2.0")), None, "the one installed is as new");
        assert_eq!(had("ripgrep@16", None), None, "none within its constraint");
        assert_eq!(had("nosuch", None), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_mirror_counts_only_what_is_signed() {
        let root = std::env::temp_dir().join(format!("nami-mirror-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        // A badly signed mirror is an error, never "not had", so nothing is quietly left out.
        let mirror = root.join("mirror");
        fs::create_dir_all(&mirror).unwrap();
        fs::write(mirror.join("knhpzwcavw3d68lcq14f71d4ag8ykgz1.narinfo"), crate::narinfo::tests::RIPGREP).unwrap();
        fs::write(mirror.join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.narinfo"), crate::narinfo::tests::RIPGREP.replace("knhpzwcavw3d68lcq14f71d4ag8ykgz1", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).unwrap();
        fs::write(crate::layout::nixos_mirror(&store.var_dir()), format!("file://{}", mirror.display())).unwrap();
        store.reload_caches().unwrap();
        assert!(store.in_a_cache("knhpzwcavw3d68lcq14f71d4ag8ykgz1-ripgrep-15.2.0").unwrap());
        assert!(!store.in_a_cache("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-ripgrep-15.2.0").unwrap());
        let e = store.in_a_cache("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-ripgrep-15.2.0").unwrap_err();
        assert!(format!("{e:#}").contains("signature doesn't check out"), "{e:#}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn catalog_caches_only_when_signed() {
        let root = std::env::temp_dir().join(format!("nami-catalog-caches-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let apps_key = crate::push::keygen(&store, "tray-apps-1").unwrap();
        let cat_key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &cat_key).unwrap();
        let file = root.join(&format!("index-{}.json", crate::index::SYSTEM));
        let ours = Cache { url: "https://catalog.example.org/cache".into(), key: apps_key.clone() };

        fs::write(&file, catalog("https://catalog.example.org/cache/", &apps_key)).unwrap();
        crate::catalog::sign(&store, &file, Some("tray-1")).unwrap();
        Index::update(&store, file.to_str().unwrap(), false).unwrap();
        let caches = store.caches();
        assert_eq!(caches[0].url, crate::store::NIXOS_CACHE);
        assert!(caches.contains(&ours), "{caches:?}");
        fs::write(crate::layout::nixos_mirror(&store.var_dir()), "http://127.0.0.1:5480/\n").unwrap();
        store.reload_caches().unwrap();
        let caches = store.caches();
        assert_eq!((caches[0].url.as_str(), caches[0].key.as_str()), ("http://127.0.0.1:5480", crate::store::NIXOS_CACHE_KEY));
        assert!(!caches.iter().any(|c| c.url == crate::store::NIXOS_CACHE), "{caches:?}");
        fs::remove_file(crate::layout::nixos_mirror(&store.var_dir())).unwrap();
        store.reload_caches().unwrap();
        let index = Index::load(&store).unwrap();
        assert_eq!(index.get("wordcraft").unwrap().publisher.as_deref(), Some("Storytold"));
        assert!(Store::open_direct_readonly(&root).unwrap().caches().contains(&ours));

        fs::write(&file, catalog("https://evil.example/cache", &apps_key)).unwrap();
        assert!(Index::update(&store, file.to_str().unwrap(), false).is_err());
        assert!(!store.caches().iter().any(|c| c.url.contains("evil")));

        fs::remove_file(root.join(&format!("index-{}.json.sig", crate::index::SYSTEM))).unwrap();
        Index::update(&store, file.to_str().unwrap(), true).unwrap();
        assert_eq!(store.caches().len(), 1);
        assert!(!crate::layout::catalog_caches(&store.var_dir()).exists());

        crate::push::keygen(&store, "stranger-1").unwrap();
        crate::catalog::sign(&store, &file, Some("stranger-1")).unwrap();
        assert!(Index::update(&store, file.to_str().unwrap(), false).is_err());
        assert_eq!(store.caches().len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn catalog_caches_are_web_caches_with_keys() {
        let packages: BTreeMap<String, Package> = serde_json::from_str(&catalog("/etc", "k:x")).unwrap();
        assert!(catalog_caches(packages.values()).is_empty());
        let key = format!("tray-apps-1:{}", "A".repeat(43) + "=");
        let packages: BTreeMap<String, Package> = serde_json::from_str(&catalog("https://catalog.example.org/cache", &key)).unwrap();
        assert_eq!(catalog_caches(packages.values()), vec![Cache { url: "https://catalog.example.org/cache".into(), key }]);
    }

    fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, body) in files {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[124..136].copy_from_slice(format!("{:011o}\0", body.len()).as_bytes());
            h[156] = b'0';
            out.extend(h);
            out.extend(*body);
            out.resize(out.len().div_ceil(512) * 512, 0);
        }
        out.extend([0u8; 1024]);
        out
    }

    /// A catalog published as packaging/publish.sh does. `new_server` adds
    /// signed JSON and icons by content in menu/objects/.
    fn publish(store: &Store, site: &Path, rev: &str, packages: &serde_json::Value, icons: &[(&str, &[u8])], new_server: bool) -> Vec<u8> {
        let dir = site.join("menu").join(rev);
        fs::create_dir_all(&dir).unwrap();
        let json = packages.to_string().into_bytes();
        let xz_file = dir.join(&format!("index-{}.json.xz", crate::index::SYSTEM));
        let mut xz = liblzma::write::XzEncoder::new(Vec::new(), 6);
        std::io::Write::write_all(&mut xz, &json).unwrap();
        fs::write(&xz_file, xz.finish().unwrap()).unwrap();
        // Without saying when it was made, as catalogs were signed before: tests stamp their own.
        crate::catalog::sign_made(store, &xz_file, Some("tray-1"), None).unwrap();
        let named: Vec<(String, &[u8])> = icons.iter().map(|(a, b)| (format!("{a}.png"), *b)).collect();
        fs::write(dir.join(icons_tar()), tar(&named.iter().map(|(n, b)| (n.as_str(), *b)).collect::<Vec<_>>())).unwrap();
        if new_server {
            let json_file = dir.join(&format!("index-{}.json", crate::index::SYSTEM));
            fs::write(&json_file, &json).unwrap();
            crate::catalog::sign_made(store, &json_file, Some("tray-1"), None).unwrap();
            fs::remove_file(&json_file).unwrap();
            fs::create_dir_all(site.join("menu/objects")).unwrap();
            for (_, body) in icons {
                fs::write(site.join("menu/objects").join(crate::catalog::sha256_hex(body)), body).unwrap();
            }
        }
        fs::write(site.join("menu/chan"), rev).unwrap();
        json
    }

    fn packages(version: &str, icons: &[(&str, &[u8])]) -> serde_json::Value {
        let mut p = serde_json::json!({
            "hello": {"name": format!("hello-{version}"), "outputs": {"out": format!("/nix/store/00000000000000000000000000000000-hello-{version}")}, "description": "Says hello"},
            "jq": {"name": "jq-1.8", "outputs": {"out": "/nix/store/44444444444444444444444444444444-jq-1.8"}},
        });
        for (attr, body) in icons {
            p[*attr] = serde_json::json!({"name": format!("{attr}-1"), "outputs": {}, "apps": [format!("{attr}.desktop")], "icon": crate::catalog::sha256_hex(body)});
        }
        p
    }

    #[test]
    fn a_new_catalog_comes_as_a_patch_or_whole() {
        let root = std::env::temp_dir().join(format!("nami-catalog-patch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let site = root.join("site");
        let chan = site.join("menu/chan");
        let chan = chan.to_str().unwrap();
        let installed = || fs::read(crate::layout::catalog(&store.var_dir()).join("index.json")).unwrap();
        let icon = |attr: &str| fs::read(crate::layout::cache(&store.var_dir()).join(format!("icons/{attr}.png"))).ok();

        // An old server: whole catalog, icons as one tar.
        let icons1: &[(&str, &[u8])] = &[("gimp", b"\x89PNG\r\n\x1a\ngimp1"), ("zed", b"\x89PNG\r\n\x1a\nzed1")];
        let one = publish(&store, &site, "r1", &packages("2.12", icons1), icons1, false);
        assert_eq!(Index::update(&store, chan, false).unwrap(), 4);
        assert_eq!(installed(), one);
        assert_eq!(icon("zed").as_deref(), Some(&b"\x89PNG\r\n\x1a\nzed1"[..]));
        let index = Index::load(&store).unwrap();
        assert_eq!(index.get("hello").unwrap().name, "hello-2.12");
        assert!(index.icon("gimp").is_some());

        // A newer server: a patch and only the changed icon. The whole catalog
        // and tar are absent to prove they're not used.
        let icons2: &[(&str, &[u8])] = &[("gimp", b"\x89PNG\r\n\x1a\ngimp1"), ("zed", b"\x89PNG\r\n\x1a\nzed2")];
        let two = publish(&store, &site, "r2", &packages("2.13", icons2), icons2, true);
        fs::create_dir_all(site.join("menu/r2/patches")).unwrap();
        fs::write(site.join(format!("menu/r2/patches/{}.zst", crate::catalog::sha256_hex(&one))), make_patch(&one, &two).unwrap()).unwrap();
        fs::remove_file(site.join(&format!("menu/r2/index-{}.json.xz", crate::index::SYSTEM))).unwrap();
        fs::remove_file(site.join("menu/r2").join(icons_tar())).unwrap();
        fs::remove_file(site.join(format!("menu/objects/{}", crate::catalog::sha256_hex(icons2[0].1)))).unwrap();
        assert_eq!(Index::update(&store, chan, false).unwrap(), 4);
        assert_eq!(installed(), two);
        assert_eq!(icon("zed").as_deref(), Some(&b"\x89PNG\r\n\x1a\nzed2"[..]));
        assert_eq!(icon("gimp").as_deref(), Some(&b"\x89PNG\r\n\x1a\ngimp1"[..]));
        assert_eq!(Index::load(&store).unwrap().get("hello").unwrap().name, "hello-2.13");
        assert!(crate::layout::cache(&store.var_dir()).join(format!("menus/{}.json", crate::catalog::sha256_hex(&two))).exists(), "kept for locks");

        fs::remove_dir_all(site.join("menu/r2/patches")).unwrap();
        assert_eq!(Index::refresh(&store).unwrap(), 4);
        assert_eq!(installed(), two);

        // The channel moves on: seen from its file alone. A release that can't be fetched
        // leaves the catalog here with the builds and versions that are its own.
        assert_eq!(Index::newer_release(&store).unwrap(), None);
        let (named, kept) = (fs::read(chan).unwrap(), crate::layout::catalog(&store.var_dir()));
        let sources = || ["drvs-source", "versions-source", "index-resolved"].map(|f| fs::read_to_string(kept.join(f)).unwrap());
        let before = sources();
        fs::write(chan, "missing").unwrap();
        assert!(Index::newer_release(&store).unwrap().unwrap().ends_with("/missing"));
        assert!(Index::refresh(&store).is_err());
        assert_eq!((sources(), installed()), (before, two.clone()));
        fs::write(chan, named).unwrap();

        // A patch that doesn't match the signature: the whole catalog; a new
        // icon without its object: the tar.
        let icons3: &[(&str, &[u8])] = &[("gimp", b"\x89PNG\r\n\x1a\ngimp3"), ("zed", b"\x89PNG\r\n\x1a\nzed2")];
        let three = publish(&store, &site, "r3", &packages("2.14", icons3), icons3, true);
        fs::create_dir_all(site.join("menu/r3/patches")).unwrap();
        fs::write(site.join(format!("menu/r3/patches/{}.zst", crate::catalog::sha256_hex(&two))), make_patch(&two, &one).unwrap()).unwrap();
        fs::remove_file(site.join(format!("menu/objects/{}", crate::catalog::sha256_hex(icons3[0].1)))).unwrap();
        assert_eq!(Index::update(&store, chan, false).unwrap(), 4);
        assert_eq!(installed(), three);
        assert_eq!(icon("gimp").as_deref(), Some(&b"\x89PNG\r\n\x1a\ngimp3"[..]));

        // Signed JSON from an untrusted key: refused, and so is the whole catalog.
        crate::push::keygen(&store, "stranger-1").unwrap();
        let four = packages("2.15", &[]);
        let dir = site.join("menu/r4");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(&format!("index-{}.json", crate::index::SYSTEM)), four.to_string()).unwrap();
        crate::catalog::sign(&store, &dir.join(&format!("index-{}.json", crate::index::SYSTEM)), Some("stranger-1")).unwrap();
        fs::create_dir_all(dir.join("patches")).unwrap();
        fs::write(dir.join(format!("patches/{}.zst", crate::catalog::sha256_hex(&three))), make_patch(&three, four.to_string().as_bytes()).unwrap()).unwrap();
        fs::rename(dir.join(&format!("index-{}.json", crate::index::SYSTEM)), dir.join(&format!("index-{}.json.xz", crate::index::SYSTEM))).unwrap();
        crate::catalog::sign_made(&store, &dir.join(&format!("index-{}.json.xz", crate::index::SYSTEM)), Some("stranger-1"), None).unwrap();
        fs::write(&site.join("menu/chan"), "r4").unwrap();
        // Said as what it is, and what to do; the whole catalog isn't downloaded for nothing.
        let said = format!("{:#}", Index::update(&store, chan, false).unwrap_err());
        assert!(said.contains("signed by \"stranger-1\", a key this computer doesn't trust") && said.contains("sudo nami self-update"), "{said}");
        fs::remove_file(dir.join(&format!("index-{}.json.xz", crate::index::SYSTEM))).unwrap();
        let said = format!("{:#}", Index::update(&store, chan, false).unwrap_err());
        assert!(said.contains("doesn't trust"), "{said}");
        assert_eq!(installed(), three);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_older_catalog_served_again_isnt_taken() {
        let root = std::env::temp_dir().join(format!("nami-catalog-rollback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let site = root.join("site");
        let chan = site.join("menu/chan");
        let chan = chan.to_str().unwrap();
        let installed = || fs::read(crate::layout::catalog(&store.var_dir()).join("index.json")).unwrap();

        // Catalogs as they're signed today, without a time: one taken before and since
        // replaced isn't taken again.
        let one = publish(&store, &site, "r1", &packages("2.12", &[]), &[], false);
        Index::update(&store, chan, false).unwrap();
        let two = publish(&store, &site, "r2", &packages("2.13", &[]), &[], false);
        Index::update(&store, chan, false).unwrap();
        assert_eq!(installed(), two);
        Index::update(&store, chan, false).unwrap();
        fs::write(site.join("menu/chan"), "r1").unwrap();
        let said = format!("{:#}", Index::update(&store, chan, false).unwrap_err());
        assert!(said.contains("older catalog"), "{said}");
        assert_eq!(installed(), two);
        let _ = one;

        // Signed with when they were made: never one made before the one here.
        let (name, secret) = crate::push::load_key(&store, Some("tray-1")).unwrap();
        let stamp = |rev: &str, json: &[u8], made: u64| {
            let sig = site.join(format!("menu/{rev}/index-{}.json.xz.sig", crate::index::SYSTEM));
            let mut text = fs::read_to_string(&sig).unwrap();
            text.push_str(&made_line(&name, &secret, &crate::catalog::sha256_hex(json), made));
            text.push('\n');
            fs::write(&sig, text).unwrap();
        };
        let three = publish(&store, &site, "r3", &packages("2.14", &[]), &[], false);
        stamp("r3", &three, 1_800_000_000);
        Index::update(&store, chan, false).unwrap();
        assert_eq!(installed(), three);
        let old = publish(&store, &site, "r0", &packages("2.11", &[]), &[], false);
        stamp("r0", &old, 1_700_000_000);
        let said = format!("{:#}", Index::update(&store, chan, false).unwrap_err());
        assert!(said.contains("older than the one this computer has"), "{said}");
        // Its time taken off: not taken either, once catalogs here have said theirs.
        publish(&store, &site, "r0", &packages("2.11", &[]), &[], false);
        assert!(Index::update(&store, chan, false).is_err());
        // A time signed by a key this computer doesn't trust doesn't count.
        crate::push::keygen(&store, "stranger-1").unwrap();
        let (sname, ssecret) = crate::push::load_key(&store, Some("stranger-1")).unwrap();
        let sig = site.join(format!("menu/r0/index-{}.json.xz.sig", crate::index::SYSTEM));
        let text = format!("{}{}\n", fs::read_to_string(&sig).unwrap(), made_line(&sname, &ssecret, &crate::catalog::sha256_hex(&old), 1_900_000_000));
        fs::write(&sig, text).unwrap();
        assert!(Index::update(&store, chan, false).is_err());
        assert_eq!(installed(), three);
        // A newer one, made later: taken.
        let four = publish(&store, &site, "r4", &packages("2.15", &[]), &[], false);
        stamp("r4", &four, 1_800_086_400);
        Index::update(&store, chan, false).unwrap();
        assert_eq!(installed(), four);
        fs::remove_dir_all(&root).unwrap();
    }

    // `nami catalog sign` says when an index was made, in a line every nami reads past.
    #[test]
    fn a_signed_index_says_when_it_was_made() {
        let root = std::env::temp_dir().join(format!("nami-catalog-made-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let json = packages("2.12", &[]).to_string().into_bytes();
        let xz_file = root.join(format!("index-{}.json.xz", crate::index::SYSTEM));
        let mut xz = liblzma::write::XzEncoder::new(Vec::new(), 6);
        std::io::Write::write_all(&mut xz, &json).unwrap();
        let packed = xz.finish().unwrap();
        fs::write(&xz_file, &packed).unwrap();
        let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        crate::catalog::sign(&store, &xz_file, Some("tray-1")).unwrap();
        let sig = fs::read_to_string(format!("{}.sig", xz_file.display())).unwrap();
        let keys = crate::catalog::CatalogKeys::of(&store);
        let made = signed_made(&keys, &crate::catalog::sha256_hex(&json), &sig).expect("a made line");
        assert!(made >= before && made < before + 60, "{made}");
        // Read as before: the signature still checks, the new line passed over as a key it
        // doesn't know, both by today's reader and by one that reads the first line alone.
        assert_eq!(keys.verify(&packed, &sig).unwrap(), "tray-1");
        assert_eq!(keys.verify(&packed, sig.lines().next().unwrap()).unwrap(), "tray-1");
        assert!(sig.lines().nth(1).unwrap().starts_with("made "));
        // A history isn't a catalog: nothing said of it.
        let versions = root.join(crate::index::beside("versions"));
        fs::create_dir_all(&versions).unwrap();
        fs::write(versions.join("ab.json"), "{}").unwrap();
        crate::catalog::sign(&store, &versions, Some("tray-1")).unwrap();
        assert_eq!(fs::read_to_string(versions.join("ab.json.sig")).unwrap().lines().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_objects_are_beside_the_catalogs_release() {
        let dir = std::env::temp_dir().join(format!("nami-objects-url-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(objects_url(&dir), None);
        fs::write(dir.join("index-resolved"), "https://namios.dev/menu/19cfded70b91/index-aarch64-darwin.json.xz\n").unwrap();
        assert_eq!(objects_url(&dir).as_deref(), Some("https://namios.dev/menu/objects"));
        fs::write(dir.join("index-resolved"), "/home/ada/out/index-aarch64-darwin.json.xz").unwrap();
        assert_eq!(objects_url(&dir), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_macs_catalog_names_the_icons_of_homebrews_casks() {
        let root = std::env::temp_dir().join(format!("nami-catalog-cask-icons-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let site = root.join("site");
        let chan = site.join("menu/chan");
        let chan = chan.to_str().unwrap();
        let icon = |name: &str| fs::read(crate::layout::cache(&store.var_dir()).join(format!("icons/{name}.png"))).ok();
        let sha = crate::catalog::sha256_hex;
        let catalog = |icons: &[(&str, &[u8])]| {
            let mut p = packages("1", &[]);
            let named: serde_json::Map<String, serde_json::Value> = icons.iter().map(|(t, b)| (t.to_string(), sha(b).into())).collect();
            p[crate::casks::ICONS_ENTRY] = serde_json::json!({"name": "nami-cask-icons-1", "outputs": {}, "uncached": true, "cask_icons": named});
            p
        };
        let (rect1, rect2, iterm, other): (&[u8], &[u8], &[u8], &[u8]) = (b"\x89PNG\r\n\x1a\nrect1", b"\x89PNG\r\n\x1a\nrect2", b"\x89PNG\r\n\x1a\niterm", b"\x89PNG\r\n\x1a\nother");
        // Only icons the signed catalog names, with its bytes, are kept.
        let named: &[(&str, &[u8])] = &[("rectangle", rect1), ("iterm2", iterm), ("zoom", rect1)];
        let files: &[(&str, &[u8])] = &[("cask:rectangle", rect1), ("cask:iterm2", iterm), ("cask:zoom", other), ("cask:slack", other)];
        publish(&store, &site, "r1", &catalog(named), files, false);
        assert_eq!(Index::update(&store, chan, false).unwrap(), 3);
        assert_eq!(icon("cask:rectangle").as_deref(), Some(rect1));
        assert_eq!(icon("cask:iterm2").as_deref(), Some(iterm));
        assert_eq!(icon("cask:zoom"), None);
        assert_eq!(icon("cask:slack"), None);
        let index = Index::load(&store).unwrap();
        assert!(index.get(crate::casks::ICONS_ENTRY).is_ok_and(|p| p.outputs.is_empty() && p.uncached));
        assert!(index.records().all(|(_, a, r)| a != crate::casks::ICONS_ENTRY || r.icon.is_empty()));
        drop(index);
        // A newer one: only the changed icon; one no longer named goes.
        let named: &[(&str, &[u8])] = &[("rectangle", rect2), ("zoom", rect1)];
        let files: &[(&str, &[u8])] = &[("cask:rectangle", rect2), ("cask:zoom", rect1)];
        publish(&store, &site, "r2", &catalog(named), files, true);
        fs::remove_file(site.join("menu/r2").join(icons_tar())).unwrap();
        assert_eq!(Index::update(&store, chan, false).unwrap(), 3);
        assert_eq!(icon("cask:rectangle").as_deref(), Some(rect2));
        assert_eq!(icon("cask:zoom").as_deref(), Some(rect1));
        assert_eq!(icon("cask:iterm2"), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_pinned_catalog_the_server_no_longer_has_isnt_fetched_every_time() {
        let root = std::env::temp_dir().join(format!("nami-catalog-gone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let site = root.join("site");
        publish(&store, &site, "r1", &packages("2.12", &[]), &[], false);
        let source = site.join(&format!("menu/r1/index-{}.json.xz", crate::index::SYSTEM));
        let source = source.to_str().unwrap();
        let pinned = "ab".repeat(32);
        let err = format!("{:#}", Index::load_pinned(&store, &pinned, Some(source)).err().unwrap());
        assert!(err.contains("now serves a different catalog"), "{err}");
        fs::remove_file(source).unwrap();
        let err = format!("{:#}", Index::load_pinned(&store, &pinned, Some(source)).err().unwrap());
        assert!(err.contains("now serves a different catalog"), "{err}");
        let json = packages("2.12", &[]).to_string();
        fs::create_dir_all(store.cache_dir().join("menus")).unwrap();
        let sha = crate::catalog::sha256_hex(json.as_bytes());
        fs::write(store.cache_dir().join(format!("menus/{sha}.json")), &json).unwrap();
        assert_eq!(Index::load_pinned(&store, &sha, Some(source)).unwrap().get("hello").unwrap().name, "hello-2.12");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reads_tar() {
        let mut h = [0u8; 512];
        h[..9].copy_from_slice(b"hello.png");
        h[124..136].copy_from_slice(b"00000000005\0");
        h[156] = b'0';
        let mut data = h.to_vec();
        let mut body = b"world".to_vec();
        body.resize(512, 0);
        data.extend(body);
        data.extend([0u8; 1024]);
        let e = super::tar_entries(&data);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].0, "hello.png");
        assert_eq!(e[0].1, b"world");
    }
}
