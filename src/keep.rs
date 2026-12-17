//! `keep:` and `nami keep`: a copy, by its sha256, of everything a setup has from outside
//! nixpkgs, in a place the person controls.
//!
//! nixpkgs reproduces itself: cache.nixos.org has its builds, and its sources are fetched by
//! hash. Everything else depends on someone still hosting a file: a Flathub build, a GitHub
//! release's file, a cask's download, a source tarball. So a nami file can say where copies go:
//!
//!     keep: /mnt/backup/nami        # a folder (another disk, a share): nami writes and reads it
//!     keep: https://files.example.org/nami   # the same folder, served: nami only reads it
//!
//! Unset, nothing is kept: a copy on the same disk doesn't outlive the disk, and Flatpak's
//! runtimes alone are gigabytes, so where the copies go is the person's choice.
//!
//! A keep is a plain folder, the same on any host:
//!
//! ```text
//! nami-keep        what it is ("1"), so a wrong folder isn't filled by mistake
//! index.json       {"version": 1, "items": {"<sha256>": {kind, name, of, size}}}
//! sha256/<hex>     each file, named by its sha256
//! ```
//! `of` says what a file is a copy of: its address, or `flatpak:<ref>@<commit>` for a Flathub
//! build (a Flatpak bundle of that commit, its sha256 being the bundle's). The index travels
//! with the files, so a keep moved to a new computer describes itself. A served keep's index is
//! remembered in nami's cache (cache/keep, or ~/.cache/nami/keep): it's only a copy.
//!
//! Applies and installs fill the keep as they fetch, when it's a folder that's there; `nami keep`
//! fills it for what nami.lock has now, and `nami keep --check` says what isn't in it.
//! `nami apply --locked` takes each file from the keep before its address, and checks first
//! that everything it needs can be had (this computer, the keep, or the address) before it
//! changes anything.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::lock::Download;

pub const INDEX: &str = "index.json";
pub const FILES: &str = "sha256";
pub const MARK: &str = "nami-keep";
const VERSION: u32 = 1;

/// What a kept file is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// `flatpak`, `flathub-remote`, `source`, `cask`, `cask-json`, `download`.
    pub kind: String,
    /// Said to people: `org.gnome.Calculator`, `ripgrep-14.1.1.tar.gz`.
    pub name: String,
    /// What it's a copy of: an address, or `flatpak:<ref>@<commit>`.
    pub of: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub version: u32,
    #[serde(default)]
    pub items: BTreeMap<String, Item>,
}

impl Index {
    pub fn find(&self, of: &str) -> Option<&str> {
        self.items.iter().find(|(_, i)| i.of == of).map(|(h, _)| h.as_str())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Dir(PathBuf),
    Url(String),
}

#[derive(Debug, Clone)]
pub struct Keep {
    pub place: Place,
    index: Index,
}

/// `flatpak:<ref>@<commit>`: what a Flathub build's bundle is a copy of.
pub fn flatpak_of(reference: &str, commit: &str) -> String {
    format!("flatpak:{reference}@{commit}")
}

/// The Flathub remote's own file (flathub.flatpakrepo), to add Flathub without the network.
pub const FLATHUB_REMOTE: &str = "flathub:remote";

pub fn is_sha256(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// The place a `keep:` value names: an http(s) address, a folder (`~/`, or relative to the
/// file's folder), or `file://`.
pub fn place_of(setting: &str, base: &Path) -> Result<Place> {
    let s = setting.trim();
    anyhow::ensure!(!s.is_empty(), "keep: needs a folder or an https:// address");
    if s.starts_with("https://") || s.starts_with("http://") {
        return Ok(Place::Url(s.trim_end_matches('/').to_string()));
    }
    let s = s.strip_prefix("file://").unwrap_or(s);
    let path = match s.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME").context("keep: ~/ needs a home folder")?).join(rest),
        None if s == "~" => PathBuf::from(std::env::var_os("HOME").context("keep: ~ needs a home folder")?),
        None => base.join(s),
    };
    anyhow::ensure!(!s.contains("://"), "keep: {s}: a folder, or an https:// address");
    Ok(Place::Dir(path))
}

/// Where a served keep's index is remembered: nami's cache (root's cache/keep, else yours).
fn cache_dir() -> PathBuf {
    if crate::profile::is_root() {
        let root = PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into()));
        return crate::layout::cache(&crate::migrate::var_dir(&root)).join("keep");
    }
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("nami/keep")
}

fn http() -> crate::net::Agent {
    crate::net::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(8))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent(concat!("nami/", env!("CARGO_PKG_VERSION")))
        .build()
}

pub fn sha256_file(file: &Path) -> Result<String> {
    let mut f = fs::File::open(file).with_context(|| format!("reading {}", file.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Copies `from` to `to` (a new file), held to `sha256`: a copy that isn't is taken away.
fn copy_checked(mut from: impl Read, to: &Path, sha256: &str, what: &str) -> Result<u64> {
    let mut out = std::io::BufWriter::new(fs::File::create(to).with_context(|| format!("writing {}", to.display()))?);
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut size = 0u64;
    let done = (|| -> Result<()> {
        loop {
            let n = from.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            size += n as u64;
        }
        out.flush()?;
        Ok(())
    })();
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if let Err(e) = done {
        let _ = fs::remove_file(to);
        return Err(e.context(format!("copying {what}")));
    }
    if got != sha256 {
        let _ = fs::remove_file(to);
        bail!("the kept copy of {what} isn't what was kept (its sha256 is {got}, not {sha256}), so it wasn't used");
    }
    Ok(size)
}

impl Keep {
    /// The keep a `keep:` value names, its index read (a server's: fetched, else remembered).
    pub fn open(setting: &str, base: &Path) -> Result<Keep> {
        Ok(Keep::at(place_of(setting, base)?))
    }

    pub fn at(place: Place) -> Keep {
        let index = match &place {
            Place::Dir(d) => read_index(&d.join(INDEX)),
            Place::Url(u) => served_index(u),
        };
        Keep { place, index }
    }

    /// Where it is, as said to people.
    pub fn shown(&self) -> String {
        match &self.place {
            Place::Dir(d) => d.display().to_string(),
            Place::Url(u) => u.clone(),
        }
    }

    /// A folder that's there: nami can add to it. (A folder that isn't there may be a disk
    /// that isn't plugged in: only `nami keep` makes one.)
    pub fn writable(&self) -> bool {
        matches!(&self.place, Place::Dir(d) if d.is_dir())
    }

    pub fn has(&self, sha256: &str) -> bool {
        self.index.items.contains_key(sha256)
    }

    pub fn find(&self, of: &str) -> Option<String> {
        self.index.find(of).map(str::to_string)
    }

    /// The kept file `sha256` copied to `dest`, held to its hash.
    pub fn get(&self, sha256: &str, dest: &Path) -> Result<()> {
        anyhow::ensure!(is_sha256(sha256), "{sha256:?} isn't a sha256");
        let what = self.index.items.get(sha256).map_or_else(|| sha256.to_string(), |i| i.name.clone());
        match &self.place {
            Place::Dir(d) => {
                let f = fs::File::open(d.join(FILES).join(sha256)).with_context(|| format!("{what} isn't in {}", d.display()))?;
                copy_checked(f, dest, sha256, &what)?;
            }
            Place::Url(u) => {
                let url = format!("{u}/{FILES}/{sha256}");
                let answer = http().get(&url).call().map_err(|e| anyhow::anyhow!("fetching {url}: {e}"))?;
                copy_checked(answer.into_reader(), dest, sha256, &what)?;
            }
        }
        Ok(())
    }

    /// Makes the folder a keep (`nami keep` does, the first time).
    pub fn make(&self) -> Result<()> {
        let Place::Dir(d) = &self.place else { bail!("{} is an address: nami keeps into a folder (`nami keep --to <folder>`), which you then put there", self.shown()) };
        let mark = d.join(MARK);
        if !mark.exists() {
            let empty = fs::read_dir(d).map(|mut r| r.next().is_none()).unwrap_or(true);
            anyhow::ensure!(empty || d.join(INDEX).exists(), "{} has other files in it: give keep: a folder of its own", d.display());
            fs::create_dir_all(d.join(FILES)).with_context(|| format!("making {}", d.display()))?;
            fs::write(&mark, format!("{VERSION}\n"))?;
        }
        Ok(())
    }

    /// A copy of `file` in the keep, by its sha256 (given when known). Returns it.
    pub fn put(&mut self, file: &Path, sha256: Option<&str>, mut item: Item) -> Result<String> {
        let Place::Dir(d) = self.place.clone() else { bail!("{} is an address: nami only reads it", self.shown()) };
        anyhow::ensure!(d.is_dir(), "{} isn't there (a disk that isn't plugged in?); `nami keep` makes it", d.display());
        if !d.join(MARK).exists() {
            self.make()?;
        }
        let sha = match sha256 {
            Some(h) => h.to_string(),
            None => sha256_file(file)?,
        };
        anyhow::ensure!(is_sha256(&sha), "{sha:?} isn't a sha256");
        let files = d.join(FILES);
        fs::create_dir_all(&files)?;
        let to = files.join(&sha);
        if !to.is_file() {
            let tmp = files.join(format!(".{sha}.{}", std::process::id()));
            item.size = copy_checked(fs::File::open(file).with_context(|| format!("reading {}", file.display()))?, &tmp, &sha, &item.name)?;
            fs::rename(&tmp, &to)?;
        } else {
            item.size = fs::metadata(&to)?.len();
        }
        // Several nami at once: one at a time adds to the index.
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(d.join(".lock"))?;
        // SAFETY: flock on a file this function holds open.
        unsafe { libc::flock(std::os::unix::io::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) };
        let mut index = read_index(&d.join(INDEX));
        index.version = VERSION;
        index.items.entry(sha.clone()).or_insert(item);
        let mut data = serde_json::to_vec_pretty(&index)?;
        data.push(b'\n');
        crate::store::write_atomic(&d.join(INDEX), &data)?;
        drop(lock);
        self.index = index;
        Ok(sha)
    }
}

fn read_index(file: &Path) -> Index {
    fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or(Index { version: VERSION, items: BTreeMap::new() })
}

fn served_index(url: &str) -> Index {
    let remembered = cache_dir().join(format!("{}.json", &crate::catalog::sha256_hex(url.as_bytes())[..24]));
    let fetched = http().get(&format!("{url}/{INDEX}")).call().ok().and_then(|r| r.into_string().ok()).filter(|t| serde_json::from_str::<Index>(t).is_ok());
    match fetched {
        Some(text) => {
            let _ = fs::create_dir_all(remembered.parent().unwrap());
            let _ = crate::store::write_atomic(&remembered, text.as_bytes());
            serde_json::from_str(&text).unwrap_or_default()
        }
        None => read_index(&remembered),
    }
}

// ---------- the keep this run uses ----------

static CURRENT: Mutex<Option<Keep>> = Mutex::new(None);
static FETCHED: Mutex<Vec<Download>> = Mutex::new(Vec::new());

/// The keep the file being applied names, for what's fetched from here on.
pub fn set_current(keep: Option<Keep>) {
    *CURRENT.lock().unwrap() = keep;
}

/// With the keep this run uses, if there's one.
pub fn with_current<R>(f: impl FnOnce(&mut Keep) -> R) -> Option<R> {
    CURRENT.lock().unwrap().as_mut().map(f)
}

/// The keep a nami file names, if it names one (read without the rest of the file).
pub fn of_file(file: &Path) -> Option<Result<Keep>> {
    of_text(&fs::read_to_string(file).ok()?, file)
}

/// The keep a nami file's text names; `file` is where it is (a relative folder is beside it).
pub fn of_text(text: &str, file: &Path) -> Option<Result<Keep>> {
    let v: serde_yaml::Value = crate::yaml_text::from_str(text).ok()?;
    let setting = v.get("keep")?.as_str()?.to_string();
    let base = crate::cmd::files::base_of(file);
    Some(Keep::open(&setting, &base))
}

/// Going back to an earlier change: the Flathub commits its nami.lock had, with the keep its
/// file named as this run's (unless one is already). A lock that can't be read has none.
pub fn restoring(snap: &crate::profile::ConfigSnapshot) -> BTreeMap<String, crate::lock::FlathubPin> {
    if CURRENT.lock().unwrap().is_none()
        && let Some(k) = of_text(&snap.text, Path::new(&snap.file)) {
            match k {
                Ok(k) => set_current(Some(k)),
                Err(e) => crate::say!("warning: keep: {e:#}"),
            }
        }
    snap.lock.as_deref().and_then(|t| crate::lock::parse(t).ok()).map(|l| l.flathub).unwrap_or_default()
}

/// A file was fetched (or found fetched before) for what's being made: noted, for nami.lock.
pub fn note_fetched(url: &str, sha256: &str) {
    let d = Download { url: url.to_string(), sha256: sha256.to_string() };
    let mut f = FETCHED.lock().unwrap();
    if !f.contains(&d) {
        f.push(d);
    }
}

/// What was fetched since the last call.
pub fn take_fetched() -> Vec<Download> {
    std::mem::take(&mut *FETCHED.lock().unwrap())
}

/// `file`, which is `url`'s, copied into the keep this run uses, if it's a folder that's there.
/// A copy that can't be made is said, not failed: the install went well.
pub fn keep_file(file: &Path, sha256: &str, url: &str, kind: &str, name: &str) {
    with_current(|k| {
        if !k.writable() || k.has(sha256) {
            return;
        }
        if let Err(e) = k.put(file, Some(sha256), Item { kind: kind.into(), name: name.into(), of: url.into(), size: 0 }) {
            crate::say!("warning: keeping a copy of {name} in {}: {e:#}", k.shown());
        }
    });
}

/// A .deb, .rpm or AppImage you installed, copied into the keep your user.nami.yaml names.
pub fn keep_opened(file: &Path, sha256: &str, name: &str) {
    if CURRENT.lock().unwrap().is_none() {
        match of_file(&crate::config::user_file()) {
            Some(Ok(k)) => set_current(Some(k)),
            Some(Err(e)) => {
                crate::say!("warning: keep: {e:#}");
                return;
            }
            None => return,
        }
    }
    let of = format!("file://{}", file.display());
    keep_file(file, sha256, &of, "download", name);
}

// ---------- the downloads you installed, in your nami.lock ----------

/// What your nami.lock records of a download you installed: a .deb, .rpm, AppImage or tarball
/// (a bundle is listed in your file, so it isn't).
pub fn opened_of(r: &crate::foreign::Record) -> Option<crate::lock::Opened> {
    (matches!(r.format.as_str(), "deb" | "rpm" | "appimage" | "tar") && is_sha256(&r.sha256))
        .then(|| crate::lock::Opened { name: r.name.clone(), version: r.version.clone(), format: r.format.clone(), sha256: r.sha256.clone(), from: r.from.clone() })
}

/// Your nami.lock's downloads, as they are after `id` was installed (`Some`) or removed. Only
/// when your user.nami.yaml is there: its lock is beside it. Said, never failed.
pub fn note_opened(id: &str, rec: Option<&crate::foreign::Record>) {
    // (Never the lock of whoever runs the tests.)
    if cfg!(test) || crate::profile::is_root() {
        return;
    }
    let file = crate::config::user_file();
    if !file.is_file() {
        return;
    }
    let path = crate::lock::path_for(&file);
    let done = (|| -> Result<()> {
        let mut lock = crate::lock::load(&path)?;
        let before = lock.opened.clone();
        match rec.and_then(opened_of) {
            Some(o) => drop(lock.opened.insert(id.to_string(), o)),
            None => drop(lock.opened.remove(id)),
        }
        if lock.opened != before {
            lock.version = crate::lock::VERSION;
            crate::lock::save(&path, &lock)?;
        }
        Ok(())
    })();
    if let Err(e) = done {
        crate::say!("warning: {}: {e:#}", path.display());
    }
}

/// The downloads you installed, as nami.lock has them: each by its name and version, and the
/// file it was (`file://`), by its sha256.
pub fn opened_needs(lock: &crate::lock::Lock) -> Vec<(String, Download)> {
    lock.opened.values().map(|o| (format!("{} {}", o.name, o.version), Download { url: format!("file://{}", o.from), sha256: o.sha256.clone() })).collect()
}

/// The downloads nami.lock has, with those installed here that it doesn't have yet (from
/// before nami.lock recorded them).
pub fn opened_now(old: &BTreeMap<String, crate::lock::Opened>, here: &[crate::foreign::Record]) -> BTreeMap<String, crate::lock::Opened> {
    let mut out = old.clone();
    for r in here {
        if !out.contains_key(&r.id)
            && let Some(o) = opened_of(r) {
                out.insert(r.id.clone(), o);
            }
    }
    out
}

/// `nami apply --locked`: the downloads nami.lock has that aren't installed here (or are
/// another file), installed again from the file they were, else from the keep. Returns those
/// that couldn't be, with why.
pub fn reinstall_opened(root: &Path, opened: &BTreeMap<String, crate::lock::Opened>) -> Vec<(String, String)> {
    let places = crate::foreign::Places::here();
    let mut left = Vec::new();
    for (id, o) in opened {
        if crate::foreign::read_record(&places, id).is_some_and(|r| r.sha256 == o.sha256) {
            continue;
        }
        let done = (|| -> Result<()> {
            let work = std::env::temp_dir().join(format!("nami-opened-{}", std::process::id()));
            let _ = fs::remove_dir_all(&work);
            fs::create_dir_all(&work)?;
            // Its own name: the kind of file is told by it.
            let name = Path::new(&o.from).file_name().map_or_else(|| format!("{id}.{}", o.format), |n| n.to_string_lossy().into_owned());
            let from = Path::new(&o.from);
            let file = if from.is_file() && sha256_file(from).ok().as_deref() == Some(o.sha256.as_str()) {
                from.to_path_buf()
            } else {
                let to = work.join(&name);
                take_kept(&o.sha256, &to).with_context(|| format!("{} isn't there now, and isn't in your keep", o.from))?;
                crate::say!("{} {}, from your keep", o.name, o.version);
                to
            };
            // (What it needs from the catalog is in your file already: added when it was first installed.)
            let installed = crate::foreign::install(root, &places, &file, &crate::foreign::Options { libraries: false });
            let _ = fs::remove_dir_all(&work);
            let mut rec = installed?;
            anyhow::ensure!(rec.sha256 == o.sha256, "it installed something else");
            // It's the file it was, as nami.lock has it.
            if rec.from != o.from {
                rec.from = o.from.clone();
                crate::foreign::write_record(&places, &rec)?;
                note_opened(&rec.id, Some(&rec));
            }
            Ok(())
        })();
        if let Err(e) = done {
            left.push((format!("{} {}", o.name, o.version), format!("{e:#}")));
        }
    }
    left
}

/// The kept copy of `sha256`, at `dest`, when this run's keep has it.
pub fn take_kept(sha256: &str, dest: &Path) -> Option<()> {
    with_current(|k| {
        if !k.has(sha256) {
            return None;
        }
        match k.get(sha256, dest) {
            Ok(()) => Some(()),
            Err(e) => {
                crate::say!("warning: {e:#}");
                None
            }
        }
    })
    .flatten()
}

// ---------- what a lock needs, and where it can come from ----------

/// One thing nami.lock has from outside nixpkgs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    File(Download),
    Flatpak { origin: String, reference: String, commit: String },
}

impl Need {
    pub fn shown(&self) -> String {
        match self {
            Need::File(d) => format!("{} (sha256 {})", d.url, &d.sha256[..d.sha256.len().min(12)]),
            Need::Flatpak { reference, commit, .. } => format!("{reference} at {}", &commit[..commit.len().min(12)]),
        }
    }

    pub fn in_keep(&self, keep: &Keep) -> bool {
        match self {
            Need::File(d) => keep.has(&d.sha256),
            Need::Flatpak { reference, commit, .. } => keep.find(&flatpak_of(reference, commit)).is_some(),
        }
    }
}

/// What the lock has from outside nixpkgs, by the name listed: each package's files, each
/// Flathub app's runtime and app. `only`: those names alone.
pub fn needs(lock: &crate::lock::Lock, only: Option<&[String]>) -> Vec<(String, Need)> {
    let wanted = |n: &str| only.is_none_or(|o| o.iter().any(|p| p == n));
    let mut out = Vec::new();
    for (name, files) in lock.downloads.iter().filter(|(n, _)| wanted(n)) {
        out.extend(files.iter().map(|d| (name.clone(), Need::File(d.clone()))));
    }
    for (id, pin) in &lock.flathub {
        let listed = format!("{}{id}", crate::flathub::PREFIX);
        if !wanted(&listed) {
            continue;
        }
        for r in pin.refs() {
            out.push((listed.clone(), Need::Flatpak { origin: pin.origin.clone(), reference: r.reference, commit: r.commit }));
        }
    }
    out
}

/// Whether `url` still answers with a file.
fn answers(url: &str) -> bool {
    if url.starts_with("file://") || url.starts_with('/') {
        return Path::new(url.trim_start_matches("file://")).is_file();
    }
    // A git commit (`git+<repo>#commit=`): fetched again with git, so the repo answering will do.
    if let Some((repo, _)) = crate::aur::vcs::parse_pinned(url) {
        return repo.starts_with("http") && answers(&format!("{}/info/refs?service=git-upload-pack", repo.trim_end_matches('/')));
    }
    // A bottle on ghcr.io answers only with a token.
    if url.starts_with("https://ghcr.io/v2/") {
        return crate::formulae::answers(url);
    }
    match http().head(url).timeout(std::time::Duration::from_secs(20)).call() {
        Ok(r) => (200..300).contains(&r.status()),
        // Some servers refuse HEAD: ask for the file, and read none of it.
        Err(crate::net::Error::Status(405 | 403, _)) => http().get(url).call().is_ok(),
        Err(_) => false,
    }
}

/// Before `nami apply --locked` changes anything: what it needs that can be had nowhere (not
/// on this computer, not in the keep, not at its address), each with why. `here` says whether
/// this computer has it already; `origin` whether Flatpak's remote has a commit.
pub fn missing(needs: &[(String, Need)], here: &dyn Fn(&str, &Need) -> bool, flatpak_has: &dyn Fn(&str, &str, &str) -> bool) -> Vec<String> {
    let keep = CURRENT.lock().unwrap().clone();
    let mut out = Vec::new();
    for (name, need) in needs {
        if here(name, need) || keep.as_ref().is_some_and(|k| need.in_keep(k)) {
            continue;
        }
        let at_origin = match need {
            Need::File(d) => answers(&d.url),
            Need::Flatpak { origin, reference, commit } => flatpak_has(origin, reference, commit),
        };
        if !at_origin {
            let kept = match &keep {
                Some(k) => format!("not in your keep ({})", k.shown()),
                None => "no keep: in the file".to_string(),
            };
            let source = match need {
                Need::File(_) => "its address doesn't answer".to_string(),
                Need::Flatpak { origin, .. } => format!("{origin} doesn't have that commit, or can't be reached"),
            };
            out.push(format!("{name}: {}: {kept}, and {source}", need.shown()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-keep-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn it_names_a_folder_or_an_address() {
        let base = Path::new("/home/ada/.config/nami");
        assert_eq!(place_of("/mnt/backup/nami", base).unwrap(), Place::Dir("/mnt/backup/nami".into()));
        assert_eq!(place_of("keep", base).unwrap(), Place::Dir("/home/ada/.config/nami/keep".into()));
        assert_eq!(place_of("file:///srv/k", base).unwrap(), Place::Dir("/srv/k".into()));
        assert_eq!(place_of("https://files.example.org/k/", base).unwrap(), Place::Url("https://files.example.org/k".into()));
        assert!(place_of("s3://bucket/k", base).is_err());
        assert!(place_of(" ", base).is_err());
    }

    #[test]
    fn files_are_kept_by_their_hash_with_an_index() {
        let d = scratch("put");
        let keep_dir = d.join("keep");
        let file = d.join("rg.tar.gz");
        fs::write(&file, b"ripgrep").unwrap();
        let sha = sha256_file(&file).unwrap();
        // Not there: never made by an apply.
        let mut k = Keep::at(Place::Dir(keep_dir.clone()));
        assert!(!k.writable());
        assert!(k.put(&file, None, Item { kind: "source".into(), name: "rg.tar.gz".into(), of: "https://x/rg.tar.gz".into(), size: 0 }).is_err());
        fs::create_dir_all(&keep_dir).unwrap();
        assert!(k.writable());
        let got = k.put(&file, None, Item { kind: "source".into(), name: "rg.tar.gz".into(), of: "https://x/rg.tar.gz".into(), size: 0 }).unwrap();
        assert_eq!(got, sha);
        assert_eq!(fs::read(keep_dir.join(FILES).join(&sha)).unwrap(), b"ripgrep");
        assert!(keep_dir.join(MARK).is_file());
        // Read again from the folder: the index says what it is.
        let k = Keep::at(Place::Dir(keep_dir.clone()));
        assert!(k.has(&sha));
        assert_eq!(k.index.items[&sha], Item { kind: "source".into(), name: "rg.tar.gz".into(), of: "https://x/rg.tar.gz".into(), size: 7 });
        assert_eq!(k.find("https://x/rg.tar.gz"), Some(sha.clone()));
        k.get(&sha, &d.join("back")).unwrap();
        assert_eq!(fs::read(d.join("back")).unwrap(), b"ripgrep");
        // A damaged copy isn't used.
        fs::write(keep_dir.join(FILES).join(&sha), b"ripgreP").unwrap();
        let e = k.get(&sha, &d.join("back2")).unwrap_err().to_string();
        assert!(e.contains("isn't what was kept"), "{e}");
        assert!(!d.join("back2").exists());
        // A wrong hash given is refused, and the file isn't kept under it.
        let mut k = Keep::at(Place::Dir(keep_dir.clone()));
        let wrong = "0".repeat(64);
        assert!(k.put(&file, Some(&wrong), Item { kind: "source".into(), name: "x".into(), of: "x".into(), size: 0 }).is_err());
        assert!(!keep_dir.join(FILES).join(&wrong).exists() && !k.has(&wrong));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_with_other_files_isnt_taken() {
        let d = scratch("other");
        fs::write(d.join("photo.jpg"), b"x").unwrap();
        assert!(Keep::at(Place::Dir(d.clone())).make().is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn needs_and_what_is_missing() {
        let mut lock = crate::lock::Lock::default();
        let file = Download { url: "file:///nowhere/rg.tar.gz".into(), sha256: "a".repeat(64) };
        lock.downloads.insert("github:ada/rg".into(), vec![file.clone()]);
        lock.flathub.insert(
            "org.test.App".into(),
            crate::lock::FlathubPin {
                origin: "flathub".into(),
                reference: "app/org.test.App/x86_64/stable".into(),
                commit: "c".repeat(64),
                runtime: Some(crate::lock::RefPin { reference: "runtime/org.test.Platform/x86_64/1".into(), commit: "d".repeat(64) }),
                extensions: Vec::new(),
            },
        );
        let all = needs(&lock, None);
        assert_eq!(all.len(), 3);
        // Its extensions are needed too, but NVIDIA's, which follows the driver.
        let mut with = lock.clone();
        with.flathub.get_mut("org.test.App").unwrap().extensions = vec![
            crate::lock::RefPin { reference: "runtime/org.test.Platform.GL.default/x86_64/1".into(), commit: "1".repeat(64) },
            crate::lock::RefPin { reference: "runtime/org.test.Platform.GL32.nvidia-550-54-14/x86_64/1".into(), commit: "2".repeat(64) },
        ];
        let shown: Vec<String> = needs(&with, None).iter().map(|(_, n)| n.shown()).collect();
        assert!(shown.iter().any(|s| s.starts_with("runtime/org.test.Platform.GL.default/x86_64/1 at 111111111111")) && !shown.iter().any(|s| s.contains("nvidia")), "{shown:?}");
        assert_eq!(all[1].1, Need::Flatpak { origin: "flathub".into(), reference: "runtime/org.test.Platform/x86_64/1".into(), commit: "d".repeat(64) }, "the runtime first");
        assert_eq!(needs(&lock, Some(&["flathub:org.test.App".to_string()])).len(), 2);
        assert!(needs(&lock, Some(&[])).is_empty());
        // Nothing here, no keep, nowhere to be had: each is said.
        set_current(None);
        let m = missing(&all, &|_, _| false, &|_, _, _| false);
        assert_eq!(m.len(), 3, "{m:?}");
        assert!(m[0].starts_with("github:ada/rg: file:///nowhere/rg.tar.gz (sha256 aaaaaaaaaaaa): no keep: in the file"), "{m:?}");
        assert!(m[2].contains("app/org.test.App/x86_64/stable at cccccccccccc") && m[2].contains("flathub doesn't have that commit"), "{m:?}");
        // What's here, or at Flathub, isn't.
        assert!(missing(&all, &|_, n| matches!(n, Need::File(_)), &|_, _, _| true).is_empty());
        // In the keep, it isn't either.
        let d = scratch("missing");
        fs::write(d.join("rt"), b"runtime").unwrap();
        let mut k = Keep::at(Place::Dir(d.join("k")));
        k.make().unwrap();
        k.put(&d.join("rt"), None, Item { kind: "flatpak".into(), name: "org.test.Platform".into(), of: flatpak_of("runtime/org.test.Platform/x86_64/1", &"d".repeat(64)), size: 0 }).unwrap();
        set_current(Some(k));
        let m = missing(&all, &|_, _| false, &|_, _, _| false);
        set_current(None);
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m.iter().all(|l| !l.contains("org.test.Platform")) && m[0].contains("not in your keep"), "{m:?}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_downloads_you_installed_are_in_your_lock() {
        let rec = |id: &str, format: &str, sha: &str| crate::foreign::Record { id: id.into(), name: id.into(), version: "1.0".into(), format: format.into(), sha256: sha.into(), from: format!("/home/ada/Downloads/{id}.{format}"), ..Default::default() };
        let deb = rec("obsidian", "deb", &"a".repeat(64));
        assert_eq!(
            opened_of(&deb),
            Some(crate::lock::Opened { name: "obsidian".into(), version: "1.0".into(), format: "deb".into(), sha256: "a".repeat(64), from: "/home/ada/Downloads/obsidian.deb".into() })
        );
        // A bundle is listed in your file; a record without a file's hash can't be had again.
        assert_eq!(opened_of(&rec("demo", "bundle", &"b".repeat(64))), None);
        assert_eq!(opened_of(&rec("odd", "appimage", "")), None);
        // What the lock had stays (it may not be installed here yet); what's here is added.
        let mut old = BTreeMap::new();
        old.insert("zed".to_string(), opened_of(&rec("zed", "appimage", &"c".repeat(64))).unwrap());
        let now = opened_now(&old, &[deb.clone(), rec("demo", "bundle", &"b".repeat(64))]);
        assert_eq!(now.keys().collect::<Vec<_>>(), ["obsidian", "zed"]);
        // An entry the lock has keeps what it says (the file it was).
        let moved = crate::foreign::Record { from: "/tmp/elsewhere.deb".into(), ..deb };
        assert_eq!(opened_now(&now, &[moved])["obsidian"].from, "/home/ada/Downloads/obsidian.deb");
        // As apply --locked's check sees them: by name, the file they were, and its hash.
        let lock = crate::lock::Lock { opened: now, ..Default::default() };
        let needs = opened_needs(&lock);
        assert_eq!(needs[0], ("obsidian 1.0".to_string(), Download { url: "file:///home/ada/Downloads/obsidian.deb".into(), sha256: "a".repeat(64) }));
    }

    #[test]
    fn what_was_fetched_is_noted_once() {
        // (Other tests fetch meanwhile: only this one's address counts.)
        let url = format!("https://x/noted-{}", std::process::id());
        note_fetched(&url, &"a".repeat(64));
        note_fetched(&url, &"a".repeat(64));
        assert_eq!(take_fetched().iter().filter(|d| d.url == url).count(), 1);
        assert!(!take_fetched().iter().any(|d| d.url == url));
    }
}
