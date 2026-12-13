//! Mac App Store apps: `- appstore:xcode` (or by its id, `- appstore:497799835`) in a person's
//! user.nami.yaml.
//!
//! A name is the app's App Store name as a slug (`final-cut-pro`), or the part of it before a
//! tagline (`pages` for "Pages: Create Documents"). It's found with Apple's search in this Mac's
//! store (`resolve`): one app of that name is it; two or more are refused, with their ids.
//! nami.lock keeps the id a name was found as, so later applies don't search again.
//!
//! The App Store installs them, through `mas` (nixpkgs' mas, else its signed release from
//! GitHub, pinned by sha256): nami never sees or asks for an Apple Account password. An app
//! installs only when the App Store is signed in and the account has it: `mas get` takes a
//! free app (the App Store records it as bought), a paid one must be bought in the App Store
//! first. What went wrong is read from mas's exit code and words (`classify`) and said as what
//! to do.
//!
//! The App Store installs only an app's current version, into /Applications, and updates it
//! itself (unless that's turned off in its settings). nami.lock keeps the app id and the
//! version installed (`appstore:<id>-<version>`); `apply --locked` installs the current one and says so.
//! `nami upgrade` runs `mas upgrade` for the apps the file lists. Removing one moves it to the
//! Trash (`mas uninstall`), but only an app nami installed: one that was there before is left.
//! Names are found with Apple's iTunes Search API (`entity=macSoftware`), in this Mac's store.
//! On Linux, appstore: entries are left out, so one user.nami.yaml does for both.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::profile::Entry;

pub const PREFIX: &str = "appstore:";
pub const SOURCE: &str = "appstore";
pub const FROM: &str = "from the Mac App Store";
const API: &str = "https://itunes.apple.com";
const LOOKUP_FOR: u64 = 24 * 3600;
const MAX_JSON: u64 = 32 << 20;

pub fn is_appstore(p: &str) -> bool {
    p.starts_with(PREFIX)
}

pub fn id(p: &str) -> Option<&str> {
    p.strip_prefix(PREFIX)
}

/// An App Store app's id (Apple's "ADAM ID"): digits, as in its page's address (`id497799835`).
pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 15 && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
}

/// An App Store name, as a file lists it: lowercase letters and digits, words joined by hyphens
/// (`final-cut-pro`). Digits alone are an id.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && !s.bytes().all(|b| b.is_ascii_digit()) && slugify(s) == s
}

/// A name as a slug: lowercase, what isn't a letter or digit a hyphen, one at most between words.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// The slugs an App Store name answers to: all of it, and the part before a tagline
/// ("Pages: Create Documents" is `pages-create-documents` and `pages`).
pub fn slugs_of(name: &str) -> Vec<String> {
    let mut out = vec![slugify(name)];
    let cut = [":", " – ", " — ", " - "].iter().filter_map(|sep| name.find(sep)).min();
    if let Some(at) = cut {
        let base = slugify(&name[..at]);
        if !base.is_empty() && !out.contains(&base) {
            out.push(base);
        }
    }
    out
}

/// `appstore:<what was typed>` as a file lists it: an id unchanged, a name as its slug.
pub fn normal(p: &str) -> String {
    match id(p) {
        Some(i) if !valid_id(i) && !slugify(i).is_empty() => format!("{PREFIX}{}", slugify(i)),
        _ => p.to_string(),
    }
}

/// What a name comes to among the App Store's apps.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    One(App),
    /// Distinct apps of that name.
    Several(Vec<App>),
    /// No app of that name: the names of those found instead, closest first.
    None(Vec<String>),
}

/// The app among `apps` (a search's) that a name is: a Mac app's; when no Mac app has the name,
/// an iPhone and iPad app's (which mas can't install, so the install says that of it).
pub fn resolve_in(slug: &str, apps: &[App]) -> Resolved {
    let named = |ios: bool| -> Vec<App> {
        let mut out: Vec<App> = Vec::new();
        for a in apps.iter().filter(|a| a.ios == ios && slugs_of(&a.name).iter().any(|s| s == slug)) {
            if !out.iter().any(|b| b.id == a.id) {
                out.push(a.clone());
            }
        }
        out
    };
    let mut found = named(false);
    if found.is_empty() {
        found = named(true);
    }
    match found.len() {
        1 => Resolved::One(found.remove(0)),
        0 => {
            // Mac apps whose name has the name's words first, then the rest, as the search ranked them.
            let words: Vec<&str> = slug.split('-').collect();
            let has = |a: &App| words.iter().all(|w| slugify(&a.name).split('-').any(|x| x.starts_with(w)));
            let mut names: Vec<String> = Vec::new();
            for a in apps.iter().filter(|a| !a.ios && has(a)).chain(apps.iter().filter(|a| !a.ios && !has(a))) {
                if !names.contains(&a.name) && names.len() < 5 {
                    names.push(a.name.clone());
                }
            }
            Resolved::None(names)
        }
        _ => Resolved::Several(found),
    }
}

/// The app a name is, in this Mac's store: Apple's search for its words, with Apple's own apps
/// that its search can miss.
pub fn resolve(slug: &str) -> Result<Resolved> {
    let apps = search_all(&slug.replace('-', " "), 50, true)?;
    Ok(resolve_in(slug, &apps))
}

/// What's said when a name isn't one app: the apps of that name, or the closest names found.
pub fn unresolved(slug: &str, r: &Resolved) -> String {
    match r {
        Resolved::One(_) => String::new(),
        Resolved::Several(apps) => {
            let rows: Vec<String> = apps.iter().map(|a| format!("  {}  {PREFIX}{}  ({})", a.name, a.id, a.seller.as_deref().unwrap_or("seller unknown"))).collect();
            format!("{} App Store apps are named {slug}:\n{}\nList the one you want by its id, as `- {PREFIX}{}  # {}`", apps.len(), rows.join("\n"), apps[0].id, apps[0].name)
        }
        Resolved::None(names) if names.is_empty() => format!("this Mac's App Store ({}) has no Mac app named {slug}", country().to_uppercase()),
        Resolved::None(names) => format!("this Mac's App Store ({}) has no Mac app named {slug}. Closest: {}", country().to_uppercase(), names.join(", ")),
    }
}

/// The id nami.lock has for a listed app (its entry is `appstore:<id>-<version>`).
pub fn locked_id(old: &crate::lock::Lock, listed: &str) -> Option<String> {
    let i = old.packages.get(listed)?.name.strip_prefix(PREFIX)?.split('-').next()?;
    valid_id(i).then(|| i.to_string())
}

/// `appstore:497799835-16.2`: what tells an App Store app's profile entry from others.
pub fn entry_name(id: &str, version: &str) -> String {
    let v: String = version.chars().map(|c| if c.is_ascii_alphanumeric() || "+-._".contains(c) { c } else { '_' }).collect();
    format!("{PREFIX}{id}-{v}")
}

pub fn is_entry(e: &Entry) -> bool {
    e.attr.starts_with(PREFIX)
}

/// The app's id, from its entry's name (`appstore:497799835-16.2`): a name entry has it there too.
pub fn entry_id(e: &Entry) -> Option<&str> {
    let from_name = e.name.strip_prefix(PREFIX).and_then(|n| n.split('-').next()).filter(|i| valid_id(i));
    from_name.or_else(|| id(&e.attr).filter(|i| valid_id(i)))
}

pub fn entry_version(e: &Entry) -> String {
    let Some(id) = entry_id(e) else { return String::new() };
    e.name.strip_prefix(&format!("{PREFIX}{id}-")).unwrap_or_default().to_string()
}

/// The same version, as an entry's name has it (`16.2 (beta)` is `16.2__beta_`).
fn same_version(entry: &str, version: &str) -> bool {
    entry_name("0", version).strip_prefix(&format!("{PREFIX}0-")) == Some(entry)
}

/// What nami.lock and the person are told when the App Store's version isn't nami.lock's.
pub fn current_only(name: &str, now: &str, locked: &str) -> String {
    format!("the App Store installs only an app's current version: {name} {now} (nami.lock has {locked})")
}

/// What `nami check` says of an `appstore:` entry.
pub fn check_entry(p: &str, system: bool) -> Option<(crate::config::Severity, String, Option<String>)> {
    use crate::config::Severity;
    let i = id(p)?;
    if !valid_id(i) && !valid_name(i) {
        let hint = if slugify(i).is_empty() { "`nami search <word>` finds them, on a Mac".to_string() } else { format!("write it as {PREFIX}{}", slugify(i)) };
        return Some((Severity::Error, format!("{p}: an App Store app is listed by its name in lowercase, words joined by hyphens (appstore:final-cut-pro), or by its id (appstore:424389933)"), Some(hint)));
    }
    if system {
        return Some((Severity::Error, format!("{p}: App Store apps are each person's (their Apple Account's)"), Some("list it in your user.nami.yaml".into())));
    }
    if !crate::index::MAC {
        return Some((Severity::Note, format!("{p}: an app from the Mac App Store, left out on Linux"), None));
    }
    None
}

// ---------- What the App Store says of an app: the iTunes Search API ----------

/// One Mac app, as Apple's lookup and search have it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub bundle_id: String,
    #[serde(default)]
    pub version: String,
    /// In the store's currency; 0 is free.
    #[serde(default)]
    pub price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formatted_price: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seller: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_macos: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    /// An iPhone and iPad app (`kind: software`), which mas can't install.
    #[serde(default)]
    pub ios: bool,
}

impl App {
    pub fn paid(&self) -> bool {
        self.price > 0.0
    }

    pub fn shown_price(&self) -> String {
        self.formatted_price.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| format!("{:.2}", self.price))
    }
}

/// The apps in a lookup or search answer; `all` keeps iPhone and iPad apps too.
pub fn parse_results(v: &Value, all: bool) -> Vec<App> {
    let s = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    v.get("results").and_then(Value::as_array).into_iter().flatten().filter_map(|r| {
        if r.get("wrapperType").and_then(Value::as_str) != Some("software") {
            return None;
        }
        let ios = r.get("kind").and_then(Value::as_str) != Some("mac-software");
        if ios && !all {
            return None;
        }
        let summary = s(r, "description").map(|d| first_sentence(&d));
        Some(App {
            id: r.get("trackId")?.as_u64()?,
            name: s(r, "trackName")?,
            bundle_id: s(r, "bundleId").unwrap_or_default(),
            version: s(r, "version").unwrap_or_default(),
            price: r.get("price").and_then(Value::as_f64).unwrap_or(0.0),
            formatted_price: s(r, "formattedPrice"),
            seller: s(r, "sellerName").or_else(|| s(r, "artistName")),
            summary,
            icon: s(r, "artworkUrl512").or_else(|| s(r, "artworkUrl100")),
            minimum_macos: s(r, "minimumOsVersion"),
            page: s(r, "trackViewUrl").map(|u| u.split('?').next().unwrap_or(&u).to_string()),
            genre: s(r, "primaryGenreName"),
            ios,
        })
    }).collect()
}

/// A description's first line, up to its first sentence: what a search row has room for.
fn first_sentence(d: &str) -> String {
    let line = d.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("***")).unwrap_or_default();
    let end = line.char_indices().find(|&(i, c)| matches!(c, '.' | '!' | '?') && line[i + c.len_utf8()..].starts_with(' ')).map(|(i, c)| i + c.len_utf8());
    let s = end.map_or(line, |e| &line[..e]);
    if s.chars().count() > 160 { format!("{}…", s.chars().take(159).collect::<String>()) } else { s.to_string() }
}

/// The App Store country of a macOS locale (`en_DK` is Denmark's store): its region, lowercase.
pub fn country_of(locale: &str) -> Option<String> {
    let l = locale.split(['@', '.']).next()?;
    let region = l.split(['_', '-']).nth(1)?;
    (region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic())).then(|| region.to_ascii_lowercase())
}

/// This Mac's store: its region setting, else the US store.
fn country() -> String {
    if let Ok(c) = std::env::var("NAMI_APPSTORE_COUNTRY")
        && c.len() == 2
    {
        return c.to_ascii_lowercase();
    }
    if !crate::index::MAC {
        return "us".into();
    }
    let out = Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLocale"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.ok().and_then(|o| country_of(String::from_utf8_lossy(&o.stdout).trim())).unwrap_or_else(|| "us".into())
}

fn api() -> String {
    std::env::var("NAMI_APPSTORE_API").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| API.into())
}

fn http() -> crate::net::Agent {
    crate::net::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(Duration::from_secs(15)).user_agent(concat!("nami/", env!("CARGO_PKG_VERSION"))).build()
}

fn fetch(url: &str) -> Result<Value> {
    let answer = http().get(url).call().map_err(|e| match e {
        crate::net::Error::Status(code, _) => anyhow::anyhow!("the App Store's search answered {code}"),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't reach the App Store's search ({t})"),
    })?;
    let mut data = Vec::new();
    answer.into_reader().take(MAX_JSON).read_to_end(&mut data)?;
    serde_json::from_slice(&data).context("reading the App Store's answer")
}

fn cache_dir() -> Option<PathBuf> {
    if crate::profile::is_root() {
        return Some(crate::layout::cache(&crate::migrate::var_dir(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())))).join("appstore"));
    }
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("nami/appstore"))
}

/// An answer kept a day, by what was asked (`lookup-<id>-<country>`, `search-<term>-<hash>-<limit>-<country>`).
fn cached(key: &str, url: &str) -> Result<Value> {
    let file = cache_dir().map(|d| d.join(format!("{key}.json")));
    if let Some(f) = &file
        && let Ok(m) = f.metadata()
        && m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() < LOOKUP_FOR)
        && let Ok(v) = serde_json::from_slice(&std::fs::read(f).unwrap_or_default())
    {
        return Ok(v);
    }
    match fetch(url) {
        Ok(v) => {
            if let (Some(f), Ok(data)) = (&file, serde_json::to_vec(&v)) {
                let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")));
                let _ = crate::store::write_atomic(f, &data);
            }
            Ok(v)
        }
        // Without the network, what was kept, however old.
        Err(e) => file.and_then(|f| serde_json::from_slice(&std::fs::read(f).ok()?).ok()).ok_or(e),
    }
}

/// The app with this id in this Mac's store, iPhone and iPad apps too (so they can be said no to).
pub fn lookup(id: &str) -> Result<Option<App>> {
    ensure!(valid_id(id), "{id:?} isn't an App Store app's id");
    let cc = country();
    let v = cached(&format!("lookup-{id}-{cc}"), &format!("{}/lookup?id={id}&country={cc}", api()))?;
    Ok(parse_results(&v, true).into_iter().find(|a| a.id.to_string() == id))
}

/// Mac apps whose name matches `term`, in this Mac's store.
pub fn search(term: &str, limit: usize) -> Result<Vec<App>> {
    search_all(term, limit, false)
}

/// The same; `all` keeps iPhone and iPad apps too.
fn search_all(term: &str, limit: usize, all: bool) -> Result<Vec<App>> {
    let term = term.trim().to_lowercase();
    if term.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let cc = country();
    let key: String = term.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(60).collect();
    let q: String = term.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let v = cached(&format!("search-{key}-{}-{}-{cc}", crate::catalog::sha256_hex(term.as_bytes()).get(..8).unwrap_or_default(), limit.clamp(1, 50)), &format!("{}/search?term={q}&entity=macSoftware&limit={}&country={cc}", api(), limit.clamp(1, 50)))?;
    let mut found = parse_results(&v, all);
    // Apple's search leaves out some of Apple's own apps (Xcode for "xcode"): those whose name
    // the term starts, looked up by id, first.
    let mut own: Vec<App> = apple_apps_named(&term).filter(|id| !found.iter().any(|a| a.id == *id)).filter_map(|id| lookup(&id.to_string()).ok().flatten()).collect();
    own.append(&mut found);
    Ok(own)
}

/// Apple's own Mac apps that Apple's search API can miss, by name and id.
const APPLE_APPS: [(&str, u64); 10] = [
    ("xcode", 497799835),
    ("imovie", 408981434),
    ("garageband", 682658836),
    ("final cut pro", 424389933),
    ("logic pro", 634148309),
    ("motion", 434290957),
    ("compressor", 424390742),
    ("mainstage", 634159523),
    ("apple configurator", 1037126344),
    ("apple remote desktop", 409907375),
];

/// The ids of Apple's apps whose name starts with `term` (lowercase), at least 3 letters of it.
fn apple_apps_named(term: &str) -> impl Iterator<Item = u64> + '_ {
    APPLE_APPS.iter().filter(move |(name, _)| term.chars().count() >= 3 && name.starts_with(term)).map(|(_, id)| *id)
}

// ---------- mas ----------

/// mas's signed release, when nixpkgs' isn't to be had: its arm64 and x86_64 installer packages.
const MAS_RELEASE: &str = "7.0.0";
const MAS_PKGS: [(&str, &str); 2] = [
    ("arm64", "bc218a854c85d9e1c95496a96b26287bb66056b95688b90f91d04fa62ed21b75"),
    ("x86_64", "9bca1de1fb6ea19c9e0b9d7b7c85249020c9ed65a9d434c2ef40896a2f3395f9"),
];

pub struct Mas(pub PathBuf);

/// nixpkgs' mas from the catalog; else mas's release from GitHub, checked by its sha256 and
/// kept in nami's cache.
pub fn mas(store: &crate::store::Store) -> Result<Mas> {
    if let Some(p) = std::env::var_os("NAMI_MAS").filter(|p| !p.is_empty()) {
        return Ok(Mas(PathBuf::from(p)));
    }
    let from_nixpkgs = (|| -> Result<PathBuf> {
        let index = crate::index::Index::load(store)?;
        let pkg = index.get("mas")?;
        let path = ["bin", "out"].into_iter().find_map(|o| pkg.outputs.get(o).cloned().flatten()).context("nixpkgs' mas has no programs")?;
        store.realise(std::slice::from_ref(&path))?;
        let bin = store.phys(&path).join("bin/mas");
        ensure!(bin.exists(), "nixpkgs' mas has no bin/mas");
        Ok(bin)
    })();
    match from_nixpkgs {
        Ok(p) => Ok(Mas(p)),
        Err(e) => {
            crate::say!("nixpkgs' mas can't be had here ({e:#}): using mas {MAS_RELEASE}'s signed release from GitHub");
            mas_release().map(Mas)
        }
    }
}

fn mas_release() -> Result<PathBuf> {
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
    let sha = MAS_PKGS.iter().find(|(a, _)| *a == arch).map(|(_, s)| *s).context("no mas release for this Mac")?;
    let dir = cache_dir().context("no folder to keep mas in")?.join(format!("mas-{MAS_RELEASE}-{}", &sha[..12]));
    if let Some(bin) = find_mas_binary(&dir) {
        return Ok(bin);
    }
    let url = format!("https://github.com/mas-cli/mas/releases/download/v{MAS_RELEASE}/mas-{MAS_RELEASE}-{arch}.pkg");
    let work = dir.with_extension(format!("part-{}", std::process::id()));
    let _ = crate::store::remove_tree(&work);
    std::fs::create_dir_all(&work)?;
    let pkg = work.join("mas.pkg");
    let got = crate::formulae::download(&url, &[], &pkg, Some(sha), "mas").with_context(|| format!("downloading mas {MAS_RELEASE}"));
    let expanded = got.and_then(|_| {
        let ok = Command::new("/usr/sbin/pkgutil").arg("--expand-full").arg(&pkg).arg(work.join("x")).stdin(Stdio::null()).stdout(Stdio::null()).status()?.success();
        ensure!(ok, "pkgutil couldn't open mas's installer package");
        Ok(())
    });
    if let Err(e) = expanded {
        let _ = crate::store::remove_tree(&work);
        return Err(e);
    }
    let _ = std::fs::remove_file(&pkg);
    let _ = crate::store::remove_tree(&dir);
    std::fs::rename(&work, &dir)?;
    find_mas_binary(&dir).context("mas's installer package has no mas in it")
}

/// The program itself in an expanded mas package (`…/opt/mas/libexec/bin/mas`).
fn find_mas_binary(dir: &Path) -> Option<PathBuf> {
    fn walk(d: &Path, depth: usize) -> Option<PathBuf> {
        if depth > 10 {
            return None;
        }
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let p = e.path();
            if p.ends_with("opt/mas/libexec/bin/mas") && p.is_file() {
                return Some(p);
            }
            if e.file_type().ok()?.is_dir()
                && let Some(f) = walk(&p, depth + 1)
            {
                return Some(f);
            }
        }
        None
    }
    walk(dir, 0)
}

/// How long mas may say nothing at all before it's stopped.
const QUIET: std::time::Duration = std::time::Duration::from_secs(120);
/// Added to what mas said when it was stopped for saying nothing.
pub const QUIET_WORDS: &str = "\n(nami stopped mas: it said nothing for 2 minutes)\n";

/// What a run of mas said and how it ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
}

impl Mas {
    /// Its words are shown as they come (dimmed) and kept, to be read after. mas that says
    /// nothing at all, not even a step of its progress, for `QUIET` is stopped: the App Store
    /// waits then for something nobody at this terminal can give (a sign-in, a dialog).
    fn run(&self, args: &[&str], shown: bool) -> Result<Ran> {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::Arc;
        let started = std::time::Instant::now();
        let heard = Arc::new(AtomicU64::new(0));
        let mut child = Command::new(&self.0)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("running {}", self.0.display()))?;
        let (out, err) = (child.stdout.take().context("mas's output")?, child.stderr.take().context("mas's errors")?);
        // What it said so far, readable without waiting for its pipes to close: a sudo it
        // started can keep them open after mas is stopped.
        let said = Arc::new(std::sync::Mutex::new(String::new()));
        let reader = |mut r: Box<dyn Read + Send>| {
            let heard = heard.clone();
            let said = said.clone();
            std::thread::spawn(move || {
                let (mut line, mut buf) = (String::new(), [0u8; 4096]);
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    heard.store(started.elapsed().as_secs(), Ordering::Relaxed);
                    let text = String::from_utf8_lossy(&buf[..n]);
                    if let Ok(mut all) = said.lock() {
                        all.push_str(&text);
                    }
                    for c in text.chars() {
                        if c == '\n' {
                            if shown && !line.trim().is_empty() {
                                crate::say!("  mas: {}", strip_escapes(&line));
                            }
                            line.clear();
                        } else {
                            line.push(c);
                        }
                    }
                }
                if shown && !line.trim().is_empty() {
                    crate::say!("  mas: {}", strip_escapes(&line));
                }
            })
        };
        let (a, b) = (reader(Box::new(out)), reader(Box::new(err)));
        let mut quiet = false;
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break Some(s);
            }
            if started.elapsed().as_secs().saturating_sub(heard.load(Ordering::Relaxed)) >= QUIET.as_secs() {
                let _ = child.kill();
                let _ = child.wait();
                quiet = true;
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        if !quiet {
            let _ = (a.join(), b.join());
        }
        let mut text = said.lock().map(|t| t.clone()).unwrap_or_default();
        if quiet {
            text.push_str(QUIET_WORDS);
        }
        Ok(Ran { code: status.and_then(|s| s.code()), out: text })
    }

    pub fn installed(&self) -> Result<Vec<Have>> {
        let r = self.run(&["list", "--json"], false)?;
        let list = parse_list(&r.out);
        // mas before 2 has no --json; its own words then.
        if list.is_empty() && r.code != Some(0) {
            let r = self.run(&["list"], false)?;
            return Ok(parse_list(&r.out));
        }
        Ok(list)
    }
}

/// Terminal colours and the progress line's returns, out of mas's words.
fn strip_escapes(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\r' {
            out.clear();
            continue;
        }
        out.push(c);
    }
    out
}

/// An installed App Store app, as `mas list` has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Have {
    pub id: String,
    pub name: String,
    pub version: String,
    pub path: Option<String>,
}

/// `mas list`'s lines: mas 2 and later write a JSON object per app (`--json`, and mas 7 without a
/// terminal); earlier ones `497799835  Xcode  (16.2)`.
pub fn parse_list(text: &str) -> Vec<Have> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with('{') {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let id = match v.get("adamID").or_else(|| v.get("id")) {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) => s.clone(),
                _ => continue,
            };
            if !valid_id(&id) {
                continue;
            }
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            out.push(Have { id, name: s("name"), version: s("version"), path: v.get("path").and_then(Value::as_str).map(String::from) });
            continue;
        }
        let Some((id, rest)) = line.split_once(char::is_whitespace) else { continue };
        if !valid_id(id) {
            continue;
        }
        let rest = rest.trim();
        let (name, version) = match rest.rfind(" (").filter(|_| rest.ends_with(')')) {
            Some(at) => (rest[..at].trim(), &rest[at + 2..rest.len() - 1]),
            None => (rest, ""),
        };
        out.push(Have { id: id.to_string(), name: name.to_string(), version: version.to_string(), path: None });
    }
    out
}

/// Why mas didn't install an app, from what it said and its exit code.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// No Apple Account signed in to the App Store (or its sign-in was cancelled).
    NotSignedIn,
    /// A paid app this Apple Account hasn't bought.
    NotBought,
    /// Bought with another Apple Account.
    OtherAccount,
    /// The App Store's installer runs as root: sudo asked for this Mac's password, with no
    /// terminal to ask in, or it wasn't given.
    NeedsPassword,
    /// No app with that id in this Mac's store.
    NotInStore,
    /// The app's current version wants a newer macOS.
    NewerMacos(String),
    Other(String),
}

/// `paid`: Apple's lookup gives a price above 0.
pub fn classify(ran: &Ran, paid: bool) -> Option<Failure> {
    if ran.code == Some(0) && !ran.out.contains("Error:") {
        return None;
    }
    if ran.out.contains(QUIET_WORDS.trim()) {
        return Some(Failure::Other("it said nothing for 2 minutes, so nami stopped it. The App Store may be waiting for you to sign in: open the App Store, sign in, then try again".into()));
    }
    let t = ran.out.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    Some(if has(&["sudo: a terminal is required", "sudo: no tty present", "a password is required", "incorrect password attempt", "sudo: 1 incorrect", "sudo: 3 incorrect"]) {
        Failure::NeedsPassword
    } else if has(&["redownload is not available for this apple", "different apple account", "another apple account", "different apple id", "purchased by a different"]) {
        Failure::OtherAccount
    } else if has(&["not signed in", "sign in to the app store", "sign in to the itunes", "no apple account", "signed out", "sign-in", "authentication failed", "authentication was cancelled", "authentication canceled", "user canceled"]) {
        Failure::NotSignedIn
    } else if has(&["no apps found in the app store for", "unknown app id", "no results found"]) {
        Failure::NotInStore
    } else if let Some(v) = needs_macos(&ran.out) {
        Failure::NewerMacos(v)
    } else if paid || has(&["not purchased", "hasn't been purchased", "has not been purchased", "not been bought", "purchase this app"]) {
        Failure::NotBought
    } else {
        let last = ran.out.lines().map(|l| strip_escapes(l).trim().to_string()).rfind(|l| !l.is_empty()).unwrap_or_else(|| format!("mas ended with {}", ran.code.map_or("a signal".to_string(), |c| format!("exit code {c}"))));
        Failure::Other(last.trim_start_matches("Error:").trim().to_string())
    })
}

/// "requires macOS 15.0 or later" in mas's or the App Store's words.
fn needs_macos(text: &str) -> Option<String> {
    let t = text.to_lowercase();
    let at = t.find("requires macos ").map(|i| i + "requires macos ".len())?;
    let v: String = t[at..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    (!v.is_empty()).then_some(v)
}

impl Failure {
    /// What to do, said plainly: never "type your password" for the Apple Account.
    pub fn said(&self, name: &str, id: &str, price: &str) -> String {
        let again = "then `nami apply` again";
        match self {
            Failure::NotSignedIn => format!("the App Store isn't signed in to an Apple Account. Open the App Store and sign in (bottom left of its window), {again}. nami never asks for your Apple Account's password"),
            Failure::NotBought => format!("{name} costs {price}, and this Apple Account hasn't bought it. Buy it in the App Store first (`open macappstore://apps.apple.com/app/id{id}`), {again}"),
            Failure::OtherAccount => format!("{name} was bought with another Apple Account. Sign in to the App Store with that one, or remove {name} and get it again with this one"),
            Failure::NeedsPassword => format!("the App Store's installer runs as root, so mas asks for this Mac's password (sudo), which needs a terminal. Run `nami install appstore:{id}` in Terminal"),
            Failure::NotInStore => format!("this Mac's App Store ({}) has no app {id}", country().to_uppercase()),
            Failure::NewerMacos(v) => format!("{name} needs macOS {v} or newer"),
            Failure::Other(why) => format!("mas couldn't install {name}: {why}"),
        }
    }
}

// ---------- The apps nami installed: a person's record ----------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Records {
    /// By app id: those nami installed, which it removes when they're no longer listed.
    #[serde(default)]
    pub installed: BTreeMap<String, Record>,
}

/// `~/Library/Application Support/nami/appstore.json`: App Store apps are each person's.
fn records_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join("Library/Application Support/nami/appstore.json"))
}

pub fn read_records() -> Records {
    records_file().and_then(|f| serde_json::from_slice(&std::fs::read(f).ok()?).ok()).unwrap_or_default()
}

fn write_records(r: &Records) {
    let Some(f) = records_file() else { return };
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")));
    if let Ok(data) = serde_json::to_vec_pretty(r)
        && let Err(e) = crate::store::write_atomic(&f, &data)
    {
        crate::say!("warning: couldn't write {}: {e:#}", f.display());
    }
}

// ---------- Installing ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub listed: String,
    pub id: String,
}

/// The file's App Store apps by id: a name is the id nami.lock has for it, else the app Apple's
/// search finds of that name. A name that isn't one app comes back with why.
pub fn want(packages: &[String], old: &crate::lock::Lock, locked: bool) -> (Vec<Wanted>, Vec<(String, String)>) {
    want_with(packages, old, locked, resolve)
}

fn want_with(packages: &[String], old: &crate::lock::Lock, locked: bool, resolve: impl Fn(&str) -> Result<Resolved>) -> (Vec<Wanted>, Vec<(String, String)>) {
    let (mut wanted, mut left) = (Vec::new(), Vec::new());
    for p in packages {
        let Some(i) = id(p) else { continue };
        if valid_id(i) {
            wanted.push(Wanted { listed: p.clone(), id: i.to_string() });
            continue;
        }
        if !valid_name(i) {
            continue;
        }
        if let Some(id) = locked_id(old, p) {
            wanted.push(Wanted { listed: p.clone(), id });
            continue;
        }
        if locked {
            left.push((p.clone(), "it isn't in nami.lock (apply without --locked to add it)".into()));
            continue;
        }
        match resolve(i) {
            Ok(Resolved::One(a)) => wanted.push(Wanted { listed: p.clone(), id: a.id.to_string() }),
            Ok(r) => left.push((p.clone(), unresolved(i, &r))),
            Err(e) => left.push((p.clone(), format!("{e:#}"))),
        }
    }
    (wanted, left)
}

pub struct Installed {
    pub entry: Entry,
    pub lock: crate::lock::Locked,
}

fn installed(w: &Wanted, version: &str) -> Installed {
    let name = entry_name(&w.id, version);
    Installed { entry: Entry { attr: w.listed.clone(), name: name.clone(), paths: Vec::new() }, lock: crate::lock::Locked { name, paths: Vec::new(), rev: None, inputs: Vec::new() } }
}

/// What a dry run shows: nami.lock's version, else the App Store's.
pub fn entries(wanted: &[Wanted], old: &crate::lock::Lock) -> Vec<Entry> {
    wanted
        .iter()
        .map(|w| {
            let name = old.packages.get(&w.listed).map(|l| l.name.clone()).unwrap_or_else(|| entry_name(&w.id, &lookup(&w.id).ok().flatten().map(|a| a.version).unwrap_or_else(|| "current".into())));
            Entry { attr: w.listed.clone(), name, paths: Vec::new() }
        })
        .collect()
}

/// One app installed by mas: got (free, bought by the install) or installed (bought before).
fn get(mas: &Mas, w: &Wanted, app: Option<&App>) -> std::result::Result<(), Failure> {
    let name = app.map_or(w.id.as_str(), |a| a.name.as_str());
    if let Some(a) = app {
        if a.ios {
            return Err(Failure::Other(format!("{name} is an iPhone and iPad app; mas installs Mac apps only")));
        }
        if let Some(min) = a.minimum_macos.as_deref().and_then(crate::casks::parse_macos) {
            let here = crate::casks::Platform::here().macos;
            if here != (0, 0) && crate::casks::cmp_macos(here, min) == std::cmp::Ordering::Less {
                return Err(Failure::NewerMacos(a.minimum_macos.clone().unwrap_or_default()));
            }
        }
    }
    let paid = app.is_some_and(App::paid);
    // `get` takes a free app for this Apple Account; `install` only one it has.
    let verb = if paid { "install" } else { "get" };
    crate::say!("Installing {name} from the Mac App Store (mas {verb} {}): sudo asks for this Mac's password.", w.id);
    let ran = mas.run(&[verb, &w.id], true).map_err(|e| Failure::Other(format!("{e:#}")))?;
    match classify(&ran, paid) {
        None => Ok(()),
        // mas before 2 calls `get` `purchase`.
        Some(Failure::Other(why)) if verb == "get" && ["unexpected argument", "unrecognized command", "unknown subcommand"].iter().any(|w| why.to_lowercase().contains(w)) => {
            let ran = mas.run(&["purchase", &w.id], true).map_err(|e| Failure::Other(format!("{e:#}")))?;
            classify(&ran, paid).map_or(Ok(()), Err)
        }
        Some(f) => Err(f),
    }
}

/// Installs the file's App Store apps that aren't there; `upgrade` runs `mas upgrade` for those
/// that are. Those that can't be had come back with what to do, so the rest of a setup still
/// comes up. nami.lock keeps the version installed; `locked` keeps nami.lock's entry unchanged
/// and says when the App Store's version isn't it.
pub fn install(store: &crate::store::Store, wanted: &[Wanted], old: &crate::lock::Lock, upgrade: bool, locked: bool) -> (Vec<Installed>, Vec<(String, String)>) {
    let (mut done, mut left) = (Vec::new(), Vec::new());
    if wanted.is_empty() {
        return (done, left);
    }
    if !crate::index::MAC {
        return (done, wanted.iter().map(|w| (w.listed.clone(), "App Store apps are Mac apps".to_string())).collect());
    }
    let mas = match mas(store) {
        Ok(m) => m,
        Err(e) => return (done, wanted.iter().map(|w| (w.listed.clone(), format!("mas, which installs App Store apps, can't be had: {e:#}"))).collect()),
    };
    let mut have = mas.installed().unwrap_or_default();
    if upgrade {
        let ids: Vec<&str> = wanted.iter().filter(|w| have.iter().any(|h| h.id == w.id)).map(|w| w.id.as_str()).collect();
        if !ids.is_empty() {
            let mut args = vec!["upgrade"];
            args.extend(&ids);
            match mas.run(&args, true) {
                Ok(r) => {
                    match classify(&r, false) {
                        None => {}
                        Some(f @ (Failure::NotSignedIn | Failure::NeedsPassword)) => crate::say!("warning: the App Store didn't update them: {}", f.said("them", ids[0], "")),
                        Some(Failure::Other(why)) => crate::say!("warning: the App Store didn't update them all: {why}"),
                        Some(_) => crate::say!("warning: the App Store didn't update them all (mas upgrade said why, above)"),
                    }
                }
                Err(e) => crate::say!("warning: mas upgrade: {e:#}"),
            }
            have = mas.installed().unwrap_or(have);
        }
    }
    let mut records = read_records();
    for w in wanted {
        let pinned = old.packages.get(&w.listed).filter(|l| l.name.starts_with(&format!("{PREFIX}{}-", w.id)));
        let pinned_version = pinned.map(|l| l.name[PREFIX.len() + w.id.len() + 1..].to_string());
        if locked && pinned.is_none() {
            left.push((w.listed.clone(), "it isn't in nami.lock (apply without --locked to add it)".into()));
            continue;
        }
        if let Some(h) = have.iter().find(|h| h.id == w.id) {
            match (locked, pinned, pinned_version.as_deref()) {
                (true, Some(l), Some(v)) => {
                    if !same_version(v, &h.version) {
                        crate::say!("{}: {}", w.listed, current_only(&h.name, &h.version, v));
                    }
                    done.push(Installed { entry: Entry { attr: w.listed.clone(), name: entry_name(&w.id, &h.version), paths: Vec::new() }, lock: l.clone() });
                }
                _ => done.push(installed(w, &h.version)),
            }
            continue;
        }
        let app = lookup(&w.id).ok().flatten();
        if app.is_none() && lookup(&w.id).is_ok() {
            left.push((w.listed.clone(), Failure::NotInStore.said(&w.id, &w.id, "")));
            continue;
        }
        let name = app.as_ref().map_or_else(|| w.id.clone(), |a| a.name.clone());
        if let Err(f) = get(&mas, w, app.as_ref()) {
            left.push((w.listed.clone(), f.said(&name, &w.id, &app.as_ref().map(App::shown_price).unwrap_or_default())));
            continue;
        }
        have = mas.installed().unwrap_or(have);
        let now = have.iter().find(|h| h.id == w.id).cloned();
        let version = now.as_ref().map(|h| h.version.clone()).or_else(|| app.as_ref().map(|a| a.version.clone())).unwrap_or_default();
        records.installed.insert(w.id.clone(), Record { name: name.clone(), path: now.and_then(|h| h.path) });
        match (locked, pinned, pinned_version.as_deref()) {
            (true, Some(l), Some(v)) => {
                if !same_version(v, &version) {
                    crate::say!("{}: {}", w.listed, current_only(&name, &version, v));
                }
                done.push(Installed { entry: Entry { attr: w.listed.clone(), name: entry_name(&w.id, &version), paths: Vec::new() }, lock: l.clone() });
            }
            _ => done.push(installed(w, &version)),
        }
    }
    write_records(&records);
    (done, left)
}

/// As a person's profile changes (`nami remove`, undo, rollback): an App Store app nami
/// installed that's no longer listed goes to the Trash; one listed that isn't here (an undo of
/// its removal) is installed again. Errors are said, never failed.
pub fn follow(store: &crate::store::Store, before: &[Entry], after: &[Entry]) {
    let ids = |l: &[Entry]| -> Vec<String> { l.iter().filter_map(entry_id).map(String::from).collect() };
    let (was, now) = (ids(before), ids(after));
    let gone: Vec<&String> = was.iter().filter(|i| !now.contains(i)).collect();
    let back: Vec<&String> = now.iter().filter(|i| !was.contains(i)).collect();
    if (gone.is_empty() && back.is_empty()) || !crate::index::MAC {
        return;
    }
    let mas = match mas(store) {
        Ok(m) => m,
        Err(e) => return crate::say!("warning: App Store apps: mas can't be had: {e:#}"),
    };
    let have = mas.installed().unwrap_or_default();
    let mut records = read_records();
    for id in gone {
        let Some(r) = records.installed.get(id).cloned() else {
            let name = have.iter().find(|h| &h.id == id).map_or_else(|| id.clone(), |h| h.name.clone());
            if have.iter().any(|h| &h.id == id) {
                crate::say!("{name} stays in Applications: it was on this Mac before nami listed it. Drag it to the Trash to remove it.");
            }
            continue;
        };
        if !have.iter().any(|h| &h.id == id) {
            records.installed.remove(id);
            continue;
        }
        crate::say!("Moving {} to the Trash (mas uninstall {id}; sudo may ask for this Mac's password).", r.name);
        match mas.run(&["uninstall", id], true) {
            Ok(ran) if classify(&ran, false).is_none() => {
                records.installed.remove(id);
                crate::say!("Removed {} (it's in the Trash).", r.name);
            }
            Ok(ran) => crate::say!("warning: {} stays: {}", r.name, classify(&ran, false).map(|f| f.said(&r.name, id, "")).unwrap_or_default()),
            Err(e) => crate::say!("warning: {} stays: {e:#}", r.name),
        }
    }
    for id in back {
        if have.iter().any(|h| &h.id == id) {
            continue;
        }
        let w = Wanted { listed: format!("{PREFIX}{id}"), id: id.clone() };
        let app = lookup(id).ok().flatten();
        let name = app.as_ref().map_or_else(|| id.clone(), |a| a.name.clone());
        match get(&mas, &w, app.as_ref()) {
            Ok(()) => {
                records.installed.insert(id.clone(), Record { name, path: None });
            }
            Err(f) => crate::say!("warning: {} isn't back: {}", name, f.said(&name, id, &app.as_ref().map(App::shown_price).unwrap_or_default())),
        }
    }
    write_records(&records);
}

// ---------- Search, info and list ----------

pub fn item(a: &App, installed: Option<&str>) -> crate::query::Item {
    let id = a.id.to_string();
    let version = installed.unwrap_or(&a.version).to_string();
    let mut about = Vec::new();
    if a.paid() {
        about.push(format!("{} in the App Store: buy it there first.", a.shown_price()));
    }
    about.push("The App Store updates it.".into());
    crate::query::Item {
        attr: format!("{PREFIX}{id}"),
        name: entry_name(&id, &version),
        version,
        description: a.summary.clone(),
        homepage: a.page.clone(),
        license: None,
        app: true,
        installed: installed.is_some(),
        program: None,
        icon: icon_file(a).filter(|f| f.is_file()).map(|f| f.display().to_string()),
        unfree: true,
        builds_here: false,
        publisher: a.seller.clone(),
        title: Some(a.name.clone()),
        summary: a.summary.clone(),
        about: Some(about.join(" ")),
        categories: Vec::new(),
        screenshots: Vec::new(),
        popularity: None,
        desktop: Vec::new(),
        source: Some(SOURCE.to_string()),
        unavailable: a.ios.then(|| "an iPhone and iPad app; mas installs Mac apps only".to_string()),
        community: None,
        effects: Vec::new(),
        effect_tags: if a.paid() { vec![format!("paid: {}", a.shown_price())] } else { Vec::new() },
        also: Vec::new(),
        same: Vec::new(),
    }
}

/// Where an app's icon is kept: the App Store's picture of it, fetched once.
fn icon_file(a: &App) -> Option<PathBuf> {
    let url = a.icon.as_deref()?;
    let ext = if url.ends_with(".jpg") { "jpg" } else { "png" };
    Some(cache_dir()?.join("icons").join(format!("{}.{ext}", a.id)))
}

/// The apps' icons that aren't kept yet, fetched side by side (a search's few), each at most
/// a few seconds: an app without one shows its first letter.
fn fetch_icons(apps: &[App]) {
    let wanted: Vec<(String, PathBuf)> = apps.iter().filter_map(|a| Some((a.icon.clone()?, icon_file(a)?))).filter(|(_, f)| !f.is_file()).collect();
    std::thread::scope(|s| {
        for (url, file) in &wanted {
            s.spawn(move || {
                let Ok(answer) = http().get(url).timeout(Duration::from_secs(5)).call() else { return };
                let mut data = Vec::new();
                if answer.into_reader().take(4 << 20).read_to_end(&mut data).is_ok() && !data.is_empty() {
                    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
                    let _ = crate::store::write_atomic(file, &data);
                }
            });
        }
    });
}

fn versions_of(installed: &[Entry]) -> BTreeMap<String, String> {
    installed.iter().filter_map(|e| Some((entry_id(e)?.to_string(), entry_version(e)))).collect()
}

/// After the catalog's and Homebrew's: the App Store's Mac apps whose name matches. One the
/// catalog has by that name says so (`also`), so an app's page offers either.
pub fn add_to_search(items: &mut Vec<crate::query::Item>, q: &str, limit: usize, installed: &[Entry]) {
    let hits = match search(q, limit) {
        Ok(h) => h,
        // Search goes on without the App Store's part when it can't be reached.
        Err(_) => return,
    };
    let have = versions_of(installed);
    fetch_icons(&hits);
    let shown: Vec<String> = hits.iter().map(|a| listed_as(a, &hits, installed)).collect();
    for (a, attr) in hits.iter().zip(shown) {
        let mut it = item(a, have.get(&a.id.to_string()).map(String::as_str));
        it.attr = attr;
        let lower = a.name.to_lowercase();
        if let Some(same) = items.iter_mut().find(|i| i.source.is_none() && i.title.as_deref().is_some_and(|t| t.to_lowercase() == lower)) {
            same.also.push(it.attr.clone());
            it.also.push(same.attr.clone());
        }
        items.push(it);
    }
}

/// How a search shows an app: as the person's file lists it, else by its name when that name is
/// this app alone among those found (`appstore:xcode`), else by its id.
fn listed_as(a: &App, found: &[App], installed: &[Entry]) -> String {
    let id = a.id.to_string();
    if let Some(e) = installed.iter().find(|e| entry_id(e) == Some(id.as_str())) {
        return e.attr.clone();
    }
    slugs_of(&a.name)
        .into_iter()
        .rev()
        .find(|s| valid_name(s) && matches!(resolve_in(s, found), Resolved::One(ref b) if b.id == a.id))
        .map_or_else(|| format!("{PREFIX}{id}"), |s| format!("{PREFIX}{s}"))
}

/// `nami info appstore:xcode` (or `appstore:497799835`): Apple's word on the app. A name is the
/// app the person's profile has for it, else the one Apple's search finds.
pub fn info(listed: &str, installed: &[Entry]) -> std::result::Result<crate::query::Item, String> {
    let i = id(listed).unwrap_or_default();
    let id = if valid_id(i) {
        i.to_string()
    } else if !valid_name(i) {
        return Err(format!("an App Store app is listed by its name in lowercase, words joined by hyphens ({})", normal(listed)));
    } else if let Some(have) = installed.iter().find(|e| e.attr == listed).and_then(entry_id) {
        have.to_string()
    } else {
        match resolve(i).map_err(|e| format!("{e:#}"))? {
            Resolved::One(a) => a.id.to_string(),
            r => return Err(unresolved(i, &r)),
        }
    };
    let a = lookup(&id).map_err(|e| format!("{e:#}"))?.ok_or_else(|| format!("the App Store has no Mac app {id} (in this Mac's store)"))?;
    fetch_icons(std::slice::from_ref(&a));
    let mut it = item(&a, versions_of(installed).get(&id).map(String::as_str));
    it.attr = listed.to_string();
    Ok(it)
}

pub fn list_item(e: &Entry) -> Option<crate::query::Item> {
    let id = entry_id(e)?;
    let version = entry_version(e);
    let a = lookup(id).ok().flatten().unwrap_or_else(|| App { id: id.parse().unwrap_or(0), name: read_records().installed.get(id).map_or_else(|| id.to_string(), |r| r.name.clone()), ..Default::default() });
    let mut it = item(&a, Some(&version));
    it.attr = e.attr.clone();
    Some(it)
}

/// The listed apps whose App Store version is newer than the one installed.
pub fn updates(installed: &[Entry]) -> Vec<(String, String, String)> {
    if !crate::index::MAC {
        return Vec::new();
    }
    installed
        .iter()
        .filter_map(|e| {
            let a = lookup(entry_id(e)?).ok().flatten()?;
            let now = entry_version(e);
            (!a.version.is_empty() && entry_name("0", &a.version) != entry_name("0", &now) && newer(&a.version, &now)).then(|| (e.attr.clone(), now, a.version))
        })
        .collect()
}

/// Whether version `a` is after `b`, by their numbers in order (`16.10` after `16.9`).
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(u64::MAX)).collect() };
    parts(a) > parts(b)
}

#[cfg(test)]
mod tests {
    #[test]
    fn mas_stopped_for_saying_nothing_says_to_sign_in() {
        let ran = Ran { code: None, out: format!("Installing...{QUIET_WORDS}") };
        match classify(&ran, false) {
            Some(Failure::Other(why)) => assert!(why.contains("sign in"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn apples_own_apps_by_the_start_of_their_name() {
        assert_eq!(apple_apps_named("xcode").collect::<Vec<_>>(), vec![497799835]);
        assert_eq!(apple_apps_named("logic").collect::<Vec<_>>(), vec![634148309]);
        assert_eq!(apple_apps_named("apple").collect::<Vec<_>>(), vec![1037126344, 409907375]);
        assert!(apple_apps_named("xc").next().is_none(), "two letters are too few");
        assert!(apple_apps_named("code").next().is_none(), "only the start of a name");
    }

    use super::*;

    fn fixture(name: &str) -> Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/appstore").join(name);
        serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap()
    }

    #[test]
    fn ids_and_entries() {
        assert!(valid_id("497799835") && valid_id("1"));
        assert!(!valid_id("") && !valid_id("0497") && !valid_id("49779983a") && !valid_id("1234567890123456"));
        assert_eq!(id("appstore:497799835"), Some("497799835"));
        let e = Entry { attr: "appstore:497799835".into(), name: entry_name("497799835", "16.2 (beta)"), paths: Vec::new() };
        assert_eq!(e.name, "appstore:497799835-16.2__beta_");
        assert!(is_entry(&e));
        assert_eq!(entry_version(&Entry { name: entry_name("497799835", "16.2"), ..e.clone() }), "16.2");
        let (w, left) = want_with(&["ripgrep".into(), "appstore:497799835".into(), "appstore:X Y".into()], &crate::lock::Lock::default(), false, |s| panic!("searched for {s}"));
        assert_eq!((w, left), (vec![Wanted { listed: "appstore:497799835".into(), id: "497799835".into() }], Vec::new()));
    }

    /// Apple's lookup of Xcode: free, its version, the macOS it needs, its page without the tracking.
    #[test]
    fn a_lookup_is_read() {
        let apps = parse_results(&fixture("lookup-xcode.json"), false);
        assert_eq!(apps.len(), 1);
        let x = &apps[0];
        assert_eq!((x.id, x.name.as_str(), x.bundle_id.as_str(), x.version.as_str()), (497799835, "Xcode", "com.apple.dt.Xcode", "27.2"));
        assert!(!x.paid() && !x.ios);
        assert_eq!(x.minimum_macos.as_deref(), Some("26.6"));
        assert_eq!(x.page.as_deref(), Some("https://apps.apple.com/us/app/xcode/id497799835"));
        assert_eq!(x.seller.as_deref(), Some("Apple Inc."));
        assert!(x.icon.as_deref().is_some_and(|i| i.ends_with("512x512bb.png")));
    }

    /// A search with entity=macSoftware gives iPhone and iPad apps too: only Mac apps are kept.
    #[test]
    fn a_search_keeps_mac_apps_and_their_prices() {
        let v = fixture("search-things.json");
        let apps = parse_results(&v, false);
        assert_eq!(apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Things 3", "Todoist: To-Do List & Calendar", "TickTick:To-Do List, Calendar"]);
        let things = &apps[0];
        assert!(things.paid());
        assert_eq!(things.shown_price(), "$49.99");
        let all = parse_results(&v, true);
        assert_eq!(all.len(), 5);
        assert!(all.iter().filter(|a| a.ios).count() == 2);
        let it = item(things, None);
        assert_eq!((it.attr.as_str(), it.source.as_deref(), it.title.as_deref()), ("appstore:904280696", Some(SOURCE), Some("Things 3")));
        assert_eq!(it.effect_tags, ["paid: $49.99"]);
        assert!(it.about.unwrap().starts_with("$49.99 in the App Store: buy it there first."));
        assert!(item(&all[3], None).unavailable.is_some());
    }

    #[test]
    fn a_description_gives_a_short_line() {
        assert_eq!(first_sentence("*** Award ***\n\nAirmail is a mail client. It is fast."), "Airmail is a mail client.");
        assert_eq!(first_sentence("Get things done! The award-winning app"), "Get things done!");
        assert_eq!(first_sentence("v1.2 is out"), "v1.2 is out");
    }

    #[test]
    fn a_locale_gives_its_store() {
        assert_eq!(country_of("en_DK").as_deref(), Some("dk"));
        assert_eq!(country_of("de-AT@calendar=gregorian").as_deref(), Some("at"));
        assert_eq!(country_of("en_US.UTF-8").as_deref(), Some("us"));
        assert_eq!(country_of("en"), None);
        assert_eq!(country_of("zh_Hans_CN"), None);
    }

    /// `mas list`: mas 7's JSON lines (recorded from its source: InstalledApp's description),
    /// and earlier mas's table.
    #[test]
    fn mas_lists_are_read() {
        let json = "{\"adamID\":497799835,\"bundleID\":\"com.apple.dt.Xcode\",\"displayNameWithExtensions\":\"Xcode.app\",\"name\":\"Xcode\",\"path\":\"/Applications/Xcode.app\",\"version\":\"16.2\"}\n{\"adamID\":904280696,\"name\":\"Things 3\",\"version\":\"3.21.6\"}\n";
        let l = parse_list(json);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], Have { id: "497799835".into(), name: "Xcode".into(), version: "16.2".into(), path: Some("/Applications/Xcode.app".into()) });
        let table = "497799835  Xcode                  (16.2)\n 904280696  Things 3              (3.21.6)\n1295203466  Microsoft Remote Desktop (10.9.10)\nWarning: something\n";
        let l = parse_list(table);
        assert_eq!(l.iter().map(|h| (h.id.as_str(), h.name.as_str(), h.version.as_str())).collect::<Vec<_>>(), [("497799835", "Xcode", "16.2"), ("904280696", "Things 3", "3.21.6"), ("1295203466", "Microsoft Remote Desktop", "10.9.10")]);
        assert!(parse_list(include_str!("../tests/fixtures/appstore/mas-list-empty.txt")).is_empty());
    }

    /// What went wrong, from mas's exit code and words (tests/fixtures/appstore: what mas 7 and the
    /// App Store's frameworks say, from mas's source and its known issues), and what's said to do.
    #[test]
    fn mas_failures_say_what_to_do() {
        let ran = |code, out: &str| Ran { code: Some(code), out: out.to_string() };
        let f = |name: &str| include_str!("../tests/fixtures/appstore/mas-errors.txt").split("\n--- ").find(|s| s.starts_with(name)).map(|s| s.split_once('\n').unwrap().1.to_string()).unwrap();
        assert_eq!(classify(&ran(0, "==> Downloading Xcode (16.2)\n==> Installed Xcode (16.2) in /Applications/Xcode.app\n"), false), None);
        assert_eq!(classify(&ran(1, &f("sudo-no-terminal")), false), Some(Failure::NeedsPassword));
        assert_eq!(classify(&ran(1, &f("other-account")), false), Some(Failure::OtherAccount));
        assert_eq!(classify(&ran(1, &f("not-signed-in")), false), Some(Failure::NotSignedIn));
        assert_eq!(classify(&ran(1, &f("sign-in-cancelled")), false), Some(Failure::NotSignedIn));
        assert_eq!(classify(&ran(1, &f("unknown-id")), false), Some(Failure::NotInStore));
        assert_eq!(classify(&ran(1, &f("commerce-500")), true), Some(Failure::NotBought));
        assert_eq!(classify(&ran(1, &f("needs-macos")), false), Some(Failure::NewerMacos("15.0".into())));
        assert_eq!(classify(&ran(1, &f("commerce-500")), false), Some(Failure::Other("Error Domain=com.apple.commerce.client Code=500 \"(null)\"".into())));
        // An exit code of 0 with an error said still failed (mas counts errors into its code, but
        // a sudo'd mas's may be lost).
        assert!(classify(&ran(0, "Error: Failed to download Xcode (16.2)\n"), false).is_some());

        let said = Failure::NotSignedIn.said("Xcode", "497799835", "");
        assert!(said.contains("Open the App Store and sign in") && said.contains("never asks for your Apple Account's password"), "{said}");
        let said = Failure::NotBought.said("Things 3", "904280696", "$49.99");
        assert!(said.contains("costs $49.99") && said.contains("macappstore://apps.apple.com/app/id904280696"), "{said}");
        assert!(Failure::NeedsPassword.said("Xcode", "497799835", "").contains("nami install appstore:497799835` in Terminal"));
        assert!(!Failure::OtherAccount.said("Xcode", "1", "").to_lowercase().contains("password"));
    }

    #[test]
    fn escapes_are_taken_out() {
        assert_eq!(strip_escapes("\u{1b}[4;31mError:\u{1b}[0m Not signed in"), "Error: Not signed in");
        assert_eq!(strip_escapes("#####----- 10% downloading\r==> Installed Xcode"), "==> Installed Xcode");
    }

    /// nami.lock keeps the id (its entry) and the version; the App Store's current version only.
    #[test]
    fn the_lock_keeps_the_version() {
        let w = Wanted { listed: "appstore:497799835".into(), id: "497799835".into() };
        let i = installed(&w, "16.2");
        assert_eq!(i.lock, crate::lock::Locked { name: "appstore:497799835-16.2".into(), paths: Vec::new(), rev: None, inputs: Vec::new() });
        assert_eq!(i.entry.attr, "appstore:497799835");
        assert!(current_only("Xcode", "16.2", "15.4").contains("only an app's current version: Xcode 16.2 (nami.lock has 15.4)"));
        let mut old = crate::lock::Lock::default();
        old.packages.insert(w.listed.clone(), i.lock.clone());
        assert_eq!(entries(&[w], &old)[0].name, "appstore:497799835-16.2");
    }

    #[test]
    fn records_round_trip() {
        let mut r = Records::default();
        r.installed.insert("497799835".into(), Record { name: "Xcode".into(), path: Some("/Applications/Xcode.app".into()) });
        let text = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Records>(&text).unwrap(), r);
        assert_eq!(serde_json::from_str::<Records>("{}").unwrap(), Records::default());
    }

    #[test]
    fn check_says_where_they_go() {
        use crate::config::Severity;
        let wrong = check_entry("appstore:Final Cut Pro", false).unwrap();
        assert_eq!((wrong.0, wrong.2.as_deref()), (Severity::Error, Some("write it as appstore:final-cut-pro")));
        assert_eq!(check_entry("appstore:0497", false).map(|c| c.0), Some(Severity::Error));
        assert!(check_entry("appstore:497799835", true).is_some_and(|c| c.0 == Severity::Error && c.1.contains("each person's")));
        assert!(check_entry("appstore:xcode", true).is_some_and(|c| c.0 == Severity::Error && c.1.contains("each person's")));
        if crate::index::MAC {
            assert_eq!(check_entry("appstore:xcode", false), None);
        } else {
            assert_eq!(check_entry("appstore:497799835", false).map(|c| c.0), Some(Severity::Note));
            assert!(check_entry("appstore:xcode", false).is_some_and(|c| c.0 == Severity::Note && c.1.contains("left out on Linux")));
        }
    }

    #[test]
    fn names_are_slugs() {
        assert_eq!(slugify("Final Cut Pro"), "final-cut-pro");
        assert_eq!(slugify("Things 3"), "things-3");
        assert_eq!(slugify("  Todoist: To-Do List & Calendar "), "todoist-to-do-list-calendar");
        assert_eq!(slugify("Sorted³ - Calendar"), "sorted³-calendar");
        assert_eq!(slugify("--"), "");
        assert!(valid_name("xcode") && valid_name("final-cut-pro") && valid_name("1password-7"));
        assert!(!valid_name("Xcode") && !valid_name("final--cut") && !valid_name("-x") && !valid_name("x-") && !valid_name("497799835") && !valid_name(""));
        assert_eq!(normal("appstore:Final Cut Pro"), "appstore:final-cut-pro");
        assert_eq!(normal("appstore:xcode"), "appstore:xcode");
        assert_eq!(normal("appstore:497799835"), "appstore:497799835");
        // `nami install appstore:"Final Cut Pro"` writes the name's slug into the file.
        let text = "packages:\n  - ripgrep\n";
        let mut after = text.to_string();
        for op in crate::config::add_package(text, &normal("appstore:Final Cut Pro")).unwrap() {
            after = crate::config_edit::apply(&after, &op).unwrap();
        }
        assert_eq!(after, "packages:\n  - ripgrep\n  - appstore:final-cut-pro\n");
    }

    /// A name answers to all of an App Store name, and to the part before its tagline.
    #[test]
    fn taglines_are_cut() {
        assert_eq!(slugs_of("Pages: Create Documents"), ["pages-create-documents", "pages"]);
        assert_eq!(slugs_of("CopyClip - Clipboard History"), ["copyclip-clipboard-history", "copyclip"]);
        assert_eq!(slugs_of("Paste – Limitless Clipboard"), ["paste-limitless-clipboard", "paste"]);
        assert_eq!(slugs_of("Xcode"), ["xcode"]);
        assert_eq!(slugs_of("To-Do: Lists"), ["to-do-lists", "to-do"], "a hyphen inside a word isn't a tagline");
    }

    fn found(fixture_name: &str) -> Vec<App> {
        parse_results(&fixture(fixture_name), true)
    }

    /// Apple's search for "pages" gives Pages, Numbers and Keynote: only Pages is `pages`.
    #[test]
    fn one_app_of_that_name_is_it() {
        let Resolved::One(a) = resolve_in("pages", &found("search-pages.json")) else { panic!() };
        assert_eq!((a.id, a.name.as_str()), (361309726, "Pages: Create Documents"));
        let Resolved::One(a) = resolve_in("pages-create-documents", &found("search-pages.json")) else { panic!() };
        assert_eq!(a.id, 361309726);
        // A Mac app's name comes before an iPad app's with the same start ("Final Cut Pro: Create Video").
        let Resolved::One(a) = resolve_in("final-cut-pro", &found("search-final-cut-pro.json")) else { panic!() };
        assert_eq!(a.id, 424389933);
        let Resolved::One(a) = resolve_in("things-3", &found("search-things.json")) else { panic!() };
        assert_eq!(a.id, 904280696);
        assert!(matches!(resolve_in("microsoft-word", &found("search-pages.json")), Resolved::One(ref a) if a.id == 462054704));
    }

    /// Two Mac apps named CopyClip: refused, each with its id and seller.
    #[test]
    fn two_apps_of_that_name_are_refused() {
        let r = resolve_in("copyclip", &found("search-copyclip.json"));
        let Resolved::Several(apps) = &r else { panic!("{r:?}") };
        assert_eq!(apps.iter().map(|a| a.id).collect::<Vec<_>>(), [595191960, 1443858830]);
        let said = unresolved("copyclip", &r);
        assert!(said.starts_with("2 App Store apps are named copyclip:\n"), "{said}");
        assert!(said.contains("  CopyClip - Clipboard History  appstore:595191960  (FIPLAB Ltd)\n"), "{said}");
        assert!(said.contains("appstore:1443858830"), "{said}");
        assert!(said.ends_with("List the one you want by its id, as `- appstore:595191960  # CopyClip - Clipboard History`"), "{said}");
        // Not fuzzy: "copyclip-2" is CopyClip 2 alone.
        assert!(matches!(resolve_in("copyclip-2", &found("search-copyclip.json")), Resolved::One(ref a) if a.id == 1020812363));
    }

    #[test]
    fn no_app_of_that_name_says_the_closest() {
        let r = resolve_in("microsoft", &found("search-pages.json"));
        assert_eq!(r, Resolved::None(vec!["Microsoft Word".into(), "Microsoft Excel".into(), "Microsoft PowerPoint".into(), "iMovie".into()]));
        let said = unresolved("microsoft", &r);
        assert!(said.contains("has no Mac app named microsoft. Closest: Microsoft Word, Microsoft Excel, Microsoft PowerPoint, iMovie"), "{said}");
        assert!(unresolved("zzz", &Resolved::None(Vec::new())).ends_with("has no Mac app named zzz"));
        assert!(matches!(resolve_in("pag", &found("search-pages.json")), Resolved::None(_)), "only whole names");
    }

    /// A name nami.lock has is its id there, with no search; one it hasn't is searched for, once.
    #[test]
    fn the_lock_keeps_a_names_id() {
        let mut old = crate::lock::Lock::default();
        old.packages.insert("appstore:xcode".into(), crate::lock::Locked { name: "appstore:497799835-16.2".into(), paths: Vec::new(), rev: None, inputs: Vec::new() });
        assert_eq!(locked_id(&old, "appstore:xcode").as_deref(), Some("497799835"));
        let listed: Vec<String> = ["appstore:xcode", "appstore:424389933", "ripgrep", "appstore:Bad Name"].map(String::from).to_vec();
        let (w, left) = want_with(&listed, &old, false, |s| panic!("searched for {s}"));
        assert_eq!(w, [Wanted { listed: "appstore:xcode".into(), id: "497799835".into() }, Wanted { listed: "appstore:424389933".into(), id: "424389933".into() }]);
        assert!(left.is_empty());

        let listed: Vec<String> = ["appstore:pages", "appstore:copyclip", "appstore:microsoft"].map(String::from).to_vec();
        let asked = std::cell::RefCell::new(Vec::new());
        let (w, left) = want_with(&listed, &old, false, |s| {
            asked.borrow_mut().push(s.to_string());
            Ok(resolve_in(s, &[found("search-pages.json"), found("search-copyclip.json")].concat()))
        });
        assert_eq!(asked.into_inner(), ["pages", "copyclip", "microsoft"]);
        assert_eq!(w, [Wanted { listed: "appstore:pages".into(), id: "361309726".into() }]);
        assert_eq!(left.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["appstore:copyclip", "appstore:microsoft"]);
        assert!(left[0].1.starts_with("2 App Store apps are named copyclip"));

        // --locked: a name nami.lock hasn't is left out, not searched for.
        let (w, left) = want_with(&["appstore:pages".to_string()], &old, true, |s| panic!("searched for {s}"));
        assert!(w.is_empty() && left[0].1.contains("isn't in nami.lock"));

        // What's installed for a name keeps its id, in the profile and in nami.lock.
        let i = installed(&Wanted { listed: "appstore:xcode".into(), id: "497799835".into() }, "16.2");
        assert_eq!((i.entry.attr.as_str(), i.lock.name.as_str()), ("appstore:xcode", "appstore:497799835-16.2"));
        assert_eq!(entry_id(&i.entry), Some("497799835"));
        assert_eq!(entry_version(&i.entry), "16.2");
        old.packages.insert("appstore:xcode".into(), i.lock.clone());
        assert_eq!(entries(&[Wanted { listed: "appstore:xcode".into(), id: "497799835".into() }], &old)[0].name, "appstore:497799835-16.2");
    }

    /// A search shows an app by its name when that name is it alone among those found.
    #[test]
    fn a_search_shows_names() {
        let hits = parse_results(&fixture("search-copyclip.json"), false);
        let shown: Vec<String> = hits.iter().map(|a| listed_as(a, &hits, &[])).collect();
        assert_eq!(shown[..3], ["appstore:copyclip-clipboard-history", "appstore:copyclip-2", "appstore:copyclip-clipboard-manager"]);
        let hits = parse_results(&fixture("lookup-xcode.json"), false);
        assert_eq!(listed_as(&hits[0], &hits, &[]), "appstore:xcode");
        // As the person's file lists it, when they have it.
        let have = Entry { attr: "appstore:497799835".into(), name: entry_name("497799835", "16.2"), paths: Vec::new() };
        assert_eq!(listed_as(&hits[0], &hits, &[have]), "appstore:497799835");
    }
}
