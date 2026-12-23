//! Homebrew's formulae: `- formula:blueutil` in a nami file's packages, for the command-line
//! tools nixpkgs doesn't have, on a Mac and on Linux. Homebrew itself isn't used: nami reads the
//! formula's JSON (formulae.brew.sh/api), pours its bottle for this Mac or for Linux (from
//! ghcr.io, checked by the formula's sha256) and every dependency's, each a formula too.
//!
//! Bottles are built for Homebrew's prefix, so that's where they go: /opt/homebrew (Apple
//! silicon), /usr/local (Intel) or /home/linuxbrew/.linuxbrew (Linux, linux.rs), each keg in `Cellar/<name>/<version>` with its
//! `opt/<name>` link, the placeholders in its files replaced (relocate.rs) and a changed
//! program signed again. A keg nami poured has a `.nami-bottle` file with its sha256; one
//! without is Homebrew's own, used as it's found and never removed. nami's records of what it
//! poured are in /nami/backends/homebrew/formulae.json (the computer's) or
//! ~/Library/Application Support/nami/formulae.json (a person's; Linux: ~/.local/share/nami). The listed formula's programs
//! are linked from a store path (`formula-<name>-<version>`, its plan in
//! `share/nami/formula.json`) into the profile's bin, so undo and rollback switch them as any
//! package; a keg no kept store path's plan has is taken away as the store is cleaned up.
//!
//! nami.lock keeps each keg's bottle by its URL and sha256 (`downloads`), and the plan itself
//! (`formula:<name>@<version>`), so `keep:` and `apply --locked` pour exactly those again.
//! `formula:owner/tap/name` is a formula from someone's tap (tap.rs), asked about before it's
//! first installed and pinned to the tap's commit; without a bottle, it's made from its
//! download when that's only putting files in place (made.rs).

pub mod bottle;
pub mod linux;
pub mod made;
pub mod relocate;
pub mod ruby;
pub mod tap;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::casks::Platform;
use crate::profile::Entry;
use bottle::{Formula, Keg, Plan};

pub const PREFIX: &str = "formula:";
pub const SOURCE: &str = "formula";
pub const FROM: &str = "from Homebrew's formulae";
const API: &str = "https://formulae.brew.sh/api";
const LIST_FOR: u64 = 24 * 3600;
const MAX_JSON: u64 = 256 << 20;
const MAX_BOTTLE: u64 = 8 << 30;
/// In a keg nami poured: the sha256 of the bottle it was poured from.
pub const MARKER: &str = ".nami-bottle";
/// In a formula's store path: the plan its kegs were poured from.
pub const PLAN_FILE: &str = "share/nami/formula.json";

pub fn is_formula(p: &str) -> bool {
    p.starts_with(PREFIX)
}

pub fn name(p: &str) -> Option<&str> {
    p.strip_prefix(PREFIX)
}

/// A formula's name as Homebrew has them: `jq`, `openssl@3`, `gtk+3`, `python-setuptools`.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 128 && n.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-+._@".contains(c))
}

/// `owner/tap/name`: a formula from someone's tap.
pub fn tap_address(t: &str) -> Option<crate::casks::tap::Tap> {
    crate::casks::tap::parse(t).filter(|t| valid_name(&t.token))
}

pub const NOT_A_FORMULA: &str = " isn't one of Homebrew's formulae";

/// What `nami check` says of a `formula:` entry.
pub fn check_entry(p: &str) -> Option<(crate::config::Severity, String, Option<String>)> {
    use crate::config::Severity;
    let n = split_approved(p).0.strip_prefix(PREFIX)?;
    if tap_address(n).is_some() {
        return None;
    }
    if n.contains('/') {
        return Some((Severity::Error, format!("{p}: a formula from a tap is written formula:owner/tap/name"), None));
    }
    if !valid_name(n) {
        return Some((Severity::Error, format!("{p}: a formula is named as Homebrew names it, as formula:blueutil"), Some("`nami search --source homebrew <word>` finds them".into())));
    }
    // `jq@1.7.1`, when Homebrew has jq but no formula of that name (openssl@3 is one of its own).
    if let Some((base, _)) = n.rsplit_once('@').filter(|_| find(n).is_none())
        && find(base).is_some()
    {
        return Some((Severity::Error, format!("{p}: Homebrew's formulae have only their newest version: write formula:{base}"), None));
    }
    match (known(n), find(n)) {
        (Some(false), _) => Some((Severity::Error, format!("{p}{NOT_A_FORMULA}"), Some(format!("`nami search {n}` looks for it")))),
        (_, Some(s)) => s.refusal.as_ref().map(|r| (Severity::Warning, format!("{p}: it'll be left out: {r}"), None)),
        _ => None,
    }
}

/// A profile entry's name: `formula:jq-1.8.2`.
pub fn entry_name(name: &str, version: &str) -> String {
    format!("{PREFIX}{name}-{version}")
}

pub fn is_entry(e: &Entry) -> bool {
    e.name.starts_with(PREFIX)
}

/// The formula an entry is: `jq`, or a tap's `owner/tap/name`.
pub fn entry_formula(e: &Entry) -> Option<&str> {
    is_entry(e).then(|| e.attr.strip_prefix(PREFIX).unwrap_or(&e.attr))
}

pub fn entry_version(e: &Entry) -> String {
    let n = entry_formula(e).map(|n| n.rsplit('/').next().unwrap_or(n)).unwrap_or_default();
    e.name.strip_prefix(&format!("{PREFIX}{n}-")).map(String::from).unwrap_or_else(|| crate::query::version_of(&e.name))
}

pub fn store_name(name: &str, version: &str) -> String {
    let s: String = format!("formula-{name}-{version}").chars().map(|c| if c.is_ascii_alphanumeric() || "+-._?=".contains(c) { c } else { '_' }).collect();
    s.chars().take(200).collect()
}

// ---------- Homebrew's prefix ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Prefix {
    pub root: PathBuf,
    /// Homebrew's own repository: the prefix on Apple silicon, its Homebrew folder elsewhere.
    pub repository: PathBuf,
}

impl Prefix {
    pub fn here() -> Prefix {
        if let Some(p) = std::env::var_os("NAMI_HOMEBREW_PREFIX").filter(|p| !p.is_empty()) {
            let root = PathBuf::from(p);
            return Prefix { repository: root.clone(), root };
        }
        let here = Platform::here();
        let root = PathBuf::from(bottle::default_prefix(&here));
        let repository = if here.arm && !here.linux { root.clone() } else { root.join("Homebrew") };
        Prefix { root, repository }
    }

    pub fn cellar(&self) -> PathBuf {
        self.root.join("Cellar")
    }

    pub fn opt(&self) -> PathBuf {
        self.root.join("opt")
    }

    pub fn keg(&self, k: &Keg) -> PathBuf {
        self.cellar().join(&k.name).join(&k.version)
    }

    fn map(&self) -> Vec<(&'static str, String)> {
        relocate::placeholders(&self.root.display().to_string(), &self.repository.display().to_string(), !crate::index::MAC)
    }

    /// The folders kegs go in, there and writable: made for root, or for a person after a question
    /// (sudo asks for their password), else what to do instead.
    pub fn ready(&self, system: bool, terminal: bool) -> Result<()> {
        let dirs = ["Cellar", "opt", "etc", "var"].map(|d| self.root.join(d));
        // Where they can be made without sudo (root, or the prefix is yours already), they are.
        // Root makes them the admin group's, writable by it, as Homebrew's installer leaves its
        // folders: an administrator's own formulae go there too.
        let root = crate::profile::is_root();
        for d in &dirs {
            if !d.is_dir() && std::fs::create_dir_all(d).is_ok() && root && crate::index::MAC {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::os::unix::fs::chown(d, Some(0), Some(80));
                let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o775));
            }
        }
        // What's installed for everyone on Linux is never where one person can change it.
        if system && !crate::index::MAC && let Some(d) = dirs.iter().find(|d| d.is_dir() && owned_by_another(d)) {
            bail!("{} is {}'s, so formulae for everyone can't go there. Install it without sudo, as {0}", d.display(), owner_of(d).unwrap_or_else(|| "another account".into()));
        }
        let missing: Vec<&PathBuf> = dirs.iter().filter(|d| !d.is_dir()).collect();
        let unwritable: Vec<&PathBuf> = dirs.iter().filter(|d| d.is_dir() && !writable(d)).collect();
        if missing.is_empty() && unwritable.is_empty() {
            return Ok(());
        }
        if root {
            bail!("{} can't be made", missing.first().or(unwritable.first()).map_or_else(|| self.root.display().to_string(), |d| d.display().to_string()));
        }
        if let Some(d) = unwritable.first() {
            let owner = owner_of(d).unwrap_or_else(|| "another account".into());
            bail!(
                "{} is {owner}'s (Homebrew's install makes it its installer's), so your formulae can't go there. {}",
                d.display(),
                if system { "Install it for everyone instead: sudo nami install --system".to_string() } else { format!("Ask {owner}, or install it for everyone: sudo nami install --system <formula>") }
            );
        }
        let me = std::env::var("USER").ok().filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))).context("no USER to make the folders for")?;
        let shown: Vec<String> = missing.iter().map(|d| d.display().to_string()).collect();
        if !crate::index::MAC {
            return self.make_on_linux(&me, terminal);
        }
        let cmd = format!("sudo /bin/mkdir -p {0} && sudo /usr/sbin/chown {me}:admin {0}", shown.join(" "));
        ensure!(terminal, "Homebrew's formulae go in {}, which this Mac hasn't got. Make it yours first: {cmd}", self.root.display());
        crate::say!("Homebrew's formulae go in {}, which this Mac hasn't got: nami makes {} yours (sudo asks for your password).", self.root.display(), shown.join(", "));
        let ok = Command::new("/usr/bin/sudo").arg("/bin/mkdir").arg("-p").args(&missing).status().is_ok_and(|s| s.success())
            && Command::new("/usr/bin/sudo").arg("/usr/sbin/chown").arg(format!("{me}:admin")).args(&missing).status().is_ok_and(|s| s.success());
        ensure!(ok, "{} weren't made; {cmd} makes them", shown.join(", "));
        Ok(())
    }
}

impl Prefix {
    /// /home/linuxbrew/.linuxbrew, made yours: Homebrew's Linux bottles are built for that folder.
    fn make_on_linux(&self, me: &str, terminal: bool) -> Result<()> {
        let root = self.root.display().to_string();
        let cmd = format!("sudo mkdir -p {root} && sudo chown {me}: {root}");
        ensure!(terminal, "Homebrew's formulae go in {root}, which isn't here yet. Make it yours first: {cmd}");
        crate::say!("Homebrew's formulae go in {root}: nami makes it yours (sudo asks for your password).");
        let ok = Command::new("sudo").args(["mkdir", "-p", &root]).status().is_ok_and(|s| s.success())
            && Command::new("sudo").args(["chown", &format!("{me}:"), &root]).status().is_ok_and(|s| s.success());
        ensure!(ok, "{root} wasn't made; {cmd} makes it");
        for d in ["Cellar", "opt", "etc", "var", "lib"] {
            let d = self.root.join(d);
            std::fs::create_dir_all(&d).with_context(|| format!("can't make {}", d.display()))?;
        }
        Ok(())
    }
}

fn owned_by_another(d: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    d.metadata().is_ok_and(|m| m.uid() != 0)
}

fn writable(d: &Path) -> bool {
    let probe = d.join(format!(".nami-probe-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn owner_of(p: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let uid = p.metadata().ok()?.uid();
    crate::sys::account_by_uid(uid).map(|a| a.name)
}

/// Apple's Command Line Tools, which a few bottles want there.
fn clt_installed() -> bool {
    Path::new("/Library/Developer/CommandLineTools/usr/bin/clang").exists()
}

// ---------- Homebrew's API ----------

fn api() -> String {
    std::env::var("NAMI_FORMULAE_API").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| API.into())
}

fn http() -> crate::net::Agent {
    crate::net::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).user_agent(concat!("nami/", env!("CARGO_PKG_VERSION"))).build()
}

fn fetch_json(url: &str) -> Result<Value> {
    let answer = http().get(url).set("Accept-Encoding", "gzip").call().map_err(|e| match e {
        crate::net::Error::Status(404, _) => anyhow::anyhow!("Homebrew has no such formula ({url})"),
        crate::net::Error::Status(code, _) => anyhow::anyhow!("Homebrew answered {code} for {url}"),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't reach Homebrew ({t})"),
    })?;
    let gzipped = answer.header("Content-Encoding").is_some_and(|e| e.eq_ignore_ascii_case("gzip"));
    let mut data = Vec::new();
    let reader = answer.into_reader().take(MAX_JSON);
    if gzipped {
        flate2::read::GzDecoder::new(reader).take(MAX_JSON).read_to_end(&mut data)?;
    } else {
        let mut r = reader;
        r.read_to_end(&mut data)?;
    }
    serde_json::from_slice(&data).with_context(|| format!("reading {url}"))
}

/// A core formula's JSON, from Homebrew now: always its newest.
pub fn page(name: &str) -> Result<Value> {
    ensure!(valid_name(name), "{name:?} isn't a formula's name");
    fetch_json(&format!("{}/formula/{name}.json", api())).with_context(|| format!("asking Homebrew for its formula {name}"))
}

/// In the JSON of a tap's formula: the commit it was read at.
const COMMIT: &str = "nami_commit";

/// A tap's formula as its file has it.
enum FromTap {
    /// Read as data: it's poured, or made from its download.
    Data(Value),
    /// Built by running its file (ruby.rs), and why: `it has no bottle for Linux`.
    Run(String),
}

struct TapFile {
    from: FromTap,
    text: String,
    commit: String,
}

/// A tap's formula at `commit` (its newest when none).
fn tap_file(t: &crate::casks::tap::Tap, commit: Option<&str>) -> Result<TapFile> {
    let commit = match commit {
        Some(c) => c.to_string(),
        None => crate::casks::tap::newest_commit(t)?,
    };
    let text = tap::fetch(t, &commit)?;
    let mut from = read_tap_file(&text, t, &Platform::here()).with_context(|| format!("reading {}'s formula {} (at {})", t.name(), t.token, &commit[..12]))?;
    if let FromTap::Data(v) = &mut from {
        v[COMMIT] = commit.as_str().into();
    }
    Ok(TapFile { from, text, commit })
}

fn read_tap_file(text: &str, t: &crate::casks::tap::Tap, here: &Platform) -> Result<FromTap> {
    let v = match tap::read(text, t, here) {
        Ok(v) => v,
        // (Only Linux builds them. What isn't a formula at all isn't one to run either.)
        Err(e) if here.linux && text.lines().any(|l| l.starts_with("class ") && l.contains("< Formula")) => return Ok(FromTap::Run(e.to_string().replace("nami reads only a formula's plain lines, and this one has", "it has"))),
        Err(e) => return Err(e),
    };
    let f = Formula::read(&v, here)?;
    let elsewhere = f.disabled.is_some() || f.requirements.iter().any(|r| r.name == "macos" && r.contexts.is_empty());
    if here.linux && !elsewhere && f.source.is_none() && bottle::pick(&f.bottles, here).is_none() {
        return Ok(FromTap::Run("it has no bottle for Linux".into()));
    }
    Ok(FromTap::Data(v))
}

/// Before a tap's formula that's built by running its file: what that does, and the file, whole.
fn build_preview(p: &str, t: &crate::casks::tap::Tap, f: &TapFile, why: &str) -> String {
    let mut out = format!("{p}: a formula from the tap {}\n", t.name());
    out += &format!("  from github.com/{}/{} at {}, not reviewed by nami or Homebrew\n", t.owner, t.repo, &f.commit[..f.commit.len().min(12)]);
    out += &format!("  nami builds it from source ({why}) by running this file: Ruby from the tap, with Homebrew's formula code.\n");
    out += "  It runs in a sandbox without network access, on the downloads it names. It can't read or change anything on this computer. What it builds runs as you, as any program does.\n";
    out += "  Its file:\n";
    for l in f.text.lines() {
        out += &format!("    │ {}\n", crate::casks::as_written(l));
    }
    out
}

/// A formula by its entry's name: core's from the API, a tap's from the tap at `commit` (its
/// newest when none). Returns its JSON, the tap's commit, and the sha256 of its file when it's
/// one that runs: said yes to in this run, or by nami.lock (`locked`), else asked about now.
fn definition(store: &crate::store::Store, listed: &str, name: &str, commit: Option<&str>, locked: Option<&str>) -> Result<(Value, Option<String>, Option<String>)> {
    let Some(t) = tap_address(name) else { return Ok((page(name)?, None, None)) };
    let f = tap_file(&t, commit)?;
    let why = match f.from {
        FromTap::Data(v) => return Ok((v, Some(f.commit), None)),
        FromTap::Run(ref why) => why.clone(),
    };
    let sha = crate::casks::ruby::digest(&f.text);
    let said = approved_said(name).is_some_and(|s| s.covers(&f.commit, &sha)) || locked.is_some_and(|l| l.eq_ignore_ascii_case(&sha));
    if !said {
        eprint!("{}", build_preview(listed, &t, &f, &why));
        ask_build(listed, &crate::casks::approved_file(listed, &f.commit, &sha))?;
    }
    let mut v = ruby::evaluate(store, &t, &f.text)?;
    v[COMMIT] = f.commit.as_str().into();
    if v.get(ruby::KEY).is_some() {
        v[ruby::KEY]["commit"] = f.commit.as_str().into();
    }
    Ok((v, Some(f.commit), Some(sha)))
}

/// The yes to a formula's file shown just now: No by default, and without a terminal the
/// command that says yes to exactly this file.
fn ask_build(p: &str, approved: &str) -> Result<()> {
    use std::io::{IsTerminal, Write};
    if crate::errors::json() || !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err(crate::errors::coded(crate::errors::Code::NeedsInput, format!("{p} is built by running its file, and nobody said yes to this one; nothing was changed. Read it above, then: nami install --yes {approved}")));
    }
    eprint!("Run its file and install it? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"), "{p} not installed; nothing was changed");
    Ok(())
}

/// A formula another one needs, by the name it's given: Homebrew's own, else one of the tap the
/// other is from (`own`), at the same commit.
fn needed(n: &str, own: Option<&crate::casks::tap::Tap>, commit: Option<&str>) -> Result<Value> {
    let from_own = |t: &crate::casks::tap::Tap| -> Result<Value> {
        match tap_file(t, commit)?.from {
            FromTap::Data(d) => Ok(d),
            FromTap::Run(_) => anyhow::bail!("{n} is from the same tap and has to be built from source itself, and nami doesn't build one formula for another yet"),
        }
    };
    if let Some(t) = tap_address(n) {
        ensure!(own.is_some_and(|o| o.name().eq_ignore_ascii_case(&t.name())), "it depends on {n}, a formula from another tap, which nami doesn't follow");
        return from_own(&t);
    }
    // The API has a formula by its own name alone; the list knows its others.
    let name = if Platform::here().linux { real_name(n) } else { n };
    match (page(name), own) {
        (Err(e), Some(o)) if e.to_string().contains("asking Homebrew") && format!("{e:#}").contains("no such formula") => match from_own(&crate::casks::tap::Tap { token: n.to_string(), ..o.clone() }) {
            Err(why) if !why.to_string().contains("from the same tap") => Err(e),
            got => got,
        },
        (got, _) => got,
    }
}

/// The plan of what to pour for a formula's JSON: its dependencies from Homebrew's API.
pub fn plan_of(v: &Value, here: &Platform, px: &Prefix) -> Result<Plan> {
    let top = Formula::read(v, here)?;
    let prefix = px.root.display().to_string();
    bottle::plan(&top, here, &prefix, clt_installed(), |n| {
        Formula::read(&needed(n, tap_address(&top.full_name).as_ref(), v.get(COMMIT).and_then(Value::as_str))?, here)
    })
}

// ---------- Downloading, by sha256 ----------

/// A token for pulling a public package from ghcr.io: Homebrew's own take any.
fn ghcr_token(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://ghcr.io/v2/")?;
    if rest.starts_with("homebrew/") {
        return Some("QQ==".into());
    }
    let repo = rest.split("/blobs/").next()?;
    let v = fetch_json(&format!("https://ghcr.io/token?scope=repository:{repo}:pull")).ok()?;
    v.get("token").and_then(Value::as_str).map(String::from)
}

/// Whether a bottle's address answers (`nami apply --locked` asks before it changes anything).
pub fn answers(url: &str) -> bool {
    let mut req = http().head(url).timeout(Duration::from_secs(20));
    if let Some(t) = ghcr_token(url) {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    req.call().is_ok_and(|r| (200..300).contains(&r.status()))
}

/// `url` into `dest`, its sha256 checked as it comes (and the keep's copy taken first when there
/// is one); kept by the keep after. Returns the sha256.
pub fn download(url: &str, headers: &[(&str, &str)], dest: &Path, sha256: Option<&str>, what: &str) -> Result<String> {
    if let Some(sha) = sha256
        && crate::keep::take_kept(sha, dest).is_some()
    {
        crate::say!("{what}, from your keep");
        return Ok(sha.to_string());
    }
    let mut req = http().get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let token = ghcr_token(url);
    if let Some(t) = &token {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    let answer = req.call().map_err(|e| match e {
        crate::net::Error::Status(code, _) => anyhow::anyhow!("{what}'s download answered {code} ({url})"),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't download {what} ({t})"),
    })?;
    let size = answer.header("Content-Length").and_then(|l| l.parse::<u64>().ok());
    let host = url.split('/').nth(2).unwrap_or_default();
    crate::say!("Downloading {what} from {host}{}", size.map(|s| format!(", {}", crate::tell::size(s))).unwrap_or_default());
    let mut file = std::io::BufWriter::new(std::fs::File::create(dest).with_context(|| format!("can't write {}", dest.display()))?);
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    let mut reader = answer.into_reader().take(MAX_BOTTLE);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf).with_context(|| format!("downloading {what}"))?;
        if n == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &buf[..n]);
        file.write_all(&buf[..n])?;
    }
    file.flush()?;
    let got: String = sha2::Digest::finalize(hasher).iter().map(|b| format!("{b:02x}")).collect();
    if let Some(want) = sha256 {
        ensure!(got == want, "{what}'s download isn't what it should be (its sha256 is {got}, not {want}), so nami didn't use it");
    }
    crate::keep::keep_file(dest, &got, url, "bottle", what);
    Ok(got)
}

// ---------- Pouring a keg ----------

/// Pours one keg into the Cellar (or finds it there) and links `opt/<name>` to it. Returns
/// whether it was poured now, so its post-install steps run.
/// `before`: the kegs of its plan poured before it.
fn pour(k: &Keg, before: &[Keg], px: &Prefix, system: bool, linux: Option<&linux::Linux>) -> Result<bool> {
    let dir = px.keg(k);
    if dir.symlink_metadata().is_ok() {
        match std::fs::read_to_string(dir.join(MARKER)) {
            Ok(s) if s.trim() == k.mark() => {
                link_opt(k, px)?;
                if linux.is_some() {
                    linux::link_libraries(k, px)?;
                }
                return Ok(false);
            }
            Ok(_) => {}
            Err(_) => {
                crate::say!("{} {} in {} is Homebrew's own: nami uses it and never removes it", k.name, k.version, px.cellar().display());
                if px.opt().join(&k.name).symlink_metadata().is_err() {
                    link_opt(k, px)?;
                }
                return Ok(false);
            }
        }
    }
    if let Some(l) = linux {
        l.link_runtime(px)?;
    }
    let built = match &k.build {
        Some(b) => Some(build_keg(k, b, before, px, system, linux.context("nami builds formulae from source only on Linux")?)?),
        None => None,
    };
    let work = px.cellar().join(format!(".nami-{}-{}-{}", k.name, k.version, std::process::id()));
    let _ = crate::store::remove_tree(&work);
    std::fs::create_dir_all(work.join("x")).with_context(|| format!("can't make {}", work.display()))?;
    let poured = (|| -> Result<()> {
        let file = work.join("bottle.tar.gz");
        let inner = work.join("x").join(&k.name).join(&k.version);
        if built.is_none() {
            download(&k.url, &[], &file, Some(&k.sha256), &format!("{} {}", k.name, k.version))?;
        }
        if let (Some(from), Some(l)) = (&built, linux) {
            ruby::copy(from, &inner)?;
            l.settle(&k.name, &inner, &k.deps, px)?;
        } else if k.made.is_empty() {
            let ok = untar(&file, &work.join("x"))?;
            ensure!(ok, "{} {}'s bottle couldn't be unpacked", k.name, k.version);
            let _ = std::fs::remove_file(&file);
            let top: Vec<String> = std::fs::read_dir(work.join("x"))?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            ensure!(top == [k.name.clone()], "{} {}'s bottle has {} at its top, not its keg alone", k.name, k.version, top.join(", "));
            ensure!(inner.is_dir(), "{}'s bottle isn't of version {}", k.name, k.version);
            let changed = relocate_tree(&inner, &px.map())?;
            for f in &changed {
                sign_again(f)?;
            }
            if let Some(l) = linux {
                l.relocate(&inner, &px.map())?;
            }
        } else {
            std::fs::create_dir_all(&inner)?;
            made::make(&k.name, &k.url, &k.made, &file, &work, &inner)?;
            if let Some(l) = linux {
                l.settle(&k.name, &inner, &k.deps, px)?;
            }
        }
        // What the bottle has for the prefix's etc and var: copied there when it isn't yet, so
        // what's been changed there stays.
        for (part, to) in [("etc", px.root.join("etc")), ("var", px.root.join("var"))] {
            let from = inner.join(".bottle").join(part);
            if from.is_dir() {
                copy_missing(&from, &to)?;
            }
        }
        let _ = crate::store::remove_tree(&inner.join(".bottle"));
        std::fs::write(inner.join(MARKER), format!("{}\n", k.mark()))?;
        std::fs::create_dir_all(dir.parent().unwrap_or(&px.cellar()))?;
        if dir.symlink_metadata().is_ok() {
            std::fs::rename(&dir, work.join("old"))?;
        }
        std::fs::rename(&inner, &dir).with_context(|| format!("can't put {} in place", dir.display()))?;
        Ok(())
    })();
    let _ = crate::store::remove_tree(&work);
    poured?;
    link_opt(k, px)?;
    if linux.is_some() {
        linux::link_libraries(k, px)?;
    }
    record(system, k);
    Ok(true)
}

/// A bottle unpacked by tar; gunzipped here, as a small Linux system may have no gzip for it.
fn untar(file: &Path, to: &Path) -> Result<bool> {
    let mut tar = Command::new(if crate::index::MAC { "/usr/bin/tar" } else { "tar" }).arg("-xf").arg("-").arg("-C").arg(to).stdin(Stdio::piped()).spawn().context("running tar")?;
    let mut gz = flate2::read::MultiGzDecoder::new(std::io::BufReader::new(std::fs::File::open(file)?));
    let fed = std::io::copy(&mut gz, &mut tar.stdin.take().context("tar's input")?);
    let ok = tar.wait()?.success();
    // (tar may stop reading at the archive's end, before the padding after it.)
    Ok(ok && fed.map_or_else(|e| e.kind() == std::io::ErrorKind::BrokenPipe, |_| true))
}

/// `opt/<name>`: a link to the keg, which other kegs' programs load its libraries through.
fn link_opt(k: &Keg, px: &Prefix) -> Result<()> {
    let link = px.opt().join(&k.name);
    let to = PathBuf::from("../Cellar").join(&k.name).join(&k.version);
    if std::fs::read_link(&link).is_ok_and(|t| t == to) {
        return Ok(());
    }
    if link.symlink_metadata().is_ok_and(|m| !m.file_type().is_symlink()) {
        crate::say!("warning: {} isn't a link, so nami leaves it: {} {} is in {}", link.display(), k.name, k.version, px.cellar().display());
        return Ok(());
    }
    std::fs::create_dir_all(px.opt())?;
    let tmp = px.opt().join(format!(".{}.nami-link", k.name));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(&to, &tmp)?;
    std::fs::rename(&tmp, &link).with_context(|| format!("can't link {}", link.display()))
}

/// Every file's placeholders replaced (relocate.rs); the Mach-O files changed, to sign again.
pub fn relocate_tree(dir: &Path, map: &[(&str, String)]) -> Result<Vec<PathBuf>> {
    use std::os::unix::fs::PermissionsExt;
    let mut changed = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d)?.flatten() {
            let p = e.path();
            let t = e.file_type()?;
            if t.is_dir() {
                stack.push(p);
                continue;
            }
            if !t.is_file() {
                continue;
            }
            let mut data = std::fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
            let new = if relocate::is_macho(&data) {
                let changed = relocate::macho(&mut data, map).with_context(|| format!("relocating {}", p.display()))?;
                // A placeholder left in a library's path would make it fail to load later: an error now.
                if let Some(left) = relocate::paths(&data).into_iter().find(|l| l.contains(relocate::PLACEHOLDER)) {
                    bail!("{} still names {left} after relocating", p.display());
                }
                changed.then_some(data)
            } else {
                relocate::text(&data, map)
            };
            let Some(new) = new else { continue };
            let mode = e.metadata()?.permissions().mode();
            if mode & 0o200 == 0 {
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode | 0o200))?;
            }
            std::fs::write(&p, &new)?;
            if mode & 0o200 == 0 {
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode))?;
            }
            if relocate::is_macho(&new) {
                changed.push(p);
            }
        }
    }
    changed.sort();
    Ok(changed)
}

/// A Mach-O file whose load commands changed is signed again, ad hoc, as Homebrew does: its
/// old signature no longer holds, and Apple silicon runs nothing unsigned.
fn sign_again(f: &Path) -> Result<()> {
    if !crate::index::MAC {
        return Ok(());
    }
    let out = Command::new("/usr/bin/codesign").args(["--force", "--sign", "-", "--preserve-metadata=entitlements,requirements,flags,runtime"]).arg(f).stdin(Stdio::null()).output().context("running codesign")?;
    ensure!(out.status.success(), "codesign couldn't sign {} again: {}", f.display(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

fn copy_missing(from: &Path, to: &Path) -> Result<()> {
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let t = e.file_type()?;
        if t.is_dir() {
            std::fs::create_dir_all(&dst)?;
            copy_missing(&src, &dst)?;
        } else if dst.symlink_metadata().is_err() {
            if let Some(p) = dst.parent() {
                std::fs::create_dir_all(p)?;
            }
            if t.is_symlink() {
                std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
            } else {
                std::fs::copy(&src, &dst)?;
            }
        }
    }
    Ok(())
}

/// A keg's post-install steps, after it's poured: said as they're done; one that fails is said.
fn post_install(k: &Keg, px: &Prefix) {
    use bottle::Action;
    let keg = px.keg(k);
    let at = bottle::Places { prefix: &px.root, keg: &keg, name: &k.name, linux: !crate::index::MAC };
    let steps = match bottle::steps(&k.steps, &at) {
        Ok(s) => s,
        Err(e) => return crate::say!("warning: {}'s post-install steps: {e:#}", k.name),
    };
    for s in steps {
        if !s.guards.iter().all(|(p, there)| p.symlink_metadata().is_ok() == *there) {
            continue;
        }
        let done: Result<()> = (|| {
            match &s.action {
                Action::LinkEach { sources, target } => {
                    for from in bottle::matching(sources) {
                        let to = target.join(from.file_name().context("a link to nothing")?);
                        if to.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                            std::fs::remove_file(&to)?;
                        }
                        std::os::unix::fs::symlink(&from, &to)?;
                    }
                }
                Action::Symlink { source, target, force } => {
                    if target.symlink_metadata().is_ok() {
                        if !force || target.symlink_metadata()?.is_dir() {
                            return Ok(());
                        }
                        std::fs::remove_file(target)?;
                    }
                    std::fs::create_dir_all(target.parent().context("a link at the top")?)?;
                    std::os::unix::fs::symlink(source, target)?;
                }
                Action::Mkdir(p) => std::fs::create_dir_all(p)?,
                Action::Touch(p) => {
                    std::fs::create_dir_all(p.parent().context("a file at the top")?)?;
                    std::fs::OpenOptions::new().create(true).append(true).open(p)?;
                }
                Action::Copy { source, target, recursive } => {
                    let to = if target.is_dir() { target.join(source.file_name().context("a copy of nothing")?) } else { target.clone() };
                    std::fs::create_dir_all(to.parent().context("a copy at the top")?)?;
                    if source.is_dir() {
                        ensure!(*recursive, "{} is a folder", source.display());
                        std::fs::create_dir_all(&to)?;
                        copy_missing(source, &to)?;
                    } else {
                        std::fs::copy(source, &to)?;
                    }
                }
                Action::Remove { paths, recursive, link_to } => {
                    for p in paths.iter().flat_map(|p| bottle::matching(p)) {
                        let m = p.symlink_metadata()?;
                        if let Some(part) = link_to {
                            if m.is_symlink() && std::fs::read_link(&p)?.to_string_lossy().contains(part.as_str()) {
                                std::fs::remove_file(&p)?;
                            }
                        } else if !m.is_dir() {
                            std::fs::remove_file(&p)?;
                        } else if *recursive {
                            crate::store::remove_tree(&p)?;
                        }
                    }
                }
                Action::Permissions { paths, mode } => {
                    use std::os::unix::fs::PermissionsExt;
                    for p in paths.iter().flat_map(|p| bottle::matching(p)) {
                        let m = p.symlink_metadata()?;
                        if !m.is_symlink() {
                            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode.of(m.permissions().mode())))?;
                        }
                    }
                }
                Action::Nothing => {}
                Action::Run { program, args } => {
                    crate::say!("{}'s post-install step: {} {}", k.name, program.display(), args.join(" "));
                    let ok = Command::new(program).args(args).stdin(Stdio::null()).status()?.success();
                    ensure!(ok, "{} failed", program.display());
                }
            }
            Ok(())
        })();
        if let Err(e) = done {
            crate::say!("warning: {}'s post-install step: {e:#}", k.name);
        }
    }
}

// ---------- Records ----------

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Records {
    /// `name/version` → the bottle poured.
    #[serde(default)]
    pub kegs: BTreeMap<String, Poured>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Poured {
    pub sha256: String,
    pub url: String,
}

/// The computer's in /nami/backends/homebrew (layout.rs), a person's in their own folder.
fn records_file(system: bool) -> Option<PathBuf> {
    if system || crate::profile::is_root() {
        let var = crate::migrate::var_dir(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())));
        return Some(crate::layout::backend(&var, "homebrew").join("formulae.json"));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(Path::new(&home).join(if crate::index::MAC { "Library/Application Support/nami/formulae.json" } else { ".local/share/nami/formulae.json" }))
}

fn read_records(file: &Path) -> Records {
    serde_json::from_slice(&std::fs::read(file).unwrap_or_default()).unwrap_or_default()
}

fn record(system: bool, k: &Keg) {
    let Some(f) = records_file(system) else { return };
    let mut r = read_records(&f);
    r.kegs.insert(format!("{}/{}", k.name, k.version), Poured { sha256: k.sha256.clone(), url: k.url.clone() });
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new("/")));
    if let Ok(data) = serde_json::to_vec_pretty(&r) {
        let _ = crate::store::write_atomic(&f, &data);
    }
}

// ---------- Which of a file's packages are formulae, and installing them ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub listed: String,
    /// `jq`, or a tap's `owner/tap/name`.
    pub name: String,
}

pub fn want(packages: &[String]) -> Vec<Wanted> {
    packages.iter().filter_map(|p| Some(Wanted { listed: p.clone(), name: name(p)?.to_string() })).collect()
}

impl Wanted {
    /// Its keg's name: a tap's formula's last part.
    pub fn short(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}

pub struct Installed {
    pub entry: Entry,
    pub lock: crate::lock::Locked,
    pub downloads: Vec<crate::lock::Download>,
}

/// How nami.lock names a formula's plan, kept beside its bottles: `formula:<name>@<version>`.
pub fn plan_name(name: &str, version: &str) -> String {
    format!("{PREFIX}{name}@{version}")
}

/// What nami.lock pins of a plan: each keg's bottle by its URL and sha256, and the plan itself.
pub fn downloads_of(plan: &Plan, plan_sha: Option<&str>, name: &str) -> Vec<crate::lock::Download> {
    let mut out: Vec<crate::lock::Download> = plan.kegs.iter().map(|k| crate::lock::Download { url: k.url.clone(), sha256: k.sha256.clone() }).collect();
    for d in plan.kegs.iter().filter_map(|k| k.build.as_ref()).flat_map(|b| b.downloads.iter().skip(1)) {
        out.push(crate::lock::Download { url: d.url.clone(), sha256: d.sha256.clone() });
    }
    if let Some(s) = plan_sha {
        out.push(crate::lock::Download { url: plan_name(name, &plan.version), sha256: s.to_string() });
    }
    out
}

/// The plan nami.lock has, from the store path it names or from the keep.
fn kept_plan(store: &crate::store::Store, old: &crate::lock::Lock, w: &Wanted) -> Option<Plan> {
    let l = old.packages.get(&w.listed)?;
    for p in &l.paths {
        if let Ok(data) = std::fs::read(store.phys(p).join(PLAN_FILE))
            && let Ok(plan) = serde_json::from_slice(&data)
        {
            return Some(plan);
        }
    }
    let version = l.name.strip_prefix(&format!("{PREFIX}{}-", w.short()))?;
    let d = old.downloads.get(&w.listed)?.iter().find(|d| d.url == plan_name(&w.name, version))?;
    let dir = std::env::temp_dir().join(format!("nami-formula-plan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join("plan.json");
    let got = crate::keep::take_kept(&d.sha256, &file).and_then(|_| serde_json::from_slice(&std::fs::read(&file).ok()?).ok());
    let _ = std::fs::remove_dir_all(&dir);
    got
}

/// Whether a plan pours exactly the bottles nami.lock pins.
pub fn same_bottles(plan: &Plan, pinned: &[crate::lock::Download]) -> bool {
    !pinned.is_empty() && plan.kegs.iter().all(|k| pinned.iter().any(|d| d.sha256 == k.sha256))
}

pub fn entries(wanted: &[Wanted], old: &crate::lock::Lock) -> Vec<Entry> {
    wanted
        .iter()
        .map(|w| match old.packages.get(&w.listed).filter(|l| l.name.starts_with(PREFIX)) {
            Some(l) => Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() },
            None => Entry { attr: w.listed.clone(), name: entry_name(w.short(), find(w.short()).map(|s| s.version.as_str()).unwrap_or("newest")), paths: Vec::new() },
        })
        .collect()
}

// ---------- Taps said yes to ----------

const APPROVED: &str = "#approved=";
static APPROVALS: std::sync::Mutex<BTreeMap<String, crate::casks::Said>> = std::sync::Mutex::new(BTreeMap::new());

pub fn approved(p: &str, commit: &str) -> String {
    format!("{p}{APPROVED}{commit}")
}

pub fn split_approved(p: &str) -> (&str, Option<&str>) {
    match p.rsplit_once(APPROVED) {
        Some((a, c)) if crate::casks::Said::parse(c).is_some() && name(a).is_some_and(|n| tap_address(n).is_some()) => (a, Some(c)),
        _ => (p, None),
    }
}

/// The install that follows takes the tap's formula at this commit (and runs this file).
pub fn approve(p: &str, said: &str) {
    if let (Some(n), Some(s)) = (name(p), crate::casks::Said::parse(said)) {
        APPROVALS.lock().unwrap().insert(n.to_string(), s);
    }
}

fn approved_said(n: &str) -> Option<crate::casks::Said> {
    APPROVALS.lock().unwrap().get(n).cloned()
}

fn approved_commit(n: &str) -> Option<String> {
    approved_said(n).map(|s| s.commit)
}

/// The sha256 of the formula's file nami.lock says yes to, for one that's built by running it.
fn locked_file(l: &crate::lock::Locked) -> Option<&str> {
    l.inputs.iter().find_map(|i| i.strip_prefix(ruby::FILE))
}

pub fn is_tap_entry(p: &str) -> bool {
    name(split_approved(p).0).is_some_and(|n| tap_address(n).is_some())
}

pub fn tap_of(p: &str) -> Option<String> {
    name(split_approved(p).0).and_then(tap_address).map(|t| t.name())
}

/// A tap's formula, as shown before it's installed.
pub struct TapShown {
    pub text: String,
    /// What a yes carries.
    pub approved: String,
    /// It's built by running its file: a yes is to that file, even from a tap trusted already.
    pub runs: bool,
}

/// Before a tap's formula is first installed: what it is and pours, read at `commit` (else the
/// tap's newest). Nobody reviewed it: its tap's owner is trusted from here, for formulae nami
/// reads as data. One that's built is shown whole, and a yes is to that file.
pub fn show_tap(p: &str, commit: Option<&str>) -> Result<TapShown> {
    let n = name(p).context("not a formula")?;
    let t = tap_address(n).with_context(|| format!("{p} isn't a formula from a tap (formula:owner/tap/name)"))?;
    let file = tap_file(&t, commit)?;
    let commit = file.commit.clone();
    let v = match &file.from {
        FromTap::Data(v) => v.clone(),
        FromTap::Run(why) => return Ok(TapShown { text: build_preview(p, &t, &file, why), approved: crate::casks::approved_file(p, &commit, &crate::casks::ruby::digest(&file.text)), runs: true }),
    };
    let here = Platform::here();
    let px = Prefix::here();
    let plan = plan_of(&v, &here, &px)?;
    let f = Formula::read(&v, &here)?;
    let mut out = format!("{p}: {} {}, from the tap {}\n", f.name, f.pkg_version(), t.name());
    if let Some(d) = &f.desc {
        out += &format!("  {d}\n");
    }
    out += &format!("  from github.com/{}/{} at {}, not reviewed by nami or Homebrew\n", t.owner, t.repo, &commit[..commit.len().min(12)]);
    if let Some(k) = plan.top() {
        let cellar = px.cellar();
        let (host, into) = (k.url.split('/').nth(2).unwrap_or_default(), cellar.display());
        out += &if k.made.is_empty() { format!("  pours its bottle from {host} into {into}\n") } else { format!("  puts its download from {host} in {into}\n") };
    }
    let deps: Vec<&str> = plan.kegs.iter().filter(|k| k.name != f.name).map(|k| k.name.as_str()).collect();
    if !deps.is_empty() {
        out += &format!("  and its dependencies from Homebrew's formulae: {}\n", deps.join(", "));
    }
    Ok(TapShown { text: out, approved: approved(p, &commit), runs: false })
}

/// Installs the formulae a file lists: from the store path nami.lock names when it's there,
/// else the kegs nami.lock pins (from the keep or their addresses), else Homebrew's newest. Those
/// that can't be had come back with why, so the rest of a setup still comes up.
pub fn install(store: &crate::store::Store, wanted: &[Wanted], old: &crate::lock::Lock, upgrade: bool, locked: bool, system: bool) -> (Vec<Installed>, Vec<(String, String)>) {
    use std::io::IsTerminal;
    let (mut done, mut left) = (Vec::new(), Vec::new());
    if wanted.is_empty() {
        return (done, left);
    }
    let px = Prefix::here();
    if let Err(e) = px.ready(system, std::io::stdin().is_terminal()) {
        return (done, wanted.iter().map(|w| (w.listed.clone(), format!("{e:#}"))).collect());
    }
    let here = Platform::here();
    let linux = here.linux.then(|| linux::Linux::new(store));
    let linux = linux.as_ref();
    if here.linux {
        linux::mend(store, &px);
    }
    for w in wanted {
        let had = old.packages.get(&w.listed).filter(|l| l.name.starts_with(&format!("{PREFIX}{}-", w.short())) && !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(crate::store::base_name(p))));
        let pinned = approved_commit(&w.name).or_else(|| old.packages.get(&w.listed).and_then(|l| l.rev.clone()));
        let pins = old.downloads.get(&w.listed).cloned().unwrap_or_default();
        let keep_had = |l: &crate::lock::Locked| Installed { entry: Entry { attr: w.listed.clone(), name: l.name.clone(), paths: l.paths.clone() }, lock: l.clone(), downloads: Vec::new() };
        if locked && !old.packages.contains_key(&w.listed) {
            left.push((w.listed.clone(), "it isn't in nami.lock (apply without --locked to add it)".into()));
            continue;
        }
        // What's there stays, its kegs poured again if they went.
        if let (Some(l), false) = (had, upgrade) {
            if let Some(plan) = kept_plan(store, old, w) {
                if let Err(e) = pour_all(&plan, &px, system, linux) {
                    left.push((w.listed.clone(), format!("{e:#}")));
                    continue;
                }
            }
            done.push(keep_had(l));
            continue;
        }
        let made = (|| -> Result<Installed> {
            if !upgrade
                && let Some(plan) = kept_plan(store, old, w)
            {
                return install_plan(store, w, &plan, &px, system, pinned.clone(), None, linux);
            }
            let commit = if upgrade && tap_address(&w.name).is_some() { None } else { pinned.as_deref() };
            let yes = old.packages.get(&w.listed).and_then(locked_file);
            let (v, rev, file) = definition(store, &w.listed, &w.name, commit, yes)?;
            let plan = plan_of(&v, &here, &px)?;
            if locked && !same_bottles(&plan, &pins) {
                bail!("nami.lock's {} isn't here, and Homebrew's formulae have only their newest ({} now): a keep: has the one pinned", w.name, plan.version);
            }
            if let Some(l) = had
                && same_bottles(&plan, &pins)
            {
                return Ok(keep_had(l));
            }
            install_plan(store, w, &plan, &px, system, rev, file, linux)
        })();
        match (made, had) {
            (Ok(i), _) => done.push(i),
            // The newer one can't be had: the one there stays.
            (Err(e), Some(l)) => {
                crate::say!("warning: {} stays at the version installed: {e:#}", w.listed);
                done.push(keep_had(l));
            }
            (Err(e), None) => left.push((w.listed.clone(), format!("{e:#}"))),
        }
    }
    (done, left)
}

/// A keg built from source: what it's built with is poured first (and cleaned up later, as
/// nothing keeps it). The folder with the keg, in the store.
fn build_keg(k: &Keg, b: &ruby::Build, before: &[Keg], px: &Prefix, system: bool, linux: &linux::Linux) -> Result<PathBuf> {
    let here = Platform::here();
    let mut needs: Vec<Keg> = before.to_vec();
    for d in &b.with {
        let own = tap_address(&b.of);
        let plan = plan_of(&needed(d, own.as_ref(), Some(b.commit.as_str()).filter(|c| !c.is_empty()))?, &here, px).with_context(|| format!("{} is built with {d}", k.name))?;
        for w in plan.kegs {
            if !needs.iter().any(|n| n.name == w.name) {
                if pour(&w, &needs, px, system, Some(linux)).with_context(|| format!("pouring {} {}, to build {}", w.name, w.version, k.name))? {
                    post_install(&w, px);
                }
                needs.push(w);
            }
        }
    }
    ruby::build(linux.store(), k, b, &needs, px, &linux.runtime()?)
}

fn pour_all(plan: &Plan, px: &Prefix, system: bool, linux: Option<&linux::Linux>) -> Result<()> {
    for (n, k) in plan.kegs.iter().enumerate() {
        if pour(k, &plan.kegs[..n], px, system, linux).with_context(|| format!("pouring {} {}", k.name, k.version))? {
            post_install(k, px);
        }
    }
    Ok(())
}

fn install_plan(store: &crate::store::Store, w: &Wanted, plan: &Plan, px: &Prefix, system: bool, rev: Option<String>, file: Option<String>, linux: Option<&linux::Linux>) -> Result<Installed> {
    // (The file said yes to: a plan kept from before has it too.)
    let file = file.or_else(|| plan.top().and_then(|k| k.build.as_ref()).map(ruby::Build::digest));
    pour_all(plan, px, system, linux)?;
    let top = plan.top().context("a plan without its formula")?;
    let keg = px.keg(top);
    let work = std::env::temp_dir().join(format!("nami-{}-{}", store_name(&top.name, "stage"), std::process::id()));
    let _ = crate::store::remove_tree(&work);
    let stage = work.join("stage");
    std::fs::create_dir_all(stage.join("bin"))?;
    let made = (|| -> Result<String> {
        let mut programs = 0;
        for part in ["bin", "sbin"] {
            for e in std::fs::read_dir(keg.join(part)).into_iter().flatten().flatten() {
                let n = e.file_name();
                if stage.join("bin").join(&n).symlink_metadata().is_ok() {
                    continue;
                }
                std::os::unix::fs::symlink(keg.join(part).join(&n), stage.join("bin").join(&n))?;
                programs += 1;
            }
        }
        if programs == 0 {
            crate::say!("{} {} has no programs of its own to put in PATH (its keg is {})", top.name, top.version, keg.display());
        }
        let dir = stage.join(PLAN_FILE);
        std::fs::create_dir_all(dir.parent().context("plan file")?)?;
        std::fs::write(&dir, serde_json::to_vec_pretty(plan)?)?;
        // What its bottles run with on Linux, kept while this is.
        let runtime = linux.map(|l| l.runtime()).transpose()?;
        if let Some(r) = &runtime {
            std::fs::write(stage.join(linux::RUNTIME_FILE), format!("{}\n{}\n", r[0], r[1]))?;
        }
        let refs: Vec<String> = runtime.iter().flatten().map(|p| crate::store::base_name(p).to_string()).collect();
        store.add_path_referring(&stage, &store_name(&top.name, &top.version), &refs)
    })();
    // The plan, kept by the keep beside the bottles: nami.lock names it.
    let plan_sha = serde_json::to_vec(plan).ok().and_then(|text| {
        let f = work.join("plan.json");
        std::fs::write(&f, &text).ok()?;
        let sha = crate::catalog::sha256_hex(&text);
        crate::keep::keep_file(&f, &sha, &plan_name(&w.name, &plan.version), "formula-plan", &format!("{}.json", top.name));
        Some(sha)
    });
    let _ = crate::store::remove_tree(&work);
    let path = made?;
    let name = entry_name(&top.name, &top.version);
    Ok(Installed {
        entry: Entry { attr: w.listed.clone(), name: name.clone(), paths: vec![path.clone()] },
        lock: crate::lock::Locked { name, paths: vec![path], rev, inputs: file.map(|f| format!("{}{f}", ruby::FILE)).into_iter().collect() },
        downloads: downloads_of(plan, plan_sha.as_deref(), &w.name),
    })
}

// ---------- Cleaning up: kegs no kept store path needs ----------

const SPARE_FOR: u64 = 3600;

/// The store's formula paths.
fn store_paths(store: &crate::store::Store) -> Vec<PathBuf> {
    std::fs::read_dir(store.db_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(store.phys(&format!("{}/{}", crate::store::STORE_DIR, e.file_name().to_string_lossy().strip_suffix(".json").filter(|b| b.contains("-formula-"))?))))
        .collect()
}

/// The kegs the store's formula paths need, by `name/version`.
fn live_kegs(store: &crate::store::Store) -> BTreeSet<String> {
    let mut live = BTreeSet::new();
    for p in store_paths(store) {
        if let Ok(plan) = serde_json::from_slice::<Plan>(&std::fs::read(p.join(PLAN_FILE)).unwrap_or_default()) {
            live.extend(plan.kegs.iter().map(|k| format!("{}/{}", k.name, k.version)));
        }
    }
    live
}

/// Takes away the kegs nami poured that no kept store path needs, and their `opt` links. How
/// many went, and their size.
pub fn sweep(store: &crate::store::Store) -> (usize, u64) {
    // (A scratch store's formulae say nothing of the kegs this computer needs.)
    if !crate::index::MAC && store.root() != Path::new("/") && std::env::var_os("NAMI_HOMEBREW_PREFIX").is_none() {
        return (0, 0);
    }
    let px = Prefix::here();
    let gone = sweep_in(&px, &live_kegs(store), records_file(true).as_deref());
    if !crate::index::MAC && px.cellar().is_dir() {
        linux::mend(store, &px);
    }
    gone
}

fn sweep_in(px: &Prefix, live: &BTreeSet<String>, records: Option<&Path>) -> (usize, u64) {
    let (mut n, mut size) = (0, 0);
    let mut gone = Vec::new();
    for f in std::fs::read_dir(px.cellar()).into_iter().flatten().flatten() {
        let fname = f.file_name().to_string_lossy().into_owned();
        if fname.starts_with('.') || !f.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for v in std::fs::read_dir(f.path()).into_iter().flatten().flatten() {
            let keg = v.path();
            if !v.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let key = format!("{fname}/{}", v.file_name().to_string_lossy());
            if live.contains(&key) || !keg.join(MARKER).is_file() {
                continue;
            }
            let young = keg.join(MARKER).metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() < SPARE_FOR);
            if young {
                continue;
            }
            let bytes = size_of(&keg);
            if crate::store::remove_tree(&keg).is_ok() {
                n += 1;
                size += bytes;
                gone.push(key);
            }
        }
        // The opt link to a keg that went: to another of nami's there, else away.
        let link = px.opt().join(&fname);
        if std::fs::read_link(&link).is_ok() && !link.exists() {
            let other = std::fs::read_dir(f.path()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).max_by(|a, b| version_order(a, b));
            let _ = std::fs::remove_file(&link);
            if let Some(v) = other {
                let _ = std::os::unix::fs::symlink(PathBuf::from("../Cellar").join(&fname).join(v), &link);
            }
        }
        let _ = std::fs::remove_dir(f.path());
    }
    if let Some(file) = records.filter(|_| !gone.is_empty()) {
        let mut r = read_records(file);
        for g in &gone {
            r.kegs.remove(g);
        }
        if let Ok(data) = serde_json::to_vec_pretty(&r) {
            let _ = crate::store::write_atomic(file, &data);
        }
    }
    (n, size)
}

fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| -> Vec<u64> { v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a).cmp(&parts(b))
}

fn size_of(p: &Path) -> u64 {
    match p.symlink_metadata() {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| size_of(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

// ---------- The list of formulae, kept: search and info ----------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub installs: u64,
    #[serde(default)]
    pub mac_only: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub executables: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
    /// Its other names: `python` for python@3.15.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Why nami can't pour it here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
}

pub fn summarize(v: &Value, here: &Platform, prefix: &str, installs: &BTreeMap<String, u64>) -> Option<Summary> {
    let f = Formula::read(v, here).ok()?;
    Some(Summary {
        refusal: bottle::bottle_for(&f, here, prefix, true).err().or_else(|| bottle::only_as_dependency(&f, here)),
        desc: f.desc.clone(),
        homepage: f.homepage.clone(),
        version: f.pkg_version(),
        installs: installs.get(&f.name).copied().unwrap_or(0),
        mac_only: f.mac_only(),
        executables: f.executables.clone(),
        dependencies: f.dependencies.clone(),
        aliases: v.get("aliases").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
        name: f.name,
    })
}

pub fn read_installs(v: &Value) -> BTreeMap<String, u64> {
    v.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(|i| {
        let name = i.get("formula")?.as_str()?.to_string();
        let count = match i.get("count")? {
            Value::String(s) => s.replace(',', "").parse().ok()?,
            Value::Number(n) => n.as_u64()?,
            _ => return None,
        };
        Some((name, count))
    }).collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    platform: String,
    fetched: u64,
    formulae: Vec<Summary>,
}

fn list_file() -> Option<PathBuf> {
    if crate::profile::is_root() {
        let var = crate::migrate::var_dir(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())));
        return Some(crate::layout::cache(&var).join("homebrew/formulae.json"));
    }
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("nami/formulae/list.json"))
}

fn fetch_list(here: &Platform) -> Result<Vec<Summary>> {
    let all = fetch_json(&format!("{}/formula.json", api()))?;
    let installs = fetch_json(&format!("{}/analytics/install/30d.json", api())).map(|v| read_installs(&v)).unwrap_or_default();
    let prefix = Prefix::here().root.display().to_string();
    Ok(all.as_array().context("Homebrew's list of formulae isn't a list")?.iter().filter_map(|v| summarize(v, here, &prefix, &installs)).collect())
}

fn keep_list(list: &[Summary], here: &Platform) {
    let Some(file) = list_file() else { return };
    let kept = Kept { platform: here.tag().unwrap_or_default(), fetched: crate::casks::now(), formulae: list.to_vec() };
    if let (Some(dir), Ok(data)) = (file.parent(), serde_json::to_vec(&kept)) {
        let _ = std::fs::create_dir_all(dir);
        let _ = crate::store::write_atomic(&file, &data);
    }
}

/// Whether the list is one to keep fresh: always on a Mac; on Linux, once it was asked for.
pub fn list_kept() -> bool {
    crate::index::MAC || list_file().is_some_and(|f| f.exists())
}

pub fn refresh() -> Result<usize> {
    let here = Platform::here();
    let list = fetch_list(&here)?;
    keep_list(&list, &here);
    Ok(list.len())
}

/// The list of formulae, fetched again when a day old; without the network, the kept one.
pub fn list() -> Option<&'static [Summary]> {
    static LIST: OnceLock<Option<Vec<Summary>>> = OnceLock::new();
    LIST.get_or_init(|| {
        if cfg!(test) {
            return None;
        }
        let here = Platform::here();
        let kept: Option<Kept> = list_file().and_then(|f| serde_json::from_slice(&std::fs::read(f).ok()?).ok());
        if kept.as_ref().is_some_and(|k| k.platform == here.tag().unwrap_or_default() && crate::casks::now().saturating_sub(k.fetched) < LIST_FOR) {
            return kept.map(|k| k.formulae);
        }
        match fetch_list(&here) {
            Ok(list) => {
                keep_list(&list, &here);
                Some(list)
            }
            Err(e) => {
                if kept.is_none() {
                    eprintln!("Homebrew's formulae: {e:#}");
                }
                kept.map(|k| k.formulae)
            }
        }
    })
    .as_deref()
}

pub fn find(name: &str) -> Option<&'static Summary> {
    static BY: OnceLock<BTreeMap<String, usize>> = OnceLock::new();
    let list = list()?;
    let by = BY.get_or_init(|| list.iter().enumerate().map(|(i, s)| (s.name.clone(), i)).collect());
    by.get(name).map(|&i| &list[i])
}

/// A formula's own name, for one of its others.
fn real_name(name: &str) -> &str {
    if find(name).is_some() {
        return name;
    }
    list().into_iter().flatten().find(|s| s.aliases.iter().any(|a| a == name)).map_or(name, |s| s.name.as_str())
}

pub fn known(name: &str) -> Option<bool> {
    list().map(|_| find(name).is_some())
}

pub fn item(s: &Summary, installed: Option<&str>) -> crate::query::Item {
    let version = installed.unwrap_or(&s.version).to_string();
    let mut about = Vec::new();
    if s.mac_only {
        about.push("For Macs only.".to_string());
    }
    if !s.dependencies.is_empty() {
        about.push(format!("Needs {} (formulae too).", s.dependencies.join(", ")));
    }
    crate::query::Item {
        attr: format!("{PREFIX}{}", s.name),
        name: entry_name(&s.name, &version),
        version,
        description: s.desc.clone(),
        homepage: s.homepage.clone(),
        license: None,
        app: false,
        installed: installed.is_some(),
        program: s.executables.first().cloned(),
        icon: None,
        unfree: false,
        builds_here: false,
        publisher: None,
        title: None,
        summary: s.desc.clone(),
        about: (!about.is_empty()).then(|| about.join(" ")),
        categories: Vec::new(),
        screenshots: Vec::new(),
        popularity: None,
        desktop: Vec::new(),
        source: Some(SOURCE.to_string()),
        unavailable: s.refusal.clone(),
        community: None,
        effects: Vec::new(),
        effect_tags: Vec::new(),
        also: Vec::new(),
        same: Vec::new(),
    }
}

fn score(s: &Summary, q: &str) -> i32 {
    let n = s.name.as_str();
    let base = if n == q || s.executables.iter().any(|e| e == q) {
        100
    } else if n.starts_with(q) {
        70
    } else if q.len() >= 4 && n.contains(q) {
        60
    } else if q.len() >= 3 && s.desc.as_deref().is_some_and(|d| d.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q))) {
        40
    } else {
        return 0;
    };
    base + ((s.installs.max(1) as f64).log10() * 4.0) as i32
}

/// The formulae a search shows: nixpkgs first, so a formula only where nixpkgs has no
/// ready-built Mac package of that name or program, or it's a Mac-only tool.
pub fn search_list<'a>(list: &'a [Summary], q: &str, limit: usize, nixpkgs_has: impl Fn(&Summary) -> bool) -> Vec<&'a Summary> {
    let q = q.trim().to_lowercase();
    if q.chars().count() < 2 {
        return Vec::new();
    }
    let mut hits: Vec<(i32, &Summary)> = list.iter().filter(|s| s.refusal.is_none() && (s.mac_only || !nixpkgs_has(s))).map(|s| (score(s, &q), s)).filter(|(n, _)| *n > 0).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.installs.cmp(&a.1.installs)).then(a.1.name.cmp(&b.1.name)));
    hits.into_iter().take(limit).map(|(_, s)| s).collect()
}

fn installed_versions(installed: &[Entry]) -> BTreeMap<String, String> {
    installed.iter().filter_map(|e| Some((entry_formula(e)?.to_string(), entry_version(e)))).collect()
}

/// `asked`: for Homebrew's alone (`--source homebrew`), so those nixpkgs has too. On Linux the
/// list, 5 MB a day, is fetched only then, or for someone who has a formula.
pub fn add_to_search(items: &mut Vec<crate::query::Item>, q: &str, limit: usize, index: &crate::index::Index, installed: &[Entry], asked: bool) {
    if !crate::index::MAC && !asked && !installed.iter().any(is_entry) {
        return;
    }
    let Some(list) = list() else { return };
    // nixpkgs' program of the same name stands in for the formula only when this search shows it.
    let shown = |n: &str| items.iter().any(|i| i.source.is_none() && (i.name == n || i.attr == n || i.program.as_deref() == Some(n)));
    let ready = |n: &str| !asked && shown(n) && index.get(n).is_ok_and(crate::casks::ready_built);
    let hits = search_list(list, q, limit, |s| ready(&s.name) || s.executables.iter().any(|e| ready(e)));
    let have = installed_versions(installed);
    items.extend(hits.into_iter().map(|s| item(s, have.get(&s.name).map(String::as_str))));
}

pub fn info(name: &str, installed: &[Entry]) -> Option<crate::query::Item> {
    let s = find(name)?;
    Some(item(s, installed_versions(installed).get(name).map(String::as_str)))
}

pub fn list_item(e: &Entry) -> Option<crate::query::Item> {
    let n = entry_formula(e)?;
    let version = entry_version(e);
    let short = n.rsplit('/').next().unwrap_or(n);
    let s = find(short).filter(|_| !n.contains('/')).cloned().unwrap_or_else(|| Summary { name: short.to_string(), ..Default::default() });
    let mut it = item(&s, Some(&version));
    it.attr = e.attr.clone();
    Some(it)
}

/// The listed core formulae whose newest version isn't the one installed.
pub fn updates(installed: &[Entry]) -> Vec<(String, String, String)> {
    installed
        .iter()
        .filter_map(|e| {
            let n = entry_formula(e).filter(|n| !n.contains('/'))?;
            let s = find(n)?;
            let now = entry_version(e);
            (s.version != now && s.refusal.is_none()).then(|| (e.attr.clone(), now, s.version.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {

    use super::*;

    fn fixture(name: &str) -> Value {
        bottle::tests::fixture(name)
    }

    const SEQUOIA: Platform = Platform { arm: true, macos: (15, 0), linux: false };

    #[test]
    fn names_and_entries() {
        assert!(valid_name("jq") && valid_name("openssl@3") && valid_name("gtk+3") && valid_name("python-setuptools"));
        assert!(!valid_name("") && !valid_name("JQ") && !valid_name("-x") && !valid_name("a/b"));
        assert_eq!(want(&["ripgrep".into(), "formula:blueutil".into()]), [Wanted { listed: "formula:blueutil".into(), name: "blueutil".into() }]);
        let w = Wanted { listed: "formula:ada/tools/hello-cli".into(), name: "ada/tools/hello-cli".into() };
        assert_eq!(w.short(), "hello-cli");
        assert!(tap_address(&w.name).is_some());
        let e = Entry { attr: "formula:jq".into(), name: entry_name("jq", "1.8.2"), paths: Vec::new() };
        assert!(is_entry(&e));
        assert_eq!((entry_formula(&e), entry_version(&e).as_str()), (Some("jq"), "1.8.2"));
        let t = Entry { attr: w.listed.clone(), name: entry_name("hello-cli", "2.4.1_1"), paths: Vec::new() };
        assert_eq!(entry_version(&t), "2.4.1_1");
        assert_eq!(store_name("openssl@3", "3.5.10"), "formula-openssl_3-3.5.10");
        assert_eq!(split_approved("formula:ada/tools/hello-cli#approved=0123456789abcdef0123456789abcdef01234567"), ("formula:ada/tools/hello-cli", Some("0123456789abcdef0123456789abcdef01234567")));
        assert_eq!(split_approved("formula:jq#approved=0123456789abcdef0123456789abcdef01234567").1, None);
        assert!(is_tap_entry("formula:ada/tools/hello-cli") && !is_tap_entry("formula:jq"));
    }

    #[test]
    fn check_says_what_it_does() {
        use crate::config::Severity;
        assert_eq!(check_entry("formula:JQ").map(|c| c.0), Some(Severity::Error));
        assert!(check_entry("formula:a/b").is_some_and(|c| c.1.contains("formula:owner/tap/name")));

        // (No list in tests: a formula by a good name says nothing.)
        assert_eq!(check_entry("formula:openssl@3"), None);
        assert_eq!(check_entry("formula:ada/tools/hello-cli"), None);
    }

    /// Which of a tap's formulae run their file: on Linux, one without a bottle that compiles,
    /// or that nami can't read; never a Mac's own, nor what isn't a formula.
    #[test]
    fn which_formulae_run_their_file() {
        let t = tap_address("ada/tools/tool").unwrap();
        let linux = Platform { arm: false, macos: (0, 0), linux: true };
        let text = format!("class Tool < Formula\n  url \"https://e.org/tool-1.0.tar.gz\"\n  sha256 \"{}\"\n  def install\n    system \"make\"\n  end\nend\n", "b".repeat(64));
        let runs = |t2: &str, here: &Platform| read_tap_file(t2, &t, here).map(|f| matches!(f, FromTap::Run(_)));
        assert!(runs(&text, &linux).unwrap());
        assert!(!runs(&text, &SEQUOIA).unwrap());
        assert!(!runs(&text.replace("system \"make\"", "bin.install \"tool\""), &linux).unwrap());
        assert!(!runs(&text.replace("  def install", "  depends_on :macos\n  def install"), &linux).unwrap());
        assert!(runs(&text.replace("  def install", "  if ENV[\"X\"]\n    y\n  end\n  def install"), &linux).unwrap());
        assert!(runs("puts 1\n", &linux).is_err());
        let TapFile { commit, .. } = TapFile { from: FromTap::Run("it has no bottle for Linux".into()), text: String::new(), commit: "c".repeat(40) };
        let shown = build_preview("formula:ada/tools/tool", &t, &TapFile { from: FromTap::Run(String::new()), text: "a\u{1b}[2J\n".into(), commit }, "why");
        assert!(shown.contains("not reviewed by nami or Homebrew") && !shown.contains('\u{1b}'));
    }

    /// nami.lock pins each keg's bottle by its sha256, and the plan by its own.
    #[test]
    fn the_lock_pins_every_bottle() {
        let px = Prefix { root: "/opt/homebrew".into(), repository: "/opt/homebrew".into() };
        let jq = Formula::read(&fixture("jq"), &SEQUOIA).unwrap();
        let plan = bottle::plan(&jq, &SEQUOIA, &px.root.display().to_string(), false, |n| Formula::read(&fixture(n), &SEQUOIA)).unwrap();
        let d = downloads_of(&plan, Some("ab"), "jq");
        assert_eq!(d.len(), 3);
        assert_eq!(d[1], crate::lock::Download { url: jq.bottles["arm64_sequoia"].url.clone(), sha256: jq.bottles["arm64_sequoia"].sha256.clone() });
        assert_eq!(d[2].url, "formula:jq@1.8.2");
        assert!(same_bottles(&plan, &d));
        let mut other = plan.clone();
        other.kegs[1].sha256 = "0".repeat(64);
        assert!(!same_bottles(&other, &d));
        assert!(!same_bottles(&plan, &[]));
        assert_eq!(px.keg(&plan.kegs[0]), Path::new("/opt/homebrew/Cellar/oniguruma/6.9.10"));
        // A plan read back is the same plan.
        let text = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<Plan>(&text).unwrap(), plan);
    }

    /// Search shows a formula only where nixpkgs lacks it, or for a Mac-only tool; never one
    /// nami can't pour here.
    #[test]
    fn search_puts_nixpkgs_first() {
        let installs = BTreeMap::from([("jq".to_string(), 500_000u64), ("blueutil".to_string(), 4000)]);
        let list: Vec<Summary> = ["jq", "blueutil", "openssl@3"].iter().filter_map(|n| summarize(&fixture(n), &Platform { arm: true, macos: (14, 0), linux: false }, "/opt/homebrew", &installs)).collect();
        assert!(list.iter().find(|s| s.name == "openssl@3").unwrap().refusal.is_some());
        let nixpkgs = |s: &Summary| s.name == "jq";
        assert!(search_list(&list, "jq", 10, nixpkgs).is_empty());
        assert_eq!(search_list(&list, "jq", 10, |_| false).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["jq"]);
        // blueutil is for Macs alone: shown even if nixpkgs had one of that name.
        assert_eq!(search_list(&list, "blue", 10, |_| true).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["blueutil"]);
        assert!(search_list(&list, "openssl", 10, |_| false).is_empty());
        let it = item(&list[1], None);
        assert_eq!((it.attr.as_str(), it.source.as_deref(), it.app), ("formula:blueutil", Some(SOURCE), false));
        assert_eq!(it.about.as_deref(), Some("For Macs only."));
        assert_eq!(read_installs(&serde_json::json!({"items": [{"formula": "jq", "count": "12,345"}]}))["jq"], 12345);
    }

    /// A bottle's tree relocated: text and Mach-O files, read-only ones too.
    #[test]
    fn a_kegs_files_are_relocated() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("nami-relocate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::create_dir_all(d.join("lib/pkgconfig")).unwrap();
        std::fs::write(d.join("bin/jq"), include_bytes!("../../tests/fixtures/formulae/jq-bin-head.macho")).unwrap();
        std::fs::set_permissions(d.join("bin/jq"), std::fs::Permissions::from_mode(0o555)).unwrap();
        std::fs::write(d.join("lib/pkgconfig/libjq.pc"), "prefix=@@HOMEBREW_CELLAR@@/jq/1.8.2\n").unwrap();
        std::fs::write(d.join("README"), "nothing here\n").unwrap();
        std::os::unix::fs::symlink("jq", d.join("bin/jq-link")).unwrap();
        let px = Prefix { root: "/opt/homebrew".into(), repository: "/opt/homebrew".into() };
        let changed = relocate_tree(&d, &px.map()).unwrap();
        assert_eq!(changed, [d.join("bin/jq")]);
        assert_eq!(std::fs::read_to_string(d.join("lib/pkgconfig/libjq.pc")).unwrap(), "prefix=/opt/homebrew/Cellar/jq/1.8.2\n");
        assert_eq!(relocate::paths(&std::fs::read(d.join("bin/jq")).unwrap())[2], "/opt/homebrew/opt/oniguruma/lib/libonig.5.dylib");
        assert_eq!(std::fs::metadata(d.join("bin/jq")).unwrap().permissions().mode() & 0o777, 0o555);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Cleaning up takes the kegs nami poured that nothing needs, and their opt links; never
    /// Homebrew's own, nor one just poured.
    #[test]
    fn sweeping_takes_only_namis_unneeded_kegs() {
        let root = std::env::temp_dir().join(format!("nami-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let px = Prefix { root: root.clone(), repository: root.clone() };
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * SPARE_FOR);
        for (name, v, ours) in [("jq", "1.8.1", true), ("jq", "1.8.2", true), ("oniguruma", "6.9.10", true), ("wget", "1.25.0", false)] {
            let k = px.cellar().join(name).join(v);
            std::fs::create_dir_all(k.join("bin")).unwrap();
            std::fs::write(k.join("bin/x"), vec![0u8; 1000]).unwrap();
            if ours {
                std::fs::write(k.join(MARKER), "sha\n").unwrap();
                std::fs::File::options().write(true).open(k.join(MARKER)).unwrap().set_modified(old).unwrap();
            }
        }
        std::fs::create_dir_all(px.opt()).unwrap();
        std::os::unix::fs::symlink("../Cellar/jq/1.8.1", px.opt().join("jq")).unwrap();
        std::os::unix::fs::symlink("../Cellar/oniguruma/6.9.10", px.opt().join("oniguruma")).unwrap();
        let records = root.join("formulae.json");
        std::fs::write(&records, r#"{"kegs":{"jq/1.8.1":{"sha256":"a","url":"u"},"oniguruma/6.9.10":{"sha256":"b","url":"u"}}}"#).unwrap();
        let live = BTreeSet::from(["jq/1.8.2".to_string()]);
        let (n, size) = sweep_in(&px, &live, Some(&records));
        assert_eq!(n, 2);
        assert!(size >= 2000);
        assert!(!px.cellar().join("jq/1.8.1").exists() && px.cellar().join("jq/1.8.2").exists());
        assert!(!px.cellar().join("oniguruma").exists() && px.opt().join("oniguruma").symlink_metadata().is_err());
        assert_eq!(std::fs::read_link(px.opt().join("jq")).unwrap(), Path::new("../Cellar/jq/1.8.2"));
        assert!(px.cellar().join("wget/1.25.0").exists());
        assert!(read_records(&records).kegs.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A keg's post-install steps, done in a prefix of its own: ca-certificates' and openssl@3's.
    #[test]
    fn post_install_steps_are_done() {
        let root = std::env::temp_dir().join(format!("nami-postinstall-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let px = Prefix { root: root.clone(), repository: root.clone() };
        let o = Formula::read(&fixture("openssl@3"), &SEQUOIA).unwrap();
        let k = Keg { name: o.name.clone(), version: o.pkg_version(), url: String::new(), sha256: String::new(), cellar: String::new(), deps: Vec::new(), steps: o.post_install_steps.clone(), keg_only: true, made: Vec::new(), build: None };
        std::fs::create_dir_all(px.keg(&k)).unwrap();
        std::fs::create_dir_all(root.join("etc/openssl@3")).unwrap();
        std::fs::write(root.join("etc/openssl@3/cert.pem"), "old").unwrap();
        post_install(&k, &px);
        assert_eq!(std::fs::read_link(root.join("etc/openssl@3/cert.pem")).unwrap(), root.join("etc/ca-certificates/cert.pem"));
        let touch = Keg { steps: vec![serde_json::json!({"type": "touch", "path": {"path": "{{var}}/log/x/access.log"}}), serde_json::json!({"type": "mkdir_p", "path": {"base": "var", "path": "db"}, "guards": [{"base": "var", "path": "db", "condition": "unless_exists", "id": "1"}]})], ..k.clone() };
        post_install(&touch, &px);
        assert!(root.join("var/log/x/access.log").is_file() && root.join("var/db").is_dir());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// node's steps, as Homebrew has them: npm copied into the prefix in place of an older one,
    /// its manual pages linked; and python's, which makes its venv scripts writable.
    #[test]
    fn nodes_and_pythons_steps_are_done() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("nami-nodesteps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let px = Prefix { root: root.clone(), repository: root.clone() };
        let keg = |name: &str, version: &str, steps: Value| Keg { name: name.into(), version: version.into(), url: String::new(), sha256: String::new(), cellar: String::new(), deps: Vec::new(), steps: steps.as_array().unwrap().clone(), keg_only: false, made: Vec::new(), build: None };
        let npm = "{{HOMEBREW_PREFIX}}/lib/node_modules/npm";
        let node = keg("node", "26.1.0", serde_json::json!([
            {"type": "mkdir_p", "path": {"path": "{{HOMEBREW_PREFIX}}/lib/node_modules"}},
            {"type": "mkdir_p", "path": {"path": "{{HOMEBREW_PREFIX}}/share/man/man1"}},
            {"type": "remove", "recursive": true, "paths": [{"path": npm}], "guards": [{"path": npm, "condition": "if_exists", "id": "1"}]},
            {"type": "copy", "recursive": true, "source": {"path": "{{libexec}}/lib/node_modules/npm"}, "target": {"path": "{{HOMEBREW_PREFIX}}/lib/node_modules"}},
            {"type": "symlink", "force": true, "source_glob": true, "source": {"path": format!("{npm}/man/man1/{{npm,npx,package-}}*")}, "target": {"path": "{{HOMEBREW_PREFIX}}/share/man/man1"}},
        ]));
        let from = px.keg(&node).join("libexec/lib/node_modules/npm");
        std::fs::create_dir_all(from.join("man/man1")).unwrap();
        for f in ["cli.js", "man/man1/npm-ls.1", "man/man1/npx.1", "man/man1/other.1"] {
            std::fs::write(from.join(f), "new").unwrap();
        }
        std::fs::create_dir_all(root.join("lib/node_modules/npm")).unwrap();
        std::fs::write(root.join("lib/node_modules/npm/gone.js"), "old").unwrap();
        post_install(&node, &px);
        assert!(root.join("lib/node_modules/npm/cli.js").is_file() && !root.join("lib/node_modules/npm/gone.js").exists());
        assert!(root.join("share/man/man1/npm-ls.1").is_file() && root.join("share/man/man1/npx.1").is_file());
        assert!(!root.join("share/man/man1/other.1").exists());

        let (here, there) = if crate::index::MAC { ("macos", "linux") } else { ("linux", "macos") };
        let venv = "python{{version.major_minor}}/venv/scripts/**/*";
        let python = keg("python@3.13", "3.13.11_1", serde_json::json!([
            {"type": "set_permissions", "permissions": "u+w", "non_recursive": true, "paths": [{"base": "lib", "path": venv}], "guards": [{"condition": "on", "value": here, "id": "1"}]},
            {"type": "set_permissions", "permissions": "0777", "non_recursive": true, "paths": [{"base": "lib", "path": venv}], "guards": [{"condition": "on", "value": there, "id": "2"}]},
        ]));
        let scripts = px.keg(&python).join("lib/python3.13/venv/scripts/common");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(scripts.join("activate"), "x").unwrap();
        std::fs::set_permissions(scripts.join("activate"), std::fs::Permissions::from_mode(0o444)).unwrap();
        post_install(&python, &px);
        assert_eq!(std::fs::metadata(scripts.join("activate")).unwrap().permissions().mode() & 0o777, 0o644);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_bottles_etc_is_copied_where_missing() {
        let root = std::env::temp_dir().join(format!("nami-etc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("from/openssl@3")).unwrap();
        std::fs::write(root.join("from/openssl@3/openssl.cnf"), "new").unwrap();
        std::fs::write(root.join("from/openssl@3/ct_log_list.cnf"), "new").unwrap();
        std::fs::create_dir_all(root.join("to/openssl@3")).unwrap();
        std::fs::write(root.join("to/openssl@3/openssl.cnf"), "changed by Ada").unwrap();
        copy_missing(&root.join("from"), &root.join("to")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("to/openssl@3/openssl.cnf")).unwrap(), "changed by Ada");
        assert_eq!(std::fs::read_to_string(root.join("to/openssl@3/ct_log_list.cnf")).unwrap(), "new");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
