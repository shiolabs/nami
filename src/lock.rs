//! nami.lock: the exact result of a nami file, to reproduce it anywhere. Like Cargo.lock:
//! applies keep the locked store paths, `--upgrade` re-resolves, `--locked` fails on
//! anything unlocked. Next to a package.nami it holds each source URL's sha256 from its
//! first fetch ([`Pins`]), so a file that changes upstream afterwards is refused.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::profile::Entry;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Locked {
    pub name: String,
    pub paths: Vec<String>,
    /// For `github:` packages: the commit they were built from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// For a Python with packages (python_env.rs): the interpreter, its packages and bash,
    /// to make it again where it isn't.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
}

/// Which catalog the packages were picked from. A channel's catalog is named by the channel
/// and its release, never by the server, so the lock stays good when nami's server moves.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// The channel's release: the catalog's revision, `55bfb4d7437b`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// Where it came from when it isn't a channel's: a file or your own server. Older locks
    /// have nami's own server here, read as its release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub sha256: String,
}

impl Catalog {
    /// Where to fetch this catalog again: its release from this computer's catalog server,
    /// else where it came from.
    pub fn source_for(&self, store: &crate::store::Store) -> Option<String> {
        match &self.release {
            Some(release) => {
                let base = crate::selfupdate::base(store).unwrap_or_else(|_| crate::site::SERVED_FROM.to_string());
                Some(release_index(&base, release, crate::index::SYSTEM))
            }
            None => self.source.clone(),
        }
    }

    /// The same release's catalog for another kind of computer. None: this one isn't a release's.
    pub fn beside(&self, store: &crate::store::Store, system: &str) -> Option<String> {
        let base = crate::selfupdate::base(store).unwrap_or_else(|_| crate::site::SERVED_FROM.to_string());
        self.release.as_ref().map(|r| release_index(&base, r, system))
    }
}

fn release_index(base: &str, release: &str, system: &str) -> String {
    format!("{base}/menu/{release}/index-{system}.json.xz")
}

fn release_of(url: &str) -> Option<(&str, &str)> {
    let (base, rest) = url.rsplit_once("/menu/")?;
    let (release, file) = rest.split_once('/')?;
    let ok = !release.is_empty() && release.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    (ok && file.starts_with("index-") && !file.contains('/')).then_some((base, release))
}

fn channel_of(url: &str) -> Option<&str> {
    let (_, name) = url.rsplit_once("/menu/")?;
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

pub const VERSION: u32 = 1;

/// The kind of computer packages are built for: `x86_64-linux`, `aarch64-darwin`.
pub fn this_system() -> String {
    let os = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    format!("{}-{os}", std::env::consts::ARCH)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lock {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<Catalog>,
    #[serde(default)]
    pub packages: BTreeMap<String, Locked>,
    /// GPU drivers, fonts and locales the system profile added for GUI apps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime: Vec<Entry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<String, crate::layers::Pin>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, SourcePin>,
    /// Repositories' packages that `nami layers --update` took out of `packages`, until the next
    /// apply has them there again: not package folders, as an import alone doesn't say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moving: Vec<String>,
    /// Next to a package.nami with `version: latest`: the release it's at, for each kind of
    /// computer (crate::follow).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub latest: BTreeMap<String, crate::follow::Pin>,
    /// The same for the community packages a file lists, by their address: the release each is
    /// at here, so a new checkout of their repo builds the same one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub followed: BTreeMap<String, BTreeMap<String, crate::follow::Pin>>,
    /// Apps from Flathub, by app id: the exact commit of each and of its runtime.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flathub: BTreeMap<String, FlathubPin>,
    /// The files from outside nixpkgs each package was made from (a GitHub release's file, a
    /// source tarball, a cask's download), by the name listed: what `keep:` keeps a copy of.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub downloads: BTreeMap<String, Vec<Download>>,
    /// The downloads you installed yourself (.deb, .rpm, AppImage: foreign.rs), by their app's
    /// id: which file each was, by its sha256. Only a person's own lock has them. They aren't in
    /// the nami file: a file only you have, named by its hash, doesn't read as something you
    /// want. `nami apply --locked` puts them back from here, through the keep.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub opened: BTreeMap<String, Opened>,
    /// Repositories' releases (`github:sharkdp/bat`), each with its file for every kind of
    /// computer it has one for (crate::releases): the same on all of them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub releases: BTreeMap<String, crate::releases::Pin>,
    /// conda-forge's packages (`conda:ffmpeg`), each with every archive it is for each kind of
    /// computer (crate::conda).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub conda: BTreeMap<String, crate::conda::Pin>,
    /// The files here were read with an import deciding the source, even beside a folder of the
    /// same name: by nami 0.48 or later. Can go with crate::folder_rule. (Older ones pass it by.)
    #[serde(default, rename = "by-import", skip_serializing_if = "std::ops::Not::not")]
    pub by_import: bool,
    /// What the file has for other kinds of computers, kept as it is: one nami.lock serves an
    /// x86_64 computer, an ARM one and a Mac, each with its own packages in it.
    #[serde(skip)]
    pub elsewhere: BTreeMap<String, Part>,
    /// The kind of computer the file's top is for, when it isn't this one: the first that wrote it.
    #[serde(skip)]
    pub first: Option<String>,
}

/// What a nami.lock has for one kind of computer: the packages built for it, and where they're
/// from. The rest of it (repositories' commits, releases, sources) is the same on every one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<Catalog>,
    #[serde(default)]
    pub packages: BTreeMap<String, Locked>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime: Vec<Entry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flathub: BTreeMap<String, FlathubPin>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub downloads: BTreeMap<String, Vec<Download>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub opened: BTreeMap<String, Opened>,
}

impl Lock {
    fn part(&self) -> Part {
        Part { catalog: self.catalog.clone(), packages: self.packages.clone(), runtime: self.runtime.clone(), flathub: self.flathub.clone(), downloads: self.downloads.clone(), opened: self.opened.clone() }
    }

    /// Without what `load` took from `releases` for this kind of computer that only the file's `on`
    /// blocks for others list: `mine` is what it lists for this one.
    pub fn without_others(&mut self, e: &crate::config::Elsewhere, mine: &std::collections::BTreeSet<String>) {
        let theirs: Vec<String> = self.releases.keys().filter(|n| e.all.contains(*n) && !mine.contains(*n)).cloned().collect();
        for n in theirs {
            if self.packages.get(&n).is_some_and(|l| l.paths.is_empty()) {
                self.packages.remove(&n);
                self.downloads.remove(&n);
            }
        }
    }

    /// The pins `old` has of what the file lists for other computers, kept: what's the same on every
    /// kind (repositories, releases), and for one of this kind, `on host tower`, its packages. (Other
    /// kinds' packages are in [`Lock::elsewhere`], which nothing here changes.)
    pub fn keep_others(&mut self, old: &Lock, e: &crate::config::Elsewhere) {
        fn from<T: Clone>(new: &mut BTreeMap<String, T>, old: &BTreeMap<String, T>, of: impl Fn(&str) -> bool) {
            for (k, v) in old.iter().filter(|(k, _)| of(k)) {
                new.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        from(&mut self.releases, &old.releases, |k| e.all.contains(k));
        from(&mut self.followed, &old.followed, |k| e.all.contains(k));
        from(&mut self.packages, &old.packages, |k| e.near.contains(k));
        from(&mut self.downloads, &old.downloads, |k| e.near.contains(k));
        from(&mut self.flathub, &old.flathub, |k| e.near.contains(&format!("{}{k}", crate::flathub::PREFIX)));
    }

    /// Its packages' names as the file has them, or as this computer does ([`named`], [`here`]).
    fn rename(&mut self, name: impl Fn(&str) -> Option<String>) {
        rename(&mut self.packages, &name);
        rename(&mut self.downloads, &name);
    }

    fn put(&mut self, p: Part) {
        let Part { catalog, packages, runtime, flathub, downloads, opened } = p;
        (self.catalog, self.packages, self.runtime, self.flathub, self.downloads, self.opened) = (catalog, packages, runtime, flathub, downloads, opened);
    }
}

/// nami's own package (`from nami import vscode`) by its name, `nami:vscode`: it's read from a copy
/// in the cache folder of whoever applies, and that path is another one for everyone else. Locks
/// from before have the path.
fn named(key: &str) -> Option<String> {
    let mine = crate::sys::cache_home().map(|c| format!("{}/nami/packages/", c.display()));
    let name = match mine.and_then(|m| key.strip_prefix(m.as_str())) {
        Some(n) => n,
        None => key.strip_prefix('/')?.rsplit_once("/.cache/nami/packages/")?.1,
    };
    crate::new::is_package(name).then(|| format!("{}{name}", crate::config::OWN_PREFIX))
}

/// Where `nami:vscode` is read from here.
fn here(key: &str) -> Option<String> {
    let name = key.strip_prefix(crate::config::OWN_PREFIX).filter(|n| crate::new::is_package(n))?;
    Some(crate::sys::cache_home()?.join("nami/packages").join(name).display().to_string())
}

fn rename<T>(all: &mut BTreeMap<String, T>, name: impl Fn(&str) -> Option<String>) {
    let changed: Vec<(String, String)> = all.keys().filter_map(|k| Some((k.clone(), name(k)?))).collect();
    for (was, now) in changed {
        if let Some(v) = all.remove(&was) {
            all.entry(now).or_insert(v);
        }
    }
}

/// A download you installed: what it is, and the file it was, by its sha256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    pub name: String,
    pub version: String,
    /// `deb`, `rpm`, `appimage`, `tar`.
    pub format: String,
    pub sha256: String,
    /// Where the file was when it was installed.
    pub from: String,
}

/// A Flathub app at one commit, with its runtime at one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlathubPin {
    /// The Flatpak remote it's from: `flathub`.
    pub origin: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RefPin>,
    /// The runtime's and the app's extensions installed with them: graphics drivers, codecs,
    /// translations. Each is recorded; each is put back (and kept) unless it follows this
    /// computer's driver ([`RefPin::follows_driver`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<RefPin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefPin {
    #[serde(rename = "ref")]
    pub reference: String,
    pub commit: String,
}

impl RefPin {
    /// An extension made for one driver. NVIDIA's GL extensions (`org.freedesktop.Platform.GL.
    /// nvidia-550-54-14`, and GL32's) must match the version of the driver the computer runs,
    /// so another computer (or this one after a driver update) needs another one. Flatpak pulls
    /// the matching one as it installs the runtime. So nami.lock records it, and nami neither
    /// forces it back nor keeps it: put back elsewhere, it would break the app's graphics.
    pub fn follows_driver(&self) -> bool {
        crate::flathub::ref_parts(&self.reference).is_some_and(|(kind, name, _, _)| {
            kind == "runtime"
                && name.rsplit_once('.').is_some_and(|(point, last)| (point.ends_with(".GL") || point.ends_with(".GL32")) && last.starts_with("nvidia-"))
        })
    }
}

impl FlathubPin {
    /// Its parts as they're put back and kept, one by one: the runtime, the app, then the
    /// extensions (but those that follow the driver). Installing the runtime and the app from
    /// Flathub brings their extensions at the newest, and the one that matches this
    /// computer's driver: each extension is moved to its commit after them.
    pub fn refs(&self) -> Vec<RefPin> {
        let mut out: Vec<RefPin> = self.runtime.iter().cloned().collect();
        out.push(RefPin { reference: self.reference.clone(), commit: self.commit.clone() });
        out.extend(self.extensions.iter().filter(|e| !e.follows_driver()).cloned());
        out
    }
}

/// A file by its address and sha256.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Download {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourcePin {
    pub sha256: String,
}

pub fn path_for(config: &Path) -> PathBuf {
    // Your user.nami's lock goes next to the file it links to (a config repo's checkout), else
    // next to it; ~/user.nami's in ~/.config/nami, not loose in your home.
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|h| config.parent() == Some(h.as_path())) {
        return match fs::canonicalize(crate::oldnames::find_in(&home, crate::config::USER_FILE)) {
            Ok(real) if real.parent() != Some(home.as_path()) => crate::oldnames::find(&real.with_file_name("nami.lock")),
            _ => crate::oldnames::find(&home.join(".config/nami/nami.lock")),
        };
    }
    let mine = std::env::var_os("HOME").map(|h| crate::config::user_dir_with(Path::new(&h), std::env::var_os("XDG_CONFIG_HOME").as_deref()));
    if mine.is_some_and(|d| config.parent() == Some(d.as_path()))
        && config.file_name().is_some_and(|n| crate::oldnames::is_named(n, crate::config::USER_FILE))
        && config.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
        && let Ok(real) = fs::canonicalize(config) {
            return crate::oldnames::find(&real.with_file_name("nami.lock"));
        }
    crate::oldnames::find(&config.with_file_name("nami.lock"))
}

pub fn load(path: &Path) -> Result<Lock> {
    match fs::read(path) {
        Ok(data) => read(&data, &this_system()).with_context(|| format!("reading {}", path.display())),
        Err(_) => Ok(Lock { version: VERSION, ..Default::default() }),
    }
}

/// A lock's text, as `load` reads a file: an earlier change's, say.
pub fn parse(text: &str) -> Result<Lock> {
    read(text.as_bytes(), &this_system())
}

/// A lock's text as `system` (`x86_64-linux`) reads it: another computer's, on this one.
pub fn parse_for(text: &str, system: &str) -> Result<Lock> {
    read(text.as_bytes(), system)
}

/// A lock's text, refused when a newer nami wrote it. One another kind of computer wrote has
/// nothing of this one's packages yet, but what's the same on both.
fn read(data: &[u8], system: &str) -> Result<Lock> {
    let raw: serde_json::Value = serde_json::from_slice(data)?;
    let version = raw.get("version").and_then(serde_json::Value::as_u64).unwrap_or(0);
    anyhow::ensure!(version <= u64::from(VERSION), "this file needs a newer nami: nami self-update (it's version {version} of the format; this nami reads up to {VERSION})");
    let theirs = raw.get("system").and_then(serde_json::Value::as_str).map(String::from);
    let mut elsewhere: BTreeMap<String, Part> = raw.get("systems").cloned().map(serde_json::from_value).transpose()?.unwrap_or_default();
    let mut lock: Lock = serde_json::from_value(raw)?;
    let mine = elsewhere.remove(system);
    if let Some(theirs) = theirs.filter(|t| t != system) {
        elsewhere.insert(theirs.clone(), lock.part());
        lock.put(mine.unwrap_or_default());
        lock.first = Some(theirs);
    }
    lock.elsewhere = elsewhere;
    lock.rename(named);
    lock.rename(here);
    // A release pinned with its file for this computer is as good as locked here.
    for (entry, pin) in &lock.releases {
        if let Some(f) = pin.files.get(system).filter(|_| !lock.packages.contains_key(entry)) {
            lock.packages.insert(entry.clone(), Locked { name: String::new(), paths: Vec::new(), rev: Some(pin.version.clone()), inputs: Vec::new() });
            lock.downloads.insert(entry.clone(), vec![Download { url: f.url.clone(), sha256: f.sha256.clone() }]);
        }
    }
    for (entry, pin) in &lock.conda {
        if let Some(e) = pin.get(system).filter(|_| !lock.packages.contains_key(entry)) {
            lock.packages.insert(entry.clone(), Locked { name: String::new(), paths: Vec::new(), rev: Some(e.version.clone()), inputs: Vec::new() });
            lock.downloads.insert(entry.clone(), e.packages.clone());
        }
    }
    // Older locks named the server: nami's own is its release now.
    if let Some(c) = lock.catalog.as_mut().filter(|c| c.release.is_none())
        && let Some((base, release)) = c.source.as_deref().and_then(release_of)
            && [crate::site::SERVED_FROM, crate::site::PUBLIC].contains(&base) {
                c.release = Some(release.to_string());
                c.source = None;
            }
    Ok(lock)
}

/// The text `system` writes for a lock [`parse_for`] read as it.
pub fn text_for(lock: &Lock, system: &str) -> Result<String> {
    #[derive(Serialize)]
    struct Written<'a> {
        version: u32,
        system: String,
        #[serde(rename = "by-import", skip_serializing_if = "std::ops::Not::not")]
        by_import: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        catalog: &'a Option<Catalog>,
        packages: &'a BTreeMap<String, Locked>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        runtime: &'a Vec<Entry>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        layers: &'a BTreeMap<String, crate::layers::Pin>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        sources: &'a BTreeMap<String, SourcePin>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        moving: &'a Vec<String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        latest: &'a BTreeMap<String, crate::follow::Pin>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        followed: &'a BTreeMap<String, BTreeMap<String, crate::follow::Pin>>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        releases: &'a BTreeMap<String, crate::releases::Pin>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        conda: &'a BTreeMap<String, crate::conda::Pin>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        flathub: &'a BTreeMap<String, FlathubPin>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        downloads: &'a BTreeMap<String, Vec<Download>>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        opened: &'a BTreeMap<String, Opened>,
        /// Other kinds of computers' packages.
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        systems: BTreeMap<String, Part>,
    }
    let mut lock = lock.clone();
    lock.rename(named);
    // The top stays the first computer's, so the file doesn't turn over as two take turns.
    let mut systems = lock.elsewhere.clone();
    let (system, top) = match lock.first.as_ref().and_then(|f| systems.remove_entry(f)) {
        Some((first, part)) => {
            systems.insert(system.to_string(), lock.part());
            (first, part)
        }
        None => (system.to_string(), lock.part()),
    };
    let written = Written {
        version: VERSION,
        system,
        by_import: lock.by_import,
        catalog: &top.catalog,
        packages: &top.packages,
        runtime: &top.runtime,
        layers: &lock.layers,
        sources: &lock.sources,
        moving: &lock.moving,
        latest: &lock.latest,
        followed: &lock.followed,
        releases: &lock.releases,
        conda: &lock.conda,
        flathub: &top.flathub,
        downloads: &top.downloads,
        opened: &top.opened,
        systems,
    };
    Ok(serde_json::to_string_pretty(&written)? + "\n")
}

pub fn save(path: &Path, lock: &Lock) -> Result<()> {
    let data = text_for(lock, &this_system())?.into_bytes();
    if fs::read(path).ok().as_deref() == Some(&data[..]) {
        return Ok(());
    }
    // tray.lock becomes nami.lock, outside a git repo.
    let path = &crate::oldnames::for_writing(path);
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    crate::store::write_atomic(path, &data)
}

/// A recipe's pins: the `sources` of the nami.lock next to its package.nami, and the
/// release a `version: latest` is at (`latest`). Saving changes only those keys, so a project's
/// packages in the same lock stay. The hashes are the same on every kind of computer, and
/// releases are kept for each, so a lock of only pins has no `system`.
pub struct Pins {
    path: PathBuf,
    sources: BTreeMap<String, SourcePin>,
    latest: BTreeMap<String, crate::follow::Pin>,
    changed: bool,
}

impl Pins {
    pub fn load(dir: &Path) -> Result<Pins> {
        let path = crate::oldnames::find(&dir.join("nami.lock"));
        let (sources, latest) = match fs::read(&path) {
            Ok(data) => {
                let raw: serde_json::Value = serde_json::from_slice(&data).with_context(|| format!("reading {}", path.display()))?;
                let key = |k: &str| raw.get(k).cloned().unwrap_or_default();
                (serde_json::from_value(key("sources")).ok().unwrap_or_default(), serde_json::from_value(key("latest")).ok().unwrap_or_default())
            }
            Err(_) => (BTreeMap::new(), BTreeMap::new()),
        };
        Ok(Pins { path, sources, latest, changed: false })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, url: &str) -> Option<&str> {
        self.sources.get(url).map(|p| p.sha256.as_str())
    }

    pub fn set(&mut self, url: &str, sha256: &str) {
        if self.get(url) != Some(sha256) {
            self.sources.insert(url.to_string(), SourcePin { sha256: sha256.to_string() });
            self.changed = true;
        }
    }

    pub fn remove(&mut self, url: &str) -> Option<String> {
        let old = self.sources.remove(url).map(|p| p.sha256);
        self.changed |= old.is_some();
        old
    }

    pub fn urls(&self) -> Vec<String> {
        self.sources.keys().cloned().collect()
    }

    /// The release a `version: latest` is at, for each kind of computer.
    pub fn latest(&self) -> &BTreeMap<String, crate::follow::Pin> {
        &self.latest
    }

    pub fn set_latest(&mut self, system: &str, pin: crate::follow::Pin) {
        if self.latest.get(system) != Some(&pin) {
            self.latest.insert(system.to_string(), pin);
            self.changed = true;
        }
    }

    pub fn save(&mut self) -> Result<bool> {
        if !self.changed {
            return Ok(false);
        }
        let mut raw: serde_json::Map<String, serde_json::Value> = match fs::read(&self.path) {
            Ok(data) => serde_json::from_slice(&data).with_context(|| format!("reading {}", self.path.display()))?,
            Err(_) => serde_json::Map::new(),
        };
        raw.remove("sources");
        raw.remove("latest");
        let mut data = if raw.keys().all(|k| k == "version") {
            #[derive(Serialize)]
            struct Written<'a> {
                version: u32,
                #[serde(skip_serializing_if = "BTreeMap::is_empty")]
                sources: &'a BTreeMap<String, SourcePin>,
                #[serde(skip_serializing_if = "BTreeMap::is_empty")]
                latest: &'a BTreeMap<String, crate::follow::Pin>,
            }
            serde_json::to_vec_pretty(&Written { version: VERSION, sources: &self.sources, latest: &self.latest })?
        } else {
            if !self.sources.is_empty() {
                raw.insert("sources".into(), serde_json::to_value(&self.sources)?);
            }
            if !self.latest.is_empty() {
                raw.insert("latest".into(), serde_json::to_value(&self.latest)?);
            }
            serde_json::to_vec_pretty(&raw)?
        };
        data.push(b'\n');
        crate::store::write_atomic(&self.path, &data).with_context(|| format!("writing {}", self.path.display()))?;
        self.changed = false;
        Ok(true)
    }
}

pub fn catalog(var_dir: &Path) -> Option<Catalog> {
    let var_dir = &crate::layout::catalog(var_dir);
    // From its compact form when it's there: hashing 40-60 MB would be most of a `nami run`.
    let sha256 = crate::index_file::sha256_of(&var_dir.join("index.json"), None).ok()?;
    let read = |f: &str| fs::read_to_string(var_dir.join(f)).ok().map(|s| s.trim().to_string());
    let (from, resolved) = (read("index-source"), read("index-resolved"));
    // A channel moves on: record its exact release.
    if let (Some(from), Some(resolved)) = (&from, &resolved)
        && let (Some(channel), Some((base, release))) = (channel_of(from), release_of(resolved))
            && from.starts_with(&format!("{base}/menu/")) {
                return Some(Catalog { channel: Some(channel.to_string()), release: Some(release.to_string()), source: None, sha256 });
            }
    Some(Catalog { source: resolved.or(from), sha256, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_text(extra: &str) -> String {
        format!("{{ \"version\": 1, {extra} \"packages\": {{}} }}")
    }

    #[test]
    fn it_names_the_channel_not_the_server() {
        let dir = std::env::temp_dir().join(format!("nami-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.json"), "{}").unwrap();
        fs::write(dir.join("index-source"), "https://namios.dev/menu/nixos-unstable\n").unwrap();
        fs::write(dir.join("index-resolved"), "https://namios.dev/menu/55bfb4d7437b/index-x86_64-linux.json.xz").unwrap();
        let c = catalog(&dir).unwrap();
        assert_eq!((c.channel.as_deref(), c.release.as_deref(), c.source.as_deref()), (Some("nixos-unstable"), Some("55bfb4d7437b"), None));
        let lock = Lock { version: 1, catalog: Some(c), ..Default::default() };
        save(&dir.join("nami.lock"), &lock).unwrap();
        let text = fs::read_to_string(dir.join("nami.lock")).unwrap();
        assert!(!text.contains("https://"), "no server in the lock: {text}");
        assert!(text.contains(&format!("\"system\": \"{}\"", this_system())), "{text}");
        assert!(text.find("\"version\"").unwrap() < text.find("\"system\"").unwrap() && text.find("\"system\"").unwrap() < text.find("\"catalog\"").unwrap(), "{text}");
        assert_eq!(load(&dir.join("nami.lock")).unwrap(), lock);
        fs::write(dir.join("index-source"), "/srv/my-catalog.json\n").unwrap();
        fs::remove_file(dir.join("index-resolved")).unwrap();
        let c = catalog(&dir).unwrap();
        assert_eq!((c.channel, c.release, c.source.as_deref()), (None, None, Some("/srv/my-catalog.json")));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_locks_with_the_servers_address_still_read() {
        let old = lock_text("\"catalog\": { \"source\": \"https://namios.dev/menu/55bfb4d7437b/index-x86_64-linux.json.xz\", \"sha256\": \"ab\" },");
        let c = read(old.as_bytes(), "x86_64-linux").unwrap().catalog.unwrap();
        assert_eq!((c.release.as_deref(), c.source.as_deref(), c.sha256.as_str()), (Some("55bfb4d7437b"), None, "ab"));
        assert_eq!(release_index("https://namios.dev", "55bfb4d7437b", crate::index::SYSTEM), format!("https://namios.dev/menu/55bfb4d7437b/index-{}.json.xz", crate::index::SYSTEM));
        // A server of your own stays as it was.
        let own = lock_text("\"catalog\": { \"source\": \"https://catalog.example.org/menu/r1/index-x86_64-linux.json.xz\", \"sha256\": \"ab\" },");
        let c = read(own.as_bytes(), "x86_64-linux").unwrap().catalog.unwrap();
        assert_eq!((c.release, c.source.as_deref()), (None, Some("https://catalog.example.org/menu/r1/index-x86_64-linux.json.xz")));
        // And one without `system:` is for any computer.
        assert!(read(lock_text("").as_bytes(), "aarch64-linux").is_ok());
    }

    #[test]
    fn a_recipes_pins_keep_the_rest_of_its_lock() {
        let dir = std::env::temp_dir().join(format!("nami-pins-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut pins = Pins::load(&dir).unwrap();
        assert_eq!(pins.get("https://x/a.tar.gz"), None);
        assert!(!pins.save().unwrap() && !dir.join("nami.lock").exists());
        pins.set("https://x/a.tar.gz", "ab");
        assert!(pins.save().unwrap());
        let text = fs::read_to_string(dir.join("nami.lock")).unwrap();
        assert!(text.contains("\"sources\"") && !text.contains("system"), "{text}");
        assert_eq!(Pins::load(&dir).unwrap().get("https://x/a.tar.gz"), Some("ab"));
        // A project's lock in the same folder keeps its packages, and its own save keeps the pins.
        let mut lock = load(&dir.join("nami.lock")).unwrap();
        assert_eq!(lock.sources["https://x/a.tar.gz"].sha256, "ab");
        lock.packages.insert("jq".into(), Locked { name: "jq-1".into(), paths: vec![], rev: None, inputs: vec![] });
        save(&dir.join("nami.lock"), &lock).unwrap();
        let mut pins = Pins::load(&dir).unwrap();
        pins.set("https://x/b.tar.gz", "cd");
        assert_eq!(pins.remove("https://x/a.tar.gz").as_deref(), Some("ab"));
        pins.save().unwrap();
        let lock = load(&dir.join("nami.lock")).unwrap();
        assert!(lock.packages.contains_key("jq") && lock.sources.len() == 1 && lock.sources["https://x/b.tar.gz"].sha256 == "cd");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn flathub_commits_and_downloads_are_kept() {
        let dir = std::env::temp_dir().join(format!("nami-lock-flathub-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut lock = Lock { version: 1, ..Default::default() };
        let pin = FlathubPin {
            origin: "flathub".into(),
            reference: "app/org.gnome.Calculator/x86_64/stable".into(),
            commit: "a".repeat(64),
            runtime: Some(RefPin { reference: "runtime/org.gnome.Platform/x86_64/47".into(), commit: "b".repeat(64) }),
            extensions: vec![RefPin { reference: "runtime/org.freedesktop.Platform.GL.default/x86_64/24.08".into(), commit: "d".repeat(64) }],
        };
        lock.flathub.insert("org.gnome.Calculator".into(), pin.clone());
        lock.opened.insert("obsidian".into(), Opened { name: "Obsidian".into(), version: "1.8.9".into(), format: "deb".into(), sha256: "e".repeat(64), from: "/home/ada/Downloads/obsidian_1.8.9_amd64.deb".into() });
        lock.downloads.insert("github:ada/tool".into(), vec![Download { url: "https://github.com/ada/tool/releases/download/v1/tool.tar.gz".into(), sha256: "c".repeat(64) }]);
        save(&dir.join("nami.lock"), &lock).unwrap();
        let text = fs::read_to_string(dir.join("nami.lock")).unwrap();
        assert!(text.contains("\"ref\": \"app/org.gnome.Calculator/x86_64/stable\"") && text.contains("\"origin\": \"flathub\""), "{text}");
        assert_eq!(load(&dir.join("nami.lock")).unwrap(), lock);
        assert!(text.contains("\"opened\"") && text.contains("obsidian_1.8.9_amd64.deb"), "{text}");
        assert_eq!(
            pin.refs().iter().map(|r| r.reference.as_str()).collect::<Vec<_>>(),
            ["runtime/org.gnome.Platform/x86_64/47", "app/org.gnome.Calculator/x86_64/stable", "runtime/org.freedesktop.Platform.GL.default/x86_64/24.08"],
            "the runtime first, the extensions last"
        );
        // A lock from before has none of them, and writes none.
        let old = read(lock_text("").as_bytes(), "x86_64-linux").unwrap();
        assert!(old.flathub.is_empty() && old.downloads.is_empty() && old.opened.is_empty());
        save(&dir.join("old.lock"), &old).unwrap();
        let text = fs::read_to_string(dir.join("old.lock")).unwrap();
        assert!(!text.contains("flathub") && !text.contains("downloads") && !text.contains("opened"), "{text}");
        // A pin from before extensions were recorded reads, with none.
        let earlier = read(lock_text("\"flathub\": {\"org.x.A\": {\"origin\": \"flathub\", \"ref\": \"app/org.x.A/x86_64/stable\", \"commit\": \"aa\"}},").as_bytes(), "x86_64-linux").unwrap();
        assert!(earlier.flathub["org.x.A"].extensions.is_empty());
        // A recipe's pins in the same file keep them.
        let mut pins = Pins::load(&dir).unwrap();
        pins.set("https://x/a.tar.gz", "ab");
        pins.save().unwrap();
        assert_eq!(load(&dir.join("nami.lock")).unwrap().flathub["org.gnome.Calculator"], pin);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nvidias_gl_extensions_follow_the_driver() {
        let r = |s: &str| RefPin { reference: s.into(), commit: "a".repeat(64) };
        for driver in ["runtime/org.freedesktop.Platform.GL.nvidia-550-54-14/x86_64/1.4", "runtime/org.freedesktop.Platform.GL32.nvidia-570-86-16/x86_64/1.4"] {
            assert!(r(driver).follows_driver(), "{driver}");
        }
        for not in [
            "runtime/org.freedesktop.Platform.GL.default/x86_64/24.08",
            "runtime/org.freedesktop.Platform.GL32.default/x86_64/24.08",
            "runtime/org.freedesktop.Platform.openh264/x86_64/2.5.1",
            "runtime/org.gnome.Calculator.Locale/x86_64/stable",
            "runtime/org.example.nvidia-tools/x86_64/1",
            "app/org.freedesktop.Platform.GL.nvidia-550/x86_64/1",
        ] {
            assert!(!r(not).follows_driver(), "{not}");
        }
    }

    /// One nami.lock on several kinds of computer: each has its own packages in it, the others'
    /// stay, and a release pinned on one is the same on all.
    #[test]
    fn one_lock_on_several_kinds_of_computer() {
        let dir = std::env::temp_dir().join(format!("nami-lock-systems-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("nami.lock");
        let there = if this_system() == "aarch64-darwin" { "x86_64-linux" } else { "aarch64-darwin" };
        let sha = "a".repeat(64);
        let f = |s: &str| format!("\"{s}\": {{\"url\": \"https://github.com/sharkdp/bat/releases/download/v0.27.0/bat-{s}.tar.gz\", \"sha256\": \"{sha}\", \"by\": \"github\"}}");
        fs::write(
            &file,
            format!(
                "{{\"version\": 1, \"system\": \"{there}\", \"packages\": {{\"jq\": {{\"name\": \"jq-1\", \"paths\": [\"/nix/store/x-jq-1\"]}}}}, \"layers\": {{}}, \"releases\": {{\"github:sharkdp/bat\": {{\"tag\": \"v0.27.0\", \"version\": \"0.27.0\", \"files\": {{{}, {}}}}}}}}}",
                f(there),
                f(&this_system())
            ),
        )
        .unwrap();
        let mut lock = load(&file).unwrap();
        assert!(!lock.packages.contains_key("jq"), "the other computer's");
        let bat = &lock.packages["github:sharkdp/bat"];
        assert_eq!((bat.rev.as_deref(), bat.paths.len()), (Some("0.27.0"), 0), "locked here, and not built yet");
        assert_eq!(lock.downloads["github:sharkdp/bat"][0].sha256, sha);
        lock.packages.insert("fd".into(), Locked { name: "fd-1".into(), paths: vec!["/nix/store/x-fd-1".into()], rev: None, inputs: vec![] });
        save(&file, &lock).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains(&format!("\"system\": \"{there}\"")), "the top stays the first computer's: {text}");
        assert_eq!(load(&file).unwrap(), lock);
        // The other computer finds its own as it was, and saving there keeps this one's.
        let theirs = read(text.as_bytes(), there).unwrap();
        assert_eq!(theirs.packages.keys().collect::<Vec<_>>(), ["github:sharkdp/bat", "jq"]);
        assert!(theirs.first.is_none() && theirs.elsewhere[&this_system()].packages.contains_key("fd"));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// nami's own package is copied to each person's cache folder: one lock is good for all of them.
    #[test]
    fn namis_own_packages_are_locked_by_name() {
        let mine = crate::sys::cache_home().unwrap().join("nami/packages/hello").display().to_string();
        let l = Locked { name: "hello-2.12.1".into(), paths: vec!["/nix/store/x-hello-2.12.1".into()], rev: None, inputs: vec![] };
        let d = vec![Download { url: "https://x/hello.tar.gz".into(), sha256: "ab".into() }];
        let lock = Lock { version: 1, packages: [(mine.clone(), l.clone())].into(), downloads: [(mine.clone(), d.clone())].into(), ..Default::default() };
        let text = text_for(&lock, "x86_64-linux").unwrap();
        assert!(text.contains("\"nami:hello\"") && !text.contains(".cache") && !text.contains(&mine), "{text}");
        assert_eq!(parse_for(&text, "x86_64-linux").unwrap(), lock);
        // One from before, with someone else's path.
        let old = text.replace("nami:hello", "/home/carol/.cache/nami/packages/hello");
        assert_eq!(parse_for(&old, "x86_64-linux").unwrap(), lock);
        // Folders of someone's own stay as they are, whatever their name.
        for own in ["./packages/hello", "/etc/nami/packages/hello", "/home/carol/.cache/nami/packages/no-such-package"] {
            assert_eq!(named(own), None, "{own}");
        }
    }

    #[test]
    fn it_refuses_a_newer_lock() {
        let newer = read(b"{ \"version\": 2, \"packages\": {} }", "x86_64-linux").unwrap_err().to_string();
        assert!(newer.contains("this file needs a newer nami: nami self-update"), "{newer}");
        assert!(read(lock_text("\"system\": \"x86_64-linux\",").as_bytes(), "x86_64-linux").is_ok());
        assert_eq!(this_system(), format!("{}-{}", std::env::consts::ARCH, if cfg!(target_os = "macos") { "darwin" } else { "linux" }));
    }
}
