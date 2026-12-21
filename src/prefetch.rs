//! Files a sandboxed build needs, fetched before it (the build has no network) by the hashes a
//! lock gives: a set of them in one folder in the store ([`fetch_tree`]). Each file is held to
//! its sha256 (or the registry's hash on its first fetch), copied into `keep:`, and noted for
//! nami.lock's `downloads`, so `nami apply --locked` makes the same build again from those
//! files alone, from your keep when the registry is gone.
//!
//! Used by the language tools (langs/): wheels, npm tarballs, crates, Go modules, gems. Other
//! builds that pre-fetch a project's dependencies by its lock file can use it the same way:
//! [`cargo_files`] (Cargo.lock), [`go_sum_files`] (go.sum) or [`go_files`] (Go's own fetches),
//! [`npm_files`] (package-lock.json), then [`fetch_tree`], then lay them out in the sandbox
//! with [`CARGO_VENDOR_SH`], a Go proxy ([`go_proxy_extras`], GOPROXY=file://<the folder>)
//! and [`NPM_TREE_SH`].
//!
//! Also here: what prebuilt programs and libraries need ([`Elves`]), found in nixpkgs before a
//! build ([`libraries`]) and checked after it ([`unresolved`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use sha2::{Digest, Sha256, Sha512};

use crate::index::Index;
use crate::store::{base_name, Store, STORE_DIR};

/// A file to fetch: where from, its name (as it's kept), and what it's held to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Its address. A `#...` after it is nami's (where the file goes) and isn't fetched.
    pub url: String,
    pub name: String,
    /// What nami.lock (or the registry) says its sha256 is.
    pub sha256: Option<String>,
    /// What the registry says, checked on the first fetch, when it isn't a sha256.
    pub check: Check,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    None,
    /// npm's `integrity`: the strongest of its hashes.
    Integrity { algo: String, digest: Vec<u8> },
    /// go.sum's `h1:` hash of a module zip or a go.mod.
    GoH1 { zip: bool, h1: String },
}

/// `url` without nami's `#...`.
pub fn plain_url(url: &str) -> &str {
    url.split_once('#').map_or(url, |(u, _)| u)
}

/// The part after `#`, when there is one.
pub fn fragment(url: &str) -> Option<&str> {
    url.split_once('#').map(|(_, f)| f).filter(|f| !f.is_empty())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// npm's `integrity` (`sha512-<base64> ...`), its strongest hash.
pub fn integrity(s: &str) -> Result<Check> {
    let mut best: Option<(String, Vec<u8>)> = None;
    let rank = |a: &str| ["sha1", "sha256", "sha512"].iter().position(|x| *x == a);
    for part in s.split_whitespace() {
        let Some((algo, b64)) = part.split_once('-') else { continue };
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.split('?').next().unwrap_or(b64)) else { continue };
        if rank(algo).is_some() && best.as_ref().is_none_or(|(b, _)| rank(algo) > rank(b)) {
            best = Some((algo.to_string(), bytes));
        }
    }
    let (algo, digest) = best.ok_or_else(|| anyhow!("an integrity nami doesn't read: {s}"))?;
    Ok(Check::Integrity { algo, digest })
}

fn checked(f: &File, data: &[u8]) -> Result<()> {
    match &f.check {
        Check::None => Ok(()),
        Check::Integrity { algo, digest } => {
            let got = match algo.as_str() {
                "sha512" => Sha512::digest(data).to_vec(),
                "sha256" => Sha256::digest(data).to_vec(),
                _ => {
                    let mut h = crate::openpgp::Sha1::default();
                    h.update(data);
                    h.finish().to_vec()
                }
            };
            ensure!(&got == digest, "{} isn't the file the registry names: its {algo} differs", plain_url(&f.url));
            Ok(())
        }
        Check::GoH1 { zip, h1 } => {
            let got = if *zip {
                crate::vendor::go_h1(&mut crate::archive::zip_files(data).with_context(|| format!("reading {}", plain_url(&f.url)))?)
            } else {
                crate::vendor::go_h1(&mut [("go.mod".to_string(), data.to_vec())])
            };
            ensure!(&got == h1, "{} isn't the file go.sum names: its hash is {got}, not {h1}", plain_url(&f.url));
            Ok(())
        }
    }
}

// ---------- a set of files, in one folder ----------

/// One file of a set, at its place `rel` in the set's folder. `local`: a copy a tool fetched
/// already (Go's module cache), taken instead of fetching it again.
#[derive(Debug, Clone)]
pub struct Item {
    pub rel: String,
    pub file: File,
    pub local: Option<PathBuf>,
}

/// Files made from a set's files, at their places in its folder.
pub type Made = dyn Fn(&[Item]) -> Vec<(String, Vec<u8>)>;

/// npm packages at their places in node_modules.
pub type Placed = Vec<(String, File)>;

/// Bump when a set's folder is laid out differently.
const TREE_LAYOUT: u32 = 1;

fn tree_key(name: &str, items: &[Item]) -> Option<String> {
    let mut h = Sha256::new();
    h.update(format!("nami-tree-v{TREE_LAYOUT}:{name}\n").as_bytes());
    for i in items {
        h.update(format!("{}\t{}\t{}\n", i.rel, i.file.url, i.file.sha256.as_deref()?).as_bytes());
    }
    Some(hex(&h.finalize()))
}

/// `url` into `dest`. One that can't be had, or breaks off as it's read, is fetched again twice.
fn download(store: &Store, url: &str, dest: &Path) -> Result<()> {
    crate::say!("fetching {url}");
    let mut tries = 0;
    loop {
        let failed = match store.http().get(url).call() {
            Ok(response) => {
                let mut f = fs::File::create(dest)?;
                match std::io::copy(&mut response.into_reader().take(4 << 30), &mut f) {
                    Ok(_) => return Ok(()),
                    Err(e) => format!("downloading {url}: {e}"),
                }
            }
            Err(e @ crate::net::Error::Transport(_)) => format!("fetching {url}: {e}"),
            Err(e) => bail!("fetching {url}: {e}"),
        };
        if tries >= 2 {
            bail!("{failed}");
        }
        tries += 1;
        crate::say!("{failed}; again in {}s", 2 * tries);
        std::thread::sleep(std::time::Duration::from_secs(2 * tries));
    }
}

/// One file into `dest`: its local copy, else your keep's by its sha256, else fetched. Held to
/// its sha256 (or the registry's hash on a first fetch) and kept. Returns its sha256.
fn get_one(store: &Store, i: &Item, dest: &Path) -> Result<String> {
    let url = plain_url(&i.file.url);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut from_keep = false;
    if let Some(local) = &i.local {
        fs::copy(local, dest).with_context(|| format!("copying {}", local.display()))?;
    } else if i.file.sha256.as_deref().is_some_and(|s| crate::keep::take_kept(s, dest).is_some()) {
        from_keep = true;
    } else {
        download(store, url, dest)?;
    }
    let sha = crate::keep::sha256_file(dest)?;
    match i.file.sha256.as_deref() {
        Some(want) if want != sha => bail!("{url} isn't the file nami.lock or the registry names: its sha256 is {sha}, not {want}; nothing was installed"),
        Some(_) => {}
        None => {
            if let Err(e) = checked(&i.file, &fs::read(dest)?) {
                bail!("{e:#}; nothing was installed");
            }
        }
    }
    if !from_keep {
        crate::keep::keep_file(dest, &sha, url, "source", &i.file.name);
    }
    Ok(sha)
}

/// Every file of a set in one folder in the store, each at its `rel`, with the files `made`
/// makes from them (a Go proxy's version lists). A set got before (every sha256 known) is
/// taken as it is. Returns the folder's store path and each file's sha256, in order; each
/// file is noted for nami.lock and kept.
pub fn fetch_tree(store: &Store, name: &str, items: &[Item], made: &Made) -> Result<(String, Vec<String>)> {
    for i in items {
        ensure!(good_rel(&i.rel), "{}: {:?} isn't a place in a folder", i.file.url, i.rel);
    }
    let name = crate::build::sanitize(name);
    let sources = store.cache_dir().join("sources");
    fs::create_dir_all(&sources)?;
    if let Some(key) = tree_key(&name, items) {
        let marker = sources.join(format!("{key}-{name}"));
        if let Some(path) = fs::read_to_string(&marker).ok().map(|p| p.trim().to_string()).filter(|p| store.is_valid(base_name(p))) {
            let shas: Vec<String> = items.iter().map(|i| i.file.sha256.clone().unwrap_or_default()).collect();
            for (i, sha) in items.iter().zip(&shas) {
                crate::keep::note_fetched(&i.file.url, sha);
                if crate::keep::with_current(|k| k.writable() && !k.has(sha)) == Some(true) {
                    crate::keep::keep_file(&store.phys(&path).join(&i.rel), sha, plain_url(&i.file.url), "source", &i.file.name);
                }
            }
            return Ok((path, shas));
        }
    }
    let tmp = sources.join(format!(".tree-{}-{name}", std::process::id()));
    if tmp.symlink_metadata().is_ok() {
        crate::store::remove_tree(&tmp)?;
    }
    fs::create_dir_all(&tmp)?;
    let result = (|| -> Result<(String, Vec<String>)> {
        if !items.is_empty() {
            crate::say!("{name}: {} file{}", items.len(), if items.len() == 1 { "" } else { "s" });
        }
        let out: std::sync::Mutex<Vec<Option<String>>> = std::sync::Mutex::new(vec![None; items.len()]);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let failed: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..8.min(items.len()) {
                s.spawn(|| loop {
                    if failed.lock().unwrap().is_some() {
                        return;
                    }
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(i) = items.get(n) else { return };
                    match get_one(store, i, &tmp.join(&i.rel)) {
                        Ok(sha) => out.lock().unwrap()[n] = Some(sha),
                        Err(e) => {
                            failed.lock().unwrap().get_or_insert(e);
                            return;
                        }
                    }
                });
            }
        });
        if let Some(e) = failed.into_inner().unwrap() {
            return Err(e);
        }
        let shas: Vec<String> = out.into_inner().unwrap().into_iter().map(|s| s.expect("fetched")).collect();
        for (rel, data) in made(items) {
            ensure!(good_rel(&rel), "{rel:?} isn't a place in a folder");
            let at = tmp.join(&rel);
            fs::create_dir_all(at.parent().unwrap())?;
            fs::write(at, data)?;
        }
        let path = store.add_path(&tmp, &name)?;
        let pinned: Vec<Item> = items.iter().zip(&shas).map(|(i, s)| Item { file: File { sha256: Some(s.clone()), ..i.file.clone() }, ..i.clone() }).collect();
        if let Some(key) = tree_key(&name, &pinned) {
            fs::write(sources.join(format!("{key}-{name}")), &path)?;
        }
        for (i, sha) in items.iter().zip(&shas) {
            crate::keep::note_fetched(&i.file.url, sha);
        }
        Ok((path, shas))
    })();
    let _ = crate::store::remove_tree(&tmp);
    result
}

fn good_rel(rel: &str) -> bool {
    !rel.is_empty() && !rel.starts_with('/') && !rel.split('/').any(|p| p.is_empty() || p == "." || p == "..")
}

// ---------- what prebuilt programs need ----------

/// The ELF programs and libraries in some files, for this kind of computer (others, and
/// those for musl, are left aside: a package may carry prebuilt files for every system).
#[derive(Debug, Default)]
pub struct Elves {
    /// Library -> the files that need it.
    pub needed: BTreeMap<String, Vec<String>>,
    /// The libraries the files are themselves, by file name.
    pub own: BTreeSet<String>,
    /// Whether any is for this computer.
    pub any: bool,
}

fn this_machine() -> u16 {
    match std::env::consts::ARCH {
        "aarch64" => 183,
        _ => 62,
    }
}

/// Whether ELF `data` runs here: this machine's, 64-bit, and not for musl.
fn for_here(data: &[u8], l: &crate::elf::Linking) -> bool {
    let machine = data.get(0x12..0x14).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
    machine == this_machine() && !l.needed.iter().any(|n| n.starts_with("libc.musl") || n.starts_with("ld-musl"))
}

impl Elves {
    /// File `rel` (its contents `data`), if it's an ELF program or library.
    pub fn add(&mut self, rel: &str, data: &[u8]) {
        // A Mac's programs are Mach-O: an ELF file in a package is another computer's.
        if crate::index::MAC || data.len() < 64 || &data[..4] != b"\x7fELF" {
            return;
        }
        let Some(l) = crate::elf::linking(data) else { return };
        if !for_here(data, &l) {
            return;
        }
        self.any = true;
        if let Some(name) = rel.rsplit('/').next().filter(|n| n.contains(".so")) {
            self.own.insert(name.to_string());
        }
        if let Some(s) = &l.soname {
            self.own.insert(s.clone());
        }
        for n in &l.needed {
            self.needed.entry(n.clone()).or_default().push(rel.to_string());
        }
    }

    /// The files in a zip (a wheel).
    pub fn add_zip(&mut self, data: &[u8]) -> Result<()> {
        for (name, d) in crate::archive::zip_files(data)? {
            self.add(&name, &d);
        }
        Ok(())
    }

    /// The files in a .tar.gz (an npm tarball).
    pub fn add_tar_gz(&mut self, data: &[u8]) -> Result<()> {
        crate::deb::each_entry(flate2::read::GzDecoder::new(data), |e, r| {
            if let crate::deb::Kind::File { .. } = e.kind {
                let mut d = Vec::new();
                Read::take(&mut *r, 4).read_to_end(&mut d)?;
                if d == b"\x7fELF" {
                    r.take(1 << 30).read_to_end(&mut d)?;
                    self.add(&e.path, &d);
                }
            }
            Ok(())
        })
    }
}

/// The nixpkgs packages (by attribute) with the libraries `elves` need, glibc's and their own
/// aside. One found nowhere stops it here, by name, before anything is built.
pub fn libraries(store: &Store, index: &Index, what: &str, elves: &Elves) -> Result<Vec<String>> {
    let mut mapper = crate::recipe::names::Mapper::new(store, index);
    let mut attrs: Vec<String> = Vec::new();
    let mut missing = Vec::new();
    for (soname, users) in &elves.needed {
        if elves.own.contains(soname) || is_glibc(soname) {
            continue;
        }
        match mapper.soname(soname, &[]) {
            Some(None) => {}
            Some(Some(a)) => {
                if !attrs.contains(&a) {
                    crate::say!("{what}: {soname} from nixpkgs' {a}");
                    attrs.push(a);
                }
            }
            None => missing.push(format!("{soname} (needed by {})", users.iter().take(3).cloned().collect::<Vec<_>>().join(", "))),
        }
    }
    ensure!(missing.is_empty(), "{what} needs {}, which nixpkgs doesn't have; nothing was installed", missing.join(", "));
    Ok(attrs)
}

/// glibc's own libraries: the loader finds them beside itself.
pub fn is_glibc(soname: &str) -> bool {
    crate::recipe::soname_package(soname) == Some(None)
}

fn normalize(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            x => out.push(x),
        }
    }
    format!("/{}", out.join("/"))
}

/// Every library a program or library for this computer in `out` (a store path) needs that
/// can't be found where it looks (its RUNPATH, `$ORIGIN`), glibc's aside: (library, the file
/// that needs it). Empty: everything resolves.
pub fn unresolved(store: &Store, out: &str) -> Result<Vec<(String, String)>> {
    if crate::index::MAC {
        return Ok(Vec::new());
    }
    let root = store.phys(out);
    let mut missing = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let e = e?;
            let p = e.path();
            let meta = p.symlink_metadata()?;
            if meta.is_dir() {
                stack.push(p);
                continue;
            }
            if !meta.is_file() || meta.len() < 64 {
                continue;
            }
            let mut head = [0u8; 4];
            if fs::File::open(&p).and_then(|mut f| f.read_exact(&mut head)).is_err() || &head != b"\x7fELF" {
                continue;
            }
            let data = fs::read(&p)?;
            let Some(l) = crate::elf::linking(&data) else { continue };
            if !for_here(&data, &l) {
                continue;
            }
            let rel = p.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
            let here = Path::new(out).join(&rel);
            let origin = here.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let dirs: Vec<String> = l.runpath.as_deref().or(l.rpath.as_deref()).unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(|d| d.replace("${ORIGIN}", &origin).replace("$ORIGIN", &origin)).collect();
            for n in &l.needed {
                if is_glibc(n) {
                    continue;
                }
                let found = dirs.iter().any(|d| {
                    let d = normalize(d);
                    d.starts_with(STORE_DIR) && store.phys(&d).join(n).exists()
                });
                if !found {
                    missing.push((n.clone(), rel.clone()));
                }
            }
        }
    }
    missing.sort();
    missing.dedup();
    Ok(missing)
}

// ---------- by lock ----------

/// Cargo.lock's crates from crates.io, to fetch: each held to its checksum (a sha256 of the
/// .crate). A crate from git isn't pinned by a hash, so it's refused.
pub fn cargo_files(lock: &str) -> Result<Vec<File>> {
    let mut out = Vec::new();
    for c in crate::vendor::cargo_lock(lock)? {
        match c.from {
            crate::vendor::CrateSource::Registry(sum) => out.push(File {
                url: crate_url(&c.name, &c.version),
                name: format!("{}-{}.crate", c.name, c.version),
                sha256: Some(sum),
                check: Check::None,
            }),
            crate::vendor::CrateSource::Git { url, .. } => bail!("Cargo.lock: {} {} comes from git ({url}), which isn't pinned by a hash: nami builds only with crates from crates.io", c.name, c.version),
        }
    }
    Ok(out)
}

/// crates.io's address of a crate.
pub fn crate_url(name: &str, version: &str) -> String {
    format!("https://static.crates.io/crates/{name}/{name}-{version}.crate")
}

/// (name, version) of a crate by its crates.io address.
pub fn crate_of(url: &str) -> Option<(String, String)> {
    let rest = plain_url(url).strip_prefix("https://static.crates.io/crates/")?;
    let (name, file) = rest.split_once('/')?;
    let version = file.strip_prefix(name)?.strip_prefix('-')?.strip_suffix(".crate")?;
    (!name.is_empty() && !version.is_empty() && !version.contains('/')).then(|| (name.to_string(), version.to_string()))
}

/// Cargo's vendor folder at $vendor, made in the sandbox from the set at $set (each crate at
/// `<name>-<version>.crate`) for the crates listed in /build/.crates (`<name>\t<version>\t<sha256>`
/// a line), and Cargo's config in $CARGO_HOME to read crates.io's crates from it.
pub const CARGO_VENDOR_SH: &str = r#"mkdir -p "$vendor" "$CARGO_HOME"
while IFS=$'\t' read -r name version sha; do
  [ -n "$name" ] || continue
  d="$vendor/$name-$version"
  mkdir -p "$d"
  tar -xzf "$set/$name-$version.crate" -C "$d" --strip-components=1 --no-same-owner
  printf '{"files":{},"package":"%s"}' "$sha" > "$d/.cargo-checksum.json"
done < "$NIX_BUILD_TOP/.crates"
cat > "$CARGO_HOME/config.toml" <<EOF
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "$vendor"

[net]
offline = true
EOF
"#;

/// The proxy's address of one of a module's files (`.mod`, `.zip`).
pub fn go_url(proxy: &str, module: &str, version: &str, ext: &str) -> String {
    format!("{}/{}/@v/{}.{ext}", proxy.trim_end_matches('/'), crate::vendor::go_escape(module), crate::vendor::go_escape(version))
}

/// The files of Go's module cache at `cache` (its cache/download: what `go mod download` or
/// `go install -n` fetched, checked by Go against go.sum and its checksum database), as a
/// set's items at their places in a proxy, each recorded by the proxy's address.
pub fn go_files(cache: &Path, proxy: &str) -> Result<Vec<Item>> {
    let download = cache.join("cache/download");
    let mut found = Vec::new();
    let mut stack = vec![download.clone()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))?.flatten() {
            let p = e.path();
            if e.file_type()?.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "mod" || x == "zip") && p.parent().is_some_and(|d| d.ends_with("@v")) {
                let rel = p.strip_prefix(&download).unwrap().to_string_lossy().into_owned();
                // The toolchain isn't the program's: GOTOOLCHAIN=local.
                if !rel.starts_with("golang.org/toolchain/") {
                    found.push((p, rel));
                }
            }
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(found
        .into_iter()
        .map(|(p, rel)| {
            let url = format!("{}/{rel}", proxy.trim_end_matches('/'));
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
            Item { rel, file: File { url, name, sha256: None, check: Check::None }, local: Some(p) }
        })
        .collect())
}

/// go.sum's module files to fetch from `proxy`, each held to its `h1:` hash on its first fetch
/// (then to the sha256 nami.lock records), at their places in a proxy. (The language tools
/// take Go's own fetches in instead: [`go_files`].)
#[allow(dead_code)]
pub fn go_sum_files(sum: &str, proxy: &str) -> Vec<Item> {
    let mut out = Vec::new();
    for ((module, version), want) in crate::vendor::go_sum(sum) {
        for (ext, h1) in [("mod", want.go_mod), ("zip", want.zip)] {
            let Some(h1) = h1 else { continue };
            let url = go_url(proxy, &module, &version, ext);
            let rel = url.strip_prefix(&format!("{}/", proxy.trim_end_matches('/'))).unwrap_or(&url).to_string();
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
            out.push(Item { rel, file: File { url, name, sha256: None, check: Check::GoH1 { zip: ext == "zip", h1 } }, local: None });
        }
    }
    out
}

/// What a Go proxy (GOPROXY=file://<the set's folder>) has beside the module files: each
/// version's .info, and each module's list of versions (go reads it for deprecation notices).
pub fn go_proxy_extras(items: &[Item]) -> Vec<(String, Vec<u8>)> {
    let mut lists: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut out = Vec::new();
    for i in items {
        let Some(dir_v) = i.rel.strip_suffix(".mod") else { continue };
        let Some((dir, v)) = dir_v.rsplit_once('/') else { continue };
        let version = go_unescape(v);
        out.push((format!("{dir}/{v}.info"), format!("{{\"Version\":\"{version}\",\"Time\":\"1980-01-01T00:00:00Z\"}}\n").into_bytes()));
        lists.entry(dir.to_string()).or_default().push(version);
    }
    for (dir, versions) in lists {
        out.push((format!("{dir}/list"), versions.iter().map(|v| format!("{v}\n")).collect::<String>().into_bytes()));
    }
    out
}

/// A proxy's name back: `!c` is a capital C.
fn go_unescape(s: &str) -> String {
    let mut out = String::new();
    let mut bang = false;
    for c in s.chars() {
        if c == '!' {
            bang = true;
        } else if bang {
            out.push(c.to_ascii_uppercase());
            bang = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// The packages package-lock.json lists for this computer (others' `os`/`cpu` left out), each
/// as (its place in node_modules, the file, held to its integrity), and the ones with an
/// install script.
pub fn npm_files(lock: &str) -> Result<(Placed, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(lock).context("reading package-lock.json")?;
    let packages = v["packages"].as_object().ok_or_else(|| anyhow!("package-lock.json has no packages (lockfileVersion 2 or newer is needed)"))?;
    let mut out = Vec::new();
    let mut scripts = Vec::new();
    for (at, p) in packages {
        if at.is_empty() || p["link"].as_bool() == Some(true) || p["dev"].as_bool() == Some(true) {
            continue;
        }
        ensure!(at.starts_with("node_modules/") && !at.split('/').any(|s| s == ".." || s == "."), "package-lock.json: {at} isn't in node_modules");
        if !npm_here(&p["os"], &p["cpu"]) {
            continue;
        }
        if p["inBundle"].as_bool() == Some(true) || p["bundled"].as_bool() == Some(true) {
            continue; // in the tarball of the package that bundles it
        }
        let resolved = p["resolved"].as_str().ok_or_else(|| anyhow!("package-lock.json: {at} has no address"))?;
        ensure!(resolved.starts_with("https://"), "package-lock.json: {at} comes from {resolved}: nami fetches only from npm registries over https (one from git isn't pinned by a hash)");
        let check = integrity(p["integrity"].as_str().ok_or_else(|| anyhow!("package-lock.json: {at} has no integrity"))?)?;
        if p["hasInstallScript"].as_bool() == Some(true) {
            scripts.push(at.rsplit("node_modules/").next().unwrap_or(at).to_string());
        }
        let file = resolved.rsplit('/').next().unwrap_or("package.tgz").split('?').next().unwrap_or("package.tgz").to_string();
        let url = if npm_default_place(resolved).as_deref() == Some(at.as_str()) { resolved.to_string() } else { format!("{resolved}#{at}") };
        out.push((at.clone(), File { url, name: file, sha256: None, check }));
    }
    Ok((out, scripts))
}

/// Where a registry tarball goes when nothing says otherwise: node_modules/<its name>, read
/// from its address (`.../prettier/-/prettier-3.3.3.tgz`, `.../@babel/core/-/core-7.0.0.tgz`).
pub fn npm_default_place(url: &str) -> Option<String> {
    let path = plain_url(url).split_once("://")?.1.split_once('/')?.1;
    let (name, _) = path.split_once("/-/")?;
    let name = name.replace("%2f", "/").replace("%2F", "/");
    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
    let name = match parts.as_slice() {
        [.., scope, n] if scope.starts_with('@') => format!("{scope}/{n}"),
        [.., n] => n.to_string(),
        [] => return None,
    };
    Some(format!("node_modules/{name}"))
}

/// Where an npm file goes: what's after its `#`, else node_modules/<its name>.
pub fn npm_place(url: &str) -> Option<String> {
    fragment(url).map(String::from).or_else(|| npm_default_place(url))
}

/// The name an npm tarball has in a set: its place, flattened (`node_modules+a+node_modules+b.tgz`).
pub fn npm_rel(place: &str) -> String {
    format!("{}.tgz", place.replace('/', "+"))
}

fn npm_here(os: &serde_json::Value, cpu: &serde_json::Value) -> bool {
    let os_here = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let cpu_here = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    let fits = |list: &serde_json::Value, here: &str| -> bool {
        let Some(list) = list.as_array() else { return true };
        let items: Vec<&str> = list.iter().filter_map(|v| v.as_str()).collect();
        if items.is_empty() {
            return true;
        }
        let (not, yes): (Vec<&str>, Vec<&str>) = items.iter().partition(|i| i.starts_with('!'));
        if not.iter().any(|n| &n[1..] == here) {
            return false;
        }
        yes.is_empty() || yes.contains(&here)
    };
    fits(os, os_here) && fits(cpu, cpu_here)
}

/// node_modules under $root, made in the sandbox from the set at $set: each tarball listed in
/// /build/.npm (`<its name in the set>\t<place>` a line) unpacked at its place.
pub const NPM_TREE_SH: &str = r#"while IFS=$'\t' read -r rel place; do
  [ -n "$rel" ] || continue
  d="$root/$place"
  mkdir -p "$d"
  tar -xzf "$set/$rel" -C "$d" --strip-components=1 --no-same-owner --no-same-permissions --warning=no-unknown-keyword
done < $NIX_BUILD_TOP/.npm
chmod -R u+w,a+rX "$root"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crates_by_address() {
        assert_eq!(crate_url("ripgrep", "14.1.1"), "https://static.crates.io/crates/ripgrep/ripgrep-14.1.1.crate");
        assert_eq!(crate_of("https://static.crates.io/crates/ripgrep/ripgrep-14.1.1.crate"), Some(("ripgrep".into(), "14.1.1".into())));
        assert_eq!(crate_of("https://static.crates.io/crates/serde_json/serde_json-1.0.0-rc.1.crate"), Some(("serde_json".into(), "1.0.0-rc.1".into())));
        assert_eq!(crate_of("https://example.org/x.crate"), None);
    }

    #[test]
    fn npm_places_and_platforms() {
        assert_eq!(npm_default_place("https://registry.npmjs.org/prettier/-/prettier-3.3.3.tgz").as_deref(), Some("node_modules/prettier"));
        assert_eq!(npm_default_place("https://registry.npmjs.org/@babel/core/-/core-7.0.0.tgz").as_deref(), Some("node_modules/@babel/core"));
        assert_eq!(npm_place("https://registry.npmjs.org/ms/-/ms-2.1.3.tgz#node_modules/debug/node_modules/ms").as_deref(), Some("node_modules/debug/node_modules/ms"));
        assert_eq!(npm_rel("node_modules/@babel/core"), "node_modules+@babel+core.tgz");
        let lock = r#"{"lockfileVersion":3,"packages":{
          "": {"dependencies": {"a": "*"}},
          "node_modules/a": {"version":"1.0.0","resolved":"https://registry.npmjs.org/a/-/a-1.0.0.tgz","integrity":"sha512-AAAA","hasInstallScript":true},
          "node_modules/a/node_modules/b": {"version":"2.0.0","resolved":"https://registry.npmjs.org/b/-/b-2.0.0.tgz","integrity":"sha512-AAAA"},
          "node_modules/@x/c-win32": {"version":"1.0.0","resolved":"https://registry.npmjs.org/@x/c-win32/-/c-win32-1.0.0.tgz","integrity":"sha512-AAAA","os":["win32"],"optional":true},
          "node_modules/d": {"version":"1.0.0","resolved":"https://registry.npmjs.org/d/-/d-1.0.0.tgz","integrity":"sha512-AAAA","cpu":["!arm","!ia32"]}
        }}"#;
        let (files, scripts) = npm_files(lock).unwrap();
        let places: Vec<(&str, &str)> = files.iter().map(|(p, f)| (p.as_str(), f.url.as_str())).collect();
        assert_eq!(
            places,
            [
                ("node_modules/a", "https://registry.npmjs.org/a/-/a-1.0.0.tgz"),
                ("node_modules/a/node_modules/b", "https://registry.npmjs.org/b/-/b-2.0.0.tgz#node_modules/a/node_modules/b"),
                ("node_modules/d", "https://registry.npmjs.org/d/-/d-1.0.0.tgz"),
            ]
        );
        assert_eq!(scripts, ["a"]);
        assert!(npm_files(r#"{"packages":{"node_modules/g":{"resolved":"git+ssh://x","integrity":"sha512-AA"}}}"#).is_err());
    }

    #[test]
    fn go_sums_files_and_a_proxys_lists() {
        let sum = "golang.org/x/text v0.3.0 h1:AAA=\ngolang.org/x/text v0.3.0/go.mod h1:BBB=\ngithub.com/BurntSushi/toml v1.0.0/go.mod h1:CCC=\n";
        let items = go_sum_files(sum, "https://proxy.golang.org");
        let rels: Vec<&str> = items.iter().map(|i| i.rel.as_str()).collect();
        assert_eq!(rels, ["github.com/!burnt!sushi/toml/@v/v1.0.0.mod", "golang.org/x/text/@v/v0.3.0.mod", "golang.org/x/text/@v/v0.3.0.zip"]);
        assert_eq!(items[2].file.check, Check::GoH1 { zip: true, h1: "h1:AAA=".into() });
        let extras: BTreeMap<String, String> = go_proxy_extras(&items).into_iter().map(|(r, d)| (r, String::from_utf8(d).unwrap())).collect();
        assert_eq!(extras["github.com/!burnt!sushi/toml/@v/v1.0.0.info"], "{\"Version\":\"v1.0.0\",\"Time\":\"1980-01-01T00:00:00Z\"}\n");
        assert_eq!(extras["golang.org/x/text/@v/list"], "v0.3.0\n");
        assert_eq!(extras.len(), 4);
        assert_eq!(go_unescape("!burnt!sushi"), "BurntSushi");
        let go_mod = b"module example.org/m\n";
        let f = File { url: "https://p/m/@v/v1.mod".into(), name: "v1.mod".into(), sha256: None, check: Check::GoH1 { zip: false, h1: crate::vendor::go_h1(&mut [("go.mod".into(), go_mod.to_vec())]) } };
        assert!(checked(&f, go_mod).is_ok() && checked(&f, b"module other\n").is_err());
    }

    #[test]
    fn integrity_is_checked() {
        let data = b"hello";
        let s = format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(Sha512::digest(data)));
        let f = File { url: "https://x/a.tgz".into(), name: "a.tgz".into(), sha256: None, check: integrity(&s).unwrap() };
        assert!(checked(&f, data).is_ok());
        assert!(checked(&f, b"other").is_err());
    }

    #[test]
    fn a_sets_places_stay_inside_it() {
        assert!(good_rel("a/b.whl") && good_rel("node_modules+x.tgz"));
        for bad in ["", "/a", "a/../b", "a//b", "./a"] {
            assert!(!good_rel(bad), "{bad}");
        }
    }

    #[test]
    fn elves_for_here_only() {
        let mut e = Elves::default();
        e.add("not-elf", b"just some text that is long enough to be looked at, yes it is......");
        assert!(!e.any);
        assert_eq!(normalize("/nix/store/abc-x/bin/../lib"), "/nix/store/abc-x/lib");
    }
}
