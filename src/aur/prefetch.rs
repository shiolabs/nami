//! What a PKGBUILD's build would download itself, fetched before it, as its project's lock
//! file pins it, so the build runs with no network (as nixpkgs' buildRustPackage,
//! buildGoModule and fetchNpmDeps do):
//!
//! - Rust: Cargo.lock's crates, each checked against its checksum, in a vendor folder that
//!   Cargo reads in place of crates.io (/build/.cargo/config.toml, found from anywhere in
//!   the build), so `cargo fetch --locked` and `cargo build --frozen` work offline.
//! - Go: go.sum's modules, each checked against its h1: hash, as a file:// module proxy
//!   (GOPROXY), so `go mod download` and `go build` work offline.
//! - Node.js: package-lock.json's packages, each checked against its integrity, in npm's
//!   cache (npm_config_cache, offline), so `npm ci` and `npm install` work offline.
//!
//! The lock files are read from the PKGBUILD's sources before the build: its archives, its
//! git sources at their pinned commit, and files beside the PKGBUILD. Only for a build that
//! uses the tool (its makedepends name it). The files are fetched by crate::prefetch, as the
//! language tools' are: held to their hashes, kept by `keep:`, recorded in nami.lock.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use crate::store::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tool {
    Cargo,
    Go,
    Npm,
}

/// The tools a build's makedepends name, by Arch's names.
pub fn tools(makedepends: &[String]) -> Vec<Tool> {
    let mut out = Vec::new();
    for d in makedepends {
        let n = super::srcinfo::dep_name(d);
        let t = match n {
            "rust" | "cargo" | "rustup" | "rust-nightly" | "cargo-nightly" => Tool::Cargo,
            "go" | "go-tools" => Tool::Go,
            _ if n == "npm" || n == "nodejs" || n.starts_with("nodejs-") || n == "pnpm" || n == "yarn" => Tool::Npm,
            _ => continue,
        };
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out.sort();
    out
}

/// The lock files a tool reads.
fn lock_names(t: Tool) -> &'static [&'static str] {
    match t {
        Tool::Cargo => &["Cargo.lock"],
        Tool::Go => &["go.sum"],
        Tool::Npm => &["package-lock.json", "npm-shrinkwrap.json"],
    }
}

/// A lock file's path worth reading: near the top, not a dependency's or a test's.
pub fn wanted(path: &str, tools: &[Tool]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let parts: Vec<&str> = path.split('/').collect();
    let skip = ["node_modules", "vendor", "third_party", "thirdparty", "test", "tests", "testdata", "examples", "example", "fixtures", "docs", "target"];
    parts.len() <= 3 && !parts.iter().any(|p| skip.contains(p)) && tools.iter().any(|t| lock_names(*t).contains(&name))
}

/// Each tool's lock files: (where, text), the shallowest first.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Locks(pub BTreeMap<Tool, Vec<(String, String)>>);

impl Locks {
    pub fn add(&mut self, path: &str, data: &[u8]) {
        let name = path.rsplit('/').next().unwrap_or(path);
        let Some(t) = [Tool::Cargo, Tool::Go, Tool::Npm].into_iter().find(|t| lock_names(*t).contains(&name)) else { return };
        let Ok(text) = std::str::from_utf8(data) else { return };
        let list = self.0.entry(t).or_default();
        if !list.iter().any(|(_, t)| t == text) {
            list.push((path.to_string(), text.to_string()));
            list.sort_by_key(|(p, _)| p.matches('/').count());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.values().all(Vec::is_empty)
    }
}

/// What the build gets: store paths, and the shell lines that put them where its tools look.
#[derive(Debug, Default, Clone)]
pub struct Prefetched {
    pub inputs: Vec<String>,
    pub script: String,
    /// Lists the script reads, by their names in /build.
    pub files: Vec<(String, String)>,
    /// nixpkgs' packages its dependencies build against (a crate's C library), by attribute.
    pub libs: Vec<String>,
}

/// Every tool's dependencies fetched, each as its lock file pins it, by crate::prefetch: each
/// file held to its hash, kept by `keep:` and noted for nami.lock (whose sha256s, `pins`, it's
/// held to from then on), all of a tool's in one folder in the store.
pub fn fetch(store: &Store, locks: &Locks, pins: &[crate::lock::Download], what: &str) -> Result<Prefetched> {
    use crate::prefetch::{fetch_tree, Item};
    let mut out = Prefetched::default();
    // nami.lock's sha256 of a file, where it has one: then your keep can give it.
    let pinned = |items: Vec<Item>| -> Vec<Item> {
        items
            .into_iter()
            .map(|mut i| {
                if let Some(d) = pins.iter().find(|d| d.url == i.file.url) {
                    i.file.sha256 = Some(d.sha256.clone());
                }
                i
            })
            .collect()
    };
    for (tool, list) in &locks.0 {
        let Some((first, _)) = list.first() else { continue };
        match tool {
            Tool::Cargo => {
                // One vendor folder: the top Cargo.lock's (a workspace has one).
                let text = &list[0].1;
                let crates = crate::vendor::cargo_lock(text).with_context(|| format!("{what}: its {first}"))?;
                for c in &crates {
                    if let Some(Some(attr)) = crate::recipe::names::build_names().crates.get(&c.name)
                        && !out.libs.contains(attr)
                    {
                        out.libs.push(attr.clone());
                    }
                }
                if crates.iter().any(|c| matches!(c.from, crate::vendor::CrateSource::Git { .. })) {
                    // A crate from git: vendor.rs fetches its forge's tarball of the commit.
                    let cargo = with_pins(pins, |p| crate::vendor::cargo(store, text, p)).with_context(|| format!("{what}: the crates its {first} pins"))?;
                    out.script += &format!("mkdir -p /build/.cargo\ncat > /build/.cargo/config.toml <<'NAMI_EOF'\n{}\n[net]\noffline = true\nNAMI_EOF\n", cargo.config);
                    out.inputs.push(cargo.path);
                } else {
                    let files = crate::prefetch::cargo_files(text).with_context(|| format!("{what}: its {first}"))?;
                    let items: Vec<Item> = files.into_iter().map(|f| Item { rel: f.name.clone(), file: f, local: None }).collect();
                    let listed: String = crates.iter().filter_map(|c| match &c.from {
                        crate::vendor::CrateSource::Registry(sum) => Some(format!("{}\t{}\t{sum}\n", c.name, c.version)),
                        _ => None,
                    }).collect();
                    let (set, _) = fetch_tree(store, "aur-crates", &pinned(items), &|_| Vec::new()).with_context(|| format!("{what}: the crates its {first} pins"))?;
                    // Cargo's config where Cargo finds it from anywhere in the build (/build/.cargo),
                    // whatever CARGO_HOME the PKGBUILD sets.
                    out.files.push((".crates".into(), listed));
                    out.script += &format!("(export set={set} vendor=/build/.cargo-vendor CARGO_HOME=/build/.cargo\n{}\n)\n", crate::prefetch::CARGO_VENDOR_SH);
                    out.inputs.push(set);
                }
                out.script += "export CARGO_NET_OFFLINE=true\n";
                crate::say!("{what}: Rust crates from its {first}, for a build with no network");
            }
            Tool::Go => {
                let sums: String = list.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
                let items = crate::prefetch::go_sum_files(&sums, "https://proxy.golang.org");
                if items.is_empty() {
                    continue;
                }
                let (proxy, _) = fetch_tree(store, "aur-go-modules", &pinned(items), &crate::prefetch::go_proxy_extras).with_context(|| format!("{what}: the Go modules its {first} pins"))?;
                crate::say!("{what}: Go modules from its {first}, for a build with no network");
                out.script += &format!("export GOPROXY=file://{proxy} GOSUMDB=off GONOSUMDB='*' GOTOOLCHAIN=local GOFLAGS=\"${{GOFLAGS:-}} -modcacherw\"\n");
                out.inputs.push(proxy);
            }
            Tool::Npm => {
                // Every package a lock names (its build's tools too), each as npm's cache keeps
                // a download: made into that cache in the build (NPM_CACHE_SH).
                let mut items: Vec<Item> = Vec::new();
                let mut listed = String::new();
                for (path, text) in list {
                    for p in crate::vendor::npm_lock(text).with_context(|| format!("{what}: its {path}"))? {
                        let crate::prefetch::Check::Integrity { algo, digest } = crate::prefetch::integrity(&p.integrity)? else { continue };
                        let h = crate::prefetch::hex(&digest);
                        let rel = format!("{algo}-{h}.tgz");
                        if items.iter().any(|i| i.rel == rel) {
                            continue;
                        }
                        use base64::Engine;
                        listed += &format!("{rel}\t{}\t{algo}-{}\t{algo}\t{h}\n", p.resolved, base64::engine::general_purpose::STANDARD.encode(&digest));
                        let name = p.resolved.rsplit('/').next().unwrap_or("package.tgz").to_string();
                        items.push(Item { rel, file: crate::prefetch::File { url: p.resolved.clone(), name, sha256: None, check: crate::prefetch::Check::Integrity { algo, digest } }, local: None });
                    }
                }
                let (set, _) = fetch_tree(store, "aur-npm-packages", &pinned(items), &|_| Vec::new()).with_context(|| format!("{what}: the npm packages its {first} pins"))?;
                crate::say!("{what}: npm packages from its {first}, for a build with no network");
                out.files.push((".npm-cache".into(), listed));
                out.script += "export npm_config_cache=/build/.npm npm_config_offline=true npm_config_audit=false npm_config_fund=false npm_config_update_notifier=false\n";
                out.script += &format!("(export set={set}\n{NPM_CACHE_SH})\n");
                out.script += NPM_SHIM;
                out.inputs.push(set);
            }
        }
    }
    Ok(out)
}

/// npm's cache at /build/.npm, from the set at $set: each tarball listed in /build/.npm-cache
/// (`<its name in the set>\t<address>\t<integrity>\t<algorithm>\t<hex>` a line) where npm keeps
/// content by its hash, and an index entry naming it by its address, as npm writes them.
const NPM_CACHE_SH: &str = r#"c=/build/.npm/_cacache
while IFS=$'\t' read -r rel url integrity algo hex; do
  [ -n "$rel" ] || continue
  content="$c/content-v2/$algo/${hex:0:2}/${hex:2:2}/${hex:4}"
  mkdir -p "${content%/*}"
  cp "$set/$rel" "$content"
  size=$(stat -c %s "$content")
  key="make-fetch-happen:request-cache:$url"
  entry=$(printf '{"key":"%s","integrity":"%s","time":0,"size":%s,"metadata":{"url":"%s","reqHeaders":{},"resHeaders":{},"options":{"compress":true}}}' "$key" "$integrity" "$size" "$url")
  bucket=$(printf '%s' "$key" | sha256sum | cut -c1-64)
  index="$c/index-v5/${bucket:0:2}/${bucket:2:2}/${bucket:4}"
  mkdir -p "${index%/*}"
  printf '\n%s\t%s' "$(printf '%s' "$entry" | sha1sum | cut -c1-40)" "$entry" >> "$index"
done < /build/.npm-cache
chmod -R u+w /build/.npm
"#;

/// Many PKGBUILDs give npm a cache of their own (`npm install --cache "$srcdir/npm-cache"`):
/// npm, run by them, reads the one fetched before the build instead.
const NPM_SHIM: &str = r#"if real=$(command -v npm); then
  mkdir -p /build/.nami-bin
  cat > /build/.nami-bin/npm <<NAMI_EOF
#!$BASH
# nami: the packages fetched before the build, whatever cache it's told to use.
args=(); skip=0
for a in "\$@"; do
  if [ \$skip = 1 ]; then skip=0; continue; fi
  case \$a in --cache) skip=1 ;; --cache=*) ;; *) args+=("\$a") ;; esac
done
exec "$real" "\${args[@]}"
NAMI_EOF
  chmod +x /build/.nami-bin/npm
  export PATH="/build/.nami-bin:$PATH"
fi
"#;

/// vendor.rs's pins (a recipe's nami.lock) from nami.lock's downloads; what it fetched by
/// address is noted for nami.lock.
fn with_pins<T>(pins: &[crate::lock::Download], f: impl FnOnce(&mut crate::lock::Pins) -> Result<T>) -> Result<T> {
    let dir = std::env::temp_dir().join(format!("nami-aur-pins-{}-{}", std::process::id(), crate::aur::hex(&rand_bytes())));
    fs::create_dir_all(&dir)?;
    let result = (|| {
        let sources: BTreeMap<&str, serde_json::Value> = pins.iter().map(|d| (d.url.as_str(), serde_json::json!({ "sha256": d.sha256 }))).collect();
        fs::write(dir.join("nami.lock"), serde_json::to_vec(&serde_json::json!({ "version": 1, "sources": sources }))?)?;
        let mut p = crate::lock::Pins::load(&dir)?;
        let r = f(&mut p)?;
        p.save()?;
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("nami.lock"))?)?;
        for (url, v) in raw["sources"].as_object().into_iter().flatten() {
            if let Some(sha) = v["sha256"].as_str() {
                // A git dependency's tarball, fetched now or by nami.lock's sha256.
                if !pins.iter().any(|d| d.url == *url) || url.contains("/archive/") {
                    crate::keep::note_fetched(url, sha);
                }
            }
        }
        Ok(r)
    })();
    let _ = crate::store::remove_tree(&dir);
    result
}

fn rand_bytes() -> [u8; 6] {
    let mut b = [0u8; 6];
    let _ = fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b));
    b
}

/// The lock files in a source: an archive (by its file in the store) or a folder.
pub fn from_archive(path: &Path, tools: &[Tool], locks: &mut Locks) -> Result<()> {
    let tree = crate::archive::peek(path, &|p| wanted(p, tools))?;
    for (p, data) in &tree.files {
        if wanted(p, tools) {
            locks.add(p, data);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_tools_a_build_uses() {
        let m = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(tools(&m(&["cargo", "git"])), [Tool::Cargo]);
        assert_eq!(tools(&m(&["go>=2:1.22", "rust", "nodejs-lts-iron", "npm"])), [Tool::Cargo, Tool::Go, Tool::Npm]);
        assert!(tools(&m(&["cmake", "gcc"])).is_empty());
    }

    #[test]
    fn lock_files_near_the_top() {
        let all = [Tool::Cargo, Tool::Go, Tool::Npm];
        assert!(wanted("Cargo.lock", &all));
        assert!(wanted("src-tauri/Cargo.lock", &all));
        assert!(wanted("go.sum", &[Tool::Go]));
        assert!(!wanted("go.sum", &[Tool::Cargo]), "a build without Go");
        assert!(!wanted("node_modules/x/package-lock.json", &all));
        assert!(!wanted("a/b/c/Cargo.lock", &all));
        assert!(!wanted("vendor/x/go.sum", &all));
        let mut l = Locks::default();
        l.add("sub/Cargo.lock", b"b");
        l.add("Cargo.lock", b"a");
        l.add("go.sum", b"x");
        l.add("other/go.sum", b"x");
        l.add("README", b"no");
        assert_eq!(l.0[&Tool::Cargo], [("Cargo.lock".to_string(), "a".to_string()), ("sub/Cargo.lock".to_string(), "b".to_string())], "the shallowest first");
        assert_eq!(l.0[&Tool::Go].len(), 1, "the same text once");
        assert!(!l.is_empty());
    }
}
