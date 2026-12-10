//! Signed catalogs. Whoever controls the catalog chooses what `nami install
//! firefox` means, so machines only accept one signed by a key they trust.
//! The signature covers the index file; the index carries the sha256 of
//! every build definition and app icon, so one signature vouches for those too.
//!
//! The same kind of signature vouches for nami itself (a release's
//! SHA256SUMS), but not by the same keys: a catalog is checked with
//! `CatalogKeys`, a release with `ReleaseKeys`, and nami's own catalog keys
//! (packaging/catalog-keys, which GitHub's runners sign catalogs with) are in
//! the first alone. A key `nami update --trust` adds is a catalog's, never a
//! release's: releases are checked with nami's release keys, built in, and
//! those in root's release-keys file, which only nami's installer writes.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::store::{write_atomic, Store};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_raw(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

fn message(data: &[u8]) -> Vec<u8> {
    format!("tray-catalog-v1:{}", sha256_hex(data)).into_bytes()
}

fn keys_file(store: &Store) -> PathBuf {
    crate::layout::catalog_keys(&store.var_dir())
}

/// The keys this computer's catalog-keys.json lists: the installer's and
/// `nami update --trust`'s. For catalogs alone (`CatalogKeys`).
fn file_keys(store: &Store) -> Vec<String> {
    fs::read(keys_file(store)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// Keys nami's releases may be signed with besides its own: one per line
/// (name:base64), written by nami's installer (setup.sh) as root.
pub const RELEASE_KEYS_FILE: &str = "release-keys";

/// The release-keys file's keys, when it's root's (or this nami's) alone: one
/// others may write in counts for nothing.
fn release_file_keys(store: &Store) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    let path = crate::layout::release_keys(&store.var_dir());
    // SAFETY: geteuid can't fail.
    let me = unsafe { libc::geteuid() };
    match path.symlink_metadata() {
        Ok(m) if m.is_file() && (m.uid() == 0 || m.uid() == me) && m.mode() & 0o022 == 0 => listed(&fs::read_to_string(&path).unwrap_or_default()),
        _ => Vec::new(),
    }
}

/// Keys that vouch for a catalog (its index, its JSON, its version histories):
/// this computer's, and nami's own catalog keys, built in.
#[derive(Clone, Debug)]
pub struct CatalogKeys(Vec<String>);

/// Keys that vouch for nami itself (a release's SHA256SUMS: `nami
/// self-update`, the daily update): nami's release keys and the release-keys
/// file's, never catalog-keys.json's (`nami update --trust` writes those),
/// and never one of nami's catalog keys. Whoever has a catalog key (GitHub's
/// runners do), or could add one, can't make a nami that computers take.
#[derive(Clone, Debug)]
pub struct ReleaseKeys(Vec<String>);

impl CatalogKeys {
    pub fn of(store: &Store) -> Self {
        Self::with(file_keys(store), &catalog_only())
    }

    /// Only nami's own catalog keys: what a nami trusts for a catalog before
    /// anything is added (`nami catalog verify`).
    pub fn built_in() -> Self {
        Self::with(Vec::new(), &catalog_only())
    }

    /// Exactly these (`nami catalog verify --key`).
    pub fn only(keys: Vec<String>) -> Self {
        CatalogKeys(keys)
    }

    fn with(mut keys: Vec<String>, built_in: &[String]) -> Self {
        for k in built_in {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        CatalogKeys(keys)
    }

    /// The name of the key that signed `data` (`sig_text`: its .sig file).
    pub fn verify(&self, data: &[u8], sig_text: &str) -> Result<String> {
        check(&sha256_hex(data), sig_text, &self.0)
    }

    pub fn verify_sha256(&self, sha256: &str, sig_text: &str) -> Result<String> {
        check(sha256, sig_text, &self.0)
    }

    pub fn signer_words(&self, name: &str) -> String {
        signer_words(name, &self.0)
    }
}

impl ReleaseKeys {
    pub fn of(store: &Store) -> Self {
        let mut keys = listed(OWN_KEYS);
        for k in release_file_keys(store) {
            if key_bytes(&k).is_some() && !keys.contains(&k) {
                keys.push(k);
            }
        }
        Self::without(keys, &catalog_only())
    }

    /// `keys`, but none of `catalog_only`, by the key itself (whatever it's called).
    fn without(keys: Vec<String>, catalog_only: &[String]) -> Self {
        let only: Vec<[u8; 32]> = catalog_only.iter().filter_map(|k| key_bytes(k)).collect();
        ReleaseKeys(keys.into_iter().filter(|k| key_bytes(k).is_none_or(|b| !only.contains(&b))).collect())
    }

    pub fn verify(&self, data: &[u8], sig_text: &str) -> Result<String> {
        check(&sha256_hex(data), sig_text, &self.0).map_err(|e| match e.downcast_ref::<Untrusted>() {
            Some(u) if catalog_only().iter().any(|k| k.split_once(':').is_some_and(|(n, _)| n == u.signer)) => {
                anyhow!("signed by {:?}, a key nami takes for catalogs, never for nami itself", u.signer)
            }
            _ => e,
        })
    }

    pub fn signer_words(&self, name: &str) -> String {
        signer_words(name, &self.0)
    }
}

/// Signed by a key this computer doesn't trust: none of the keys it trusts has that name.
#[derive(Debug)]
pub struct Untrusted {
    pub signer: String,
}

impl std::fmt::Display for Untrusted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "signed by {:?}, which this computer doesn't trust", self.signer)
    }
}

impl std::error::Error for Untrusted {}

/// What `trust` did.
#[derive(Debug, PartialEq)]
pub enum Trusted {
    Added,
    Already,
    /// One of nami's own catalog keys: trusted for catalogs already, and not
    /// written down, where an older nami would take it for a release too.
    BuiltIn,
}

pub fn trust(store: &Store, key: &str) -> Result<Trusted> {
    let (name, b64) = key.split_once(':').ok_or_else(|| anyhow!("a key looks like name:base64"))?;
    ensure!(!name.is_empty() && B64.decode(b64).map(|k| k.len() == 32).unwrap_or(false), "{key:?} isn't a public key from `nami keygen`");
    if catalog_only().iter().any(|k| key_bytes(k) == key_bytes(key)) {
        return Ok(Trusted::BuiltIn);
    }
    let mut keys = file_keys(store);
    if keys.iter().any(|k| k == key) {
        return Ok(Trusted::Already);
    }
    keys.push(key.to_string());
    write_atomic(&keys_file(store), &serde_json::to_vec_pretty(&keys)?)?;
    Ok(Trusted::Added)
}

/// Compared by the key itself, never by name: anyone may call a key "tray-3".
/// The keys nami's releases are signed with (and its catalogs were, before
/// CATALOG_KEYS): built in for releases; for a catalog, a computer trusts
/// them by its catalog-keys.json.
const OWN_KEYS: &str = include_str!("../packaging/keys");

/// The keys that sign nami's catalogs and nothing else: trusted for catalogs
/// on every computer, for releases on none.
const CATALOG_KEYS: &str = include_str!("../packaging/catalog-keys");

fn listed(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

fn catalog_only() -> Vec<String> {
    listed(CATALOG_KEYS)
}

fn key_bytes(key: &str) -> Option<[u8; 32]> {
    B64.decode(key.split_once(':')?.1.trim()).ok()?.try_into().ok()
}

/// nami's own keys are "namios.dev", since a key's name means nothing to people;
/// anyone else's by its name, so they know whose catalog it is.
pub fn signer_words(name: &str, trusted: &[String]) -> String {
    let own: Vec<String> = listed(OWN_KEYS).into_iter().chain(catalog_only()).collect();
    let ours = trusted.iter().filter(|k| k.split_once(':').is_some_and(|(n, _)| n == name)).any(|k| own.contains(k));
    if ours { "namios.dev".into() } else { name.to_string() }
}

/// A .sig file: a line `name:base64` (all an older nami reads), or one per key
/// while a new key comes in: any by a trusted key that checks will do. One by
/// a trusted key that doesn't check means the file was changed.
fn check(sha256: &str, sig_text: &str, trusted: &[String]) -> Result<String> {
    let message = format!("tray-catalog-v1:{sha256}");
    let mut unknown = None;
    for line in sig_text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (name, b64) = line.split_once(':').ok_or_else(|| anyhow!("malformed signature"))?;
        let sig: [u8; 64] = B64.decode(b64)?.try_into().map_err(|_| anyhow!("malformed signature"))?;
        let keys: Vec<&str> = trusted.iter().filter_map(|k| k.split_once(':').filter(|(n, _)| *n == name).map(|(_, k)| k)).collect();
        if keys.is_empty() {
            unknown.get_or_insert(name);
            continue;
        }
        for key in keys {
            let key: [u8; 32] = B64.decode(key)?.try_into().map_err(|_| anyhow!("bad trusted key for {name}"))?;
            if VerifyingKey::from_bytes(&key)?.verify_strict(message.as_bytes(), &Signature::from_bytes(&sig)).is_ok() {
                return Ok(name.to_string());
            }
        }
        bail!("the signature by {name:?} doesn't match: the catalog was changed after signing");
    }
    match unknown {
        Some(name) => Err(Untrusted { signer: name.to_string() }.into()),
        None => bail!("malformed signature"),
    }
}

/// Each index's .sig also says when it was signed (`made`, index::made_line), so a computer
/// never takes an older catalog in place of the one it has.
pub fn sign(store: &Store, path: &Path, key_name: Option<&str>) -> Result<Vec<PathBuf>> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    sign_made(store, path, key_name, Some(now))
}

/// `sign`, saying the indexes were made at `made` (None: not saying, as before).
pub(crate) fn sign_made(store: &Store, path: &Path, key_name: Option<&str>, made: Option<u64>) -> Result<Vec<PathBuf>> {
    let (name, key) = crate::push::load_key(store, key_name)?;
    let histories = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n == "versions" || n.starts_with("versions-"));
    let files: Vec<PathBuf> = if path.is_dir() {
        fs::read_dir(path)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    if histories { n.ends_with(".json") } else { n.starts_with("index-") && (n.ends_with(".json") || n.ends_with(".json.xz")) }
                })
            })
            .collect()
    } else {
        vec![path.to_path_buf()]
    };
    if files.is_empty() {
        bail!("no index-*.json(.xz) in {}", path.display());
    }
    for f in &files {
        let data = fs::read(f).with_context(|| format!("reading {}", f.display()))?;
        let sig = key.sign(&message(&data));
        let mut text = format!("{name}:{}\n", B64.encode(sig.to_bytes()));
        let file_name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if let Some(made) = made.filter(|_| !histories && file_name.starts_with("index-")) {
            // Of the catalog's JSON, as a computer has it once it's taken (an .xz unpacked).
            let json = if file_name.ends_with(".xz") {
                let mut d = Vec::new();
                liblzma::read::XzDecoder::new(&data[..]).read_to_end(&mut d).with_context(|| format!("reading {}", f.display()))?;
                d
            } else {
                data.clone()
            };
            text.push_str(&crate::index::made_line(&name, &key, &sha256_hex(&json), made));
            text.push('\n');
        }
        fs::write(PathBuf::from(format!("{}.sig", f.display())), text)?;
    }
    Ok(files)
}

/// Every signature in a catalog's folder (or one signed file's), checked with
/// `keys`: each `<file>.sig` against its file, an index's JSON's against what's
/// in its .xz (only the .xz is published). Each index must be signed.
/// How many each key signed.
pub fn verify_tree(path: &Path, keys: &CatalogKeys) -> Result<BTreeMap<String, usize>> {
    let mut sigs = Vec::new();
    let mut indexes = Vec::new();
    if path.is_dir() {
        let mut dirs = vec![path.to_path_buf()];
        while let Some(d) = dirs.pop() {
            for e in fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))?.flatten() {
                let p = e.path();
                let n = e.file_name().to_string_lossy().into_owned();
                if e.file_type()?.is_dir() {
                    dirs.push(p);
                } else if n.ends_with(".sig") {
                    sigs.push(p);
                } else if n.starts_with("index-") && n.ends_with(".json.xz") {
                    indexes.push(p);
                }
            }
        }
    } else {
        sigs.push(PathBuf::from(format!("{}.sig", path.display())));
    }
    for i in &indexes {
        ensure!(PathBuf::from(format!("{}.sig", i.display())).exists(), "{} isn't signed", i.display());
    }
    ensure!(!sigs.is_empty(), "no signatures in {}", path.display());
    sigs.sort();
    let mut by = BTreeMap::new();
    for s in sigs {
        let file = s.with_extension("");
        let data = match fs::read(&file) {
            Ok(d) => d,
            Err(_) if file.extension().is_some_and(|e| e == "json") && file.with_extension("json.xz").exists() => {
                let mut d = Vec::new();
                liblzma::read::XzDecoder::new(fs::File::open(file.with_extension("json.xz"))?).read_to_end(&mut d).with_context(|| format!("reading {}.xz", file.display()))?;
                d
            }
            Err(e) => return Err(e).with_context(|| format!("{}: its file isn't there", s.display())),
        };
        let signer = keys.verify(&data, &fs::read_to_string(&s)?).with_context(|| format!("{}", file.display()))?;
        *by.entry(signer).or_insert(0) += 1;
    }
    Ok(by)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    fn pair(seed: u8, name: &str) -> (SigningKey, String) {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let public = format!("{name}:{}", B64.encode(key.verifying_key().to_bytes()));
        (key, public)
    }

    fn signed(key: &SigningKey, name: &str, data: &[u8]) -> String {
        format!("{name}:{}\n", B64.encode(key.sign(&message(data)).to_bytes()))
    }

    #[test]
    fn own_keys_are_said_as_namios_dev_and_only_by_the_key() {
        let own = listed(OWN_KEYS).into_iter().next().unwrap();
        let name = own.split_once(':').unwrap().0.to_string();
        assert_eq!(super::signer_words(&name, &[own.clone()]), "namios.dev");
        let fake = format!("{name}:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
        assert_eq!(super::signer_words(&name, &[fake]), name);
        assert_eq!(super::signer_words("acme-1", &["acme-1:xyz".into()]), "acme-1");
        let cat = catalog_only().into_iter().next().unwrap();
        assert_eq!(CatalogKeys::built_in().signer_words(cat.split_once(':').unwrap().0), "namios.dev");
    }

    #[test]
    fn sign_and_verify() {
        let (key, public) = pair(7, "cat-1");
        let data = b"{\"jq\":{}}";
        let sig = signed(&key, "cat-1", data);
        let keys = CatalogKeys::only(vec![public]);
        assert_eq!(keys.verify(data, &sig).unwrap(), "cat-1");
        assert!(keys.verify(b"{\"jq\":{\"evil\":1}}", &sig).is_err());
        let none = CatalogKeys::only(vec![]).verify(data, &sig).unwrap_err();
        assert!(none.to_string().contains("doesn't trust") && none.downcast_ref::<Untrusted>().is_some());
    }

    // nami's catalog keys sign catalogs, never nami: a release signed with one is
    // refused, wherever that key is listed and whatever it's called there.
    #[test]
    fn a_catalog_key_never_vouches_for_a_release() {
        let (cat, cat_public) = pair(3, "cat-1");
        let (rel, rel_public) = pair(4, "rel-1");
        let sums = b"0000  nami-9.9.9-x86_64-linux.tar.gz\n";
        let by_cat = signed(&cat, "cat-1", sums);
        let by_rel = signed(&rel, "rel-1", sums);

        let catalogs = CatalogKeys::with(vec![rel_public.clone()], &[cat_public.clone()]);
        assert_eq!(catalogs.verify(sums, &by_cat).unwrap(), "cat-1");
        assert_eq!(catalogs.verify(sums, &by_rel).unwrap(), "rel-1");

        // Listed in catalog-keys.json too (an older nami's `--trust` wrote it there).
        let releases = ReleaseKeys::without(vec![rel_public.clone(), cat_public.clone()], &[cat_public.clone()]);
        assert_eq!(releases.verify(sums, &by_rel).unwrap(), "rel-1");
        assert!(releases.verify(sums, &by_cat).unwrap_err().downcast_ref::<Untrusted>().is_some());
        // The same key by another name: still the catalog key.
        let renamed = format!("other-1:{}", cat_public.split_once(':').unwrap().1);
        let releases = ReleaseKeys::without(vec![renamed], &[cat_public.clone()]);
        assert!(releases.verify(sums, &signed(&cat, "other-1", sums)).is_err());
        // Beside a release key's line, a catalog key's doesn't make it count either.
        let releases = ReleaseKeys::without(vec![cat_public.clone()], &[cat_public]);
        assert!(releases.verify(sums, &format!("{by_cat}{by_rel}")).is_err());
    }

    // The real ones: nami's catalog keys are none of its release keys, come in
    // for catalogs on a computer that lists none of them, and go for releases
    // where it lists them.
    #[test]
    fn the_built_in_catalog_keys() {
        let built_in = catalog_only();
        assert!(!built_in.is_empty());
        let releases = listed(OWN_KEYS);
        for k in &built_in {
            let (name, _) = k.split_once(':').unwrap();
            assert!(key_bytes(k).is_some(), "{k}: not a key");
            assert!(!releases.iter().any(|r| key_bytes(r) == key_bytes(k) || r.split_once(':').unwrap().0 == name), "{k} is a release key too");
        }
        let root = std::env::temp_dir().join(format!("nami-catalog-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        fs::write(keys_file(&store), serde_json::to_vec(&[releases[1].clone(), built_in[0].clone()]).unwrap()).unwrap();
        let catalogs = CatalogKeys::of(&store);
        assert!(catalogs.0.contains(&releases[1]) && catalogs.0.contains(&built_in[0]));
        assert_eq!(ReleaseKeys::of(&store).0, releases);
        assert_eq!(ReleaseKeys::of(&store).verify(b"x", &format!("{}:{}", built_in[0].split_once(':').unwrap().0, B64.encode([0u8; 64]))).unwrap_err().to_string(), format!("signed by {:?}, a key nami takes for catalogs, never for nami itself", built_in[0].split_once(':').unwrap().0));

        // `nami update --trust` with one: nothing written, for an older nami to take for a release.
        fs::remove_file(keys_file(&store)).unwrap();
        assert_eq!(trust(&store, &built_in[0]).unwrap(), Trusted::BuiltIn);
        assert!(!keys_file(&store).exists());
        assert_eq!(trust(&store, &releases[1]).unwrap(), Trusted::Added);
        assert_eq!(trust(&store, &releases[1]).unwrap(), Trusted::Already);
        assert_eq!(file_keys(&store), vec![releases[1].clone()]);
        assert!(CatalogKeys::of(&store).0.contains(&built_in[0]));
        fs::remove_dir_all(&root).unwrap();
    }

    // `nami update --trust` went through the daemon without a password, and
    // the key it added vouched for nami's releases too. Now a key it adds is a
    // catalog's alone; releases take nami's own and the release-keys file's.
    #[test]
    fn a_trusted_catalog_key_never_vouches_for_a_release() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("nami-release-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open_direct(&root, false).unwrap();
        let (theirs, theirs_public) = pair(9, "evil-1");
        let sums = b"0000  nami-9.9.9-x86_64-linux.tar.gz\n";
        let by_them = signed(&theirs, "evil-1", sums);
        assert_eq!(trust(&store, &theirs_public).unwrap(), Trusted::Added);
        assert_eq!(CatalogKeys::of(&store).verify(sums, &by_them).unwrap(), "evil-1");
        assert!(ReleaseKeys::of(&store).verify(sums, &by_them).unwrap_err().downcast_ref::<Untrusted>().is_some());
        assert!(ReleaseKeys::of(&store).0.iter().all(|k| listed(OWN_KEYS).contains(k)));

        // The installer's file: its key counts, while the file is root's alone.
        let (rel, rel_public) = pair(10, "fork-1");
        let file = crate::layout::release_keys(&store.var_dir());
        fs::write(&file, format!("# a fork's\n{rel_public}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(ReleaseKeys::of(&store).verify(sums, &signed(&rel, "fork-1", sums)).unwrap(), "fork-1");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(ReleaseKeys::of(&store).verify(sums, &signed(&rel, "fork-1", sums)).is_err());
        // A catalog key there is still no release key.
        let cat = catalog_only().remove(0);
        fs::write(&file, format!("{cat}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!ReleaseKeys::of(&store).0.contains(&cat));
        fs::remove_dir_all(&root).unwrap();
    }

    // A .sig with a line per key (a new key coming in): the trusted one counts;
    // one line, as every nami has written, still does.
    #[test]
    fn a_signature_per_line() {
        let (old, old_public) = pair(5, "old-1");
        let (new, _) = pair(6, "new-1");
        let data = b"{}";
        let both = format!("{}{}", signed(&new, "new-1", data), signed(&old, "old-1", data));
        let keys = CatalogKeys::only(vec![old_public]);
        assert_eq!(keys.verify(data, &both).unwrap(), "old-1");
        assert_eq!(keys.verify(data, signed(&old, "old-1", data).trim()).unwrap(), "old-1");
        assert!(keys.verify(data, &signed(&new, "new-1", data)).unwrap_err().downcast_ref::<Untrusted>().is_some());
        // A trusted key's line that doesn't check: changed, whatever else is there.
        let forged = format!("old-1:{}\n{}", B64.encode(new.sign(&message(data)).to_bytes()), signed(&new, "new-1", data));
        assert!(keys.verify(data, &forged).unwrap_err().to_string().contains("changed after signing"));
        assert!(keys.verify(data, "").is_err() && keys.verify(data, "nonsense").is_err());
    }

    #[test]
    fn a_catalogs_folder_checks() {
        let dir = std::env::temp_dir().join(format!("nami-verify-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("versions")).unwrap();
        let (key, public) = pair(8, "cat-1");
        let json = b"{\"jq\":{}}";
        let mut xz = Vec::new();
        liblzma::read::XzEncoder::new(&json[..], 6).read_to_end(&mut xz).unwrap();
        fs::write(dir.join("index-x86_64-linux.json.xz"), &xz).unwrap();
        fs::write(dir.join("index-x86_64-linux.json.xz.sig"), signed(&key, "cat-1", &xz)).unwrap();
        fs::write(dir.join("index-x86_64-linux.json.sig"), signed(&key, "cat-1", json)).unwrap();
        fs::write(dir.join("versions/abc.json"), b"{}").unwrap();
        fs::write(dir.join("versions/abc.json.sig"), signed(&key, "cat-1", b"{}")).unwrap();
        let keys = CatalogKeys::only(vec![public]);
        assert_eq!(verify_tree(&dir, &keys).unwrap(), BTreeMap::from([("cat-1".to_string(), 3)]));
        assert!(verify_tree(&dir, &CatalogKeys::built_in()).is_err());
        fs::write(dir.join("versions/abc.json"), b"{\"x\":1}").unwrap();
        assert!(verify_tree(&dir, &keys).is_err());
        fs::write(dir.join("versions/abc.json"), b"{}").unwrap();
        fs::remove_file(dir.join("index-x86_64-linux.json.xz.sig")).unwrap();
        assert!(verify_tree(&dir, &keys).unwrap_err().to_string().contains("isn't signed"));
        fs::remove_dir_all(&dir).unwrap();
    }

    // A real release's checksums (nami 0.22.3's), as namios.dev serves them, signed with
    // tray-3: what every nami before this one signed still checks, byte for byte.
    #[test]
    fn a_real_release_still_checks() {
        let sums = include_bytes!("../tests/fixtures/release/SHA256SUMS");
        let sig = include_str!("../tests/fixtures/release/SHA256SUMS.sig");
        let own = ReleaseKeys::without(listed(OWN_KEYS), &catalog_only());
        assert_eq!(own.verify(sums, sig).unwrap(), "tray-3");
        let mut changed = sums.to_vec();
        changed[0] ^= 1;
        assert!(own.verify(&changed, sig).is_err());
        // And with nami's catalog keys alone: not trusted.
        assert!(ReleaseKeys::without(catalog_only(), &catalog_only()).verify(sums, sig).is_err());
    }

    // A signature is the same bytes for the same key and message (Ed25519 is
    // deterministic): what nami signs now is what it signed before.
    #[test]
    fn a_signature_is_the_same_bytes() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        assert_eq!(B64.encode(key.verifying_key().to_bytes()), "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=");
        assert_eq!(B64.encode(key.sign(&message(b"{\"jq\":{}}")).to_bytes()), "KJVv8p2lK4Y4ckJkcxqRgh+zaipQe3ZM763jChxctmzbV99yYbz5FTSznDDyYz3XxbFFtEkvNCDGysiWMs06CQ==");
        let pair = key.to_keypair_bytes();
        assert_eq!(B64.encode(pair), "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwfqSmxj4pxSCr71UHsTLsX5lUd2rr6+e5JCHuppFEbSLA==");
        assert_eq!(SigningKey::from_keypair_bytes(&pair).unwrap().to_bytes(), key.to_bytes());
    }

    // Without OpenSSL 3 (a Mac's openssl is LibreSSL) the web installer took
    // the checksum alone, from the same server as the download. Now it checks
    // the signature with Perl there, or installs nothing: its Perl takes a real
    // release's signature and refuses a changed one.
    #[test]
    fn the_web_installer_checks_the_signature_without_openssl_too() {
        let installer = include_str!("../packaging/install-web.sh");
        assert!(!installer.contains("Checksum matches"), "no checksum-only way through");
        let perl_ok = std::process::Command::new("perl").args(["-MMath::BigInt", "-MDigest::SHA", "-MMIME::Base64", "-e", "1"]).status().is_ok_and(|s| s.success());
        if !perl_ok {
            eprintln!("no perl here: the installer's Perl isn't tried");
            return;
        }
        let script = installer.split_once("<<'PERL'\n").unwrap().1.split_once("\nPERL\n").unwrap().0;
        let dir = std::env::temp_dir().join(format!("nami-install-web-ed25519-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ed25519.pl"), script).unwrap();
        let sums = include_bytes!("../tests/fixtures/release/SHA256SUMS");
        let sig = include_str!("../tests/fixtures/release/SHA256SUMS.sig").lines().next().unwrap().split_once(':').unwrap().1.trim().to_string();
        let key = listed(OWN_KEYS).into_iter().find(|k| k.starts_with("tray-3:")).unwrap().split_once(':').unwrap().1.to_string();
        let checks = |msg: &[u8], key: &str, sig: &str| {
            fs::write(dir.join("msg"), msg).unwrap();
            std::process::Command::new("perl").arg(dir.join("ed25519.pl")).args([key, sig]).arg(dir.join("msg")).status().unwrap().success()
        };
        assert!(checks(&message(sums), &key, &sig));
        let mut changed = sums.to_vec();
        changed[0] ^= 1;
        assert!(!checks(&message(&changed), &key, &sig));
        let other = listed(OWN_KEYS).into_iter().find(|k| !k.starts_with("tray-3:")).unwrap().split_once(':').unwrap().1.to_string();
        assert!(!checks(&message(sums), &other, &sig));
        // One made here, by a key of our own.
        let (k, public) = pair(11, "t-1");
        let made = B64.encode(k.sign(&message(b"hello")).to_bytes());
        assert!(checks(&message(b"hello"), public.split_once(':').unwrap().1, &made));
        fs::remove_dir_all(&dir).unwrap();
    }

    // The web installer checks a release's signature with openssl, building the
    // same message by hand: a different context there refuses every release.
    #[test]
    fn web_installer_signs_the_same_message() {
        let installer = include_str!("../packaging/install-web.sh");
        let ours = String::from_utf8(message(b"")).unwrap();
        let context = ours.split(':').next().unwrap();
        assert!(installer.contains(&format!("printf '{context}:%s'")), "install-web.sh doesn't check `{context}:`");
    }
}
