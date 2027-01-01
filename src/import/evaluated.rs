//! Reading a flake's NixOS or home-manager configuration by evaluating it (eval.nix, in the
//! process of `flake_ask`; there is no Nix in it): its own settings, in the shape they're written
//! in, so the same mappings read it however the flake is put together. The static reader is the
//! fallback. Store paths in values become what nami installs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::Value as J;

use super::generated::Generated;
use super::inputs::Inputs;
use super::tree;
use super::units::Module;
use super::{pname, Catalog, Kind, Reader, Tier};
use crate::nix::expr::{Thunk, Val};

pub(super) const EXPR: &str = include_str!("eval.nix");

/// One question took too long; and there's no time for any more.
/// In a person's home, where the files of a flake that others name go.
pub(super) const EXTRAS: &str = ".local/share/nami-import";

pub(crate) const TOO_LONG: &str = "it took too long";
pub(crate) const NO_TIME: &str = "there was no time left for it (NAMI_IMPORT_NIX_TIMEOUT, in seconds, gives more)";

/// How long it may take for one part of a configuration.
const PIECE: Duration = Duration::from_secs(240);
/// How the error starts when a flake has several configurations and nothing says which, or none
/// with the name asked for.
pub const WHICH: &str = "this flake has several configurations";
pub const NOT_THERE: &str = "this flake has no configuration called";

pub struct Evaluated {
    pub kind: Kind,
    /// The configuration it read (`nixosConfigurations.<name>`...), and the others.
    pub name: String,
    pub names: Vec<String>,
    pub config: Option<J>,
    pub home: Option<J>,
    pub home_user: String,
    pub home_users: Vec<String>,
    pub home_dir: Option<String>,
    /// The flake's copy in the store, which paths in it point into, and where that is on disk.
    pub src: String,
    pub root: PathBuf,
    /// For its home-manager files afterwards.
    pub asker: Asker,
    /// What the modules of the NixOS services it turns on make, by service.
    pub modules: BTreeMap<String, Result<Module, String>>,
    /// sops-nix's and agenix's secrets.
    pub secrets: Vec<J>,
    pub failed: Vec<(String, String)>,
    /// The derivations its values refer to.
    pub drvs: BTreeSet<String>,
}

/// Asks a configuration its questions, again when that helps: without an input that can't be had,
/// or without a file elsewhere on the computer.
pub struct Asker {
    inputs: Inputs,
    root: PathBuf,
    args: String,
    /// The evaluator, and what it has answered.
    asking: Option<crate::flake_ask::Asking>,
    known: BTreeMap<String, Result<J, String>>,
    /// A copy of the flake without what it takes from the computer itself, and what that is.
    copy: Option<PathBuf>,
    outside: Vec<String>,
    deadline: Instant,
}

impl Drop for Asker {
    fn drop(&mut self) {
        if let Some(c) = &self.copy {
            let _ = std::fs::remove_dir_all(c);
        }
    }
}

impl Asker {
    /// Questions that will be asked: together, they take about as long as one.
    pub fn ahead(&mut self, questions: Vec<String>) {
        self.answers(questions, false);
    }

    fn answers(&mut self, questions: Vec<String>, apart: bool) {
        let mut questions: Vec<String> = questions.into_iter().filter(|q| !self.known.contains_key(q)).collect();
        while !questions.is_empty() {
            let whole = |s: &mut Self, why: String| s.known.extend(questions.iter().map(|q| (q.clone(), Err(why.clone()))));
            if Instant::now() >= self.deadline {
                return whole(self, NO_TIME.into());
            }
            let asking = match &mut self.asking {
                Some(a) => a,
                None => {
                    let root = self.copy.as_deref().unwrap_or(&self.root);
                    match crate::flake_ask::Asking::start(root, self.inputs.dir(), crate::nix::expr::SYSTEM, self.deadline) {
                        Ok(a) => self.asking.insert(a),
                        Err(why) => return whole(self, why),
                    }
                }
            };
            let with = format!("({EXPR}) {}", with(&self.args, false));
            let until = self.deadline.min(Instant::now() + PIECE * 2);
            let (asked, before) = (questions.len(), Instant::now());
            let got = match asking.ask(&with, &questions, &self.inputs.stand_ins(), apart, until) {
                Ok(got) => got,
                Err(why) => {
                    self.asking = None;
                    return whole(self, why);
                }
            };
            // An input that's needed and can't be had, or a file of the computer's: again, with
            // something in its place.
            let whys: Vec<String> = got.iter().filter_map(|a| a.as_ref().err().cloned()).collect();
            if std::env::var_os("NAMI_IMPORT_DEBUG").is_some() {
                let mut often = BTreeMap::<String, usize>::new();
                whys.iter().for_each(|w| *often.entry(w.chars().take(160).collect()).or_default() += 1);
                crate::say!("asked {asked} in {:.1} s ({:.60}): {often:?}", before.elapsed().as_secs_f64(), questions[0]);
            }
            let gone = asking.unavailable.clone();
            let mut again = false;
            for why in &whys {
                again |= gone.iter().any(|(node, because)| self.inputs.missing(node, because, why, &self.root));
            }
            if !again {
                let what: BTreeSet<String> = whys.iter().collect::<BTreeSet<_>>().into_iter().flat_map(|w| super::inputs::impure(w, &self.root)).collect();
                for w in &what {
                    again |= self.without(w);
                }
                if again {
                    self.asking = None;
                }
            }
            let (mut rest, mut known) = (Vec::new(), Vec::new());
            for (q, a) in questions.into_iter().zip(got) {
                match a {
                    Err(_) if again => rest.push(q),
                    Err(why) if why.contains("import requires a relative path value") => known.push((q, Err("it imports a file made while it's evaluated".into()))),
                    Err(why) => known.push((q, Err(super::inputs::stand_in(&why).map_or(why.clone(), |input| format!("needs the input {input}, which couldn't be fetched"))))),
                    Ok(v) => known.push((q, Ok(v))),
                }
            }
            self.known.extend(known);
            questions = rest;
        }
    }

    /// The files these derivations, which answers so far refer to, write from text they carry
    /// (writeText, writeShellScript...), by their path, and those that such a file names in turn: a
    /// unit names its script, and the script its settings. The sources the answers name are then
    /// where `stored::real` finds them.
    fn texts(&mut self, drvs: &[String]) -> BTreeMap<String, String> {
        let names: BTreeSet<&str> = drvs.iter().map(String::as_str).collect();
        fn refers(v: &J, names: &BTreeSet<&str>) -> bool {
            let has = |k: &str| v[k].as_array().is_some_and(|l| l.iter().any(|d| d.as_str().is_some_and(|d| names.contains(d))));
            has("drvs") || has("refs") || v.as_array().is_some_and(|l| l.iter().any(|v| refers(v, names)))
        }
        let questions: Vec<String> = self.known.iter().filter(|(_, a)| a.as_ref().is_ok_and(|v| refers(v, &names))).map(|(q, _)| q.clone()).collect();
        let mut out = BTreeMap::new();
        // (A configuration's own source too: a wallpaper, a folder of settings.)
        let mut sources = BTreeSet::new();
        self.known.values().flatten().for_each(|v| store_paths(v, &mut sources));
        let sources: Vec<String> = sources.into_iter().filter(|s| !s.ends_with(".drv")).collect();
        let mut todo = vec![questions];
        while let Some(some) = todo.pop() {
            let Some(asking) = self.asking.as_mut().filter(|_| Instant::now() < self.deadline) else { break };
            match asking.derivations(&format!("({EXPR}) {}", with(&self.args, true)), &some, &self.inputs.stand_ins(), drvs, &sources, self.deadline.min(Instant::now() + PIECE * 2)) {
                Ok(j) => {
                    texts_in(&j, &mut out);
                }
                Err(why) => {
                    if std::env::var_os("NAMI_IMPORT_DEBUG").is_some() {
                        crate::say!("texts of {} answers: {why}", some.len());
                    }
                    if some.len() > 1 {
                        let (a, b) = some.split_at(some.len() / 2);
                        todo.extend([b.to_vec(), a.to_vec()]);
                    }
                }
            }
        }
        out
    }

    pub fn ask(&mut self, q: &str) -> Result<J, String> {
        self.answers(vec![q.to_string()], false);
        self.known.get(q).cloned().unwrap_or_else(|| Err("it wasn't read".into()))
    }

    /// Reads a copy of the flake without `what`, a file elsewhere on the computer.
    fn without(&mut self, what: &str) -> bool {
        if self.outside.len() > 30 || self.outside.iter().any(|o| o == what) {
            return false;
        }
        let dir = match &self.copy {
            Some(d) => d.clone(),
            None => {
                let d = super::stored::root().with_file_name(format!("import-flake-{}", std::process::id()));
                let copy = || -> anyhow::Result<()> {
                    std::fs::create_dir_all(&d)?;
                    for e in std::fs::read_dir(&self.root)?.flatten().filter(|e| e.file_name() != ".git") {
                        crate::home::copy_tree(&e.path(), &d.join(e.file_name()))?;
                    }
                    Ok(())
                };
                if copy().is_err() {
                    let _ = std::fs::remove_dir_all(&d);
                    return false;
                }
                self.copy = Some(d.clone());
                d
            }
        };
        self.outside.push(what.to_string());
        super::inputs::without_impure(&dir, what)
    }

    /// The inputs it went on without: name, address, why.
    pub fn gone(&self) -> Vec<(String, String, String)> {
        self.inputs.gone()
    }
}

/// The home-manager module a setting that isn't converted is of (`programs.bat`).
fn module(u: &super::Unconverted) -> Option<Vec<String>> {
    if u.why.contains("enable") {
        return None;
    }
    match u.what.split('.').collect::<Vec<_>>().as_slice() {
        [top @ ("programs" | "services" | "xdg"), name, ..] => Some(vec![top.to_string(), name.to_string()]),
        [top @ ("gtk" | "qt"), ..] => Some(vec![top.to_string()]),
        _ => None,
    }
}

fn owns(module: &[String]) -> String {
    format!("s.owned {}", tree::list(module))
}

/// The store paths a value names, without what's in them.
fn store_paths(v: &J, out: &mut BTreeSet<String>) {
    const STORE: &str = "/nix/store/";
    match v {
        J::String(s) => {
            for (i, _) in s.match_indices(STORE) {
                let base: String = s[i + STORE.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || "+-._?=".contains(*c)).collect();
                if base.as_bytes().get(32) == Some(&b'-') {
                    out.insert(format!("{STORE}{base}"));
                }
            }
        }
        J::Array(l) => l.iter().for_each(|v| store_paths(v, out)),
        J::Object(m) => m.values().for_each(|v| store_paths(v, out)),
        _ => {}
    }
}

/// What eval.nix is given. `refer`: answers are only text that refers to their derivations.
fn with(args: &str, refer: bool) -> String {
    format!("{{ flake = outputs // {{ inputs = {{ }}; sourceInfo = {{ outPath = src; }}; outPath = src; }}; refer = {refer}; {args} }}")
}

pub(super) fn nix_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace("${", "\\${").replace('\n', "\\n"))
}

/// The repo a flake is in and its folder there: files beside the folder are the flake's too.
pub(super) fn repo_of(flake_dir: &Path) -> (PathBuf, String) {
    let root = flake_dir.ancestors().find(|d| d.join(".git").exists()).unwrap_or(flake_dir);
    (root.to_path_buf(), flake_dir.strip_prefix(root).unwrap_or(Path::new("")).display().to_string())
}

/// Evaluate the flake in `flake_dir` for the file `to`. None: Nix isn't usable here, the flake has
/// no configuration (a dev shell's flake), or it failed altogether.
///
/// `host` and `who`: which configuration, and whose home-manager settings; else this computer's
/// name and $USER.
pub fn evaluate(flake_dir: &Path, to: Option<Tier>, host: Option<&str>, who: Option<&str>, deadline: Instant) -> Result<Option<Evaluated>, String> {
    let user = who.map(String::from).unwrap_or_else(|| std::env::var("USER").unwrap_or_default());
    let here = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string();
    let want = if to == Some(Tier::System) { "system" } else { "user" };
    let args = format!(
        "want = \"{want}\"; system = \"{}\"; user = {}; host = {}; name = {};",
        crate::nix::expr::SYSTEM,
        nix_string(&user),
        nix_string(&here),
        nix_string(host.unwrap_or_default())
    );
    let (root, dir) = repo_of(flake_dir);
    let inputs = Inputs::new(&root, &dir);
    let mut asker = Asker { asking: None, known: BTreeMap::new(), inputs, root: root.clone(), args, copy: None, outside: Vec::new(), deadline };
    asker.ahead(["s.which", "s.whole", "s.about", "s.hasRoots \"config\"", "s.homeDir"].map(String::from).to_vec());
    let which = asker.ask("s.which")?;
    let strs = |v: &J| v.as_array().into_iter().flatten().filter_map(J::as_str).map(String::from).collect::<Vec<_>>();
    let names = strs(&which["names"]);
    let kind = match which["kind"].as_str() {
        Some("nixos") => Kind::Nixos,
        Some("darwin") => Kind::Darwin,
        Some("home") => Kind::HomeManager,
        Some("missing") => return Err(format!("{NOT_THERE} {}: it has {}", host.unwrap_or_default(), names.join(", "))),
        _ => return Ok(None),
    };
    // Put together from what an input that's missing has (a list of modules, by computer): with
    // nothing in those, the rest can still be read.
    let mut whole = asker.ask("s.whole").and(Ok(()));
    if whole.as_ref().is_err_and(|why| why.contains("the input ") || why.contains("missing")) && asker.inputs.lenient() {
        asker.known.clear();
        whole = asker.ask("s.whole").and(Ok(()));
    }
    whole?;
    let about = asker.ask("s.about")?;
    let str = |k: &str| about[k].as_str().unwrap_or_default().to_string();
    let picked = str("name");
    let ours = picked == here || picked == user || picked.strip_prefix(user.as_str()).is_some_and(|r| r.starts_with('@'));
    if names.len() > 1 && host.is_none() && !ours {
        return Err(format!("{WHICH}, and none is named after this computer: {}", names.join(", ")));
    }
    let (home_user, home_users) = (str("homeUser"), strs(&about["homeUsers"]));
    if let Some(who) = who.filter(|w| to == Some(Tier::User) && !home_users.is_empty() && *w != home_user) {
        return Err(format!("{NOT_THERE} {who}: {picked} has {}'s home-manager settings", home_users.join(" and ")));
    }
    let mut failed = Vec::new();
    // For your own file, only what's yours of the computer's.
    let yours: Option<&[&str]> = (to == Some(Tier::User) && kind != Kind::HomeManager).then_some(&["programs", "systemd", "users", "homebrew", "launchd"]);
    let mut drvs = BTreeSet::new();
    let mut ask = |asker: &mut Asker, some: &[String]| {
        asker.ahead(some.to_vec());
        some.iter().map(|q| asker.ask(q).map(|v| value_of(v, &mut drvs))).collect()
    };
    let mut config = tree::tree("config", yours, &mut |q| ask(&mut asker, q), &mut failed)?;
    let mut home = (!home_user.is_empty() && to == Some(Tier::User)).then(|| tree::tree("home", None, &mut |q| ask(&mut asker, q), &mut failed).unwrap_or_else(|why| {
        failed.push(("home-manager".into(), why));
        J::Null
    }));
    let modules = if kind == Kind::Nixos && to != Some(Tier::User) { modules(&mut asker, &config) } else { BTreeMap::new() };
    causes(&mut asker, "config", &mut config);
    if let Some(h) = &mut home {
        causes(&mut asker, "home", h);
    }
    let home_dir = if home.is_some() || kind == Kind::HomeManager { asker.ask("s.homeDir").ok().and_then(|d| d.as_str().map(String::from)).filter(|d| !d.is_empty()) } else { None };
    let which = if to == Some(Tier::User) || kind == Kind::HomeManager { "home" } else { "config" };
    let secrets = match (which == "home" && kind != Kind::HomeManager && home.is_none()).then(Vec::new) {
        Some(none) => none,
        None => asker.ask(&format!("s.secrets \"{which}\"")).map(|j| j.as_array().cloned().unwrap_or_default()).unwrap_or_else(|why| {
            failed.push(("secrets".into(), why));
            Vec::new()
        }),
    };
    Ok(Some(Evaluated {
        kind,
        name: picked,
        names,
        config: Some(config).filter(|c| !c.is_null()),
        home: home.filter(|c| !c.is_null()),
        home_users,
        home_user,
        home_dir,
        src: str("src"),
        root,
        asker,
        modules,
        secrets,
        failed,
        drvs,
    }))
}

/// How many values that fail are asked for their error.
const CAUSES: usize = 60;

/// Puts why each value that failed did in its place.
fn causes(asker: &mut Asker, which: &str, tree: &mut J) {
    fn find(v: &J, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        let Some(m) = v.as_object() else { return };
        if m.contains_key("__failed") {
            out.push(at.clone());
            return;
        }
        for (k, v) in m {
            at.push(k.clone());
            find(v, at, out);
            at.pop();
        }
    }
    let mut failed = Vec::new();
    find(tree, &mut Vec::new(), &mut failed);
    let of = |path: &[String]| format!("s.cause \"{which}\" {}", tree::list(path));
    asker.answers(failed.iter().take(CAUSES).map(|p| of(p)).collect(), true);
    for path in failed.into_iter().take(CAUSES) {
        let why = asker.ask(&of(&path)).err().unwrap_or_else(|| "it doesn't evaluate".into());
        if let Some(v) = path.iter().try_fold(&mut *tree, |v, k| v.get_mut(k)) {
            *v = serde_json::json!({ "__unknown": why });
        }
    }
}

/// What eval.nix's `get` gave, as the value, its derivations noted.
fn value_of(v: J, drvs: &mut BTreeSet<String>) -> J {
    let Some(json) = v["json"].as_str() else { return v };
    drvs.extend(v["drvs"].as_array().into_iter().flatten().filter_map(J::as_str).map(String::from));
    serde_json::from_str(json).unwrap_or(J::Null)
}

/// What the modules of the services `config` turns on make of their settings (units.rs).
fn modules(asker: &mut Asker, config: &J) -> BTreeMap<String, Result<Module, String>> {
    let mut out = BTreeMap::new();
    // (Some have no `enable`: a job or an instance in them turns them on.)
    let on: Vec<&String> = config["services"].as_object().into_iter().flatten().filter(|(name, s)| s["enable"] != J::Bool(false) && !super::MAPPED_SERVICES.contains(&name.as_str()) && !super::DISTRO_SERVICES.contains(&name.as_str())).map(|(n, _)| n).collect();
    asker.ahead(on.iter().map(|n| format!("s.module {}", nix_string(n))).collect());
    for name in on {
        let m = asker.ask(&format!("s.module {}", nix_string(name))).map(|j| Module {
            off: j["off"] == J::Bool(true),
            made: j["made"].clone(),
            drvs: serde_json::from_value(j["drvs"].clone()).unwrap_or_default(),
            also: serde_json::from_value(j["also"].clone()).unwrap_or_default(),
        });
        out.insert(name.clone(), m);
    }
    out
}

pub struct Conv<'a> {
    pub catalog: Option<&'a Catalog<'a>>,
    /// Where the target file's packages are, which store paths become.
    pub profile: String,
    pub used: Vec<String>,
    /// Package -> how the values with its store paths name it now.
    pub refs: BTreeMap<String, BTreeSet<super::Ref>>,
    /// Store paths that are no package nami knows (generated by Nix).
    pub unknown: Vec<String>,
    /// The flake's store copy and directory: a path into the copy is the file in your repo.
    pub flake: Option<(String, String)>,
    /// Text files Nix would write (writeText...), by store path: read from their derivations,
    /// so they needn't be built.
    pub texts: BTreeMap<String, String>,
    /// Packages the flake changes: the patches it adds to nixpkgs', or what else is different.
    pub patched: BTreeMap<String, Vec<String>>,
    pub changed: BTreeMap<String, Vec<String>>,
    /// Packages the flake makes, and the file it does that in.
    pub built: BTreeMap<String, String>,
    /// Files only Nix has that values name, by the place nami puts them; and scripts, as packages.
    pub extras: BTreeMap<String, Generated>,
    pub scripts: BTreeMap<String, super::packages::Folder>,
    /// Home files that are programs.
    pub executable: BTreeSet<String>,
    /// Where `extras` go.
    place: String,
    depth: usize,
}

impl<'a> Conv<'a> {
    pub fn new(catalog: Option<&'a Catalog<'a>>, tier: Tier) -> Self {
        let profile = match tier {
            // A file goes from computer to computer: use the place every one has.
            Tier::System => format!("/{}/profiles/default", crate::migrate::VAR),
            _ => format!("{}/.local/state/nami/profile", std::env::var("HOME").unwrap_or_default()),
        };
        let place = match tier {
            Tier::System => "/etc/nami-import".to_string(),
            _ => format!("{}/{EXTRAS}", std::env::var("HOME").unwrap_or_default()),
        };
        Conv { catalog, profile, used: Vec::new(), refs: BTreeMap::new(), unknown: Vec::new(), flake: None, texts: BTreeMap::new(), patched: BTreeMap::new(), changed: BTreeMap::new(), built: BTreeMap::new(), extras: BTreeMap::new(), scripts: BTreeMap::new(), executable: BTreeSet::new(), place, depth: 0 }
    }

    /// The package a store path (`out`), or one called so, is.
    fn attr(&self, name: &str, pn: &str, out: &str) -> Option<String> {
        // Something that only looks like a package: an environment of several, or a file with a name
        // and no version, which only a package of exactly that name is.
        if name.ends_with("-env") || name == "source" || name == "empty-directory" {
            return None;
        }
        let file = pn.is_empty() && pname(name) == name;
        let pn = if pn.is_empty() { pname(name) } else { pn };
        if file && let Some(c) = self.catalog {
            return c.paths.get(out).map(|a| a.to_string()).or_else(|| c.versionless(pn).then(|| pn.to_string()));
        }
        match self.catalog {
            None => (!pn.is_empty()).then(|| pn.to_string()),
            Some(c) => c.paths.get(out).map(|a| a.to_string()).or_else(|| c.has(pn).then(|| pn.to_string())).or_else(|| c.attr_for_pname(pn)),
        }
    }

    pub fn val(&mut self, j: &J, path: &mut Vec<String>) -> Val {
        match j {
            J::Null => Val::Null,
            J::Bool(b) => Val::Bool(*b),
            J::Number(n) => n.as_i64().map(Val::Int).unwrap_or_else(|| Val::Float(n.as_f64().unwrap_or(0.0))),
            J::String(s) => {
                let shell = path.first().is_some_and(|p| p == "programs") && path.get(1).is_some_and(|p| matches!(p.as_str(), "zsh" | "bash" | "fish"));
                self.string(s, shell)
            }
            J::Array(items) => Val::List(Rc::new(items.iter().map(|i| Thunk::val(self.val(i, path))).collect())),
            J::Object(m) => {
                if let Some(p) = m.get("__pkg") {
                    let get = |k: &str| p[k].as_str().unwrap_or_default();
                    // Not in the catalog: by its name, which the catalog check lists.
                    let fallback = if get("pname").is_empty() { pname(get("name")).to_string() } else { get("pname").to_string() };
                    if let (Some(file), Some(text)) = (p["script"].as_str(), p["text"].as_str()) {
                        return self.script(file, text);
                    }
                    let attr = self.attr(get("name"), get("pname"), "").unwrap_or(fallback);
                    let list = |k: &str| serde_json::from_value::<Vec<String>>(p[k].clone()).unwrap_or_default();
                    if let Some(at) = p["at"].as_str() {
                        let at = self.repo_file(at);
                        self.built.insert(attr.clone(), at.rsplit_once(':').map_or(at.as_str(), |(f, _)| f).to_string());
                    } else if !list("changed").is_empty() {
                        self.changed.insert(attr.clone(), list("changed"));
                    } else if !list("patches").is_empty() {
                        self.patched.insert(attr.clone(), list("patches"));
                    }
                    return Val::Pkg(attr);
                }
                if let Some(p) = m.get("__path").and_then(J::as_str) {
                    return Val::Path(PathBuf::from(self.in_repo(p).unwrap_or_else(|| p.to_string())));
                }
                if m.contains_key("__failed") {
                    return Val::Unknown("it doesn't evaluate".into());
                }
                if let Some(u) = m.get("__unknown") {
                    return Val::Unknown(u.as_str().unwrap_or("not readable").to_string());
                }
                let mut out = BTreeMap::new();
                for (k, v) in m {
                    path.push(k.clone());
                    out.insert(k.clone(), Thunk::val(self.val(v, path)));
                    path.pop();
                }
                Val::Attrs(Rc::new(out))
            }
        }
    }

    /// A package's file as its place in the profile, for a link: a program by its path too.
    pub fn in_profile(&mut self, path: &str) -> Option<String> {
        let (base, inner) = path.strip_prefix("/nix/store/")?.split_once('/')?;
        let attr = self.attr(base.get(33..)?, "", &format!("/nix/store/{base}"))?;
        self.used.push(attr);
        Some(format!("{}/{inner}", self.profile))
    }

    /// What only Nix has of the last value that wasn't exact, by name.
    pub fn missing(&self) -> &str {
        let Some(last) = self.unknown.last() else { return "something" };
        super::inputs::stand_in(last).map_or_else(|| last.rsplit('/').next().and_then(|b| b.get(33..)).unwrap_or(last), |i| i)
    }

    /// A file of the flake's own, or one it writes from text, as a file nami puts in a place of its
    /// own (`extras`) or a package (`scripts`): what a value then says instead.
    pub fn own(&mut self, path: &str) -> Option<String> {
        if self.depth > 5 {
            return None;
        }
        let name = |p: &str| {
            let last = p.rsplit('/').next().unwrap_or(p);
            let last = if p.matches('/').count() == 3 { last.get(33..).unwrap_or(last) } else { last };
            last.trim_start_matches("hm_").trim_start_matches('.').to_string()
        };
        if let Some(disk) = self.in_repo(path).map(PathBuf::from).filter(|p| p.exists()) {
            let place = format!("{}/{}", self.place, name(path));
            // (Not the whole repo, for a value that names the flake itself.)
            let file = if disk.join(".git").exists() || disk.join("flake.nix").exists() { None } else { super::generated::copied(&disk, &disk) }?;
            return self.extra(place, file);
        }
        let Some(text) = self.texts.get(path).cloned() else {
            // In Nix's store already: a file next to a module, or one something else needed. (A
            // package is one with a version, and nami's to install.)
            let base = path.split('/').nth(3)?.get(33..)?;
            let disk = super::stored::real(Path::new(path));
            if pname(base) != base || !disk.exists() {
                return None;
            }
            let name = if base == "source" && path.matches('/').count() == 3 { format!("source-{}", path.get(11..17)?) } else { name(path) };
            let file = super::generated::copied(&super::stored::canonical(Path::new(path)), &disk)?;
            return self.extra(format!("{}/{name}", self.place), file);
        };
        self.depth += 1;
        let done = if text.starts_with("#!") { self.own_script(path, &name(path), &text) } else {
            match self.string(&text, false) {
                Val::Str(t, true) => {
                    let place = format!("{}/{}", self.place, name(path));
                    self.extra(place, Generated::Text(t))
                }
                _ => None,
            }
        };
        self.depth -= 1;
        done
    }

    fn extra(&mut self, place: String, file: Generated) -> Option<String> {
        match self.extras.get(&place) {
            // Two of one name: which is which can't be said.
            Some(have) if *have != file => return None,
            Some(_) => {}
            None => {
                self.extras.insert(place.clone(), file);
            }
        }
        Some(place)
    }

    fn own_script(&mut self, path: &str, name: &str, text: &str) -> Option<String> {
        let text = super::packages::script_text(self, text)?;
        let folder = super::packages::script(name, &text)?;
        if self.scripts.get(name).is_some_and(|f| *f != folder) || self.attr(name, "", "").is_some() {
            return None;
        }
        self.scripts.insert(name.to_string(), folder);
        Some(if path.contains("/bin/") { name.to_string() } else { format!("{}/bin/{name}", self.profile) })
    }

    /// A script Nix writes: its own text, with the packages it runs.
    fn script(&mut self, name: &str, text: &str) -> Val {
        let before = std::mem::take(&mut self.used);
        // (One that runs a program of its own name would run itself.)
        let refs = std::mem::take(&mut self.refs);
        let own = super::packages::script_text(self, text).filter(|_| !self.refs.values().flatten().any(|r| *r == super::Ref::Command(name.into())));
        for (p, r) in std::mem::replace(&mut self.refs, refs) {
            self.refs.entry(p).or_default().extend(r);
        }
        let runs = std::mem::replace(&mut self.used, before);
        let inputs = runs.into_iter().filter(|p| !super::BASICS.contains(&p.as_str())).map(|p| Thunk::val(Val::Pkg(p))).collect();
        Val::Script { name: name.into(), exact: own.is_some(), text: own.unwrap_or_default(), inputs }
    }

    /// A path in the flake's copy, from the flake's folder.
    fn repo_file(&self, p: &str) -> String {
        let src = self.flake.as_ref().map(|(src, _)| format!("{src}/")).unwrap_or_default();
        p.strip_prefix(&src).unwrap_or(p).to_string()
    }

    fn in_repo(&self, p: &str) -> Option<String> {
        let (src, dir) = self.flake.as_ref()?;
        let rest = p.strip_prefix(src.as_str())?;
        (rest.is_empty() || rest.starts_with('/')).then(|| format!("{dir}{rest}"))
    }

    /// Text with store paths in it, as they'll be once nami installs the packages. Exact unless
    /// one is something only Nix makes.
    fn string(&mut self, s: &str, shell: bool) -> Val {
        const STORE: &str = "/nix/store/";
        if !s.contains(STORE) {
            return Val::Str(s.to_string(), true);
        }
        if let Some(p) = self.in_repo(s).filter(|p| !p.contains(char::is_whitespace) || Path::new(p).exists()) {
            return Val::Path(PathBuf::from(p));
        }
        let (mut out, mut rest, mut exact) = (String::new(), s, true);
        while let Some(i) = rest.find(STORE) {
            out += &rest[..i];
            let after = &rest[i + STORE.len()..];
            let end = after.find(|c: char| c.is_whitespace() || "\"'`;:,)(|&<>$".contains(c)).unwrap_or(after.len());
            let full = &after[..end];
            let (base, inner) = full.split_once('/').unwrap_or((full, ""));
            // (A pattern in a script, `/nix/store/[0-9a-z]{32}-`, is no path.)
            if base.contains(['[', ']', '{', '}', '*', '\\', '^']) {
                out += &format!("{STORE}{full}");
                rest = &after[end..];
                continue;
            }
            let name = if base.len() > 33 && base.as_bytes()[32] == b'-' { &base[33..] } else { base };
            match self.attr(name, "", &format!("{STORE}{base}")) {
                Some(attr) => {
                    let now = match (shell, inner.split_once('/')) {
                        (true, Some(("share", p))) => super::Ref::Path(format!("\"$(nami_share {p})\"")),
                        (_, Some(("bin", cmd))) if !cmd.contains('/') => super::Ref::Command(cmd.to_string()),
                        _ if inner.is_empty() => super::Ref::Path(self.profile.clone()),
                        _ => super::Ref::Path(format!("{}/{inner}", self.profile)),
                    };
                    out += now.text();
                    self.refs.entry(attr.clone()).or_default().insert(now);
                    if !self.used.contains(&attr) {
                        self.used.push(attr);
                    }
                }
                None => match self.own(&format!("{STORE}{full}")) {
                    Some(place) => out += &place,
                    None => {
                        exact = false;
                        self.unknown.push(format!("{STORE}{base}"));
                        out += &format!("{STORE}{full}");
                    }
                },
            }
            rest = &after[end..];
        }
        out += rest;
        Val::Str(out, exact)
    }
}

/// The files home-manager writes for what `e` read, for what the mappings don't cover, each on its
/// own: one that doesn't evaluate costs only itself.
pub fn home_files(e: &mut Evaluated) -> Result<HomeFiles, String> {
    use super::generated::Item;
    use super::stored::{canonical, real};
    let names: Vec<String> = serde_json::from_value(e.asker.ask("s.files")?).unwrap_or_default();
    let mut items = BTreeMap::new();
    let mut files: Vec<J> = Vec::new();
    let of = |n: &String| format!("s.file {}", nix_string(n));
    e.asker.ahead(names.iter().map(of).collect());
    for n in &names {
        match e.asker.ask(&of(n)) {
            Ok(f) if f["target"].is_string() => files.push(f),
            Ok(_) => {}
            Err(why) => {
                items.insert(in_home(n), Item::Missing(why));
            }
        }
    }
    let strs = |v: &J| v.as_array().into_iter().flatten().filter_map(J::as_str).map(String::from).collect::<Vec<_>>();
    let all: BTreeSet<String> = files.iter().flat_map(|f| strs(&f["drvs"]).into_iter().chain(strs(&f["refs"]))).collect();
    let texts = e.asker.texts(&all.iter().cloned().collect::<Vec<_>>());

    // The rest is a package's, which comes with the package nami installs, or what only a build
    // makes: an import runs none.
    let tops: BTreeSet<String> = files.iter().filter(|f| !f["text"].is_string()).filter_map(|f| f["source"].as_str()).filter(|s| !texts.contains_key(*s) && !real(Path::new(s)).exists()).map(|s| s.split('/').take(4).collect::<Vec<_>>().join("/")).collect();
    let fetched = super::stored::in_a_cache(&tops);

    let mut executable = BTreeSet::new();
    for f in files {
        // zsh's files are at `${dotDir}/.zshrc`, `./.zshrc` without one.
        let rel = plain_path(f["target"].as_str().unwrap_or_default());
        let src = f["source"].as_str().unwrap_or_default();
        // (Unless it says so, a file is what its source is: writeShellScript's is a program.)
        if f["executable"].as_bool().unwrap_or_else(|| texts.get(src).is_some_and(|t| t.starts_with("#!"))) {
            executable.insert(rel.clone());
        }
        if let Some(t) = f["text"].as_str() {
            items.insert(rel, Item::File(t.as_bytes().to_vec()));
            continue;
        }
        if let Some(t) = texts.get(src) {
            items.insert(rel, Item::File(t.as_bytes().to_vec()));
            continue;
        }
        let top: String = src.split('/').take(4).collect::<Vec<_>>().join("/");
        if fetched.contains(&top) {
            items.insert(rel, Item::Package(PathBuf::from(src)));
            continue;
        }
        let p = Path::new(src);
        match std::fs::metadata(real(p)) {
            Ok(m) if m.is_dir() => {
                items.insert(rel, Item::Dir(canonical(p)));
            }
            Ok(_) => {
                if let Ok(b) = std::fs::read(real(p)) {
                    items.insert(rel, Item::File(b));
                }
            }
            Err(_) => {
                let why = match super::inputs::stand_in(src) {
                    Some(input) => format!("needs the input {input}, which couldn't be fetched"),
                    None => "it's made by a build, which an import doesn't run".into(),
                };
                items.insert(rel, Item::Missing(why));
            }
        }
    }
    Ok(HomeFiles { items, texts, executable })
}

/// A path without its `.` and `..` (`a/../b`).
fn plain_path(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." { out.pop(); } else { out.push(part); }
    }
    out.join("/")
}

/// A home.file's name as its place in ~: home-manager's xdg.configFile gives the whole path.
fn in_home(name: &str) -> String {
    let rest = ["/home/", "/Users/"].iter().find_map(|h| name.strip_prefix(h)).and_then(|r| r.split_once('/')).map(|(_, r)| r);
    plain_path(rest.unwrap_or(name))
}

pub struct HomeFiles {
    pub items: BTreeMap<String, super::generated::Item>,
    pub executable: BTreeSet<String>,
    pub texts: BTreeMap<String, String>,
}

/// Whether a derivation is of a file, not a package: it has no version in its name.
pub(crate) fn is_file(drv: &str) -> bool {
    let name = drv.rsplit('/').next().and_then(|b| b.get(33..)).unwrap_or_default().trim_end_matches(".drv");
    pname(name) == name && !["stdenv-linux", "stdenv-darwin", "stdenv-linux-no-cc", "stdenvNoCC-linux", "source"].contains(&name)
}

/// The file nixpkgs' pkgs.formats makes of `value`, when the command is only that.
fn settings_text(cmd: &str, value: &J) -> Option<String> {
    // (Where the command writes the value itself, it's JSON already.)
    let written = value.as_str().filter(|_| cmd.contains(r#""%s" "$value""#)).and_then(|v| serde_json::from_str::<J>(v).ok());
    let value = written.as_ref().unwrap_or(value);
    // (Newer: the value through a file in $TMPDIR first.)
    let mut lines = cmd.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("valuePath=") && *l != r#"printf "%s" "$value" > "$valuePath""#);
    let (line, None) = (lines.next()?, lines.next()) else { return None };
    if line.matches('>').count() > 1 || line.contains('|') || line.contains(';') || line.contains("&&") {
        return None;
    }
    let starts = |words: &[&str]| words.iter().any(|w| line.starts_with(w));
    let rel = if starts(&["json2x toml ", "json2toml "]) {
        "x.toml"
    } else if starts(&["json2x yaml ", "json2yaml ", "remarshal -if json -of yaml ", "remarshal --from json --to yaml"]) {
        "x.yaml"
    } else if starts(&["jq . ", "jq .value "]) {
        "x.json"
    } else {
        return None;
    };
    crate::home::render(rel, &serde_yaml::to_value(value).ok()?).ok()
}

/// home-manager's mimeapps.list, which its command says entry by entry. A pattern (`image/*`)
/// takes the list of types the build reads.
fn mime_text(cmd: &str) -> Option<String> {
    if !cmd.starts_with("generateMimeItem() {") {
        return None;
    }
    let (mut out, mut now) = (String::new(), None::<(String, BTreeMap<String, String>)>);
    let mut put = |now: Option<(String, BTreeMap<String, String>)>| {
        let Some((head, entries)) = now else { return };
        let mut lines: Vec<String> = entries.iter().map(|(m, a)| format!("{m}={a}")).collect();
        lines.sort();
        out += &format!("{}{head}\n{}", if out.is_empty() { "" } else { "\n" }, lines.iter().map(|l| format!("{l}\n")).collect::<String>());
    };
    let mut entries = BTreeMap::new();
    for line in cmd.lines() {
        if let Some(rest) = line.strip_prefix("generateMimeItem ") {
            let words = crate::launchd::split_words(rest).ok().filter(|w| w.len() == 2 && !w[0].contains('*'))?;
            entries.insert(words[0].clone(), words[1].clone());
        } else if line.starts_with("declare -A entries=()") {
            entries = BTreeMap::new();
        } else if let Some(head) = line.strip_prefix("printf '%s\\n' '[").and_then(|l| l.strip_suffix("]' >> \"$out\"")) {
            now = Some((format!("[{head}]"), std::mem::take(&mut entries)));
        } else if line.starts_with("done | sort >> \"$out\"") {
            put(now.take());
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Puts the texts in `out`, and gives the derivations of files they're made with.
fn texts_in(j: &J, out: &mut BTreeMap<String, String>) -> BTreeSet<String> {
    let mut more = BTreeSet::new();
    {
        // Newer Nix: { derivations: {...}, version }.
        let all = j.get("derivations").and_then(J::as_object).or_else(|| j.as_object());
        for d in all.into_iter().flat_map(|m| m.values()) {
            let env = &d["env"];
            // Structured attributes keep them in one JSON document.
            let structured = d.get("structuredAttrs").cloned().or_else(|| env["__json"].as_str().and_then(|s| serde_json::from_str(s).ok()));
            let get = |k: &str| structured.as_ref().and_then(|s| s[k].as_str().map(String::from)).or_else(|| env[k].as_str().map(String::from));
            let Some(cmd) = get("buildCommand") else { continue };
            let text = match get("text") {
                Some(t) if cmd.contains("$out$destination") || cmd.contains("${out}${destination}") => t,
                Some(_) => continue,
                None => {
                    let value = structured.as_ref().and_then(|s| s.get("value").cloned()).or_else(|| env["value"].as_str().and_then(|v| serde_json::from_str(v).ok()));
                    let Some(t) = value.and_then(|v| settings_text(&cmd, &v)).or_else(|| mime_text(&cmd)) else { continue };
                    t
                }
            };
            let store_out = env["out"].as_str().map(String::from).or_else(|| d["outputs"]["out"]["path"].as_str().map(|p| if p.starts_with('/') { p.to_string() } else { format!("/nix/store/{p}") }));
            if let Some(o) = store_out {
                out.insert(format!("{o}{}", get("destination").unwrap_or_default()), text);
                // (Newer: { inputs: { drvs } }, by name; older: inputDrvs, by path.)
                let inputs = d["inputs"]["drvs"].as_object().or_else(|| d["inputDrvs"].as_object());
                more.extend(inputs.into_iter().flat_map(|m| m.keys()).filter(|k| is_file(k)).map(|k| if k.starts_with('/') { k.clone() } else { format!("/nix/store/{k}") }));
            }
        }
    }
    more
}

impl Reader {
    /// What an option comes to is in the files and units its module writes, `made`: with those
    /// converted, or listed themselves, the option needn't be.
    fn only_files_say(&mut self, e: &mut Evaluated, made: &BTreeSet<String>) {
        let handled = |r: &Self, rel: &str| {
            let said = format!("~/{rel}");
            let service = rel.strip_prefix(".config/systemd/user/").and_then(|u| u.strip_suffix(".service"));
            // (One that isn't made is switched off.)
            !made.contains(rel) || super::generated::covered(&r.found, r.shells.has("fish"), rel) || (r.found.generated.contains_key(rel) || service.is_some_and(|s| r.found.user_services.contains_key(s)) || r.found.unconverted.iter().any(|u| u.what == said))
        };
        // A file, or unit, by its own option.
        let unquote = |s: &str| s.strip_prefix('"').and_then(|s| s.split_once('"')).map(|(n, _)| n.to_string());
        let file = |what: &str| -> Option<String> {
            let at = |option: &str, root: &str| what.strip_prefix(option).and_then(unquote).map(|n| format!("{root}{}", in_home(&n)));
            at("home.file.", "").or_else(|| at("xdg.configFile.", ".config/")).or_else(|| at("xdg.dataFile.", ".local/share/"))
                .or_else(|| what.strip_prefix("systemd.user.services.").map(|n| format!(".config/systemd/user/{n}.service")))
        };
        e.asker.ahead(self.found.unconverted.iter().filter(|u| file(&u.what).is_none()).filter_map(module).map(|m| owns(&m)).collect::<BTreeSet<_>>().into_iter().collect());
        let mut owned: BTreeMap<String, bool> = BTreeMap::new();
        let mut kept = Vec::new();
        for u in self.found.unconverted.clone() {
            if let Some(rel) = file(&u.what) {
                if !handled(self, &rel) {
                    kept.push(u);
                }
                continue;
            }
            let Some(module) = module(&u) else {
                kept.push(u);
                continue;
            };
            let key = module.join(".");
            if !owned.contains_key(&key) {
                let files = e.asker.ask(&owns(&module)).unwrap_or_default();
                let files: Vec<String> = files.as_array().into_iter().flatten().filter_map(|f| Some(format!("{}{}", f["root"].as_str()?, in_home(f["name"].as_str()?)))).collect();
                owned.insert(key.clone(), files.iter().any(|f| made.contains(f)) && files.iter().all(|f| handled(self, f)));
            }
            if !owned[&key] {
                kept.push(u);
            }
        }
        self.found.unconverted = kept;
    }

    /// The packages listed that the flake makes or changes itself.
    fn own_packages(&mut self, conv: &Conv) {
        let listed = |r: &Self, p: &str| r.found.packages.iter().any(|(a, _)| a == p);
        for (p, at) in &conv.built {
            if !listed(self, p) {
                continue;
            }
            if conv.catalog.is_none_or(|c| c.resolve(p).is_some()) {
                self.found.skip(format!("{p} ({at})"), "made in the flake, and the catalog's of that name is listed: a package file can build yours");
            } else {
                self.found.packages.retain(|(a, _)| a != p);
                self.found.skip(format!("{p} ({at})"), "made in the flake: a package file can build it");
            }
        }
        for (p, what) in &conv.changed {
            if listed(self, p) {
                self.found.skip(format!("{p} ({})", what.join(" ")), "changed in the flake, and the catalog's own is listed: a package file with `extends` can change it");
            }
        }
        for (p, patches) in &conv.patched {
            if !listed(self, p) {
                continue;
            }
            let files: Option<Vec<String>> = patches.iter().map(|f| conv.in_repo(f)).collect();
            match files.and_then(|f| super::packages::patched(p, &f)) {
                Some(f) => {
                    self.found.packages.retain(|(a, _)| a != p);
                    self.found.folder(f);
                }
                None => self.found.skip(p, "patched in the flake with files Nix fetches, and the catalog's own is listed: a package file with `extends` and `patches` can add them"),
            }
        }
    }

    /// Each secret, where it goes, what reads it there, and how to have it in nami: nothing is
    /// decrypted here.
    fn secrets(&mut self, secrets: &[J], conv: &Conv, tier: Tier) {
        for s in secrets {
            let get = |k: &str| s[k].as_str().filter(|v| !v.is_empty());
            let (kind, name, path) = (get("kind").unwrap_or_default(), get("name").unwrap_or_default(), get("path").unwrap_or_default());
            let from = get("from").map(|f| match super::inputs::stand_in(f) {
                Some(input) => format!("{} in the input {input}", f.rsplit_once('/').map_or(f, |(_, n)| n)),
                None => conv.repo_file(f),
            });
            let mut why = match from {
                Some(f) => format!("from {f} to {path}"),
                None => format!("to {path}"),
            };
            let readers = self.reads(path);
            if !readers.is_empty() {
                why += &format!(", read by {}", readers.join(", "));
            }
            let own: Vec<String> = ["owner", "mode"].iter().filter_map(|k| get(k).filter(|v| *v != "root" && *v != "0" && *v != "0400").map(|v| format!("{k} {v}"))).collect();
            if !own.is_empty() {
                why += &format!(" ({})", own.join(", "));
            }
            self.found.skip(format!("{kind}.secrets.{name}"), why);
        }
        if !secrets.is_empty() {
            let place = if tier == Tier::User { "user.nami: `<path> { content secret \"...\" }` under `files`" } else { "system.nami on namiOS: `<path> { content secret \"...\" }` under `files`; on another distribution, a file only root can read" };
            let tools: BTreeSet<&str> = secrets.iter().filter_map(|s| s["kind"].as_str()).map(|k| if k == "age" { "`agenix -d <file>`" } else { "`sops -d <file>`" }).collect();
            self.found.warn(format!("{} secrets are listed, not read. To move one: {} shows it; put it in {place}, then run `nami secret seal`", secrets.len(), tools.into_iter().collect::<Vec<_>>().join(" or ")));
        }
    }

    /// The services and files that name `path`.
    fn reads(&self, path: &str) -> Vec<String> {
        if path.is_empty() {
            return Vec::new();
        }
        let names = |v: &serde_yaml::Value| serde_yaml::to_string(v).unwrap_or_default().contains(path);
        let f = &self.found;
        let services = f.services.iter().chain(&f.user_services).filter(|(_, v)| names(v)).map(|(n, _)| format!("the service {n}"));
        let files = f.etc_files.iter().filter(|(_, v)| names(v)).map(|(n, _)| n.clone());
        let home = f.files.iter().filter(|(_, v)| names(v)).map(|(n, _)| format!("~/{n}"));
        services.chain(files).chain(home).collect()
    }

    fn service_modules(&mut self, e: &Evaluated, conv: &mut Conv) {
        // Again for one that needs another: the order they're in is only their names'.
        let mut todo: Vec<&String> = e.modules.keys().collect();
        loop {
            let mut failed = Vec::new();
            let before = todo.len();
            for name in todo {
                let done = e.modules[name].clone().and_then(|m| self.service_module(name, &m, conv));
                if let Err(why) = done {
                    failed.push((name, why));
                }
            }
            if failed.is_empty() {
                return;
            }
            if failed.len() == before {
                for (name, why) in failed {
                    self.found.skip(format!("services.{name}"), why);
                }
                self.found.warn("a NixOS service that isn't converted can be a service of your own in system.nami (`run`, `user`, `files`), or the distribution's package");
                return;
            }
            todo = failed.into_iter().map(|(n, _)| n).collect();
        }
    }

    pub fn read_evaluated(&mut self, e: &mut Evaluated, catalog: Option<&Catalog>, tier: Tier, file: &Path) -> Kind {
        let mut conv = Conv::new(catalog, tier);
        if !e.src.is_empty() {
            conv.flake = Some((e.src.clone(), e.root.display().to_string()));
        }
        // The text files its values name (a package's derivation has none, and a version).
        let drvs: Vec<String> = e.modules.values().flatten().flat_map(|m| &m.drvs).chain(&e.drvs).filter(|d| is_file(d)).cloned().collect::<BTreeSet<_>>().into_iter().collect();
        conv.texts = e.asker.texts(&drvs);
        let mut path = Vec::new();
        let config = e.config.as_ref().map(|c| conv.val(c, &mut path));
        let home = e.home.as_ref().map(|h| conv.val(h, &mut path));
        self.evaluated = true;
        if e.home_dir.is_some() {
            self.ev.home_dir = e.home_dir.clone();
        }
        self.modules = e.modules.keys().cloned().collect();
        self.module_units = e.modules.values().flatten().filter_map(|m| m.made["units"].as_object()).flat_map(|u| u.keys().cloned()).collect();
        if let Some(c) = config {
            self.module(c, e.kind, 0);
        }
        self.service_modules(e, &mut conv);
        if let Some(h) = home {
            self.module(h, Kind::HomeManager, 0);
        } else if tier != Tier::User {
            for who in &e.home_users {
                let flake = file.parent().unwrap_or(file).display();
                self.found.skip(format!("home-manager.users.{who}"), format!("{who}'s own: `nami import {flake} --host {} --user {who} --to user` puts it in their user.nami", e.name));
            }
        }
        if e.kind != Kind::HomeManager && tier == Tier::User && e.home_user.is_empty() && !e.home_users.is_empty() {
            self.found.skip("home-manager.users", format!("several people's ({}); none is you ($USER): --user says which to import", e.home_users.join(", ")));
        }
        for p in std::mem::take(&mut conv.used) {
            self.found.package(&p, "a store path in a setting");
        }
        if tier == Tier::User && (e.kind == Kind::HomeManager || !e.home_user.is_empty()) {
            match home_files(e) {
                Ok(hf) => {
                    conv.texts.extend(hf.texts);
                    conv.executable = hf.executable;
                    let made: BTreeSet<String> = hf.items.keys().cloned().collect();
                    self.read_generated(hf.items, &mut conv);
                    self.only_files_say(e, &made);
                    for p in std::mem::take(&mut conv.used) {
                        self.found.package(&p, "a store path in a generated file");
                    }
                }
                Err(why) => self.found.warn(format!("couldn't read home-manager's files ({why}): what the mappings don't cover is listed instead")),
            }
        }
        self.found.refs = std::mem::take(&mut conv.refs);
        self.found.extras = std::mem::take(&mut conv.extras);
        self.found.scripts = std::mem::take(&mut conv.scripts);
        self.own_packages(&conv);
        self.secrets(&e.secrets, &conv, tier);
        for f in e.asker.outside.iter().filter(|f| f.starts_with('/')) {
            if f.ends_with("hardware-configuration.nix") {
                self.found.skip(f, "this machine's disks and drivers: NixOS-only");
            } else if !Path::new(f).exists() {
                self.found.skip(f, "a file outside the flake, which isn't on this computer: what it sets is left out");
            }
        }
        for (name, at, why) in e.asker.gone() {
            self.found.skip(format!("inputs.{name}"), format!("couldn't be fetched from {at} ({why}): what needs it is left out"));
        }
        for (root, why) in &e.failed {
            self.found.skip(root.as_str(), if why.starts_with("needs the input") || why == NO_TIME { why.clone() } else { format!("it couldn't be evaluated ({why})") });
        }
        let set = e.kind.configurations();
        if e.names.len() > 1 {
            self.found.warn(format!("the flake has {}; imported {}", e.names.join(", "), e.name));
        }
        self.found.warn(format!("evaluated: {set}.{}", e.name));
        self.finish(e.kind, file);
        e.kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv_val(c: &mut Conv, j: &str, path: &[&str]) -> Val {
        c.val(&serde_json::from_str(j).unwrap(), &mut path.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn text_files_from_derivations() {
        let h = "0".repeat(32);
        let cmd = "target=$out$destination\nmkdir -p \"$(dirname \"$target\")\"";
        // Nix 2.3x: { derivations, version }, outputs without /nix/store.
        let new = serde_json::json!({ "version": 4, "derivations": {
            format!("{h}-start.drv"): { "env": { "text": format!("#!/bin/sh\necho hi\n"), "buildCommand": cmd, "destination": "/bin/start" }, "inputs": { "drvs": { format!("{h}-greet.conf.drv"): {}, format!("{h}-bash-5.3.drv"): {} } }, "outputs": { "out": { "path": format!("{h}-start") } } },
            format!("{h}-gen.drv"): { "env": { "buildCommand": "remarshal ..." }, "outputs": { "out": { "path": format!("{h}-gen") } } },
        }});
        // Older: drv path -> drv, `out` in env; structured attributes in __json.
        let old = serde_json::json!({
            format!("/nix/store/{h}-hm_x.drv"): { "env": { "out": format!("/nix/store/{h}-hm_x"), "__json": serde_json::json!({ "text": "a = 1\n", "buildCommand": cmd, "destination": "" }).to_string() } },
        });
        let mut t = BTreeMap::new();
        // What a text names, a level down: a file's, not a package's.
        assert_eq!(texts_in(&new, &mut t), [format!("/nix/store/{h}-greet.conf.drv")].into());
        texts_in(&old, &mut t);
        assert_eq!(t.len(), 2, "{t:?}");
        assert_eq!(t[&format!("/nix/store/{h}-start/bin/start")], "#!/bin/sh\necho hi\n");
        assert_eq!(t[&format!("/nix/store/{h}-hm_x")], "a = 1\n");
    }

    #[test]
    fn secrets_are_listed_with_what_reads_them() {
        let mut r = Reader::new(Some(Tier::System));
        r.found.services.insert("web".into(), serde_yaml::from_str("{ run: web, systemd: { Service: { EnvironmentFile: /run/secrets/web } } }").unwrap());
        let mut c = Conv::new(None, Tier::System);
        c.flake = Some(("/nix/store/src".into(), "/home/ada/config".into()));
        let secrets = serde_json::json!([
            { "kind": "sops", "name": "web", "from": "/nix/store/src/secrets.yaml", "path": "/run/secrets/web", "owner": "web", "mode": "0400" },
            { "kind": "age", "name": "key", "from": "/nix/store/x-nami-not-fetched-private/key.age", "path": "/run/agenix/key" },
        ]);
        r.secrets(secrets.as_array().unwrap(), &c, Tier::System);
        let said: Vec<(String, String)> = r.found.unconverted.iter().map(|u| (u.what.clone(), u.why.clone())).collect();
        assert_eq!(said[0], ("sops.secrets.web".into(), "from secrets.yaml to /run/secrets/web, read by the service web (owner web)".into()));
        assert_eq!(said[1], ("age.secrets.key".into(), "from key.age in the input private to /run/agenix/key".into()));
        assert!(r.found.warnings[0].starts_with("2 secrets are listed, not read") && r.found.warnings[0].contains("nami secret seal"), "{:?}", r.found.warnings);
    }

    #[test]
    fn what_the_flake_changes_in_a_package() {
        let catalog = Catalog::new(["jq", "hello", "mine"]);
        let mut c = Conv::new(Some(&catalog), Tier::User);
        c.flake = Some(("/nix/store/src".into(), "/home/ada/config".into()));
        let mut r = Reader::new(Some(Tier::User));
        for p in [
            r#"{"__pkg":{"name":"jq-1.8","pname":"jq","changed":["postInstall"]}}"#,
            r#"{"__pkg":{"name":"hello-2.12","pname":"hello","patches":["/nix/store/other/x.patch"]}}"#,
            r#"{"__pkg":{"name":"mine-1","pname":"mine","at":"/nix/store/src/pkgs/mine.nix:3"}}"#,
            r#"{"__pkg":{"name":"new-1","pname":"new","at":"/nix/store/src/pkgs/new.nix:3"}}"#,
            r##"{"__pkg":{"name":"go","pname":"","script":"go","text":"#!/bin/sh\necho go\n"}}"##,
        ] {
            let v = conv_val(&mut c, p, &[]);
            r.package(v, "home.packages", false);
        }
        r.own_packages(&c);
        assert_eq!(r.found.packages.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["jq", "hello", "mine"]);
        assert_eq!(r.found.folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["go"]);
        let why = |p: &str| r.found.unconverted.iter().find(|u| u.what == p).unwrap().why.clone();
        assert!(why("jq (postInstall)").starts_with("changed in the flake"));
        assert!(why("hello").starts_with("patched in the flake"));
        assert!(why("mine (pkgs/mine.nix)").contains("the catalog's of that name is listed"));
        assert!(why("new (pkgs/new.nix)").starts_with("made in the flake: "));
    }

    #[test]
    fn settings_files_from_derivations() {
        let v = serde_json::json!({ "a": { "b": 1 } });
        assert_eq!(settings_text("json2x toml --unwrap value \"$F\" \"$out\"\n", &v).as_deref(), Some("[a]\nb = 1\n"));
        assert_eq!(settings_text("jq . \"$valuePath\"> $out", &v).as_deref(), Some("{\n  \"a\": {\n    \"b\": 1\n  }\n}\n"));
        let newer = "valuePath=\"$TMPDIR/value\"\nprintf \"%s\" \"$value\" > \"$valuePath\"\njson2toml \"$valuePath\" \"$out\"\n";
        for v in [v.clone(), v.to_string().into()] {
            assert_eq!(settings_text(newer, &v).as_deref(), Some("[a]\nb = 1\n"));
        }
        // Something done to it afterwards: only a build says what.
        assert_eq!(settings_text("jq . \"$valuePath\"> $out\nsed -i s/a/b/ $out", &v), None);
    }

    #[test]
    fn default_apps_from_a_derivation() {
        let list = |items: &str, head: &str| format!("declare -A entries=()\n{items}if [[ -s \"$out\" ]]; then printf '\\n' >> \"$out\"; fi\nprintf '%s\\n' '[{head}]' >> \"$out\"\n\nfor mime in \"${{!entries[@]}}\"; do\n  printf '%s=%s\\n' \"$mime\" \"${{entries[$mime]}}\"\ndone | sort >> \"$out\"\n\n");
        let cmd = format!("generateMimeItem() {{\n  local mime=\"$1\"\n}}\n\n{}{}", list("", "Added Associations"), list("generateMimeItem text/plain 'a.desktop;b.desktop'\ngenerateMimeItem image/png c.desktop\n", "Default Applications"));
        assert_eq!(mime_text(&cmd).as_deref(), Some("[Added Associations]\n\n[Default Applications]\nimage/png=c.desktop\ntext/plain=a.desktop;b.desktop\n"));
        assert_eq!(mime_text(&cmd.replace("image/png", "'image/*'")), None);
    }

    #[test]
    fn a_file_of_the_flakes_own_that_a_value_names() {
        let dir = std::env::temp_dir().join(format!("nami-import-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wall.png"), "png").unwrap();
        let h = "0".repeat(32);
        let catalog = Catalog::new(["swaybg", "jq"]);
        let mut c = Conv::new(Some(&catalog), Tier::System);
        c.flake = Some(("/nix/store/src".into(), dir.display().to_string()));
        c.texts.insert(format!("/nix/store/{h}-hm_theme.conf"), "color = 1\n".into());
        c.texts.insert(format!("/nix/store/{h}-lock/bin/lock"), format!("#!/nix/store/{h}-bash-5/bin/bash\n/nix/store/{h}-jq-1.8/bin/jq\n"));
        let s = serde_json::json!(format!("swaybg -i /nix/store/src/wall.png -c /nix/store/{h}-hm_theme.conf; /nix/store/{h}-lock/bin/lock")).to_string();
        match conv_val(&mut c, &s, &["x"]) {
            Val::Str(t, true) => assert_eq!(t, "swaybg -i /etc/nami-import/wall.png -c /etc/nami-import/theme.conf; lock"),
            _ => panic!("not exact"),
        }
        assert_eq!(c.extras["/etc/nami-import/theme.conf"], Generated::Text("color = 1\n".into()));
        assert_eq!(c.scripts["lock"].files[1].1, b"#!/usr/bin/env bash\njq\n");
        // Kept only where a converted value names them.
        let mut found = crate::import::Found { extras: c.extras.clone(), scripts: c.scripts.clone(), ..Default::default() };
        found.etc_files.insert("/etc/x".into(), serde_yaml::Value::String("include /etc/nami-import/theme.conf".into()));
        crate::import::only_what_is_used(&mut found);
        assert_eq!(found.etc_files.keys().collect::<Vec<_>>(), ["/etc/nami-import/theme.conf", "/etc/x"]);
        assert!(found.folders.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn packages_and_store_paths() {
        let catalog = Catalog::new(["ripgrep", "zsh-autocomplete", "vscode-fhs", "hello"]);
        let mut c = Conv::new(Some(&catalog), Tier::System);
        assert!(matches!(conv_val(&mut c, r#"{"__pkg":{"name":"ripgrep-15.0.0","pname":"ripgrep"}}"#, &[]), Val::Pkg(p) if p == "ripgrep"));
        assert!(matches!(conv_val(&mut c, r#"{"__pkg":{"name":"lolcat-1.0","pname":""}}"#, &[]), Val::Pkg(p) if p == "lolcat"), "not in the catalog: by name, for the catalog check to list");
        // Shell code: share files through nami_share, commands by name.
        let h = "0".repeat(32);
        let s = format!(r#""source /nix/store/{h}-zsh-autocomplete-25.03.19/share/zsh-autocomplete/zsh-autocomplete.plugin.zsh\n/nix/store/{h}-hello-2.12/bin/hello""#);
        match conv_val(&mut c, &s, &["programs", "zsh", "initContent"]) {
            Val::Str(t, true) => assert_eq!(t, "source \"$(nami_share zsh-autocomplete/zsh-autocomplete.plugin.zsh)\"\nhello"),
            other => panic!("{}", matches!(other, Val::Str(..))),
        }
        // Anywhere else: the same file in the profile.
        let s = format!(r#""spawn /nix/store/{h}-hello-2.12/share/doc/x; /nix/store/{h}-ripgrep-15.0.0""#);
        match conv_val(&mut c, &s, &["xdg", "configFile", "a", "text"]) {
            // The place every computer has: a file goes from one to another.
            Val::Str(t, true) => assert_eq!(t, "spawn /nix/var/nami/profiles/default/share/doc/x; /nix/var/nami/profiles/default"),
            other => panic!("{}", matches!(other, Val::Str(..))),
        }
        assert_eq!(c.used, ["zsh-autocomplete", "hello", "ripgrep"]);
        // Something only Nix makes: kept, and not exact.
        let s = format!(r#""/nix/store/{h}-hm_zshrc""#);
        assert!(matches!(conv_val(&mut c, &s, &[]), Val::Str(_, false)));
        assert!(matches!(conv_val(&mut c, r#"{"__unknown":"a function"}"#, &[]), Val::Unknown(_)));
        assert!(matches!(conv_val(&mut c, r#"{"__path":"/home/x/y"}"#, &[]), Val::Path(_)));
    }

    #[test]
    fn a_pattern_for_store_paths_is_no_package() {
        // (Without a catalog any name counts.)
        let mut c = Conv::new(None, Tier::System);
        let s = r#""grep -o '/nix/store/[0-9a-z]{32}-[^ ]*' log""#;
        assert!(matches!(conv_val(&mut c, s, &[]), Val::Str(t, true) if t.contains("/nix/store/[0-9a-z]{32}-")));
        assert!(c.used.is_empty(), "{:?}", c.used);
    }

    /// tests/fixtures/import/evaluated has several computers, an input nobody can fetch, and an
    /// option that fails (no network needed).
    #[test]
    fn a_flake_evaluated() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/import/evaluated");
        // (Out of nami's own repo: that's the flake's too.)
        let copy = std::env::temp_dir().join(format!("nami-import-flake-{}", std::process::id()));
        crate::home::copy_tree(&dir, &copy).unwrap();
        let read = |to: Tier, host: Option<&str>, who: Option<&str>| evaluate(&copy, Some(to), host, who, Instant::now() + Duration::from_secs(120));

        let e = read(Tier::System, Some("laptop"), None).unwrap().unwrap();
        assert_eq!((e.kind, e.name.as_str()), (Kind::Nixos, "laptop"));
        let c = e.config.as_ref().unwrap();
        assert_eq!((&c["time"]["timeZone"], &c["networking"]["hostName"]), (&J::from("Europe/Copenhagen"), &J::from("laptop")));
        assert!(c.get("i18n").is_none(), "nixpkgs' own: {c}");
        assert_eq!(c["environment"]["variables"], serde_json::json!({ "EDITOR": "nvim", "COLOR": "red", "TOKEN": { "__unknown": "needs the input secrets, which couldn't be fetched" } }));
        let p: Vec<&J> = c["environment"]["systemPackages"].as_array().unwrap().iter().map(|p| &p["__pkg"]).collect();
        assert!(p[0]["patches"][0].as_str().unwrap().ends_with("/hosts/fix.patch"), "{:?}", p[0]);
        assert_eq!(p[1], &serde_json::json!({ "name": "hello-1.0", "pname": "hello" }));
        assert_eq!(p[2]["changed"], serde_json::json!(["postInstall"]));
        assert!(p[3]["at"].as_str().unwrap().ends_with("/hosts/tower.nix:3"));
        assert_eq!((p[4]["script"].as_str(), p[4]["text"].as_str()), (Some("greet"), Some("#!/bin/sh\necho hi\n")));
        // Only what fails is lost, each with its reason.
        assert_eq!(e.failed.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["networking.domain", "networking.hostId"], "{:?}", e.failed);
        assert!(e.failed[0].1.contains("no domain"));
        assert_eq!(e.failed[1].1, "needs the input secrets, which couldn't be fetched");
        assert_eq!(e.asker.gone()[0].0, "secrets");
        assert!(e.secrets[0]["from"].as_str().unwrap().ends_with("nami-not-fetched-secrets/token.yaml"), "{:?}", e.secrets);

        let e = read(Tier::System, Some("server"), None).unwrap().unwrap();
        assert_eq!(e.config.as_ref().unwrap()["networking"]["hostName"], "server");
        assert_eq!(e.modules["web"].as_ref().unwrap().made["units"]["web"], serde_json::json!({ "enable": true, "wantedBy": ["multi-user.target"], "environment": { "PORT": "80" }, "unitConfig": { "Description": "Web" }, "serviceConfig": { "ExecStart": "/bin/web" } }));

        assert_eq!(read(Tier::System, Some("mini"), None).unwrap().unwrap().config.unwrap()["homebrew"]["casks"][0], "iina");
        let e = read(Tier::User, Some("laptop"), Some("ada")).unwrap().unwrap();
        assert_eq!((e.name.as_str(), e.home_dir.as_deref()), ("ada@laptop", Some("/home/ada")));
        let why = |r: Result<Option<Evaluated>, String>| r.err().unwrap();
        assert!(why(read(Tier::System, None, None)).starts_with(WHICH));
        // (A Mac says its own kind first.)
        let missing = why(read(Tier::System, Some("attic"), None));
        let mut names: Vec<&str> = missing.split_once("attic: it has ").unwrap().1.split(", ").collect();
        names.sort();
        assert_eq!(names, ["ada@laptop", "laptop", "mini", "server", "tower"]);
        assert_eq!(read(Tier::System, Some("tower"), None).unwrap().unwrap().config.unwrap()["time"]["timeZone"], "UTC");
        std::fs::remove_dir_all(&copy).unwrap();
    }
}
