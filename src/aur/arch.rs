//! Arch Linux's own binary packages, for an AUR package's dependency nixpkgs has no match for:
//! the version Arch has now (archlinux.org's package search), taken from archive.archlinux.org,
//! where every version stays. The first fetch checks the package's signature against the Arch
//! Linux keyring (archlinux-keyring, itself from archive.archlinux.org over HTTPS); nami.lock
//! then keeps its address (the exact version) and sha256, and later fetches are held to that.

// (net.rs's error carries its response, as ureq's does: large, and fine.)
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;

use crate::store::Store;

pub const ARCHIVE: &str = "https://archive.archlinux.org/packages";
const SEARCH: &str = "https://archlinux.org/packages/search/json/";

/// A package in Arch's repositories now.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub filename: String,
    pub provides: Vec<String>,
    /// What it needs installed with it, by Arch's names.
    pub depends: Vec<String>,
}

impl Found {
    /// `[epoch:]pkgver-pkgrel`, from its file's name.
    pub fn version(&self) -> Option<&str> {
        version_in_filename(&self.name, &self.filename)
    }
}

/// The version a package file's name says: `libxss-1.2.5-1-x86_64.pkg.tar.zst` is 1.2.5-1.
pub fn version_in_filename<'a>(name: &str, filename: &'a str) -> Option<&'a str> {
    let rest = filename.strip_prefix(name)?.strip_prefix('-')?;
    let rest = rest.strip_suffix(".pkg.tar.zst").or_else(|| rest.strip_suffix(".pkg.tar.xz"))?;
    let (version, _arch) = rest.rsplit_once('-')?;
    (version.contains('-') && !version.starts_with('-')).then_some(version)
}

#[derive(Deserialize)]
struct Answer {
    results: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    pkgname: String,
    repo: String,
    arch: String,
    filename: String,
    #[serde(default)]
    provides: Vec<String>,
    #[serde(default)]
    depends: Vec<String>,
}

/// Arch's package called `name`, from its stable repositories (core, extra, multilib): from
/// their package lists (fetched once a day), else archlinux.org's package search.
pub fn lookup(store: &Store, name: &str) -> Result<Option<Found>> {
    ensure!(super::srcinfo::valid_name(name), "{name:?} isn't a package name");
    if let Some(db) = sync_db(store) {
        return Ok(db.packages.get(name).cloned());
    }
    // (Encoded: a + in libsigc++ is a space in a query.)
    let url = format!("{SEARCH}?name={}", super::query_value(name));
    let text = with_retries(|| store.http().get(&url).call(), &format!("asking archlinux.org about {name}"))?.into_string()?;
    let answer: Answer = serde_json::from_str(&text).with_context(|| format!("reading archlinux.org's answer about {name}"))?;
    Ok(pick(answer.results, name))
}

/// Arch's packages that provide `what`: a name (`libegl`, `ttf-font`) or a library's file
/// (`libdw.so.1`). Empty where Arch's package lists can't be had.
pub fn providers(store: &Store, what: &str) -> Vec<Found> {
    let Some(db) = sync_db(store) else { return Vec::new() };
    db.provided.get(what).into_iter().flatten().filter_map(|n| db.packages.get(n).cloned()).collect()
}

/// A request archlinux.org may answer "too many" (429) or a blink of the network: tried again,
/// a little later each time.
fn with_retries(call: impl Fn() -> std::result::Result<crate::net::Response, crate::net::Error>, what: &str) -> Result<crate::net::Response> {
    let mut tries = 0u64;
    loop {
        match call() {
            Err(crate::net::Error::Transport(_)) if tries < 3 => {}
            Err(crate::net::Error::Status(429 | 500..=599, _)) if tries < 5 => {}
            r => return r.with_context(|| what.to_string()),
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_secs(3 * tries * tries));
    }
}

// ---------- Arch's package lists ----------

/// The repositories nami takes Arch's packages from, in that order.
const REPOS: [&str; 3] = ["core", "extra", "multilib"];

/// core, extra and multilib's package lists, as pacman reads them.
#[derive(Debug, Default)]
pub struct SyncDb {
    pub packages: BTreeMap<String, Found>,
    /// What's provided (names, and libraries by their file, `libdw.so.1`) -> by which packages.
    pub provided: BTreeMap<String, Vec<String>>,
}

impl SyncDb {
    /// One package's `desc` from a repo's list.
    pub fn add_desc(&mut self, text: &str) {
        let mut fields: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut key = "";
        for line in text.lines() {
            let line = line.trim_end();
            if line.starts_with('%') && line.ends_with('%') && line.len() > 2 {
                key = line;
            } else if !line.is_empty() && !key.is_empty() {
                fields.entry(key).or_default().push(line);
            }
        }
        let one = |k: &str| fields.get(k).and_then(|v| v.first()).map(|s| s.to_string());
        let (Some(name), Some(filename)) = (one("%NAME%"), one("%FILENAME%")) else { return };
        let arch = one("%ARCH%").unwrap_or_default();
        if self.packages.contains_key(&name) || !["x86_64", "any"].contains(&arch.as_str()) || !valid_filename(&filename) || !super::srcinfo::valid_name(&name) {
            return;
        }
        let provides: Vec<String> = fields.get("%PROVIDES%").into_iter().flatten().map(|s| s.to_string()).collect();
        for p in &provides {
            let key = super::srcinfo::soname_of(p).unwrap_or_else(|| super::srcinfo::dep_name(p).to_string());
            let by = self.provided.entry(key).or_default();
            if !by.contains(&name) {
                by.push(name.clone());
            }
        }
        let depends: Vec<String> = fields.get("%DEPENDS%").into_iter().flatten().map(|s| s.to_string()).collect();
        self.packages.insert(name.clone(), Found { name, filename, provides, depends });
    }

    /// A repo's list: a tar (gzip'd or zstd'd) of `<name>-<version>/desc` files.
    pub fn add_repo(&mut self, data: &[u8]) -> Result<()> {
        let reader: Box<dyn Read + '_> = if data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            Box::new(zstd::stream::read::Decoder::new(data)?)
        } else if data.starts_with(&[0x1f, 0x8b]) {
            Box::new(flate2::read::GzDecoder::new(data))
        } else if data.starts_with(&[0xfd, b'7', b'z', b'X', b'Z']) {
            Box::new(liblzma::read::XzDecoder::new(data))
        } else {
            Box::new(data)
        };
        crate::deb::each_entry(reader, |e, r| {
            if e.path.ends_with("/desc") {
                let mut text = String::new();
                r.take(1 << 20).read_to_string(&mut text)?;
                self.add_desc(&text);
            }
            Ok(())
        })
    }
}

/// Arch's package lists, from nami's cache when fetched today, else archive.archlinux.org's
/// newest. None when they can't be had (then archlinux.org is asked package by package).
pub fn sync_db(store: &Store) -> Option<&'static SyncDb> {
    static DB: std::sync::OnceLock<Option<SyncDb>> = std::sync::OnceLock::new();
    DB.get_or_init(|| match load_sync_db(store) {
        Ok(db) => Some(db),
        Err(e) => {
            crate::say!("Arch's package lists: {e:#}; asking archlinux.org package by package");
            None
        }
    })
    .as_ref()
}

static CACHED_LISTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Take Arch's package lists as nami's cache has them, whatever their age: for a run whose
/// nami.lock pins every Arch package (`--locked`, offline), where fresher lists change nothing.
#[allow(dead_code)] // (for apply --locked, which calls it before any AUR package is made)
pub fn use_cached_lists() {
    CACHED_LISTS.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn load_sync_db(store: &Store) -> Result<SyncDb> {
    let dir = store.cache_dir().join("arch-db");
    fs::create_dir_all(&dir)?;
    let mut db = SyncDb::default();
    let cached_only = CACHED_LISTS.load(std::sync::atomic::Ordering::Relaxed);
    for repo in REPOS {
        let file = dir.join(format!("{repo}.db"));
        let age = fs::metadata(&file).and_then(|m| m.modified()).ok().map(|t| t.elapsed().unwrap_or_default());
        let fresh = age.is_some_and(|a| cached_only || a < std::time::Duration::from_secs(24 * 3600));
        if !fresh {
            let url = format!("https://archive.archlinux.org/repos/last/{repo}/os/x86_64/{repo}.db");
            // With a copy to fall back on, one try: offline, a run isn't held up by retries.
            let fetched = (|| -> Result<()> {
                let response = match age {
                    Some(_) => store.http().get(&url).call().with_context(|| format!("fetching {url}"))?,
                    None => with_retries(|| store.http().get(&url).call(), &format!("fetching {url}"))?,
                };
                let mut data = Vec::new();
                response.into_reader().take(256 << 20).read_to_end(&mut data)?;
                let tmp = dir.join(format!(".{repo}.db-{}", std::process::id()));
                fs::write(&tmp, &data)?;
                fs::rename(&tmp, &file)?;
                Ok(())
            })();
            match (fetched, age) {
                (Ok(()), _) => {}
                (Err(e), Some(age)) => crate::say!("Arch's {repo} package list: {}; using the one from {} days ago", super::onarch::short_reason(&e), age.as_secs() / 86400),
                (Err(e), None) => return Err(e),
            }
        }
        db.add_repo(&fs::read(&file)?).with_context(|| format!("reading Arch's {repo} package list"))?;
    }
    ensure!(!db.packages.is_empty(), "they list no packages");
    Ok(db)
}

fn pick(rows: Vec<Row>, name: &str) -> Option<Found> {
    rows.into_iter()
        .filter(|r| r.pkgname == name && ["core", "extra", "multilib"].contains(&r.repo.as_str()) && ["x86_64", "any"].contains(&r.arch.as_str()))
        .find(|r| valid_filename(&r.filename))
        .map(|r| Found { name: r.pkgname, filename: r.filename, provides: r.provides, depends: r.depends })
}

fn valid_filename(f: &str) -> bool {
    (f.ends_with(".pkg.tar.zst") || f.ends_with(".pkg.tar.xz")) && !f.contains('/') && f.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._+-:".contains(&b))
}

/// Where archive.archlinux.org keeps a package file, for good.
pub fn url(name: &str, filename: &str) -> String {
    format!("{ARCHIVE}/{}/{name}/{filename}", &name[..1])
}

/// (name, file name) of an archive.archlinux.org address `url` made.
pub fn parse_url(u: &str) -> Option<(&str, &str)> {
    let rest = u.strip_prefix(ARCHIVE)?.strip_prefix('/')?;
    let mut parts = rest.split('/');
    let (first, name, file) = (parts.next()?, parts.next()?, parts.next()?);
    (parts.next().is_none() && name.starts_with(first) && first.len() == 1 && valid_filename(file) && file.starts_with(&format!("{name}-"))).then_some((name, file))
}

/// A package's .PKGINFO.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PkgInfo {
    pub name: String,
    pub version: String,
    pub depends: Vec<String>,
    /// `name: what for`, as a PKGBUILD's optdepends.
    pub optdepends: Vec<String>,
    pub provides: Vec<String>,
}

pub fn parse_pkginfo(text: &str) -> PkgInfo {
    let mut out = PkgInfo::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(" = ") else { continue };
        let v = v.trim().to_string();
        match k.trim() {
            "pkgname" => out.name = v,
            "pkgver" => out.version = v,
            "depend" => out.depends.push(v),
            "optdepend" => out.optdepends.push(v),
            "provides" => out.provides.push(v),
            _ => {}
        }
    }
    out
}

/// That a package's .PKGINFO is the package its address names: its name and its version.
pub fn check_pkginfo(address: &str, info: &PkgInfo) -> Result<()> {
    let (name, file) = parse_url(address).with_context(|| format!("{address} isn't a package in archive.archlinux.org"))?;
    ensure!(info.name == name, "{address} is {}, not {name}", info.name);
    let want = version_in_filename(name, file).with_context(|| format!("{file} names no version"))?;
    ensure!(info.version == want, "{address} is {name} {}, not {want}: it wasn't used", info.version);
    Ok(())
}

/// A package file's reader of its tar, by its name.
pub fn tar_reader<'a>(file: &str, data: &'a [u8]) -> Result<Box<dyn Read + 'a>> {
    decompress(file, data)
}

/// The same, read from the package file at `path` a block at a time: a package of several
/// GB isn't held in memory.
pub fn tar_reader_at(file: &str, path: &std::path::Path) -> Result<Box<dyn Read>> {
    decompress(file, std::io::BufReader::new(fs::File::open(path).with_context(|| format!("opening {}", path.display()))?))
}

fn decompress<'a>(file: &str, r: impl std::io::BufRead + 'a) -> Result<Box<dyn Read + 'a>> {
    Ok(if file.ends_with(".zst") {
        Box::new(zstd::stream::read::Decoder::with_buffer(r)?)
    } else if file.ends_with(".xz") {
        Box::new(liblzma::bufread::XzDecoder::new_multi_decoder(r))
    } else {
        bail!("{file}: nami opens .pkg.tar.zst and .pkg.tar.xz")
    })
}

/// One file of a package, by its path in it.
pub fn file_in(file: &str, data: &[u8], path: &str) -> Result<Option<Vec<u8>>> {
    file_from(tar_reader(file, data)?, path)
}

/// One file of the package file at `at`, by its path in it, read as it streams by.
pub fn file_at(file: &str, at: &std::path::Path, path: &str) -> Result<Option<Vec<u8>>> {
    file_from(tar_reader_at(file, at)?, path)
}

fn file_from(r: Box<dyn Read + '_>, path: &str) -> Result<Option<Vec<u8>>> {
    let mut out = None;
    crate::deb::each_entry(r, |e, r| {
        if e.path == path && out.is_none() {
            let mut buf = Vec::new();
            r.take(64 << 20).read_to_end(&mut buf)?;
            out = Some(buf);
        }
        Ok(())
    })?;
    Ok(out)
}

/// How many of Arch's master keys must certify a packager's key, as pacman-key sets gpg up
/// (archlinux-trusted gives them marginal trust; three marginals make a key valid).
const MASTERS_NEEDED: usize = 3;

/// The Arch Linux keyring's keys that may sign packages, as pacman trusts them: the master
/// keys archlinux-trusted lists, and the packager keys three of them certify; none that
/// archlinux-revoked lists. archlinux.gpg alone vouches for nothing: any key could be in it.
pub fn keyring_keys(gpg: &[u8], revoked: &str, trusted: &str) -> Result<Vec<crate::openpgp::Key>> {
    let gone: Vec<String> = revoked.split_whitespace().map(|f| f.to_uppercase()).collect();
    // `FINGERPRINT:4:` lines.
    let masters: Vec<String> = trusted.lines().filter_map(|l| l.split(':').next()).map(|f| f.trim().to_uppercase()).filter(|f| f.len() == 40 && !gone.contains(f)).collect();
    let keys = crate::openpgp::keys(gpg).context("reading the Arch Linux keyring")?;
    let master_keys: Vec<crate::openpgp::Key> = keys.iter().filter(|k| k.primary.is_none() && masters.contains(&k.fingerprint) && k.revoked.is_none()).cloned().collect();
    let certified = crate::openpgp::certifications(gpg, &master_keys).context("reading the Arch Linux keyring's certifications")?;
    let valid = |fp: &str| !gone.iter().any(|g| g == fp) && (masters.iter().any(|m| m == fp) || certified.get(fp).is_some_and(|by| by.len() >= MASTERS_NEEDED));
    // A subkey is its primary's: valid when that is, and not revoked itself.
    Ok(keys
        .into_iter()
        .filter(|k| match &k.primary {
            Some(p) => valid(&p.to_uppercase()) && !gone.contains(&k.fingerprint.to_uppercase()),
            None => valid(&k.fingerprint.to_uppercase()),
        })
        .collect())
}

/// The keys of archlinux-keyring's package file at `at`, as keyring_keys takes them.
pub fn keyring_at(file: &str, at: &std::path::Path) -> Result<Vec<crate::openpgp::Key>> {
    let dir = "usr/share/pacman/keyrings";
    let mut parts: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
    crate::deb::each_entry(tar_reader_at(file, at)?, |e, r| {
        for name in ["archlinux.gpg", "archlinux-revoked", "archlinux-trusted"] {
            if e.path == format!("{dir}/{name}") {
                let mut buf = Vec::new();
                r.take(64 << 20).read_to_end(&mut buf)?;
                parts.insert(name, buf);
            }
        }
        Ok(())
    })?;
    let gpg = parts.get("archlinux.gpg").context("archlinux-keyring has no archlinux.gpg")?;
    let trusted = parts.get("archlinux-trusted").context("archlinux-keyring has no archlinux-trusted")?;
    let revoked = parts.get("archlinux-revoked").cloned().unwrap_or_default();
    keyring_keys(gpg, &String::from_utf8_lossy(&revoked), &String::from_utf8_lossy(trusted))
}

/// Fetched packages by address: where each is in the store, and its sha256.
pub struct Fetched {
    pub store_path: String,
    pub signed_by: Option<String>,
}

/// The package at `address` in the store, held to `want` when nami.lock has it; otherwise its
/// signature is checked with `keyring` (fetched when first needed).
pub fn fetch(store: &Store, address: &str, want: Option<&str>, keyring: &mut dyn FnMut() -> Result<std::rc::Rc<Vec<crate::openpgp::Key>>>) -> Result<Fetched> {
    let (_, file) = parse_url(address).with_context(|| format!("{address} isn't a package in archive.archlinux.org"))?;
    let want_bytes = want.map(hex32).transpose()?;
    let got = match crate::build::fetch_url(store, address, file, want_bytes.as_ref())? {
        crate::build::Fetched::Ok { path, .. } => (path, ()),
        crate::build::Fetched::Mismatch { got } => bail!(
            "{address} isn't the file nami.lock has (its sha256 is {}, the lock says {}): it was changed, so it wasn't used",
            super::hex(&got),
            want.unwrap_or_default()
        ),
    };
    let signed_by = if want.is_some() {
        None
    } else {
        let sig_url = format!("{address}.sig");
        let mut sig = Vec::new();
        with_retries(|| store.http().get(&sig_url).call(), &format!("fetching {sig_url}"))?.into_reader().take(1 << 16).read_to_end(&mut sig)?;
        let keys = keyring()?;
        let by = crate::openpgp::verify_detached_file(&keys, &store.phys(&got.0), &sig).map_err(|e| anyhow::anyhow!("{file}'s signature isn't good: {e:#}; it wasn't used"))?;
        Some(by)
    };
    Ok(Fetched { store_path: got.0, signed_by })
}

fn hex32(h: &str) -> Result<[u8; 32]> {
    ensure!(crate::keep::is_sha256(h), "{h:?} isn't a sha256");
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16)?;
    }
    Ok(out)
}

/// What packages provide, by name: `libcurl.so=4-64` is `libcurl.so.4`'s.
pub fn provides_library(provides: &[String], soname: &str) -> bool {
    provides.iter().any(|p| super::srcinfo::soname_of(p).as_deref() == Some(soname))
}

/// A map of a lock's archive addresses by package name.
pub fn pinned(downloads: &[crate::lock::Download]) -> BTreeMap<String, crate::lock::Download> {
    downloads.iter().filter_map(|d| parse_url(&d.url).map(|(n, _)| (n.to_string(), d.clone()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_file_names_and_pkginfo() {
        assert_eq!(version_in_filename("libxss", "libxss-1.2.5-1-x86_64.pkg.tar.zst"), Some("1.2.5-1"));
        assert_eq!(version_in_filename("go", "go-2:1.26.0-1-x86_64.pkg.tar.zst"), Some("2:1.26.0-1"));
        assert_eq!(version_in_filename("mailcap", "mailcap-2.1-1-any.pkg.tar.xz"), Some("2.1-1"));
        assert_eq!(version_in_filename("lib", "libxss-1.2.5-1-x86_64.pkg.tar.zst"), None, "another package's");
        assert_eq!(version_in_filename("libxss", "libxss-1-x86_64.pkg.tar.zst"), None, "no pkgrel");
        let f = Found { name: "go".into(), filename: "go-2:1.26.0-1-x86_64.pkg.tar.zst".into(), provides: vec![], depends: vec![] };
        assert_eq!(f.version(), Some("2:1.26.0-1"));
        let u = url("libxss", "libxss-1.2.5-1-x86_64.pkg.tar.zst");
        let info = |v: &str| PkgInfo { name: "libxss".into(), version: v.into(), ..Default::default() };
        assert!(check_pkginfo(&u, &info("1.2.5-1")).is_ok());
        let e = check_pkginfo(&u, &info("1.2.4-1")).unwrap_err();
        assert!(e.to_string().contains("is libxss 1.2.4-1, not 1.2.5-1"), "{e}");
        assert!(check_pkginfo(&u, &PkgInfo { name: "evil".into(), version: "1.2.5-1".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn a_package_file_is_read_as_it_streams() {
        let tar = crate::deb::tests::tar(&[(".PKGINFO", b'0', b"pkgname = x\npkgver = 1-1\n", 0o644), ("usr/bin/x", b'0', b"#!/bin/sh\n", 0o755)]);
        let dir = std::env::temp_dir().join(format!("nami-arch-stream-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let zst = dir.join("x-1-1-x86_64.pkg.tar.zst");
        fs::write(&zst, zstd::encode_all(&tar[..], 3).unwrap()).unwrap();
        let info = parse_pkginfo(&String::from_utf8(file_at("x-1-1-x86_64.pkg.tar.zst", &zst, ".PKGINFO").unwrap().unwrap()).unwrap());
        assert_eq!((info.name.as_str(), info.version.as_str()), ("x", "1-1"));
        assert_eq!(file_at("x-1-1-x86_64.pkg.tar.zst", &zst, "usr/bin/x").unwrap().unwrap(), b"#!/bin/sh\n");
        assert_eq!(file_at("x-1-1-x86_64.pkg.tar.zst", &zst, "nothing").unwrap(), None);
        let mut xz = Vec::new();
        liblzma::read::XzEncoder::new(&tar[..], 6).read_to_end(&mut xz).unwrap();
        let xzf = dir.join("x-1-1-x86_64.pkg.tar.xz");
        fs::write(&xzf, &xz).unwrap();
        assert!(file_at("x-1-1-x86_64.pkg.tar.xz", &xzf, ".PKGINFO").unwrap().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The real archlinux-keyring, when NAMI_TEST_ARCH_KEYRING names its package file: every
    /// packager key that signs is one three master keys certify.
    #[test]
    fn the_real_arch_keyring() {
        let Some(path) = std::env::var_os("NAMI_TEST_ARCH_KEYRING") else { return };
        let path = std::path::PathBuf::from(path);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let keys = keyring_at(&name, &path).unwrap();
        let all = {
            let gpg = file_at(&name, &path, "usr/share/pacman/keyrings/archlinux.gpg").unwrap().unwrap();
            crate::openpgp::keys(&gpg).unwrap()
        };
        let primaries = |ks: &[crate::openpgp::Key]| ks.iter().filter(|k| k.primary.is_none()).count();
        eprintln!("{} of {} primary keys trusted", primaries(&keys), primaries(&all));
        assert!(primaries(&keys) > 20 && primaries(&keys) < primaries(&all));
        // NAMI_TEST_ARCH_SIGNERS: the keys real packages' signatures name, each one trusted.
        for fp in std::env::var("NAMI_TEST_ARCH_SIGNERS").unwrap_or_default().split_whitespace() {
            assert!(keys.iter().any(|k| k.fingerprint.ends_with(fp)), "{fp} isn't trusted");
        }
        // NAMI_TEST_ARCH_PACKAGE: a package file with its .sig beside it, which verifies.
        if let Some(pkg) = std::env::var_os("NAMI_TEST_ARCH_PACKAGE") {
            let sig = fs::read(format!("{}.sig", pkg.to_string_lossy())).unwrap();
            eprintln!("signed by {}", crate::openpgp::verify_detached_file(&keys, std::path::Path::new(&pkg), &sig).unwrap());
        }
    }

    #[test]
    fn addresses_and_package_info() {
        let u = url("libxss", "libxss-1.2.5-1-x86_64.pkg.tar.zst");
        assert_eq!(u, "https://archive.archlinux.org/packages/l/libxss/libxss-1.2.5-1-x86_64.pkg.tar.zst");
        assert_eq!(parse_url(&u), Some(("libxss", "libxss-1.2.5-1-x86_64.pkg.tar.zst")));
        assert_eq!(parse_url("https://archive.archlinux.org/packages/l/libxss/../x-1-1-x86_64.pkg.tar.zst"), None);
        assert_eq!(parse_url("https://example.org/l/libxss/libxss-1-1-x86_64.pkg.tar.zst"), None);
        let rows = vec![
            Row { pkgname: "libxss".into(), repo: "extra-testing".into(), arch: "x86_64".into(), filename: "libxss-1.3-1-x86_64.pkg.tar.zst".into(), provides: vec![], depends: vec![] },
            Row { pkgname: "libxss".into(), repo: "extra".into(), arch: "x86_64".into(), filename: "libxss-1.2.5-1-x86_64.pkg.tar.zst".into(), provides: vec!["libXss.so=1-64".into()], depends: vec!["libx11".into()] },
        ];
        let f = pick(rows, "libxss").unwrap();
        assert_eq!(f.filename, "libxss-1.2.5-1-x86_64.pkg.tar.zst", "not from testing");
        assert!(provides_library(&f.provides, "libXss.so.1"));
        let info = parse_pkginfo("# Generated by makepkg\npkgname = libxss\npkgver = 1.2.5-1\ndepend = glibc\ndepend = libx11\nprovides = libXss.so=1-64\n");
        assert_eq!((info.name.as_str(), info.version.as_str()), ("libxss", "1.2.5-1"));
        assert_eq!(info.depends, ["glibc", "libx11"]);
        let lock = vec![crate::lock::Download { url: u.clone(), sha256: "a".repeat(64) }, crate::lock::Download { url: "https://x/y.tar.gz".into(), sha256: "b".repeat(64) }];
        assert_eq!(pinned(&lock).keys().collect::<Vec<_>>(), ["libxss"]);
    }

    #[test]
    fn arch_package_lists_by_name_and_by_what_they_provide() {
        let desc = |name: &str, file: &str, arch: &str, provides: &[&str]| {
            format!("%FILENAME%\n{file}\n\n%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%ARCH%\n{arch}\n\n%PROVIDES%\n{}\n\n%DEPENDS%\nglibc\n", provides.join("\n"))
        };
        // A repo's list as pacman fetches it: a gzip'd tar of <name>-<version>/desc.
        let mut tar = Vec::new();
        for (name, d) in [
            ("libelf-0.197-1", desc("libelf", "libelf-0.197-1-x86_64.pkg.tar.zst", "x86_64", &["libdw.so=1-64", "libelf.so=1-64"])),
            ("libglvnd-1.7-1", desc("libglvnd", "libglvnd-1.7-1-x86_64.pkg.tar.zst", "x86_64", &["libgl", "libegl", "libgles"])),
            ("mailcap-2.1-1", desc("mailcap", "mailcap-2.1-1-any.pkg.tar.zst", "any", &["mime-types"])),
            ("lib32-x-1-1", desc("lib32-x", "lib32-x-1-1-i686.pkg.tar.zst", "i686", &["x"])),
        ] {
            let mut h = [0u8; 512];
            let path = format!("{name}/desc");
            h[..path.len()].copy_from_slice(path.as_bytes());
            h[100..107].copy_from_slice(b"0000644");
            h[124..135].copy_from_slice(format!("{:011o}", d.len()).as_bytes());
            h[156] = b'0';
            h[257..262].copy_from_slice(b"ustar");
            h[148..156].copy_from_slice(b"        ");
            let sum: u32 = h.iter().map(|b| *b as u32).sum();
            h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
            tar.extend_from_slice(&h);
            tar.extend_from_slice(d.as_bytes());
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        let mut db = SyncDb::default();
        db.add_repo(&gz.finish().unwrap()).unwrap();
        assert_eq!(db.packages.keys().collect::<Vec<_>>(), ["libelf", "libglvnd", "mailcap"], "not another computer's");
        assert_eq!(db.packages["mailcap"].filename, "mailcap-2.1-1-any.pkg.tar.zst");
        assert_eq!(db.provided["libdw.so.1"], ["libelf"], "a library, by its file");
        assert_eq!(db.provided["libegl"], ["libglvnd"]);
        assert_eq!(db.provided["mime-types"], ["mailcap"]);
    }
}
