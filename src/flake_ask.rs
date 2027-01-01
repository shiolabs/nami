//! Reads a configuration in a flake on this computer (`nami import`) with jdix's evaluator, as
//! `flake_read` does a package: in a process of its own (`nami __ask-flake`), without Nix. The
//! process keeps the flake and its inputs, and answers questions about them until its stdin ends.
//!
//! Each evaluation starts anew (2 to 3 s for a NixOS configuration), so questions are asked many at
//! a time. When one of them fails, it's found by the marks its list reads (`Marks`), and the others are asked again.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use jdix_nix_eval::locked_inputs;
use jdix_nix_eval::verified::{evaluate_attribute_with_available, resolve_installable_with_available, Attribute, AttributeRequest, AvailableInputs, ClosureProfile, FetchedArchive, Installable, LockedFetch, LockedFetcher, SourceOptions};
use jdix_store::source::{nar_from_directory, nar_hash, LargeSource};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::flake_read::{limit, only_file, Kept, Sources};

pub const COMMAND: &str = "__ask-flake";

const MEMORY: u64 = 10 << 30;
const CPU_SECONDS: u64 = 3600;
const LAST: std::time::Duration = std::time::Duration::from_secs(30);
/// A source bigger than this isn't written out: it's nixpkgs, or another repository of packages.
const SOURCE: usize = 64 << 20;
/// Evaluations at once: one takes 1 to 2 GB.
const AT_ONCE: usize = 3;

#[derive(Serialize, Deserialize)]
struct Start {
    /// The flake's folder in the tree, or "".
    dir: String,
    system: String,
    cache: PathBuf,
    /// Git's program, for a flake with inputs that are Git repositories.
    git: Option<PathBuf>,
    /// The tree's NAR, which follows.
    bytes: u64,
}

#[derive(Serialize, Deserialize)]
struct Ask {
    /// What `s` is, given the flake's `outputs` and `src`.
    with: String,
    questions: Vec<String>,
    /// flake.nix files in place of inputs that can't be had, by lock node.
    stand_ins: BTreeMap<String, StandIn>,
    /// Each by itself: most are expected to fail.
    apart: bool,
    /// Not the answers: these derivations, which they refer to, and those of the files they take.
    derivations: Vec<String>,
    /// With those: these sources, written to the cache's nix/store.
    sources: Vec<String>,
    /// How long it may take: what isn't answered by then has no answer.
    seconds: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct StandIn {
    /// The input's name, as the flake calls it.
    pub name: String,
    pub flake: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Ready {
    src: String,
    /// The inputs that can't be had, by lock node, and why.
    unavailable: BTreeMap<String, String>,
    error: Option<String>,
}

/// Notes how far an evaluation came: a list's questions read a file of a number first, which this
/// gives. (The evaluator's error doesn't say which of them it's about.)
struct Marks<'a> {
    sources: &'a Sources,
    at: std::sync::atomic::AtomicUsize,
}

/// So many of them in one evaluation: it allows 512 downloads.
const MARKS: usize = 24;
const MARK: &str = "https://localhost/nami-mark-";

impl LockedFetcher for Marks<'_> {
    fn fetch(&self, request: &LockedFetch) -> Result<FetchedArchive<'_>, String> {
        if let LockedFetch::Url { url, .. } = request
            && let Some(n) = url.strip_prefix(MARK)
        {
            self.at.store(n.parse().map_err(|_| "not a mark")?, std::sync::atomic::Ordering::Relaxed);
            let nar: &'static [u8] = crate::flake_read::file_nar(n.as_bytes()).leak();
            return Ok(FetchedArchive { nar, nar_hash: Box::leak(nar_hash(nar).into_boxed_str()), last_modified: 0 });
        }
        self.sources.fetch(request)
    }
}

fn mark(n: usize) -> String {
    use sha2::Digest;
    let sha256: String = sha2::Sha256::digest(n.to_string()).iter().map(|b| format!("{b:02x}")).collect();
    format!("builtins.readFile (builtins.fetchurl {{ url = \"{MARK}{n}\"; sha256 = \"{sha256}\"; }})")
}

type Answers = Vec<std::result::Result<Value, String>>;

/// The reader, from nami's side.
pub struct Asking {
    child: Option<std::process::Child>,
    to: Box<dyn Write + Send>,
    from: std::sync::mpsc::Receiver<String>,
    pub src: String,
    pub unavailable: BTreeMap<String, String>,
}

impl Drop for Asking {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Asking {
    /// `root`: the repository on disk; `dir`: the flake's folder in it.
    pub fn start(root: &Path, dir: &str, system: &str, until: std::time::Instant) -> Result<Asking, String> {
        Self::open(root, dir, system, until).map_err(|e| format!("{e:#}"))
    }

    fn open(root: &Path, dir: &str, system: &str, until: std::time::Instant) -> Result<Asking> {
        let nar = nar_from_directory(root, |p| p.file_name().is_none_or(|n| n != ".git")).with_context(|| format!("reading {}", root.display()))?;
        let apart = crate::profile::is_root();
        let cache = crate::import::stored::root();
        crate::flake_read::folder(&cache, apart).with_context(|| format!("making {}", cache.display()))?;
        let (child, mut to, out) = Self::reader(apart)?;
        let (tell, from) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if tell.send(l).is_err() {
                    break;
                }
            }
        });
        let locked = std::fs::read_to_string(root.join(dir).join("flake.lock")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or_default();
        let clones = locked["nodes"].as_object().into_iter().flat_map(|n| n.values()).any(|n| n["locked"]["type"] == "git");
        let git = if clones { crate::import::stored::git() } else { None };
        let start = Start { dir: dir.into(), system: system.into(), cache, git, bytes: nar.len() as u64 };
        writeln!(to, "{}", serde_json::to_string(&start)?)?;
        to.write_all(&nar)?;
        to.flush()?;
        let mut asking = Asking { child, to, from, src: String::new(), unavailable: BTreeMap::new() };
        let ready: Ready = serde_json::from_str(&asking.line(until)?)?;
        if let Some(why) = ready.error {
            anyhow::bail!(why);
        }
        (asking.src, asking.unavailable) = (ready.src, ready.unavailable);
        Ok(asking)
    }

    #[cfg(not(test))]
    #[allow(clippy::type_complexity)]
    fn reader(apart: bool) -> Result<(Option<std::process::Child>, Box<dyn Write + Send>, Box<dyn Read + Send>)> {
        use std::process::{Command, Stdio};
        let mut c = Command::new(std::env::current_exe()?);
        c.arg(COMMAND).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        if apart {
            crate::flake_read::as_reader(&mut c);
        }
        let mut child = c.spawn().context("starting the flake's reader")?;
        let (to, out) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Ok((Some(child), Box::new(to), Box::new(out)))
    }

    /// (A test's program isn't nami: on a thread.)
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    fn reader(_apart: bool) -> Result<(Option<std::process::Child>, Box<dyn Write + Send>, Box<dyn Read + Send>)> {
        let ((asked, to), (out, mut said)) = (std::io::pipe()?, std::io::pipe()?);
        std::thread::spawn(move || serve(std::io::BufReader::new(asked), &mut said));
        Ok((None, Box::new(to), Box::new(out)))
    }

    fn line(&mut self, until: std::time::Instant) -> Result<String> {
        use std::sync::mpsc::RecvTimeoutError;
        self.from.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).map_err(|e| match e {
            RecvTimeoutError::Timeout => anyhow::anyhow!(crate::import::TOO_LONG),
            RecvTimeoutError::Disconnected => anyhow::anyhow!("the flake's reader stopped: it has {} GB of memory and {} minutes", MEMORY >> 30, CPU_SECONDS / 60),
        })
    }

    /// Each question's value, which is data, or why it has none. An error is the reader's own.
    pub fn ask(&mut self, with: &str, questions: &[String], stand_ins: &BTreeMap<String, StandIn>, apart: bool, until: std::time::Instant) -> Result<Answers, String> {
        let ask = Ask { with: with.into(), questions: questions.to_vec(), stand_ins: stand_ins.clone(), apart, derivations: Vec::new(), sources: Vec::new(), seconds: until.saturating_duration_since(std::time::Instant::now()).as_secs() };
        // (An evaluation under way then is waited for.)
        self.said(&ask, until + LAST)
    }

    /// The derivations `names`, which the answers to `questions` refer to, by path; the `sources`
    /// they name are then in the cache.
    pub fn derivations(&mut self, with: &str, questions: &[String], stand_ins: &BTreeMap<String, StandIn>, names: &[String], sources: &[String], until: std::time::Instant) -> Result<Value, String> {
        let ask = Ask { with: with.into(), questions: questions.to_vec(), stand_ins: stand_ins.clone(), apart: false, derivations: names.to_vec(), sources: sources.to_vec(), seconds: 0 };
        self.said(&ask, until)?.pop().unwrap_or_else(|| Err("it wasn't read".into()))
    }

    fn said(&mut self, ask: &Ask, until: std::time::Instant) -> Result<Answers, String> {
        let said = (|| -> Result<Answers> {
            writeln!(self.to, "{}", serde_json::to_string(ask)?)?;
            self.to.flush()?;
            Ok(serde_json::from_str(&self.line(until)?)?)
        })();
        said.map_err(|e| format!("{e:#}"))
    }
}

// ---- The reader's own process ----

pub fn main() -> i32 {
    limit(MEMORY, CPU_SECONDS);
    serve(std::io::BufReader::with_capacity(1 << 16, std::io::stdin().lock()), &mut std::io::stdout().lock())
}

fn serve(mut from: impl BufRead, out: &mut dyn Write) -> i32 {
    let say = |out: &mut dyn Write, v: String| writeln!(out, "{v}").and_then(|()| out.flush()).is_ok();
    let flake = match open(&mut from) {
        Ok(f) => f,
        Err(e) => {
            say(out, serde_json::to_string(&Ready { error: Some(format!("{e:#}")), ..Default::default() }).unwrap_or_default());
            return 1;
        }
    };
    if !say(out, serde_json::to_string(&Ready { src: flake.src.clone(), unavailable: flake.unavailable.clone(), error: None }).unwrap_or_default()) {
        return 1;
    }
    for line in from.lines().map_while(Result::ok) {
        let answers = match serde_json::from_str::<Ask>(&line).map_err(anyhow::Error::from).and_then(|a| flake.answer(&a)) {
            Ok(a) => a,
            Err(e) => vec![Err(format!("{e:#}"))],
        };
        if !say(out, serde_json::to_string(&answers).unwrap_or_default()) {
            return 1;
        }
    }
    0
}

struct Flake {
    nar: &'static [u8],
    lock: String,
    dir: String,
    system: String,
    src: String,
    inputs: BTreeMap<String, (Kept, String)>,
    unavailable: BTreeMap<String, String>,
    sources: Sources,
    cache: PathBuf,
}

const NO_LOCK: &str = r#"{"version":7,"root":"root","nodes":{"root":{}}}"#;

fn open(from: &mut impl BufRead) -> Result<Flake> {
    let mut line = String::new();
    from.read_line(&mut line)?;
    let start: Start = serde_json::from_str(&line)?;
    let mut nar = Vec::new();
    from.take(start.bytes).read_to_end(&mut nar)?;
    let nar: &'static [u8] = nar.leak();
    let tree = LargeSource::verify(nar, &nar_hash(nar))?;
    let lock_file = if start.dir.is_empty() { "flake.lock".to_string() } else { format!("{}/flake.lock", start.dir) };
    let lock = tree.file(&lock_file).ok().map_or_else(|| NO_LOCK.to_string(), |b| String::from_utf8_lossy(b).into_owned());
    let sources = {
        let git = start.git;
        Sources::new(&start.cache, move || git.clone().context("Git isn't here"))?
    };
    let pins = locked_inputs::fetch_available_pins_with(&lock, &[], true).map_err(|e| anyhow::anyhow!("its flake.lock: {e}"))?;
    let mut unavailable: BTreeMap<String, String> = pins.unavailable.iter().map(|(l, e)| (l.clone(), e.to_string())).collect();
    let mut inputs = BTreeMap::new();
    for (label, (hash, got)) in sources.inputs(&pins.pins) {
        match got {
            Ok(k) => {
                inputs.insert(label, (k, hash));
            }
            Err(e) => {
                unavailable.insert(label, format!("{e:#}"));
            }
        }
    }
    let src = store_path(nar)?;
    Ok(Flake { nar, lock, dir: start.dir, system: start.system, src, inputs, unavailable, sources, cache: start.cache })
}

/// A folder of these files, in their names' order.
fn folder_nar(files: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut words = |some: &[&str]| some.iter().for_each(|w| crate::flake_read::word(&mut out, w.as_bytes()));
    words(&["nix-archive-1", "(", "type", "directory"]);
    for (name, text) in files {
        words(&["entry", "(", "name", name, "node", "(", "type", "regular", "contents", text, ")", ")"]);
    }
    words(&[")"]);
    out
}

/// The lock of a flake whose one input, `flake`, is the one `lock` is of.
fn lock_around(lock: &str, nar: &[u8], dir: &str) -> Result<(String, String)> {
    let mut lock: Value = serde_json::from_str(lock)?;
    let root = lock["root"].as_str().context("its flake.lock has no root")?.to_string();
    for n in lock["nodes"].as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
        for i in n["inputs"].as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
            // (What an input follows is said from the root.)
            if let Some(path) = i.as_array_mut() {
                path.insert(0, "flake".into());
            }
        }
        if n["inputs"].is_null() && let Some(n) = n.as_object_mut() {
            n.remove("inputs");
        }
    }
    let (mut said, mut at) = (serde_json::json!({ "type": "github", "owner": "nami", "repo": "flake" }), pinned("flake", nar));
    if !dir.is_empty() {
        said["dir"] = dir.into();
        at["dir"] = dir.into();
    }
    lock["nodes"][&root]["original"] = said;
    lock["nodes"][&root]["locked"] = at;
    lock["nodes"]["nami-around"] = serde_json::json!({ "inputs": { "flake": root } });
    lock["root"] = "nami-around".into();
    Ok((lock.to_string(), root))
}

/// A pin of what nami supplies itself; nothing is downloaded from it.
fn pinned(repo: &str, nar: &[u8]) -> Value {
    serde_json::json!({ "type": "github", "owner": "nami", "repo": repo, "rev": "0".repeat(40), "narHash": nar_hash(nar), "lastModified": 0 })
}

/// The lock with stand-ins for these nodes, and what to put for each one's store path in answers.
fn stand_in(lock: &str, stand_ins: &BTreeMap<String, StandIn>) -> Result<(String, BTreeMap<String, Vec<u8>>, Vec<(String, String)>)> {
    let mut lock: Value = serde_json::from_str(lock)?;
    let (mut nars, mut paths) = (BTreeMap::new(), Vec::new());
    for (node, s) in stand_ins {
        // The inputs the flake has it take from elsewhere: it has to have those.
        let n = &mut lock["nodes"][node];
        let kept: serde_json::Map<String, Value> = n["inputs"].as_object().into_iter().flatten().filter(|(_, v)| v.is_array() && v[0].as_str() != Some(s.name.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        let inputs: String = kept.keys().map(|k| format!("inputs.{k:?}.url = \"github:nami/other\"; ")).collect();
        // (Its own store path: the name is in it.)
        let nar = folder_nar(&[("flake.nix", &format!("# {}\n{{ {inputs}{}", s.name, s.flake.trim_start().trim_start_matches('{')))]);
        let locked = pinned("stand-in", &nar);
        n["original"] = serde_json::json!({ "type": "github", "owner": "nami", "repo": "stand-in" });
        n["locked"] = locked;
        if let Some(n) = n.as_object_mut() {
            n.remove("inputs");
            if !kept.is_empty() {
                n.insert("inputs".into(), Value::Object(kept));
            }
        }
        if let Ok(p) = store_path(&nar) {
            paths.push((p, format!("/nix/store/{}-{}{}", "0".repeat(32), crate::import::NOT_FETCHED, s.name.replace(['/', ' '], "-"))));
        }
        nars.insert(node.clone(), nar);
    }
    prune(&mut lock);
    Ok((lock.to_string(), nars, paths))
}

/// Takes out what only a replaced input had: a lock with nodes nothing leads to is refused.
fn prune(lock: &mut Value) {
    let mut seen = std::collections::BTreeSet::new();
    let mut todo: Vec<String> = lock["root"].as_str().map(String::from).into_iter().collect();
    while let Some(n) = todo.pop() {
        todo.extend(lock["nodes"][&n]["inputs"].as_object().into_iter().flat_map(|m| m.values()).filter_map(Value::as_str).filter(|i| !seen.contains(*i)).map(String::from).collect::<Vec<_>>());
        seen.insert(n);
    }
    if let Some(nodes) = lock["nodes"].as_object_mut() {
        nodes.retain(|n, _| seen.contains(n));
    }
}

struct Pinned {
    urls: Vec<String>,
    hash: String,
    flat: bool,
}

/// A download by nixpkgs' fetchurl or fetchzip, by its store path.
fn download(d: &Value) -> Option<(String, Pinned)> {
    use jdix_store::identity::FixedOutput;
    let env = |k: &str| [&d["structuredAttrs"][k], &d["env"][k]].into_iter().find(|v| !v.is_null()).cloned().unwrap_or_default();
    let urls: Vec<String> = match env("urls") {
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
        Value::String(s) => s.split_whitespace().map(String::from).collect(),
        _ => env("url").as_str().map(String::from).into_iter().collect(),
    };
    let hash = d["outputs"]["out"]["hash"].as_str()?.to_string();
    let flat = d["outputs"]["out"]["method"] == "flat";
    let (digest, name) = (crate::flake_read::sha256(&hash)?, d["name"].as_str()?);
    let path = if flat { FixedOutput::flat(name, digest) } else { FixedOutput::nar(name, digest) }.ok()?.path;
    (!urls.is_empty()).then_some((path, Pinned { urls, hash, flat }))
}

fn store_path(nar: &[u8]) -> Result<String> {
    use sha2::Digest;
    jdix_store::identity::nar("source", sha2::Sha256::digest(nar).into(), &[]).map_err(|e| anyhow::anyhow!("{e:?}"))
}

impl Flake {
    /// A source as files, for nami to copy from.
    fn write(&self, name: &str, nar: &[u8]) -> Result<()> {
        let store = self.cache.join("nix/store");
        let at = store.join(name);
        if nar.len() > SOURCE || at.symlink_metadata().is_ok() {
            return Ok(());
        }
        std::fs::create_dir_all(&store)?;
        let part = store.join(format!(".{name}.{}", std::process::id()));
        crate::nar::unpack(&mut &*nar, &part)?;
        std::fs::rename(&part, &at)?;
        Ok(())
    }

    fn answer(&self, ask: &Ask) -> Result<Answers> {
        let (lock, nars, paths) = if ask.stand_ins.is_empty() { (self.lock.clone(), BTreeMap::new(), Vec::new()) } else { stand_in(&self.lock, &ask.stand_ins)? };
        let (nar, src) = (self.nar, &self.src);
        let tree = LargeSource::verify(nar, &nar_hash(nar))?;
        // Their names, as the flake has them: their pins aren't its flake.lock's.
        let replaced: Vec<String> = ask.stand_ins.values().map(|s| s.name.clone()).collect();
        let nodes: Value = serde_json::from_str(&lock)?;
        let has = |label: &str| nodes["nodes"].get(label).is_some();
        let mut archives = BTreeMap::new();
        for (label, (k, hash)) in &self.inputs {
            if !nars.contains_key(label) && has(label) {
                archives.insert(label.clone(), if only_file(k.nar).is_some() { LargeSource::verify_file(k.nar, hash)? } else { LargeSource::verify(k.nar, hash)? });
            }
        }
        for (label, nar) in &nars {
            archives.insert(label.clone(), LargeSource::verify(nar, &nar_hash(nar))?);
        }
        let by_label: BTreeMap<String, &LargeSource> = archives.iter().map(|(l, a)| (l.clone(), a)).collect();
        let unavailable: BTreeMap<String, String> = self.unavailable.iter().filter(|(l, _)| !nars.contains_key(*l) && has(l)).map(|(l, w)| (l.clone(), w.clone())).collect();
        if !ask.derivations.is_empty() || !ask.sources.is_empty() {
            let (around, root) = lock_around(&lock, nar, &self.dir)?;
            let list: String = ask.questions.iter().map(|q| format!("({q})\n")).collect();
            let query = if self.dir.is_empty() { String::new() } else { format!("?dir={}", self.dir) };
            // (A flake may say where its input takes its own inputs from.)
            let theirs: String = replaced.iter().map(|n| format!(" inputs.flake.inputs.{n:?}.url = \"github:nami/stand-in\";")).collect();
            let flake = format!("{{ inputs.flake.url = {:?};{theirs} outputs = {{ flake, ... }}: let outputs = flake.outputs; src = \"{src}\"; s = {}; in {{ packages.{}.default = derivation {{ name = \"answers\"; system = {:?}; builder = \"/bin/sh\"; answers = builtins.toJSON [\n{list}]; }}; }}; }}", format!("github:nami/flake{query}"), ask.with, self.system, self.system);
            let wrapped = folder_nar(&[("flake.lock", &around), ("flake.nix", &flake)]);
            let wrapper = LargeSource::verify(&wrapped, &nar_hash(&wrapped))?;
            let mut by_label = by_label.clone();
            by_label.insert(root, &tree);
            let mut options = SourceOptions::default();
            options.profile = ClosureProfile::Nixpkgs;
            options.archive = true;
            options.fetcher = Some(&self.sources);
            let mut inputs = AvailableInputs::new(&by_label, &unavailable);
            inputs.accept_replaced = true;
            let c = resolve_installable_with_available(&around, &wrapper, "", inputs, &self.system, Installable::Package("default"), options).map_err(|e| anyhow::anyhow!("{}", e.root()))?.closure;
            let all: BTreeMap<&str, &Value> = c.derivations.iter().map(|(p, d)| (crate::store::base_name(p), &d.json)).collect();
            let mut out = serde_json::Map::new();
            let mut todo: Vec<(String, usize)> = ask.derivations.iter().map(|d| (crate::store::base_name(d).to_string(), 0)).collect();
            while let Some((name, deep)) = todo.pop() {
                let Some(d) = all.get(name.as_str()).filter(|_| !out.contains_key(&name)) else { continue };
                if deep < 4 {
                    todo.extend(d["inputs"]["drvs"].as_object().into_iter().flat_map(|m| m.keys()).filter(|k| crate::import::is_file(k)).map(|k| (crate::store::base_name(k).to_string(), deep + 1)));
                }
                out.insert(name, (*d).clone());
            }
            let used = out.values().flat_map(|d| d["inputs"]["srcs"].as_array().into_iter().flatten()).filter_map(Value::as_str);
            let wanted: std::collections::BTreeSet<&str> = ask.sources.iter().map(String::as_str).chain(used).map(crate::store::base_name).collect();
            // What a derivation only downloads, and its file or folder is among them.
            let pinned: BTreeMap<String, Pinned> = all.values().filter_map(|d| download(d)).collect();
            let of_inputs: BTreeMap<String, &[u8]> = self.inputs.values().map(|(k, _)| k.nar).chain([nar]).filter_map(|n| Some((store_path(n).ok()?, n))).collect();
            for name in wanted {
                let path = format!("{}/{name}", crate::store::STORE_DIR);
                let nar: std::borrow::Cow<[u8]> = if let Some(n) = c.generated_sources.get(&path) {
                    n.as_slice().into()
                } else if let Some(t) = c.generated_texts.get(&path) {
                    crate::flake_read::file_nar(&t.contents).into()
                } else if let Some(n) = of_inputs.get(&path) {
                    (*n).into()
                } else if let Some(p) = pinned.get(&path) {
                    if self.cache.join("nix/store").join(name).symlink_metadata().is_ok() {
                        continue;
                    }
                    // (One that can't be had is listed as such.)
                    let Some(k) = p.urls.iter().filter(|u| u.starts_with("https://")).find_map(|u| self.sources.pinned(u, &p.hash, p.flat, SOURCE as u64).ok()) else { continue };
                    k.nar.into()
                } else {
                    continue;
                };
                self.write(name, &nar)?;
            }
            return Ok(vec![Ok(Value::Object(out))]);
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(ask.seconds);
        let one = |questions: &[(usize, &String)]| -> std::result::Result<Vec<Value>, (String, std::ops::Range<usize>)> {
            // Why, and which of the questions it's about.
            let every = questions.len().div_ceil(MARKS).max(1);
            let list: String = questions.iter().enumerate().map(|(i, (_, q))| if i % every == 0 && questions.len() > 1 { format!("(builtins.seq ({}) ({q}))\n", mark(i)) } else { format!("({q})\n") }).collect();
            let marks = Marks { sources: &self.sources, at: usize::MAX.into() };
            let run = || -> std::result::Result<Vec<Value>, String> {
            let apply = format!("outputs: let src = \"{}\"; s = {}; in builtins.toJSON [\n{list}]", src, ask.with);
            let mut options = SourceOptions::default();
            // (No configuration of NixOS fits the smaller limits.)
            options.profile = ClosureProfile::Nixpkgs;
            options.archive = true;
            options.fetcher = Some(&marks);
            options.overridden_inputs = &replaced;
            let mut request = AttributeRequest::new(Attribute::Outputs);
            request.apply = Some(&apply);
            request.output = jdix_nix_eval::Output::Json;
            let mut inputs = AvailableInputs::new(&by_label, &unavailable);
            inputs.accept_replaced = true;
            let got = evaluate_attribute_with_available(&lock, &tree, &self.dir, inputs, &self.system, request, options).map_err(|e| e.root().to_string())?;
            let text = got.value.to_json().map_err(|e| e.0.to_string())?;
            let mut text: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            for (from, to) in &paths {
                text = text.replace(from, to);
            }
            serde_json::from_str(&text).map_err(|e| e.to_string())
            };
            run().map_err(|why| match marks.at.into_inner() {
                usize::MAX => (why, 0..questions.len()),
                at => (why, at..(at + every).min(questions.len())),
            })
        };
        // (Last in, first out: a list's halves before the next list.)
        let all: Vec<(usize, &String)> = ask.questions.iter().enumerate().collect();
        let todo = Mutex::new((all.chunks(if ask.apart { 1 } else { all.len().max(1) }).map(<[_]>::to_vec).collect::<Vec<_>>(), 0usize));
        let done = Mutex::new((0..ask.questions.len()).map(|_| None).collect::<Vec<Option<std::result::Result<Value, String>>>>());
        std::thread::scope(|s| {
            for _ in 0..AT_ONCE {
                s.spawn(|| {
                    loop {
                        let some = {
                            let mut t = todo.lock().unwrap();
                            match t.0.pop() {
                                Some(some) => {
                                    t.1 += 1;
                                    some
                                }
                                None if t.1 == 0 => break,
                                None => {
                                    drop(t);
                                    std::thread::sleep(std::time::Duration::from_millis(20));
                                    continue;
                                }
                            }
                        };
                        let late = std::time::Instant::now() >= until;
                        let got = if some.is_empty() || late { Ok(Vec::new()) } else { one(&some) };
                        let mut t = todo.lock().unwrap();
                        match got {
                            Ok(values) => {
                                let mut d = done.lock().unwrap();
                                for ((i, _), v) in some.iter().zip(values) {
                                    d[*i] = Some(Ok(v));
                                }
                            }
                            Err((why, r)) if r.len() == 1 => {
                                done.lock().unwrap()[some[r.start].0] = Some(Err(why));
                                t.0.extend([some[r.end..].to_vec(), some[..r.start].to_vec()]);
                            }
                            // (No mark was reached: halves.)
                            Err((_, r)) if r.len() == some.len() => t.0.extend([some[r.len() / 2..].to_vec(), some[..r.len() / 2].to_vec()]),
                            Err((_, r)) => t.0.extend([some[r.end..].to_vec(), some[..r.start].to_vec(), some[r].to_vec()]),
                        }
                        t.1 -= 1;
                    }
                });
            }
        });
        Ok(done.into_inner().unwrap().into_iter().map(|a| a.unwrap_or_else(|| Err(crate::import::NO_TIME.into()))).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stand_in_in_the_lock() {
        let lock = serde_json::json!({ "version": 7, "root": "root", "nodes": {
            "root": { "inputs": { "far": "far_2", "nixpkgs": "nixpkgs" } },
            "far_2": { "inputs": { "nixpkgs": ["nixpkgs"], "none": [], "own": "own", "same": ["far", "own"] }, "locked": { "type": "git" }, "original": { "type": "git" } },
            "own": { "locked": {} },
            "nixpkgs": { "locked": {} },
        }}).to_string();
        let s = StandIn { name: "far".into(), flake: "{ outputs = _: { }; }".into() };
        let (new, nars, paths) = stand_in(&lock, &BTreeMap::from([("far_2".to_string(), s)])).unwrap();
        let new: Value = serde_json::from_str(&new).unwrap();
        // What the flake gives it stays, its own input goes.
        assert_eq!(new["nodes"]["far_2"]["inputs"], serde_json::json!({ "nixpkgs": ["nixpkgs"], "none": [] }));
        assert!(new["nodes"].get("own").is_none() && new["nodes"].get("nixpkgs").is_some());
        assert_eq!(new["nodes"]["far_2"]["locked"]["narHash"], nar_hash(&nars["far_2"]));
        let tree = LargeSource::verify(&nars["far_2"], &nar_hash(&nars["far_2"])).unwrap();
        assert_eq!(tree.file("flake.nix").unwrap(), b"# far\n{ inputs.\"nixpkgs\".url = \"github:nami/other\"; inputs.\"none\".url = \"github:nami/other\";  outputs = _: { }; }");
        assert!(paths[0].1.ends_with("nami-not-fetched-far"));
        let (around, root) = lock_around(&new.to_string(), &folder_nar(&[]), "sub").unwrap();
        let around: Value = serde_json::from_str(&around).unwrap();
        assert_eq!((root.as_str(), &around["nodes"]["far_2"]["inputs"]["nixpkgs"]), ("root", &serde_json::json!(["flake", "nixpkgs"])));
        assert_eq!(around["nodes"]["root"]["locked"]["dir"], "sub");
    }

    #[test]
    fn a_derivation_that_only_downloads() {
        let d = serde_json::json!({ "name": "hello.txt", "env": {}, "outputs": { "out": { "hash": "sha256-uU0nuZNNPgilLlLX2n2r+sSE7+N6U4DukIj3rOLvzek=", "method": "flat" } }, "structuredAttrs": { "urls": ["https://example.org/hello.txt"] } });
        let (path, p) = download(&d).unwrap();
        assert_eq!((path.as_str(), p.flat, p.urls.len()), (jdix_store::identity::flat("hello.txt", crate::flake_read::sha256(&p.hash).unwrap()).unwrap().as_str(), true, 1));
        assert!(download(&serde_json::json!({ "name": "x", "env": {}, "outputs": { "out": { "path": "x" } } })).is_none());
    }
}
