//! Reads a repository's flake with jdix's evaluator (MIT, a library): which derivations make a
//! package, and the sources they take. It runs in a process of its own (`nami __read-flake`),
//! which root starts as an account without files, with limits on memory and time: a flake is
//! someone else's program. The evaluator opens no file and no connection. This process downloads
//! what flake.lock pins, over HTTPS, and hands it over checked against its hash.
//!
//! It says what it needs on stdout, a line of JSON each (`Said`), and nami answers on its stdin:
//! Git, for a repository that no archive has whole, and a package the flake builds to read a file
//! of (import from derivation). nami builds that one as any other, in its sandbox, and the
//! evaluator reads it from the store. Sources are sent as NARs, those nami asks for. What the
//! evaluator doesn't support is said as such. Nix is never used.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use jdix_nix_eval::locked_inputs::{self, Forge, Location};
use jdix_nix_eval::verified::{requests_submodules, resolve_installable_with_available, AvailableInputs, ClosureProfile, FetchedArchive, FlakeClosure, ImportRequest, ImportedOutput, Installable, LocalGitRevision, LockedFetch, LockedFetcher, OutputRealizer, SourceOptions};
use jdix_store::source::{ClosureFiles, ClosureObject, nar_from_tarball, nar_from_unpinned_tarball, nar_hash, LargeSource, TarballLimits};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::{base_name, STORE_DIR};

pub const COMMAND: &str = "__read-flake";

/// Bytes of a download, before it's unpacked.
const DOWNLOAD: u64 = 1 << 30;
const MEMORY: u64 = 6 << 30;
const CPU_SECONDS: u64 = 600;

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub owner: String,
    pub repo: String,
    pub rev: String,
    /// The flake's folder in the repository, or "".
    pub dir: String,
    pub name: String,
    pub system: String,
    /// Where downloads are kept.
    pub cache: PathBuf,
    /// The repository's archive, from a mirror.
    pub archive: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
enum Said {
    Read(Made),
    /// Answered with an `Output`.
    Build(Made),
    /// Answered with Git's program.
    Git,
    Refused(String),
}

/// What a package is made with: its derivations, and its own among them.
#[derive(Serialize, Deserialize)]
pub struct Made {
    pub top: String,
    /// Which of its outputs the flake reads.
    pub output: Option<String>,
    pub derivations: BTreeMap<String, Value>,
    sources: BTreeMap<String, Source>,
}

/// A built package's output, for the evaluator to read.
#[derive(Serialize, Deserialize)]
pub struct Output {
    pub path: String,
    /// It and all it refers to, by store path.
    pub closure: BTreeMap<String, Object>,
}

#[derive(Serialize, Deserialize)]
pub struct Object {
    /// Where it is on this computer.
    pub at: PathBuf,
    pub nar_hash: String,
    pub references: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Source {
    bytes: u64,
    /// The store paths a text refers to: part of its own path's hash.
    references: Vec<String>,
}

/// What the reader asks of nami.
pub trait Helps {
    fn git(&self) -> Result<PathBuf>;
    fn build(&self, made: Made, sources: &mut dyn FnMut(&[String]) -> Result<Nars>) -> Result<Output>;
}

/// Sources by name.
pub type Nars = BTreeMap<String, Vec<u8>>;

struct Reader {
    from: std::io::BufReader<std::process::ChildStdout>,
    to: std::process::ChildStdin,
    child: std::process::Child,
}

/// An id no account or service has, so nothing else on the computer can write to what it keeps:
/// in the range systemd's table of ids leaves unused (60706 to 61183), and below 65536, all that
/// a container without root has.
const READER: u32 = 60_871;

/// The reader's folder.
pub fn folder(at: &Path, apart: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(at)?;
    if apart {
        std::os::unix::fs::chown(at, Some(READER), Some(READER))?;
    }
    Ok(())
}

/// As an account without files.
pub fn as_reader(c: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    c.uid(READER).gid(READER);
}

/// Reads a flake's package, as READER when nami is root. `sources`: of what it's made with, those
/// to get the NARs of.
pub fn read(request: &Request, apart: bool, helps: &dyn Helps, sources: impl FnOnce(&Made) -> Result<Vec<String>>) -> Result<(Made, Nars)> {
    use std::process::{Command, Stdio};
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(COMMAND).arg(serde_json::to_string(request)?).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    if apart {
        as_reader(&mut c);
    }
    let mut child = c.spawn().context("starting its reader")?;
    let (to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let mut r = Reader { from: std::io::BufReader::with_capacity(1 << 16, from), to, child };
    loop {
        let mut line = String::new();
        let said = r.from.read_line(&mut line).map_err(anyhow::Error::from).and_then(|_| Ok(serde_json::from_str(&line)?));
        match said {
            Ok(Said::Read(made)) => {
                let wanted = sources(&made)?;
                let nars = r.take(&made.sources, &wanted)?;
                return Ok((made, nars));
            }
            Ok(Said::Refused(why)) => bail!("{why}"),
            Ok(Said::Git) => r.answer(helps.git())?,
            Ok(Said::Build(made)) => {
                let list = made.sources.clone();
                let mut asked = false;
                let built = helps.build(made, &mut |wanted| {
                    ensure!(!std::mem::replace(&mut asked, true), "its sources were taken before");
                    r.take(&list, wanted)
                });
                if !asked {
                    r.tell(&Vec::<String>::new())?;
                }
                r.answer(built)?;
            }
            Err(_) => {
                let ended = r.child.wait()?;
                bail!("its reader stopped ({ended}): a flake has {} GB of memory and {} minutes", MEMORY >> 30, CPU_SECONDS / 60)
            }
        }
    }
}

impl Reader {
    fn tell(&mut self, what: &impl Serialize) -> Result<()> {
        writeln!(self.to, "{}", serde_json::to_string(what)?)?;
        Ok(self.to.flush()?)
    }

    fn answer(&mut self, got: Result<impl Serialize>) -> Result<()> {
        self.tell(&got.map_err(|e| format!("{e:#}")))
    }

    /// The NARs of these sources, each checked against its store path.
    fn take(&mut self, of: &BTreeMap<String, Source>, wanted: &[String]) -> Result<Nars> {
        if let Some(w) = wanted.iter().find(|w| !of.contains_key(*w)) {
            self.tell(&Vec::<String>::new())?;
            bail!("{w}, a source its package takes, wasn't found");
        }
        self.tell(&wanted)?;
        // (All of them are read, also after one that's wrong: what the reader says next follows.)
        let (mut out, mut wrong) = (BTreeMap::new(), None);
        for name in wanted {
            let s = &of[name];
            let mut nar = Vec::new();
            (&mut self.from).take(s.bytes).read_to_end(&mut nar)?;
            ensure!(nar.len() as u64 == s.bytes, "the flake's reader stopped before {name}");
            if let Err(e) = check(name, &nar, &s.references) {
                wrong.get_or_insert(e);
            }
            out.insert(name.clone(), nar);
        }
        wrong.map_or(Ok(out), Err)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Whether `nar` is what the store path `base` is named for: a tree or file, a single file's
/// bytes, or a text and what it refers to.
pub fn check(base: &str, nar: &[u8], references: &[String]) -> Result<()> {
    use jdix_store::identity;
    use sha2::{Digest, Sha256};
    let path = format!("{STORE_DIR}/{base}");
    let name = base.get(33..).unwrap_or_default();
    let is = |p: Result<String, _>| p.is_ok_and(|p: String| p == path);
    let refs: Vec<&str> = references.iter().map(String::as_str).collect();
    let mut ok = is(identity::nar(name, Sha256::digest(nar).into(), &refs));
    if !ok && let Some(file) = only_file(nar) {
        ok = is(identity::flat(name, Sha256::digest(file).into())) || is(identity::text(name, file, &refs));
    }
    ensure!(ok, "{base}: its contents aren't what its path is named for");
    Ok(())
}

/// The store paths in a text, as Nix keeps them for one: for a derivation, without its own.
pub fn references_in(text: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(text);
    let own = text.strip_prefix("Derive([").and_then(|t| t.split_once("],[")).map(|(outputs, _)| outputs.to_string()).unwrap_or_default();
    let mut found = std::collections::BTreeSet::new();
    for (i, _) in text.match_indices(&format!("{STORE_DIR}/")) {
        let base: String = text[i + STORE_DIR.len() + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || "+-._?=".contains(*c)).collect();
        if base.len() > 33 && base.as_bytes()[32] == b'-' && !own.contains(&base) {
            found.insert(format!("{STORE_DIR}/{base}"));
        }
    }
    found.into_iter().collect()
}

pub fn word(out: &mut Vec<u8>, s: &[u8]) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s);
    out.resize(out.len().next_multiple_of(8), 0);
}

/// A NAR of one file that isn't a program.
pub fn file_nar(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 128);
    for w in [&b"nix-archive-1"[..], b"(", b"type", b"regular", b"contents", bytes, b")"] {
        word(&mut out, w);
    }
    out
}

/// The bytes of such a NAR's file.
pub fn only_file(nar: &[u8]) -> Option<&[u8]> {
    let head = file_nar(b"").len() - 24;
    let len = u64::from_le_bytes(nar.get(head..head + 8)?.try_into().ok()?);
    let file = nar.get(head + 8..(head + 8).checked_add(usize::try_from(len).ok()?)?)?;
    (file_nar(file) == nar).then_some(file)
}

// ---- The reader's own process ----

pub fn main(request: &str) -> i32 {
    limit(MEMORY, CPU_SECONDS);
    let nami = Nami { out: Mutex::new(std::io::BufWriter::with_capacity(1 << 16, std::io::stdout())), git: OnceLock::new() };
    let nami: &'static Nami = Box::leak(Box::new(nami)); // (until the process ends)
    let read = serde_json::from_str(request).map_err(anyhow::Error::from).and_then(|r| evaluate(&r, nami));
    let told = match read {
        Ok((made, parts)) => nami.tell(&Said::Read(made)).and_then(|()| nami.send(&parts)),
        Err(e) => nami.tell(&Said::Refused(format!("{e:#}"))),
    };
    told.is_err() as i32
}

/// nami, from the reader's side.
struct Nami {
    out: Mutex<std::io::BufWriter<std::io::Stdout>>,
    git: OnceLock<std::result::Result<PathBuf, String>>,
}

impl Nami {
    fn tell(&self, what: &Said) -> Result<()> {
        let mut out = self.out.lock().unwrap();
        serde_json::to_writer(&mut *out, what)?;
        out.write_all(b"\n")?;
        Ok(out.flush()?)
    }

    fn line<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        let mut line = String::new();
        ensure!(std::io::stdin().read_line(&mut line)? > 0, "nami stopped");
        Ok(serde_json::from_str(&line)?)
    }

    /// Of `parts`, those nami asks for.
    fn send(&self, parts: &Parts) -> Result<()> {
        let wanted: Vec<String> = self.line()?;
        let mut out = self.out.lock().unwrap();
        for w in &wanted {
            out.write_all(parts.get(w).context("not one of its sources")?)?;
        }
        Ok(out.flush()?)
    }

    fn git(&self) -> Result<PathBuf> {
        let got = self.git.get_or_init(|| {
            let ask = || {
                self.tell(&Said::Git)?;
                self.line::<std::result::Result<PathBuf, String>>()
            };
            ask().unwrap_or_else(|e| Err(format!("{e:#}")))
        });
        got.clone().map_err(|e| anyhow::anyhow!("getting Git: {e}"))
    }

    fn build(&self, made: Made, parts: &Parts) -> Result<Output> {
        self.tell(&Said::Build(made))?;
        self.send(parts)?;
        self.line::<std::result::Result<Output, String>>()?.map_err(anyhow::Error::msg)
    }
}

pub fn limit(memory: u64, seconds: u64) {
    let set = |what, to: u64| {
        let l = libc::rlimit { rlim_cur: to as _, rlim_max: to as _ };
        unsafe { libc::setrlimit(what, &l) };
    };
    set(libc::RLIMIT_CORE, 0);
    set(libc::RLIMIT_CPU, seconds);
    set(libc::RLIMIT_DATA, memory);
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
    }
}

/// An archive kept in the cache, mapped rather than read: several of nixpkgs are gigabytes. It
/// stays mapped until the process ends.
#[derive(Clone, Copy)]
pub struct Kept {
    /// The newest file's time, which Nix takes for the archive's.
    time: u64,
    pub nar: &'static [u8],
}

impl Kept {
    fn open(at: &Path) -> Option<Kept> {
        use std::os::fd::AsRawFd;
        let f = std::fs::File::open(at).ok()?;
        let len = usize::try_from(f.metadata().ok()?.len()).ok().filter(|l| *l > 8)?;
        // SAFETY: the file is this account's own, put here whole by a rename and never written again.
        let all: &'static [u8] = unsafe {
            let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
            if p == libc::MAP_FAILED {
                return None;
            }
            std::slice::from_raw_parts(p.cast(), len)
        };
        Some(Kept { time: u64::from_le_bytes(all[..8].try_into().unwrap()), nar: &all[8..] })
    }
}

/// The digest in `sha256-<base64>`.
pub fn sha256(hash: &str) -> Option<[u8; 32]> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(hash.strip_prefix("sha256-")?).ok()?.try_into().ok()
}

pub struct Sources {
    http: crate::net::Agent,
    at: PathBuf,
    /// What evaluation fetched, whose paths a derivation may take.
    fetched: Mutex<Vec<&'static [u8]>>,
    git: Box<Gits>,
}

/// How a reader gets Git's program.
type Gits = dyn Fn() -> Result<PathBuf> + Send + Sync;

/// What a download is, and so how it becomes a NAR.
enum As<'a> {
    Tree(Option<&'a str>),
    File(Option<&'a str>),
}

impl Sources {
    pub fn new(cache: &Path, git: impl Fn() -> Result<PathBuf> + Send + Sync + 'static) -> Result<Sources> {
        let at = cache.join("sources");
        std::fs::create_dir_all(&at).with_context(|| format!("making {}", at.display()))?;
        let http = crate::net::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).user_agent("nami").build();
        Ok(Sources { http, at, fetched: Mutex::default(), git: Box::new(git) })
    }

    /// `key` names what it holds: a hash, or a repository's commit.
    fn kept(&self, key: &str, what: As, bytes: impl FnOnce() -> Result<Vec<u8>>) -> Result<Kept> {
        let file = self.at.join(key.replace('/', "_"));
        if let Some(k) = Kept::open(&file) {
            return Ok(k);
        }
        let bytes = bytes()?;
        let (time, nar) = match what {
            As::File(hash) => {
                let nar = file_nar(&bytes);
                ensure!(hash.is_none_or(|h| h == nar_hash(&nar)), "its contents don't have the hash it's pinned to");
                (0, nar)
            }
            As::Tree(hash) => {
                let tar = match hash {
                    Some(h) => nar_from_tarball(&bytes, h, TarballLimits::default())?,
                    None => nar_from_unpinned_tarball(&bytes, TarballLimits::default())?.0,
                };
                (tar.last_modified, tar.archive.resident_nar().context("too large")?.to_vec())
            }
        };
        self.keep(&file, time, nar)
    }

    fn keep(&self, file: &Path, time: u64, nar: Vec<u8>) -> Result<Kept> {
        let part = file.with_extension(format!("part-{}-{:?}", std::process::id(), std::thread::current().id()));
        let mut f = std::fs::File::create(&part)?;
        f.write_all(&time.to_le_bytes())?;
        f.write_all(&nar)?;
        drop((f, nar));
        std::fs::rename(&part, file)?;
        Kept::open(file).with_context(|| format!("reading {} back", file.display()))
    }

    /// A repository at a commit: the archive its host makes of it where that has all Git has,
    /// else fetched with Git. Without a hash, the commit is what it's pinned by.
    fn repository(&self, url: &str, rev: &str, hash: Option<&str>, submodules: bool) -> Result<Kept> {
        if !submodules && let Ok(u) = git_url(url, rev) {
            let key = hash.map_or_else(|| format!("git-{}-{rev}", u.replace(|c: char| !c.is_ascii_alphanumeric(), "-")), String::from);
            let k = self.kept(&key, As::Tree(hash), || self.get(&u));
            if let Ok(k) = k && (hash.is_some() || whole(k.nar)?) {
                return Ok(k);
            }
        }
        let file = self.at.join(match hash {
            Some(h) => h.replace('/', "_"),
            None => crate::flake_git::key(url, rev, submodules),
        });
        if let Some(k) = Kept::open(&file) {
            return Ok(k);
        }
        let (time, nar) = crate::flake_git::nar(&(self.git)()?, &self.at, url, rev, submodules)?;
        ensure!(hash.is_none_or(|h| h == nar_hash(&nar)), "its contents don't have the hash it's pinned to");
        self.keep(&file, time, nar)
    }

    /// A package's output in the store, as the evaluator reads it.
    fn output(&self, o: &Object) -> Result<Kept> {
        let file = self.at.join(format!("output-{}", o.nar_hash.replace([':', '/'], "-")));
        if let Some(k) = Kept::open(&file) {
            return Ok(k);
        }
        let mut nar = Vec::new();
        crate::nar::dump(&o.at, &mut nar)?;
        self.keep(&file, 0, nar)
    }

    /// Three tries: a flake can take hundreds of downloads. What the server refuses isn't asked again.
    fn get(&self, url: &str) -> Result<Vec<u8>> {
        self.get_up_to(url, DOWNLOAD)
    }

    fn get_up_to(&self, url: &str, most: u64) -> Result<Vec<u8>> {
        ensure!(url.starts_with("https://"), "not over HTTPS");
        for wait in [1, 4] {
            match self.get_once(url, most) {
                Err(e) if !matches!(e.downcast_ref(), Some(crate::net::Error::Status(400..=428 | 430..=499, _))) => std::thread::sleep(Duration::from_secs(wait)),
                got => return got,
            }
        }
        self.get_once(url, most)
    }

    fn get_once(&self, url: &str, most: u64) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.http.get(url).call()?.into_reader().take(most + 1).read_to_end(&mut out)?;
        ensure!(out.len() as u64 <= most, "over {} MB", most >> 20);
        Ok(out)
    }

    /// What a derivation only downloads, by the hash it's pinned to: a file's own, or its NAR's
    /// (an archive's folder, or a file).
    pub fn pinned(&self, url: &str, hash: &str, flat: bool, most: u64) -> Result<Kept> {
        if flat {
            return self.kept(&format!("flat-{hash}"), As::File(None), || {
                let bytes = self.get_up_to(url, most)?;
                ensure!(sha256(hash).is_some_and(|h| h[..] == <sha2::Sha256 as sha2::Digest>::digest(&bytes)[..]), "its contents don't have the hash it's pinned to");
                Ok(bytes)
            });
        }
        self.kept(hash, As::Tree(Some(hash)), || self.get_up_to(url, most))
    }

    fn tree(&self, url: &str, hash: &str) -> Result<Kept> {
        self.kept(hash, As::Tree(Some(hash)), || self.get(url))
    }

    /// A lock's inputs, four downloads at once: each one's hash and archive, or why it can't be had.
    pub fn inputs(&self, pins: &BTreeMap<String, locked_inputs::FetchPin>) -> BTreeMap<String, (String, Result<Kept>)> {
        let queue = Mutex::new(pins.iter());
        let got = Mutex::new(BTreeMap::new());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    loop {
                        let Some((label, pin)) = queue.lock().unwrap().next() else { break };
                        let k = self.input(&pin.location, &pin.nar_hash);
                        got.lock().unwrap().insert(label.clone(), (pin.nar_hash.clone(), k));
                    }
                });
            }
        });
        got.into_inner().unwrap()
    }

    /// An input as flake.lock pins it.
    fn input(&self, location: &Location, hash: &str) -> Result<Kept> {
        match location {
            Location::Forge { forge, host, owner, repo, rev } => self.tree(&forge_url(*forge, host.as_deref(), owner, repo, rev)?, hash),
            Location::Tarball { url } => self.tree(url, hash),
            Location::File { url } => self.kept(hash, As::File(Some(hash)), || self.get(url)),
            Location::EmptyFile => self.kept(hash, As::File(Some(hash)), || Ok(Vec::new())),
            Location::Git { url, rev, submodules, .. } => self.repository(url, rev, Some(hash), *submodules),
            _ => bail!("nami doesn't download this kind of input"),
        }
    }
}

fn forge_url(forge: Forge, host: Option<&str>, owner: &str, repo: &str, rev: &str) -> Result<String> {
    Ok(match (forge, host) {
        (Forge::Github, None) => format!("https://github.com/{owner}/{repo}/archive/{rev}.tar.gz"),
        (Forge::Github, Some(h)) => format!("https://{h}/api/v3/repos/{owner}/{repo}/tarball/{rev}"),
        (Forge::Gitlab, h) => format!("https://{}/api/v4/projects/{owner}%2F{repo}/repository/archive.tar.gz?sha={rev}", h.unwrap_or("gitlab.com")),
        (Forge::Sourcehut, h) => format!("https://{}/{owner}/{repo}/archive/{rev}.tar.gz", h.unwrap_or("git.sr.ht")),
        _ => bail!("nami doesn't download this kind of input"),
    })
}

/// A commit's archive at hosts that make one. `whole` or the pinned hash says when it isn't all
/// of the commit.
fn git_url(url: &str, rev: &str) -> Result<String> {
    let of = |host: &str| url.strip_prefix(host).map(|r| r.trim_end_matches('/').trim_end_matches(".git")).filter(|r| r.split('/').count() == 2 && r.split('/').all(|p| !p.is_empty()));
    if let Some(r) = of("https://github.com/") {
        Ok(format!("https://github.com/{r}/archive/{rev}.tar.gz"))
    } else if let Some(r) = of("https://codeberg.org/") {
        Ok(format!("https://codeberg.org/{r}/archive/{rev}.tar.gz"))
    } else if let Some((owner, repo)) = of("https://gitlab.com/").and_then(|r| r.split_once('/')) {
        forge_url(Forge::Gitlab, None, owner, repo, rev)
    } else if let Some((owner, repo)) = of("https://git.sr.ht/").and_then(|r| r.split_once('/')) {
        forge_url(Forge::Sourcehut, None, owner, repo, rev)
    } else {
        bail!("its host makes no archives")
    }
}

/// Whether the archive of a commit has everything Git has: .gitattributes can leave files out.
fn whole(nar: &[u8]) -> Result<bool> {
    let tree = LargeSource::verify(nar, &nar_hash(nar))?;
    for (path, _) in tree.entries() {
        let path = String::from_utf8_lossy(path);
        if path.rsplit('/').next() == Some(".gitattributes") {
            let said = String::from_utf8_lossy(tree.file(&path)?);
            if said.contains("export-ignore") || said.contains("export-subst") {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl LockedFetcher for Sources {
    fn fetch(&self, request: &LockedFetch) -> Result<FetchedArchive<'_>, String> {
        let got = match request {
            LockedFetch::GitHub { owner, repo, rev, nar_hash } => {
                let url = format!("https://github.com/{owner}/{repo}/archive/{rev}.tar.gz");
                let key = nar_hash.clone().unwrap_or_else(|| commit_key(owner, repo, rev));
                self.kept(&key, As::Tree(nar_hash.as_deref()), || self.get(&url))
            }
            LockedFetch::Tarball { url, nar_hash } => self.tree(url, nar_hash),
            LockedFetch::File { url, nar_hash } => self.kept(nar_hash, As::File(Some(nar_hash)), || self.get(url)),
            // (Its hash is the file's own, which the evaluator checks.)
            LockedFetch::Url { url, sha256 } => self.kept(&format!("file-{sha256}"), As::File(None), || self.get(url)),
            LockedFetch::Git { url, rev, nar_hash, submodules } => self.repository(url, rev, nar_hash.as_deref(), *submodules),
            _ => Err(anyhow::anyhow!("nami doesn't download this kind of source")),
        };
        let k = got.map_err(|e| format!("{request}: {e:#}"))?;
        self.fetched.lock().unwrap().push(k.nar);
        Ok(FetchedArchive { nar: k.nar, nar_hash: Box::leak(nar_hash(k.nar).into_boxed_str()), last_modified: k.time })
    }
}

fn commit_key(owner: &str, repo: &str, rev: &str) -> String {
    format!("github-{owner}-{repo}-{rev}")
}

type Parts = BTreeMap<String, Cow<'static, [u8]>>;

/// Gives the evaluator a package's output it reads, built by nami.
struct Builds {
    nami: &'static Nami,
    sources: &'static Sources,
    whole: &'static [&'static [u8]],
    /// Why one wasn't built.
    why: RefCell<Option<String>>,
}

impl OutputRealizer<'static> for Builds {
    fn realize(&self, producer: &FlakeClosure) -> Option<ImportedOutput<'static>> {
        self.output(producer).map_err(|e| *self.why.borrow_mut() = Some(format!("{e:#}"))).ok()
    }
}

impl Builds {
    fn output(&self, producer: &FlakeClosure) -> Result<ImportedOutput<'static>> {
        let (made, parts) = made(producer, self.whole, self.sources);
        let name = made.top.get(33..).unwrap_or_default().trim_end_matches(".drv").to_string();
        let o = self.nami.build(made, &parts)?;
        let read = || -> Result<ImportedOutput<'static>> {
            let own = o.closure.get(&o.path).context("it isn't in the store")?;
            let nar = self.sources.output(own)?.nar;
            let hash = nar_hash(nar);
            let archive = if only_file(nar).is_some() { LargeSource::verify_file(nar, &hash) } else { LargeSource::verify(nar, &hash) }?;
            let closure = o.closure.iter().map(|(p, o)| (p.clone(), ClosureObject { path: o.at.clone(), nar_hash: o.nar_hash.clone(), references: o.references.iter().cloned().collect() })).collect();
            // (They stay until the process ends, as its sources do.)
            let request: &'static ImportRequest = Box::leak(Box::new(ImportRequest::new(producer, &o.path)?.with_references(&own.references)?));
            Ok(request.bind_trusted(Box::leak(Box::new(archive))).with_closure(Box::leak(Box::new(ClosureFiles::new(closure))))?)
        };
        read().with_context(|| format!("reading {name}, which it builds to be read"))
    }
}

/// What a closure is made with, as nami builds it, and its sources.
fn made(c: &FlakeClosure, whole: &[&'static [u8]], sources: &Sources) -> (Made, Parts) {
    let derivations = c.derivations.iter().map(|(p, d)| (base_name(p).to_string(), d.json.clone())).collect();
    let mut by_path: BTreeMap<String, &'static [u8]> = BTreeMap::new();
    for nar in whole.iter().copied().chain(sources.fetched.lock().unwrap().iter().copied()) {
        by_path.entry(path_of(nar)).or_insert(nar);
    }
    let (mut list, mut parts) = (BTreeMap::new(), Parts::new());
    for path in &c.sources {
        let (nar, references): (Cow<'static, [u8]>, _) = if let Some(n) = c.generated_sources.get(path) {
            (n.clone().into(), Vec::new())
        } else if let Some(t) = c.generated_texts.get(path) {
            (file_nar(&t.contents).into(), t.references.iter().cloned().collect())
        } else if let Some(t) = c.source_derivations.get(path) {
            (file_nar(t.as_bytes()).into(), references_in(t.as_bytes()))
        } else if let Some(n) = by_path.get(path) {
            ((*n).into(), Vec::new())
        } else {
            // (Said by `take` if the package needs it.)
            continue;
        };
        list.insert(base_name(path).to_string(), Source { bytes: nar.len() as u64, references });
        parts.insert(base_name(path).to_string(), nar);
    }
    (Made { top: base_name(&c.drv_path).to_string(), output: c.output_name.clone(), derivations, sources: list }, parts)
}

/// The store path of a source, worked out once: they stay, and some are large.
fn path_of(nar: &'static [u8]) -> String {
    use sha2::Digest;
    static KNOWN: Mutex<BTreeMap<usize, String>> = Mutex::new(BTreeMap::new());
    KNOWN.lock().unwrap().entry(nar.as_ptr() as usize).or_insert_with(|| jdix_store::identity::nar("source", sha2::Sha256::digest(nar).into(), &[]).unwrap_or_default()).clone()
}

fn evaluate(r: &Request, nami: &'static Nami) -> Result<(Made, Parts)> {
    // (What the evaluator is given for good stays until the process ends.)
    let sources: &'static Sources = Box::leak(Box::new(Sources::new(&r.cache, || nami.git())?));
    let mut root = sources.kept(&commit_key(&r.owner, &r.repo, &r.rev), As::Tree(None), || match &r.archive {
        Some(a) => Ok(std::fs::read(a)?),
        None => sources.get(&format!("https://github.com/{}/{}/archive/{}.tar.gz", r.owner, r.repo, r.rev)),
    })?;
    let mut tree = LargeSource::verify(root.nar, &nar_hash(root.nar))?;
    // `inputs.self.submodules = true`: the flake is its repository with its submodules.
    let submodules = tree.file(".gitmodules").is_ok() && requests_submodules(&tree, &r.dir, ClosureProfile::Standard).unwrap_or(false);
    if submodules {
        root = sources.repository(&format!("https://github.com/{}/{}", r.owner, r.repo), &r.rev, None, true)?;
        tree = LargeSource::verify(root.nar, &nar_hash(root.nar))?;
    }
    let lock_file = if r.dir.is_empty() { "flake.lock".to_string() } else { format!("{}/flake.lock", r.dir) };
    let lock = tree.file(&lock_file).ok().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_else(|| r#"{"version":7,"root":"root","nodes":{"root":{}}}"#.to_string());

    let pins = locked_inputs::fetch_available_pins(&lock).map_err(|e| anyhow::anyhow!("its flake.lock: {e}"))?;
    let mut unavailable: BTreeMap<String, String> = pins.unavailable.iter().map(|(l, e)| (l.clone(), e.to_string())).collect();
    let mut archives = BTreeMap::new();
    let mut whole = vec![root.nar];
    for (label, (hash, k)) in sources.inputs(&pins.pins) {
        let checked = k.and_then(|k| {
            let a = if only_file(k.nar).is_some() { LargeSource::verify_file(k.nar, &hash) } else { LargeSource::verify(k.nar, &hash) };
            Ok((k.nar, a?))
        });
        match checked {
            Ok((nar, a)) => {
                whole.push(nar);
                archives.insert(label, a);
            }
            Err(e) => {
                unavailable.insert(label, format!("{e:#}"));
            }
        }
    }
    let by_label: BTreeMap<String, &LargeSource> = archives.iter().map(|(l, a)| (l.clone(), a)).collect();
    let whole: &'static [_] = whole.leak();
    let git = match submodules {
        true => LocalGitRevision::clean_with_submodules(&r.rev, root.time, None, &nar_hash(root.nar)),
        false => LocalGitRevision::clean(&r.rev, root.time, None),
    }
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let git: &'static LocalGitRevision = Box::leak(Box::new(git));
    let builds: &'static Builds = Box::leak(Box::new(Builds { nami, sources, whole, why: RefCell::default() }));
    let run = |profile| {
        let mut options = SourceOptions::default();
        options.profile = profile;
        options.git = Some(git);
        options.archive = !submodules;
        options.last_modified = Some(root.time);
        options.fetcher = Some(sources);
        options.realizer = Some(builds);
        resolve_installable_with_available(&lock, &tree, &r.dir, AvailableInputs::new(&by_label, &unavailable), &r.system, Installable::Package(&r.name), options)
    };
    // The larger limits only for a flake that needs them.
    let found = match run(ClosureProfile::Standard) {
        Err(e) if matches!(e.root(), jdix_nix_eval::Error::Limit | jdix_nix_eval::Error::Capacity) => run(ClosureProfile::Nixpkgs),
        r => r,
    };
    match (found, builds.why.take()) {
        (Ok(f), _) => Ok(made(&f.closure, whole, sources)),
        (Err(e), Some(why)) if matches!(e.root(), jdix_nix_eval::Error::UnrealizedOutput { .. }) => bail!("{why}"),
        (Err(e), _) => bail!("{e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_what_its_path_is_named_for() {
        use sha2::{Digest, Sha256};
        let nar = file_nar(b"echo hi\n");
        assert_eq!(only_file(&nar), Some(&b"echo hi\n"[..]));
        assert_eq!(only_file(&nar[..nar.len() - 1]), None);
        let tree = jdix_store::identity::nar("fix.patch", Sha256::digest(&nar).into(), &[]).unwrap();
        check(base_name(&tree), &nar, &[]).unwrap();
        assert!(check(base_name(&tree), &file_nar(b"echo ho\n"), &[]).is_err());
        let to = format!("{STORE_DIR}/{}-hello", "a".repeat(32));
        let said = format!("exec {to}/bin/hello");
        let text = jdix_store::identity::text("run.sh", said.as_bytes(), &[&to]).unwrap();
        assert_eq!(references_in(said.as_bytes()), [to.clone()]);
        check(base_name(&text), &file_nar(said.as_bytes()), &[to]).unwrap();
        assert!(check(base_name(&text), &file_nar(said.as_bytes()), &[]).is_err());
    }

    #[test]
    fn where_an_input_is_downloaded_from() {
        assert_eq!(forge_url(Forge::Gitlab, None, "a%2Fb", "c", "1").unwrap(), "https://gitlab.com/api/v4/projects/a%2Fb%2Fc/repository/archive.tar.gz?sha=1");
        assert_eq!(git_url("https://github.com/ada/tools.git", "1").unwrap(), "https://github.com/ada/tools/archive/1.tar.gz");
        assert_eq!(git_url("https://codeberg.org/ada/tools", "1").unwrap(), "https://codeberg.org/ada/tools/archive/1.tar.gz");
        assert_eq!(git_url("https://git.sr.ht/~ada/tools", "1").unwrap(), "https://git.sr.ht/~ada/tools/archive/1.tar.gz");
        assert!(git_url("https://git.example.org/ada/tools", "1").is_err() && git_url("https://github.com/ada/tools/x", "1").is_err() && git_url("file:///etc/x", "1").is_err());
    }
}
