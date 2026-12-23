//! A tap's formula built on Linux by its own `install`: for one with no bottle that does more
//! than put files in place (made.rs), or that nami can't read as data (tap.rs).
//!
//! Its file is Ruby from someone's tap, so it's shown whole and runs only once someone said yes
//! to exactly that file, as an AUR package's does. Homebrew's own formula code (Homebrew/brew's
//! Library, at the commit nami pins, with nixpkgs' Ruby) loads and runs it in nami's build
//! sandbox: no network, nothing of this computer to see, and only the build's own folder to
//! write to. nami fetches the downloads, resources and patches it names first, each held to
//! its sha256. What it builds with and depends on are Homebrew's bottles, in the same places
//! as here; the compiler is nixpkgs', whose glibc the bottles run with.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Keg, Prefix};
use crate::build::Builder;
use crate::index::Index;
use crate::langs::{Cx, Job};
use crate::store::Store;

/// Where it is in the JSON nami makes of such a formula.
pub const KEY: &str = "nami_build";
/// nami.lock's record of the file said yes to, in a formula's `inputs`.
pub const FILE: &str = "formula-file:";
/// Between nami and Homebrew's code: what it loads and runs.
const DRIVER: &str = concat!(include_str!("../casks/brew_env.rb"), include_str!("formula.rb"));
/// What the compiler's own set has already: Homebrew's aren't poured for a build.
const IN_STDENV: &[&str] = &["gcc", "binutils", "glibc", "make", "gawk", "gnu-sed", "coreutils", "gnu-tar", "gzip", "patch", "linux-headers@5.15", "linux-headers@6.8", "bash", "grep", "diffutils", "findutils"];

/// A file it's built from: its address, and the sha256 its formula names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Download {
    pub url: String,
    pub sha256: String,
}

/// What building a formula takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Build {
    /// The formula's file.
    pub file: String,
    pub downloads: Vec<Download>,
    /// Formulae it's built with, not needed once it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// `owner/tap/name`, and the tap's commit: where what it's built with may be too.
    #[serde(default)]
    pub of: String,
    #[serde(default)]
    pub commit: String,
}

impl Build {
    /// The same file built from the same downloads, whatever commit its tap is at.
    pub fn mark(&self) -> String {
        crate::catalog::sha256_hex(serde_json::to_string(&(&self.file, &self.downloads, &self.with)).unwrap_or_default().as_bytes())
    }

    pub fn digest(&self) -> String {
        crate::casks::ruby::digest(&self.file)
    }
}

/// Homebrew's own code at the commit nami pins, in the store: `Library` in it.
pub fn library(store: &Store) -> Result<String> {
    let cache = store.cache_dir().join("homebrew");
    std::fs::create_dir_all(&cache)?;
    let lib = crate::casks::ruby::library_in(&cache).map_err(|e| anyhow::anyhow!("{}", format!("{e:#}").replace("cask code", "formula code")))?;
    let known = cache.join(".library-path");
    if let Some(p) = std::fs::read_to_string(&known).ok().map(|p| p.trim().to_string()).filter(|p| p.contains(&crate::casks::ruby::BREW_COMMIT[..12]) && store.is_valid(crate::store::base_name(p))) {
        return Ok(p);
    }
    // (Its own place beside bin/, where Homebrew's code looks for the rest.)
    let path = store.add_path(lib.parent().context("Homebrew's Library")?, &format!("homebrew-{}", &crate::casks::ruby::BREW_COMMIT[..12]))?;
    std::fs::write(&known, &path)?;
    Ok(path)
}

/// What each run starts with: Homebrew's prefix, `env` where scripts look for it.
const START: &str = r#"P=/home/linuxbrew/.linuxbrew
mkdir -p $P/{Cellar,opt,bin,sbin,lib,include,share,etc,var} /usr/bin /build/scratch
[ -e /usr/bin/env ] || ln -s "$(command -v env)" /usr/bin/env
brew() { # mode, last argument
  local keep=() v
  for v in ${!NIX_@} PKG_CONFIG_PATH ACLOCAL_PATH SOURCE_DATE_EPOCH; do [ "$v" = NIX_ENFORCE_PURITY ] || [ -z "${!v-}" ] || keep+=("$v=${!v}"); done
  env -i "${keep[@]}" HOME=/build/scratch/home TMPDIR=/build/scratch/tmp LC_ALL=C.UTF-8 PATH="$PATH" NAMI_PATH="$P/bin:$P/sbin:$PATH" \
    ruby --disable=gems,rubyopt -W0 /build/nami-formula.rb "$1" "$library/Library" "/build/$formula.rb" /build/scratch $P "$2"
}
"#;

const READ: &str = "brew json /build/out.json\nmkdir -p \"$out\"\ncp /build/out.json \"$out/\"\n";

/// Puts the kegs it needs in the sandbox's prefix, linked as `brew link` would, builds, and
/// takes the new keg out, with what it put in the prefix's etc and var as a bottle carries it.
const BUILD: &str = r#"ln -s "$(echo "$glibc"/lib/ld-linux-*.so.*)" $P/lib/ld.so
for l in "$gcclib"/lib/*.so*; do ln -sf "$l" $P/lib/; done
while IFS=$'\t' read -r name version path; do
  mkdir -p "$P/Cellar/$name"
  cp -a --no-preserve=ownership "$path" "$P/Cellar/$name/$version"
  chmod -R u+w "$P/Cellar/$name/$version"
  ln -s "../Cellar/$name/$version" "$P/opt/$name"
  for d in bin sbin lib include share; do
    if [ -d "$P/Cellar/$name/$version/$d" ]; then cp -rsn "$P/Cellar/$name/$version/$d/." "$P/$d/" 2>/dev/null || true; fi
  done
  NIX_LDFLAGS="${NIX_LDFLAGS-} -rpath $P/opt/$name/lib"
  export PKG_CONFIG_PATH="$P/opt/$name/lib/pkgconfig:$P/opt/$name/share/pkgconfig:${PKG_CONFIG_PATH-}"
  export ACLOCAL_PATH="$P/opt/$name/share/aclocal:${ACLOCAL_PATH-}"
done < /build/kegs
export NIX_LDFLAGS="${NIX_LDFLAGS-} -rpath $P/lib"
brew build /build/files.json
mkdir -p "$out"
cp -a "$P/Cellar/$formula" "$out/keg"
for d in etc var; do
  if [ -n "$(ls -A $P/$d)" ]; then mkdir -p "$out"/keg/*/.bottle; cp -a $P/$d "$(echo "$out"/keg/*)/.bottle/$d"; fi
done
"#;

fn job(cx: &Cx, name: &str, version: &str, script: &str, file: &str, library: &str) -> Job {
    let mut j = Job::new(name, version, &format!("{START}{script}"));
    let _ = cx;
    j.tools = ["ruby_4_0", "unzip", "zstd", "which", "file", "perl", "m4", "bc", "texinfo"].map(String::from).to_vec();
    j.strip = false;
    j.files = vec![("nami-formula.rb".into(), DRIVER.into()), (format!("{}.rb", short(name)), file.into())];
    j.env = BTreeMap::from([("library".to_string(), library.to_string()), ("formula".into(), short(name).into()), ("dontFixup".into(), "1".into())]);
    j.inputs = vec![library.to_string()];
    j
}

fn short(job: &str) -> &str {
    job.strip_prefix("formula-").unwrap_or(job)
}

/// The formula whose file is `text`, as Homebrew's code reads it, in the JSON its API would
/// have, with what building it takes under [`KEY`]. Its file must have been said yes to.
pub fn evaluate(store: &Store, tap: &crate::casks::tap::Tap, text: &str) -> Result<Value> {
    let index = Index::load(store).context("a formula is built with what nami's catalog has")?;
    let builder = Builder::new(store, &index);
    let cx = Cx::new(&builder, &index);
    let name = &tap.token;
    let lib = library(store)?;
    let j = job(&cx, &format!("formula-{name}"), "read", READ, text, &lib);
    let out = j.run(&cx).with_context(|| format!("Homebrew's formula code couldn't read {name}; nothing was installed"))?;
    let mut v: Value = serde_json::from_slice(&std::fs::read(store.phys(&out).join("out.json"))?).context("Homebrew's formula code made JSON nami can't read")?;
    ensure!(v.get("name").and_then(Value::as_str) == Some(name), "the file is a formula other than {name}");
    v["full_name"] = tap.address().into();
    v["tap"] = tap.name().into();
    // One with a bottle for this computer, in a file nami couldn't read, is poured after all.
    let here = crate::casks::Platform::here();
    if super::bottle::Formula::read(&v, &here).is_ok_and(|f| super::bottle::pick(&f.bottles, &here).is_some()) {
        return Ok(v);
    }
    let mut downloads = Vec::new();
    for d in v.get("downloads").and_then(Value::as_array).cloned().unwrap_or_default() {
        let get = |k: &str| d.get(k).and_then(Value::as_str).map(str::to_string);
        let (url, what) = (get("url").unwrap_or_default(), get("name").filter(|n| !n.is_empty() && n != name).map(|n| format!("its {n}")).unwrap_or_else(|| "its source".into()));
        ensure!(d.get("git").and_then(Value::as_bool) != Some(true), "{name} can't be built: {what} is fetched with git ({url}), and nami builds formulae only from downloads with a sha256");
        ensure!(d.get("plain").and_then(Value::as_bool) == Some(true) && (url.starts_with("https://") || url.starts_with("http://")), "{name} can't be built: {what} is fetched in a way nami doesn't do ({url})");
        let sha = get("sha256").map(|s| s.to_ascii_lowercase()).filter(|s| crate::keep::is_sha256(s));
        let Some(sha256) = sha else { bail!("{name} can't be built: {what} has no sha256 ({url})") };
        if !downloads.iter().any(|x: &Download| x.url == url) {
            downloads.push(Download { url, sha256 });
        }
    }
    ensure!(!downloads.is_empty(), "{name} names nothing to build it from");
    let with: Vec<String> = v.get("build_dependencies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|d| !IN_STDENV.contains(d)).map(String::from).collect();
    v[KEY] = serde_json::to_value(Build { file: text.to_string(), downloads, with, of: tap.address(), commit: String::new() })?;
    Ok(v)
}

/// Builds `k` in the sandbox: the store path with its keg at `keg/<version>`. `needs`: the kegs
/// in the prefix it's built with and depends on, each before what needs it.
pub fn build(store: &Store, k: &Keg, b: &Build, needs: &[Keg], px: &Prefix, runtime: &[String; 2]) -> Result<PathBuf> {
    ensure!(px.root == Path::new("/home/linuxbrew/.linuxbrew"), "nami builds formulae only for /home/linuxbrew/.linuxbrew");
    let index = Index::load(store).context("a formula is built with what nami's catalog has")?;
    let builder = Builder::new(store, &index);
    let cx = Cx::new(&builder, &index);
    let lib = library(store)?;
    // Each download by the name its address ends in, in a folder of its own.
    let items: Vec<crate::prefetch::Item> = b
        .downloads
        .iter()
        .enumerate()
        .map(|(n, d)| {
            let last = d.url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').rsplit('/').next().unwrap_or_default();
            let last: String = crate::recipe::upstream::url_decode(last).chars().map(|c| if c.is_ascii_alphanumeric() || "._+-@".contains(c) { c } else { '-' }).collect();
            let last = if last.trim_matches('.').is_empty() { "download".to_string() } else { last };
            crate::prefetch::Item { rel: format!("{n}/{last}"), file: crate::prefetch::File { name: k.name.clone(), url: d.url.clone(), sha256: Some(d.sha256.clone()), check: crate::prefetch::Check::None }, local: None }
        })
        .collect();
    let (files, _) = crate::prefetch::fetch_tree(store, &format!("{}-{}-sources", k.name, k.version), &items, &|_| Vec::new())?;
    let given: BTreeMap<&str, String> = b.downloads.iter().zip(&items).map(|(d, i)| (d.url.as_str(), format!("{files}/{}", i.rel))).collect();
    let mut rows = String::new();
    let mut inputs = vec![files.clone(), runtime[0].clone(), runtime[1].clone()];
    for n in needs {
        let path = store.add_path(&px.keg(n), &crate::build::sanitize(&format!("keg-{}-{}", n.name, n.version)))?;
        rows += &format!("{}\t{}\t{path}\n", n.name, n.version);
        inputs.push(path);
    }
    crate::say!("Building {} {} from source, in a sandbox with no network", k.name, k.version);
    let mut j = job(&cx, &format!("formula-{}", k.name), &k.version, BUILD, &b.file, &lib);
    j.files.push(("files.json".into(), serde_json::to_string(&given)?));
    j.files.push(("kegs".into(), rows));
    j.env.extend([("glibc".to_string(), runtime[0].clone()), ("gcclib".into(), runtime[1].clone())]);
    j.inputs.extend(inputs);
    j.inputs.sort();
    j.inputs.dedup();
    // (Go, Rust and Node fetch what a project names as it builds.)
    let fetches = b.with.iter().any(|w| ["go", "rust", "node", "rustup", "deno", "bun"].contains(&w.split('@').next().unwrap_or_default()));
    let why = if fetches { " (nami builds with no network access, and one like this often downloads more as it builds)" } else { "" };
    let out = j.run(&cx).with_context(|| format!("{} {} didn't build{why}; nothing was installed", k.name, k.version))?;
    let keg = store.phys(&out).join("keg").join(&k.version);
    ensure!(keg.is_dir(), "{}'s build made a keg of another version than {}", k.name, k.version);
    Ok(keg)
}

/// A keg from the store into `to` (which isn't there yet), writable, as a bottle unpacks.
pub fn copy(from: &Path, to: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (p, at, t) = (e.path(), to.join(e.file_name()), e.file_type()?);
        if t.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&p)?, &at)?;
        } else if t.is_dir() {
            copy(&p, &at)?;
        } else {
            std::fs::copy(&p, &at)?;
            let mode = p.metadata()?.permissions().mode();
            std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode | 0o200))?;
        }
    }
    Ok(())
}
