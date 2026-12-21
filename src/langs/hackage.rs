//! `hackage:<name>`: a Haskell program from Hackage, as `cabal install` builds one. cabal (from
//! nixpkgs, with nixpkgs' GHC) resolves it once: `cabal update` takes Hackage's index (signed,
//! checked by cabal), `cabal get` the package with its newest .cabal revision, and a dry run's
//! plan.json says every package, version, .cabal revision and flag, with the sha256 of each
//! tarball and revision. nami.lock keeps those files, the flags after a `#` on the tarball's
//! address. The build has no index: a folder of those tarballs, each with its revision in
//! place of its own .cabal, is cabal's only repository (file+noindex), every version and flag
//! fixed by constraints. Compiling runs the packages' Template Haskell, and their Setup.hs
//! where a build-type is Custom, so `nami install` asks first.

use std::collections::BTreeSet;

use anyhow::{bail, ensure, Context, Result};

use super::{host_command, run_host, Cx, Job, Lang, Resolved, Scratch, Spec};
use crate::prefetch::{Check, File};

pub const SITE: &str = "https://hackage.haskell.org";

/// A Hackage answer as JSON (Hackage says HTML unless asked for JSON).
fn get_json(store: &crate::store::Store, url: &str) -> Result<Option<serde_json::Value>> {
    match store.http().get(url).set("Accept", "application/json").timeout(std::time::Duration::from_secs(30)).call() {
        Ok(r) => Ok(Some(serde_json::from_str(&r.into_string()?).with_context(|| format!("reading {url}"))?)),
        Err(crate::net::Error::Status(404 | 410, _)) => Ok(None),
        Err(e) => bail!("asking {url}: {e}"),
    }
}

/// A tarball's address, and its .cabal revision's.
pub fn tarball_url(name: &str, version: &str) -> String {
    format!("{SITE}/package/{name}-{version}/{name}-{version}.tar.gz")
}

pub fn revision_url(name: &str, version: &str, revision: u32) -> String {
    format!("{SITE}/package/{name}-{version}/revision/{revision}.cabal")
}

/// (name, version, its .cabal file: true; its tarball: false) of an address of those two.
pub fn file_of(url: &str) -> Option<(String, String, bool)> {
    let rest = crate::prefetch::plain_url(url).strip_prefix(&format!("{SITE}/package/"))?;
    let (id, file) = rest.split_once('/')?;
    let (name, version) = id.rsplit_once('-')?;
    if file == format!("{id}.tar.gz") {
        Some((name.to_string(), version.to_string(), false))
    } else if file.strip_prefix("revision/").and_then(|r| r.strip_suffix(".cabal")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        Some((name.to_string(), version.to_string(), true))
    } else {
        None
    }
}

/// `1.10.2` is newer than `1.9`: Hackage's versions are numbers with dots.
pub fn version_key(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// A package's versions, newest first, from its `preferred` (deprecated ones left out).
pub fn preferred(v: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = v["normal-version"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    out.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
    out
}

/// What nami reads of a .cabal file.
#[derive(Debug, Default, PartialEq)]
pub struct CabalFile {
    pub name: String,
    pub version: String,
    pub synopsis: String,
    pub homepage: String,
    pub license: String,
    /// `Simple` when it says none.
    pub build_type: String,
    pub executables: Vec<String>,
    /// C libraries (`extra-libraries: z`) and pkg-config packages it links, for Linux.
    pub libraries: Vec<String>,
    pub pkgconfig: Vec<String>,
}

/// Whether an `if` is for another system than Linux (`if os(windows)`), and whether its `else`
/// is (`if !os(windows)`): what's under one isn't built here. One with `||` in it may hold here
/// either way: what's under both sides counts.
fn other_os(cond: &str) -> (bool, bool) {
    let c = cond.to_lowercase().replace(' ', "");
    if c.contains("||") {
        return (false, false);
    }
    let others = ["os(windows)", "os(mingw32)", "os(darwin)", "os(osx)", "os(freebsd)", "os(openbsd)", "os(netbsd)", "os(solaris)", "os(ios)", "os(android)", "os(wasi)", "os(ghcjs)"];
    let negated = |o: &str| c.contains(&format!("!{o}"));
    (others.iter().any(|o| c.contains(o) && !negated(o)), others.iter().any(|o| negated(o)))
}

/// A .cabal file, read: its fields, at any depth, with their section's headers; a field's value
/// goes on over the lines indented further than its name.
pub fn read_cabal(text: &str) -> CabalFile {
    let mut out = CabalFile { build_type: "Simple".into(), ..Default::default() };
    // The sections above a line: (indent, header, skipped for this computer).
    let mut sections: Vec<(usize, String, bool)> = Vec::new();
    let mut field: Option<(usize, String, String)> = None;
    // Each field: its name, its value, whether it's for another system, whether it's top-level.
    let mut done: Vec<(String, String, bool, bool)> = Vec::new();
    // The last `if` at each indent: whether its `else` is for another system.
    let mut else_other: Vec<(usize, bool)> = Vec::new();
    fn close(field: &mut Option<(usize, String, String)>, sections: &[(usize, String, bool)], done: &mut Vec<(String, String, bool, bool)>) {
        if let Some((_, name, value)) = field.take() {
            done.push((name, value, sections.iter().any(|s| s.2), sections.is_empty()));
        }
    }
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("--") {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if let Some((at, _, value)) = field.as_mut()
            && indent > *at
        {
            value.push('\n');
            value.push_str(trimmed);
            continue;
        }
        close(&mut field, &sections, &mut done);
        while sections.last().is_some_and(|s| s.0 >= indent) {
            sections.pop();
        }
        let is_field = trimmed.split_once(':').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        if is_field {
            let (k, v) = trimmed.split_once(':').unwrap();
            field = Some((indent, k.to_lowercase(), v.trim().to_string()));
        } else {
            let header = trimmed.trim_end_matches('{').trim().to_string();
            let lower = header.to_lowercase();
            let skipped = if lower.starts_with("if ") {
                let (this, other) = other_os(&header[3..]);
                else_other.retain(|(at, _)| *at < indent);
                else_other.push((indent, other));
                this
            } else if lower == "else" {
                else_other.iter().rev().find(|(at, _)| *at == indent).is_some_and(|(_, other)| *other)
            } else {
                false
            };
            if let Some(name) = lower.strip_prefix("executable ") {
                out.executables.push(header[header.len() - name.len()..].trim().to_string());
            }
            sections.push((indent, header, skipped));
        }
    }
    close(&mut field, &sections, &mut done);
    let words = |v: &str| v.split([',', ' ', '\n', '\t']).map(str::trim).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
    for (name, value, skipped, top) in done {
        match name.as_str() {
            "name" if top => out.name = value,
            "version" if top => out.version = value,
            "synopsis" if top => out.synopsis = value.replace('\n', " "),
            "homepage" if top => out.homepage = value,
            "license" if top => out.license = value,
            "build-type" if top => out.build_type = value,
            "extra-libraries" if !skipped => out.libraries.extend(words(&value)),
            // `pkgconfig-depends: gtk+-3.0 >= 3.10, zlib`: the names.
            "pkgconfig-depends" if !skipped => out.pkgconfig.extend(value.split(',').filter_map(|p| p.split_whitespace().next().map(String::from))),
            _ => {}
        }
    }
    for l in [&mut out.libraries, &mut out.pkgconfig] {
        let mut seen = BTreeSet::new();
        l.retain(|x| seen.insert(x.clone()));
    }
    out
}

/// nixpkgs' package with a C library (`extra-libraries: z` is libz): None for glibc's own, and
/// for one nami doesn't know (the build says what's missing).
fn library_attr(lib: &str) -> Option<&'static str> {
    Some(match lib {
        "z" => "zlib",
        "ffi" => "libffi",
        "gmp" => "gmp",
        "bz2" => "bzip2",
        "lzma" => "xz",
        "zstd" => "zstd",
        "lz4" => "lz4",
        "ssl" | "crypto" => "openssl",
        "pcre" => "pcre",
        "pcre2-8" => "pcre2",
        "tinfo" | "ncurses" | "ncursesw" | "tinfow" => "ncurses",
        "sqlite3" => "sqlite",
        "yaml" => "libyaml",
        "xml2" => "libxml2",
        "curl" => "curl",
        "icuuc" | "icui18n" | "icudata" => "icu",
        "magic" => "file",
        "pq" => "libpq",
        "systemd" => "systemd",
        "numa" => "numactl",
        _ => return None,
    })
}

/// One package of cabal's plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub name: String,
    pub version: String,
    pub revision: u32,
    /// `+ordered-keymap`, `-cffi`: each flag cabal chose.
    pub flags: Vec<String>,
    pub tarball_sha256: Option<String>,
    pub cabal_sha256: Option<String>,
    /// The package asked for (cabal's local one).
    pub local: bool,
}

/// plan.json's packages, one each (a package is a line for each of its parts), GHC's own left out.
pub fn read_plan(text: &str) -> Result<Vec<Planned>> {
    let v: serde_json::Value = serde_json::from_str(text).context("reading cabal's plan.json")?;
    let mut out: Vec<Planned> = Vec::new();
    for p in v["install-plan"].as_array().context("plan.json has no install-plan")? {
        if p["type"].as_str() == Some("pre-existing") {
            continue;
        }
        let name = p["pkg-name"].as_str().context("a package with no name in plan.json")?.to_string();
        let version = p["pkg-version"].as_str().context("a package with no version in plan.json")?.to_string();
        if out.iter().any(|o| o.name == name && o.version == version) {
            continue;
        }
        let local = p["style"].as_str() == Some("local");
        if !local {
            let src = p["pkg-src"]["type"].as_str().unwrap_or_default();
            ensure!(src == "repo-tar", "{name} {version} comes from {src}, not Hackage's tarballs");
        }
        let mut flags: Vec<String> = p["flags"].as_object().into_iter().flatten().map(|(f, on)| format!("{}{f}", if on.as_bool() == Some(true) { '+' } else { '-' })).collect();
        flags.sort();
        let s = |k: &str| p[k].as_str().filter(|x| x.len() == 64).map(String::from);
        out.push(Planned { name, version, revision: p["pkg-revision"].as_u64().unwrap_or(0) as u32, flags, tarball_sha256: s("pkg-src-sha256"), cabal_sha256: s("pkg-cabal-sha256"), local });
    }
    Ok(out)
}

/// The flags nami.lock keeps after a tarball's address: `#flags=+a,-b`.
pub fn flags_of(url: &str) -> Vec<String> {
    crate::prefetch::fragment(url).and_then(|f| f.strip_prefix("flags=")).map(|f| f.split(',').filter(|x| x.len() > 1).map(String::from).collect()).unwrap_or_default()
}

/// A package's name as Hackage has it (`shellcheck` is ShellCheck), and its versions.
fn on_hackage(store: &crate::store::Store, name: &str) -> Result<(String, Vec<String>)> {
    if let Some(v) = get_json(store, &format!("{SITE}/package/{name}/preferred"))? {
        return Ok((name.to_string(), preferred(&v)));
    }
    let found = names(store, name)?.into_iter().find(|n| n.eq_ignore_ascii_case(name)).with_context(|| format!("Hackage has no package called {name}"))?;
    let v = get_json(store, &format!("{SITE}/package/{found}/preferred"))?.with_context(|| format!("Hackage has no package called {found}"))?;
    Ok((found, preferred(&v)))
}

/// Where cabal keeps Hackage's index between resolutions (it's a gigabyte; `cabal update` adds
/// only what's new to it).
fn cabal_dir(cx: &Cx) -> Result<std::path::PathBuf> {
    let dir = cx.store.cache_dir().join("hackage");
    std::fs::create_dir_all(&dir)?;
    // cabal's own HTTP has no https: its address is http, cabal's default, and hackage-security
    // checks the index's signatures (the index has each tarball's sha256).
    std::fs::write(dir.join("config"), "repository hackage.haskell.org\n  url: http://hackage.haskell.org/\n  secure: True\n")?;
    Ok(dir)
}

pub fn resolve(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    let store = cx.store;
    let (name, versions) = on_hackage(store, &spec.name)?;
    let version = match &spec.version {
        Some(v) => v.clone(),
        None => versions.first().cloned().with_context(|| format!("Hackage has no version of {name} that isn't deprecated"))?,
    };
    let cabal = cx.tool("cabal-install")?;
    let ghc = cx.tool("ghc")?;
    let scratch = Scratch::new("hackage")?;
    let dir = cabal_dir(cx)?;
    let run = |args: &[&str], at: &std::path::Path, what: &str| -> Result<String> {
        let mut cmd = host_command(cx, &cabal.join("bin/cabal"), &[cabal.clone(), ghc.clone()], &scratch)?;
        cmd.current_dir(at).args(args).env("CABAL_DIR", &dir);
        run_host(cmd, what)
    };
    run(&["update", "hackage.haskell.org"], scratch.path(), "cabal update")?;
    let src = scratch.path().join("src");
    run(&["get", &format!("{name}-{version}"), "-d", &src.to_string_lossy()], scratch.path(), "cabal get")?;
    let pkg = src.join(format!("{name}-{version}"));
    ensure!(pkg.is_dir(), "cabal get unpacked no {name}-{version}");
    std::fs::write(pkg.join("cabal.project"), "packages: .\n")?;
    run(&["build", "--dry-run", "--with-compiler", &ghc.join("bin/ghc").to_string_lossy()], &pkg, "cabal build --dry-run").with_context(|| format!("{name} {version} with GHC from nixpkgs"))?;
    let plan = read_plan(&std::fs::read_to_string(pkg.join("dist-newstyle/cache/plan.json")).context("cabal wrote no plan.json")?)?;
    let root_tarball = dir.join(format!("packages/hackage.haskell.org/{name}/{version}/{name}-{version}.tar.gz"));
    let root_cabal = std::fs::read(pkg.join(format!("{name}.cabal"))).with_context(|| format!("{name}-{version} has no {name}.cabal"))?;
    let sha = |data: &[u8]| crate::prefetch::hex(&<sha2::Sha256 as sha2::Digest>::digest(data));
    let mut files = Vec::new();
    let mut cabals = Vec::new();
    for p in &plan {
        let (tar_sha, cabal_sha, text) = if p.local {
            ensure!(p.name == name && p.version == version, "cabal's plan has {} {} of its own, not {name} {version}", p.name, p.version);
            (sha(&std::fs::read(&root_tarball).context("cabal get kept no tarball")?), sha(&root_cabal), String::from_utf8_lossy(&root_cabal).into_owned())
        } else {
            let url = revision_url(&p.name, &p.version, p.revision);
            let want = p.cabal_sha256.clone().with_context(|| format!("plan.json has no sha256 for {}'s .cabal", p.name))?;
            let text = super::get_text(store, &url)?.with_context(|| format!("Hackage has no {url}"))?;
            ensure!(sha(text.as_bytes()) == want, "{url} isn't the .cabal file Hackage's index names");
            (p.tarball_sha256.clone().with_context(|| format!("plan.json has no sha256 for {}'s tarball", p.name))?, want, text)
        };
        let flags = if p.flags.is_empty() { String::new() } else { format!("#flags={}", p.flags.join(",")) };
        let tar = tarball_url(&p.name, &p.version);
        files.push(File { url: format!("{tar}{flags}"), name: super::file_name(&tar), sha256: Some(tar_sha), check: Check::None });
        let rev = revision_url(&p.name, &p.version, p.revision);
        files.push(File { url: rev, name: format!("{}-{}.cabal", p.name, p.version), sha256: Some(cabal_sha), check: Check::None });
        cabals.push((p.name.clone(), read_cabal(&text)));
    }
    let root = cabals.iter().find(|(n, _)| *n == name).map(|(_, c)| c).context("the plan has no package asked for")?;
    ensure!(!root.executables.is_empty(), "{name} has no programs to run (its .cabal names no executable): it's a library");
    let count = plan.len();
    let mut runs = vec![format!("compiles {count} package{} with GHC in nami's build sandbox (no network): their Template Haskell runs there", if count == 1 { "" } else { "s" })];
    let of = |t: &str| cabals.iter().filter(|(_, c)| c.build_type.eq_ignore_ascii_case(t)).map(|(n, _)| n.clone()).collect::<Vec<_>>();
    let (custom, configure) = (of("Custom"), of("Configure"));
    if !custom.is_empty() {
        runs.push(format!("runs the Setup.hs of {} (build-type: Custom) there", custom.join(", ")));
    }
    if !configure.is_empty() {
        runs.push(format!("runs the configure script of {} (build-type: Configure) there", configure.join(", ")));
    }
    let lower = name.to_lowercase();
    let top = cx.index.get(&lower).ok().filter(|p| p.name.to_lowercase().starts_with(&format!("{lower}-"))).map(|_| lower.clone());
    let notes = super::in_nixpkgs(cx.index, &top.into_iter().chain([format!("haskellPackages.{name}")]).collect::<Vec<_>>()).into_iter().collect();
    Ok(Resolved { version, files, runs, notes, count, ..Default::default() })
}

/// The build: each tarball with its revision in place of its .cabal, in cabal's only
/// repository; cabal install with every version and flag held; only the data files of the
/// libraries kept (the programs read them where cabal's store put them).
const SCRIPT: &str = r#"export HOME=$NIX_BUILD_TOP/home CABAL_DIR=$NIX_BUILD_TOP/cabal LANG=C.UTF-8
mkdir -p "$HOME" "$CABAL_DIR" $NIX_BUILD_TOP/repo $NIX_BUILD_TOP/unpack "$out/bin"
while IFS=$'\t' read -r p v; do
  tar -xzf "$set/$p-$v.tar.gz" -C $NIX_BUILD_TOP/unpack --no-same-owner
  [ -d "$NIX_BUILD_TOP/unpack/$p-$v" ] || { echo "nami: $p-$v.tar.gz has no folder $p-$v"; exit 1; }
  chmod -R u+w "$NIX_BUILD_TOP/unpack/$p-$v"
  find "$NIX_BUILD_TOP/unpack/$p-$v" -maxdepth 1 -name '*.cabal' -delete
  cp "$set/$p-$v.cabal" "$NIX_BUILD_TOP/unpack/$p-$v/$p.cabal"
  tar -czf "$NIX_BUILD_TOP/repo/$p-$v.tar.gz" -C $NIX_BUILD_TOP/unpack "$p-$v"
  rm -rf "$NIX_BUILD_TOP/unpack/$p-$v"
done < $NIX_BUILD_TOP/.packages
printf 'repository nami\n  url: file+noindex://%s/repo\n' "$NIX_BUILD_TOP" > "$CABAL_DIR/config"
mapfile -t held < $NIX_BUILD_TOP/.constraints
jobs=${NIX_BUILD_CORES:-1}
[ "$jobs" -gt 4 ] && jobs=4
cabal --store-dir="$out/lib/cabal" install "$NAMI_PACKAGE-$NAMI_VERSION" --installdir="$out/bin" --install-method=copy --overwrite-policy=always -j"$jobs" --with-compiler="$(command -v ghc)" "${held[@]}"
for unit in "$out"/lib/cabal/*/*/; do
  find "$unit" -mindepth 1 -maxdepth 1 ! -name share -exec rm -rf {} +
  rmdir "$unit" 2>/dev/null || true
done
rm -rf "$out"/lib/cabal/*/package.db "$out"/lib/cabal/incoming
find "$out/lib" -depth -type d -empty -delete
"#;

pub fn build(cx: &Cx, spec: &Spec, r: &Resolved) -> Result<String> {
    let what = spec.entry();
    let mut packages: Vec<(String, String)> = Vec::new();
    let mut held = Vec::new();
    let mut root = None;
    for f in &r.files {
        let (name, version, is_cabal) = file_of(&f.url).with_context(|| format!("{what}: {} isn't a file from Hackage", f.url))?;
        if is_cabal {
            continue;
        }
        if name.eq_ignore_ascii_case(&spec.name) && version == r.version {
            root = Some(name.clone());
        }
        let flags = flags_of(&f.url);
        if !flags.is_empty() {
            held.push(format!("--constraint=any.{name} {}", flags.join(" ")));
        }
        packages.push((name, version));
    }
    let root = root.with_context(|| format!("{what}: nami.lock has no {} {}", spec.name, r.version))?;
    // One version of each is held to it; a package at two versions (a Setup.hs's own) is held by
    // the repository having only those.
    for (name, version) in &packages {
        if packages.iter().filter(|(n, _)| n == name).count() == 1 {
            held.push(format!("--constraint=any.{name} =={version}"));
        }
    }
    for (name, version) in &packages {
        ensure!(r.files.iter().any(|f| file_of(&f.url) == Some((name.clone(), version.clone(), true))), "{what}: nami.lock has no .cabal file of {name} {version}");
    }
    let rel = |f: &File| -> Result<String> {
        let (n, v, is_cabal) = file_of(&f.url).with_context(|| format!("{what}: {} isn't a file from Hackage", f.url))?;
        Ok(if is_cabal { format!("{n}-{v}.cabal") } else { format!("{n}-{v}.tar.gz") })
    };
    let (set, items) = super::fetch_set(cx, &format!("hackage-{}-{}-packages", spec.short(), r.version), r, &rel, &|_| Vec::new())?;
    // The C libraries they link, from nixpkgs.
    let mut libs: Vec<String> = vec!["gmp".into(), "libffi".into()];
    let mut pkgconfig = false;
    for i in items.iter().filter(|i| i.rel.ends_with(".cabal")) {
        let c = read_cabal(&std::fs::read_to_string(cx.store.phys(&set).join(&i.rel))?);
        let names = &crate::recipe::names::build_names().pkg_config;
        let attrs = c.libraries.iter().filter_map(|l| library_attr(l).map(String::from)).chain(c.pkgconfig.iter().filter_map(|p| names.get(p).cloned().flatten()));
        for a in attrs {
            if cx.index.get(&a).is_ok() && !libs.contains(&a) {
                libs.push(a);
            }
        }
        pkgconfig |= !c.pkgconfig.is_empty();
    }
    let mut job = Job::new(&format!("hackage-{}", spec.short()), &r.version, SCRIPT);
    job.tools = vec!["ghc".into(), "cabal-install".into()];
    if pkgconfig {
        job.tools.push("pkg-config".into());
    }
    job.libs = libs;
    job.inputs = vec![set.clone()];
    job.env.insert("set".into(), set);
    job.env.insert("NAMI_PACKAGE".into(), root);
    job.env.insert("NAMI_VERSION".into(), r.version.clone());
    job.files = vec![(".packages".into(), super::lines(&packages.iter().map(|(n, v)| vec![n.clone(), v.clone()]).collect::<Vec<_>>())), (".constraints".into(), held.iter().map(|h| format!("{h}\n")).collect())];
    job.run(cx)
}

// ---------- search and info ----------

/// The names Hackage's search finds, best first (its JSON answer has names alone; the richer
/// one its page asks for isn't answered to other programs).
pub fn names(store: &crate::store::Store, q: &str) -> Result<Vec<String>> {
    let q: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let Some(v) = get_json(store, &format!("{SITE}/packages/search?terms={q}"))? else { return Ok(Vec::new()) };
    Ok(read_search(&v))
}

pub fn read_search(v: &serde_json::Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|p| p["name"].as_str().map(String::from)).collect()
}

/// Hackage's search: the first names it finds, each with its newest version and synopsis
/// (asked for at once).
pub fn search(store: &crate::store::Store, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    let found: Vec<String> = names(store, q)?.into_iter().take(limit.min(12)).collect();
    let items: Vec<Option<crate::query::Item>> = std::thread::scope(|s| {
        let hs: Vec<_> = found.iter().map(|n| s.spawn(move || info(store, &Spec { lang: Lang::Hackage, name: n.clone(), version: None }).ok().flatten())).collect();
        hs.into_iter().map(|h| h.join().ok().flatten()).collect()
    });
    Ok(items.into_iter().flatten().collect())
}

pub fn info(store: &crate::store::Store, spec: &Spec) -> Result<Option<crate::query::Item>> {
    let Some(v) = get_json(store, &format!("{SITE}/package/{}/preferred", spec.name))? else { return Ok(None) };
    let version = match &spec.version {
        Some(w) => w.clone(),
        None => preferred(&v).into_iter().next().context("no version that isn't deprecated")?,
    };
    let Some(text) = super::get_text(store, &format!("{SITE}/package/{0}-{version}/{0}.cabal", spec.name))? else { return Ok(None) };
    let c = read_cabal(&text);
    let homepage = Some(c.homepage.clone()).filter(|h| !h.is_empty()).unwrap_or_else(|| format!("{SITE}/package/{}", spec.name));
    let s = |x: &str| Some(x.to_string()).filter(|x| !x.is_empty());
    Ok(Some(super::item(Lang::Hackage, &spec.name, &version, s(&c.synopsis), Some(homepage), s(&c.license), false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/langs/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn cabal_files() {
        let c = read_cabal(&fixture("hackage-ShellCheck-0.11.0.cabal"));
        assert_eq!((c.name.as_str(), c.version.as_str(), c.build_type.as_str()), ("ShellCheck", "0.11.0", "Simple"));
        assert_eq!(c.executables, ["shellcheck"]);
        assert_eq!(c.license, "GPL-3");
        assert!(c.synopsis.starts_with("Shell script analysis tool"), "{}", c.synopsis);
        assert!(c.libraries.is_empty() && c.pkgconfig.is_empty());
        let z = read_cabal(&fixture("hackage-zlib-0.7.1.0.cabal"));
        assert_eq!(z.build_type, "Simple");
        assert!(z.executables.is_empty());
        assert_eq!(z.pkgconfig, ["zlib"]);
        assert_eq!(z.libraries, ["z"], "both sides of an `if` that may hold here");
        let custom = "cabal-version: 2.0\nname: x\nversion: 1\nBuild-Type: Custom\n\ncustom-setup\n  setup-depends: base, Cabal\n\nlibrary\n  build-depends: base\n  if os(windows)\n    extra-libraries: ws2_32\n  else\n    extra-libraries: z\n  if !os(windows)\n    extra-libraries: ffi\n                   , gmp\n\nexecutable x-cli\n  main-is: Main.hs\n";
        let c = read_cabal(custom);
        assert_eq!(c.build_type, "Custom");
        assert_eq!(c.libraries, ["z", "ffi", "gmp"]);
        assert_eq!(c.executables, ["x-cli"]);
        assert_eq!(library_attr("z"), Some("zlib"));
        assert_eq!(library_attr("pthread"), None);
    }

    #[test]
    fn cabals_plan() {
        let plan = read_plan(&fixture("hackage-ShellCheck-plan.json")).unwrap();
        let root = plan.iter().find(|p| p.local).unwrap();
        assert_eq!((root.name.as_str(), root.version.as_str()), ("ShellCheck", "0.11.0"));
        assert_eq!(plan.iter().filter(|p| p.name == "ShellCheck").count(), 1, "its library and its program are one package");
        let qc = plan.iter().find(|p| p.name == "QuickCheck").unwrap();
        assert_eq!(qc.flags, ["+templatehaskell", "-old-random"]);
        assert_eq!(qc.tarball_sha256.as_deref(), Some("0b563fa6ea11653d76d57e96625f4a476e02b9fdaeba9c05d2ccc10d8da802c0"));
        assert_eq!(qc.cabal_sha256.as_deref(), Some("f4210647167f873196b01050ac074a44821b6687e26f792ad3474b6388c5f8b7"));
        assert!(!plan.iter().any(|p| p.name == "base"), "GHC's own aren't fetched");
        assert_eq!(plan.len(), 53);
    }

    #[test]
    fn addresses_and_versions() {
        assert_eq!(tarball_url("ShellCheck", "0.11.0"), "https://hackage.haskell.org/package/ShellCheck-0.11.0/ShellCheck-0.11.0.tar.gz");
        assert_eq!(file_of("https://hackage.haskell.org/package/ShellCheck-0.11.0/ShellCheck-0.11.0.tar.gz#flags=+a,-b"), Some(("ShellCheck".into(), "0.11.0".into(), false)));
        assert_eq!(file_of(&revision_url("ghc-lib-parser", "9.12.2.20250421", 1)), Some(("ghc-lib-parser".into(), "9.12.2.20250421".into(), true)));
        assert_eq!(file_of("https://hackage.haskell.org/package/x-1/other.tar.gz"), None);
        assert_eq!(flags_of("https://h/x.tar.gz#flags=+templatehaskell,-old-random"), ["+templatehaskell", "-old-random"]);
        assert!(flags_of("https://h/x.tar.gz").is_empty());
        let v: serde_json::Value = serde_json::from_str(r#"{"deprecated-version":["0.4.0"],"normal-version":["0.9.0","0.10.0","0.3.8"]}"#).unwrap();
        assert_eq!(preferred(&v), ["0.10.0", "0.9.0", "0.3.8"]);
    }

    #[test]
    fn search_results() {
        let v: serde_json::Value = serde_json::from_str(&fixture("hackage-search-hlint.json")).unwrap();
        let names = read_search(&v);
        assert_eq!(names[0], "hlint");
        assert!(names.len() > 3 && names.iter().any(|n| n == "hls-hlint-plugin"));
    }
}
