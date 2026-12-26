//! The store: `/nix/store`, filled from binary caches without Nix.
//!
//! nami keeps its own database of the store paths it installed. Paths it didn't register are
//! never touched, so an existing Nix installation is left alone.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use crate::nar;
use crate::narinfo::NarInfo;

/// Logical store directory. Nixpkgs binaries hardcode it, so it can't move.
pub const STORE_DIR: &str = "/nix/store";
pub const NIXOS_CACHE: &str = "https://cache.nixos.org";
pub const NIXOS_CACHE_KEY: &str = "cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY=";

const JOBS: usize = 8;

#[derive(Serialize, Deserialize)]
pub struct PathInfo {
    pub references: Vec<String>,
    pub nar_hash: String,
    pub nar_size: u64,
    #[serde(default)]
    pub built: bool,
}

/// How `Store::gc_with` goes.
#[derive(Debug, Default, Clone, Copy)]
pub struct Sweep {
    /// Paths registered less than this many seconds ago stay, with what they use: a person's
    /// install may have just fetched one that isn't in their step yet.
    pub spare_newer_than: Option<u64>,
    /// Say what goes as it goes. Not for the daily cleanup, whose log has its one line.
    pub progress: bool,
}

/// A binary cache and the public key its narinfos must be signed with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    pub url: String,
    pub key: String,
}

pub struct Store {
    /// Filesystem prefix; `/` normally. Lets tests unpack into a scratch dir.
    root: PathBuf,
    http: crate::net::Agent,
    /// cache.nixos.org first, then root's caches, then the ones the trusted catalog names.
    caches: std::sync::RwLock<Vec<Cache>>,
    /// Held for the whole run by root's nami; per request by the daemon.
    _lock: Option<File>,
    /// Not root: the store is changed through the daemon at this socket.
    daemon: Option<PathBuf>,
    nix: Option<crate::nix::store::Nix>,
    /// Read-only, for someone who isn't root: what it downloads (a repo's files) is kept in
    /// their own cache, as with the daemon.
    own_cache: bool,
}

/// The caches a signed catalog names, written only when its signature checked out.
pub const CATALOG_CACHES: &str = "catalog-caches.json";

/// The daemon's socket to reach (layout.rs): /run/nami/daemon.sock, or where an older daemon listens.
pub fn daemon_socket(root: &Path) -> PathBuf {
    crate::layout::daemon_socket(root)
}

impl Store {
    /// Root gets direct access, holding the state lock; everyone else talks to the daemon.
    pub fn open(root: &Path) -> Result<Self> {
        if crate::profile::is_root() {
            Self::open_direct(root, true)
        } else {
            // tray's place, while root hasn't run nami to move it.
            let socket = daemon_socket(root);
            if !socket.exists() {
                bail!("the nami daemon isn't running ({} is missing); run nami as root, or start it (install.sh sets it up)", socket.display());
            }
            let mut store = Self::open_direct_readonly(root)?;
            store.daemon = Some(socket);
            Ok(store)
        }
    }

    pub fn open_direct(root: &Path, lock: bool) -> Result<Self> {
        let store = root.join("nix/store");
        // (Read-only for everyone else: store_lock.rs.)
        crate::store_lock::write(&store)?;
        // migrate.rs: /nami, or /nix/var/nami where `/` can't hold it.
        let var = crate::migrate::make(root).with_context(|| format!("can't create {} (nami needs root to manage /nix)", crate::migrate::var_dir(root).display()))?;
        // Sorted into its layout once (layout.rs), before anything's read from it.
        crate::migrate::sort(&var);
        for dir in [&store, &crate::layout::db(&var), &var.join("profiles/per-user")] {
            fs::create_dir_all(dir).with_context(|| {
                format!("can't create {} (nami needs root to manage /nix)", dir.display())
            })?;
        }
        // Users create their own profile directory in here, like /tmp.
        fs::set_permissions(var.join("profiles/per-user"), fs::Permissions::from_mode(0o1777))?;
        let mut s = Self::open_direct_readonly(root)?;
        if lock {
            s._lock = Some(s.lock()?);
        }
        Ok(s)
    }

    pub fn open_direct_readonly(root: &Path) -> Result<Self> {
        let http = crate::net::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(60))
            .user_agent(concat!("nami/", env!("CARGO_PKG_VERSION")))
            .build();
        let nix = crate::nix::store::Nix::detect(root);
        let store = Store { root: root.to_path_buf(), http, caches: std::sync::RwLock::new(Vec::new()), _lock: None, daemon: None, nix, own_cache: false };
        store.reload_caches()?;
        Ok(store)
    }

    pub fn reload_caches(&self) -> Result<()> {
        // A mirror of cache.nixos.org (`nixos-mirror`) is fetched from in its place, but its
        // paths are still checked against cache.nixos.org's key, so it can never forge one.
        let nixos = fs::read_to_string(crate::layout::nixos_mirror(&self.var_dir())).ok().map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| ["http://", "https://", "file://"].iter().any(|p| s.starts_with(p)));
        let mut caches = vec![Cache { url: nixos.unwrap_or_else(|| NIXOS_CACHE.into()), key: NIXOS_CACHE_KEY.into() }];
        let var = self.var_dir();
        for (file, path) in [("caches.json", crate::layout::caches(&var)), (CATALOG_CACHES, crate::layout::catalog_caches(&var))] {
            if let Ok(data) = fs::read(path) {
                for c in serde_json::from_slice::<Vec<Cache>>(&data).with_context(|| format!("reading {file}"))? {
                    if !caches.contains(&c) {
                        caches.push(c);
                    }
                }
            }
        }
        *self.caches.write().unwrap() = caches;
        Ok(())
    }

    pub fn caches(&self) -> Vec<Cache> {
        self.caches.read().unwrap().clone()
    }

    /// Done changing the store, while it's still read here: nami runs that change it wait on this.
    pub fn release(&self) {
        if let Some(l) = &self._lock {
            let _ = l.unlock();
        }
    }

    pub fn lock(&self) -> Result<File> {
        let lock = File::create(crate::layout::lock(&self.var_dir()))?;
        if lock.try_lock().is_err() {
            // Said, not printed: in the daemon it goes to whoever waits, not to its log.
            crate::say!("waiting for another nami to finish (one that's installing, building or trying a computer)...");
            lock.lock().context("locking nami state")?;
        }
        Ok(lock)
    }

    pub fn daemon(&self) -> Option<&Path> {
        self.daemon.as_deref()
    }

    pub fn nix(&self) -> Option<&crate::nix::store::Nix> {
        self.nix.as_ref()
    }

    /// Inside the store when it's ours, so entering is a rename; elsewhere under Nix.
    pub fn staging_dir(&self) -> Result<PathBuf> {
        let dir = match self.nix {
            Some(_) => self.cache_dir().join("staging"),
            None => self.phys(STORE_DIR),
        };
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    pub fn commit_path(&self, tmp: &Path, logical: &str, references: Vec<String>) -> Result<()> {
        let Some(nix) = &self.nix else {
            let dest = self.phys(logical);
            if dest.symlink_metadata().is_ok() {
                remove_tree(&dest)?; // left over from an interrupted run, never registered
            }
            put_in_place(tmp, &dest).with_context(|| format!("moving {} to {}", tmp.display(), dest.display()))?;
            return self.register(logical, references).with_context(|| format!("registering {logical}"));
        };
        let (nar_hash, nar_size) = nar::hash_path(tmp)?;
        if !self.phys(logical).exists() {
            nix.import(&[(logical.to_string(), tmp.to_path_buf(), references.clone())])
                .with_context(|| format!("adding {logical} to Nix's store"))?;
        }
        remove_tree(tmp)?;
        nix.add_root(base_name(logical))?;
        let entry = PathInfo { references, nar_hash, nar_size, built: true };
        write_atomic(&self.db_entry(base_name(logical)), &serde_json::to_vec(&entry)?)
    }

    /// The store as read by someone who only looks (`nami recipe show`): downloads go in
    /// their own cache when they aren't root.
    pub fn open_to_look(root: &Path) -> Result<Self> {
        let mut s = Self::open_direct_readonly(root)?;
        s.own_cache = !crate::profile::is_root();
        Ok(s)
    }

    pub fn cache_dir(&self) -> PathBuf {
        if self.daemon.is_none() && !self.own_cache {
            return crate::layout::cache(&self.var_dir());
        }
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        base.join("nami")
    }

    /// Users may only use caches root trusts: the daemon downloads for them,
    /// and accepting a key is a decision for the whole machine.
    pub fn check_user_caches(&self, wanted: &[Cache]) -> Result<()> {
        let trusted = self.caches();
        for c in wanted {
            if !trusted.contains(c) {
                bail!("cache {} isn't trusted on this machine; root can add it with `caches` in the system file", c.url);
            }
        }
        Ok(())
    }

    pub fn ensure_graphics(&self) -> Result<()> {
        match &self.daemon {
            Some(socket) => crate::daemon::client::ensure_graphics(socket),
            None => Ok(()), // root: the system profile handles its own runtime
        }
    }

    pub fn set_caches(&self, extra: &[Cache]) -> Result<()> {
        ensure!(self.daemon.is_none(), "only root can change the machine's caches");
        for c in extra {
            ensure!(c.key.split_once(':').is_some_and(|(n, k)| !n.is_empty() && k.len() == 44), "cache {}: key must look like name:base64", c.url);
        }
        write_atomic(&crate::layout::caches(&self.var_dir()), &serde_json::to_vec_pretty(extra)?)?;
        self.reload_caches()
    }

    fn trusted_keys(&self) -> Vec<String> {
        self.caches.read().unwrap().iter().map(|c| c.key.clone()).collect()
    }

    fn cache_get(&self, cache_url: &str, rel: &str) -> Result<Option<Box<dyn Read + Send + Sync>>> {
        if cache_url.starts_with("http://") || cache_url.starts_with("https://") {
            let url = format!("{}/{rel}", cache_url.trim_end_matches('/'));
            let mut attempt = 0;
            loop {
                match self.http.get(&url).call() {
                    Ok(resp) => return Ok(Some(resp.into_reader())),
                    Err(crate::net::Error::Status(404 | 403, _)) => return Ok(None),
                    // Out of room where it's going: trying again won't make room.
                    Err(crate::net::Error::Status(507, resp)) => {
                        let mut why = String::new();
                        let _ = resp.into_reader().take(500).read_to_string(&mut why);
                        let why = why.trim();
                        bail!("fetching {url}: {}", if why.is_empty() { "the server has no room for it (507)" } else { why });
                    }
                    Err(e @ (crate::net::Error::Transport(_) | crate::net::Error::Status(429 | 500..=599, _))) if attempt < 3 => {
                        attempt += 1;
                        crate::say!("{}", retry_said(&url, &e, 1 << attempt));
                        std::thread::sleep(Duration::from_secs(1 << attempt));
                    }
                    Err(e) => return Err(e).with_context(|| format!("fetching {url}")),
                }
            }
        } else {
            let dir = cache_url.strip_prefix("file://").unwrap_or(cache_url);
            match File::open(Path::new(dir).join(rel)) {
                Ok(f) => Ok(Some(Box::new(f))),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e).with_context(|| format!("reading {dir}/{rel}")),
            }
        }
    }

    pub fn path_info(&self, base: &str) -> Result<PathInfo> {
        Ok(serde_json::from_slice(&fs::read(self.db_entry(base))?)?)
    }

    /// cache.nixos.org never has paths nami builds, so it isn't asked.
    pub fn substitutable(&self, paths: &[String]) -> bool {
        let caches: Vec<Cache> = self.caches.read().unwrap()[1..].to_vec();
        !caches.is_empty()
            && paths.iter().all(|p| {
                let hash = base_name(p).split('-').next().unwrap_or_default();
                caches.iter().any(|c| matches!(self.cache_get(&c.url, &format!("{hash}.narinfo")), Ok(Some(_))))
            })
    }

    pub fn var_dir(&self) -> PathBuf {
        crate::migrate::var_dir(&self.root)
    }

    /// The store's records (layout.rs): state/db.
    pub fn db_dir(&self) -> PathBuf {
        crate::layout::db(&self.var_dir())
    }

    pub fn phys(&self, logical: &str) -> PathBuf {
        self.root.join(logical.trim_start_matches('/'))
    }

    fn db_entry(&self, base: &str) -> PathBuf {
        self.db_dir().join(format!("{base}.json"))
    }

    pub fn is_valid(&self, base: &str) -> bool {
        // Under Nix, check it's there too: Nix's GC may have taken a path nami no longer roots.
        self.db_entry(base).exists() && (self.nix.is_none() || self.phys(&format!("{STORE_DIR}/{base}")).exists())
    }

    fn references(&self, base: &str) -> Result<Vec<String>> {
        Ok(self.path_info(base)?.references)
    }

    pub fn http(&self) -> &crate::net::Agent {
        &self.http
    }

    pub fn realise(&self, paths: &[String]) -> Result<()> {
        // An agent's change: what it downloads within its max-download: (crate::agents).
        if crate::agents::download_limited() && !paths.iter().all(|p| self.is_valid(base_name(p))) {
            crate::agents::check_download(self.download_size(paths))?;
        }
        // (Someone who only looks needs a program for it too: git, to read an AUR package.)
        let looking = || self.own_cache.then(|| daemon_socket(&self.root)).filter(|s| s.exists());
        if let Some(socket) = self.daemon.clone().or_else(looking) {
            if paths.iter().all(|p| self.is_valid(base_name(p))) {
                return Ok(());
            }
            self.can_download(paths)?;
            return crate::daemon::client::realise(&socket, paths);
        }
        if let Some(nix) = &self.nix {
            return self.realise_with_nix(nix, paths);
        }
        if !paths.iter().all(|p| self.is_valid(base_name(p))) {
            self.can_download(paths)?;
        }
        // 1. Walk the closure via narinfo References, stopping at valid paths.
        let mut seen: HashSet<String> = HashSet::new();
        let mut frontier: Vec<String> = paths.iter().map(|p| base_name(p).to_string()).collect();
        let mut missing: BTreeMap<String, NarInfo> = BTreeMap::new();
        while !frontier.is_empty() {
            frontier.retain(|b| !self.is_valid(b) && seen.insert(b.clone()));
            let infos = par_map(&frontier, |b| self.fetch_narinfo(b))?;
            frontier = infos.iter().flat_map(|i| i.references.clone()).collect();
            missing.extend(infos.into_iter().map(|i| (i.base_name().to_string(), i)));
        }
        if missing.is_empty() {
            return Ok(());
        }

        let total: u64 = missing.values().map(|i| i.nar_size).sum();
        crate::say!("fetching {} paths ({:.1} MiB unpacked)", missing.len(), total as f64 / 1048576.0);
        let infos: Vec<&NarInfo> = missing.values().collect();
        par_map(&infos, |info| self.fetch_nar(info))?;

        // 3. Register, so they count as valid only once the whole closure is there.
        for info in missing.values() {
            let entry = PathInfo {
                references: info.references.clone(),
                nar_hash: info.nar_hash.clone(),
                nar_size: info.nar_size,
                built: false,
            };
            write_atomic(&self.db_entry(info.base_name()), &serde_json::to_vec(&entry)?)?;
        }
        Ok(())
    }

    /// What realising `paths` would take: the store paths downloaded and their size unpacked,
    /// and the ones no binary cache has, which are built here. Nothing is fetched but narinfos.
    pub fn to_fetch(&self, paths: &[String]) -> Result<(usize, u64, Vec<String>)> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut frontier: Vec<String> = paths.iter().map(|p| base_name(p).to_string()).collect();
        let (mut count, mut bytes, mut built) = (0, 0, Vec::new());
        while !frontier.is_empty() {
            frontier.retain(|b| !self.is_valid(b) && seen.insert(b.clone()));
            let infos = par_map(&frontier, |b| self.find_narinfo(b))?;
            let mut next = Vec::new();
            for (b, info) in frontier.iter().zip(infos) {
                match info {
                    Some(i) => {
                        count += 1;
                        bytes += i.nar_size;
                        next.extend(i.references.into_iter().filter(|r| r != b));
                    }
                    None => built.push(b.clone()),
                }
            }
            frontier = next;
        }
        built.sort();
        Ok((count, bytes, built))
    }

    /// What fetching `paths` downloads from binary caches, unpacked: the closure's paths that
    /// aren't here. A path no cache has (built here) counts nothing.
    fn download_size(&self, paths: &[String]) -> u64 {
        let mut seen: HashSet<String> = HashSet::new();
        let mut frontier: Vec<String> = paths.iter().map(|p| base_name(p).to_string()).collect();
        let mut total = 0;
        while !frontier.is_empty() {
            frontier.retain(|b| !self.is_valid(b) && seen.insert(b.clone()));
            let infos = par_map(&frontier, |b| self.find_narinfo(b).or(Ok(None))).unwrap_or_default();
            total += infos.iter().flatten().map(|i| i.nar_size).sum::<u64>();
            frontier = infos.into_iter().flatten().flat_map(|i| i.references).collect();
        }
        total
    }

    fn realise_with_nix(&self, nix: &crate::nix::store::Nix, paths: &[String]) -> Result<()> {
        let missing: Vec<String> = paths.iter().filter(|p| !self.is_valid(base_name(p))).cloned().collect();
        if missing.is_empty() {
            return Ok(());
        }
        let caches: Vec<(String, String)> = self.caches.read().unwrap()[1..].iter().map(|c| (c.url.clone(), c.key.clone())).collect();
        let have = nix.valid(&missing)?;
        let fetch: Vec<String> = missing.iter().filter(|p| !have.contains(*p)).cloned().collect();
        if !fetch.is_empty() {
            self.can_download(&fetch)?;
            crate::say!("fetching {} paths through Nix", fetch.len());
            nix.realise(&fetch, &caches)?;
        }
        for p in &missing {
            nix.add_root(base_name(p))?;
        }
        let closure: Vec<String> = nix.requisites(&missing)?.into_iter().filter(|p| !self.db_entry(base_name(p)).exists()).collect();
        for i in nix.info(&closure)? {
            let entry = PathInfo { references: i.references, nar_hash: i.nar_hash, nar_size: i.nar_size, built: false };
            write_atomic(&self.db_entry(base_name(&i.path)), &serde_json::to_vec(&entry)?)?;
        }
        Ok(())
    }

    /// Before a download, when some of `paths` aren't here: one plain line when there's surely
    /// no way to the internet (no route out, and every cache is out there), not a network error
    /// per path after trying. Where it can't be told (a Mac), or a cache is on this computer,
    /// it's tried as before.
    fn can_download(&self, paths: &[String]) -> Result<()> {
        if crate::net::way_out() != Some(false) || self.caches().iter().any(|c| on_this_computer(&c.url)) {
            return Ok(());
        }
        let wanted: Vec<&str> = paths.iter().map(|p| base_name(p)).filter(|b| !self.is_valid(b)).collect();
        Err(crate::errors::coded(crate::errors::Code::Network, no_internet(&command_run(), &wanted)))
    }

    /// An error when it can't be told, never "no cache has it", which would leave the package
    /// out quietly.
    pub fn in_a_cache(&self, base: &str) -> Result<bool> {
        Ok(self.find_narinfo(base)?.is_some())
    }

    fn fetch_narinfo(&self, base: &str) -> Result<NarInfo> {
        self.find_narinfo(base)?.ok_or_else(|| {
            if crate::index::MAC {
                anyhow::anyhow!("{base} isn't ready-built for Mac (no binary cache has it for {}), and nami builds only the catalog's unfree packages on a Mac", crate::index::SYSTEM)
            } else {
                anyhow::anyhow!("{base} is not in any binary cache (unfree, or not built by Hydra?)")
            }
        })
    }

    fn find_narinfo(&self, base: &str) -> Result<Option<NarInfo>> {
        let hash = base.split('-').next().unwrap_or(base);
        let caches = self.caches();
        let keys = self.trusted_keys();
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        for cache in &caches {
            let Some(mut body) = self.cache_get(&cache.url, &format!("{hash}.narinfo"))? else { continue };
            let mut text = String::new();
            body.read_to_string(&mut text)?;
            let mut info = NarInfo::parse(&text)?;
            if info.base_name() != base {
                bail!("{} returned narinfo for {} instead of {base}", cache.url, info.store_path);
            }
            info.verify(&keys).with_context(|| format!("{base} from {}: its signature doesn't check out, so it isn't used", cache.url))?;
            info.cache = cache.url.clone();
            return Ok(Some(info));
        }
        Ok(None)
    }

    fn fetch_nar(&self, info: &NarInfo) -> Result<()> {
        let dest = self.phys(&info.store_path);
        if dest.symlink_metadata().is_ok() {
            // Left over from an interrupted run: never registered, so redo it.
            remove_tree(&dest)?;
        }
        let tmp = self.root.join("nix/store").join(format!(".nami-tmp-{}", info.base_name()));
        self.unpack_nar(info, &tmp)?;
        put_in_place(&tmp, &dest).with_context(|| format!("moving {} to {}", tmp.display(), dest.display()))?;
        crate::say!("  {}", info.base_name());
        Ok(())
    }

    pub fn peek(&self, path: &str, dest: &Path) -> Result<()> {
        let info = self.fetch_narinfo(base_name(path))?;
        self.unpack_nar(&info, dest)
    }

    fn unpack_nar(&self, info: &NarInfo, tmp: &Path) -> Result<()> {
        if tmp.symlink_metadata().is_ok() {
            remove_tree(tmp)?;
        }
        // The signature covers the hash and size, not the body or where it is: the body is kept
        // aside (unnamed, beside the tree) and checked before any of it is unpacked.
        let mut nar = self.fetch_checked_nar(info, tmp.parent().unwrap_or(Path::new(".")))?;
        nar::unpack(&mut std::io::BufReader::new(&mut nar), tmp).with_context(|| format!("unpacking {}", info.store_path))
    }

    /// The NAR the narinfo names, decompressed into an unnamed file in `dir`, once its size
    /// and hash match the signed ones. Never more than `NarSize` is taken in.
    fn fetch_checked_nar(&self, info: &NarInfo, dir: &Path) -> Result<File> {
        ensure!(safe_nar_url(&info.url), "{}: its URL {:?} points outside the cache, so it isn't used", info.store_path, info.url);
        let body = self
            .cache_get(&info.cache, &info.url)?
            .with_context(|| format!("{}/{} is missing", info.cache, info.url))?;
        // Compressed, it's never much bigger than the archive; this only stops an endless body.
        let body = body.take(info.nar_size.saturating_mul(2).saturating_add(1 << 20));
        let decompressed: Box<dyn Read> = match info.compression.as_str() {
            "zstd" => Box::new(zstd::stream::read::Decoder::new(body)?),
            "xz" => Box::new(liblzma::read::XzDecoder::new(body)),
            "none" => Box::new(body),
            other => bail!("unsupported NAR compression {other:?}"),
        };
        let mut hashing = nar::HashingReader::new(decompressed.take(info.nar_size.saturating_add(1)));
        let path = dir.join(format!(".nami-nar-{}-{}", info.base_name(), std::process::id()));
        let _ = fs::remove_file(&path);
        let mut file = nar::create_new(&path).with_context(|| format!("creating {}", path.display()))?;
        let _ = fs::remove_file(&path);
        std::io::copy(&mut hashing, &mut file).with_context(|| format!("downloading {}", info.store_path))?;
        let (size, hash) = (hashing.count, hashing.finish());
        if size != info.nar_size || hash != info.nar_hash {
            bail!("{}: NAR hash mismatch (got {hash}, {size} bytes)", info.store_path);
        }
        std::io::Seek::rewind(&mut file)?;
        Ok(file)
    }

    pub fn register(&self, logical: &str, references: Vec<String>) -> Result<()> {
        let (nar_hash, nar_size) = nar::hash_path(&self.phys(logical))?;
        let entry = PathInfo { references, nar_hash, nar_size, built: true };
        write_atomic(&self.db_entry(base_name(logical)), &serde_json::to_vec(&entry)?)
    }

    /// Content-addressed: the same content and name always give the same store path.
    pub fn add_path(&self, src: &Path, name: &str) -> Result<String> {
        self.add_path_referring(src, name, &[])
    }

    /// For a tree that points into other store paths: those of `candidates` it mentions are
    /// its references, so gc keeps them while it's used.
    pub fn add_path_referring(&self, src: &Path, name: &str, candidates: &[String]) -> Result<String> {
        let dir = match &self.daemon {
            Some(_) => self.cache_dir(),
            None => self.staging_dir()?,
        };
        fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        let tmp = dir.join(format!(".nami-add-{}.nar", std::process::id()));
        let mut w = nar::HashingWriter::new(std::io::BufWriter::new(File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?));
        nar::dump(src, &mut w).with_context(|| format!("archiving {}", src.display()))?;
        std::io::Write::flush(&mut w)?;
        let nar_hash = w.finish();
        let result = match &self.daemon {
            Some(socket) => crate::daemon::client::add_nar(socket, &tmp, name, candidates),
            None => self.add_nar_file(&tmp, &nar_hash, name, candidates),
        };
        fs::remove_file(&tmp)?;
        result
    }

    /// Its references are those of `candidates` it mentions, and they're part of its path, so
    /// a tree never gets a path with references missing: the daemon takes these from anyone.
    pub fn add_nar_file(&self, nar_file: &Path, nar_hash: &str, name: &str, candidates: &[String]) -> Result<String> {
        ensure!(valid_store_name(name), "bad store path name {name:?}");
        let candidates: Vec<String> = candidates.iter().filter(|c| c.len() > 33 && valid_store_name(c) && self.is_valid(c)).cloned().collect();
        let plain = store_path(&format!("tray-source:{nar_hash}:{name}"), name);
        if candidates.is_empty() && self.is_valid(base_name(&plain)) {
            return Ok(plain);
        }
        let tmp = self.staging_dir()?.join(format!(".nami-add-{}-{name}", std::process::id()));
        if tmp.symlink_metadata().is_ok() {
            remove_tree(&tmp)?;
        }
        nar::unpack(&mut std::io::BufReader::new(File::open(nar_file)?), &tmp).with_context(|| format!("unpacking into {}", tmp.display()))?;
        let refs = if candidates.is_empty() { Vec::new() } else { crate::build::scan_references(&tmp, &candidates).with_context(|| format!("looking for references in {}", tmp.display()))? };
        let logical = if refs.is_empty() { plain } else { store_path(&format!("nami-tree:{nar_hash}:{}:{name}", refs.join(":")), name) };
        if self.is_valid(base_name(&logical)) {
            remove_tree(&tmp)?;
        } else {
            self.commit_path(&tmp, &logical, refs)?;
        }
        Ok(logical)
    }

    pub fn closure(&self, roots: &[String]) -> Result<BTreeSet<String>> {
        let mut live: BTreeSet<String> = BTreeSet::new();
        let mut stack: Vec<String> = roots.iter().map(|p| base_name(p).to_string()).collect();
        while let Some(b) = stack.pop() {
            if self.is_valid(&b) && live.insert(b.clone()) {
                stack.extend(self.references(&b)?);
            }
        }
        Ok(live)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn gc(&self, roots: &[String]) -> Result<(usize, u64)> {
        self.gc_with(roots, &Sweep { progress: true, ..Default::default() })
    }

    /// Paths registered within the last `secs` seconds.
    fn registered_within(&self, secs: u64) -> Vec<String> {
        // NAMI_NOW in tests.
        let since = std::time::UNIX_EPOCH + Duration::from_secs(crate::cleanup::now().saturating_sub(secs));
        fs::read_dir(self.db_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= since))
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(|b| format!("{STORE_DIR}/{b}")))
            .collect()
    }

    pub fn gc_with(&self, roots: &[String], sweep: &Sweep) -> Result<(usize, u64)> {
        let mut roots = roots.to_vec();
        if let Some(secs) = sweep.spare_newer_than {
            roots.extend(self.registered_within(secs));
        }
        let live = self.closure(&roots)?;
        let (deleted, freed) = match &self.nix {
            Some(nix) => self.gc_with_nix(nix, &live)?,
            None => self.gc_paths(&live, sweep)?,
        };
        let (apps, size) = crate::casks::sweep(self);
        if sweep.progress && apps > 0 {
            crate::say!("removed {apps} {} from Homebrew's casks ({:.1} MiB)", if apps == 1 { "app" } else { "apps" }, size as f64 / 1048576.0);
        }
        let (kegs, keg_size) = crate::formulae::sweep(self);
        if sweep.progress && kegs > 0 {
            crate::say!("removed {kegs} {} of Homebrew's formulae ({:.1} MiB)", if kegs == 1 { "keg" } else { "kegs" }, keg_size as f64 / 1048576.0);
        }
        Ok((deleted + apps + kegs, freed + size + keg_size))
    }

    fn gc_paths(&self, live: &BTreeSet<String>, sweep: &Sweep) -> Result<(usize, u64)> {
        let dead: Vec<String> = fs::read_dir(self.db_dir())?
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".json").map(String::from))
            .filter(|b| !live.contains(b))
            .collect();
        if sweep.progress && !dead.is_empty() {
            let size: u64 = dead.iter().filter_map(|b| self.path_info(b).ok()).map(|i| i.nar_size).sum();
            crate::say!("removing {} paths ({:.1} MiB)", dead.len(), size as f64 / 1048576.0);
        }
        let (mut deleted, mut freed) = (0, 0);
        for base in &dead {
            let base = base.as_str();
            if sweep.progress {
                crate::say!("  {base}");
            }
            freed += self.path_info(base).map(|i| i.nar_size).unwrap_or(0);
            // Unregister first: a half-deleted path must never look valid.
            fs::remove_file(self.db_entry(base))?;
            let path = self.phys(&format!("{STORE_DIR}/{base}"));
            if path.symlink_metadata().is_ok() {
                remove_tree(&path)?;
            }
            deleted += 1;
        }
        Ok((deleted, freed))
    }

    /// Under Nix: root exactly what's live, then ask Nix to delete the rest of nami's paths.
    fn gc_with_nix(&self, nix: &crate::nix::store::Nix, live: &BTreeSet<String>) -> Result<(usize, u64)> {
        nix.sync_roots(live)?;
        let mut dead = Vec::new();
        for entry in fs::read_dir(self.db_dir())? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(base) = name.strip_suffix(".json")
                && !live.contains(base) {
                    dead.push(base.to_string());
                }
        }
        let paths: Vec<String> = dead.iter().map(|b| format!("{STORE_DIR}/{b}")).collect();
        nix.delete(&paths)?;
        let (mut deleted, mut freed) = (0, 0);
        for b in &dead {
            if !self.phys(&format!("{STORE_DIR}/{b}")).exists() {
                freed += self.path_info(b).map(|i| i.nar_size).unwrap_or(0);
                deleted += 1;
            }
            // Forget it either way: if Nix kept it, it's Nix's now.
            fs::remove_file(self.db_entry(b))?;
        }
        Ok((deleted, freed))
    }
}

/// Hashed the way Nix does it: sha256, XOR-folded to 160 bits, nix-base32.
pub fn store_path(fingerprint: &str, name: &str) -> String {
    use sha2::{Digest, Sha256};
    let full = Sha256::digest(fingerprint.as_bytes());
    let mut short = [0u8; 20];
    for (i, b) in full.iter().enumerate() {
        short[i % 20] ^= b;
    }
    format!("{STORE_DIR}/{}-{name}", crate::nix::base32::encode(&short))
}

pub fn valid_store_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 211 && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "+-._?=".contains(c))
}

/// A cache that works without the internet: a folder, or a server on this computer.
fn on_this_computer(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.strip_prefix('[').and_then(|h| h.split_once(']')).map_or_else(|| host.split(':').next().unwrap_or_default(), |(h, _)| h);
    url.starts_with('/') || url.starts_with("file:") || host == "localhost" || host.starts_with("127.") || host == "::1"
}

/// The nami command that's running (`install`, `apply`), to say what needs the download.
fn command_run() -> String {
    std::env::args().skip(1).find(|a| !a.starts_with('-')).unwrap_or_else(|| "nami".into())
}

/// "no internet connection: nami install needs to download firefox" (the store paths' names,
/// without their hashes and versions; a few, then how many more).
fn no_internet(command: &str, bases: &[&str]) -> String {
    let mut names: Vec<String> = Vec::new();
    for b in bases {
        let name = b.split_once('-').map_or(*b, |(_, n)| n);
        let words: Vec<&str> = name.split('-').take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit())).collect();
        let name = if words.is_empty() { name.to_string() } else { words.join("-") };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let what = match names.len() {
        0 => "what it needs".to_string(),
        1 => names[0].clone(),
        2 => format!("{} and {}", names[0], names[1]),
        3 => format!("{}, {} and {}", names[0], names[1], names[2]),
        n => format!("{}, {} and {} more", names[0], names[1], n - 2),
    };
    let who = if command == "nami" { "nami".to_string() } else { format!("nami {command}") };
    format!("no internet connection: {who} needs to download {what}")
}

pub fn base_name(path: &str) -> &str {
    path.trim_start_matches(STORE_DIR).trim_start_matches('/')
}

pub fn make_writable(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        for entry in fs::read_dir(path)? {
            make_writable(&entry?.path())?;
        }
    }
    Ok(())
}

pub fn remove_tree(path: &Path) -> Result<()> {
    if path.symlink_metadata()?.is_dir() {
        make_writable(path)?;
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// macOS renames a read-only folder only for root, so anyone else's is made writable for the
/// rename and read-only again after.
fn put_in_place(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    match fs::rename(tmp, dest) {
        Err(e) if cfg!(target_os = "macos") && e.kind() == std::io::ErrorKind::PermissionDenied && tmp.symlink_metadata().is_ok_and(|m| m.is_dir()) => {
            let mode = tmp.symlink_metadata()?.permissions();
            fs::set_permissions(tmp, fs::Permissions::from_mode(mode.mode() | 0o200))?;
            if let Err(e) = fs::rename(tmp, dest) {
                let _ = fs::set_permissions(tmp, mode);
                return Err(e);
            }
            fs::set_permissions(dest, mode)
        }
        r => r,
    }
}

/// A narinfo's `URL` is a path inside its cache: never absolute, never climbing out with `..`
/// (a `file://` cache would read any file the reader can).
fn safe_nar_url(url: &str) -> bool {
    !url.is_empty() && !url.starts_with('/') && !url.contains('\0') && !url.contains("://") && url.split(['/', '\\']).all(|part| part != "..")
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    write_atomic_mode(path, data, 0o644)
}

/// Written beside `path` as `<path>.tmp.<pid>`, a new file that's never one a link points to
/// (root writes these in folders others may own), then renamed over `path`.
pub fn write_atomic_mode(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut name = path.file_name().with_context(|| format!("{} isn't a file name", path.display()))?.to_os_string();
    name.push(format!(".tmp.{}", std::process::id()));
    let tmp = path.with_file_name(name);
    let open = || fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(mode).open(&tmp);
    let mut f = match open() {
        Ok(f) => f,
        // Left by an earlier run with this pid: only a plain file is taken away, never followed.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            fs::remove_file(&tmp).with_context(|| format!("removing {}", tmp.display()))?;
            open()?
        }
        Err(e) => return Err(e).with_context(|| format!("creating {}", tmp.display())),
    };
    // The umask only ever narrows the mode; this puts back exactly `mode` (passwd stays readable).
    let written = f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode)).and_then(|_| f.write_all(data)).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = written.and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("writing {}", path.display()));
    }
    Ok(())
}

fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<R>>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..JOBS.min(items.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                let r = f(&items[i]);
                let failed = r.is_err();
                results.lock().unwrap()[i] = Some(r);
                if failed {
                    next.store(items.len(), Ordering::Relaxed);
                }
            });
        }
    });
    let mut out = Vec::with_capacity(items.len());
    for r in results.into_inner().unwrap().into_iter().flatten() {
        out.push(r?);
    }
    Ok(out)
}

fn retry_said(url: &str, e: &crate::net::Error, secs: u64) -> String {
    let host = url.split_once("://").map_or(url, |(_, r)| r.split('/').next().unwrap_or(r));
    let why = match e {
        crate::net::Error::Status(429, _) => "it's busy".to_string(),
        crate::net::Error::Status(code, _) => format!("it answered {code}"),
        crate::net::Error::Transport(t) => match t.kind() {
            crate::net::ErrorKind::Dns => "its name can't be looked up (is this computer online?)".to_string(),
            crate::net::ErrorKind::ConnectionFailed => "no connection to it".to_string(),
            crate::net::ErrorKind::Io => "the connection dropped".to_string(),
            k => k.to_string(),
        },
    };
    format!("{host}: {why}; trying again in {secs} s")
}

#[cfg(test)]
mod tests {
    use std::fs;

    fn token(out: &mut Vec<u8>, v: &[u8]) {
        out.extend((v.len() as u64).to_le_bytes());
        out.extend(v);
        out.resize(out.len() + (8 - v.len() % 8) % 8, 0);
    }

    /// A body that doesn't match the signed hash and size never reaches the disk, not even a
    /// link it makes; a URL outside the cache isn't read.
    #[test]
    fn a_nar_is_checked_before_anything_is_unpacked() {
        let dir = std::env::temp_dir().join(format!("nami-store-nar-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("cache/nar")).unwrap();
        let store = super::Store::open_direct_readonly(&dir.join("root")).unwrap();
        let mut good = Vec::new();
        for t in ["nix-archive-1", "(", "type", "regular", "contents", "hi", ")"] {
            token(&mut good, t.as_bytes());
        }
        let mut evil = Vec::new();
        for t in ["nix-archive-1", "(", "type", "directory", "entry", "(", "name", "x", "node", "(", "type", "symlink", "target", "/nonexistent", ")", ")", ")"] {
            token(&mut evil, t.as_bytes());
        }
        let mut h = crate::nar::HashingReader::new(good.as_slice());
        std::io::copy(&mut h, &mut std::io::sink()).unwrap();
        let (size, hash) = (h.count, h.finish());
        let info = |url: &str| crate::narinfo::NarInfo {
            store_path: "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-x".into(),
            url: url.into(),
            compression: "none".into(),
            nar_hash: hash.clone(),
            nar_size: size,
            references: vec![],
            sigs: vec![],
            cache: format!("file://{}", dir.join("cache").display()),
        };
        fs::write(dir.join("cache/nar/good.nar"), &good).unwrap();
        fs::write(dir.join("cache/nar/evil.nar"), &evil).unwrap();
        let mut longer = good.clone();
        longer.extend([0u8; 64]);
        fs::write(dir.join("cache/nar/longer.nar"), &longer).unwrap();
        fs::write(dir.join("outside.nar"), &good).unwrap();
        let out = dir.join("out");
        fs::create_dir_all(&out).unwrap();

        assert!(store.unpack_nar(&info("nar/evil.nar"), &out.join("evil")).is_err());
        assert!(out.join("evil").symlink_metadata().is_err());
        assert!(store.unpack_nar(&info("nar/longer.nar"), &out.join("longer")).is_err());
        assert!(out.join("longer").symlink_metadata().is_err());
        for url in ["../outside.nar", "nar/../../outside.nar", &dir.join("outside.nar").display().to_string()] {
            assert!(store.unpack_nar(&info(url), &out.join("outside")).is_err(), "{url}");
        }
        store.unpack_nar(&info("nar/good.nar"), &out.join("good")).unwrap();
        assert_eq!(fs::read_to_string(out.join("good")).unwrap(), "hi");
        // Nothing is left beside it.
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
        super::make_writable(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Root writes these in folders others may own: a link at the temporary name is never followed.
    #[test]
    fn write_atomic_never_writes_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nami-store-atomic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim");
        fs::write(&victim, "mine").unwrap();
        let file = dir.join("nami.lock");
        std::os::unix::fs::symlink(&victim, dir.join(format!("nami.lock.tmp.{}", std::process::id()))).unwrap();
        std::os::unix::fs::symlink(&victim, dir.join("nami.tmp")).unwrap();
        super::write_atomic(&file, b"lock").unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "mine");
        assert_eq!(fs::read_to_string(&file).unwrap(), "lock");
        assert!(!fs::symlink_metadata(&file).unwrap().file_type().is_symlink());
        super::write_atomic_mode(&dir.join("secret"), b"s", 0o600).unwrap();
        assert_eq!(fs::metadata(dir.join("secret")).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_retry_says_the_server_and_why_in_words() {
        // Nothing listens on port 9 here: the connection is refused.
        let e = crate::net::get("http://127.0.0.1:9/abc.narinfo").call().unwrap_err();
        assert_eq!(super::retry_said("http://127.0.0.1:9/abc.narinfo", &e, 2), "127.0.0.1:9: no connection to it; trying again in 2 s");
    }

    #[test]
    fn offline_it_says_what_needed_the_download_in_one_line() {
        let firefox = "s8b2l0yq2q3k8w6xj9a1v3m7d0h4f5c2-firefox-133.0";
        assert_eq!(super::no_internet("install", &[firefox]), "no internet connection: nami install needs to download firefox");
        assert_eq!(super::no_internet("install", &[firefox, "aaaa-firefox-133.0-man", "bbbb-gtk+3-3.24.43"]), "no internet connection: nami install needs to download firefox and gtk+3");
        assert_eq!(super::no_internet("apply", &["a-vlc-3.0.21", "b-gimp-3.0", "c-python3-3.12.8-env", "d-hello-2.12"]), "no internet connection: nami apply needs to download vlc, gimp and 2 more");
        assert_eq!(super::no_internet("nami", &["a-user-environment"]), "no internet connection: nami needs to download user-environment");
    }

    #[test]
    fn a_cache_on_this_computer_works_offline() {
        for here in ["/var/cache/nami", "file:///srv/cache", "http://localhost:8080", "http://127.0.0.1:5000/c", "http://[::1]:80", "http://u:p@localhost/x"] {
            assert!(super::on_this_computer(here), "{here}");
        }
        for out in ["https://cache.nixos.org", "http://10.0.2.2:8080", "https://localhost.example.com/c", "https://[2001:db8::1]/"] {
            assert!(!super::on_this_computer(out), "{out}");
        }
    }
}
