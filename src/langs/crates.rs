//! `crates:<name>`: a Rust program from crates.io, built as `cargo install --locked` builds
//! one. Its crate is held to crates.io's checksum; its crates are those its own Cargo.lock
//! pins (a crate that ships none gets one once, from cargo on this computer, and nami.lock
//! keeps every crate it chose). The build vendors them and runs cargo offline, with Rust from
//! nixpkgs. Compiling runs the crates' build scripts and macros (in the sandbox, with no
//! network), so `nami install` asks first.

use std::io::Read;

use anyhow::{bail, ensure, Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};
use crate::prefetch::{crate_of, crate_url, Check, File};

const API: &str = "https://crates.io/api/v1/crates";
const INDEX: &str = "https://index.crates.io";

/// crates.io's sparse index path of a crate: `3/r/rgb`, `ri/pg/ripgrep`.
pub fn index_path(name: &str) -> String {
    let n = name.to_lowercase();
    match n.len() {
        1 => format!("1/{n}"),
        2 => format!("2/{n}"),
        3 => format!("3/{}/{n}", &n[..1]),
        _ => format!("{}/{}/{n}", &n[..2], &n[2..4]),
    }
}

/// The sparse index's line for `version`: (its sha256, yanked).
pub fn index_entry(text: &str, version: &str) -> Option<(String, bool)> {
    text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v["vers"].as_str() == Some(version)).and_then(|v| Some((v["cksum"].as_str()?.to_string(), v["yanked"].as_bool().unwrap_or(false))))
}

/// The newest version crates.io has that isn't a pre-release or yanked.
fn newest(store: &crate::store::Store, name: &str) -> Result<String> {
    let v = super::get_json(store, &format!("{API}/{name}"))?.with_context(|| format!("crates.io has no crate called {name}"))?;
    let c = &v["crate"];
    c["max_stable_version"].as_str().filter(|s| !s.is_empty()).or(c["max_version"].as_str()).map(String::from).with_context(|| format!("crates.io has no version of {name}"))
}

/// A crate's Cargo.lock, when its .crate has one.
pub fn shipped_lock(crate_gz: &[u8]) -> Result<Option<String>> {
    let mut found = None;
    crate::deb::each_entry(flate2::read::GzDecoder::new(crate_gz), |e, r| {
        if e.path.split('/').count() == 2 && e.path.ends_with("/Cargo.lock") {
            let mut s = String::new();
            r.take(64 << 20).read_to_string(&mut s)?;
            found = Some(s);
        }
        Ok(())
    })?;
    Ok(found)
}

/// A version's numbers, for comparing (`1.96` is 1.96.0); None for a pre-release.
fn numbers(v: &str) -> Option<Vec<u64>> {
    if v.contains('-') {
        return None;
    }
    let mut n: Vec<u64> = v.split('+').next()?.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    n.resize(3, 0);
    Some(n)
}

/// The Rust each version needs (`rust_version` in the sparse index), by version.
fn rust_needed(text: &str, version: &str) -> Option<String> {
    text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v["vers"].as_str() == Some(version)).and_then(|v| v["rust_version"].as_str().map(String::from))
}

/// The newest version that isn't a pre-release or yanked and builds with Rust `rust` (its
/// `rust_version` no newer).
pub fn newest_for(text: &str, rust: &[u64]) -> Option<String> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| !v["yanked"].as_bool().unwrap_or(false))
        .filter_map(|v| {
            let vers = v["vers"].as_str()?.to_string();
            let n = numbers(&vers)?;
            let fits = v["rust_version"].as_str().and_then(numbers).is_none_or(|need| need.as_slice() <= rust);
            fits.then_some((n, vers))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, v)| v)
}

/// The catalog's Rust: its version, as numbers and as said.
fn catalog_rust(cx: &Cx) -> Option<(Vec<u64>, String)> {
    let name = cx.index.get("rustc").ok()?.name.clone();
    let said = name.rsplit('-').next()?.to_string();
    Some((numbers(&said)?, said))
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let store = cx.store;
    let index = super::get_text(store, &format!("{INDEX}/{}", index_path(&spec.name)))?.with_context(|| format!("crates.io has no crate called {}", spec.name))?;
    let rust = catalog_rust(cx);
    let mut notes = Vec::new();
    let version = match &spec.version {
        Some(v) => v.clone(),
        None => {
            let newest = newest(store, &spec.name)?;
            match &rust {
                // The newest the catalog's Rust builds: an older one when the newest needs a newer Rust.
                Some((r, said)) => match newest_for(&index, r) {
                    Some(v) if v != newest => {
                        let need = rust_needed(&index, &newest).unwrap_or_default();
                        notes.push(format!("{} {newest} needs Rust {need}, and nixpkgs here has Rust {said}: nami builds {v}, the newest it can", spec.name));
                        v
                    }
                    Some(v) => v,
                    None => bail!("every version of {} needs a newer Rust than nixpkgs here has ({said})", spec.name),
                },
                None => newest,
            }
        }
    };
    let (sum, yanked) = index_entry(&index, &version).with_context(|| format!("crates.io has no {} {version}", spec.name))?;
    ensure!(!yanked, "{} {version} is yanked on crates.io (taken back by its authors)", spec.name);
    if let (Some((r, said)), Some(need)) = (&rust, rust_needed(&index, &version)) {
        ensure!(numbers(&need).is_none_or(|n| n.as_slice() <= r.as_slice()), "{} {version} needs Rust {need}, and nixpkgs here has Rust {said}; an older version builds (crates:{}@<version>)", spec.name, spec.name);
    }
    let url = crate_url(&spec.name, &version);
    let mut data = Vec::new();
    store.http().get(&url).call().map_err(|e| anyhow::anyhow!("fetching {url}: {e}"))?.into_reader().take(1 << 30).read_to_end(&mut data)?;
    let got = crate::prefetch::hex(&<sha2::Sha256 as sha2::Digest>::digest(&data));
    ensure!(got == sum, "{url} isn't the crate crates.io's index names (its sha256 is {got}, not {sum})");
    let lock = match shipped_lock(&data)? {
        Some(l) => l,
        None => {
            notes.push(format!("{} {version} ships no Cargo.lock: nami pinned the newest crates that fit, once, in nami.lock", spec.name));
            generate_lock(cx, &data)?
        }
    };
    let mut files = vec![File { url, name: format!("{}-{version}.crate", spec.name), sha256: Some(sum), check: Check::None }];
    files.extend(crate::prefetch::cargo_files(&lock)?.into_iter().filter(|f| crate_of(&f.url) != Some((spec.name.clone(), version.clone()))));
    let count = files.len();
    let runs = vec![format!("compiles {count} crate{} with cargo in nami's build sandbox (no network): their build scripts (build.rs) and macros run there", if count == 1 { "" } else { "s" })];
    Ok(Resolved { version, files, runs, notes, count, ..Default::default() })
}

/// Cargo.lock for a crate that ships none: cargo's newest that fit, from crates.io's index.
fn generate_lock(cx: &Cx, crate_gz: &[u8]) -> Result<String> {
    let cargo = cx.tool("cargo")?;
    let rustc = cx.tool("rustc")?;
    let scratch = Scratch::new("crates")?;
    let src = scratch.path().join("src");
    crate::archive::unpack_bytes(crate_gz, &src, true)?;
    let mut cmd = host_command(cx, &cargo.join("bin/cargo"), &[cargo.clone(), rustc], &scratch)?;
    cmd.current_dir(&src).args(["generate-lockfile"]).env("CARGO_HOME", scratch.path().join("cargo-home")).env("CARGO_TERM_COLOR", "never");
    run_host(cmd, "cargo generate-lockfile")?;
    std::fs::read_to_string(src.join("Cargo.lock")).context("cargo wrote no Cargo.lock")
}

const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home CARGO_HOME=$NIX_BUILD_TOP/cargo-home vendor=$NIX_BUILD_TOP/vendor CARGO_TERM_COLOR=never
@vendor@
mkdir -p $NIX_BUILD_TOP/src
tar -xzf "$set/$NAMI_CRATE" -C $NIX_BUILD_TOP/src --strip-components=1 --no-same-owner
cd $NIX_BUILD_TOP/src
[ -f Cargo.lock ] || cargo generate-lockfile --offline
cargo install --path . --root "$out" --offline --locked --no-track -j "$NIX_BUILD_CORES"
rm -f "$out/.crates.toml" "$out/.crates2.json"
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let mut rows = Vec::new();
    let mut root = None;
    let mut libs: Vec<String> = Vec::new();
    for f in &r.files {
        let (name, version) = crate_of(&f.url).with_context(|| format!("{what}: {} isn't a crate from crates.io", f.url))?;
        if name == spec.name && version == r.version {
            root = Some(format!("{name}-{version}.crate"));
            continue;
        }
        // A -sys crate links a library: nixpkgs' (build_names.yaml), found with pkg-config.
        if let Some(Some(attr)) = crate::recipe::names::build_names().crates.get(&name)
            && !libs.contains(attr)
        {
            libs.push(attr.clone());
        }
        let sha = f.sha256.clone().with_context(|| format!("{what}: {} has no checksum", f.url))?;
        rows.push(vec![name, version, sha]);
    }
    let Some(root) = root else { bail!("{what}: nami.lock has no {} {}", spec.name, r.version) };
    let rel = |f: &crate::prefetch::File| -> Result<String> {
        let (n, v) = crate_of(&f.url).with_context(|| format!("{what}: {} isn't a crate from crates.io", f.url))?;
        Ok(format!("{n}-{v}.crate"))
    };
    let (set, _) = super::fetch_set(cx, &format!("crates-{}-{}-crates", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    let mut job = Job::new(&format!("crates-{}", spec.short()), &r.version, &SCRIPT.replace("@vendor@", crate::prefetch::CARGO_VENDOR_SH));
    job.tools = vec!["cargo".into(), "rustc".into()];
    if !libs.is_empty() {
        job.tools.push("pkg-config".into());
    }
    job.libs = libs;
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.files = vec![(".crates".into(), super::lines(&rows))];
    job.env.insert("NAMI_CRATE".into(), root);
    job.run(cx)
}

// ---------- search and info ----------

pub fn search(store: &crate::store::Store, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    let q: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let Some(v) = super::get_json(store, &format!("{API}?q={q}&per_page={}", limit.min(100)))? else { return Ok(Vec::new()) };
    Ok(v["crates"].as_array().into_iter().flatten().filter_map(|c| item(c, None)).collect())
}

fn item(c: &serde_json::Value, license: Option<String>) -> Option<crate::query::Item> {
    let name = c["name"].as_str()?;
    let version = c["max_stable_version"].as_str().filter(|s| !s.is_empty()).or(c["max_version"].as_str())?;
    let s = |k: &str| c[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Some(super::item(Lang::Crates, name, version, s("description"), s("homepage").or_else(|| s("repository")), license, false))
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let Some(v) = super::get_json(store, &format!("{API}/{}", spec.name))? else { return Ok(None) };
    let wanted = spec.version.clone().or_else(|| v["crate"]["max_stable_version"].as_str().map(String::from));
    let license = v["versions"].as_array().into_iter().flatten().find(|x| x["num"].as_str() == wanted.as_deref()).and_then(|x| x["license"].as_str().map(String::from));
    let mut i = item(&v["crate"], license);
    if let (Some(i), Some(w)) = (i.as_mut(), &spec.version) {
        i.version = w.clone();
        i.name = format!("{}-{w}", spec.name);
    }
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sparse_index() {
        assert_eq!(index_path("a"), "1/a");
        assert_eq!(index_path("cc"), "2/cc");
        assert_eq!(index_path("rgb"), "3/r/rgb");
        assert_eq!(index_path("RipGrep"), "ri/pg/ripgrep");
        let text = format!("{{\"name\":\"x\",\"vers\":\"1.0.0\",\"cksum\":\"{}\",\"yanked\":true}}\n{{\"name\":\"x\",\"vers\":\"1.0.1\",\"cksum\":\"{}\",\"yanked\":false}}\n", "a".repeat(64), "b".repeat(64));
        assert_eq!(index_entry(&text, "1.0.1"), Some(("b".repeat(64), false)));
        assert_eq!(index_entry(&text, "1.0.0").map(|e| e.1), Some(true));
        assert_eq!(index_entry(&text, "2.0.0"), None);
    }

    #[test]
    fn the_newest_this_rust_builds() {
        let text = [
            r#"{"name":"x","vers":"1.0.0","cksum":"a","yanked":false}"#,
            r#"{"name":"x","vers":"1.1.0","cksum":"a","yanked":false,"rust_version":"1.80"}"#,
            r#"{"name":"x","vers":"1.2.0","cksum":"a","yanked":true,"rust_version":"1.80"}"#,
            r#"{"name":"x","vers":"2.0.0-rc.1","cksum":"a","yanked":false,"rust_version":"1.80"}"#,
            r#"{"name":"x","vers":"1.10.0","cksum":"a","yanked":false,"rust_version":"1.96"}"#,
        ]
        .join("\n");
        assert_eq!(newest_for(&text, &[1, 96, 0]).as_deref(), Some("1.10.0"));
        assert_eq!(newest_for(&text, &[1, 95, 0]).as_deref(), Some("1.1.0"));
        assert_eq!(newest_for(&text, &[1, 70, 0]).as_deref(), Some("1.0.0"));
        assert_eq!(rust_needed(&text, "1.10.0").as_deref(), Some("1.96"));
        assert_eq!(numbers("1.96"), Some(vec![1, 96, 0]));
        assert_eq!(numbers("2.0.0-rc.1"), None);
    }

    #[test]
    fn a_crates_own_lock_is_found() {
        let dir = std::env::temp_dir().join(format!("nami-crate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x-1.0.0")).unwrap();
        std::fs::write(dir.join("x-1.0.0/Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        std::fs::write(dir.join("x-1.0.0/Cargo.lock"), "version = 3\n").unwrap();
        let out = std::process::Command::new("tar").arg("-czf").arg(dir.join("x.crate")).arg("-C").arg(&dir).arg("x-1.0.0").status().unwrap();
        assert!(out.success());
        let data = std::fs::read(dir.join("x.crate")).unwrap();
        assert_eq!(shipped_lock(&data).unwrap().as_deref(), Some("version = 3\n"));
        std::fs::remove_file(dir.join("x-1.0.0/Cargo.lock")).unwrap();
        std::process::Command::new("tar").arg("-czf").arg(dir.join("x.crate")).arg("-C").arg(&dir).arg("x-1.0.0").status().unwrap();
        assert_eq!(shipped_lock(&std::fs::read(dir.join("x.crate")).unwrap()).unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
