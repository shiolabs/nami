//! `aur:<name>`: a package from the Arch User Repository, built here from its PKGBUILD.
//!
//! - Pinned: the package's AUR git repo at one commit (its snapshot from aur.archlinux.org).
//!   nami.lock keeps the commit as the package's `rev`, and the snapshot's address and sha256
//!   in `downloads` with every source and Arch package, so `keep:` keeps them all.
//! - Sources are fetched by nami, held to the PKGBUILD's sha256sums, b2sums or sha512sums (a
//!   source without one is held to the sha256 nami.lock recorded at its first fetch). Sources
//!   that follow a branch (git+, svn+...) are refused.
//! - Dependencies: nixpkgs' package first (deps.rs: arch_names.yaml, the same name, a library
//!   by its file), so the app shares the computer's libraries; where nixpkgs has none, Arch's
//!   own package (arch.rs), or another AUR package, built the same way first.
//! - Built in two sandboxed jobs with no network (make.rs); every library each program needs
//!   must resolve before anything is installed.
//! - Unreviewed code: `nami install` shows what it runs and asks, No by default.
//! - x86_64 Linux only.

pub mod arch;
mod blake2b;
pub mod deps;
pub mod make;
pub mod onarch;
pub mod prefetch;
pub mod srcinfo;
pub mod tested;
pub mod vcs;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;

use crate::build::Builder;
use crate::index::Index;
use crate::lock::Download;
use crate::profile::Entry;
use crate::store::{base_name, remove_tree, Store};

use srcinfo::{Package, SourceKind, SrcInfo};

pub const PREFIX: &str = "aur:";
/// A search result's source, as `nami search` tags it.
pub const SOURCE: &str = "aur";
pub const SITE: &str = "https://aur.archlinux.org";

/// The AUR's address: NAMI_AUR_SITE for tests (a stand-in served on this computer).
fn site() -> String {
    std::env::var("NAMI_AUR_SITE").ok().filter(|s| s.starts_with("http")).map(|s| s.trim_end_matches('/').to_string()).unwrap_or_else(|| SITE.to_string())
}

pub fn is_aur(entry: &str) -> bool {
    entry.starts_with(PREFIX)
}

/// `aur:yay` -> `yay`, when it's a package name.
pub fn name_of(entry: &str) -> Option<&str> {
    entry.strip_prefix(PREFIX).map(|n| split_approved(n).0).filter(|n| srcinfo::valid_name(n))
}

/// AUR packages are built for x86_64 Linux: said plainly anywhere else.
pub fn here() -> Result<()> {
    ensure!(
        cfg!(target_os = "linux") && std::env::consts::ARCH == "x86_64",
        "AUR packages are Arch Linux's, built for x86_64 Linux; this computer is {}, so nami can't install them here",
        crate::lock::this_system()
    );
    Ok(())
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn store_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || "+-._?=".contains(c) { c } else { '_' }).collect::<String>().trim_start_matches('.').to_string()
}

// ---------- said yes to, at a commit ----------

const APPROVED: &str = "#approved=";

/// `entry` as said yes to at `commit`: carried from the question to the install.
pub fn approved(entry: &str, commit: &str) -> String {
    format!("{entry}{APPROVED}{commit}")
}

/// The entry, and the commit said yes to if it carries one.
pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, c)) if is_commit(c) => (a, Some(c)),
        _ => (p, None),
    }
}

fn is_commit(c: &str) -> bool {
    c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The commit said yes to, in nami.lock before the apply: that one's built, no other.
pub fn pin_approved(lock: &Path, entry: &str, commit: &str) -> Result<()> {
    ensure!(is_commit(commit), "{commit:?} isn't a commit");
    let mut l = crate::lock::load(lock)?;
    if l.packages.get(entry).and_then(|p| p.rev.as_deref()).is_some_and(|r| r.eq_ignore_ascii_case(commit)) {
        return Ok(());
    }
    l.packages.insert(entry.to_string(), crate::lock::Locked { name: String::new(), paths: Vec::new(), rev: Some(commit.to_lowercase()), inputs: Vec::new() });
    crate::lock::save(lock, &l)
}

// ---------- the AUR's RPC ----------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Info {
    pub name: String,
    pub package_base: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "URL", default)]
    pub url: Option<String>,
    #[serde(default)]
    pub maintainer: Option<String>,
    #[serde(default)]
    pub num_votes: u64,
    #[serde(default)]
    pub popularity: f64,
    #[serde(default)]
    pub out_of_date: Option<i64>,
    #[serde(default)]
    pub license: Vec<String>,
    #[serde(default)]
    pub provides: Vec<String>,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    results: Vec<Info>,
    #[serde(default)]
    error: Option<String>,
}

fn rpc(store: &Store, query: &str) -> Result<Vec<Info>> {
    let site = site();
    let url = format!("{site}/rpc/v5/{query}");
    // Two more tries for a network that blinks; an answer like 404 is the answer.
    let mut tries = 0;
    let answer = loop {
        match store.http().get(&url).timeout(std::time::Duration::from_secs(20)).call() {
            Err(crate::net::Error::Transport(_)) if tries < 2 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
            }
            r => break r.map_err(|e| anyhow!("asking the AUR ({site}): {e}"))?,
        }
    };
    let text = answer.into_string()?;
    let a: Answer = serde_json::from_str(&text).context("reading the AUR's answer")?;
    if let Some(e) = a.error {
        bail!("the AUR says: {e}");
    }
    Ok(a.results)
}

fn query_value(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The AUR's packages called `names`.
pub fn info(store: &Store, names: &[&str]) -> Result<Vec<Info>> {
    let args: Vec<String> = names.iter().map(|n| format!("arg[]={}", query_value(n))).collect();
    let mut found = rpc(store, &format!("info?{}", args.join("&")))?;
    found.retain(|i| names.contains(&i.name.as_str()));
    Ok(found)
}

/// Packages whose name or description has `q`, most popular first.
pub fn search(store: &Store, q: &str) -> Result<Vec<Info>> {
    let mut found = rpc(store, &format!("search/{}?by=name-desc", query_value(q.trim())))?;
    rank(&mut found, q);
    Ok(found)
}

/// The package of that very name first, then the most used.
fn rank(found: &mut [Info], q: &str) {
    let q = q.trim().to_lowercase();
    found.sort_by(|a, b| (b.name == q).cmp(&(a.name == q)).then(b.popularity.total_cmp(&a.popularity)).then(b.num_votes.cmp(&a.num_votes)));
}

/// Which of the AUR's packages a search lists, at most `limit`. Asked for (`--source aur`),
/// all of them; else not those of a name the other sources already list (nixpkgs' tmatrix
/// before aur:tmatrix).
fn listed<'a>(found: &'a [Info], have: &'a BTreeSet<String>, limit: usize, asked: bool) -> impl Iterator<Item = &'a Info> {
    found.iter().filter(move |i| asked || !have.contains(&i.name)).take(limit)
}

/// The AUR's package `name`, else the most voted one that provides it.
fn provider(store: &Store, name: &str) -> Result<Option<Info>> {
    if let Some(i) = info(store, &[name])?.into_iter().next() {
        return Ok(Some(i));
    }
    let mut by = rpc(store, &format!("search/{}?by=provides", query_value(name)))?;
    by.retain(|i| i.provides.iter().any(|p| srcinfo::dep_name(p) == name) || i.name == name);
    by.sort_by_key(|i| std::cmp::Reverse(i.num_votes));
    Ok(by.into_iter().next())
}

/// The newest commit of `base`'s AUR repo (its master), from git's own answer over HTTPS.
pub fn head(store: &Store, base: &str) -> Result<String> {
    let url = format!("{}/{base}.git/info/refs?service=git-upload-pack", site());
    let mut data = Vec::new();
    // Two more tries for a network that blinks, as for the RPC.
    let mut tries = 0;
    let answer = loop {
        match store.http().get(&url).call() {
            Err(crate::net::Error::Transport(_)) if tries < 2 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
            }
            r => break r.map_err(|e| anyhow!("asking the AUR for {base}'s newest commit: {e}"))?,
        }
    };
    answer.into_reader().take(1 << 20).read_to_end(&mut data)?;
    head_of(&data).with_context(|| format!("the AUR has no commits of {base}"))
}

/// The commit of `HEAD` (else refs/heads/master) in git's ref advertisement.
fn head_of(data: &[u8]) -> Option<String> {
    let mut at = 0;
    let (mut head, mut master) = (None, None);
    while at + 4 <= data.len() {
        let len = usize::from_str_radix(std::str::from_utf8(&data[at..at + 4]).ok()?, 16).ok()?;
        if len == 0 {
            at += 4;
            continue;
        }
        let line = String::from_utf8_lossy(data.get(at + 4..at + len)?).into_owned();
        at += len;
        let line = line.split('\0').next().unwrap_or_default().trim_end();
        let Some((sha, name)) = line.split_once(' ') else { continue };
        if !is_commit(sha) {
            continue;
        }
        match name {
            "HEAD" => head = Some(sha.to_string()),
            "refs/heads/master" => master = Some(sha.to_string()),
            _ => {}
        }
    }
    head.or(master)
}

// ---------- the package's repo, at a commit ----------

pub struct Repo {
    pub commit: String,
    /// The repo's files in the store.
    pub path: String,
    pub dir: PathBuf,
    pub info: SrcInfo,
    pub pkgbuild: String,
}

/// cgit's tarball of a commit; `h=` names the repo, so the address says whose it is.
pub fn snapshot_url(base: &str, commit: &str) -> String {
    format!("{}/cgit/aur.git/snapshot/aur-{commit}.tar.gz?h={base}", site())
}

fn parse_snapshot_url(u: &str) -> Option<(&str, &str)> {
    let rest = u.strip_prefix(&format!("{}/cgit/aur.git/snapshot/aur-", site()))?;
    let (commit, base) = rest.split_once(".tar.gz?h=")?;
    (is_commit(commit) && srcinfo::valid_name(base)).then_some((base, commit))
}

/// `base`'s repo at `commit`, its files in the store, its .SRCINFO read.
pub fn fetch_repo(store: &Store, base: &str, commit: &str, want: Option<&str>) -> Result<Repo> {
    ensure!(srcinfo::valid_name(base) && is_commit(commit), "{base} at {commit}: not an AUR repo and commit");
    let url = snapshot_url(base, commit);
    let want_bytes = want.map(|h| -> Result<[u8; 32]> {
        ensure!(crate::keep::is_sha256(h), "{h:?} isn't a sha256");
        let mut o = [0u8; 32];
        for (i, b) in o.iter_mut().enumerate() {
            *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
        }
        Ok(o)
    }).transpose()?;
    let file = format!("aur-{base}-{}.tar.gz", &commit[..12]);
    let tarball = match crate::build::fetch_url(store, &url, &file, want_bytes.as_ref())? {
        crate::build::Fetched::Ok { path, .. } => path,
        crate::build::Fetched::Mismatch { got } => bail!("the AUR's tarball of {base} at {} isn't the one nami.lock has (sha256 {}, not {}): nothing was changed", &commit[..12], hex(&got), want.unwrap_or_default()),
    };
    let name = store_name(&format!("aur-{base}-{}", &commit[..12]));
    let marker = store.cache_dir().join("sources").join(format!("{}-{name}", base_name(&tarball)));
    let path = match fs::read_to_string(&marker).ok().filter(|p| store.is_valid(base_name(p))) {
        Some(p) => p,
        None => {
            let tmp = store.cache_dir().join(format!(".aur-{}-{}", std::process::id(), &commit[..12]));
            if tmp.symlink_metadata().is_ok() {
                remove_tree(&tmp)?;
            }
            let result = unpack_snapshot(&fs::read(store.phys(&tarball))?, &tmp).and_then(|_| store.add_path(&tmp, &name));
            let _ = remove_tree(&tmp);
            let p = result.with_context(|| format!("unpacking {base}'s AUR repo"))?;
            fs::create_dir_all(marker.parent().unwrap())?;
            fs::write(&marker, &p)?;
            p
        }
    };
    let dir = store.phys(&path);
    let text = fs::read_to_string(dir.join(".SRCINFO")).with_context(|| format!("{base} at {} has no .SRCINFO", &commit[..12]))?;
    let info = srcinfo::parse(&text).with_context(|| format!("{base}'s .SRCINFO"))?;
    ensure!(info.pkgbase == base, "{base}'s .SRCINFO says its pkgbase is {}", info.pkgbase);
    let pkgbuild = fs::read_to_string(dir.join("PKGBUILD")).with_context(|| format!("{base} at {} has no PKGBUILD", &commit[..12]))?;
    Ok(Repo { commit: commit.to_string(), path, dir, info, pkgbuild })
}

/// A snapshot's files in `dest`, without its top folder. Links and anything but plain files
/// and folders are left out: an AUR repo is a PKGBUILD and the files beside it.
fn unpack_snapshot(tar_gz: &[u8], dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    let mut total = 0u64;
    crate::deb::each_entry(flate2::read::GzDecoder::new(tar_gz), |e, r| {
        let Some((_, rel)) = e.path.split_once('/') else { return Ok(()) };
        if rel.is_empty() || rel.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            return Ok(());
        }
        let at = dest.join(rel);
        match e.kind {
            crate::deb::Kind::Dir => fs::create_dir_all(&at)?,
            crate::deb::Kind::File { executable } => {
                fs::create_dir_all(at.parent().unwrap())?;
                let mut f = fs::File::create(&at)?;
                total += std::io::copy(&mut r.take(256 << 20), &mut f)?;
                ensure!(total < 256 << 20, "it's bigger than an AUR repo can be");
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&at, fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }))?;
            }
            _ => {}
        }
        Ok(())
    })
}

// ---------- building ----------

/// An AUR package, built: its store path, the commit and its version.
#[derive(Debug, Clone)]
pub struct Made {
    pub path: String,
    pub commit: String,
    pub name: String,
    /// What it was built against (nixpkgs' libraries, with their headers): what a build
    /// against it needs too, as on Arch they're installed with it (gtk2's atk and pango, which
    /// gtk+-2.0.pc names).
    pub with: Vec<String>,
}

/// What a dependency became.
#[derive(Debug, Clone, Default)]
struct Dep {
    /// For the build: headers, pkg-config, programs (a dev output, or the package).
    build: String,
    /// What programs link at run time (a lib or out output).
    run: String,
    /// Said in errors: `nixpkgs gtk3`, `Arch libxss 1.2.5-1`, `AUR foo 1-1`.
    shown: String,
    /// What a build against it needs too: an Arch package's own dependencies, for the build
    /// (on Arch they're installed with it, headers and all; Qt5Core's for qt5-x11extras').
    with: Vec<String>,
}

pub struct Aur<'a> {
    builder: &'a Builder<'a>,
    store: &'a Store,
    index: &'a Index,
    /// nami.lock's files for this package: AUR snapshots and Arch packages are taken from these.
    pins: Vec<Download>,
    mapper: crate::recipe::names::Mapper<'a>,
    keyring: Option<Rc<Vec<crate::openpgp::Key>>>,
    stack: Vec<String>,
    aur_made: BTreeMap<String, Made>,
    arch_made: BTreeMap<String, (Dep, Vec<String>)>,
    /// Pinned snapshots read so far: base -> repo.
    repos: BTreeMap<String, Rc<Repo>>,
}

impl<'a> Aur<'a> {
    pub fn new(builder: &'a Builder<'a>, index: &'a Index, pins: Vec<Download>) -> Self {
        let store = builder.store();
        Aur {
            builder,
            store,
            index,
            pins,
            mapper: crate::recipe::names::Mapper::new(store, index),
            keyring: None,
            stack: Vec::new(),
            aur_made: BTreeMap::new(),
            arch_made: BTreeMap::new(),
            repos: BTreeMap::new(),
        }
    }

    fn pin_of(&self, url: &str) -> Option<String> {
        self.pins.iter().find(|d| d.url == url).map(|d| d.sha256.clone())
    }

    /// The pinned snapshot that makes `pkgname` (and is at `commit`, when given).
    fn pinned_repo(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Option<Rc<Repo>>> {
        let snapshots: Vec<(String, String, String)> = self.pins.iter().filter_map(|d| parse_snapshot_url(&d.url).map(|(b, c)| (b.to_string(), c.to_string(), d.sha256.clone()))).collect();
        for (base, c, sha) in snapshots {
            if commit.is_some_and(|w| !w.eq_ignore_ascii_case(&c)) {
                continue;
            }
            let key = format!("{base}@{c}");
            if !self.repos.contains_key(&key) {
                let r = fetch_repo(self.store, &base, &c, Some(&sha))?;
                self.repos.insert(key.clone(), Rc::new(r));
            }
            let r = self.repos[&key].clone();
            if r.info.names().iter().any(|n| n == pkgname) {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    /// `pkgname` from the AUR at `commit` (or the one nami.lock has, or its newest), and the
    /// AUR packages it needs first.
    pub fn make(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Made> {
        here()?;
        if let Some(m) = self.aur_made.get(pkgname) {
            return Ok(m.clone());
        }
        if self.stack.iter().any(|s| s == pkgname) {
            bail!("the AUR packages {} need each other (a cycle): nami can't build one first", self.stack.iter().chain([&pkgname.to_string()]).cloned().collect::<Vec<_>>().join(" -> "));
        }
        ensure!(self.stack.len() < 12, "{pkgname}: AUR packages needing AUR packages {} deep; nami stops there", self.stack.len());
        self.stack.push(pkgname.to_string());
        let made = self.make_inner(pkgname, commit);
        self.stack.pop();
        let made = made?;
        self.aur_made.insert(pkgname.to_string(), made.clone());
        Ok(made)
    }

    fn repo_for(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Rc<Repo>> {
        if let Some(r) = self.pinned_repo(pkgname, commit)? {
            return Ok(r);
        }
        let info = info(self.store, &[pkgname])?.into_iter().next().with_context(|| format!("the AUR has no package called {pkgname}"))?;
        let base = info.package_base;
        let commit = match commit {
            Some(c) => c.to_lowercase(),
            None => head(self.store, &base)?,
        };
        let want = self.pin_of(&snapshot_url(&base, &commit));
        Ok(Rc::new(fetch_repo(self.store, &base, &commit, want.as_deref())?))
    }

    fn make_inner(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Made> {
        let repo = self.repo_for(pkgname, commit)?;
        let pkg = repo.info.package(pkgname)?;
        let what = format!("aur:{pkgname}");
        ensure!(
            pkg.arch.iter().any(|a| a == srcinfo::CARCH || a == "any"),
            "{what} is built for {}, not x86_64",
            pkg.arch.join(", ")
        );
        // Arch's multilib: 32-bit libraries for 32-bit programs (Steam's, Wine's), built with a
        // 32-bit toolchain nami's builds don't have.
        ensure!(
            !pkgname.starts_with("lib32-"),
            "{what} is one of Arch's 32-bit (multilib) packages, not x86_64: nami builds 64-bit programs only; nothing was installed"
        );
        ensure!(
            !is_kernel(&pkg),
            "{what} is a Linux kernel: the computer starts its kernel from its own boot setup, which nami's AUR packages don't change (namiOS has its own kernels); nothing was installed"
        );
        crate::say!("{what}: {} at AUR commit {}", pkg.version(), &repo.commit[..12]);
        // Built on Arch Linux before (nami.lock has the archive's date): the same way again.
        if onarch::pinned(&self.pins).is_some() {
            return self.make_on_arch(&repo, &pkg, pkgname, &what, None);
        }
        match self.make_nix(&repo, &pkg, pkgname, &what) {
            Ok(m) => Ok(m),
            // nixpkgs' libraries didn't build it: makepkg on Arch Linux, with Arch's.
            // (Not one too big to fetch: makepkg would fetch it whole too.)
            Err(e) if std::env::var_os("NAMI_AUR_NO_ARCH").is_none() && !format!("{e:#}").contains("doesn't fetch a git repo that big") => {
                let why = onarch::short_reason(&e);
                crate::say!("{what}: nixpkgs' libraries didn't build it: {why}");
                self.make_on_arch(&repo, &pkg, pkgname, &what, Some(&why)).map_err(|arch| {
                    anyhow!("{what} didn't build with nixpkgs' libraries ({why}), nor with makepkg on Arch Linux ({}); nothing was installed", onarch::short_reason(&arch))
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Built in nami's sandbox, with nixpkgs' libraries.
    fn make_nix(&mut self, repo: &Repo, pkg: &Package, pkgname: &str, what: &str) -> Result<Made> {
        let sources = self.sources(repo, pkg, what)?;

        // Dependencies: what the build runs (makedepends) and what the package needs.
        let mut tools = Vec::new();
        let mut libs = Vec::new();
        let mut unmatched = Vec::new();
        // Arch's 32-bit (multilib) libraries are for a 32-bit half of the build (its lib32-
        // package), which nami's builds don't make: left out.
        let multilib: Vec<&String> = pkg.makedepends.iter().chain(&pkg.build_depends).filter(|d| srcinfo::dep_name(d).starts_with("lib32-")).collect();
        if !multilib.is_empty() {
            crate::say!("{what}: leaving out {}: Arch's 32-bit libraries, which nami's 64-bit builds don't use", multilib.iter().map(|d| srcinfo::dep_name(d)).collect::<Vec<_>>().join(", "));
        }
        for d in pkg.makedepends.iter().filter(|d| !multilib.contains(d)) {
            if let Some(dep) = self.dependency(d, what, true, &mut unmatched)? {
                tools.push(dep);
            }
        }
        // What it names to run with (its own depends, not a sibling's): its programs look in
        // these for what they load as they run, not only for what they link (winit's
        // libwayland-client, glutin's libEGL).
        let mut runtime = Vec::new();
        for d in pkg.build_depends.iter().filter(|d| !multilib.contains(d)) {
            if let Some(dep) = self.dependency(d, what, false, &mut unmatched)? {
                if pkg.depends.contains(d) && !dep.run.is_empty() {
                    runtime.push(dep.run.clone());
                }
                libs.push(dep);
            }
        }
        // On Arch, what a dependency needs is installed with it, headers and all (gtk3's libx11,
        // libgusb's libusb): those of nixpkgs' with them too, a level down, where nixpkgs
        // doesn't pass them on itself.
        let index = self.index;
        let has = |a: &str| index.get(crate::build::split_output(index, a).0).is_ok_and(|p| crate::build::split_output(index, a).1.is_none_or(|o| p.outputs.contains_key(o)));
        // (All the way down, as pacman installs them: libxcursor's libx11's libxcb, a few levels.)
        let mut below: Vec<String> = Vec::new();
        if let Some(db) = arch::sync_db(self.store) {
            let mut level: Vec<String> = pkg.makedepends.iter().chain(&pkg.build_depends).filter(|d| !multilib.contains(d)).map(|d| srcinfo::dep_name(d).to_string()).collect();
            let mut seen: BTreeSet<String> = level.iter().cloned().collect();
            for _ in 0..4 {
                let mut next = Vec::new();
                for name in &level {
                    if !matches!(deps::map(name, &has), deps::Mapped::Nix(_)) {
                        continue;
                    }
                    for n in db.packages.get(name.as_str()).map(|f| f.depends.as_slice()).unwrap_or_default() {
                        let n = srcinfo::dep_name(n);
                        // (Libraries alone, by their headers: a name nixpkgs gives a program isn't
                        // what Arch means by it. And a Python module's Python modules: sphinx's
                        // sphinxcontrib-devhelp.)
                        if let deps::Mapped::Nix(attr) = deps::map(n, &has)
                            && (index.get(crate::build::split_output(index, &attr).0).is_ok_and(|p| p.outputs.contains_key("dev")) || (name.starts_with("python-") && n.starts_with("python-")))
                        {
                            if !below.contains(&attr) {
                                below.push(attr);
                            }
                            if seen.insert(n.to_string()) {
                                next.push(n.to_string());
                            }
                        }
                    }
                }
                level = next;
            }
        }
        for attr in &below {
            if !libs.iter().chain(&tools).any(|d| d.shown == format!("nixpkgs {attr}"))
                && let Ok(d) = self.nix(attr, false)
            {
                libs.push(d);
            }
        }
        // What Arch's build root has whatever a PKGBUILD names (base-devel's own libraries, with
        // their headers): PKGBUILDs leave them out (vim's ncurses, a curl-using build's curl).
        for attr in deps::BUILD_ROOT {
            if !libs.iter().chain(&tools).any(|d| d.shown == format!("nixpkgs {attr}")) && self.index.get(attr).is_ok() {
                libs.push(self.nix(attr, false)?);
            }
        }
        // What one Arch package has that nixpkgs splits in two: the other part, for the build.
        // (A library's other half goes with the libraries, a tool's with the tools.)
        for (has, needs) in deps::COMPANIONS {
            let (has, other) = (format!("nixpkgs {has}"), format!("nixpkgs {needs}"));
            if tools.iter().chain(&libs).any(|t| t.shown == other) {
                continue;
            }
            if libs.iter().any(|t| t.shown == has) {
                libs.push(self.nix(needs, false)?);
            } else if tools.iter().any(|t| t.shown == has) {
                tools.push(self.nix(needs, true)?);
            }
        }
        let version = store_name(&pkg.store_version());
        let job_name = store_name(pkgname);
        let pre = self.prefetch(repo, pkg, &sources, what)?;
        // The C libraries its crates build against (openssl-sys: openssl), which Arch's build
        // computers have anyway.
        for attr in &pre.libs {
            if !libs.iter().any(|d| d.shown == format!("nixpkgs {attr}")) {
                crate::say!("{what}: nixpkgs' {attr}, for its crates");
                libs.push(self.nix(attr, false)?);
            }
        }
        if !pre.libs.is_empty() && !tools.iter().any(|d| d.shown == "nixpkgs pkg-config") {
            tools.push(self.nix("pkg-config", true)?);
        }
        // (With what an Arch package's own dependencies are, for a build against it.)
        let mut build_inputs: Vec<String> = Vec::new();
        let mut add = |p: &String| {
            if !p.is_empty() && !build_inputs.contains(p) {
                build_inputs.push(p.clone());
            }
        };
        for d in &libs {
            add(&d.build);
            d.with.iter().for_each(&mut add);
        }
        for d in &tools {
            d.with.iter().for_each(&mut add);
        }
        let tool_inputs: Vec<String> = tools.iter().map(|d| d.build.clone()).filter(|p| !p.is_empty()).collect();
        // (nixpkgs' alone: an Arch library before a nixpkgs tool's own could break the tool.)
        let mut run_libs: Vec<String> = libs.iter().filter(|d| d.shown.starts_with("nixpkgs ") && !d.run.is_empty()).map(|d| d.run.clone()).collect();
        // (And the compiler's libstdc++ and libgcc_s, which every Arch computer has: a prebuilt
        // program a PKGBUILD runs links them whether it names gcc-libs or not.)
        if let Ok(d) = self.nix("libgcc.lib", false)
            && !run_libs.contains(&d.run)
        {
            run_libs.push(d.run);
        }
        let pkgdir = make::makepkg(self.builder, self.index, &job_name, &version, &repo.path, &sources, &build_inputs, &run_libs, &tool_inputs, &pre).with_context(|| format!("{what}'s PKGBUILD didn't build; nothing was installed"))?;
        let pkgdir = pkgdir.install_paths().into_iter().next().context("the build gave no folder")?;

        // Laid out as a nixpkgs package; pacman's own parts left out.
        let tmp = self.store.cache_dir().join(format!(".aur-layout-{}-{job_name}", std::process::id()));
        if tmp.symlink_metadata().is_ok() {
            remove_tree(&tmp)?;
        }
        let laid = crate::deb::unpack_parts(vec![crate::deb::Part::Dir(&self.store.phys(&pkgdir))], &tmp).and_then(|u| {
            for arch_only in ["share/libalpm", "etc/pacman.d"] {
                if tmp.join(arch_only).exists() {
                    crate::say!("{what}: leaving out {arch_only}: pacman's hooks, which run as pacman changes the system; nami doesn't run them");
                    remove_tree(&tmp.join(arch_only))?;
                }
            }
            Ok(u)
        });
        let result = laid.and_then(|u| {
            let libs = self.libraries(&tmp, what, &pkg.depends, &mut libs, &unmatched, true)?;
            let optional = self.optional_libraries(&tmp, &pkg.optdepends, &runtime, what)?;
            let src = self.store.add_path(&tmp, &format!("{job_name}-{version}-files"))?;
            Ok((u, src, libs, optional))
        });
        let _ = remove_tree(&tmp);
        let (unpacked, src, unfound, optional) = result?;
        runtime.extend(optional.iter().map(|d| d.run.clone()));
        libs.extend(optional);
        let deps: Vec<String> = libs.iter().map(|d| d.run.clone()).chain(libs.iter().map(|d| d.build.clone())).filter(|p| !p.is_empty()).collect();
        let built = make::fixup(self.builder, self.index, &job_name, &version, &src, &unpacked.redirects, &deps, &runtime, !pkg.options.iter().any(|o| o == "!strip"), &unfound).with_context(|| format!("making {what}'s programs run here; nothing was installed"))?;
        let out = built.install_paths().into_iter().next().context("the build gave nothing")?;
        // (A plugin's library found nowhere was said already.)
        let missing: Vec<(String, String)> = make::unresolved(self.store, &out)?.into_iter().filter(|(l, _)| !unfound.contains(l)).collect();
        if !missing.is_empty() {
            let said: Vec<String> = missing.iter().map(|(l, f)| format!("{l} (needed by {f})")).collect();
            bail!("{what} can't run here: {} can't be found; nothing was installed", said.join(", "));
        }
        Ok(Made { path: out, commit: repo.commit.clone(), name: format!("{job_name}-{version}"), with: build_inputs })
    }

    /// Its sources in the store, each held to its sums.
    fn sources(&mut self, repo: &Repo, pkg: &Package, what: &str) -> Result<Vec<make::SrcFile>> {
        let mut out = Vec::new();
        let mut subs: Vec<(String, String, usize)> = Vec::new();
        for s in &pkg.sources {
            let extract = !pkg.noextract.contains(&s.name);
            match &s.kind {
                SourceKind::Vcs(vcs) => {
                    let Some((url, follows)) = srcinfo::git_source(&s.location) else {
                        bail!(
                            "{what} builds from {vcs} ({}), which nami can't pin to one version: nami pins git sources to a commit, not {vcs} ones (try the package without -git, or a -bin one)",
                            s.location
                        )
                    };
                    let git = self.git()?;
                    // nami.lock's commit; else what it follows, now, pinned from here on.
                    let (commit, want) = match vcs::pinned_commit(&self.pins, &url) {
                        Some((c, sha)) => (c, Some(sha)),
                        None => (vcs::resolve(self.store, Some(&git), &url, &follows)?, None),
                    };
                    crate::say!("{what}: {url} at commit {}", &commit[..12]);
                    let path = vcs::fetch(self.store, &git, &url, &commit, &s.name, want.as_deref()).with_context(|| format!("{what}'s source {}", s.location))?;
                    // Its submodules, at the commits it pins them to, as `git submodule update`
                    // would fetch them in prepare() (and theirs, a few levels down).
                    subs.extend(vcs::submodules(&git, &self.store.phys(&path), &url, &commit).unwrap_or_default().into_iter().map(|m| (m.url, m.commit, 1)));
                    out.push(make::SrcFile { name: s.name.clone(), path, extract: false, git: Some(commit), url: Some(url.clone()), submodule: false });
                }
                SourceKind::Local => {
                    let file = s.location.trim_start_matches("file://");
                    let file = file.rsplit('/').next().unwrap_or(file);
                    ensure!(repo.dir.join(file).is_file(), "{what}'s PKGBUILD names {file}, which isn't in its AUR repo");
                    out.push(make::SrcFile { name: s.name.clone(), path: format!("/build/startdir/{file}"), extract, git: None, url: None, submodule: false });
                }
                SourceKind::Download => {
                    let want = match &s.sha256 {
                        Some(h) => Some(h.clone()),
                        None => self.pin_of(&s.location),
                    };
                    let want_bytes = want.as_deref().map(|h| -> Result<[u8; 32]> {
                        let mut o = [0u8; 32];
                        for (i, b) in o.iter_mut().enumerate() {
                            *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
                        }
                        Ok(o)
                    }).transpose()?;
                    let path = match crate::build::fetch_url(self.store, &s.location, &s.name, want_bytes.as_ref())? {
                        crate::build::Fetched::Ok { path, .. } => path,
                        crate::build::Fetched::Mismatch { got } if s.sha256.is_some() => bail!("{} isn't the file {what}'s PKGBUILD names: its sha256 is {}, the PKGBUILD says {}; nothing was installed", s.location, hex(&got), want.unwrap_or_default()),
                        crate::build::Fetched::Mismatch { got } => bail!("{} changed since nami.lock recorded it: its sha256 is {}, the lock says {}; nothing was installed", s.location, hex(&got), want.unwrap_or_default()),
                    };
                    if s.sha256.is_none() {
                        let data = fs::read(self.store.phys(&path))?;
                        if let Some(b2) = &s.b2 {
                            let mut h = blake2b::Blake2b::default();
                            h.update(&data);
                            ensure!(hex(&h.finish()) == *b2, "{} isn't the file {what}'s PKGBUILD names (its b2sum differs); nothing was installed", s.location);
                        } else if let Some(sha512) = &s.sha512 {
                            use sha2::Digest;
                            ensure!(hex(&sha2::Sha512::digest(&data)) == *sha512, "{} isn't the file {what}'s PKGBUILD names (its sha512sum differs); nothing was installed", s.location);
                        } else if want.is_none() {
                            crate::say!("{what}: {} has no checksum in the PKGBUILD{}: nami.lock keeps the sha256 it has now", s.location, if s.weak { " but md5 or sha1" } else { "" });
                        }
                    }
                    out.push(make::SrcFile { name: s.name.clone(), path, extract, git: None, url: None, submodule: false });
                }
            }
        }
        // The git sources' submodules, at the commits they pin them to, as `git submodule
        // update` in prepare() would fetch them (and theirs, a few levels down). Not one the
        // PKGBUILD has as a source of its own: that one's what it points the submodule at.
        if !subs.is_empty() {
            let git = self.git()?;
            while let Some((sub_url, sub_commit, depth)) = subs.pop() {
                let same = |f: &make::SrcFile| f.url.as_deref().is_some_and(|u| u.trim_end_matches(".git") == sub_url.trim_end_matches(".git"));
                if !(sub_url.starts_with("https://") || sub_url.starts_with("http://")) || out.iter().any(same) {
                    continue;
                }
                let want = vcs::pinned_commit(&self.pins, &sub_url).filter(|(c, _)| *c == sub_commit).map(|(_, sha)| sha);
                let name = sub_url.trim_end_matches('/').trim_end_matches(".git").rsplit('/').next().unwrap_or("submodule").to_string();
                crate::say!("{what}: submodule {sub_url} at commit {}", &sub_commit[..12]);
                // (One that can't be had may be one its build doesn't use: said, and left.)
                let path = match vcs::fetch(self.store, &git, &sub_url, &sub_commit, &name, want.as_deref()) {
                    Ok(p) => p,
                    Err(e) => {
                        crate::say!("{what}: submodule {sub_url} left out: {}", onarch::short_reason(&e));
                        continue;
                    }
                };
                if depth < 3 {
                    subs.extend(vcs::submodules(&git, &self.store.phys(&path), &sub_url, &sub_commit).unwrap_or_default().into_iter().map(|m| (m.url, m.commit, depth + 1)));
                }
                out.push(make::SrcFile { name, path, extract: false, git: Some(sub_commit), url: Some(sub_url), submodule: true });
            }
        }
        Ok(out)
    }

    /// What its build would download (Rust crates, Go modules, npm packages), fetched now as
    /// the lock files in its sources pin them: for a build with no network.
    fn prefetch(&self, repo: &Repo, pkg: &Package, sources: &[make::SrcFile], what: &str) -> Result<prefetch::Prefetched> {
        let tools = prefetch::tools(&pkg.makedepends);
        if tools.is_empty() {
            return Ok(Default::default());
        }
        let mut locks = prefetch::Locks::default();
        for s in sources {
            if let Some(commit) = &s.git {
                let found = vcs::files_at(&self.git()?, &self.store.phys(&s.path), commit, &|p| prefetch::wanted(p, &tools))?;
                for (p, data) in found {
                    locks.add(&p, &data);
                }
            } else if let Some(local) = s.path.strip_prefix("/build/startdir/") {
                // A lock file beside the PKGBUILD, which its prepare() puts in place.
                if prefetch::wanted(local, &tools) {
                    locks.add(local, &fs::read(repo.dir.join(local)).unwrap_or_default());
                }
            } else if s.extract {
                // (An archive it can't look into isn't one with a lock file.)
                let _ = prefetch::from_archive(&self.store.phys(&s.path), &tools, &mut locks);
            }
        }
        if locks.is_empty() {
            return Ok(Default::default());
        }
        prefetch::fetch(self.store, &locks, &self.pins, what)
    }

    /// nixpkgs' git, for fetching git sources: its program.
    fn git(&self) -> Result<PathBuf> {
        let path = self.index.get("git")?.outputs.get("out").cloned().flatten().context("git has no out output")?;
        self.store.realise(std::slice::from_ref(&path))?;
        Ok(self.store.phys(&path).join("bin/git"))
    }

    fn nix(&self, attr: &str, tool: bool) -> Result<Dep> {
        let dir = Path::new("/");
        let (base, output) = crate::build::split_output(self.index, attr);
        let pkg = self.index.get(base)?;
        let build = match (output, tool) {
            (Some(_), _) => self.builder.resolve_inputs(&[attr.to_string()], dir)?.remove(0),
            (None, true) => {
                let o = ["bin", "out"].into_iter().find(|o| pkg.outputs.contains_key(*o)).unwrap_or("out");
                pkg.outputs.get(o).cloned().flatten().with_context(|| format!("{attr} has no {o} output"))?
            }
            (None, false) => self.builder.resolve_inputs(&[attr.to_string()], dir)?.remove(0),
        };
        let run = self.builder.resolve_runtime(&[attr.to_string()], dir)?.remove(0);
        // A library a PKGBUILD's makedepends name (gtk3, libxt): its headers too, as Arch's one
        // package has them.
        let mut with = Vec::new();
        if tool && output.is_none() && pkg.outputs.contains_key("dev") {
            let dev = self.builder.resolve_inputs(&[attr.to_string()], dir)?.remove(0);
            if dev != build {
                with.push(dev);
            }
        }
        Ok(Dep { build, run, shown: format!("nixpkgs {attr}"), with })
    }

    /// Of its optional dependencies (`optdepends`, `name: what for`), the nixpkgs libraries its
    /// files at `dir` name and `have` (store paths) hasn't: what it loads as it runs when
    /// they're there, as a winit program does libxkbcommon-x11 in an X11 session (dlopen.rs).
    /// Known by a library of theirs in nami's table of libraries: no program, no Arch package,
    /// nothing is fetched to find out.
    fn optional_libraries(&self, dir: &Path, optdepends: &[String], have: &[String], what: &str) -> Result<Vec<Dep>> {
        if optdepends.is_empty() {
            return Ok(Vec::new());
        }
        let index = self.index;
        let has = |a: &str| index.get(crate::build::split_output(index, a).0).is_ok_and(|p| crate::build::split_output(index, a).1.is_none_or(|o| p.outputs.contains_key(o)));
        // nixpkgs' package of each library it names: its store path, and that library.
        let mut named: BTreeMap<String, String> = BTreeMap::new();
        for soname in crate::dlopen::spelled_out(dir)? {
            if let Some(Some(attr)) = crate::recipe::soname_package(&soname)
                && has(&attr)
                && let Ok(d) = self.nix(&attr, false)
            {
                named.entry(d.run).or_insert(soname);
            }
        }
        let mut deps: Vec<(String, Dep)> = Vec::new();
        for o in optdepends {
            let name = srcinfo::dep_name(o.split(':').next().unwrap_or(o));
            if let deps::Mapped::Nix(attr) = deps::map(name, &has)
                && let Ok(d) = self.nix(&attr, false)
            {
                deps.push((name.to_string(), d));
            }
        }
        let offered: Vec<(String, String)> = deps.iter().map(|(n, d)| (n.clone(), d.run.clone())).collect();
        let mut out = Vec::new();
        for (name, run, soname) in crate::dlopen::optional(&offered, &named, have) {
            crate::say!("{what}: {name}, which it may use, for {soname}: it loads it as it runs");
            out.extend(deps.iter().find(|(_, d)| d.run == run).map(|(_, d)| d.clone()));
        }
        Ok(out)
    }

    /// One of its dependencies, by Arch's name: None when every build has it.
    fn dependency(&mut self, dep: &str, what: &str, tool: bool, unmatched: &mut Vec<String>) -> Result<Option<Dep>> {
        let index = self.index;
        let has = |a: &str| index.get(crate::build::split_output(index, a).0).is_ok_and(|p| crate::build::split_output(index, a).1.is_none_or(|o| p.outputs.contains_key(o)));
        match deps::map(dep, &has) {
            deps::Mapped::Nothing => Ok(None),
            deps::Mapped::Nix(attr) => self.nix(&attr, tool).map(Some),
            deps::Mapped::Library(soname) => match self.mapper.soname(&soname, &[]) {
                Some(None) => Ok(None),
                Some(Some(attr)) => self.nix(&attr, tool).map(Some),
                // The Arch package that has it (libavcodec.so: ffmpeg), as nixpkgs': a build
                // needs its headers. (Any version of it, for one named without.)
                // Else Arch lists a library beside the package that has it (libbrotlidec.so=1 and
                // brotli): that one's found by its name, and every library each program links
                // is checked once it's built, so one not found here isn't yet missing.
                None => match nix_by_arch_library(self.store, &soname, &has) {
                    Some(attr) => self.nix(&attr, tool).map(Some),
                    None => Ok(None),
                },
            },
            deps::Mapped::Elsewhere(name) => {
                unmatched.push(name.clone());
                // What nami.lock has first: then nothing is asked of archlinux.org or the AUR.
                if arch::pinned(&self.pins).contains_key(&name) {
                    return Ok(self.arch(&name, what)?.filter(|d| !d.build.is_empty() || !d.with.is_empty()));
                }
                // Another AUR package: built first, the same way.
                if self.pinned_repo(&name, None)?.is_some() {
                    return self.aur_dep(&name, what).map(Some);
                }
                if let Some(d) = self.arch(&name, what)? {
                    // An Arch package of no files (one that only pulls in others): nothing to add.
                    return Ok(Some(d).filter(|d| !d.build.is_empty() || !d.with.is_empty()));
                }
                // A name Arch's packages provide (libegl is libglvnd's, mime-types mailcap's):
                // that package, nixpkgs' first.
                let by = arch::providers(self.store, &name);
                if let Some(p) = by.iter().find(|p| matches!(deps::map(&p.name, &has), deps::Mapped::Nix(_) | deps::Mapped::Nothing)) {
                    crate::say!("{what} needs {name}, which Arch's {} provides", p.name);
                    return self.dependency(&p.name.clone(), what, tool, unmatched);
                }
                if let Some(p) = by.first() {
                    crate::say!("{what} needs {name}, which Arch's {} provides", p.name);
                    if let Some(d) = self.arch(&p.name.clone(), what)? {
                        return Ok(Some(d).filter(|d| !d.build.is_empty() || !d.with.is_empty()));
                    }
                }
                match provider(self.store, &name)? {
                    Some(p) => self.aur_dep(&p.name, what).map(Some),
                    None => bail!("{what} needs {dep}, which nami can't find: not in nixpkgs (by that name or arch_names.yaml), Arch's packages or the AUR; nothing was installed"),
                }
            }
        }
    }

    fn aur_dep(&mut self, name: &str, what: &str) -> Result<Dep> {
        crate::say!("{what} needs aur:{name}: building it first");
        let m = self.make(name, None)?;
        Ok(Dep { build: m.path.clone(), run: m.path, shown: format!("AUR {name}"), with: m.with })
    }

    fn keyring(&mut self) -> Result<Rc<Vec<crate::openpgp::Key>>> {
        if let Some(k) = &self.keyring {
            return Ok(k.clone());
        }
        let pinned = arch::pinned(&self.pins).get("archlinux-keyring").cloned();
        let (url, want) = match pinned {
            Some(d) => (d.url, Some(d.sha256)),
            None => {
                let f = arch::lookup(self.store, "archlinux-keyring")?.context("archlinux.org has no archlinux-keyring")?;
                (arch::url(&f.name, &f.filename), None)
            }
        };
        let (_, file) = arch::parse_url(&url).context("the keyring's address")?;
        let file = file.to_string();
        // Over HTTPS from archive.archlinux.org: the keyring is what Arch's own installs start from.
        let fetched = match crate::build::fetch_url(self.store, &url, &file, want.as_deref().map(|h| {
            let mut o = [0u8; 32];
            for (i, b) in o.iter_mut().enumerate() {
                *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap_or(0);
            }
            o
        }).as_ref())? {
            crate::build::Fetched::Ok { path, .. } => path,
            crate::build::Fetched::Mismatch { got } => bail!("{url} isn't the keyring nami.lock has (sha256 {})", hex(&got)),
        };
        let data = fs::read(self.store.phys(&fetched))?;
        let gpg = arch::file_in(&file, &data, "usr/share/pacman/keyrings/archlinux.gpg")?.context("archlinux-keyring has no archlinux.gpg")?;
        let revoked = arch::file_in(&file, &data, "usr/share/pacman/keyrings/archlinux-revoked")?.unwrap_or_default();
        let keys = Rc::new(arch::keyring_keys(&gpg, &String::from_utf8_lossy(&revoked))?);
        ensure!(!keys.is_empty(), "the Arch Linux keyring has no keys nami can read");
        self.keyring = Some(keys.clone());
        Ok(keys)
    }

    /// Arch's package `name`, if Arch has one: fetched, checked, laid out and made to run here.
    fn arch(&mut self, name: &str, what: &str) -> Result<Option<Dep>> {
        if let Some((d, _)) = self.arch_made.get(name) {
            return Ok(Some(d.clone()));
        }
        let pinned = arch::pinned(&self.pins).get(name).cloned();
        let (url, want) = match pinned {
            Some(d) => (d.url, Some(d.sha256)),
            None => match arch::lookup(self.store, name)? {
                Some(f) => (arch::url(&f.name, &f.filename), None),
                None => return Ok(None),
            },
        };
        // Arch's packages that need each other (krb5 and e2fsprogs): the one being laid out up
        // the chain is it. (What its libraries need of it is there when they're loaded by it.)
        if self.stack.iter().any(|s| s == &format!("arch:{name}")) {
            crate::say!("{what} needs Arch's {name}, which needs it in turn: {name} is laid out once, further up");
            return Ok(Some(Dep { shown: format!("Arch {name}"), ..Default::default() }));
        }
        ensure!(self.stack.len() < 16, "{what}: Arch packages needing Arch packages too deep; nami stops there");
        self.stack.push(format!("arch:{name}"));
        let r = self.arch_inner(name, &url, want.as_deref(), what);
        self.stack.pop();
        let (dep, provides) = r?;
        self.arch_made.insert(name.to_string(), (dep.clone(), provides));
        Ok(Some(dep))
    }

    fn arch_inner(&mut self, name: &str, url: &str, want: Option<&str>, what: &str) -> Result<(Dep, Vec<String>)> {
        let store = self.store;
        let fetched = arch::fetch(store, url, want, &mut || self.keyring())?;
        let (_, file) = arch::parse_url(url).unwrap();
        let data = fs::read(self.store.phys(&fetched.store_path))?;
        let pkginfo = arch::parse_pkginfo(&String::from_utf8_lossy(&arch::file_in(file, &data, ".PKGINFO")?.unwrap_or_default()));
        ensure!(pkginfo.name == name, "{url} is {}, not {name}", pkginfo.name);
        match &fetched.signed_by {
            Some(by) => crate::say!("{what} needs Arch's {name} {}: signed by {by}, from the Arch Linux keyring", pkginfo.version),
            None => crate::say!("{what} needs Arch's {name} {}, as nami.lock has it", pkginfo.version),
        }
        let mut libs = Vec::new();
        let mut unmatched = Vec::new();
        for d in &pkginfo.depends {
            if let Some(dep) = self.dependency(d, &format!("Arch's {name}"), false, &mut unmatched)? {
                libs.push(dep);
            }
        }
        // What it names to run with, as an AUR package's are (dlopen.rs).
        let runtime: Vec<String> = libs.iter().map(|d| d.run.clone()).filter(|p| !p.is_empty()).collect();
        let version = store_name(&pkginfo.version.replace(':', "_"));
        let tmp = self.store.cache_dir().join(format!(".arch-layout-{}-{}", std::process::id(), store_name(name)));
        if tmp.symlink_metadata().is_ok() {
            remove_tree(&tmp)?;
        }
        let result = arch::tar_reader(file, &data)
            .and_then(|r| crate::deb::unpack_parts(vec![crate::deb::Part::Tar(r, false)], &tmp))
            .and_then(|u| {
                for arch_only in ["share/libalpm", "etc/pacman.d"] {
                    if tmp.join(arch_only).exists() {
                        remove_tree(&tmp.join(arch_only))?;
                    }
                }
                let empty = make::own_files(&tmp)? == 0;
                // An Arch package is here for what the AUR package uses of it: a library only
                // its other parts need (a plugin, a Python module) is left unfound, and said.
                let unfound = if empty { Vec::new() } else { self.libraries(&tmp, &format!("Arch's {name}"), &pkginfo.depends, &mut libs, &unmatched, false)? };
                let optional = if empty { Vec::new() } else { self.optional_libraries(&tmp, &pkginfo.optdepends, &runtime, &format!("Arch's {name}"))? };
                let src = if empty { String::new() } else { self.store.add_path(&tmp, &format!("arch-{}-{version}-files", store_name(name)))? };
                Ok((u, src, unfound, optional))
            });
        let _ = remove_tree(&tmp);
        let (unpacked, src, unfound, optional) = result?;
        let runtime: Vec<String> = runtime.into_iter().chain(optional.iter().map(|d| d.run.clone())).collect();
        libs.extend(optional);
        // Its dependencies, for a build against it, as Arch has them installed with it.
        let mut with: Vec<String> = Vec::new();
        for p in libs.iter().flat_map(|d| std::iter::once(&d.build).chain(&d.with)) {
            if !p.is_empty() && !with.contains(p) {
                with.push(p.clone());
            }
        }
        let shown = format!("Arch {name} {}", pkginfo.version);
        if src.is_empty() {
            return Ok((Dep { shown, with, ..Default::default() }, pkginfo.provides));
        }
        let deps: Vec<String> = libs.iter().map(|d| d.run.clone()).chain(libs.iter().map(|d| d.build.clone())).filter(|p| !p.is_empty()).collect();
        let built = make::fixup(self.builder, self.index, &format!("arch-{}", store_name(name)), &version, &src, &unpacked.redirects, &deps, &runtime, true, &unfound)
            .with_context(|| format!("making Arch's {name} run here, for {what}"))?;
        let out = built.install_paths().into_iter().next().context("the build gave nothing")?;
        Ok((Dep { build: out.clone(), run: out, shown, with }, pkginfo.provides))
    }

    /// Arch's package `candidate`, when it has library `soname`.
    /// `loose`: one whose package list names no libraries is fetched to look in.
    fn arch_by_library(&mut self, candidate: &str, soname: &str, what: &str, loose: bool) -> Result<Option<Dep>> {
        if !srcinfo::valid_name(candidate) {
            return Ok(None);
        }
        let pinned = arch::pinned(&self.pins).contains_key(candidate);
        if !pinned {
            match arch::lookup(self.store, candidate)? {
                Some(f) if arch::provides_library(&f.provides, soname) => {}
                // A package that names no libraries it has (not every one of Arch's does): its
                // files say, once it's here.
                Some(f) if loose && !f.provides.iter().any(|p| p.contains(".so")) => {}
                _ => return Ok(None),
            }
        }
        let d = self.arch(candidate, what)?;
        Ok(d.filter(|d| !d.run.is_empty() && make::has_library(self.store, std::slice::from_ref(&d.run), soname)))
    }

    /// Every library its programs link, found: in the package, glibc's, a dependency's, else
    /// nixpkgs' package with that file, else Arch's (one its depends named, or named like the
    /// library). Adds what it found to `libs`; one found nowhere is said, by name.
    /// `strict`: one found nowhere stops it; else it's said, and returned.
    fn libraries(&mut self, dir: &Path, what: &str, depends: &[String], libs: &mut Vec<Dep>, unmatched: &[String], strict: bool) -> Result<Vec<String>> {
        let needed = make::needed(dir)?;
        if needed.is_empty() {
            return Ok(Vec::new());
        }
        let own = make::own_libraries(dir)?;
        let runs = |libs: &Vec<Dep>| libs.iter().map(|d| d.run.clone()).filter(|p| !p.is_empty()).collect::<Vec<_>>();
        self.store.realise(&runs(libs))?;
        let hints: Vec<String> = depends.iter().map(|d| srcinfo::dep_name(d).to_string()).filter(|d| !d.contains(".so")).collect();
        let mut missing = Vec::new();
        let mut unfound = Vec::new();
        for (soname, users) in &needed {
            // (One named by its path is the package's own: the check once it's built says if it's there.)
            if own.contains(soname) || soname.contains('/') || make::is_glibc(soname) || make::has_library(self.store, &runs(libs), soname) {
                continue;
            }
            if let Some(found) = self.mapper.soname(soname, &hints) {
                let Some(attr) = found else { continue };
                let dep = self.nix(&attr, false)?;
                self.store.realise(std::slice::from_ref(&dep.run))?;
                if make::has_library(self.store, std::slice::from_ref(&dep.run), soname) {
                    crate::say!("{what}: {soname} from nixpkgs' {attr}");
                    libs.push(dep);
                    continue;
                }
            }
            // A Qt module: nixpkgs' package of it (libQt6Quick3D.so.6: qt6.qtquick3d).
            if let Some(attr) = deps::qt_module(soname, &|a| self.index.get(a).is_ok())
                && let Ok(dep) = self.nix(&attr, false)
                && self.store.realise(std::slice::from_ref(&dep.run)).is_ok()
                && make::has_library(self.store, std::slice::from_ref(&dep.run), soname)
            {
                crate::say!("{what}: {soname} from nixpkgs' {attr}");
                libs.push(dep);
                continue;
            }
            // The Arch package that has it, by Arch's package lists: nixpkgs' package of that
            // name first, if it has the library too (libdw.so.1: Arch's libelf, nixpkgs' elfutils).
            let by: Vec<String> = arch::providers(self.store, soname).into_iter().map(|f| f.name).collect();
            let index = self.index;
            let has = |a: &str| index.get(crate::build::split_output(index, a).0).is_ok();
            let mut from_nix = None;
            // (Then the package named like the library: libdbusmenu-glib.so.4, nixpkgs' libdbusmenu.)
            let stem = soname.split(".so").next().unwrap_or(soname).to_lowercase();
            // (A Python module's library by its module: libpyside6.cpython-314-x86_64-linux-gnu.so.6.12
            // is python-pyside6's.)
            let module = stem.split_once(".cpython-").map(|(m, _)| format!("python-{}", m.trim_start_matches("lib")));
            let named: Vec<String> = by.iter().cloned().chain([stem.clone()]).chain(module).collect();
            for p in &named {
                if let deps::Mapped::Nix(attr) = deps::map(p, &has)
                    && let Ok(dep) = self.nix(&attr, false)
                    && self.store.realise(std::slice::from_ref(&dep.run)).is_ok()
                    && make::has_library(self.store, std::slice::from_ref(&dep.run), soname)
                {
                    from_nix = Some((attr, dep));
                    break;
                }
            }
            if let Some((attr, dep)) = from_nix {
                crate::say!("{what}: {soname} from nixpkgs' {attr}");
                libs.push(dep);
                continue;
            }
            // An Arch package laid out for this build already (a dependency's dependency,
            // kcolorscheme's libKF6ColorScheme: not every package's list names its libraries).
            let here = self.arch_made.values().map(|(d, _)| d).find(|d| !d.run.is_empty() && make::has_library(self.store, std::slice::from_ref(&d.run), soname)).cloned();
            if let Some(d) = here {
                crate::say!("{what}: {soname} from {}", d.shown);
                libs.push(d);
                continue;
            }
            // Arch's: the package that has it, a dependency it named that nixpkgs doesn't have,
            // or a package named like it.
            let stem = soname.split(".so").next().unwrap_or(soname);
            // Arch's own build of a dependency nixpkgs has, too: nixpkgs' may be built without it
            // (libngtcp2_crypto_gnutls is in Arch's libngtcp2, not nixpkgs' ngtcp2).
            let mut candidates: Vec<String> = by;
            candidates.extend(unmatched.iter().cloned());
            candidates.extend(hints.iter().cloned());
            candidates.extend([stem.to_string(), stem.trim_start_matches("lib").to_string()]);
            // nami.lock's Arch packages first: then archlinux.org isn't asked at all.
            let pinned = arch::pinned(&self.pins);
            candidates.sort_by_key(|c| !pinned.contains_key(c));
            let mut seen = BTreeSet::new();
            let mut got = None;
            let mut asked = None;
            for c in candidates.into_iter().filter(|c| seen.insert(c.clone())) {
                // One nixpkgs has (a dependency it named, libx11, qt6-base): Arch's only when its
                // package list says it has the library; one that names none isn't fetched to look.
                let loose = !matches!(deps::map(&c, &has), deps::Mapped::Nix(_) | deps::Mapped::Nothing);
                match self.arch_by_library(&c, soname, what, loose) {
                    Ok(Some(d)) => {
                        got = Some(d);
                        break;
                    }
                    Ok(None) => {}
                    // One that can't be asked about isn't the end: another may have it.
                    Err(e) => asked = Some(e),
                }
            }
            if got.is_none()
                && let Some(e) = asked
            {
                return Err(e.context(format!("{what} needs {soname}, which nixpkgs doesn't have")));
            }
            match got {
                Some(d) => {
                    crate::say!("{what}: {soname} from {}", d.shown);
                    libs.push(d);
                }
                None => {
                    missing.push((soname.clone(), users.clone()));
                    unfound.push(soname.clone());
                }
            }
        }
        let said = |m: &[&(String, Vec<String>)]| m.iter().map(|(s, users)| format!("{s} (needed by {})", users.iter().take(3).cloned().collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join(", ");
        // Strict: what its programs load as they start must all be found. A plugin's or a
        // module's library (one its programs don't link: a JNI bridge's libjvm.so, a Qt plugin
        // for another platform) is said and left, as with Arch's packages.
        let loaded = if strict && !missing.is_empty() { make::loaded_by_programs(dir)? } else { BTreeSet::new() };
        let (hard, soft): (Vec<&(String, Vec<String>)>, Vec<&(String, Vec<String>)>) = missing.iter().partition(|(_, users)| strict && (loaded.is_empty() || users.iter().any(|u| loaded.contains(u))));
        if !hard.is_empty() {
            bail!("{what} needs {}, which neither nixpkgs nor Arch's packages have; nothing was installed", said(&hard));
        }
        if !soft.is_empty() {
            crate::say!("{what}: {} found nowhere; left so (the parts that need it won't load)", said(&soft));
        }
        Ok(unfound)
    }
}

/// nixpkgs' package of the Arch package with library `soname` (libavcodec.so.62, or
/// libavcodec.so: any version of it), when nixpkgs has that package by its name.
fn nix_by_arch_library(store: &Store, soname: &str, has: &dyn Fn(&str) -> bool) -> Option<String> {
    let db = arch::sync_db(store)?;
    let prefix = format!("{soname}.");
    let by = db.provided.iter().filter(|(k, _)| *k == soname || (soname.ends_with(".so") && k.starts_with(&prefix))).flat_map(|(_, v)| v.iter());
    by.filter_map(|p| match deps::map(p, has) {
        deps::Mapped::Nix(attr) => Some(attr),
        _ => None,
    })
    .next()
}

/// A Linux kernel, as Arch's kernel PKGBUILDs are: linux-<name>, built with bc and the tools
/// a kernel's build uses (pahole, cpio, xmlto), or its headers' or docs' package of one.
fn is_kernel(pkg: &Package) -> bool {
    let named = pkg.pkgbase == "linux" || pkg.pkgbase.starts_with("linux-");
    let makes = |d: &str| pkg.makedepends.iter().any(|m| srcinfo::dep_name(m) == d);
    named && makes("bc") && (makes("pahole") || makes("cpio") || makes("xmlto") || makes("kmod"))
}

/// `aur:<name>` built, at `rev` when given (nami.lock's, or the commit said yes to), from the
/// files nami.lock has (`pins`) where it names them.
pub fn resolve(builder: &Builder, index: &Index, entry: &str, rev: Option<&str>, pins: &[Download]) -> Result<(Entry, String)> {
    let name = name_of(entry).with_context(|| format!("{entry}: an AUR package is aur:<its name>, as aur:yay"))?;
    let mut aur = Aur::new(builder, index, pins.to_vec());
    let made = aur.make(name, rev)?;
    Ok((Entry { attr: format!("{PREFIX}{name}"), name: made.name, paths: vec![made.path] }, made.commit))
}

// ---------- what it does, said before it's installed ----------

/// What a PKGBUILD's functions are: those makepkg runs.
fn functions(pkgbuild: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in pkgbuild.lines() {
        let l = line.trim_start();
        let Some(name) = l.split(['(', ' ']).next() else { continue };
        let rest = l[name.len()..].trim_start();
        if !rest.starts_with("()") {
            continue;
        }
        let ours = ["prepare", "build", "check", "package", "pkgver"].contains(&name) || name.starts_with("package_");
        if ours && !out.iter().any(|o| o == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// An .install script's functions: what pacman would run as it installs, upgrades, removes.
fn install_functions(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let l = line.trim_start();
        for f in ["pre_install", "post_install", "pre_upgrade", "post_upgrade", "pre_remove", "post_remove"] {
            if l.starts_with(f) && l[f.len()..].trim_start().starts_with("()") && !out.iter().any(|o| o == f) {
                out.push(f.to_string());
            }
        }
    }
    out
}

/// The question before an install: what it is, who made it, what it runs, what's left out.
/// Returns the text and the commit it's about.
pub fn question(store: &Store, entry: &str, commit: Option<&str>, file: &str, paint: crate::style::Paint) -> Result<(String, String)> {
    read_at(store, entry, commit, |i, repo, pkg, commits| said(i, repo, pkg, commits, file, paint))
}

/// The same, as `nami package show --json` says it (for Settings' question): its effects one
/// by one, at the commit that will be built.
pub fn shown(store: &Store, entry: &str, commit: Option<&str>, system: bool) -> Result<crate::community::Shown> {
    Ok(read_at(store, entry, commit, |i, repo, pkg, commits| shown_of(i, repo, pkg, commits, system))?.0)
}

/// `entry`'s AUR repo at `commit` (else its newest), read into a temporary folder and gone
/// after `f` has looked at it; with the commit.
fn read_at<T>(store: &Store, entry: &str, commit: Option<&str>, f: impl FnOnce(&Info, &Repo, &Package, &BTreeMap<String, String>) -> T) -> Result<(T, String)> {
    here()?;
    let name = name_of(entry).with_context(|| format!("{entry}: an AUR package is aur:<its name>, as aur:yay"))?;
    let i = info(store, &[name])?.into_iter().next().with_context(|| format!("the AUR has no package called {name}"))?;
    let commit = match commit {
        Some(c) => c.to_lowercase(),
        None => head(store, &i.package_base)?,
    };
    // Read, not kept: whoever asks may not be able to add to the store.
    let tmp = std::env::temp_dir().join(format!("nami-aur-{}-{}", std::process::id(), &commit[..12.min(commit.len())]));
    let _ = remove_tree(&tmp);
    let shown = (|| -> Result<T> {
        let url = snapshot_url(&i.package_base, &commit);
        ensure!(is_commit(&commit), "{commit:?} isn't a commit");
        let mut data = Vec::new();
        store.http().get(&url).call().map_err(|e| anyhow!("fetching {url}: {e}"))?.into_reader().take(256 << 20).read_to_end(&mut data)?;
        unpack_snapshot(&data, &tmp)?;
        let text = fs::read_to_string(tmp.join(".SRCINFO")).with_context(|| format!("{} at {} has no .SRCINFO", i.package_base, &commit[..12]))?;
        let info = srcinfo::parse(&text).with_context(|| format!("{}'s .SRCINFO", i.package_base))?;
        let pkgbuild = fs::read_to_string(tmp.join("PKGBUILD")).unwrap_or_default();
        let repo = Repo { commit: commit.clone(), path: String::new(), dir: tmp.clone(), info, pkgbuild };
        let pkg = repo.info.package(name)?;
        // Each git source's commit as it is now: what the install pins.
        let commits: BTreeMap<String, String> = pkg
            .sources
            .iter()
            .filter_map(|s| {
                let (url, follows) = srcinfo::git_source(&s.location)?;
                vcs::resolve(store, None, &url, &follows).ok().map(|c| (s.location.clone(), c))
            })
            .collect();
        Ok(f(&i, &repo, &pkg, &commits))
    })();
    let _ = remove_tree(&tmp);
    Ok((shown?, commit))
}

/// What `said` says, as effects: its build, each fetch, what it needs, what's left out, and
/// its repo at the commit.
fn shown_of(i: &Info, repo: &Repo, pkg: &Package, commits: &BTreeMap<String, String>, system: bool) -> crate::community::Shown {
    use crate::effects::Effect;
    let host = |u: &str| u.split_once("://").map(|(_, r)| r).unwrap_or(u).split(['/', '?', '#']).next().unwrap_or_default().rsplit('@').next().unwrap_or_default().to_string();
    let mut effects = vec![Effect::Build { with: Some("makepkg".into()), extends: None }];
    let mut downloads = Vec::new();
    for s in &pkg.sources {
        match s.kind {
            SourceKind::Download => {
                downloads.push(s.location.clone());
                effects.push(Effect::Download { host: host(&s.location), url: s.location.clone() });
            }
            SourceKind::Vcs(_) => {
                let text = match (srcinfo::git_source(&s.location), commits.get(&s.location)) {
                    (Some(_), Some(c)) => format!("fetches {} with git at commit {}, pinned in nami.lock", s.location, &c[..12]),
                    (Some(_), None) => format!("fetches {} with git at its newest commit, pinned in nami.lock", s.location),
                    (None, _) => format!("builds from {}, which nami can't pin to one version: nami won't build it", s.location),
                };
                if srcinfo::git_source(&s.location).is_some() {
                    downloads.push(s.location.clone());
                }
                effects.push(Effect::Setting { key: "source".into(), text });
            }
            SourceKind::Local => {}
        }
    }
    let deps: Vec<String> = pkg.depends.iter().map(|d| srcinfo::dep_name(d).to_string()).collect();
    if !deps.is_empty() {
        effects.push(Effect::Setting { key: "depends".into(), text: format!("needs {} (nixpkgs' packages first; Arch's or the AUR's where nixpkgs has none)", deps.join(", ")) });
    }
    if let Some(inst) = &pkg.install {
        let fs_ = install_functions(&fs::read_to_string(repo.dir.join(inst)).unwrap_or_default());
        let named = if fs_.is_empty() { String::new() } else { format!(" ({})", fs_.join(", ")) };
        effects.push(Effect::Setting { key: "install".into(), text: format!("leaves out {inst}{named}: pacman runs it as it installs the package, to change the system; nami doesn't") });
    }
    effects.push(Effect::Source { address: format!("{}/packages/{}", site(), pkg.pkgname), commit: repo.commit.clone(), reviewed: false });
    crate::community::Shown {
        address: format!("{PREFIX}{}", pkg.pkgname),
        repo: format!("{}/packages/{}", site(), pkg.pkgbase),
        commit: repo.commit.clone(),
        name: pkg.pkgname.clone(),
        version: pkg.version(),
        listed: false,
        builds: true,
        build_system: Some("makepkg".into()),
        downloads,
        deps,
        as_root: system,
        file: if system { crate::config::SYSTEM_FILE.into() } else { crate::config::USER_FILE.into() },
        effect_tags: tested::tag(&i.name).into_iter().collect(),
        effects,
        ..Default::default()
    }
}

/// `commits`: each git source's commit, by its location, where it could be looked up.
fn said(i: &Info, repo: &Repo, pkg: &Package, commits: &BTreeMap<String, String>, file: &str, p: crate::style::Paint) -> String {
    let mut out = String::new();
    let by = match &i.maintainer {
        Some(m) => format!("AUR package, maintained by {m}"),
        None => "AUR package, with no maintainer".to_string(),
    };
    out += &format!("{} {}\n", p.bold(&pkg.pkgname), p.dim(&format!("{} · {by} · {} votes", pkg.version(), i.num_votes)));
    if !pkg.description.is_empty() {
        out += &format!("{}\n", pkg.description);
    }
    out += &format!("{}\n", p.dim(&format!("Built here from its PKGBUILD at commit {}, not reviewed by nami.", &repo.commit[..7])));
    if let Some(l) = tested::line(&pkg.pkgname) {
        for l in l.lines() {
            out += &format!("{}\n", p.dim(l));
        }
    }
    if let Some(t) = i.out_of_date {
        out += &format!("{}\n", p.dim(&format!("Marked out of date on the AUR since {}.", crate::openpgp::date(t.max(0) as u64))));
    }
    out += &format!("{}\n", p.bold("Effects"));
    let funcs = functions(&repo.pkgbuild);
    let runs: Vec<String> = funcs.iter().filter(|f| f.as_str() != "check" && f.as_str() != "pkgver").map(|f| format!("{f}()")).collect();
    out += &format!("  runs its PKGBUILD's {} in nami's build sandbox: no network, no files outside its build\n", if runs.is_empty() { "package()".to_string() } else { runs.join(", ") });
    for s in &pkg.sources {
        match s.kind {
            SourceKind::Download => {
                let held = if s.sha256.is_some() || s.b2.is_some() || s.sha512.is_some() { "checked against the PKGBUILD's checksum" } else { "no checksum in the PKGBUILD: held to the sha256 of the first fetch" };
                out += &format!("  fetches {} ({held})\n", s.location);
            }
            SourceKind::Vcs(_) => {
                let follows = srcinfo::git_source(&s.location).map(|(_, r)| match r {
                    srcinfo::GitRef::Head => "its default branch".to_string(),
                    srcinfo::GitRef::Branch(b) => format!("its branch {b}"),
                    srcinfo::GitRef::Tag(t) => format!("its tag {t}"),
                    srcinfo::GitRef::Commit(_) => "the commit the PKGBUILD names".to_string(),
                });
                out += &match (follows, commits.get(&s.location)) {
                    (Some(f), Some(c)) => format!("  fetches {} with git at commit {} ({f} now; pinned in nami.lock)\n", s.location, &c[..12]),
                    (Some(f), None) => format!("  fetches {} with git at {f}'s newest commit, pinned in nami.lock\n", s.location),
                    (None, _) => format!("  builds from {}, which nami can't pin to one version: nami won't build it\n", s.location),
                };
            }
            SourceKind::Local => {}
        }
    }
    let names = |v: &[String]| v.iter().map(|d| srcinfo::dep_name(d).to_string()).collect::<Vec<_>>().join(", ");
    if !pkg.depends.is_empty() {
        out += &format!("  needs {} (nixpkgs' packages first; Arch's or the AUR's where nixpkgs has none)\n", names(&pkg.depends));
    }
    if !pkg.makedepends.is_empty() {
        out += &format!("  builds with {}\n", names(&pkg.makedepends));
    }
    if let Some(inst) = &pkg.install {
        let text = fs::read_to_string(repo.dir.join(inst)).unwrap_or_default();
        let fs_ = install_functions(&text);
        out += &format!(
            "  leaves out {inst}{}: pacman runs it as it installs the package, to change the system; nami doesn't\n",
            if fs_.is_empty() { String::new() } else { format!(" ({})", fs_.join(", ")) }
        );
    }
    out += "  if nixpkgs' libraries don't build it: builds it with makepkg on Arch Linux (from its archive), with Arch's packages as its libraries, which go in with it\n";
    out += &format!("  source {}/packages/{} @ {}, not reviewed by nami\n", site(), pkg.pkgname, &repo.commit[..7]);
    if !file.is_empty() {
        out += &format!("{}\n", p.dim(&format!("Goes into {file}")));
    }
    out
}

// ---------- search and info ----------

pub fn item(i: &Info, installed: bool) -> crate::query::Item {
    crate::query::Item {
        attr: format!("{PREFIX}{}", i.name),
        name: format!("{}-{}", i.name, i.version),
        version: i.version.clone(),
        description: i.description.clone(),
        homepage: i.url.clone(),
        license: (!i.license.is_empty()).then(|| i.license.join(", ")),
        app: false,
        installed,
        program: None,
        icon: None,
        unfree: false,
        builds_here: true,
        publisher: i.maintainer.clone(),
        title: None,
        summary: i.description.clone(),
        about: None,
        categories: Vec::new(),
        screenshots: Vec::new(),
        popularity: None,
        desktop: Vec::new(),
        source: Some(SOURCE.to_string()),
        unavailable: here().err().map(|e| e.to_string()),
        community: None,
        effects: Vec::new(),
        effect_tags: tested::tag(&i.name).into_iter().collect(),
        also: Vec::new(), same: Vec::new(),
    }
}

/// The AUR's packages matching `q`, after the others: those not already found elsewhere.
pub fn add_to_search(store: &Store, items: &mut Vec<crate::query::Item>, q: &str, limit: usize, listed: &[String], loud: bool) {
    if q.trim().len() < 2 {
        return;
    }
    match search(store, q) {
        Ok(found) => {
            let have: BTreeSet<String> = items.iter().map(|i| crate::index::split_version(&i.attr).0.to_string()).collect();
            let shown: Vec<_> = self::listed(&found, &have, limit, loud).map(|i| item(i, listed.iter().any(|l| l == &format!("{PREFIX}{}", i.name)))).collect();
            items.extend(shown);
        }
        Err(e) if loud => eprintln!("AUR: {e:#}"),
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_lists_the_package_of_that_name_first() {
        let info = |name: &str, popularity: f64| Info { name: name.into(), popularity, ..Default::default() };
        let mut found = vec![info("tmatrix-git", 0.5), info("fontmatrix", 2.0), info("tmatrix", 0.01)];
        rank(&mut found, " TMatrix ");
        let names = |v: Vec<&Info>| v.iter().map(|i| i.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(found.iter().collect()), ["tmatrix", "fontmatrix", "tmatrix-git"]);
        // nixpkgs has a tmatrix too: asked for, the AUR's is listed all the same; else left out.
        let have: BTreeSet<String> = ["tmatrix".to_string()].into();
        assert_eq!(names(listed(&found, &have, 40, true).collect()), ["tmatrix", "fontmatrix", "tmatrix-git"]);
        assert_eq!(names(listed(&found, &have, 5, false).collect()), ["fontmatrix", "tmatrix-git"]);
    }

    #[test]
    fn names_and_approvals() {
        assert_eq!(name_of("aur:yay"), Some("yay"));
        assert_eq!(name_of("aur:visual-studio-code-bin"), Some("visual-studio-code-bin"));
        assert_eq!(name_of("aur:Yay"), None);
        assert_eq!(name_of("aur:"), None);
        assert_eq!(name_of("yay"), None);
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        let a = approved("aur:yay", c);
        assert_eq!(split_approved(&a), ("aur:yay", Some(c)));
        assert_eq!(name_of(&a), Some("yay"));
        assert_eq!(split_approved("aur:yay#approved=zz"), ("aur:yay#approved=zz", None));
        let u = snapshot_url("yay", c);
        assert_eq!(u, format!("https://aur.archlinux.org/cgit/aur.git/snapshot/aur-{c}.tar.gz?h=yay"));
        assert_eq!(parse_snapshot_url(&u), Some(("yay", c)));
        assert_eq!(parse_snapshot_url("https://aur.archlinux.org/cgit/aur.git/snapshot/aur-x.tar.gz?h=yay"), None);
    }

    #[test]
    fn the_newest_commit_from_gits_answer() {
        let line = |s: &str| format!("{:04x}{s}", s.len() + 4);
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        let data = format!("{}0000{}{}0000", line("# service=git-upload-pack\n"), line(&format!("{c} HEAD\0multi_ack thin-pack\n")), line(&format!("{c} refs/heads/master\n")));
        assert_eq!(head_of(data.as_bytes()).as_deref(), Some(c));
        let only_master = format!("{}0000", line(&format!("{c} refs/heads/master\n")));
        assert_eq!(head_of(only_master.as_bytes()).as_deref(), Some(c));
        assert_eq!(head_of(b"0000"), None);
    }

    #[test]
    fn the_approved_commit_goes_into_the_lock() {
        let dir = std::env::temp_dir().join(format!("nami-aur-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("nami.lock");
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        pin_approved(&lock, "aur:yay", c).unwrap();
        let l = crate::lock::load(&lock).unwrap();
        assert_eq!(l.packages["aur:yay"].rev.as_deref(), Some(c));
        assert!(l.packages["aur:yay"].paths.is_empty());
        assert!(pin_approved(&lock, "aur:yay", "nope").is_err());
        // The lock's record of a build: its commit, and its files with their sha256.
        let mut l = l;
        l.packages.insert("aur:yay".into(), crate::lock::Locked { name: "yay-13.1.0-1".into(), paths: vec!["/nix/store/00000000000000000000000000000000-yay-13.1.0-1".into()], rev: Some(c.into()), inputs: vec![] });
        l.downloads.insert(
            "aur:yay".into(),
            vec![
                Download { url: snapshot_url("yay", c), sha256: "a".repeat(64) },
                Download { url: arch::url("libxss", "libxss-1.2.5-1-x86_64.pkg.tar.zst"), sha256: "b".repeat(64) },
            ],
        );
        crate::lock::save(&lock, &l).unwrap();
        let back = crate::lock::load(&lock).unwrap();
        assert_eq!(back, l);
        let pins = &back.downloads["aur:yay"];
        assert_eq!(pins.iter().filter_map(|d| parse_snapshot_url(&d.url)).collect::<Vec<_>>(), [("yay", c)]);
        assert_eq!(arch::pinned(pins).keys().collect::<Vec<_>>(), ["libxss"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kernel_is_known() {
        let p = |base: &str, make: &[&str]| Package { pkgbase: base.into(), makedepends: make.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        assert!(is_kernel(&p("linux-mainline", &["bc", "cpio", "pahole", "git"])));
        assert!(is_kernel(&p("linux-zen-git", &["bc", "kmod"])));
        assert!(!is_kernel(&p("linux-wifi-hotspot", &["gcc"])), "a program named linux-");
        assert!(!is_kernel(&p("tmatrix", &["bc", "cpio"])));
    }

    #[test]
    fn what_a_pkgbuild_runs_is_read() {
        let pkgbuild = "pkgname=foo\nprepare() {\n  patch -p1 < x\n}\nbuild () {\n make\n}\npackage_foo() {\n  make install\n}\n# check() {\n";
        assert_eq!(functions(pkgbuild), ["prepare", "build", "package_foo"]);
        let install = "post_install() {\n  systemctl daemon-reload\n}\npost_upgrade() {\n  post_install\n}\n";
        assert_eq!(install_functions(install), ["post_install", "post_upgrade"]);
    }

    #[test]
    fn the_question_says_what_it_runs_and_leaves_out() {
        let dir = std::env::temp_dir().join(format!("nami-aur-q-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("foo.install"), "post_install() {\n  true\n}\n").unwrap();
        let text = "pkgbase = foo\n\tpkgdesc = A tool\n\tpkgver = 1.0\n\tpkgrel = 2\n\tarch = x86_64\n\tinstall = foo.install\n\tdepends = gtk3\n\tmakedepends = go\n\tsource = https://x.org/foo-1.0.tar.gz\n\tsha256sums = "
            .to_string()
            + &"c".repeat(64)
            + "\n\tsource = https://x.org/extra.txt\n\tsha256sums = SKIP\n\tsource = git+https://x.org/foo.git#tag=v1\n\tsha256sums = SKIP\n\tsource = svn+https://x.org/s\n\tsha256sums = SKIP\npkgname = foo\n";
        let info = srcinfo::parse(&text).unwrap();
        let pkg = info.package("foo").unwrap();
        let repo = Repo { commit: "a856562dc26bb1ea060e167983cd22ca6bcac9ec".into(), path: String::new(), dir: dir.clone(), info, pkgbuild: "build() {\n}\npackage() {\n}\n".into() };
        let i = Info { name: "foo".into(), package_base: "foo".into(), version: "1.0-2".into(), maintainer: Some("ada".into()), num_votes: 12, ..Default::default() };
        let commits = BTreeMap::from([("git+https://x.org/foo.git#tag=v1".to_string(), "d".repeat(40))]);
        let s = said(&i, &repo, &pkg, &commits, "user.nami.yaml", crate::style::Paint(false));
        assert!(s.starts_with("foo 1.0-2 · AUR package, maintained by ada · 12 votes\nA tool\n"), "{s}");
        assert!(s.contains("Built here from its PKGBUILD at commit a856562, not reviewed by nami.\nEffects\n"), "{s}");
        assert!(s.contains("  if nixpkgs' libraries don't build it: builds it with makepkg on Arch Linux"), "{s}");
        assert!(s.contains("  runs its PKGBUILD's build(), package() in nami's build sandbox: no network, no files outside its build\n"), "{s}");
        assert!(s.contains("  fetches https://x.org/foo-1.0.tar.gz (checked against the PKGBUILD's checksum)\n"), "{s}");
        assert!(s.contains("  fetches https://x.org/extra.txt (no checksum in the PKGBUILD: held to the sha256 of the first fetch)\n"), "{s}");
        assert!(s.contains(&format!("  fetches git+https://x.org/foo.git#tag=v1 with git at commit {} (its tag v1 now; pinned in nami.lock)\n", "d".repeat(12))), "{s}");
        assert!(s.contains("  builds from svn+https://x.org/s, which nami can't pin to one version: nami won't build it\n"), "{s}");
        assert!(s.contains("  needs gtk3 (nixpkgs' packages first"), "{s}");
        assert!(s.contains("  builds with go\n"), "{s}");
        assert!(s.contains("  leaves out foo.install (post_install): pacman runs it as it installs the package, to change the system; nami doesn't\n"), "{s}");
        assert!(s.contains("  source https://aur.archlinux.org/packages/foo @ a856562, not reviewed by nami\n"), "{s}");
        // The same, as Settings asks it: each effect, at that commit.
        let shown = shown_of(&i, &repo, &pkg, &commits, false);
        assert_eq!((shown.address.as_str(), shown.version.as_str(), shown.commit.as_str()), ("aur:foo", "1.0-2", "a856562dc26bb1ea060e167983cd22ca6bcac9ec"));
        assert_eq!(shown.deps, ["gtk3"]);
        assert!(shown.effect_tags.iter().all(|t| t != "experimental"), "AUR packages aren't tagged experimental");
        let kinds: Vec<String> = shown.effects.iter().map(|e| serde_json::to_value(e).unwrap()["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["build", "download", "download", "setting", "setting", "setting", "setting", "source"]);
        let json = serde_json::to_string(&shown.effects).unwrap();
        assert!(json.contains("fetches git+https://x.org/foo.git#tag=v1 with git at commit dddddddddddd, pinned in nami.lock"), "{json}");
        assert!(json.contains("leaves out foo.install (post_install)") && json.contains(r#""reviewed":false"#), "{json}");
        assert!(s.ends_with("Goes into user.nami.yaml\n"), "{s}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
