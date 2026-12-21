//! Command-line tools from language registries, built into the store: `pypi:ruff`,
//! `npm:prettier`, `crates:ripgrep`, `go:github.com/charmbracelet/glow`, `gem:lolcat`,
//! `dotnet:csharpier`, `hackage:hlint`, `luarocks:luacheck`, in place of pipx and `uv tool`,
//! `npm -g`, `cargo install`, `go install`, `gem install`, `dotnet tool install -g`,
//! `cabal install` and `luarocks install`.
//!
//! - Resolved once, with the registry's own tool where there's one (uv, npm, cargo, go,
//!   bundler, cabal, all from nixpkgs, run by nami with a scratch home): the exact set of
//!   files the tool and what it needs are, each with its sha256.
//! - nami.lock keeps the version as the package's `rev` and every file in `downloads`, so
//!   `keep:` keeps them all and `nami apply --locked` builds the same set again from them,
//!   with no registry asked.
//! - Built in nami's build sandbox with no network, from those files alone, with the language
//!   from nixpkgs; prebuilt programs and libraries (wheels, npm packages) are patched to
//!   nixpkgs' libraries, and every library each needs must be found before it's installed.
//! - Where the registry's code runs as it's built (a crate's build scripts and macros, a gem's
//!   native extension, Template Haskell and Setup.hs, a rock's Makefile or commands),
//!   `nami install` says so and asks first. npm's install scripts never run.
//! - Built on Linux; on a Mac, PyPI's, npm's and Go's, in its own sandbox (src/mac_build.rs).

pub mod crates;
pub mod gem;
pub mod golang;
pub mod hackage;
pub mod luarocks;
pub mod npm;
pub mod nuget;
pub mod pypi;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, ensure, Context, Result};

use crate::build::Builder;
use crate::index::Index;
use crate::lock::Download;
use crate::prefetch::File;
use crate::profile::Entry;
use crate::store::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Pypi,
    Npm,
    Crates,
    Go,
    Gem,
    Dotnet,
    Hackage,
    Luarocks,
}

impl Lang {
    pub const ALL: [Lang; 8] = [Lang::Pypi, Lang::Npm, Lang::Crates, Lang::Go, Lang::Gem, Lang::Dotnet, Lang::Hackage, Lang::Luarocks];

    /// What its entries start with: `pypi:`.
    pub fn prefix(self) -> &'static str {
        match self {
            Lang::Pypi => "pypi:",
            Lang::Npm => "npm:",
            Lang::Crates => "crates:",
            Lang::Go => "go:",
            Lang::Gem => "gem:",
            Lang::Dotnet => "dotnet:",
            Lang::Hackage => "hackage:",
            Lang::Luarocks => "luarocks:",
        }
    }

    /// Its search results' source, as `nami search --source` names it.
    pub fn source(self) -> &'static str {
        self.prefix().trim_end_matches(':')
    }

    /// The registry, as people know it.
    pub fn registry(self) -> &'static str {
        match self {
            Lang::Pypi => "PyPI",
            Lang::Npm => "npm",
            Lang::Crates => "crates.io",
            Lang::Go => "Go",
            Lang::Gem => "RubyGems",
            Lang::Dotnet => "NuGet",
            Lang::Hackage => "Hackage",
            Lang::Luarocks => "LuaRocks",
        }
    }

    pub fn by_source(s: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.source() == s)
    }

    /// An example entry, for messages.
    pub fn example(self) -> &'static str {
        match self {
            Lang::Pypi => "pypi:ruff",
            Lang::Npm => "npm:prettier",
            Lang::Crates => "crates:ripgrep",
            Lang::Go => "go:github.com/charmbracelet/glow",
            Lang::Gem => "gem:lolcat",
            Lang::Dotnet => "dotnet:csharpier",
            Lang::Hackage => "hackage:hlint",
            Lang::Luarocks => "luarocks:luacheck",
        }
    }

    /// Whether a Mac builds its packages.
    pub fn on_a_mac(self) -> bool {
        matches!(self, Lang::Pypi | Lang::Npm | Lang::Go)
    }

    /// Whether the registry's code can run as its packages are built, so `nami install` may
    /// ask first (when the resolution says what runs).
    pub fn may_ask(self) -> bool {
        matches!(self, Lang::Crates | Lang::Gem | Lang::Hackage | Lang::Luarocks)
    }
}

/// An entry: the registry, the package (a Go package's import path) and the version asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub lang: Lang,
    pub name: String,
    pub version: Option<String>,
}

impl Spec {
    /// The program's short name: `ruff`, `prettier` (of `@scope/prettier`), `glow`.
    pub fn short(&self) -> String {
        let n = self.name.rsplit('/').next().unwrap_or(&self.name);
        // A Go package path ending in a major version (`.../v2`) is named by the part before.
        let n = if self.lang == Lang::Go && n.starts_with('v') && n[1..].chars().all(|c| c.is_ascii_digit()) && n.len() > 1 {
            self.name.rsplit('/').nth(1).unwrap_or(n)
        } else {
            n
        };
        crate::build::sanitize(n)
    }

    pub fn entry(&self) -> String {
        match &self.version {
            Some(v) => format!("{}{}@{v}", self.lang.prefix(), self.name),
            None => format!("{}{}", self.lang.prefix(), self.name),
        }
    }
}

/// Whether `entry` is one of these: it starts with a registry's prefix.
pub fn is_lang(entry: &str) -> bool {
    Lang::ALL.iter().any(|l| entry.starts_with(l.prefix()))
}

pub fn lang_of(entry: &str) -> Option<Lang> {
    Lang::ALL.into_iter().find(|l| entry.starts_with(l.prefix()))
}

fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 100 && v.chars().all(|c| c.is_ascii_alphanumeric() || "._+-~!".contains(c)) && v.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

/// Whether `name` is a package name `lang`'s registry can have.
pub fn valid_name(lang: Lang, name: &str) -> bool {
    if name.is_empty() || name.len() > 214 {
        return false;
    }
    let plain = |s: &str, extra: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c)) && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    match lang {
        Lang::Pypi => plain(name, "._-") && name.chars().last().is_some_and(|c| c.is_ascii_alphanumeric()),
        Lang::Npm => match name.strip_prefix('@') {
            Some(scoped) => scoped.split_once('/').is_some_and(|(s, n)| plain(s, "-._~") && plain(n, "-._~")) && name == name.to_lowercase(),
            None => plain(name, "-._~") && name == name.to_lowercase(),
        },
        Lang::Crates => name.len() <= 64 && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        Lang::Gem => plain(name, "._-"),
        // NuGet's ids: letters, digits, `.`, `_` and `-`, 100 at most.
        Lang::Dotnet => name.len() <= 100 && plain(name, "._-") && name.chars().last().is_some_and(|c| c.is_ascii_alphanumeric()),
        // Hackage's: words of letters and digits joined by `-`, each with a letter in it.
        Lang::Hackage => name.split('-').all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric()) && w.chars().any(|c| c.is_ascii_alphabetic())),
        Lang::Luarocks => plain(name, "._-"),
        Lang::Go => {
            let first = name.split('/').next().unwrap_or_default();
            name.contains('/')
                && first.contains('.')
                && name.split('/').all(|p| plain(p, "._~-"))
                && !name.split('/').any(|p| p == "." || p == "..")
        }
    }
}

/// `pypi:ruff`, `pypi:ruff@0.5.0`, `npm:@scope/pkg@1.0.0`, `go:example.org/x/cmd/y@v1.2.3`.
pub fn parse(entry: &str) -> Option<Spec> {
    let entry = split_approved(entry).0;
    let lang = lang_of(entry)?;
    let rest = &entry[lang.prefix().len()..];
    let (name, version) = match rest.rsplit_once('@') {
        Some((n, v)) if !n.is_empty() && !n.ends_with('/') => (n, Some(v)),
        _ => (rest, None),
    };
    if version.is_some_and(|v| !valid_version(v)) || !valid_name(lang, name) {
        return None;
    }
    Some(Spec { lang, name: name.to_string(), version: version.map(String::from) })
}

/// Built on Linux; on a Mac, PyPI's, npm's and Go's (the others aren't on Macs yet).
pub fn here(lang: Lang) -> Result<()> {
    ensure!(
        !crate::index::MAC || lang.on_a_mac(),
        "{}'s packages are built by nami on this computer, and building them isn't on Macs yet (PyPI's, npm's and Go's are); nothing was installed",
        lang.registry()
    );
    Ok(())
}

// ---------- said yes to, at a version ----------

const APPROVED: &str = "#approved=";

/// `entry`, said yes to at `version`: carried from the question to the install.
pub fn approved(entry: &str, version: &str) -> String {
    format!("{entry}{APPROVED}{version}")
}

/// The entry, and the version said yes to if it carries one.
pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, v)) if valid_version(v) && is_lang(a) => (a, Some(v)),
        _ => (p, None),
    }
}

/// The version said yes to, in nami.lock before the apply: that one's built, no other.
pub fn pin_approved(lock: &Path, entry: &str, version: &str) -> Result<()> {
    ensure!(valid_version(version), "{version:?} isn't a version");
    let mut l = crate::lock::load(lock)?;
    if l.packages.get(entry).and_then(|p| p.rev.as_deref()) == Some(version) {
        return Ok(());
    }
    l.packages.insert(entry.to_string(), crate::lock::Locked { name: String::new(), paths: Vec::new(), rev: Some(version.to_string()), inputs: Vec::new() });
    l.downloads.remove(entry);
    crate::lock::save(lock, &l)
}

// ---------- resolving and building ----------

/// What a resolution pinned: the version of the package asked for, and every file.
#[derive(Default)]
pub struct Resolved {
    pub version: String,
    pub files: Vec<File>,
    /// What runs as it's built, said before it's installed (empty: nothing of the registry's).
    pub runs: Vec<String>,
    /// What's left out, said as it's installed.
    pub notes: Vec<String>,
    /// How many packages it is, the one asked for among them.
    pub count: usize,
    /// Files the resolving tool fetched already, by address (Go's module cache), and the
    /// folder they're in, kept until the build has them.
    pub local: BTreeMap<String, PathBuf>,
    #[allow(dead_code)] // held, not read: dropping it removes the folder
    pub scratch: Option<Scratch>,
}

impl Resolved {
    /// nami.lock's files for it, each held to its sha256.
    pub fn pinned(version: &str, pins: &[Download]) -> Resolved {
        let files = pins
            .iter()
            .map(|d| File { url: d.url.clone(), name: file_name(&d.url), sha256: Some(d.sha256.clone()), check: crate::prefetch::Check::None })
            .collect();
        Resolved { version: version.to_string(), files, count: pins.len(), ..Default::default() }
    }
}

/// A file's name, from its address.
pub fn file_name(url: &str) -> String {
    let u = crate::prefetch::plain_url(url);
    let u = u.split('?').next().unwrap_or(u);
    u.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("file").to_string()
}

/// What building needs: nami's builder, its store and catalog.
pub struct Cx<'a> {
    pub builder: &'a Builder<'a>,
    pub store: &'a Store,
    pub index: &'a Index,
}

impl<'a> Cx<'a> {
    pub fn new(builder: &'a Builder<'a>, index: &'a Index) -> Self {
        Cx { builder, store: builder.store(), index }
    }

    /// The store path of the catalog's `attr` that has its programs (bin, else out).
    pub fn program_path(&self, attr: &str) -> Result<String> {
        let (base, output) = crate::build::split_output(self.index, attr);
        let pkg = self.index.get(base)?;
        let o = output.map(String::from).unwrap_or_else(|| ["bin", "out"].into_iter().find(|o| pkg.outputs.contains_key(*o)).unwrap_or("out").to_string());
        pkg.outputs.get(&o).cloned().flatten().with_context(|| format!("{attr} has no {o} output"))
    }

    /// `attr` from the catalog, here: the folder its programs run from on this computer.
    pub fn tool(&self, attr: &str) -> Result<PathBuf> {
        let p = self.program_path(attr)?;
        self.store.realise(std::slice::from_ref(&p)).with_context(|| format!("getting nixpkgs' {attr}"))?;
        Ok(self.store.phys(&p))
    }
}

/// A folder for resolving, removed when done: the tools' homes and caches.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(kind: &str) -> Result<Scratch> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("nami-{kind}-{}-{n}", std::process::id()));
        let _ = crate::store::remove_tree(&dir);
        fs::create_dir_all(dir.join("home"))?;
        Ok(Scratch(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Go writes its module cache read-only.
        let _ = Command::new("chmod").arg("-R").arg("u+w").arg(&self.0).status();
        let _ = crate::store::remove_tree(&self.0);
    }
}

/// A registry's tool, run on this computer to resolve (never to build): with only the
/// environment it needs, its home and caches in `scratch`, CA certificates from nixpkgs.
pub fn host_command(cx: &Cx, program: &Path, path: &[PathBuf], scratch: &Scratch) -> Result<Command> {
    let certs = cx.tool("cacert")?.join("etc/ssl/certs/ca-bundle.crt");
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for k in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "no_proxy", "NO_PROXY", "ALL_PROXY", "all_proxy", "TZ", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let mut dirs: Vec<PathBuf> = path.iter().map(|p| p.join("bin")).collect();
    dirs.push(PathBuf::from("/usr/bin"));
    dirs.push(PathBuf::from("/bin"));
    cmd.env("PATH", std::env::join_paths(dirs)?);
    cmd.env("HOME", scratch.path().join("home"));
    cmd.env("XDG_CACHE_HOME", scratch.path().join("cache"));
    cmd.env("XDG_CONFIG_HOME", scratch.path().join("config"));
    cmd.env("TMPDIR", scratch.path());
    for k in ["SSL_CERT_FILE", "NIX_SSL_CERT_FILE", "CARGO_HTTP_CAINFO", "GIT_SSL_CAINFO"] {
        cmd.env(k, &certs);
    }
    cmd.current_dir(scratch.path());
    cmd.stdin(std::process::Stdio::null());
    Ok(cmd)
}

/// Runs `cmd`: its output, or what it said when it failed.
pub fn run_host(mut cmd: Command, what: &str) -> Result<String> {
    let out = cmd.output().with_context(|| format!("running {what}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let said: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
        let tail = said[said.len().saturating_sub(12)..].join("\n  ");
        bail!("{what} failed:\n  {tail}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// One sandboxed build with no network: `script` run after stdenv's setup with the files and
/// tools it's given, its output fixed up as stdenv does (shebangs, and with `autopatch`, its
/// prebuilt programs patched to `libs`).
pub struct Job {
    pub name: String,
    pub version: String,
    pub script: String,
    /// The catalog's packages it builds with (their programs on its PATH).
    pub tools: Vec<String>,
    /// The catalog's packages its programs need at run time.
    pub libs: Vec<String>,
    /// Store paths it reads: the fetched files.
    pub inputs: Vec<String>,
    pub files: Vec<(String, String)>,
    pub env: BTreeMap<String, String>,
    pub autopatch: bool,
    pub strip: bool,
}

impl Job {
    pub fn new(name: &str, version: &str, script: &str) -> Job {
        Job {
            name: crate::build::sanitize(name),
            version: crate::build::sanitize(version),
            script: script.to_string(),
            tools: Vec::new(),
            libs: Vec::new(),
            inputs: Vec::new(),
            files: Vec::new(),
            env: BTreeMap::new(),
            autopatch: false,
            strip: true,
        }
    }

    /// Builds it: the output's store path.
    pub fn run(self, cx: &Cx) -> Result<String> {
        let store = cx.store;
        let stdenv = cx.program_path("stdenv")?;
        let mut native: Vec<String> = Vec::new();
        for t in &self.tools {
            native.push(cx.program_path(t)?);
        }
        if self.autopatch {
            native.push(cx.program_path("autoPatchelfHook")?);
        }
        let deps: Vec<String> = if self.libs.is_empty() { Vec::new() } else { cx.builder.resolve_inputs(&self.libs, Path::new("/"))? };
        let recipe: crate::build::Recipe = serde_yaml::from_str(&format!("name: {:?}\nversion: {:?}\n", self.name, self.version)).expect("a recipe");
        let out = crate::build::placeholder("out");
        let mut env = crate::build::build_env(&recipe, &out, &stdenv, None, &[], &deps, &native)?;
        env.insert("dontConfigure".into(), "1".into());
        env.insert("dontInstall".into(), "1".into());
        env.insert("buildPhase".into(), format!("runHook preBuild\n{}\nrunHook postBuild\n", self.script));
        if !self.strip {
            env.insert("dontStrip".into(), "1".into());
        }
        if self.autopatch {
            // What's still missing is named after the build, by the file that needs it.
            env.insert("autoPatchelfIgnoreMissingDeps".into(), "*".into());
        }
        for (k, v) in self.env {
            env.insert(k, v);
        }
        store.realise(std::slice::from_ref(&stdenv))?;
        let shell = crate::build::stdenv_shell(store, &stdenv)?;
        let mut inputs: Vec<String> = deps.iter().chain(&native).cloned().collect();
        inputs.push(stdenv);
        inputs.extend(self.inputs);
        inputs.sort();
        inputs.dedup();
        let mut files = self.files;
        files.push((".builder.sh".into(), "source \"$stdenv/setup\"\ngenericBuild\n".into()));
        let built = cx.builder.run(crate::build::Job {
            name: format!("{}-{}", self.name, self.version),
            outputs: vec!["out".into()],
            command: vec![shell, "-e".into(), "/build/.builder.sh".into()],
            env,
            files,
            inputs,
        })?;
        built.install_paths().into_iter().next().context("the build gave nothing")
    }
}

/// After a build: every library each program needs is found, else nothing's installed.
pub fn check_libraries(store: &Store, out: &str, what: &str) -> Result<()> {
    let missing = crate::prefetch::unresolved(store, out)?;
    if !missing.is_empty() {
        let said: Vec<String> = missing.iter().map(|(l, f)| format!("{l} (needed by {f})")).collect();
        bail!("{what} can't run here: {} can't be found; nothing was installed", said.join(", "));
    }
    Ok(())
}

/// A tab-separated list, a line each, for a build's script to read.
pub fn lines(rows: &[Vec<String>]) -> String {
    rows.iter().map(|r| format!("{}\n", r.join("\t"))).collect()
}

/// `entry` built: from nami.lock's files (`pins`) at its version `rev` when it has them, else
/// resolved at `rev` (the version said yes to) or the version the entry asks for, else the
/// newest. Returns what goes in the profile and the version.
pub fn resolve(builder: &Builder, index: &Index, entry: &str, rev: Option<&str>, pins: &[Download]) -> Result<(Entry, String)> {
    let given = split_approved(entry).0;
    let mut spec = parse(given).with_context(|| format!("{given}: not a package name {}'s registry has", lang_of(given).map_or("its", |l| l.registry())))?;
    here(spec.lang)?;
    let cx = Cx::new(builder, index);
    let what = spec.entry();
    let resolved = match rev {
        Some(v) if !pins.is_empty() => Resolved::pinned(v, pins),
        _ => {
            if let Some(v) = rev {
                spec.version = Some(v.to_string());
            }
            resolve_with(&cx, &spec).with_context(|| format!("resolving {what} with {}", spec.lang.registry()))?
        }
    };
    crate::say!("{what}: {} {} from {}, {} file{}", spec.name, resolved.version, spec.lang.registry(), resolved.files.len(), if resolved.files.len() == 1 { "" } else { "s" });
    for n in &resolved.notes {
        crate::say!("{what}: {n}");
    }
    // nami.lock's record is what the build's set notes: each file by the address it's listed with.
    crate::keep::take_fetched();
    let out = match spec.lang {
        Lang::Pypi => pypi::build(&cx, &spec, &resolved),
        Lang::Npm => npm::build(&cx, &spec, &resolved),
        Lang::Crates => crates::build(&cx, &spec, &resolved),
        Lang::Go => golang::build(&cx, &spec, &resolved),
        Lang::Gem => gem::build(&cx, &spec, &resolved),
        Lang::Dotnet => nuget::build(&cx, &spec, &resolved),
        Lang::Hackage => hackage::build(&cx, &spec, &resolved),
        Lang::Luarocks => luarocks::build(&cx, &spec, &resolved),
    }
    .with_context(|| format!("{what} didn't build; nothing was installed"))?;
    check_libraries(cx.store, &out, &what)?;
    Ok((Entry { attr: given.to_string(), name: format!("{}-{}", spec.short(), resolved.version.trim_start_matches('v')), paths: vec![out] }, resolved.version))
}

/// The registry's resolution of `spec`: its version and every file.
fn resolve_with(cx: &Cx, spec: &Spec) -> Result<Resolved> {
    match spec.lang {
        Lang::Pypi => pypi::resolve(cx, spec),
        Lang::Npm => npm::resolve(cx, spec),
        Lang::Crates => crates::resolve(cx, spec),
        Lang::Go => golang::resolve(cx, spec),
        Lang::Gem => gem::resolve(cx, spec),
        Lang::Dotnet => nuget::resolve(cx, spec),
        Lang::Hackage => hackage::resolve(cx, spec),
        Lang::Luarocks => luarocks::resolve(cx, spec),
    }
}

/// The first of `attrs` the catalog has, as a note: that one installs ready-built.
pub fn in_nixpkgs(index: &Index, attrs: &[String]) -> Option<String> {
    let attr = attrs.iter().find(|a| index.get(a).is_ok())?;
    Some(format!("nixpkgs has {attr} ready-built: `nami install {attr}` installs it with no build"))
}

/// `r`'s files in one folder in the store, each at the place `rel` gives it: the folder.
pub fn fetch_set(cx: &Cx, name: &str, r: &Resolved, rel: &dyn Fn(&File) -> Result<String>, made: &crate::prefetch::Made) -> Result<(String, Vec<crate::prefetch::Item>)> {
    let items = r
        .files
        .iter()
        .map(|f| Ok(crate::prefetch::Item { rel: rel(f)?, file: f.clone(), local: r.local.get(&f.url).cloned() }))
        .collect::<Result<Vec<_>>>()?;
    let (path, _) = crate::prefetch::fetch_tree(cx.store, name, &items, made)?;
    Ok((path, items))
}

// ---------- what it does, said before it's installed ----------

/// What installing `entry` does, when the registry's code runs as it's built: the text to
/// show and the version it's about. None when nothing of the registry's runs (then nothing's
/// asked).
pub fn question(builder: &Builder, index: &Index, entry: &str, version: Option<&str>, file: &str, p: crate::style::Paint) -> Result<Option<(String, String)>> {
    let mut spec = parse(entry).with_context(|| format!("{entry}: not a package name its registry has"))?;
    here(spec.lang)?;
    // Go and npm run nothing of the registry's as they're built (npm's install scripts are
    // left out); a wheel is files, a .NET tool a folder of assemblies: nothing to ask.
    if !spec.lang.may_ask() {
        return Ok(None);
    }
    if let Some(v) = version {
        spec.version = Some(v.to_string());
    }
    let cx = Cx::new(builder, index);
    let r = resolve_with(&cx, &spec)?;
    if r.runs.is_empty() {
        return Ok(None);
    }
    let mut out = String::new();
    out += &format!("{} {}\n", p.bold(&spec.name), p.dim(&format!("{} · from {} · {} package{}", r.version, spec.lang.registry(), r.count, if r.count == 1 { "" } else { "s" })));
    out += &format!("{}\n", p.dim("Built here from its source, not reviewed by nami."));
    out += &format!("{}\n", p.bold("Effects"));
    for line in &r.runs {
        out += &format!("  {line}\n");
    }
    for n in &r.notes {
        out += &format!("  {n}\n");
    }
    out += "  every file pinned by its sha256 in nami.lock\n";
    if !file.is_empty() {
        out += &format!("{}\n", p.dim(&format!("Goes into {file}")));
    }
    Ok(Some((out, r.version)))
}

// ---------- search and info ----------

pub(crate) fn item(lang: Lang, name: &str, version: &str, description: Option<String>, homepage: Option<String>, license: Option<String>, installed: bool) -> crate::query::Item {
    crate::query::Item {
        attr: format!("{}{name}", lang.prefix()),
        name: format!("{name}-{version}"),
        version: version.to_string(),
        description: description.clone(),
        homepage,
        license,
        app: false,
        installed,
        program: None,
        icon: None,
        unfree: false,
        builds_here: true,
        publisher: None,
        title: None,
        summary: description,
        about: None,
        categories: Vec::new(),
        screenshots: Vec::new(),
        popularity: None,
        desktop: Vec::new(),
        source: Some(lang.source().to_string()),
        unavailable: here(lang).err().map(|e| e.to_string()),
        community: None,
        effects: Vec::new(),
        effect_tags: Vec::new(),
        also: Vec::new(), same: Vec::new(),
    }
}

/// Set while a search looks up names in passing: then a registry gets one short try.
static QUICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A registry's answer, as JSON.
pub(crate) fn get_json(store: &Store, url: &str) -> Result<Option<serde_json::Value>> {
    let quick = QUICK.load(std::sync::atomic::Ordering::Relaxed);
    let mut tries = if quick { 2 } else { 0 };
    loop {
        match store.http().get(url).timeout(std::time::Duration::from_secs(if quick { 4 } else { 20 })).call() {
            Ok(r) => {
                let text = r.into_string()?;
                return Ok(Some(serde_json::from_str(&text).with_context(|| format!("reading {url}"))?));
            }
            Err(crate::net::Error::Status(404 | 410, _)) => return Ok(None),
            Err(crate::net::Error::Transport(_)) if tries < 2 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
            }
            Err(e) => bail!("asking {url}: {e}"),
        }
    }
}

/// A registry's answer, as text.
pub(crate) fn get_text(store: &Store, url: &str) -> Result<Option<String>> {
    match store.http().get(url).timeout(std::time::Duration::from_secs(30)).call() {
        Ok(r) => Ok(Some(r.into_string()?)),
        Err(crate::net::Error::Status(404 | 410, _)) => Ok(None),
        Err(e) => Err(anyhow!("asking {url}: {e}")),
    }
}

/// `q`'s matches in `lang`'s registry, most fitting first.
pub fn search(store: &Store, lang: Lang, q: &str, limit: usize) -> Result<Vec<crate::query::Item>> {
    match lang {
        Lang::Pypi => pypi::search(store, q),
        Lang::Npm => npm::search(store, q, limit),
        Lang::Crates => crates::search(store, q, limit),
        Lang::Go => golang::search(store, q),
        Lang::Gem => gem::search(store, q, limit),
        Lang::Dotnet => nuget::search(store, q, limit),
        Lang::Hackage => hackage::search(store, q, limit),
        Lang::Luarocks => luarocks::search(store, q, limit),
    }
}

/// The registry's word on `entry`.
pub fn info(store: &Store, entry: &str) -> Result<crate::query::Item> {
    let spec = parse(entry).with_context(|| format!("{entry}: not a package name its registry has"))?;
    let found = match spec.lang {
        Lang::Pypi => pypi::info(store, &spec),
        Lang::Npm => npm::info(store, &spec),
        Lang::Crates => crates::info(store, &spec),
        Lang::Go => golang::info(store, &spec),
        Lang::Gem => gem::info(store, &spec),
        Lang::Dotnet => nuget::info(store, &spec),
        Lang::Hackage => hackage::info(store, &spec),
        Lang::Luarocks => luarocks::info(store, &spec),
    }?;
    found.with_context(|| format!("{} has no package called {}", spec.lang.registry(), spec.name))
}

/// What `nami info` says of one: the registry's word, and how nami builds it.
pub fn shown(i: &crate::query::Item, p: crate::style::Paint) -> String {
    let lang = i.source.as_deref().and_then(Lang::by_source).unwrap_or(Lang::Pypi);
    let name = i.attr.trim_start_matches(lang.prefix());
    let mut out = format!("{} {}\n", p.bold(name), p.dim(&format!("{} · from {}", i.version, lang.registry())));
    if let Some(d) = i.description.as_deref().filter(|d| !d.is_empty()) {
        out += &format!("{d}\n");
    }
    if let Some(h) = &i.homepage {
        out += &format!("{}\n", p.dim(h));
    }
    if let Some(l) = &i.license {
        out += &format!("{}\n", p.dim(&format!("License: {l}")));
    }
    out += &format!("{}\n", p.dim(&format!("Built here: {}", how_built(lang))));
    if let Some(u) = &i.unavailable {
        out += &format!("{}\n", p.dim(u));
    }
    out += &format!("Install: nami install {}\n", i.attr);
    out
}

fn how_built(lang: Lang) -> &'static str {
    match lang {
        Lang::Pypi => "its wheels and those it needs, resolved with uv, in a Python environment of its own (Python from nixpkgs)",
        Lang::Npm => "its package and those it needs, as package-lock.json pins them, install scripts left out (Node.js from nixpkgs)",
        Lang::Crates => "with cargo, from crates.io's crates as its Cargo.lock pins them (Rust from nixpkgs); its crates' build scripts run in nami's sandbox",
        Lang::Go => "with go install, from the module proxy's modules, checked against go.sum (Go from nixpkgs, without cgo)",
        Lang::Gem => "with gem install, from RubyGems' gems as bundler resolves them (Ruby from nixpkgs); native extensions are compiled in nami's sandbox",
        Lang::Dotnet => "with dotnet tool install, from its package on NuGet (the .NET SDK from nixpkgs); it runs on nixpkgs' .NET runtime",
        Lang::Hackage => "with cabal install, from Hackage's packages as cabal's solver pins them (GHC and cabal from nixpkgs); Template Haskell and Setup.hs run in nami's sandbox",
        Lang::Luarocks => "with luarocks install, from LuaRocks' rocks (Lua and LuaRocks from nixpkgs); a rock's Makefile or build commands run in nami's sandbox",
    }
}

/// Matches from the registries after the others in a search: `--source <registry>` asks one
/// in full; else, on a terminal, each registry's package of exactly that name, if it has one.
pub fn add_to_search(store: &Store, items: &mut Vec<crate::query::Item>, q: &str, source: Option<&str>, listed: &[String], loud: bool) {
    let q = q.trim();
    if q.len() < 2 {
        return;
    }
    let langs: Vec<Lang> = match source.and_then(Lang::by_source) {
        Some(l) => vec![l],
        None => Lang::ALL.to_vec(),
    };
    let full = source.is_some();
    QUICK.store(!full, std::sync::atomic::Ordering::Relaxed);
    let found: Vec<(Lang, Result<Vec<crate::query::Item>>)> = std::thread::scope(|s| {
        let hs: Vec<_> = langs
            .iter()
            .map(|&l| {
                s.spawn(move || {
                    let r = if full {
                        search(store, l, q, 40)
                    } else if l == Lang::Go {
                        Ok(Vec::new())
                    } else {
                        // Exactly that name, else nothing: a registry's every match would bury the rest.
                        match l {
                            Lang::Go => Ok(Vec::new()),
                            // Hackage's names have capitals (ShellCheck): found as typed.
                            Lang::Hackage => info(store, &format!("{}{q}", l.prefix())).map(|i| vec![i]).or_else(|_| Ok(Vec::new())),
                            _ => info(store, &format!("{}{}", l.prefix(), q.to_lowercase())).map(|i| vec![i]).or_else(|_| Ok(Vec::new())),
                        }
                    };
                    (l, r)
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    QUICK.store(false, std::sync::atomic::Ordering::Relaxed);
    for (l, r) in found {
        match r {
            Ok(mut v) => {
                for i in &mut v {
                    i.installed = listed.iter().any(|x| parse(x).is_some_and(|s| s.lang == l && format!("{}{}", l.prefix(), s.name) == i.attr));
                }
                items.extend(v);
            }
            Err(e) if loud => eprintln!("{}: {e:#}", l.registry()),
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_parse() {
        let s = parse("pypi:ruff").unwrap();
        assert_eq!((s.lang, s.name.as_str(), s.version), (Lang::Pypi, "ruff", None));
        let s = parse("pypi:ruff@0.5.0").unwrap();
        assert_eq!(s.version.as_deref(), Some("0.5.0"));
        let s = parse("npm:@angular/cli@17.0.1").unwrap();
        assert_eq!((s.name.as_str(), s.version.as_deref()), ("@angular/cli", Some("17.0.1")));
        assert_eq!(s.short(), "cli");
        let s = parse("npm:@angular/cli").unwrap();
        assert_eq!((s.name.as_str(), s.version), ("@angular/cli", None));
        let s = parse("go:github.com/charmbracelet/glow@v1.5.1").unwrap();
        assert_eq!((s.lang, s.name.as_str(), s.version.as_deref()), (Lang::Go, "github.com/charmbracelet/glow", Some("v1.5.1")));
        assert_eq!(s.short(), "glow");
        assert_eq!(parse("go:github.com/charmbracelet/glow/v2").unwrap().short(), "glow");
        assert_eq!(parse("go:golang.org/x/tools/cmd/stringer").unwrap().short(), "stringer");
        assert_eq!(parse("crates:ripgrep").unwrap().lang, Lang::Crates);
        assert_eq!(parse("gem:lolcat@100.0.1").unwrap().version.as_deref(), Some("100.0.1"));
        let s = parse("dotnet:dotnet-ef@9.0.0").unwrap();
        assert_eq!((s.lang, s.name.as_str(), s.version.as_deref(), s.short()), (Lang::Dotnet, "dotnet-ef", Some("9.0.0"), "dotnet-ef".to_string()));
        assert_eq!(parse("dotnet:Microsoft.dotnet-interactive").unwrap().name, "Microsoft.dotnet-interactive");
        let s = parse("hackage:ShellCheck@0.11.0").unwrap();
        assert_eq!((s.lang, s.name.as_str(), s.version.as_deref()), (Lang::Hackage, "ShellCheck", Some("0.11.0")));
        assert_eq!(parse("hackage:ghc-lib-parser").unwrap().name, "ghc-lib-parser");
        let s = parse("luarocks:luacheck@1.2.0-1").unwrap();
        assert_eq!((s.lang, s.name.as_str(), s.version.as_deref()), (Lang::Luarocks, "luacheck", Some("1.2.0-1")));
        assert!(Lang::Hackage.may_ask() && Lang::Luarocks.may_ask() && !Lang::Dotnet.may_ask());
        for l in Lang::ALL {
            assert_eq!(Lang::by_source(l.source()), Some(l));
            assert!(parse(l.example()).is_some_and(|s| s.lang == l), "{}", l.example());
        }
        for bad in ["pypi:", "pypi:-x", "npm:Upper", "go:glow", "go:github.com/../x", "crates:9lives", "gem:a b", "pypi:ruff@", "pypi:ruff@ 1", "ruff", "cargo:ripgrep", "hackage:a_b", "hackage:x--y", "hackage:2048", "hackage:x.y", "dotnet:-x", "dotnet:a/b", "luarocks:a b"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        assert!(is_lang("pypi:anything") && !is_lang("aur:yay") && !is_lang("github:o/r"));
        assert_eq!(parse("pypi:ruff@0.5.0").unwrap().entry(), "pypi:ruff@0.5.0");
    }

    #[test]
    fn approvals_carry_a_version() {
        let a = approved("crates:ripgrep", "14.1.1");
        assert_eq!(a, "crates:ripgrep#approved=14.1.1");
        assert_eq!(split_approved(&a), ("crates:ripgrep", Some("14.1.1")));
        assert_eq!(parse(&a).unwrap().name, "ripgrep");
        assert_eq!(split_approved("crates:ripgrep#approved=a b"), ("crates:ripgrep#approved=a b", None));
        assert_eq!(split_approved("aur:x#approved=1.0"), ("aur:x#approved=1.0", None));
    }

    #[test]
    fn the_approved_version_goes_into_the_lock() {
        let dir = std::env::temp_dir().join(format!("nami-langs-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("nami.lock");
        pin_approved(&lock, "crates:ripgrep", "14.1.1").unwrap();
        let l = crate::lock::load(&lock).unwrap();
        assert_eq!(l.packages["crates:ripgrep"].rev.as_deref(), Some("14.1.1"));
        assert!(l.packages["crates:ripgrep"].paths.is_empty());
        assert!(pin_approved(&lock, "crates:ripgrep", "no version").is_err());
        // A build's record: its version, its files with their sha256, and they read back.
        let mut l = l;
        l.packages.insert("npm:prettier".into(), crate::lock::Locked { name: "prettier-3.3.3".into(), paths: vec!["/nix/store/00000000000000000000000000000000-npm-prettier-3.3.3".into()], rev: Some("3.3.3".into()), inputs: vec![] });
        l.downloads.insert(
            "npm:prettier".into(),
            vec![
                Download { url: "https://registry.npmjs.org/prettier/-/prettier-3.3.3.tgz".into(), sha256: "a".repeat(64) },
                Download { url: "https://registry.npmjs.org/ms/-/ms-2.1.3.tgz#node_modules/debug/node_modules/ms".into(), sha256: "b".repeat(64) },
            ],
        );
        crate::lock::save(&lock, &l).unwrap();
        let back = crate::lock::load(&lock).unwrap();
        assert_eq!(back, l);
        let r = Resolved::pinned("3.3.3", &back.downloads["npm:prettier"]);
        assert_eq!(r.files[1].name, "ms-2.1.3.tgz");
        assert_eq!(r.files[1].sha256.as_deref(), Some("b".repeat(64).as_str()));
        assert_eq!(crate::prefetch::npm_place(&r.files[1].url).as_deref(), Some("node_modules/debug/node_modules/ms"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
