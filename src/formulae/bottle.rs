//! A formula, read from Homebrew's API JSON (formulae.brew.sh/api/formula/<name>.json) as data:
//! which bottle this Mac pours, whether nami can pour it here, what it depends on, and what its
//! post-install steps do. A formula's Ruby never runs.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::casks::Platform;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BottleFile {
    /// `:any`, `:any_skip_relocation`, or the one Cellar it's built for (`/opt/homebrew/Cellar`).
    pub cellar: String,
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Requirement {
    pub name: String,
    pub version: Option<String>,
    pub contexts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Formula {
    pub name: String,
    /// `jq`, or a tap's `owner/tap/name`.
    pub full_name: String,
    pub tap: String,
    pub desc: Option<String>,
    pub homepage: Option<String>,
    pub license: Option<String>,
    pub version: String,
    pub revision: u32,
    pub rebuild: u32,
    pub bottles: BTreeMap<String, BottleFile>,
    pub dependencies: Vec<String>,
    pub keg_only: bool,
    /// A `post_install` in Ruby, which nami can't read as data.
    pub post_install_ruby: bool,
    pub post_install_steps: Vec<Value>,
    pub requirements: Vec<Requirement>,
    pub disabled: Option<String>,
    pub deprecated: bool,
    pub pour_only_if: Option<String>,
    pub executables: Vec<String>,
    /// A tap's without a bottle, made from its download (made.rs).
    pub source: Option<super::made::Source>,
    /// A tap's built by its own `install` (ruby.rs).
    pub build: Option<super::ruby::Build>,
}

impl Formula {
    /// Homebrew's API JSON of one formula, with what differs for this Mac (`variations`).
    pub fn read(v: &Value, here: &Platform) -> Result<Formula> {
        let mut v = v.clone();
        if let Some(tag) = here.tag()
            && let Some(Value::Object(over)) = v.get("variations").and_then(|x| x.get(&tag)).cloned()
            && let Value::Object(base) = &mut v
        {
            for (k, x) in over {
                base.insert(k, x);
            }
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let strings = |k: &str| -> Vec<String> {
            v.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(|d| match d {
                Value::String(s) => Some(s.clone()),
                // `{"name": ..., "version": ...}` in some generations of the API.
                Value::Object(o) => o.get("name").and_then(Value::as_str).map(String::from),
                _ => None,
            }).collect()
        };
        let name = s("name").context("a formula without a name")?;
        ensure!(super::valid_name(&name), "{name:?} isn't a formula's name");
        let version = v.get("versions").and_then(|x| x.get("stable")).and_then(Value::as_str).map(String::from).context("a formula without a stable version")?;
        ensure!(!version.is_empty() && version.len() <= 128 && !version.contains(['/', '\n', ' ']), "{name}'s version {version:?} isn't one nami uses");
        let stable = v.get("bottle").and_then(|b| b.get("stable"));
        let mut bottles = BTreeMap::new();
        for (tag, f) in stable.and_then(|b| b.get("files")).and_then(Value::as_object).into_iter().flatten() {
            let get = |k: &str| f.get(k).and_then(Value::as_str).map(String::from);
            if let (Some(cellar), Some(url), Some(sha256)) = (get("cellar"), get("url"), get("sha256")) {
                if crate::keep::is_sha256(&sha256) && url.starts_with("https://") {
                    bottles.insert(tag.clone(), BottleFile { cellar, url, sha256 });
                }
            }
        }
        // What macOS has itself, a bottle on Linux needs from Homebrew: all but what's only for
        // building or testing it (`{"python": "build"}`).
        let mut dependencies = strings("dependencies");
        if here.linux {
            for d in v.get("uses_from_macos").and_then(Value::as_array).into_iter().flatten() {
                let name = match d {
                    Value::String(s) => Some(s.as_str()),
                    Value::Object(o) => o.iter().next().filter(|(_, when)| {
                        let all = when.as_array().cloned().unwrap_or_else(|| vec![(*when).clone()]);
                        all.iter().any(|w| !matches!(w.as_str(), Some("build" | "test")))
                    }).map(|(n, _)| n.as_str()),
                    _ => None,
                };
                if let Some(n) = name.filter(|n| !dependencies.iter().any(|d| d == n)) {
                    dependencies.push(n.to_string());
                }
            }
        }
        let requirements = v.get("requirements").and_then(Value::as_array).into_iter().flatten().filter_map(|r| {
            Some(Requirement {
                name: r.get("name")?.as_str()?.to_string(),
                version: r.get("version").and_then(Value::as_str).map(String::from),
                contexts: r.get("contexts").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
            })
        }).collect();
        Ok(Formula {
            full_name: s("full_name").unwrap_or_else(|| name.clone()),
            tap: s("tap").unwrap_or_else(|| "homebrew/core".into()),
            desc: s("desc"),
            homepage: s("homepage"),
            license: s("license"),
            revision: v.get("revision").and_then(Value::as_u64).unwrap_or(0) as u32,
            rebuild: stable.and_then(|b| b.get("rebuild")).and_then(Value::as_u64).unwrap_or(0) as u32,
            bottles,
            dependencies,
            // (Kept apart from what macOS has itself: nothing to be kept apart from on Linux.)
            keg_only: v.get("keg_only").and_then(Value::as_bool).unwrap_or(false)
                && !(here.linux && v.get("keg_only_reason").and_then(|r| r.get("reason")).and_then(Value::as_str).is_some_and(|r| r.ends_with("_by_macos"))),
            post_install_ruby: v.get("post_install_defined").and_then(Value::as_bool).unwrap_or(false),
            post_install_steps: v.get("post_install_steps").and_then(Value::as_array).cloned().unwrap_or_default(),
            requirements,
            disabled: v.get("disabled").and_then(Value::as_bool).unwrap_or(false).then(|| s("disable_reason").unwrap_or_else(|| "no reason given".into())),
            deprecated: v.get("deprecated").and_then(Value::as_bool).unwrap_or(false),
            pour_only_if: s("pour_bottle_only_if"),
            executables: strings("executables"),
            build: v.get(super::ruby::KEY).and_then(|s| serde_json::from_value(s.clone()).ok()),
            source: v.get(super::made::KEY).and_then(|s| serde_json::from_value(s.clone()).ok()),
            version,
            name,
        })
    }

    /// The keg's folder name: the version, and `_<revision>` once Homebrew rebuilt it.
    pub fn pkg_version(&self) -> String {
        if self.revision > 0 { format!("{}_{}", self.version, self.revision) } else { self.version.clone() }
    }

    /// For Macs alone: it says so, or Homebrew has no bottle of it for Linux.
    pub fn mac_only(&self) -> bool {
        self.requirements.iter().any(|r| r.name == "macos" && r.contexts.is_empty()) || (!self.bottles.is_empty() && !self.bottles.keys().any(|t| t.ends_with("_linux") || t == "all"))
    }
}

/// The bottle this Mac pours: its own tag's, one for every Mac (`all`), else the newest made for
/// an older macOS on the same processor.
pub fn pick<'a>(bottles: &'a BTreeMap<String, BottleFile>, here: &Platform) -> Option<(&'a str, &'a BottleFile)> {
    if let Some((t, f)) = bottles.get_key_value("all") {
        return Some((t.as_str(), f));
    }
    here.tags_down().into_iter().find_map(|t| bottles.get_key_value(t.as_str())).map(|(t, f)| (t.as_str(), f))
}

/// Where Homebrew's formulae go: /opt/homebrew on Apple silicon, /usr/local on an Intel Mac,
/// /home/linuxbrew/.linuxbrew on Linux.
pub fn default_prefix(here: &Platform) -> &'static str {
    match (here.linux, here.arm) {
        (true, _) => "/home/linuxbrew/.linuxbrew",
        (_, true) => "/opt/homebrew",
        _ => "/usr/local",
    }
}

/// Why nami can't pour `f` here, said plainly; else its bottle. `clt`: the Command Line Tools
/// are installed (a few bottles are poured only then).
pub fn bottle_for<'a>(f: &'a Formula, here: &Platform, prefix: &str, clt: bool) -> std::result::Result<(&'a str, &'a BottleFile), String> {
    if let Some(why) = &f.disabled {
        return Err(format!("Homebrew disabled it ({why})"));
    }
    // What's needed only to build or test it doesn't matter for a bottle.
    for r in f.requirements.iter().filter(|r| r.contexts.is_empty() || r.contexts.iter().any(|c| c != "build" && c != "test")) {
        let wanted = r.version.as_deref().and_then(crate::casks::parse_macos);
        match r.name.as_str() {
            "linux" | "linuxkernel" | "brewedglibcnotolder" if here.linux => {}
            "linux" | "linuxkernel" | "brewedglibcnotolder" => return Err("it's for Linux".into()),
            "macos" if here.linux => return Err("it's for Macs".into()),
            // As Homebrew has them: they say nothing of Linux.
            "maximum_macos" | "xcode" if here.linux => {}
            "macos" => {
                if let (Some(w), true) = (wanted, here.macos != (0, 0)) {
                    if crate::casks::cmp_macos(here.macos, w) == std::cmp::Ordering::Less {
                        return Err(format!("it needs macOS {} or newer", r.version.as_deref().unwrap_or_default()));
                    }
                }
            }
            "maximum_macos" => {
                if let (Some(w), true) = (wanted, here.macos != (0, 0)) {
                    if crate::casks::cmp_macos(here.macos, w) == std::cmp::Ordering::Greater {
                        return Err(format!("it needs macOS {} or older", r.version.as_deref().unwrap_or_default()));
                    }
                }
            }
            "arch" => {
                let arm = matches!(r.version.as_deref(), Some("arm64" | "arm"));
                if r.version.is_some() && arm != here.arm {
                    return Err(match (here.linux, arm) {
                        (true, true) => "it's for ARM computers".into(),
                        (true, false) => "it's for x86_64 computers".into(),
                        (false, _) => format!("it's for {} Macs", if arm { "Apple silicon" } else { "Intel" }),
                    });
                }
            }
            "xcode" => return Err("it needs Xcode to run, which nami doesn't install".into()),
            other => return Err(format!("it needs {other}, which nami doesn't set up")),
        }
    }
    match f.pour_only_if.as_deref() {
        None | Some("default_prefix") => {}
        Some("clt_installed") if clt || here.linux => {}
        Some("clt_installed") => return Err("its bottle is poured only with Apple's Command Line Tools installed (xcode-select --install)".into()),
        Some(other) => return Err(format!("its bottle is poured only when {other}")),
    }
    if f.post_install_ruby {
        return Err("it has a post-install step written in Ruby, which nami doesn't run".into());
    }
    for s in f.post_install_steps.iter().filter(|s| for_here(s, here.linux)) {
        let kind = s.get("type").and_then(Value::as_str).unwrap_or("?");
        if !STEPS.contains(&kind) && !(here.linux && kind == GCC_SPECS) {
            return Err(format!("its post-install step `{kind}` is one nami doesn't do"));
        }
    }
    let Some((tag, b)) = pick(&f.bottles, here) else {
        if here.linux && f.mac_only() {
            return Err("Homebrew has it only for Macs".into());
        }
        let mac = here.tag().unwrap_or_else(|| "this Mac".into());
        return Err(format!("Homebrew has no bottle of it for {mac}, and nami doesn't compile formulae"));
    };
    let cellar = format!("{prefix}/Cellar");
    if !b.cellar.starts_with(':') && b.cellar != cellar {
        return Err(format!("its bottle works only in {}, and formulae go in {cellar} here", b.cellar));
    }
    if !matches!(b.cellar.as_str(), ":any" | ":any_skip_relocation") && !b.cellar.starts_with('/') {
        return Err(format!("its bottle's cellar {} is one nami doesn't know", b.cellar));
    }
    Ok((tag, b))
}

/// One formula's keg, as nami pours it: what it's poured from and what it does after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keg {
    pub name: String,
    /// Its folder in the Cellar: `1.8.2`, `1.25.0_2`.
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub cellar: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deps: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keg_only: bool,
    /// Not poured: `url` is its maker's download, and this is what goes where (made.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<super::made::Put>,
    /// Not poured: built from `url` and the rest it names, by the formula's `install` (ruby.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<super::ruby::Build>,
}

impl Keg {
    /// What its marker file says: which bottle it is, or which download, put together how.
    pub fn mark(&self) -> String {
        if let Some(b) = &self.build {
            return b.mark();
        }
        if self.made.is_empty() {
            return self.sha256.clone();
        }
        crate::catalog::sha256_hex(format!("{}\n{}", self.sha256, serde_json::to_string(&self.made).unwrap_or_default()).as_bytes())
    }
}

/// A listed formula and every formula it depends on, each poured before what needs it. Kept in
/// its store path (`share/nami/formula.json`) and by the keep, so the same kegs come again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub formula: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    pub kegs: Vec<Keg>,
}

impl Plan {
    pub fn top(&self) -> Option<&Keg> {
        self.kegs.iter().find(|k| k.name == self.formula)
    }
}

/// The plan for `top`: its dependencies by `fetch` (Homebrew's API, or a kept definition), each
/// one checked as `top` is. One nami can't pour stops the plan, saying which and why.
pub fn plan(top: &Formula, here: &Platform, prefix: &str, clt: bool, mut fetch: impl FnMut(&str) -> Result<Formula>) -> Result<Plan> {
    let mut order: Vec<Keg> = Vec::new();
    let mut seen: BTreeMap<String, Formula> = BTreeMap::new();
    seen.insert(top.name.clone(), top.clone());
    // Depth first, each dependency before what needs it, the chain kept to name it in an error.
    fn visit(name: &str, chain: &mut Vec<String>, seen: &mut BTreeMap<String, Formula>, order: &mut Vec<Keg>, here: &Platform, prefix: &str, clt: bool, fetch: &mut dyn FnMut(&str) -> Result<Formula>) -> Result<()> {
        if order.iter().any(|k| k.name == name) {
            return Ok(());
        }
        ensure!(!chain.iter().any(|c| c == name), "its dependencies go round in a circle ({} → {name})", chain.join(" → "));
        ensure!(chain.len() < 64, "its dependencies go more than 64 deep");
        let f = match seen.get(name) {
            Some(f) => f.clone(),
            None => {
                let f = fetch(name).with_context(|| format!("{}{name}", needs(chain)))?;
                seen.insert(name.to_string(), f.clone());
                f
            }
        };
        // Asked for by another of its names (`python`, which is python@3.15 now).
        if f.name != name && !chain.is_empty() {
            let own = f.name.clone();
            seen.entry(own.clone()).or_insert(f);
            return visit(&own, chain, seen, order, here, prefix, clt, fetch);
        }
        // One made from its download is held to the rest of what a bottle is.
        let poured = pick(&f.bottles, here).is_some();
        let source = f.source.clone().filter(|_| !poured);
        let build = f.build.clone().filter(|_| !poured);
        let from = source.as_ref().map(|s| (&s.url, &s.sha256)).or(build.as_ref().and_then(|b| b.downloads.first()).map(|d| (&d.url, &d.sha256)));
        let as_poured = match from {
            None => f.clone(),
            Some((url, sha)) => Formula { bottles: BTreeMap::from([("all".to_string(), BottleFile { cellar: ":any".into(), url: url.clone(), sha256: sha.clone() })]), ..f.clone() },
        };
        let (_, b) = bottle_for(&as_poured, here, prefix, clt).map_err(|why| anyhow::anyhow!("{}{name}: {why}", needs(chain)))?;
        if let Some(why) = only_as_dependency(&f, here).filter(|_| chain.is_empty()) {
            bail!("{name}: {why}");
        }
        let b = b.clone();
        chain.push(name.to_string());
        for d in &f.dependencies {
            ensure!(super::valid_name(d) || super::tap_address(d).is_some(), "{name} depends on {d:?}, which isn't a formula's name");
            visit(d, chain, seen, order, here, prefix, clt, fetch)?;
        }
        chain.pop();
        order.push(Keg { name: f.name.clone(), version: f.pkg_version(), url: b.url, sha256: b.sha256, cellar: b.cellar, deps: f.dependencies.clone(), steps: f.post_install_steps.clone(), keg_only: f.keg_only, made: source.map(|s| s.puts).unwrap_or_default(), build });
        Ok(())
    }
    fn needs(chain: &[String]) -> String {
        chain.iter().map(|c| format!("{c} needs ")).collect()
    }
    visit(&top.name, &mut Vec::new(), &mut seen, &mut order, here, prefix, clt, &mut fetch)?;
    Ok(Plan { formula: top.name.clone(), version: top.pkg_version(), desc: top.desc.clone(), kegs: order })
}

// ---------- Post-install steps, as data ----------

/// The post-install steps nami does: link, make a folder, touch a file, copy, take away, set
/// permissions, run one of the keg's own programs. Others are refused before anything is poured.
pub const STEPS: &[&str] = &["symlink", "mkdir_p", "touch", "run", "copy", "remove", "set_permissions"];

/// GCC's own step on Linux: the specs its compilers link with. Programs that need GCC only for
/// its libraries do without.
const GCC_SPECS: &str = "configure_gcc_runtime";

/// Why a formula nami pours for others isn't installed for itself.
pub fn only_as_dependency(f: &Formula, here: &Platform) -> Option<String> {
    let gcc = here.linux && f.post_install_steps.iter().any(|s| s.get("type").and_then(Value::as_str) == Some(GCC_SPECS));
    gcc.then(|| "its compilers need a setup step nami doesn't do; nixpkgs has it: nami install gcc".into())
}

/// Whether a step is this system's: `on` guards name the other's.
fn for_here(s: &Value, linux: bool) -> bool {
    let here = if linux { "linux" } else { "macos" };
    s.get("guards").and_then(Value::as_array).into_iter().flatten().filter(|g| g.get("condition").and_then(Value::as_str) == Some("on")).all(|g| g.get("value").and_then(Value::as_str) == Some(here))
}

/// The places a step names, for one keg.
pub struct Places<'a> {
    pub prefix: &'a Path,
    pub keg: &'a Path,
    pub name: &'a str,
    pub linux: bool,
}

impl Places<'_> {
    fn base(&self, b: &str) -> Result<PathBuf> {
        let opt = self.prefix.join("opt").join(self.name);
        Ok(match b {
            "prefix" => self.keg.to_path_buf(),
            "opt_prefix" => opt,
            "bin" | "sbin" | "lib" | "libexec" | "share" | "include" => self.keg.join(b),
            "frameworks" => self.keg.join("Frameworks"),
            "bash_completion" => self.keg.join("etc/bash_completion.d"),
            "zsh_completion" => self.keg.join("share/zsh/site-functions"),
            "fish_completion" => self.keg.join("share/fish/vendor_completions.d"),
            "pkgshare" => self.keg.join("share").join(self.name),
            "etc" => self.prefix.join("etc"),
            "pkgetc" => self.prefix.join("etc").join(self.name),
            "var" => self.prefix.join("var"),
            "homebrew_prefix" | "HOMEBREW_PREFIX" => self.prefix.to_path_buf(),
            "HOMEBREW_CELLAR" => self.prefix.join("Cellar"),
            other => bail!("a post-install step names {{{{{other}}}}}, which nami doesn't know"),
        })
    }

    /// A step's text with its `{{…}}` filled in.
    pub fn fill(&self, s: &str) -> Result<String> {
        let mut out = String::new();
        let mut rest = s;
        while let Some(at) = rest.find("{{") {
            out.push_str(&rest[..at]);
            let end = rest[at..].find("}}").context("a post-install step with `{{` and no `}}`")? + at;
            let key = rest[at + 2..end].trim();
            if key == "formula_name" {
                out.push_str(self.name);
            } else if key == "version.major_minor" {
                // `3.13` of the keg's 3.13.11_1.
                let v = self.keg.file_name().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
                let v = v.split('_').next().unwrap_or_default().split('.').take(2).collect::<Vec<_>>().join(".");
                out.push_str(&v);
            } else {
                out.push_str(&self.base(key)?.display().to_string());
            }
            rest = &rest[end + 2..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// A step's place: `{"base": "var", "path": "log/x"}` or `{"path": "{{etc}}/x"}`, always
    /// inside Homebrew's prefix.
    pub fn place(&self, v: &Value) -> Result<PathBuf> {
        let path = self.fill(v.get("path").and_then(Value::as_str).context("a post-install step's place without a path")?)?;
        let p = match v.get("base").and_then(Value::as_str) {
            Some(b) => self.base(b)?.join(&path),
            None => PathBuf::from(&path),
        };
        ensure!(p.is_absolute() && p.components().all(|c| !matches!(c, Component::ParentDir)), "a post-install step's place {} isn't one nami uses", p.display());
        ensure!(p.starts_with(self.prefix), "a post-install step's place {} is outside {}", p.display(), self.prefix.display());
        Ok(p)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Symlink { source: PathBuf, target: PathBuf, force: bool },
    /// A link in `target` to each that `sources` (with `*` in it) names.
    LinkEach { sources: PathBuf, target: PathBuf },
    Mkdir(PathBuf),
    Touch(PathBuf),
    /// Into `target` when it's a folder, else as it; a folder only when `recursive`.
    Copy { source: PathBuf, target: PathBuf, recursive: bool },
    /// Each may have `*` in it. `link_to`: only a link whose target has this in it.
    Remove { paths: Vec<PathBuf>, recursive: bool, link_to: Option<String> },
    Permissions { paths: Vec<PathBuf>, mode: Mode },
    /// Another system's, or one nothing here needs.
    Nothing,
    Run { program: PathBuf, args: Vec<String> },
}

/// A step and when it's done: each guard's place there (`if_exists`) or not (`unless_exists`).
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub action: Action,
    pub guards: Vec<(PathBuf, bool)>,
}

/// `0755`, or `u+w`: bits added (or taken, `-`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Set(u32),
    Add(u32),
    Take(u32),
}

impl Mode {
    pub fn parse(s: &str) -> Result<Mode> {
        if !s.is_empty() && s.chars().all(|c| c.is_digit(8)) {
            let m = u32::from_str_radix(s, 8)?;
            ensure!(m & !0o777 == 0, "the permissions {s} aren't ones nami sets");
            return Ok(Mode::Set(m));
        }
        let at = s.find(['+', '-']).with_context(|| format!("the permissions {s:?} aren't ones nami reads"))?;
        let who = if at == 0 { "ugo" } else { &s[..at] }.replace('a', "ugo");
        let mut bits = 0;
        for w in who.chars() {
            let shift = match w { 'u' => 6, 'g' => 3, 'o' => 0, _ => bail!("the permissions {s:?} aren't ones nami reads") };
            for p in s[at + 1..].chars() {
                bits |= match p { 'r' => 4, 'w' => 2, 'x' => 1, _ => bail!("the permissions {s:?} aren't ones nami reads") } << shift;
            }
        }
        Ok(if s.as_bytes()[at] == b'+' { Mode::Add(bits) } else { Mode::Take(bits) })
    }

    pub fn of(self, had: u32) -> u32 {
        match self {
            Mode::Set(m) => (had & !0o777) | m,
            Mode::Add(b) => had | b,
            Mode::Take(b) => had & !b,
        }
    }
}

/// What a step's path with `*` in it names: `*` in one name, `**` any folders down. Never
/// through a link.
pub fn matching(pattern: &Path) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::new()];
    for c in pattern.components() {
        let name = c.as_os_str().to_string_lossy().into_owned();
        let real_dir = |d: &PathBuf| d.symlink_metadata().is_ok_and(|m| m.is_dir());
        let inside = |d: &PathBuf| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect() };
        found = if name == "**" {
            let mut all = Vec::new();
            let mut stack: Vec<PathBuf> = found.into_iter().filter(real_dir).collect();
            while let Some(d) = stack.pop() {
                stack.extend(inside(&d).into_iter().filter(real_dir));
                all.push(d);
            }
            all
        } else if name.contains(['*', '{']) {
            found.iter().filter(|d| real_dir(d)).flat_map(inside).filter(|p| p.file_name().is_some_and(|n| glob(&name, &n.to_string_lossy()))).collect()
        } else {
            found.into_iter().map(|d| d.join(c)).collect()
        };
    }
    found.retain(|p| p.symlink_metadata().is_ok());
    found.sort();
    found
}

/// `*` for anything, `{a,b}` for either.
fn glob(pattern: &str, name: &str) -> bool {
    if let Some((before, rest)) = pattern.split_once('{')
        && let Some((either, after)) = rest.split_once('}')
    {
        return either.split(',').any(|e| glob(&format!("{before}{e}{after}"), name));
    }
    if !pattern.contains('*') {
        return pattern == name;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let Some(mut rest) = name.strip_prefix(parts[0]) else { return false };
    let last = parts[parts.len() - 1];
    for p in &parts[1..parts.len() - 1] {
        let Some(i) = rest.find(p) else { return false };
        rest = &rest[i + p.len()..];
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

pub fn steps(raw: &[Value], at: &Places) -> Result<Vec<Step>> {
    let places = |s: &Value| -> Result<Vec<PathBuf>> { s.get("paths").and_then(Value::as_array).context("a post-install step without its paths")?.iter().map(|p| at.place(p)).collect() };
    let yes = |s: &Value, k: &str| s.get(k).and_then(Value::as_bool).unwrap_or(false);
    raw.iter()
        .filter(|s| for_here(s, at.linux))
        .map(|s| {
            let kind = s.get("type").and_then(Value::as_str).unwrap_or("?");
            let action = match kind {
                "symlink" if yes(s, "source_glob") => Action::LinkEach { sources: at.place(s.get("source").context("a symlink step without a source")?)?, target: at.place(s.get("target").context("a symlink step without a target")?)? },
                "symlink" => Action::Symlink { source: at.place(s.get("source").context("a symlink step without a source")?)?, target: at.place(s.get("target").context("a symlink step without a target")?)?, force: s.get("force").and_then(Value::as_bool).unwrap_or(false) },
                "mkdir_p" => Action::Mkdir(at.place(s.get("path").context("a mkdir_p step without a path")?)?),
                "touch" => Action::Touch(at.place(s.get("path").context("a touch step without a path")?)?),
                "run" => {
                    let c = s.get("command").context("a run step without a command")?;
                    let base = c.get("base").and_then(Value::as_str).unwrap_or("bin");
                    ensure!(["bin", "sbin", "libexec", "lib"].contains(&base), "a run step's program is in its {base}, not among the keg's own programs");
                    let program = at.place(c)?;
                    ensure!(program.starts_with(at.keg), "a run step's program {} isn't the keg's own", program.display());
                    let args = s.get("args").and_then(Value::as_array).into_iter().flatten().map(|a| at.fill(a.as_str().context("a run step's argument that isn't text")?)).collect::<Result<Vec<_>>>()?;
                    Action::Run { program, args }
                }
                "copy" => {
                    ensure!(!yes(s, "source_glob"), "a copy step of a pattern is one nami doesn't do");
                    Action::Copy { source: at.place(s.get("source").context("a copy step without a source")?)?, target: at.place(s.get("target").context("a copy step without a target")?)?, recursive: yes(s, "recursive") }
                }
                "remove" => {
                    let paths = places(s)?;
                    // Never the prefix itself, or one of its own folders.
                    ensure!(paths.iter().all(|p| p.strip_prefix(at.prefix).is_ok_and(|r| r.components().count() > 1)), "a post-install step takes away a folder of {} itself", at.prefix.display());
                    Action::Remove { paths, recursive: yes(s, "recursive"), link_to: s.get("symlink_target_contains").and_then(Value::as_str).map(String::from) }
                }
                // (Without `non_recursive`, what's under each too: only files do for that.)
                "set_permissions" => Action::Permissions { paths: places(s)?, mode: Mode::parse(s.get("permissions").and_then(Value::as_str).context("a set_permissions step without its permissions")?)? },
                GCC_SPECS if at.linux => Action::Nothing,
                other => bail!("its post-install step `{other}` is one nami doesn't do"),
            };
            let guards = s.get("guards").and_then(Value::as_array).into_iter().flatten().filter(|g| g.get("condition").and_then(Value::as_str) != Some("on")).map(|g| {
                let there = match g.get("condition").and_then(Value::as_str) {
                    Some("if_exists") => true,
                    Some("unless_exists") => false,
                    other => bail!("a post-install step's condition {other:?} is one nami doesn't know"),
                };
                Ok((at.place(g)?, there))
            }).collect::<Result<Vec<_>>>()?;
            Ok(Step { action, guards })
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fixture(name: &str) -> Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/formulae").join(format!("{name}.json"));
        serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap()
    }

    const SEQUOIA: Platform = Platform { arm: true, macos: (15, 0), linux: false };
    const SONOMA: Platform = Platform { arm: true, macos: (14, 0), linux: false };
    const INTEL: Platform = Platform { arm: false, macos: (14, 0), linux: false };

    #[test]
    fn a_formula_is_read() {
        let f = Formula::read(&fixture("jq"), &SEQUOIA).unwrap();
        assert_eq!((f.name.as_str(), f.version.as_str(), f.pkg_version().as_str(), f.rebuild), ("jq", "1.8.2", "1.8.2", 1));
        assert_eq!(f.dependencies, ["oniguruma"]);
        assert_eq!(f.executables, ["jq"]);
        assert!(!f.mac_only());
        let w = Formula::read(&fixture("wget"), &SEQUOIA).unwrap();
        assert_eq!(w.pkg_version(), "1.25.0_2");
        // Linux's dependencies are a variation, not this Mac's.
        assert!(!w.dependencies.iter().any(|d| d == "util-linux"));
        assert!(Formula::read(&fixture("blueutil"), &SEQUOIA).unwrap().mac_only());
    }

    /// Its own tag's bottle, else one for every Mac, else the newest for an older macOS; never
    /// a newer macOS's, never the other processor's.
    #[test]
    fn the_bottle_is_this_macs() {
        let jq = Formula::read(&fixture("jq"), &SEQUOIA).unwrap();
        assert_eq!(pick(&jq.bottles, &SEQUOIA).map(|b| b.0), Some("arm64_sequoia"));
        assert_eq!(pick(&jq.bottles, &Platform { arm: true, macos: (26, 0), linux: false }).map(|b| b.0), Some("arm64_tahoe"));
        assert_eq!(pick(&jq.bottles, &INTEL).map(|b| b.0), Some("sonoma"));
        assert_eq!(pick(&jq.bottles, &Platform { arm: false, macos: (13, 0), linux: false }).map(|b| b.0), None);
        let ca = Formula::read(&fixture("ca-certificates"), &INTEL).unwrap();
        assert_eq!(pick(&ca.bottles, &INTEL).map(|b| b.0), Some("all"));
        // blueutil has no bottle for macOS 27 yet; Sequoia's would do on 27, and 26's comes first.
        let b = Formula::read(&fixture("blueutil"), &SEQUOIA).unwrap();
        assert_eq!(pick(&b.bottles, &Platform { arm: true, macos: (27, 0), linux: false }).map(|b| b.0), Some("arm64_golden_gate"));
        assert_eq!(pick(&b.bottles, &Platform { arm: true, macos: (12, 0), linux: false }).map(|b| b.0), None);
    }

    #[test]
    fn what_nami_cant_pour_is_said() {
        let o = Formula::read(&fixture("openssl@3"), &SEQUOIA).unwrap();
        assert!(bottle_for(&o, &SEQUOIA, "/opt/homebrew", false).is_ok());
        // Built for /opt/homebrew/Cellar, which an Intel Mac's /usr/local isn't.
        let why = bottle_for(&o, &Platform { arm: true, macos: (15, 0), linux: false }, "/usr/local", false).unwrap_err();
        assert!(why.contains("works only in /opt/homebrew/Cellar"), "{why}");
        // No bottle for Sonoma, nor for Intel.
        let why = bottle_for(&o, &SONOMA, "/opt/homebrew", false).unwrap_err();
        assert!(why.contains("no bottle of it for arm64_sonoma") && why.contains("doesn't compile formulae"), "{why}");
        let mut f = Formula::read(&fixture("jq"), &SEQUOIA).unwrap();
        f.disabled = Some("it's unmaintained".into());
        assert_eq!(bottle_for(&f, &SEQUOIA, "/opt/homebrew", false).unwrap_err(), "Homebrew disabled it (it's unmaintained)");
        f.disabled = None;
        f.post_install_steps = vec![serde_json::json!({"type": "init_data_dir"})];
        assert!(bottle_for(&f, &SEQUOIA, "/opt/homebrew", false).unwrap_err().contains("`init_data_dir`"));
        f.post_install_steps.clear();
        f.pour_only_if = Some("clt_installed".into());
        assert!(bottle_for(&f, &SEQUOIA, "/opt/homebrew", false).unwrap_err().contains("Command Line Tools"));
        assert!(bottle_for(&f, &SEQUOIA, "/opt/homebrew", true).is_ok());
        f.pour_only_if = None;
        f.requirements = vec![Requirement { name: "macos".into(), version: Some("sequoia".into()), contexts: Vec::new() }];
        assert!(bottle_for(&f, &SONOMA, "/opt/homebrew", false).unwrap_err().contains("needs macOS sequoia or newer"));
        f.requirements = vec![Requirement { name: "xcode".into(), version: Some("14.0".into()), contexts: vec!["build".into()] }];
        assert!(bottle_for(&f, &SEQUOIA, "/opt/homebrew", false).is_ok());
        f.requirements = vec![Requirement { name: "linux".into(), ..Default::default() }];
        assert_eq!(bottle_for(&f, &SEQUOIA, "/opt/homebrew", false).unwrap_err(), "it's for Linux");
    }

    /// jq needs oniguruma, poured first; wget's dependencies, each once, before wget.
    #[test]
    fn a_plan_has_each_dependency_first() {
        let jq = Formula::read(&fixture("jq"), &SEQUOIA).unwrap();
        let mut asked = Vec::new();
        let p = plan(&jq, &SEQUOIA, "/opt/homebrew", false, |n| {
            asked.push(n.to_string());
            Formula::read(&fixture(n), &SEQUOIA)
        })
        .unwrap();
        assert_eq!(asked, ["oniguruma"]);
        assert_eq!(p.kegs.iter().map(|k| (k.name.as_str(), k.version.as_str())).collect::<Vec<_>>(), [("oniguruma", "6.9.10"), ("jq", "1.8.2")]);
        let top = p.top().unwrap();
        assert_eq!(top.sha256, jq.bottles["arm64_sequoia"].sha256);
        assert_eq!(top.cellar, ":any");
        // openssl@3 needs ca-certificates; its own bottle has the Cellar built in.
        let o = Formula::read(&fixture("openssl@3"), &SEQUOIA).unwrap();
        let p = plan(&o, &SEQUOIA, "/opt/homebrew", false, |n| Formula::read(&fixture(n), &SEQUOIA)).unwrap();
        assert_eq!(p.kegs.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["ca-certificates", "openssl@3"]);
        assert_eq!(p.kegs[1].cellar, "/opt/homebrew/Cellar");
        // A dependency that can't be poured names the chain.
        let e = plan(&o, &SONOMA, "/opt/homebrew", false, |n| Formula::read(&fixture(n), &SONOMA)).unwrap_err().to_string();
        assert!(e.starts_with("openssl@3: Homebrew has no bottle"), "{e}");
        let mut a = jq.clone();
        a.name = "a".into();
        a.dependencies = vec!["b".into()];
        let e = plan(&a, &SEQUOIA, "/opt/homebrew", false, |n| {
            let mut f = jq.clone();
            f.name = n.into();
            f.dependencies = vec![if n == "b" { "c" } else { "a" }.into()];
            Ok(f)
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("go round in a circle (a → b → c → a)"), "{e}");
    }

    /// On Linux: its own bottle and dependencies, nothing that's a Mac's alone.
    #[test]
    fn linux_pours_its_own_bottles() {
        const LINUX: Platform = Platform { arm: false, macos: (0, 0), linux: true };
        let prefix = default_prefix(&LINUX);
        let jq = Formula::read(&fixture("jq"), &LINUX).unwrap();
        assert_eq!(bottle_for(&jq, &LINUX, prefix, false).unwrap().0, "x86_64_linux");
        assert_eq!(bottle_for(&jq, &Platform { arm: true, ..LINUX }, prefix, false).unwrap().0, "arm64_linux");
        assert_eq!(bottle_for(&Formula::read(&fixture("blueutil"), &LINUX).unwrap(), &LINUX, prefix, false).unwrap_err(), "it's for Macs");
        assert!(Formula::read(&fixture("wget"), &LINUX).unwrap().dependencies.iter().any(|d| d == "util-linux"));
        // What a Mac has itself is Homebrew's here; what's only for building it isn't needed.
        let mut v = fixture("jq");
        v["keg_only"] = true.into();
        v["keg_only_reason"] = serde_json::json!({"reason": ":shadowed_by_macos", "explanation": ""});
        assert!(!Formula::read(&v, &LINUX).unwrap().keg_only && Formula::read(&v, &SEQUOIA).unwrap().keg_only);
        v["uses_from_macos"] = serde_json::json!(["bzip2", {"python": "build"}, {"unzip": ["build", "test"]}, {"expat": "no_linkage"}, "oniguruma"]);
        assert_eq!(Formula::read(&v, &LINUX).unwrap().dependencies, ["oniguruma", "bzip2", "expat"]);
        assert_eq!(Formula::read(&v, &SEQUOIA).unwrap().dependencies, ["oniguruma"]);
        let mut f = jq.clone();
        f.bottles.retain(|t, _| !t.ends_with("_linux"));
        assert_eq!(bottle_for(&f, &LINUX, prefix, false).unwrap_err(), "Homebrew has it only for Macs");
        // GCC, for the programs that need its libraries; not for itself.
        let mut gcc = jq.clone();
        gcc.name = "gcc".into();
        gcc.dependencies.clear();
        gcc.post_install_steps = vec![serde_json::json!({"type": "configure_gcc_runtime"})];
        assert!(bottle_for(&gcc, &SEQUOIA, "/opt/homebrew", false).is_err());
        let mut needs = jq.clone();
        needs.dependencies = vec!["gcc".into()];
        assert_eq!(plan(&needs, &LINUX, prefix, false, |_| Ok(gcc.clone())).unwrap().kegs.len(), 2);
        // By another of its names, and once however it's named.
        needs.dependencies = vec!["gnu-cc".into(), "gcc".into()];
        assert_eq!(plan(&needs, &LINUX, prefix, false, |_| Ok(gcc.clone())).unwrap().kegs.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["gcc", "jq"]);
        assert!(plan(&gcc, &LINUX, prefix, false, |_| bail!("none")).unwrap_err().to_string().contains("nixpkgs has it"));
    }

    #[test]
    fn a_steps_paths_and_permissions() {
        assert!(glob("npm-*", "npm-ls.1") && glob("{npm,npx}*", "npx.1") && glob("*.so.*", "a.so.1") && !glob("a*a", "a") && !glob("npm-*", "xnpm-"));
        assert_eq!((Mode::parse("0755").unwrap(), Mode::parse("u+w").unwrap(), Mode::parse("go-rx").unwrap()), (Mode::Set(0o755), Mode::Add(0o200), Mode::Take(0o055)));
        assert_eq!(Mode::Set(0o700).of(0o100644), 0o100700);
        for bad in ["4755", "u+s", "", "x"] {
            assert!(Mode::parse(bad).is_err(), "{bad}");
        }
        let at = Places { prefix: Path::new("/opt/homebrew"), keg: Path::new("/opt/homebrew/Cellar/x/1"), name: "x", linux: false };
        for whole in ["{{HOMEBREW_PREFIX}}", "{{HOMEBREW_PREFIX}}/lib", "{{etc}}"] {
            assert!(steps(&[serde_json::json!({"type": "remove", "recursive": true, "paths": [{"path": whole}]})], &at).is_err(), "{whole}");
        }
    }

    #[test]
    fn post_install_steps_are_read_as_data() {
        let (prefix, keg) = (Path::new("/opt/homebrew"), Path::new("/opt/homebrew/Cellar/ca-certificates/2026-12-03"));
        let at = Places { prefix, keg, name: "ca-certificates", linux: false };
        let ca = Formula::read(&fixture("ca-certificates"), &SEQUOIA).unwrap();
        let s = steps(&ca.post_install_steps, &at).unwrap();
        assert_eq!(s, [Step { action: Action::Run { program: keg.join("libexec/post-install"), args: vec![format!("{}/share/ca-certificates/cacert.pem", keg.display()), "/opt/homebrew/etc/ca-certificates/cert.pem".into()] }, guards: Vec::new() }]);
        let o = Formula::read(&fixture("openssl@3"), &SEQUOIA).unwrap();
        let okeg = Path::new("/opt/homebrew/Cellar/openssl@3/3.5.10");
        let s = steps(&o.post_install_steps, &Places { prefix, keg: okeg, name: "openssl@3", linux: false }).unwrap();
        assert_eq!(s[0].action, Action::Symlink { source: "/opt/homebrew/etc/ca-certificates/cert.pem".into(), target: "/opt/homebrew/etc/openssl@3/cert.pem".into(), force: true });
        let guarded = serde_json::json!([{"path": {"base": "var", "path": "cayley"}, "guards": [{"base": "var", "path": "cayley", "condition": "unless_exists", "id": "1"}], "type": "mkdir_p"}]);
        let s = steps(guarded.as_array().unwrap(), &at).unwrap();
        assert_eq!(s[0], Step { action: Action::Mkdir("/opt/homebrew/var/cayley".into()), guards: vec![("/opt/homebrew/var/cayley".into(), false)] });
        // Nothing outside the prefix, no program but the keg's own, no place nami doesn't know.
        for bad in [
            serde_json::json!({"type": "touch", "path": {"path": "/etc/passwd"}}),
            serde_json::json!({"type": "touch", "path": {"base": "var", "path": "../../../etc/x"}}),
            serde_json::json!({"type": "run", "command": {"base": "etc", "path": "x"}}),
            serde_json::json!({"type": "touch", "path": {"path": "{{user}}/x"}}),
        ] {
            assert!(steps(&[bad.clone()], &at).is_err(), "{bad}");
        }
    }
}
