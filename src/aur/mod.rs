//! `aur:<name>`: a package from the Arch User Repository, built here from its PKGBUILD.
//!
//! - Pinned: the package's AUR git repo at one commit, fetched with git from
//!   aur.archlinux.org/<base>.git (so git checks the files are that commit's) and on the repo's
//!   master. nami.lock keeps the commit as the package's `rev`, and the repo's bundle in
//!   `downloads` with every source and Arch package, so `keep:` keeps them all.
//! - Sources are fetched by nami, held to the PKGBUILD's sha256sums, b2sums or sha512sums (a
//!   source without one is held to the sha256 nami.lock recorded at its first fetch). A git
//!   source that follows a branch or tag is pinned to a commit (vcs.rs); svn, hg and bzr
//!   sources are refused.
//! - Dependencies: nixpkgs' package first (deps.rs: arch_names.yaml, the same name, a library
//!   by its file), so the app shares the computer's libraries; where nixpkgs has none, Arch's
//!   own package (arch.rs), or another AUR package, built the same way first.
//! - Built in two sandboxed jobs with no network (make.rs); every library each program needs
//!   must resolve before anything is installed.
//! - Unreviewed code: the question lists everything a yes covers (the package, each AUR
//!   package it needs, each git source, each at its commit), and a build takes only what was
//!   said yes to (nami.lock's `rev` and `inputs`). Anything else is asked about again, or
//!   refused without a terminal. No by default.
//! - x86_64 Linux only.

pub mod arch;
mod blake2b;
pub mod deps;
pub mod make;
pub mod onarch;
pub mod prefetch;
pub mod srcinfo;
pub mod sums;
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

/// A sha256 from nami.lock, as bytes: refused when it isn't 64 hex digits.
fn sha256_bytes(h: &str) -> Result<[u8; 32]> {
    ensure!(crate::keep::is_sha256(h), "{h:?} isn't a sha256");
    let mut o = [0u8; 32];
    for (i, b) in o.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
    }
    Ok(o)
}

/// A fresh folder only this user can enter, gone when dropped: never a name another user
/// could make first.
pub(crate) struct Private(PathBuf);

impl Private {
    pub fn new(label: &str) -> Result<Self> {
        Self::new_in(&std::env::temp_dir(), label)
    }

    pub fn new_in(parent: &Path, label: &str) -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        fs::create_dir_all(parent)?;
        for _ in 0..8 {
            let mut b = [0u8; 8];
            fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
            let p = parent.join(format!(".nami-{label}-{}", hex(&b)));
            match fs::DirBuilder::new().mode(0o700).create(&p) {
                Ok(()) => return Ok(Private(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e).with_context(|| format!("making a folder in {}", parent.display())),
            }
        }
        bail!("couldn't make a folder of nami's own in {}", parent.display())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = remove_tree(&self.0);
    }
}

/// A GET, tried twice more for a network that blinks or a server that's busy (429, 5xx).
pub(crate) fn get_retrying(store: &Store, url: &str, secs: u64, agent: Option<&str>) -> Result<crate::net::Response, crate::net::Error> {
    let mut tries = 0;
    loop {
        let mut req = store.http().get(url).timeout(std::time::Duration::from_secs(secs));
        if let Some(a) = agent {
            req = req.set("User-Agent", a);
        }
        match req.call() {
            Err(crate::net::Error::Transport(_)) | Err(crate::net::Error::Status(429 | 500..=599, _)) if tries < 2 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
            }
            r => return r,
        }
    }
}

// ---------- said yes to, at a commit ----------

const APPROVED: &str = "#approved=";

/// `entry` as said yes to at `commit`: carried from the question to the install.
pub fn approved(entry: &str, commit: &str) -> String {
    format!("{entry}{APPROVED}{commit}")
}

/// The entry, and what was said yes to if it carries it: the commit, and with `-<digest>` the
/// AUR packages and git commits it needs (Approval::token).
pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, c)) if parse_approval(c).is_some() => (a, Some(c)),
        _ => (p, None),
    }
}

/// `<commit>` or `<commit>-<digest>` -> (commit, digest).
fn parse_approval(a: &str) -> Option<(&str, Option<&str>)> {
    let (c, d) = match a.split_once('-') {
        Some((c, d)) => (c, Some(d)),
        None => (a, None),
    };
    let digest_ok = d.is_none_or(|d| d.len() == 16 && d.bytes().all(|b| b.is_ascii_hexdigit()));
    (is_commit(c) && digest_ok).then_some((c, d))
}

fn is_commit(c: &str) -> bool {
    c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What a yes to an AUR package covers: its commit, and nami.lock's addresses of its own repo,
/// each AUR package it needs and each git source, at their commits (with who maintains each).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub entry: String,
    pub top: String,
    /// Sorted: `git+<repo>#commit=<c>` addresses, and `maintainer:<base>=<name>`.
    pub inputs: Vec<String>,
}

const MAINTAINER: &str = "maintainer:";

impl Approval {
    fn new(entry: &str, top: &str, mut inputs: Vec<String>) -> Self {
        inputs.sort();
        inputs.dedup();
        Approval { entry: entry.to_string(), top: top.to_lowercase(), inputs }
    }

    /// The commits a yes binds beyond the package's own repo.
    fn bound(&self) -> Vec<&String> {
        let own = self.inputs.iter().find(|u| parse_aur_pin(u).is_some_and(|(_, c)| c.eq_ignore_ascii_case(&self.top)));
        self.inputs.iter().filter(|u| !u.starts_with(MAINTAINER) && Some(*u) != own).collect()
    }

    /// What a yes carries to the install: `aur:x#approved=<commit>`, with `-<digest>` of the
    /// rest when it needs more than its own repo.
    pub fn token(&self) -> String {
        let bound = self.bound();
        if bound.is_empty() {
            return approved(&self.entry, &self.top);
        }
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        h.update(format!("{}\n{}\n", self.entry, self.top));
        for u in bound {
            h.update(u.as_bytes());
            h.update(b"\n");
        }
        approved(&self.entry, &format!("{}-{}", self.top, &hex(&h.finalize())[..16]))
    }

    /// nami.lock's record of the yes, before anything's built.
    pub fn locked(&self) -> crate::lock::Locked {
        crate::lock::Locked { name: String::new(), paths: Vec::new(), rev: Some(self.top.clone()), inputs: self.inputs.clone() }
    }
}

/// The yeses said in this run: an install carries a token, and finds what it covers here.
static SAID_YES: std::sync::Mutex<Vec<Approval>> = std::sync::Mutex::new(Vec::new());

pub fn remember(a: &Approval) {
    SAID_YES.lock().unwrap().push(a.clone());
}

/// The commit and set said yes to, in nami.lock before the apply: that's built, no other.
/// `approved`: the token's `<commit>[-<digest>]`; a set not shown in this run is read again,
/// and refused if it isn't the one the token names.
pub fn pin_approved(store: &Store, lock: &Path, entry: &str, approved: &str) -> Result<()> {
    let index = Index::load(store).ok();
    pin_approved_with(lock, entry, approved, |commit, known, fresh| Ok(walk_from(store, index.as_ref(), entry, Some(commit), known, fresh)?.approval))
}

/// `read`: what `entry` needs at a commit, read again: at nami.lock's commits (as an install
/// asks), else at the newest (as an upgrade asks).
fn pin_approved_with(lock: &Path, entry: &str, approved: &str, mut read: impl FnMut(&str, &Known, bool) -> Result<Approval>) -> Result<()> {
    let (commit, _) = parse_approval(approved).with_context(|| format!("{approved:?} isn't a commit"))?;
    let mut l = crate::lock::load(lock)?;
    let token = format!("{entry}{APPROVED}{approved}");
    let said = SAID_YES.lock().unwrap().iter().find(|a| a.token() == token).cloned();
    let a = match said {
        Some(a) => a,
        None => {
            let known = l.packages.get(entry).map(|p| Known::of(l.downloads.get(entry).map(Vec::as_slice).unwrap_or_default(), &p.inputs)).unwrap_or_default();
            let mut a = read(commit, &known, false)?;
            if a.token() != token && (!known.aur.is_empty() || !known.git.is_empty()) {
                a = read(commit, &known, true)?;
            }
            ensure!(
                a.token() == token,
                "{entry} at commit {} needs other AUR packages or git commits than those said yes to (one moved on since); nothing was changed. `nami install {entry}` shows it again",
                &commit[..12]
            );
            a
        }
    };
    pin(&mut l, &a);
    crate::lock::save(lock, &l)
}

fn pin(l: &mut crate::lock::Lock, a: &Approval) {
    // (Built already, with all of it: as it is.)
    if let Some(p) = l.packages.get(&a.entry)
        && p.rev.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(&a.top))
        && (p.inputs == a.inputs || (!p.paths.is_empty() && covered(a, &Known::of(l.downloads.get(&a.entry).map(Vec::as_slice).unwrap_or_default(), &p.inputs))))
    {
        return;
    }
    l.packages.insert(a.entry.clone(), a.locked());
}

/// Whether every commit `a` binds is one `known` has.
fn covered(a: &Approval, known: &Known) -> bool {
    a.inputs.iter().filter(|u| !u.starts_with(MAINTAINER)).all(|u| {
        parse_aur_pin(u).is_some_and(|(base, c)| known.aur.iter().any(|(b, k, _)| *b == base && k.eq_ignore_ascii_case(c)))
            || vcs::parse_pinned(u).is_some_and(|(r, c)| known.git.get(r).is_some_and(|(k, _)| k.eq_ignore_ascii_case(c)))
    })
}

/// Whether nami.lock's `pins` have `d`: the same file, or for a commit (an AUR repo's, a git
/// source's) the same commit, whatever bytes git packed it in (git checks a commit's files).
pub fn pinned_in(d: &Download, pins: &[Download]) -> bool {
    if pins.contains(d) {
        return true;
    }
    if let Some((base, c)) = parse_aur_pin(&d.url) {
        return pins.iter().any(|p| parse_aur_pin(&p.url).is_some_and(|(b, k)| b == base && k.eq_ignore_ascii_case(c)));
    }
    vcs::parse_pinned(&d.url).is_some() && pins.iter().any(|p| p.url == d.url)
}

/// The commits nami.lock has for an AUR package's repos and git sources: what was said yes
/// to (`inputs`) first, then what its last build fetched (`downloads`).
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// (base, commit, the bundle's sha256 for your keep).
    aur: Vec<(String, String, Option<String>)>,
    git: BTreeMap<String, (String, Option<String>)>,
    maintainers: BTreeMap<String, String>,
}

impl Known {
    pub fn of(pins: &[Download], inputs: &[String]) -> Known {
        let mut k = Known::default();
        let mut add = |url: &str, sha: Option<&str>| {
            if let Some(m) = url.strip_prefix(MAINTAINER) {
                if let Some((base, name)) = m.split_once('=') {
                    k.maintainers.entry(base.to_string()).or_insert_with(|| name.to_string());
                }
                return;
            }
            // (An old lock's cgit snapshot: its commit, without its tarball's sha256.)
            let snapshot = parse_snapshot_url(url).is_some();
            if let Some((base, c)) = parse_aur_pin(url)
                && !k.aur.iter().any(|(b, _, _)| b == base)
            {
                k.aur.push((base.to_string(), c.to_lowercase(), sha.filter(|_| !snapshot).map(String::from)));
            }
            // (Also a git source's: a PKGBUILD may fetch another repo of the AUR's host.)
            if let Some((repo, c)) = vcs::parse_pinned(url) {
                k.git.entry(repo.to_string()).or_insert_with(|| (c.to_lowercase(), sha.map(String::from)));
            }
        };
        for i in inputs {
            add(i, None);
        }
        for d in pins {
            add(&d.url, Some(&d.sha256));
        }
        // A sha256 for your keep, where inputs named the same commit.
        for d in pins {
            if let Some((base, c)) = parse_aur_pin(&d.url).filter(|_| parse_snapshot_url(&d.url).is_none()) {
                for e in k.aur.iter_mut().filter(|(b, k2, s)| b == base && k2.eq_ignore_ascii_case(c) && s.is_none()) {
                    e.2 = Some(d.sha256.clone());
                }
            }
            if let Some((repo, c)) = vcs::parse_pinned(&d.url)
                && let Some(e) = k.git.get_mut(repo).filter(|(k2, s)| k2.eq_ignore_ascii_case(c) && s.is_none())
            {
                e.1 = Some(d.sha256.clone());
            }
        }
        k
    }

    fn git(&self, repo: &str) -> Option<(String, Option<String>)> {
        self.git.get(repo).cloned()
    }

    fn aur_commit(&self, base: &str) -> Option<String> {
        self.aur.iter().find(|(b, _, _)| b == base).map(|(_, c, _)| c.clone())
    }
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
    // (A busy AUR answers 429 or 503: tried again. Its own error, as it says it.)
    let text = match get_retrying(store, &url, 20, None) {
        Ok(answer) => answer.into_string()?,
        Err(crate::net::Error::Status(code, r)) => {
            let said = r.into_string().ok().and_then(|t| serde_json::from_str::<Answer>(&t).ok()).and_then(|a| a.error);
            match said {
                Some(e) => bail!("the AUR says: {e} (HTTP {code})"),
                None => bail!("asking the AUR ({site}): HTTP {code}"),
            }
        }
        Err(e) => bail!("asking the AUR ({site}): {e}"),
    };
    let a: Answer = serde_json::from_str(&text).context("reading the AUR's answer")?;
    if let Some(e) = a.error {
        bail!("the AUR says: {e}");
    }
    Ok(a.results)
}

fn query_value(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The AUR's packages called `names` (asked for 50 at a time).
pub fn info(store: &Store, names: &[&str]) -> Result<Vec<Info>> {
    let mut found = Vec::new();
    for chunk in names.chunks(50) {
        let args: Vec<String> = chunk.iter().map(|n| format!("arg[]={}", query_value(n))).collect();
        found.extend(rpc(store, &format!("info?{}", args.join("&")))?);
    }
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

/// The AUR's package `name`, else one that provides it: the most voted, one that follows a
/// branch (-git, -svn...) only where no other does.
pub(crate) fn provider(store: &Store, name: &str) -> Result<Option<Info>> {
    if let Some(i) = info(store, &[name])?.into_iter().next() {
        return Ok(Some(i));
    }
    // (The search's answers don't say what each provides: asked of each, all at once.)
    let by = rpc(store, &format!("search/{}?by=provides", query_value(name)))?;
    let names: Vec<&str> = by.iter().map(|i| i.name.as_str()).collect();
    if names.is_empty() {
        return Ok(None);
    }
    Ok(pick_provider(info(store, &names)?, name))
}

fn pick_provider(mut by: Vec<Info>, name: &str) -> Option<Info> {
    by.retain(|i| i.provides.iter().any(|p| srcinfo::dep_name(p) == name) || i.name == name);
    let vcs = |n: &str| ["-git", "-svn", "-hg", "-bzr", "-cvs", "-darcs", "-fossil"].iter().any(|s| n.ends_with(s));
    by.sort_by_key(|i| (vcs(&i.name), std::cmp::Reverse(i.num_votes), i.name.clone()));
    by.into_iter().next()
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

/// `base`'s AUR git repo.
pub fn repo_url(base: &str) -> String {
    format!("{}/{base}.git", site())
}

/// nami.lock's address of `base`'s AUR repo at a commit.
pub fn pinned_repo_url(base: &str, commit: &str) -> String {
    vcs::pinned_url(&repo_url(base), commit)
}

/// cgit's tarball of a commit, as older nami.locks have it: read as that commit's pin.
#[cfg(test)]
fn snapshot_url(base: &str, commit: &str) -> String {
    format!("{}/cgit/aur.git/snapshot/aur-{commit}.tar.gz?h={base}", site())
}

fn parse_snapshot_url(u: &str) -> Option<(&str, &str)> {
    let rest = u.strip_prefix(&format!("{}/cgit/aur.git/snapshot/aur-", site()))?;
    let (commit, base) = rest.split_once(".tar.gz?h=")?;
    (is_commit(commit) && srcinfo::valid_name(base)).then_some((base, commit))
}

/// An AUR repo's commit in nami.lock (its git address, or an older lock's cgit snapshot):
/// (base, commit).
fn parse_aur_pin(u: &str) -> Option<(&str, &str)> {
    if let Some(p) = parse_snapshot_url(u) {
        return Some(p);
    }
    let (repo, commit) = vcs::parse_pinned(u)?;
    let base = repo.strip_prefix(&format!("{}/", site()))?.strip_suffix(".git")?;
    srcinfo::valid_name(base).then_some((base, commit))
}

/// A repo's .SRCINFO and PKGBUILD, read from its files at `dir`.
fn read_repo(base: &str, commit: &str, dir: &Path) -> Result<(SrcInfo, String)> {
    let text = fs::read(dir.join(".SRCINFO")).with_context(|| format!("{base} at {} has no .SRCINFO", &commit[..12]))?;
    let info = srcinfo::parse(&String::from_utf8_lossy(&text)).with_context(|| format!("{base}'s .SRCINFO"))?;
    ensure!(info.pkgbase == base, "{base}'s .SRCINFO says its pkgbase is {}", info.pkgbase);
    // (Not every PKGBUILD is UTF-8: a maintainer's name in Latin-1.)
    let pkgbuild = fs::read(dir.join("PKGBUILD")).with_context(|| format!("{base} at {} has no PKGBUILD", &commit[..12]))?;
    Ok((info, String::from_utf8_lossy(&pkgbuild).into_owned()))
}

/// `base`'s repo at `commit`, fetched with git (so its files are that commit's, and it's on
/// the repo's master), its files in the store, its .SRCINFO read. `want`: nami.lock's sha256
/// of its bundle, for your keep.
pub fn fetch_repo(store: &Store, git: &Path, base: &str, commit: &str, want: Option<&str>) -> Result<Repo> {
    ensure!(srcinfo::valid_name(base) && is_commit(commit), "{base} at {commit}: not an AUR repo and commit");
    let commit = commit.to_lowercase();
    let (bundle, _) = vcs::fetch(store, git, &repo_url(base), &commit, &format!("aur-{base}"), want, Some("refs/heads/master")).with_context(|| format!("{base}'s AUR repo"))?;
    let name = store_name(&format!("aur-{base}-{}", &commit[..12]));
    let marker = store.cache_dir().join("sources").join(format!("aur-tree-{commit}-{}", store_name(base)));
    let path = match fs::read_to_string(&marker).ok().filter(|p| store.is_valid(base_name(p.trim()))) {
        Some(p) => p.trim().to_string(),
        None => {
            let tmp = Private::new_in(&store.cache_dir(), "aur")?;
            let files = tmp.path().join("files");
            vcs::bundle_tree(git, &store.phys(&bundle), &commit, &files).with_context(|| format!("reading {base}'s AUR repo"))?;
            let p = store.add_path(&files, &name)?;
            fs::create_dir_all(marker.parent().unwrap())?;
            fs::write(&marker, &p)?;
            p
        }
    };
    let dir = store.phys(&path);
    let (info, pkgbuild) = read_repo(base, &commit, &dir)?;
    Ok(Repo { commit, path, dir, info, pkgbuild })
}

/// A git to read with: nixpkgs' (got through the store where it can be), else the computer's.
fn reading_git(store: &Store, index: Option<&Index>) -> Result<PathBuf> {
    let mut why = None;
    if let Some(out) = index.and_then(|i| i.get("git").ok()).and_then(|p| p.outputs.get("out").cloned().flatten()) {
        match if store.is_valid(base_name(&out)) { Ok(()) } else { store.realise(std::slice::from_ref(&out)) } {
            Ok(()) => {
                let g = store.phys(&out).join("bin/git");
                if g.is_file() {
                    return Ok(g);
                }
            }
            Err(e) => why = Some(e),
        }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(g) = std::env::split_paths(&path).map(|d| d.join("git")).find(|g| g.is_file()).and_then(|g| g.canonicalize().ok()) {
        return Ok(g);
    }
    let said = "nami needs git for AUR packages, and couldn't get it";
    Err(why.map_or_else(|| anyhow::anyhow!("{said}"), |e| e.context(said)))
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
    /// AUR repos read so far: base@commit -> repo.
    repos: BTreeMap<String, Rc<Repo>>,
    /// The commits said yes to, and those nami.lock has: nothing else is built.
    known: Known,
    /// What a build needed that wasn't said yes to.
    unapproved: Vec<String>,
}

/// A build needed something not said yes to (an AUR package, a git source's commit).
#[derive(Debug)]
pub struct Unapproved(pub Vec<String>);

impl std::fmt::Display for Unapproved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} not said yes to", self.0.join(", "))
    }
}

impl std::error::Error for Unapproved {}

pub fn is_unapproved(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Unapproved>())
}

impl<'a> Aur<'a> {
    /// With what was said yes to (nami.lock's `inputs`), which goes before `pins`.
    pub fn approved(builder: &'a Builder<'a>, index: &'a Index, pins: Vec<Download>, inputs: &[String]) -> Self {
        let store = builder.store();
        let known = Known::of(&pins, inputs);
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
            known,
            unapproved: Vec::new(),
        }
    }

    fn pin_of(&self, url: &str) -> Option<String> {
        self.pins.iter().find(|d| d.url == url).map(|d| d.sha256.clone())
    }

    /// Refused: `what` wasn't said yes to.
    fn not_approved(&mut self, what: String) -> anyhow::Error {
        if !self.unapproved.contains(&what) {
            self.unapproved.push(what);
        }
        anyhow::Error::new(Unapproved(self.unapproved.clone()))
    }

    /// `base`'s repo at `commit`, read once.
    fn repo_at(&mut self, base: &str, commit: &str, want: Option<&str>) -> Result<Rc<Repo>> {
        let key = format!("{base}@{}", commit.to_lowercase());
        if !self.repos.contains_key(&key) {
            let git = self.git()?;
            let r = fetch_repo(self.store, &git, base, commit, want)?;
            self.repos.insert(key.clone(), Rc::new(r));
        }
        Ok(self.repos[&key].clone())
    }

    /// The repo said yes to (or nami.lock has) that makes `pkgname`, at `commit` when given.
    /// (Named like the package first: most are.)
    fn pinned_repo(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Option<Rc<Repo>>> {
        let mut repos = self.known.aur.clone();
        repos.sort_by_key(|(b, _, _)| b != pkgname);
        for (base, c, sha) in repos {
            if commit.is_some_and(|w| !w.eq_ignore_ascii_case(&c)) {
                continue;
            }
            // (One that isn't a package's: a git source the AUR's host serves too.)
            let r = match self.repo_at(&base, &c, sha.as_deref()) {
                Ok(r) => r,
                Err(_) if base != pkgname => continue,
                Err(e) => return Err(e),
            };
            if r.info.names().iter().any(|n| n == pkgname) {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    /// Whether everything `pkg` needs from outside is said yes to: its git sources' commits and
    /// the AUR packages it needs. Checked before anything is built.
    fn check_approved(&mut self, pkg: &Package) -> Result<()> {
        for s in &pkg.sources {
            if let Some((url, follows)) = srcinfo::git_source(&s.location)
                && !matches!(follows, srcinfo::GitRef::Commit(_))
                && self.known.git(&url).is_none()
            {
                return Err(self.not_approved(s.location.clone()));
            }
        }
        let index = self.index;
        let has = |a: &str| index.get(crate::build::split_output(index, a).0).is_ok_and(|p| crate::build::split_output(index, a).1.is_none_or(|o| p.outputs.contains_key(o)));
        let arch_pins = arch::pinned(&self.pins);
        for d in pkg.makedepends.iter().chain(&pkg.build_depends) {
            if let deps::Mapped::Elsewhere(name) = deps::map(d, &has)
                && !name.starts_with("lib32-")
                && !arch_pins.contains_key(&name)
                && self.pinned_repo(&name, None)?.is_none()
                && let Some(p) = aur_dep_name(self.store, &name)?
                && self.pinned_repo(&p, None)?.is_none()
            {
                return Err(self.not_approved(format!("{PREFIX}{p}")));
            }
        }
        Ok(())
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

    /// `pkgname`'s repo: at `commit` (the one said yes to), else at the one said yes to for
    /// its repo. Never one nobody said yes to.
    fn repo_for(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Rc<Repo>> {
        if let Some(r) = self.pinned_repo(pkgname, commit)? {
            return Ok(r);
        }
        let Some(commit) = commit else {
            return Err(self.not_approved(format!("{PREFIX}{pkgname}")));
        };
        let info = info(self.store, &[pkgname])?.into_iter().next().with_context(|| format!("the AUR has no package called {pkgname}"))?;
        self.repo_at(&info.package_base, commit, None)
    }

    fn make_inner(&mut self, pkgname: &str, commit: Option<&str>) -> Result<Made> {
        let repo = self.repo_for(pkgname, commit)?;
        let pkg = repo.info.package(pkgname)?;
        self.check_approved(&pkg)?;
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
        // Its sources, and what its build downloads, fetched once for either build. A refusal
        // or a fetch that fails is said as it is: Arch's build would use the same files.
        let sources = self.sources(&repo, &pkg, &what)?;
        let pre = self.prefetch(&repo, &pkg, &sources, &what)?;
        match self.make_nix(&repo, &pkg, pkgname, &what, &sources, &pre) {
            Ok(m) => Ok(m),
            // nixpkgs' libraries didn't build it: makepkg on Arch Linux, with Arch's.
            Err(e) if std::env::var_os("NAMI_AUR_NO_ARCH").is_none() => {
                let why = onarch::short_reason(&e);
                crate::say!("{what}: nixpkgs' libraries didn't build it: {why}");
                self.make_on_arch(&repo, &pkg, pkgname, &what, Some((&sources, &pre))).map_err(|arch| {
                    anyhow!("{what} didn't build with nixpkgs' libraries ({why}), nor with makepkg on Arch Linux ({}); nothing was installed", onarch::short_reason(&arch))
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Built in nami's sandbox, with nixpkgs' libraries.
    fn make_nix(&mut self, repo: &Repo, pkg: &Package, pkgname: &str, what: &str, sources: &[make::SrcFile], pre: &prefetch::Prefetched) -> Result<Made> {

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
        // A package of the same PKGBUILD it needs (a split package's -libs): built from the same
        // commit, and goes in with it.
        for s in siblings(pkg, &repo.info.names(), &self.stack) {
            crate::say!("{what} needs aur:{s}, from the same PKGBUILD: building it first");
            let m = self.make(&s, Some(&repo.commit))?;
            runtime.push(m.path.clone());
            libs.push(Dep { build: m.path.clone(), run: m.path, shown: format!("AUR {s}"), with: m.with });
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
        let pkgdir = make::makepkg(self.builder, self.index, &job_name, &version, &repo.path, sources, &build_inputs, &run_libs, &tool_inputs, pre).with_context(|| format!("{what}'s PKGBUILD didn't build; nothing was installed"))?;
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
                        // rsync://, scp:// and the like: makepkg downloads them; nami can't.
                        ensure!(
                            ["git", "svn", "hg", "bzr", "fossil"].contains(&vcs.as_str()),
                            "{what}'s PKGBUILD names {}: nami can't download {vcs}:// sources (it downloads http and https ones); nothing was installed",
                            s.location
                        );
                        bail!(
                            "{what} builds from {vcs} ({}), which nami can't pin to one version: nami pins git sources to a commit, not {vcs} ones (try the package without -git, or a -bin one)",
                            s.location
                        )
                    };
                    let git = self.git()?;
                    // The commit said yes to (or nami.lock's); a `#commit=` source is its own.
                    let (commit, want) = match (self.known.git(&url), &follows) {
                        (Some((c, sha)), _) => (c, sha),
                        (None, srcinfo::GitRef::Commit(c)) => (c.clone(), None),
                        (None, _) => return Err(self.not_approved(s.location.clone())),
                    };
                    let (path, commit) = vcs::fetch(self.store, &git, &url, &commit, &s.name, want.as_deref(), None).with_context(|| format!("{what}'s source {}", s.location))?;
                    crate::say!("{what}: {url} at commit {}", &commit[..12]);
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
                    ensure!(
                        !s.location.starts_with("ftp://"),
                        "{what}'s PKGBUILD names {}: nami can't download ftp:// sources (it downloads http and https ones); nothing was installed",
                        s.location
                    );
                    // Over plain http with no sum that can't be forged, the first fetch could be
                    // swapped on the way: the same address over https, else only what nami.lock has.
                    let https = s.location.strip_prefix("http://").map(|rest| format!("https://{rest}"));
                    let plain_first = https.is_some() && !s.strong_sum() && self.pin_of(&s.location).is_none();
                    let location = match &https {
                        Some(h) if plain_first => h.clone(),
                        _ => s.location.clone(),
                    };
                    let want = match &s.sha256 {
                        Some(h) => Some(h.clone()),
                        None => self.pin_of(&location),
                    };
                    let want_bytes = want.as_deref().map(sha256_bytes).transpose().with_context(|| format!("{what}'s source {}", s.location))?;
                    let fetched = crate::build::fetch_url(self.store, &location, &s.name, want_bytes.as_ref());
                    if plain_first && let Err(e) = &fetched {
                        bail!(
                            "{what}'s PKGBUILD fetches {} over plain http with no sha256sum, sha512sum or b2sum: anyone on the way could swap it, so nami fetches it over https, which didn't work ({}). Its maintainer can give an https address or a checksum; nothing was installed",
                            s.location,
                            onarch::short_reason(e)
                        );
                    }
                    let path = match fetched? {
                        crate::build::Fetched::Ok { path, .. } => path,
                        crate::build::Fetched::Mismatch { got } if s.sha256.is_some() => bail!("{} isn't the file {what}'s PKGBUILD names: its sha256 is {}, the PKGBUILD says {}; nothing was installed", s.location, hex(&got), want.unwrap_or_default()),
                        crate::build::Fetched::Mismatch { got } => bail!("{} changed since nami.lock recorded it: its sha256 is {}, the lock says {}; nothing was installed", location, hex(&got), want.unwrap_or_default()),
                    };
                    // Every other sum the PKGBUILD gives, from the file a block at a time.
                    let mut others: Vec<(&str, &str)> = [("b2", &s.b2), ("sha512", &s.sha512)].into_iter().filter_map(|(a, v)| v.as_deref().map(|h| (a, h))).collect();
                    others.extend(s.other.iter().map(|(a, h)| (*a, h.as_str())));
                    if let Some((algo, _)) = sums::mismatch(&self.store.phys(&path), &others)? {
                        bail!("{} isn't the file {what}'s PKGBUILD names (its {algo}sum differs); nothing was installed", s.location);
                    }
                    if !s.strong_sum() && want.is_none() {
                        let weak = if s.other.is_empty() { "" } else { " but md5 or sha1, which it matches" };
                        crate::say!("{what}: {} has no checksum in the PKGBUILD{weak}: nami.lock keeps the sha256 it has now", location);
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
                if !vcs::is_full_commit(&sub_commit) {
                    continue;
                }
                let path = match vcs::fetch(self.store, &git, &sub_url, &sub_commit, &name, want.as_deref(), None) {
                    Ok((p, _)) => p,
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
            deps::Mapped::Nix(attr) => {
                // A version nixpkgs' isn't (`foo>=2.0`): Arch's package, when its version is one.
                let have = index.get(crate::build::split_output(index, &attr).0).map(|p| crate::query::version_of(&p.name)).unwrap_or_default();
                if deps::nix_satisfies(dep, &have) {
                    return self.nix(&attr, tool).map(Some);
                }
                let name = srcinfo::dep_name(dep).to_string();
                let arch_version = match arch::pinned(&self.pins).get(&name) {
                    Some(d) => arch::parse_url(&d.url).and_then(|(n, f)| arch::version_in_filename(n, f)).map(str::to_string),
                    None => arch::lookup(self.store, &name).ok().flatten().and_then(|f| f.version().map(str::to_string)),
                };
                if let Some(v) = arch_version.as_deref().filter(|v| deps::satisfies(dep, v)) {
                    crate::say!("{what} needs {dep}, and nixpkgs' {attr} is {have}: Arch's {name} {v} instead");
                    if let Some(d) = self.arch(&name, what)? {
                        return Ok(Some(d).filter(|d| !d.build.is_empty() || !d.with.is_empty()));
                    }
                }
                let nixpkgs = format!("nixpkgs' {attr}");
                let mut found = vec![(nixpkgs.as_str(), have.as_str())];
                found.extend(arch_version.as_deref().map(|v| ("Arch", v)));
                bail!("{what} needs a version nami can't find: {}; nothing was installed", deps::unsatisfied(dep, &found))
            }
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
                // (Not Arch's when its version isn't one `foo>=2.0` takes: then the AUR's.)
                let arch_fits = deps::constraint(dep).is_none() || arch::lookup(self.store, &name)?.is_none_or(|f| f.version().is_none_or(|v| deps::satisfies(dep, v)));
                if arch_fits && let Some(d) = self.arch(&name, what)? {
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
                    Some(p) => self.aur_dep(&p.name.clone(), what).map(Some),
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
        let want = want.as_deref().map(sha256_bytes).transpose().context("nami.lock's archlinux-keyring")?;
        let fetched = match crate::build::fetch_url(self.store, &url, &file, want.as_ref())? {
            crate::build::Fetched::Ok { path, .. } => path,
            crate::build::Fetched::Mismatch { got } => bail!("{url} isn't the keyring nami.lock has (sha256 {})", hex(&got)),
        };
        let keys = Rc::new(arch::keyring_at(&file, &self.store.phys(&fetched))?);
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
        let (_, file) = arch::parse_url(url).with_context(|| format!("{url} isn't a package in archive.archlinux.org"))?;
        // Read from the file as it streams: a package of several GB isn't held in memory.
        let at = self.store.phys(&fetched.store_path);
        let pkginfo = arch::parse_pkginfo(&String::from_utf8_lossy(&arch::file_at(file, &at, ".PKGINFO")?.unwrap_or_default()));
        ensure!(pkginfo.name == name, "{url} is {}, not {name}", pkginfo.name);
        arch::check_pkginfo(url, &pkginfo)?;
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
        let result = arch::tar_reader_at(file, &at)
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

/// The packages of the same PKGBUILD (`names`) `pkg` needs at run time: not itself, nor one
/// being built further up (`stack`: one that needs it in turn).
fn siblings(pkg: &Package, names: &[String], stack: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in pkg.depends.iter().map(|d| srcinfo::dep_name(d).to_string()) {
        if n != pkg.pkgname && names.contains(&n) && !stack.contains(&n) && !out.contains(&n) {
            out.push(n);
        }
    }
    out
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
/// What it needs said yes to (`inputs`, nami.lock's) goes before `pins`; anything neither has
/// is refused (Unapproved), never fetched at its newest.
pub fn resolve(builder: &Builder, index: &Index, entry: &str, rev: Option<&str>, pins: &[Download], inputs: &[String]) -> Result<(Entry, String)> {
    let name = name_of(entry).with_context(|| format!("{entry}: an AUR package is aur:<its name>, as aur:yay"))?;
    let mut aur = Aur::approved(builder, index, pins.to_vec(), inputs);
    let made = aur.make(name, rev);
    // (Whatever the build said after: what wasn't said yes to is why.)
    if made.is_err() && !aur.unapproved.is_empty() {
        return Err(anyhow::Error::new(Unapproved(aur.unapproved)));
    }
    let made = made?;
    Ok((Entry { attr: format!("{PREFIX}{name}"), name: made.name, paths: vec![made.path] }, made.commit))
}

/// How a build asks about what wasn't said yes to.
pub struct Asking {
    pub terminal: bool,
    /// The file it goes into, as said.
    pub file: String,
    /// The command that says yes without a terminal (`nami install --yes`); none for a project.
    pub command: Option<String>,
}

impl Asking {
    pub fn here(file: &str, system: bool, project: bool) -> Asking {
        use std::io::IsTerminal;
        let terminal = !crate::errors::json() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
        let command = (!project).then(|| if system { "sudo nami install --yes".to_string() } else { "nami install --yes".to_string() });
        Asking { terminal, file: file.to_string(), command }
    }
}

/// `entry` built as nami.lock says yes to it (`locked`: its `rev` and `inputs`; `pins`: its
/// `downloads`). Anything not said yes to is shown with the rest and asked about, or refused
/// without a terminal with the command that says yes. Returns what was built, its commit and
/// what was said yes to.
pub fn resolve_asking(builder: &Builder, index: &Index, entry: &str, locked: Option<&crate::lock::Locked>, pins: &[Download], ask: &Asking) -> Result<(Entry, String, Vec<String>)> {
    let rev = locked.and_then(|l| l.rev.clone());
    let inputs = locked.map(|l| l.inputs.clone()).unwrap_or_default();
    match resolve(builder, index, entry, rev.as_deref(), pins, &inputs) {
        Ok((e, c)) => Ok((e, c, inputs)),
        Err(e) if is_unapproved(&e) => {
            let known = Known::of(pins, &inputs);
            let a = ask_about(builder.store(), Some(index), entry, rev.as_deref(), &known, ask)?;
            let (e, c) = resolve(builder, index, entry, Some(&a.top), pins, &a.inputs)?;
            Ok((e, c, a.inputs))
        }
        Err(e) => Err(e),
    }
}

/// Everything a yes to `entry` covers, shown; then asked (No by default), or refused without a
/// terminal with the command that says yes to exactly this.
fn ask_about(store: &Store, index: Option<&Index>, entry: &str, top: Option<&str>, known: &Known, ask: &Asking) -> Result<Approval> {
    let w = walk(store, index, entry, top, known)?;
    eprint!("{}", said_walk(&w, known, top, &ask.file, crate::style::err()));
    if !ask.terminal {
        let token = w.approval.token();
        let hint = match &ask.command {
            Some(cmd) => format!("Read what it does above, then: {cmd} {token}"),
            None => "Run it in a terminal to read what it does and say yes.".to_string(),
        };
        return Err(crate::errors::coded_hint(crate::errors::Code::NeedsInput, format!("{entry} needs a yes to what's above before it's built; nothing was changed"), hint));
    }
    if !yes(&format!("Build {} with these? [y/N] ", name_of(entry).unwrap_or(entry)))? {
        bail!("{entry} not built; nothing was changed");
    }
    Ok(w.approval)
}

fn yes(prompt: &str) -> Result<bool> {
    use std::io::Write;
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Installed AUR packages the AUR has another version of, for `nami upgrade --dry-run`:
/// (entry, its version here, the AUR's). Their upgrade asks first. None when the AUR can't be
/// reached.
pub fn updates(store: &Store, installed: &[Entry]) -> Vec<(String, String, String)> {
    let mine: Vec<(&Entry, &str)> = installed.iter().filter_map(|e| Some((e, name_of(&e.attr)?))).collect();
    if mine.is_empty() || here().is_err() {
        return Vec::new();
    }
    let names: Vec<&str> = mine.iter().map(|(_, n)| *n).collect();
    info(store, &names).map(|found| newer(&mine, &found)).unwrap_or_default()
}

/// Of `mine` (each with its AUR name), those whose built version isn't the AUR's.
fn newer(mine: &[(&Entry, &str)], found: &[Info]) -> Vec<(String, String, String)> {
    mine.iter()
        .filter_map(|(e, n)| {
            let i = found.iter().find(|i| i.name == *n)?;
            let have = e.name.strip_prefix(&format!("{}-", store_name(n)))?;
            (have != store_name(&i.version.replace(':', "_"))).then(|| (e.attr.clone(), have.to_string(), i.version.clone()))
        })
        .collect()
}

/// `nami upgrade` of an AUR package: its newest commits (its own, each AUR package it needs,
/// each git source's), shown with what changed and asked about before they're built. None: it
/// stays at nami.lock's (unchanged, a No, or no terminal: then said, with the command).
pub fn upgrade_asked(store: &Store, index: &Index, entry: &str, locked: Option<&crate::lock::Locked>, pins: &[Download], ask: &Asking) -> Result<Option<Approval>> {
    let Some(rev) = locked.and_then(|l| l.rev.clone()) else { return Ok(None) };
    let known = Known::of(pins, locked.map(|l| l.inputs.as_slice()).unwrap_or_default());
    let w = walk_from(store, Some(index), entry, None, &known, true)?;
    if w.approval.top.eq_ignore_ascii_case(&rev) && covered(&w.approval, &known) {
        return Ok(None);
    }
    eprint!("{}", said_walk(&w, &known, Some(&rev), &ask.file, crate::style::err()));
    let token = w.approval.token();
    let kept = format!("{entry} stays at commit {} as nami.lock has it", &rev[..12.min(rev.len())]);
    if !ask.terminal {
        match &ask.command {
            Some(cmd) => eprintln!("{kept}: its newer commits need a yes. Read what they do above, then: {cmd} {token}"),
            None => eprintln!("{kept}: its newer commits need a yes, in a terminal"),
        }
        return Ok(None);
    }
    if !yes(&format!("Build {} at these commits? [y/N] ", name_of(entry).unwrap_or(entry)))? {
        eprintln!("{kept}");
        return Ok(None);
    }
    Ok(Some(w.approval))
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

/// The question before an install: what it is, who made it, what it runs, what's left out,
/// and everything else a yes covers (each AUR package it needs, each git source, at their
/// commits). `known`: what nami.lock has already. Returns the text and what a yes says yes to.
pub fn question(store: &Store, index: Option<&Index>, entry: &str, commit: Option<&str>, known: &Known, file: &str, paint: crate::style::Paint) -> Result<(String, Approval)> {
    let w = walk(store, index, entry, commit, known)?;
    Ok((said_walk(&w, known, None, file, paint), w.approval))
}

/// The same, as `nami package show --json` says it (for Settings' question): its effects one
/// by one, at the commit that will be built.
pub fn shown(store: &Store, entry: &str, commit: Option<&str>, system: bool) -> Result<crate::community::Shown> {
    let index = Index::load(store).ok();
    let commit = commit.map(|c| c.split('-').next().unwrap_or(c));
    let w = walk(store, index.as_ref(), entry, commit, &Known::default())?;
    let mut s = shown_of(&w.info, &w.repo, &w.pkg, &w.commits, system);
    for d in &w.deps {
        s.effects.push(crate::effects::Effect::Source { address: format!("{}/packages/{}", site(), d.name), commit: d.commit.clone(), reviewed: false });
    }
    // What Install says yes to: this commit and the rest shown, no other.
    s.approved = Some(w.approval.token());
    Ok(s)
}

/// An AUR package it needs, as read for the question.
#[derive(Debug, Clone)]
pub struct Needed {
    pub name: String,
    pub base: String,
    pub version: String,
    pub maintainer: Option<String>,
    pub commit: String,
    /// Its git sources' commits, by location.
    pub commits: BTreeMap<String, String>,
}

/// An AUR package and everything a yes to it covers, read at their commits into a folder
/// that's gone after (whoever asks may not be able to add to the store).
pub struct Walked {
    pub info: Info,
    pub repo: Repo,
    pub pkg: Package,
    /// Its git sources' commits, by location.
    pub commits: BTreeMap<String, String>,
    /// The AUR packages it needs, each built first.
    pub deps: Vec<Needed>,
    pub approval: Approval,
    /// Per repo: how many commits since nami.lock's, and by whom.
    since: BTreeMap<String, (usize, Vec<String>)>,
    _tmp: Private,
}

struct Walker<'a> {
    store: &'a Store,
    git: PathBuf,
    tmp: Private,
    known: &'a Known,
    /// The newest commits, not nami.lock's (an upgrade).
    fresh: bool,
    inputs: Vec<String>,
    since: BTreeMap<String, (usize, Vec<String>)>,
    n: usize,
}

impl Walker<'_> {
    /// `pkgname` of `i`'s repo at `commit` (else nami.lock's, else its newest), checked on the
    /// repo's master; its git sources' commits (nami.lock's, else as they are now).
    fn read(&mut self, pkgname: &str, i: &Info, commit: Option<&str>) -> Result<(Repo, Package, BTreeMap<String, String>)> {
        self.n += 1;
        let home = self.tmp.path().join(self.n.to_string());
        fs::create_dir_all(&home)?;
        let base = i.package_base.clone();
        ensure!(srcinfo::valid_name(&base), "{pkgname}: {base:?} isn't an AUR repo");
        let old = self.known.aur_commit(&base);
        let at = commit.map(String::from).or_else(|| old.clone().filter(|_| !self.fresh));
        let (bare, commit) = vcs::clone_at(&self.git, &home, &repo_url(&base), at.as_deref(), Some("refs/heads/master")).with_context(|| format!("{base}'s AUR repo"))?;
        if let Some(old) = old.filter(|o| !o.eq_ignore_ascii_case(&commit)) {
            self.since.insert(base.clone(), vcs::authors_between(&self.git, &home, &bare, &old, &commit));
        }
        let dir = home.join("files");
        vcs::export_tree(&self.git, &home, &bare, &commit, &dir)?;
        let (info, pkgbuild) = read_repo(&base, &commit, &dir)?;
        let repo = Repo { commit, path: String::new(), dir, info, pkgbuild };
        let pkg = repo.info.package(pkgname)?;
        let mut commits = BTreeMap::new();
        for s in &pkg.sources {
            let Some((url, follows)) = srcinfo::git_source(&s.location) else { continue };
            // (A `#commit=` the PKGBUILD names is fixed by its own commit.)
            let c = match (&follows, self.known.git(&url).filter(|_| !self.fresh)) {
                (srcinfo::GitRef::Commit(c), _) => c.clone(),
                (_, Some((c, _))) => c,
                _ => vcs::resolve(self.store, Some(&self.git), &url, &follows).with_context(|| format!("looking up {}", s.location))?,
            };
            if !matches!(follows, srcinfo::GitRef::Commit(_)) {
                self.inputs.push(vcs::pinned_url(&url, &c));
            }
            commits.insert(s.location.clone(), c);
        }
        self.inputs.push(pinned_repo_url(&base, &repo.commit));
        if let Some(m) = &i.maintainer {
            self.inputs.push(format!("{MAINTAINER}{base}={m}"));
        }
        Ok((repo, pkg, commits))
    }
}

/// The AUR package a dependency is, when it's one: neither nixpkgs' (`has`) nor Arch's.
fn aur_dep_name(store: &Store, name: &str) -> Result<Option<String>> {
    if !srcinfo::valid_name(name) || arch::lookup(store, name)?.is_some() || !arch::providers(store, name).is_empty() {
        return Ok(None);
    }
    Ok(provider(store, name)?.map(|i| i.name))
}

/// The AUR packages `pkg` needs, as its build finds them.
fn aur_deps_of(store: &Store, index: Option<&Index>, pkg: &Package) -> Result<Vec<String>> {
    let has = |a: &str| index.is_some_and(|index| index.get(crate::build::split_output(index, a).0).is_ok_and(|p| crate::build::split_output(index, a).1.is_none_or(|o| p.outputs.contains_key(o))));
    let mut out = Vec::new();
    for d in pkg.makedepends.iter().chain(&pkg.build_depends) {
        if let deps::Mapped::Elsewhere(name) = deps::map(d, &has)
            && !name.starts_with("lib32-")
            && let Some(p) = aur_dep_name(store, &name)?
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    Ok(out)
}

/// `entry` at `top` (else its newest) and what it needs: AUR packages at nami.lock's commits
/// (`known`), else their newest.
fn walk(store: &Store, index: Option<&Index>, entry: &str, top: Option<&str>, known: &Known) -> Result<Walked> {
    walk_from(store, index, entry, top, known, false)
}

fn walk_from(store: &Store, index: Option<&Index>, entry: &str, top: Option<&str>, known: &Known, fresh: bool) -> Result<Walked> {
    here()?;
    let name = name_of(entry).with_context(|| format!("{entry}: an AUR package is aur:<its name>, as aur:yay"))?;
    ensure!(top.is_none_or(is_commit), "{top:?} isn't a commit");
    let i = info(store, &[name])?.into_iter().next().with_context(|| format!("the AUR has no package called {name}"))?;
    let mut w = Walker { store, git: reading_git(store, index)?, tmp: Private::new("aur-read")?, known, fresh, inputs: Vec::new(), since: BTreeMap::new(), n: 0 };
    let (repo, pkg, commits) = w.read(name, &i, top)?;
    let mut seen: BTreeSet<String> = repo.info.names().into_iter().collect();
    let mut queue: Vec<(String, usize)> = aur_deps_of(store, index, &pkg)?.into_iter().map(|d| (d, 1)).collect();
    let mut deps: Vec<Needed> = Vec::new();
    while !queue.is_empty() {
        let (d, depth) = queue.remove(0);
        if !seen.insert(d.clone()) {
            continue;
        }
        ensure!(depth < 12, "{entry}: AUR packages needing AUR packages {depth} deep; nami stops there");
        let di = info(store, &[&d])?.into_iter().next().with_context(|| format!("the AUR has no package called {d}"))?;
        let (r, p, c) = w.read(&d, &di, None)?;
        seen.extend(r.info.names());
        queue.extend(aur_deps_of(store, index, &p)?.into_iter().map(|n| (n, depth + 1)));
        deps.push(Needed { name: d, base: di.package_base.clone(), version: p.version(), maintainer: di.maintainer.clone(), commit: r.commit.clone(), commits: c });
    }
    let approval = Approval::new(entry, &repo.commit, std::mem::take(&mut w.inputs));
    Ok(Walked { info: i, repo, pkg, commits, deps, approval, since: w.since, _tmp: w.tmp })
}

/// The question's text: `said`, then each AUR package it needs, then what changed since
/// nami.lock (`known`; `old_top`: the commit nami.lock has it at).
fn said_walk(w: &Walked, known: &Known, old_top: Option<&str>, file: &str, p: crate::style::Paint) -> String {
    let mut out = said(&w.info, &w.repo, &w.pkg, &w.commits, "", p);
    if !w.deps.is_empty() {
        out += &format!("{}\n", p.bold("Also from the AUR, built first"));
        for d in &w.deps {
            let by = d.maintainer.as_deref().map(|m| format!("maintained by {m}")).unwrap_or_else(|| "with no maintainer".into());
            out += &format!("  aur:{} {} · {by} · commit {}, not reviewed by nami\n", d.name, d.version, &d.commit[..7]);
            for (loc, c) in &d.commits {
                out += &format!("    fetches {loc} with git at commit {}\n", &c[..c.len().min(12)]);
            }
        }
    }
    let changes = changes(w, known, old_top);
    if !changes.is_empty() {
        out += &format!("{}\n", p.bold("Changed since nami.lock"));
        for c in changes {
            out += &format!("  {c}\n");
        }
    }
    if !file.is_empty() {
        out += &format!("{}\n", p.dim(&format!("Goes into {file}")));
    }
    out
}

/// What moved since nami.lock: commits (with how many and by whom), maintainers, AUR packages
/// it needs now.
fn changes(w: &Walked, known: &Known, old_top: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let short = |c: &str| c[..c.len().min(7)].to_string();
    let had_any = old_top.is_some() || !known.aur.is_empty();
    let moved = |what: &str, base: &str, old: Option<String>, new: &str, out: &mut Vec<String>| match old {
        Some(o) if !o.eq_ignore_ascii_case(new) => {
            let by = match w.since.get(base) {
                Some((n, names)) if *n > 0 => format!(" ({}, by {})", crate::tell::count(*n, "commit", "commits"), names.join(", ")),
                _ => String::new(),
            };
            out.push(format!("{what}: commit {} → {}{by}", short(&o), short(new)));
        }
        None if had_any => out.push(format!("{what}: new, at commit {}", short(new))),
        _ => {}
    };
    let maintainer = |what: &str, base: &str, now: Option<&String>, out: &mut Vec<String>| {
        if let Some(old) = known.maintainers.get(base)
            && now != Some(old)
        {
            out.push(format!("{what}: maintainer {old} → {}", now.map(String::as_str).unwrap_or("none")));
        }
    };
    let base = &w.info.package_base;
    let top = old_top.map(String::from).or_else(|| known.aur_commit(base));
    moved(&format!("aur:{}", w.pkg.pkgname), base, top.clone(), &w.repo.commit, &mut out);
    maintainer(&format!("aur:{}", w.pkg.pkgname), base, w.info.maintainer.as_ref(), &mut out);
    for d in &w.deps {
        moved(&format!("aur:{}", d.name), &d.base, known.aur_commit(&d.base), &d.commit, &mut out);
        maintainer(&format!("aur:{}", d.name), &d.base, d.maintainer.as_ref(), &mut out);
    }
    for (loc, c) in w.commits.iter().chain(w.deps.iter().flat_map(|d| &d.commits)) {
        if let Some((url, _)) = srcinfo::git_source(loc)
            && let Some((old, _)) = known.git(&url)
            && !old.eq_ignore_ascii_case(c)
        {
            out.push(format!("{url}: commit {} → {}", &old[..12], &c[..c.len().min(12)]));
        }
    }
    out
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
                    (Some(_), Some(c)) => format!("fetches {} with git at commit {}, pinned in nami.lock", s.location, &c[..c.len().min(12)]),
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
                    (Some(f), Some(c)) => format!("  fetches {} with git at commit {} ({f} now; pinned in nami.lock)\n", s.location, &c[..c.len().min(12)]),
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
    out += "  if nixpkgs' libraries don't build it: builds it with makepkg on Arch Linux (from its archive), from the same sources and with no network, with Arch's packages as its libraries, which go in with it\n";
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
    fn an_update_is_another_version_in_the_aur() {
        let e = |attr: &str, name: &str| Entry { attr: attr.into(), name: name.into(), paths: Vec::new() };
        let (yay, zed, gone) = (e("aur:yay", "yay-12.3.5-1"), e("aur:zed-bin", "zed-bin-1_0.2-1"), e("aur:gone", "gone-1-1"));
        let mine = vec![(&yay, "yay"), (&zed, "zed-bin"), (&gone, "gone")];
        let info = |name: &str, version: &str| Info { name: name.into(), version: version.into(), ..Default::default() };
        // The same version (an epoch as the store writes it): nothing; another: from, to.
        assert_eq!(newer(&mine, &[info("yay", "12.3.5-1"), info("zed-bin", "1:0.2-1")]), Vec::<(String, String, String)>::new());
        assert_eq!(newer(&mine, &[info("yay", "12.4.0-1"), info("zed-bin", "1:0.2-1")]), [("aur:yay".to_string(), "12.3.5-1".to_string(), "12.4.0-1".to_string())]);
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
    fn a_yes_carries_what_it_covers() {
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        let d = "b".repeat(40);
        let g = "c".repeat(40);
        // Only its own repo: the commit alone, as before.
        let own = Approval::new("aur:yay", c, vec![pinned_repo_url("yay", c), format!("{MAINTAINER}yay=jguer")]);
        assert_eq!(own.token(), format!("aur:yay#approved={c}"));
        // With an AUR package and a git commit: a digest of them too, which binds them.
        let more = Approval::new("aur:yay", c, vec![pinned_repo_url("yay", c), pinned_repo_url("libfoo", &d), vcs::pinned_url("https://x.org/y.git", &g)]);
        let t = more.token();
        let (entry, a) = split_approved(&t);
        assert_eq!(entry, "aur:yay");
        let (commit, digest) = parse_approval(a.unwrap()).unwrap();
        assert_eq!((commit, digest.map(str::len)), (c, Some(16)));
        assert_eq!(name_of(&t), Some("yay"));
        let moved = Approval::new("aur:yay", c, vec![pinned_repo_url("yay", c), pinned_repo_url("libfoo", &"e".repeat(40)), vcs::pinned_url("https://x.org/y.git", &g)]);
        assert_ne!(moved.token(), t, "a dependency at another commit is another yes");
        // (Who maintains it is said, not bound.)
        let maintained = Approval::new("aur:yay", c, more.inputs.iter().cloned().chain([format!("{MAINTAINER}libfoo=bob")]).collect());
        assert_eq!(maintained.token(), t);
        assert_eq!(split_approved("aur:yay#approved=zz"), ("aur:yay#approved=zz", None));
        assert_eq!(split_approved(&format!("aur:yay#approved={c}-xyz")).1, None);
    }

    #[test]
    fn package_show_carries_the_yes_that_installs_it() {
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        let a = Approval::new("aur:yay", c, vec![pinned_repo_url("yay", c), pinned_repo_url("libfoo", &"d".repeat(40))]);
        let shown = crate::community::Shown { address: "aur:yay".into(), approved: Some(a.token()), ..Default::default() };
        let v = serde_json::to_value(&shown).unwrap();
        // As Settings reads it, then hands it to `nami install --yes`: the very commit and set.
        let token = v["approved"].as_str().unwrap();
        assert!(is_aur(token));
        let (entry, said) = split_approved(token);
        assert_eq!(entry, "aur:yay");
        assert_eq!(parse_approval(said.unwrap()).map(|(c, d)| (c, d.is_some())), Some((c, true)));
        let tmp = Private::new("aur-show-test").unwrap();
        let lock = tmp.path().join("nami.lock");
        pin_approved_with(&lock, entry, said.unwrap(), |_, _, _| Ok(a.clone())).unwrap();
        assert_eq!(crate::lock::load(&lock).unwrap().packages["aur:yay"].rev.as_deref(), Some(c));
        // Anything else's question says no yes of the AUR's.
        assert!(serde_json::to_value(crate::community::Shown::default()).unwrap().get("approved").is_none());
    }

    #[test]
    fn the_set_said_yes_to_goes_into_the_lock() {
        let tmp = Private::new("aur-lock-test").unwrap();
        let lock = tmp.path().join("nami.lock");
        let c = "a856562dc26bb1ea060e167983cd22ca6bcac9ec";
        let dep = "d".repeat(40);
        let a = Approval::new("aur:yay", c, vec![pinned_repo_url("yay", c), pinned_repo_url("libfoo", &dep)]);
        let token = a.token();
        let approved = split_approved(&token).1.unwrap().to_string();
        // Read again (another run): the same set, pinned; another one, refused.
        pin_approved_with(&lock, "aur:yay", &approved, |at, _, _| {
            assert_eq!(at, c);
            Ok(a.clone())
        })
        .unwrap();
        let l = crate::lock::load(&lock).unwrap();
        assert_eq!(l.packages["aur:yay"].rev.as_deref(), Some(c));
        assert_eq!(l.packages["aur:yay"].inputs, a.inputs);
        assert!(l.packages["aur:yay"].paths.is_empty());
        let moved = Approval::new("aur:other", c, vec![pinned_repo_url("other", c), pinned_repo_url("libfoo", &"e".repeat(40))]);
        let err = pin_approved_with(&lock, "aur:other", &approved, |_, _, _| Ok(moved.clone())).unwrap_err();
        assert!(format!("{err:#}").contains("needs other AUR packages or git commits than those said yes to"), "{err:#}");
        assert!(pin_approved_with(&lock, "aur:yay", "nope", |_, _, _| unreachable!()).is_err());
        // Said yes to in this run: not read again.
        let fresh = Approval::new("aur:zed", c, vec![pinned_repo_url("zed", c), pinned_repo_url("libbar", &dep)]);
        remember(&fresh);
        pin_approved_with(&lock, "aur:zed", split_approved(&fresh.token()).1.unwrap(), |_, _, _| unreachable!()).unwrap();
        assert_eq!(crate::lock::load(&lock).unwrap().packages["aur:zed"].inputs, fresh.inputs);
    }

    #[test]
    fn what_the_lock_has_said_yes_to() {
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let pins = vec![
            // An older lock's snapshot: read as its commit.
            Download { url: snapshot_url("yay", &a), sha256: "1".repeat(64) },
            Download { url: pinned_repo_url("libfoo", &b), sha256: "2".repeat(64) },
            Download { url: vcs::pinned_url("https://x.org/y.git", &b), sha256: "3".repeat(64) },
            Download { url: arch::url("libxss", "libxss-1.2.5-1-x86_64.pkg.tar.zst"), sha256: "4".repeat(64) },
        ];
        let k = Known::of(&pins, &[]);
        assert_eq!(k.aur_commit("yay"), Some(a.clone()));
        assert_eq!(k.aur, [("yay".to_string(), a.clone(), None), ("libfoo".to_string(), b.clone(), Some("2".repeat(64)))], "a snapshot's sha256 isn't a bundle's");
        assert_eq!(k.git("https://x.org/y.git"), Some((b.clone(), Some("3".repeat(64)))));
        // What was said yes to goes first (an upgrade's), keeping the sha256 where it's the same commit.
        let k = Known::of(&pins, &[pinned_repo_url("libfoo", &c), vcs::pinned_url("https://x.org/y.git", &b), format!("{MAINTAINER}libfoo=bob")]);
        assert_eq!(k.aur_commit("libfoo"), Some(c.clone()));
        assert_eq!(k.git("https://x.org/y.git"), Some((b.clone(), Some("3".repeat(64)))));
        assert_eq!(k.maintainers["libfoo"], "bob");
        let covers = Approval::new("aur:yay", &a, vec![pinned_repo_url("yay", &a), pinned_repo_url("libfoo", &c)]);
        assert!(covered(&covers, &k));
        let not = Approval::new("aur:yay", &a, vec![pinned_repo_url("yay", &a), pinned_repo_url("libfoo", &b)]);
        assert!(!covered(&not, &k));
        // A git source on the AUR's own host: a git commit too, not only a repo's.
        let k = Known::of(&[], &[vcs::pinned_url(&repo_url("upstream"), &c)]);
        assert_eq!(k.git(&repo_url("upstream")), Some((c.clone(), None)));
    }

    #[test]
    fn a_commit_matches_however_git_packed_it() {
        let c = "a".repeat(40);
        let pins = vec![Download { url: vcs::pinned_url("https://x.org/y.git", &c), sha256: "1".repeat(64) }, Download { url: snapshot_url("yay", &c), sha256: "2".repeat(64) }, Download { url: "https://x.org/a.tar.gz".into(), sha256: "3".repeat(64) }];
        assert!(pinned_in(&Download { url: vcs::pinned_url("https://x.org/y.git", &c), sha256: "9".repeat(64) }, &pins), "a bundle packed again");
        assert!(!pinned_in(&Download { url: vcs::pinned_url("https://x.org/y.git", &"b".repeat(40)), sha256: "1".repeat(64) }, &pins), "another commit");
        assert!(pinned_in(&Download { url: pinned_repo_url("yay", &c), sha256: "9".repeat(64) }, &pins), "an older lock's snapshot of that commit");
        assert!(!pinned_in(&Download { url: "https://x.org/a.tar.gz".into(), sha256: "9".repeat(64) }, &pins), "a file is its bytes");
        assert!(pinned_in(&pins[2], &pins));
    }

    #[test]
    fn a_provider_is_found_by_what_each_provides() {
        // The AUR's search by provides: no Provides in its answers (as on aur.archlinux.org).
        let search = r#"{"resultcount":3,"results":[{"Name":"jdk-git","PackageBase":"jdk-git","Version":"1","NumVotes":90},{"Name":"jdk21-bin","PackageBase":"jdk21-bin","Version":"21","NumVotes":40},{"Name":"jre-lite","PackageBase":"jre-lite","Version":"1","NumVotes":70}],"type":"search","version":5}"#;
        let found: Answer = serde_json::from_str(search).unwrap();
        assert!(pick_provider(found.results.clone(), "java-environment").is_none(), "nothing without what each provides");
        // Their info: what each provides. The most voted that isn't a -git one.
        let info = r#"{"resultcount":3,"results":[{"Name":"jdk-git","PackageBase":"jdk-git","Version":"1","NumVotes":90,"Provides":["java-environment=25","jdk"]},{"Name":"jdk21-bin","PackageBase":"jdk21-bin","Version":"21","NumVotes":40,"Provides":["java-environment=21"]},{"Name":"jre-lite","PackageBase":"jre-lite","Version":"1","NumVotes":70,"Provides":["java-runtime=21"]}],"type":"multiinfo","version":5}"#;
        let full: Answer = serde_json::from_str(info).unwrap();
        assert_eq!(pick_provider(full.results.clone(), "java-environment").map(|i| i.name), Some("jdk21-bin".into()));
        assert_eq!(pick_provider(full.results.clone(), "jdk").map(|i| i.name), Some("jdk-git".into()), "a -git one where it's the only one");
        assert_eq!(pick_provider(full.results, "nothing").map(|i| i.name), None);
    }

    #[test]
    fn a_split_packages_sibling_is_built_with_it() {
        let pkg = Package { pkgbase: "foo".into(), pkgname: "foo".into(), depends: vec!["foo-libs>=1".into(), "gtk3".into(), "foo".into(), "foo-libs".into()], ..Default::default() };
        let names = vec!["foo".to_string(), "foo-libs".to_string(), "foo-docs".to_string()];
        assert_eq!(siblings(&pkg, &names, &[]), ["foo-libs"]);
        assert!(siblings(&pkg, &names, &["foo-libs".to_string()]).is_empty(), "one that needs it in turn, further up");
    }

    #[test]
    fn the_question_lists_what_it_needs_and_what_moved() {
        let tmp = Private::new("aur-q2").unwrap();
        let (old, new, dep, g1, g2) = ("1".repeat(40), "2".repeat(40), "3".repeat(40), "4".repeat(40), "5".repeat(40));
        let text = "pkgbase = foo\n\tpkgver = 1.0\n\tpkgrel = 1\n\tarch = x86_64\n\tsource = git+https://x.org/foo.git#branch=main\n\tsha256sums = SKIP\npkgname = foo\n";
        let info = srcinfo::parse(text).unwrap();
        let pkg = info.package("foo").unwrap();
        let repo = Repo { commit: new.clone(), path: String::new(), dir: tmp.path().to_path_buf(), info, pkgbuild: "package() {\n}\n".into() };
        let i = Info { name: "foo".into(), package_base: "foo".into(), version: "1.0-1".into(), maintainer: Some("bob".into()), ..Default::default() };
        let w = Walked {
            info: i,
            repo,
            pkg,
            commits: BTreeMap::from([("git+https://x.org/foo.git#branch=main".to_string(), g2.clone())]),
            deps: vec![Needed { name: "libfoo".into(), base: "libfoo".into(), version: "2-1".into(), maintainer: None, commit: dep.clone(), commits: BTreeMap::new() }],
            approval: Approval::new("aur:foo", &new, vec![]),
            since: BTreeMap::from([("foo".to_string(), (2, vec!["mallory".to_string()]))]),
            _tmp: Private::new("aur-q3").unwrap(),
        };
        let known = Known::of(&[], &[pinned_repo_url("foo", &old), vcs::pinned_url("https://x.org/foo.git", &g1), format!("{MAINTAINER}foo=alice")]);
        let s = said_walk(&w, &known, Some(&old), "user.nami", crate::style::Paint(false));
        assert!(s.contains("Also from the AUR, built first\n  aur:libfoo 2-1 · with no maintainer · commit 3333333, not reviewed by nami\n"), "{s}");
        assert!(s.contains("Changed since nami.lock\n  aur:foo: commit 1111111 → 2222222 (2 commits, by mallory)\n  aur:foo: maintainer alice → bob\n  aur:libfoo: new, at commit 3333333\n"), "{s}");
        assert!(s.contains(&format!("  https://x.org/foo.git: commit {} → {}\n", &g1[..12], &g2[..12])), "{s}");
        assert!(s.ends_with("Goes into user.nami\n"), "{s}");
        // A first install: nothing moved.
        let s = said_walk(&w, &Known::default(), None, "", crate::style::Paint(false));
        assert!(!s.contains("Changed since"), "{s}");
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
        let s = said(&i, &repo, &pkg, &commits, "user.nami", crate::style::Paint(false));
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
        assert!(s.ends_with("Goes into user.nami\n"), "{s}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
