//! What the window asks nami for, by running the nami command (`NAMI`, else the `nami` on
//! PATH) and reading its JSON.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use serde::Deserialize;

pub fn nami() -> Command {
    Command::new(program())
}

/// The nami command: `NAMI` (or tray's `TRAY`), else the `nami` on PATH, else
/// `tray` (a session started before nami came, its PATH tray's).
pub fn program() -> std::ffi::OsString {
    if let Some(p) = std::env::var_os("NAMI").or_else(|| std::env::var_os("TRAY")) {
        return p;
    }
    let on_path = |name: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    if on_path("nami") || !on_path("tray") { "nami".into() } else { "tray".into() }
}

/// How many packages this computer can install, from the head of nami's index.idx: "NAMIIDX1",
/// the total as a little-endian u32 at byte 80, and at 84 how many this computer can install
/// (0 from a nami before 0.22: then the total, where all are installable). Read once.
pub fn catalog_count() -> Option<u32> {
    static COUNT: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *COUNT.get_or_init(|| {
        use std::io::Read;
        let root = std::env::var_os("NAMI_ROOT").map(PathBuf::from).unwrap_or_else(|| "/".into());
        // /nami (its catalog in state/catalog in nami's layout, src/layout.rs), or the older folders
        // (also on a computer whose `/` can't hold it).
        ["nami/state/catalog/index.idx", "nix/var/nami/state/catalog/index.idx", "nami/index.idx", "nix/var/nami/index.idx", "nix/var/tray/index.idx"].iter().find_map(|p| {
            let mut head = [0u8; 88];
            std::fs::File::open(root.join(p)).ok()?.read_exact(&mut head).ok()?;
            (&head[..8] == b"NAMIIDX1").then_some(())?;
            let at = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
            match at(84) {
                0 if SOME_NOT_INSTALLABLE => None,
                0 => Some(at(80)),
                n => Some(n),
            }
        })
    })
}

/// A computer whose catalog has packages it can't install: a Mac, and ARM Linux.
const SOME_NOT_INSTALLABLE: bool = cfg!(target_os = "macos") || cfg!(all(target_os = "linux", target_arch = "aarch64"));

/// A catalog's size as said to people, counted: "146,202". None for one too small to be the
/// real catalog (a test's).
pub fn count_said(n: u32) -> Option<String> {
    if n < 1000 {
        return None;
    }
    let digits = n.to_string();
    let mut said = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            said.push(',');
        }
        said.push(c);
    }
    Some(said)
}

/// This computer's catalog, counted ("146,202"); None when it doesn't say (a figure from before
/// would be a guess).
pub fn catalog_size_said() -> Option<String> {
    catalog_count().and_then(count_said)
}

pub fn search_said() -> String {
    let size = catalog_size_said().map(|s| format!("{s} ")).unwrap_or_default();
    if crate::look::MAC { format!("Search {size}apps and tools, and Mac apps") } else { format!("Search {size}apps and tools") }
}

#[cfg(test)]
#[test]
fn the_question_says_what_the_packages_it_lists_do() {
    let s: Shown = serde_json::from_str(r#"{"address":"github:ada/x/packages/a","effects":[],"includes":[{"address":"github:ada/x/packages/b","effects":[{"kind":"setting","key":"setuid","text":"setuid root: bin/x"}]}]}"#).unwrap();
    assert_eq!(s.lines().iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(), ["github:ada/x/packages/b: setuid root: bin/x"]);
}

#[cfg(test)]
#[test]
fn a_catalogs_size_counted() {
    assert_eq!(count_said(146_202).as_deref(), Some("146,202"));
    assert_eq!(count_said(87_731).as_deref(), Some("87,731"));
    assert_eq!(count_said(1_460_000).as_deref(), Some("1,460,000"));
    assert_eq!(count_said(1_000).as_deref(), Some("1,000"));
    assert_eq!(count_said(12), None);
}

/// A nami file's endings: the one nami writes, in its own language, first; YAML's from before it;
/// and tray's (src/oldnames.rs).
const ENDINGS: [&str; 4] = [".nami", ".nami.yaml", ".nami.yml", ".tray"];

/// `name` without its nami ending.
fn stem(name: &str) -> Option<&str> {
    ENDINGS.iter().find_map(|e| name.strip_suffix(e)).filter(|s| !s.is_empty())
}

pub fn is_nami_file(name: &str) -> bool {
    stem(name).is_some()
}

/// Where `path` (user.nami) is, under whichever of its names it has, as nami reads them
/// (src/oldnames.rs): user.nami, then YAML's user.nami.yaml and user.nami.yml, and tray's user.tray;
/// system.nami was computer.nami until 0.19, and tray's computer.tray. A user.nami in YAML gives way
/// to a user.nami.yaml, which took its place. None there: `path`.
pub fn existing(path: PathBuf) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let Some(stem) = stem(name).map(|s| if s == "computer" { "system" } else { s }) else { return path };
    let mut names: Vec<String> = ENDINGS[..3].iter().map(|e| format!("{stem}{e}")).collect();
    match stem {
        "system" => names.extend(["computer.nami".to_string(), "computer.tray".to_string()]),
        _ => names.push(format!("{stem}.tray")),
    }
    let all: Vec<PathBuf> = names.iter().map(|n| path.with_file_name(n)).collect();
    let in_language = |p: &Path| std::fs::read_to_string(p).is_ok_and(|t| crate::lang::is(&t));
    if let Some(yaml) = all[1..3].iter().find(|p| p.exists() && !in_language(&all[0])) {
        return yaml.clone();
    }
    all.iter().find(|p| p.exists()).or_else(|| all.iter().find(|p| p.symlink_metadata().is_ok())).cloned().unwrap_or(path)
}

/// The name nami writes `path` under (user.nami), when it has another (user.nami.yaml).
pub fn renamed(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = stem(name)?;
    let new = format!("{}.nami", if stem == "computer" { "system" } else { stem });
    (new != name).then_some(new)
}

/// What a nami file says, in nami's language or in YAML, tray's `trayos:` read as `namios:`, as nami reads it.
pub fn yaml(text: &str) -> Result<serde_yaml::Value, serde_yaml::Error> {
    let mut v: serde_yaml::Value = crate::lang::read(text)?;
    if let Some(m) = v.as_mapping_mut() {
        if let Some(old) = m.remove("trayos") {
            match m.get_mut("namios") {
                Some(new) => under(new, old),
                None => {
                    m.insert("namios".into(), old);
                }
            }
        }
    }
    Ok(v)
}

fn under(new: &mut serde_yaml::Value, old: serde_yaml::Value) {
    if let (Some(n), serde_yaml::Value::Mapping(o)) = (new.as_mapping_mut(), old) {
        for (k, v) in o {
            match n.get_mut(&k) {
                Some(have) => under(have, v),
                None => {
                    n.insert(k, v);
                }
            }
        }
    }
}

pub fn json<T: for<'a> Deserialize<'a>>(args: &[&str]) -> Result<T, String> {
    let out = nami().args(args).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("nami {}: {e}", args.join(" ")))
}

#[derive(Deserialize, Clone)]
pub struct Example {
    pub name: String,
    /// Sets up the system (a service, /etc, drivers): only ever the system's (`computer` before 0.19).
    #[serde(default, alias = "computer")]
    pub system: bool,
}

/// What `nami new --json` lists: computers to start from, packages, and project starters and services.
#[derive(Deserialize, Clone)]
pub struct Examples {
    pub computers: Vec<Example>,
    pub packages: Vec<Example>,
    #[serde(default)]
    pub projects: Vec<Example>,
    #[serde(default)]
    pub services: Vec<Example>,
}

impl Examples {
    pub fn has(&self, name: &str) -> bool {
        self.computers.iter().chain(&self.packages).any(|x| x.name == name)
    }

    /// Whether installing `name` sets up the computer (docker, steam), so it's for everyone.
    pub fn sets_up_system(&self, name: &str) -> bool {
        self.computers.iter().chain(&self.packages).any(|x| x.name == name && x.system)
    }
}

pub fn examples() -> Result<Examples, String> {
    json(&["new", "--json"])
}

#[derive(Deserialize, Clone)]
pub struct Found {
    pub attr: String,
    pub description: Option<String>,
    /// An app (it has a menu entry), not a command.
    #[serde(default)]
    pub app: bool,
    #[serde(default)]
    pub installed: bool,
    pub icon: Option<PathBuf>,
    #[serde(default)]
    pub version: String,
    pub homepage: Option<String>,
    pub license: Option<String>,
    #[serde(default)]
    pub unfree: bool,
    /// Built on the computer: the binary cache doesn't have it.
    #[serde(default)]
    pub builds_here: bool,
    /// The app's own name ("GIMP"), its line and a few sentences about it.
    pub title: Option<String>,
    pub summary: Option<String>,
    pub about: Option<String>,
    /// Its screenshots: files, from `info` (URLs from `search`).
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub desktop: Vec<String>,
    /// Its kinds: `nami search --category` keys ("graphics").
    #[serde(default)]
    pub categories: Vec<String>,
    /// Where it's from when not the catalog: `flathub` (attr `flathub:<app id>`).
    #[serde(default)]
    pub source: Option<String>,
    /// Who makes it, when it's not nixpkgs' (Flathub's: its developer).
    #[serde(default)]
    pub publisher: Option<String>,
    /// Why nami can't install it here (one of Homebrew's casks that needs a .pkg, a newer
    /// macOS...): said where Install would be.
    #[serde(default)]
    pub unavailable: Option<String>,
    /// The package's own name (`fzf`): a community package's, whose attr is its address.
    #[serde(default, rename = "name")]
    pub package: Option<String>,
    /// A community package's: its repo and what the index found it does.
    #[serde(default)]
    pub community: Option<CommunityInfo>,
    /// What it does besides installing its program, and its row's tags for that ("service",
    /// "system files", "shell init", "builds"); none for a plain package.
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub effect_tags: Vec<String>,
    /// The same app from another source: `flathub:org.gimp.GIMP`, `cask:gimp`, or on one of
    /// those, the catalog's name. Its page offers each.
    #[serde(default)]
    pub also: Vec<String>,
    /// The same program from each source this computer installs from, the recommended first
    /// (nixpkgs', Flathub's, Homebrew's, the AUR's), as namios.dev's search has it (`nami
    /// search`'s `same`). Empty: it's from one source alone.
    #[serde(default)]
    pub same: Vec<String>,
}

/// Where the package at `address` comes from: `flathub:`, `cask:` or `formula:` (Homebrew's),
/// `appstore:`, `aur:` or the catalog's.
pub fn origin_of(address: &str) -> Origin {
    if address.starts_with("flathub:") {
        Origin::Flathub
    } else if address.starts_with("cask:") || address.starts_with("formula:") {
        Origin::Homebrew
    } else if address.starts_with("appstore:") {
        Origin::AppStore
    } else if is_aur(address) {
        Origin::Aur
    } else {
        Origin::Nixpkgs
    }
}

/// Each program from more than one source once (`same`, by its recommended package), where
/// the first of its packages is: the recommended one's row when the list has it, else that
/// first one's. `of` gives each its address and its program's packages.
pub fn one_each<T>(list: Vec<T>, of: impl Fn(&T) -> (&str, &[String])) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for t in list {
        let (key, recommended) = {
            let (address, same) = of(&t);
            match same.first().filter(|_| same.len() > 1) {
                Some(first) => (first.clone(), address == first),
                None => {
                    out.push(t);
                    continue;
                }
            }
        };
        match at.get(&key) {
            Some(&k) => {
                if recommended && of(&out[k]).0 != key {
                    out[k] = t;
                }
            }
            None => {
                at.insert(key, out.len());
                out.push(t);
            }
        }
    }
    out
}

/// What the community index says of a package (`nami search`'s `community`).
#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct CommunityInfo {
    pub repo: String,
    pub path: String,
    pub commit: String,
    pub committed: String,
    pub stars: u64,
    pub builds: bool,
    pub services: Vec<String>,
    pub sets_up: Vec<String>,
    pub downloads: Vec<String>,
    pub forked_from: Option<String>,
    pub forks: u64,
    pub tested: Vec<String>,
    /// Its kinds, for Discover: `self-hosting`, `shell`, `developer`, `newer`.
    pub kinds: Vec<String>,
    /// The catalog's version of the same name, when it has one (a newer package's).
    pub catalog_version: Option<String>,
    /// Where it builds (`x86_64-linux`, `aarch64-darwin`...); none said: from source, anywhere.
    pub systems: Vec<String>,
    /// Its own files at the tested commit (package.nami, checks.nami), by name; and
    /// those too big to carry ("big.patch (80 KB, over 64 KB)").
    pub files: std::collections::BTreeMap<String, String>,
    pub files_left_out: Vec<String>,
    /// The component for namiOS's desktop it installs.
    #[serde(rename = "plugin")]
    pub component: Option<ListedComponent>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct ListedComponent {
    pub name: String,
    pub places: Vec<String>,
}

impl CommunityInfo {
    /// It builds on a Mac and on Linux: said on its card.
    pub fn mac_and_linux(&self) -> bool {
        self.systems.is_empty() || (self.systems.iter().any(|s| s.ends_with("-darwin")) && self.systems.iter().any(|s| s.ends_with("-linux")))
    }
}

/// Where a package comes from, shown by its source's mark.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Nixpkgs,
    Homebrew,
    Flathub,
    /// Someone's package on GitHub, listed by the community index.
    Community,
    /// Apps the catalog's publisher builds and serves.
    Nami,
    /// The Arch User Repository: built here from someone's PKGBUILD.
    Aur,
    /// The Mac App Store (`appstore:<id>`): installed by the App Store, through mas.
    AppStore,
}

impl Origin {
    /// Its mark, for `icons::source_mark`.
    pub fn mark(self) -> &'static str {
        match self {
            Origin::Nixpkgs => "nixos",
            Origin::Homebrew => "homebrew",
            Origin::Flathub => "flathub",
            Origin::Community => "github",
            Origin::Nami => "mark",
            Origin::Aur => "arch",
            Origin::AppStore => "appstore",
        }
    }

    /// Its tooltip and accessible name.
    pub fn said(self) -> &'static str {
        match self {
            Origin::Nixpkgs => "From nixpkgs",
            Origin::Homebrew => "From Homebrew",
            Origin::Flathub => "From Flathub",
            Origin::Community => "From the community, on GitHub",
            Origin::Nami => "From nami",
            Origin::Aur => "From the AUR",
            Origin::AppStore => "From the Mac App Store",
        }
    }

    /// Its name, as the source filter and a page say it.
    pub fn name(self) -> &'static str {
        match self {
            Origin::Nixpkgs => "nixpkgs",
            Origin::Homebrew => "Homebrew",
            Origin::Flathub => "Flathub",
            Origin::Community => "Community",
            Origin::Nami => "nami",
            Origin::Aur => "AUR",
            Origin::AppStore => "App Store",
        }
    }
}

/// What a package does besides installing its program (`effects` in `nami search` and
/// `nami package show`): its services, files, shell lines, groups, build and source.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Effect {
    Unit {
        #[serde(default)]
        scope: String,
        name: String,
        #[serde(default)]
        enabled: bool,
        #[serde(default)]
        starts: Option<String>,
        #[serde(default)]
        runs_as: Option<String>,
    },
    Launchd {
        name: String,
        #[serde(default)]
        starts: Option<String>,
    },
    File {
        path: String,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        owner: Option<String>,
        #[serde(default)]
        dropin: bool,
        /// Where its content is copied from (`source:`), as the package writes it.
        #[serde(default)]
        source: Option<String>,
    },
    Shell {
        #[serde(default)]
        shells: Vec<String>,
        #[serde(default)]
        lines: std::collections::BTreeMap<String, String>,
    },
    Group {
        name: String,
        #[serde(default)]
        members: Option<String>,
    },
    Build {
        #[serde(default)]
        with: Option<String>,
        #[serde(default)]
        extends: Option<String>,
    },
    Download {
        #[serde(default)]
        host: String,
        #[serde(default)]
        url: String,
    },
    Source {
        address: String,
        #[serde(default)]
        commit: String,
        #[serde(default)]
        reviewed: bool,
    },
    /// Anything else its setup changes, said exactly: a setuid program, login rules, boot...
    Setting {
        #[serde(default)]
        key: String,
        text: String,
    },
    /// One a newer nami knows: left out.
    #[serde(other)]
    Other,
}

impl Effect {
    /// Its line, exactly as nami says it (`nami package show`).
    pub fn line(&self) -> Option<String> {
        Some(match self {
            Effect::Unit { scope, name, enabled, starts, runs_as } => {
                let mut how = Vec::new();
                if *enabled {
                    how.push("enabled".to_string());
                }
                match starts.as_deref() {
                    Some("boot") => how.push("started at boot".into()),
                    Some("login") => how.push("started at login".into()),
                    Some("socket") => how.push("started by its socket".into()),
                    Some(t) if t.starts_with("timer") => how.push(format!("started by a timer ({})", t.trim_start_matches("timer").trim_start_matches(':').trim())),
                    Some(other) => how.push(format!("started at {other}")),
                    None => {}
                }
                if let Some(who) = runs_as {
                    how.push(format!("runs as {who}"));
                }
                let scope = if scope == "user" { "user" } else { "system" };
                if how.is_empty() { format!("systemd {scope} unit {name}") } else { format!("systemd {scope} unit {name} — {}", how.join(", ")) }
            }
            Effect::Launchd { name, starts } => match starts.as_deref() {
                Some(s) => format!("launchd agent {name} — started at {s}"),
                None => format!("launchd agent {name}"),
            },
            Effect::File { path, mode, owner, dropin, source } => {
                let what = if *dropin { "drop-in" } else { "writes" };
                let how: Vec<&str> = [mode.as_deref(), owner.as_deref()].into_iter().flatten().collect();
                let from = source.as_deref().map(|s| format!(", copied from {s}")).unwrap_or_default();
                if how.is_empty() { format!("{what} {path}{from}") } else { format!("{what} {path} ({}){from}", how.join(" ")) }
            }
            Effect::Shell { shells, lines } => {
                let first = shells.iter().find_map(|s| lines.get(s)).or_else(|| lines.values().next()).cloned().unwrap_or_default();
                format!("shell init ({}): {first}", shells.join(", "))
            }
            Effect::Group { name, members } => match members {
                Some(m) => format!("group {name} created; {m} added"),
                None => format!("group {name} created"),
            },
            Effect::Build { with, extends } => match (with, extends) {
                (_, Some(e)) => format!("built on this computer: nixpkgs' {e} with changes"),
                (Some(w), None) => format!("built from source on this computer ({w})"),
                (None, None) => "built from source on this computer".into(),
            },
            Effect::Download { host, url } => format!("downloads from {}", if host.is_empty() { url } else { host }),
            Effect::Source { address, commit, reviewed } => {
                let at = if commit.is_empty() { String::new() } else { format!(" @ {}", commit.chars().take(7).collect::<String>()) };
                format!("source {address}{at}{}", if *reviewed { "" } else { ", not reviewed by nami" })
            }
            Effect::Setting { text, .. } => text.clone(),
            Effect::Other => return None,
        })
    }

    /// Its glyph, beside its line.
    pub fn glyph(&self) -> &'static str {
        match self {
            Effect::Unit { .. } | Effect::Launchd { .. } => "server",
            Effect::File { .. } => "file",
            Effect::Shell { .. } => "terminal",
            Effect::Group { .. } => "people",
            Effect::Build { .. } => "hammer",
            Effect::Download { .. } => "download",
            Effect::Source { .. } => "git-commit",
            Effect::Setting { .. } => "settings",
            Effect::Other => "package",
        }
    }

    /// What removing it takes away, said in the remove question: units stopped and removed,
    /// files removed, groups removed. None for what leaves nothing behind.
    pub fn removed(&self) -> Option<String> {
        Some(match self {
            Effect::Unit { scope, name, .. } => format!("stops and removes the {} unit {name}", if scope == "user" { "user" } else { "system" }),
            Effect::Launchd { name, .. } => format!("stops and removes the launchd agent {name}"),
            Effect::File { path, .. } => format!("removes {path}"),
            Effect::Shell { shells, .. } => format!("removes its shell init ({})", shells.join(", ")),
            Effect::Group { name, .. } => format!("removes the group {name}"),
            Effect::Setting { text, .. } => format!("undoes: {text}"),
            _ => return None,
        })
    }
}

/// A package's effects as the question and its page list them: in nami's order, each line once.
pub fn effect_lines(effects: &[Effect]) -> Vec<(&'static str, String)> {
    effects.iter().filter_map(|e| e.line().map(|l| (e.glyph(), l))).collect()
}

impl Found {
    /// Where it comes from: its source, or nixpkgs (the catalog's own), or nami (an app the
    /// catalog's publisher builds), as nami's own search tags it (src/show.rs, source_tag).
    pub fn origin(&self) -> Origin {
        match self.source.as_deref() {
            _ if self.community() => Origin::Community,
            _ if self.cask() || self.formula() => Origin::Homebrew,
            _ if self.appstore() => Origin::AppStore,
            _ if self.flathub() => Origin::Flathub,
            _ if self.aur() => Origin::Aur,
            None if self.publisher.is_some() => Origin::Nami,
            _ => Origin::Nixpkgs,
        }
    }

    /// Where it's from, said on its page: "From nixpkgs", "Community · ada/nami-packages".
    pub fn from_said(&self) -> String {
        match self.origin() {
            Origin::Community => format!("Community · {}", self.repo().unwrap_or_default()),
            Origin::Aur => "From the AUR".into(),
            o => format!("From {}", o.name()),
        }
    }

    /// It does more than install its program: a service, files, shell lines, a build.
    pub fn has_effects(&self) -> bool {
        !self.effects.is_empty() || !self.effect_tags.is_empty()
    }

    /// A community package: someone's repo on GitHub, listed but not reviewed by nami.
    pub fn community(&self) -> bool {
        self.source.as_deref() == Some("community") || self.attr.starts_with("github:")
    }

    /// The repo a community package is from (`ada/nami-packages`).
    pub fn repo(&self) -> Option<String> {
        if let Some(c) = self.community.as_ref().filter(|c| !c.repo.is_empty()) {
            return Some(c.repo.clone());
        }
        let rest = self.attr.strip_prefix("github:")?;
        let mut parts = rest.split('/');
        Some(format!("{}/{}", parts.next()?, parts.next()?))
    }

    pub fn flathub(&self) -> bool {
        self.source.as_deref() == Some("flathub") || self.attr.starts_with("flathub:")
    }

    /// From the AUR (`aur:<name>`): built here from its PKGBUILD, which nami hasn't reviewed.
    pub fn aur(&self) -> bool {
        is_aur(&self.attr) || self.source.as_deref() == Some("aur")
    }

    pub fn cask(&self) -> bool {
        self.source.as_deref() == Some("cask") || self.attr.starts_with("cask:")
    }

    /// One of Homebrew's formulae (`formula:<name>`): a command-line tool poured into its prefix.
    pub fn formula(&self) -> bool {
        self.source.as_deref() == Some("formula") || self.attr.starts_with("formula:")
    }

    /// A Mac App Store app (`appstore:<id>`): installed and updated by the App Store.
    pub fn appstore(&self) -> bool {
        self.source.as_deref() == Some("appstore") || self.attr.starts_with("appstore:")
    }

    pub fn name(&self) -> String {
        // A community package's folder's name (`fzf` in github:ada/nami-packages/packages/fzf).
        let folder = || self.attr.trim_end_matches('/').rsplit('/').next().map(String::from);
        let own = self.package.clone().or_else(folder).filter(|_| self.community());
        // An AUR package by its name (`spotifast-bin`); its mark says it's the AUR's.
        let aur = self.attr.strip_prefix("aur:").filter(|_| self.aur()).map(String::from);
        self.title.clone().or(own).or(aur).unwrap_or_else(|| self.attr.clone())
    }

    pub fn line(&self) -> String {
        self.summary.clone().or_else(|| self.description.clone()).unwrap_or_default()
    }
}

/// The catalog's names for apps ("GIMP"), short enough for a tile, and their menu entries.
pub fn names(attrs: &[String]) -> Vec<Found> {
    let mut args = vec!["info"];
    args.extend(attrs.iter().map(String::as_str));
    args.push("--json");
    let mut found: Vec<Found> = json(&args).unwrap_or_default();
    for f in &mut found {
        f.title = f.title.as_ref().map(|t| short_name(&f.attr, t));
    }
    found
}

/// A long name whose initials are the package's name, shortened: GNU Image Manipulation Program is GIMP.
fn short_name(attr: &str, title: &str) -> String {
    let initials: String = title.split_whitespace().filter_map(|w| w.chars().next()).collect();
    if title.len() > 18 && initials.eq_ignore_ascii_case(attr) { initials.to_uppercase() } else { title.to_string() }
}

pub fn search(term: &str) -> Result<Vec<Found>, String> {
    json(&["search", term, "--json"])
}

/// Every package for `term`, commands too. Casks come apart, from `search_flathub`.
pub fn search_all(term: &str) -> Result<Vec<Found>, String> {
    let found: Vec<Found> = json(&["search", term, "--all", "--json"])?;
    Ok(found.into_iter().filter(|f| !f.cask()).collect())
}

/// Flathub's apps for `term`, minus those the catalog has (its build is the one to have).
/// Slower: it asks Flathub once a day. On a Mac, Homebrew's casks instead.
pub fn search_flathub(term: &str) -> Result<Vec<Found>, String> {
    if crate::look::MAC {
        let found: Vec<Found> = json(&["search", term, "--json"])?;
        return Ok(found.into_iter().filter(Found::cask).collect());
    }
    let found: Vec<Found> = json(&["search", term, "--flathub", "--json"])?;
    Ok(found.into_iter().filter(Found::flathub).collect())
}

/// The AUR's packages for `term` (`nami search --source aur`: the AUR's own search), minus
/// those of a name the catalog has. Only where nami builds them (x86_64 Linux); slower than
/// the catalog, so asked after it.
pub fn search_aur(term: &str) -> Result<Vec<Found>, String> {
    if !aur_here() {
        return Ok(Vec::new());
    }
    let found: Vec<Found> = json(&["search", term, "--source", "aur", "--json"])?;
    Ok(found.into_iter().filter(Found::aur).collect())
}

/// Whether this computer builds AUR packages: x86_64 Linux.
pub fn aur_here() -> bool {
    cfg!(target_os = "linux") && std::env::consts::ARCH == "x86_64"
}

/// `aur:<name>`, as nami lists an AUR package.
pub fn is_aur(attr: &str) -> bool {
    attr.starts_with("aur:")
}

/// `cask:owner/tap/token`: a cask from someone's tap.
pub fn is_tap_cask(attr: &str) -> bool {
    attr.strip_prefix("cask:").is_some_and(|t| t.split('#').next().unwrap_or(t).split('/').count() == 3)
}

/// A yes to a cask's file or steps, `cask:<token>#approved=<commit>-<digest>` (a tap's, or Homebrew's own): nami installs
/// that cask by running them, so it's installed at exactly this yes, as an AUR package is.
pub fn is_file_yes(token: &str) -> bool {
    token.starts_with("cask:") && token.split_once("#approved=").is_some_and(|(_, s)| s.contains('-'))
}

/// A yes to a community package at the commit its question showed
/// (`github:owner/repo/packages/x#approved=<commit>`).
pub fn is_community_yes(token: &str) -> bool {
    token.starts_with("github:") && token.contains("#approved=")
}

#[cfg(test)]
#[test]
fn a_taps_cask_and_a_yes_to_its_file() {
    let (c, d) = ("a".repeat(40), "b".repeat(16));
    assert!(is_tap_cask("cask:nikitabobko/tap/aerospace") && !is_tap_cask("cask:rectangle") && !is_tap_cask("aur:yay") && !is_tap_cask("cask:ada/x"));
    assert!(is_tap_cask(&format!("cask:nikitabobko/tap/aerospace#approved={c}")));
    assert!(is_file_yes(&format!("cask:nikitabobko/tap/aerospace#approved={c}-{d}")));
    assert!(!is_file_yes(&format!("cask:nikitabobko/tap/aerospace#approved={c}")), "a yes to a commit alone: applied as before");
    assert!(!is_file_yes(&format!("aur:yay#approved={c}-{d}")) && !is_file_yes("cask:nikitabobko/tap/aerospace"));
    assert!(is_file_yes(&format!("cask:zoom#approved={c}-{d}")), "Homebrew's own, with a yes to its steps");
}

/// Said when an AUR package wasn't built for want of a yes here (`AUR_NEEDS_OK`), or the yes
/// was to commits that moved on since (`AUR_MOVED`): Try Again asks again.
pub const AUR_NEEDS_OK: &str = "needs your OK before it's built";
pub const AUR_MOVED: &str = "changed after you were asked";

/// nami's refusal to build an AUR package without a yes (its file lists it, nobody was asked
/// here), or at a yes to commits that moved on: said plainly, with what to do in Settings, in
/// place of the terminal's question and command.
pub fn aur_unsaid(said: &[String]) -> Option<String> {
    let entry = |l: &str, words: &str| -> Option<String> {
        let (before, _) = l.split_once(words)?;
        before.rsplit(' ').next().filter(|e| is_aur(e)).map(String::from)
    };
    for l in said.iter().rev() {
        if let Some(e) = entry(l, " needs a yes to what's above before it's built") {
            return Some(format!("{e} {AUR_NEEDS_OK}. Find it in Get Apps and click Install to read what it does first. Nothing was changed."));
        }
        if let Some(e) = entry(l, " at commit ").filter(|_| l.contains("than those said yes to")) {
            return Some(format!("{e} {AUR_MOVED}. Click Try Again to read what it does now. Nothing was changed."));
        }
    }
    None
}

/// What a package does, before it's installed or removed (`nami package show`): a catalog
/// name's (nami's own setup for it, if any) or a community package's, from its repo's newest
/// commit.
#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Shown {
    pub address: String,
    pub repo: String,
    pub commit: String,
    pub name: String,
    pub version: String,
    /// In the community index (false: a repo nobody listed).
    pub listed: bool,
    pub builds: bool,
    pub build_system: Option<String>,
    pub downloads: Vec<String>,
    pub deps: Vec<String>,
    pub services: Vec<String>,
    /// The paths it writes.
    pub files: Vec<String>,
    pub groups: Vec<String>,
    pub other: Vec<String>,
    /// It goes into system.nami, so its services and files are root's.
    pub as_root: bool,
    pub file: String,
    pub forked_from: Option<String>,
    /// Its package file and checks at that commit (package.nami, checks.nami), by
    /// name, and those too big to carry.
    pub package_files: std::collections::BTreeMap<String, String>,
    pub files_left_out: Vec<String>,
    pub effects: Vec<Effect>,
    pub effect_tags: Vec<String>,
    /// The packages it lists, and what each does: installing it does all of that too.
    pub includes: Vec<Included>,
    /// An AUR or community package's yes to what's shown (`aur:x#approved=<commit>[-<digest>]`): Install
    /// installs at it, so what's built is what was shown.
    pub approved: Option<String>,
    /// Your own files its files take the place of, each kept beside it (`~/.config/x.toml`).
    pub replaces: Vec<String>,
}

/// A package another lists, and what it does.
#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Included {
    pub address: String,
    pub effects: Vec<Effect>,
}

impl Shown {
    /// All it does, a line each, then what the packages it lists do, each after its name.
    pub fn lines(&self) -> Vec<(&'static str, String)> {
        let theirs = self.includes.iter().flat_map(|i| effect_lines(&i.effects).into_iter().map(|(g, l)| (g, format!("{}: {l}", i.address))));
        effect_lines(&self.effects).into_iter().chain(theirs).collect()
    }

    /// From `nami package show --json`: its own files under `package_files` (or the older
    /// `recipe_files`, or `files` when that's a map of names to text, not the paths it writes).
    pub fn from_json(mut v: serde_json::Value) -> Result<Shown, String> {
        let empty = |v: &serde_json::Value, k: &str| v.get(k).is_none_or(|r| r.as_object().is_none_or(|m| m.is_empty()));
        if let Some(own) = v.get("files").filter(|f| f.is_object()).cloned() {
            v["files"] = serde_json::json!([]);
            if empty(&v, "package_files") {
                v["package_files"] = own;
            }
        }
        if empty(&v, "package_files") {
            if let Some(old) = v.get("recipe_files").cloned() {
                v["package_files"] = old;
            }
        }
        serde_json::from_value(v).map_err(|e| format!("nami package show: {e}"))
    }
}

/// Every listed community package, most stars first, copies under their originals: for
/// Discover's Community Packages.
pub fn community_list() -> Result<Vec<Found>, String> {
    let found: Vec<Found> = json(&["search", "--source", "community", "--json"])?;
    Ok(found.into_iter().filter(Found::community).collect())
}

/// What `what` (a catalog name or a community package's address) does: `nami package show`.
pub fn package_show(what: &str, system: bool) -> Result<Shown, String> {
    let mut args = vec!["package", "show", what];
    if system {
        args.push("--system");
    }
    args.push("--json");
    Shown::from_json(json(&args)?)
}

/// Copy a package into the person's packages folder, their file then using the copy
/// (`nami package fork`). The copy's folder.
pub fn package_fork(what: &str, system: bool) -> Result<String, String> {
    let mut cmd = nami();
    cmd.args(["package", "fork", what]);
    if system {
        cmd.arg("--system");
    }
    let out = cmd.arg("--json").stdin(Stdio::null()).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    folder_said(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "nami didn't say where the copy is".into())
}

/// The folder in what `nami package fork` prints: its JSON's `folder` (or `path`), else its
/// last line.
fn folder_said(out: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(out.trim()) {
        return match &v {
            serde_json::Value::String(s) => Some(s.clone()),
            _ => ["folder", "path", "dir"].iter().find_map(|k| v.get(k).and_then(|f| f.as_str()).map(String::from)),
        };
    }
    out.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(String::from)
}

#[cfg(test)]
#[test]
fn a_community_package_is_read_from_search_and_show() {
    let f: Found = serde_json::from_value(serde_json::json!({
        "attr": "github:ada/nami-packages/packages/fzf", "name": "fzf", "version": "0.75.0", "description": "A fuzzy finder",
        "license": "MIT", "publisher": "ada/nami-packages", "source": "community", "app": false, "installed": false,
        "community": { "repo": "ada/nami-packages", "path": "packages/fzf", "commit": "0123", "committed": "2026-12-01", "stars": 12,
                       "builds": true, "services": [], "sets_up": [], "downloads": ["https://x/y.tar.gz"], "forked_from": null, "forks": 0, "tested": ["parses", "builds"] },
        "effects": [{ "kind": "build", "with": "go" }, { "kind": "someday-new" }], "effect_tags": ["builds"]
    }))
    .unwrap();
    assert!(f.community() && !f.flathub() && f.has_effects());
    assert_eq!(f.name(), "fzf");
    assert_eq!(f.repo().as_deref(), Some("ada/nami-packages"));
    assert_eq!(f.community.as_ref().unwrap().tested, vec!["parses", "builds"]);
    // An effect a newer nami knows is read, and left out of what's said.
    assert_eq!(effect_lines(&f.effects), vec![("hammer", "built from source on this computer (go)".to_string())]);
    // Said nowhere where it builds: from source, so anywhere.
    assert!(f.community.as_ref().unwrap().mac_and_linux());
    let linux: CommunityInfo = serde_json::from_value(serde_json::json!({ "systems": ["x86_64-linux", "aarch64-linux"], "kinds": ["self-hosting"], "catalog_version": "1.2" })).unwrap();
    assert!(!linux.mac_and_linux() && linux.kinds == ["self-hosting"] && linux.catalog_version.as_deref() == Some("1.2"));
    assert!(f.origin() == Origin::Community && f.from_said() == "Community · ada/nami-packages");
    // The catalog's keep their names, and say nothing of a repo.
    let gimp: Found = serde_json::from_value(serde_json::json!({ "attr": "gimp", "name": "gimp", "title": "GIMP" })).unwrap();
    assert!(!gimp.community() && gimp.repo().is_none() && gimp.name() == "GIMP" && !gimp.has_effects());
    assert!(gimp.origin() == Origin::Nixpkgs && gimp.from_said() == "From nixpkgs");
    let of = |v: serde_json::Value| serde_json::from_value::<Found>(v).unwrap();
    // nami's own apps: a publisher, no source. Flathub's have a publisher too, and a source.
    assert_eq!(of(serde_json::json!({ "attr": "zen-browser", "publisher": "nami" })).origin(), Origin::Nami);
    let flat = of(serde_json::json!({ "attr": "flathub:org.gimp.GIMP", "source": "flathub", "publisher": "GIMP team" }));
    assert!(flat.origin() == Origin::Flathub && flat.from_said() == "From Flathub");
    assert_eq!(of(serde_json::json!({ "attr": "cask:firefox", "source": "cask" })).origin(), Origin::Homebrew);
    // The AUR's: its own mark, said as nami's search says it.
    let aur = of(serde_json::json!({ "attr": "aur:spotifast-bin", "source": "aur", "publisher": "someone", "effect_tags": ["builds with nami"] }));
    assert!(aur.aur() && aur.origin() == Origin::Aur && aur.from_said() == "From the AUR" && !aur.community());
    assert_eq!(aur.name(), "spotifast-bin");
    // An address without the index's word: its repo from the address.
    let bare: Found = serde_json::from_value(serde_json::json!({ "attr": "github:bob/packages/packages/x" })).unwrap();
    assert!(bare.community() && bare.repo().as_deref() == Some("bob/packages") && bare.name() == "x");

    let r = Shown::from_json(serde_json::json!({
        "address": "github:ada/nami-packages/packages/fzf", "repo": "ada/nami-packages", "commit": "0123456789abcdef0123456789abcdef01234567",
        "name": "fzf", "version": "0.75.0", "listed": true, "builds": true, "build_system": "go", "downloads": [], "deps": ["go"],
        "services": ["fzfd.service"], "files": ["/etc/fzf.conf"], "groups": [], "other": [], "as_root": true, "file": "system.nami", "forked_from": null
    }))
    .unwrap();
    assert!(r.as_root && r.listed && r.build_system.as_deref() == Some("go"));
    // Its package file under any of its names; `files` stays what it writes.
    let own = Shown::from_json(serde_json::json!({ "files": ["/etc/x"], "package_files": { "package.nami": "name: x\n" } })).unwrap();
    assert_eq!((own.files, own.package_files.len()), (vec!["/etc/x".to_string()], 1));
    let old = Shown::from_json(serde_json::json!({ "recipe_files": { "package.nami": "name: x\n" } })).unwrap();
    assert_eq!(old.package_files.len(), 1);
    let map = Shown::from_json(serde_json::json!({ "files": { "package.nami": "name: x\n" }, "files_left_out": ["big.patch (80 KB, over 64 KB)"] })).unwrap();
    assert!(map.files.is_empty() && map.package_files["package.nami"] == "name: x\n" && map.files_left_out.len() == 1);
}

#[cfg(test)]
#[test]
fn each_effect_is_said_exactly() {
    let effects: Vec<Effect> = serde_json::from_value(serde_json::json!([
        { "kind": "unit", "scope": "system", "name": "caddy.service", "enabled": true, "starts": "boot", "runs_as": "caddy" },
        { "kind": "unit", "scope": "user", "name": "syncthing.service", "enabled": true, "starts": "login", "runs_as": null },
        { "kind": "launchd", "name": "dev.namios.svc.syncthing", "starts": "login" },
        { "kind": "file", "path": "/etc/caddy/Caddyfile", "mode": "0644", "owner": "root:root", "dropin": false },
        { "kind": "file", "path": "/etc/systemd/system/syncthing.service.d/nami.conf", "mode": "0644", "owner": "root:root", "dropin": true },
        { "kind": "shell", "shells": ["bash", "zsh", "fish"], "lines": { "zsh": "eval \"$(zoxide init zsh)\"", "bash": "eval \"$(zoxide init bash)\"" } },
        { "kind": "group", "name": "syncthing", "members": "admins" },
        { "kind": "build", "with": "go", "extends": null },
        { "kind": "build", "with": null, "extends": "syncthing" },
        { "kind": "download", "host": "github.com", "url": "https://github.com/x" },
        { "kind": "source", "address": "github:ada/nami-packages/packages/syncthing", "commit": "4f1c2a9b0d3e", "reviewed": false },
        { "kind": "setting", "key": "setuid", "text": "setuid program: bin/syncthing-helper (runs as root)" },
        { "kind": "file", "path": "/etc/syncthing/config.xml", "mode": "0600", "owner": "root:root", "dropin": false, "source": "config.xml" },
        { "kind": "program", "name": "syncthing", "version": "2.1.7", "pinned": true }
    ]))
    .unwrap();
    let lines: Vec<String> = effect_lines(&effects).into_iter().map(|(_, l)| l).collect();
    assert_eq!(
        lines,
        [
            "systemd system unit caddy.service — enabled, started at boot, runs as caddy",
            "systemd user unit syncthing.service — enabled, started at login",
            "launchd agent dev.namios.svc.syncthing — started at login",
            "writes /etc/caddy/Caddyfile (0644 root:root)",
            "drop-in /etc/systemd/system/syncthing.service.d/nami.conf (0644 root:root)",
            "shell init (bash, zsh, fish): eval \"$(zoxide init bash)\"",
            "group syncthing created; admins added",
            "built from source on this computer (go)",
            "built on this computer: nixpkgs' syncthing with changes",
            "downloads from github.com",
            "source github:ada/nami-packages/packages/syncthing @ 4f1c2a9, not reviewed by nami",
            "setuid program: bin/syncthing-helper (runs as root)",
            "writes /etc/syncthing/config.xml (0600 root:root), copied from config.xml",
        ]
    );
    assert_eq!(effect_lines(&effects)[11].0, "settings");
    let gone: Vec<String> = effects.iter().filter_map(Effect::removed).collect();
    assert_eq!(gone[0], "stops and removes the system unit caddy.service");
    assert!(gone.contains(&"removes /etc/caddy/Caddyfile".to_string()) && gone.contains(&"removes the group syncthing".to_string()));
    assert!(gone.contains(&"undoes: setuid program: bin/syncthing-helper (runs as root)".to_string()));
    assert_eq!(gone.len(), 9);
}

#[cfg(test)]
#[test]
fn the_copys_folder_is_read_from_what_fork_says() {
    assert_eq!(folder_said("{\"folder\": \"/home/ada/.config/nami/packages/fzf\"}\n").as_deref(), Some("/home/ada/.config/nami/packages/fzf"));
    assert_eq!(folder_said("{\"path\": \"/p/fzf\"}").as_deref(), Some("/p/fzf"));
    assert_eq!(folder_said("\"/p/fzf\"").as_deref(), Some("/p/fzf"));
    assert_eq!(folder_said("Copied.\n/home/ada/.config/nami/packages/fzf\n\n").as_deref(), Some("/home/ada/.config/nami/packages/fzf"));
    assert_eq!(folder_said(""), None);
}

pub fn search_tools(term: &str) -> Result<Vec<Found>, String> {
    let mut found: Vec<Found> = json(&["search", term, "--all", "--json"])?;
    found.sort_by_key(|f| f.app);
    Ok(found)
}

/// A hardware package for this computer (`nami doctor --hardware`): `nvidia-legacy` for a GTX 1070.
#[derive(Deserialize, serde::Serialize, Clone)]
pub struct Hardware {
    pub hardware: String,
    pub model: Option<String>,
    pub package: String,
    #[serde(default)]
    pub listed: bool,
}

impl Hardware {
    pub fn name(&self) -> String {
        self.model.clone().unwrap_or_else(|| self.hardware.clone())
    }
}

pub fn nvidia() -> Option<Hardware> {
    let out = nami().args(["doctor", "--hardware", "--json"]).output().ok().filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str::<Hardware>(l).ok()).find(|h| h.package == "nvidia" || h.package == "nvidia-legacy")
}

/// What a Mac's Discover shows first: well-known tools, ready-built for Macs. (A Mac's catalog
/// doesn't know yet which packages are apps, their kinds or how much each is used.)
pub const MAC_POPULAR: [&str; 12] = ["git", "ripgrep", "nodejs", "python3", "jq", "gh", "neovim", "go", "fd", "htop", "ffmpeg", "wget"];

/// Well-known Mac apps from Homebrew's casks (each one nami installs: nami's src/casks.rs).
pub const MAC_POPULAR_APPS: [&str; 12] = [
    "cask:google-chrome", "cask:firefox", "cask:visual-studio-code", "cask:iterm2", "cask:slack", "cask:discord", "cask:spotify", "cask:obsidian", "cask:rectangle",
    "cask:maccy", "cask:stats", "cask:vlc",
];

/// The most used apps, of one kind or all. On a Mac, `MAC_POPULAR_APPS` and `MAC_POPULAR`
/// (no kinds), minus what this Mac can't install.
pub fn popular(category: Option<&str>) -> Result<Vec<Found>, String> {
    if crate::look::MAC {
        let all: Vec<String> = if category.is_none() { MAC_POPULAR_APPS.iter().chain(&MAC_POPULAR).map(|t| t.to_string()).collect() } else { Vec::new() };
        return Ok(if all.is_empty() { Vec::new() } else { names(&all).into_iter().filter(|f| f.unavailable.is_none()).collect() });
    }
    let found: Vec<Found> = match category {
        Some(c) => json(&["search", "--category", c, "--json"])?,
        None => json(&["search", "--json"])?,
    };
    Ok(found.into_iter().map(shortened).collect())
}

fn shortened(mut f: Found) -> Found {
    f.title = f.title.as_ref().map(|t| short_name(&f.attr, t));
    f
}

pub fn info(attr: &str) -> Result<Found, String> {
    let found: Vec<Found> = json(&["info", attr, "--json", "--screenshots"])?;
    found.into_iter().next().map(shortened).ok_or_else(|| format!("{attr} isn't in the catalog"))
}

/// A version a package has had (`nami info --versions`), newest first;
/// `date` is when nixpkgs moved on from it (empty: the catalog's own).
#[derive(Deserialize, Clone)]
pub struct Version {
    pub version: String,
    pub date: String,
}

pub fn versions(attr: &str) -> Result<Vec<Version>, String> {
    let mut all: std::collections::BTreeMap<String, Vec<Version>> = json(&["info", attr, "--versions", "--json"])?;
    Ok(all.remove(attr).unwrap_or_default())
}

pub enum Event {
    Step { step: String, percent: Option<u64>, message: String },
    Finished(Result<(), String>),
}

#[derive(Deserialize)]
struct Line {
    step: String,
    percent: Option<u64>,
    message: String,
}

/// Put this computer on `disk` (`nami install-to`): next to Windows in `size` GB, or the whole disk.
pub fn install(disk: &str, next_to_windows: Option<u64>, password: Option<&str>) -> UnboundedReceiver<Event> {
    let mut cmd = nami();
    cmd.args(["install-to", disk, "--yes", "--json"]);
    match next_to_windows {
        Some(gb) => cmd.args(["--next-to-windows", "--size", &format!("{gb}G")]),
        None => cmd.arg("--whole-disk"),
    };
    if password.is_some() {
        cmd.arg("--password-stdin");
    }
    steps(cmd, password.map(|p| format!("{p}\n")).unwrap_or_default())
}

/// Install namiOS from its ISO onto `disk` (`nami install-to`, as root). `person` is the first
/// person (`--person-stdin`'s JSON), `seed` a computer to install (a drop-in's folder).
pub fn install_namios(disk: &str, next_to_windows: Option<u64>, person: &serde_json::Value, seed: Option<&str>) -> UnboundedReceiver<Event> {
    let mut cmd = nami_as_root();
    cmd.args(["install-to", disk, "--yes", "--json", "--person-stdin"]);
    match next_to_windows {
        // Rounded up: install-to refuses a size below what it needs.
        Some(bytes) => cmd.args(["--next-to-windows", "--size", &format!("{}M", bytes.div_ceil(1_000_000))]),
        None => cmd.arg("--whole-disk"),
    };
    if let Some(s) = seed {
        cmd.arg("--seed").arg(s);
    }
    steps(cmd, format!("{person}\n"))
}

fn steps(mut cmd: Command, input: String) -> UnboundedReceiver<Event> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        let mut child = match cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.unbounded_send(Event::Finished(Err(format!("can't run nami: {e}"))));
                return;
            }
        };
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        // stderr's last lines tell what went wrong.
        let stderr = child.stderr.take().unwrap();
        let said = std::thread::spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).collect::<Vec<_>>());
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            if let Ok(l) = serde_json::from_str::<Line>(&line) {
                let _ = tx.unbounded_send(Event::Step { step: l.step, percent: l.percent, message: l.message });
            }
        }
        let said = said.join().unwrap_or_default();
        let ok = child.wait().map(|s| s.success()).unwrap_or(false);
        let end = if ok {
            Ok(())
        } else {
            let said: Vec<_> = said.into_iter().filter(|l| !l.trim().is_empty()).collect();
            let tail = &said[said.len().saturating_sub(6)..];
            Err(if tail.is_empty() { "The process stopped unexpectedly.".to_string() } else { tail.join("\n") })
        };
        let _ = tx.unbounded_send(Event::Finished(end));
    });
    rx
}

// ---------- this computer: its files, applying them, its history ----------

#[derive(Clone)]
pub struct Role {
    pub admin: bool,
    /// A child on the computer (its children group): an admin chooses their apps.
    pub child: bool,
    pub system: PathBuf,
    pub user: PathBuf,
}

fn text(args: &[&str]) -> Result<String, String> {
    let out = nami().args(args).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A request to change the computer (`nami propose`) declined: discarded, and whoever asked is told.
pub fn reject_request(id: &str) -> Result<(), String> {
    text(&["proposals", "reject", id]).map(|_| ())
}

/// What agents may do (`nami agents`): `what` (`requests`, `allow install`) turned on or off.
pub fn set_agents(what: &[&str], on: bool) -> Result<(), String> {
    text(&[&["agents"], what, &[if on { "on" } else { "off" }]].concat()).map(|_| ())
}

pub fn role() -> Result<Role, String> {
    // Both at once: Settings' window waits for this.
    let (file, user) = std::thread::scope(|s| {
        let user = s.spawn(|| text(&["config", "path", "--personal"]));
        (text(&["config", "path", "--system"]), user.join().unwrap_or_else(|_| Err("nami stopped".into())))
    });
    let (file, user) = (PathBuf::from(file?), PathBuf::from(user?));
    let admin = is_admin();
    let system = if admin { file } else { existing(PathBuf::from("/etc/nami/system.nami")) };
    let me = std::env::var("USER").unwrap_or_default();
    let child = std::fs::read_to_string("/etc/group").unwrap_or_default().lines().any(|l| {
        let f: Vec<&str> = l.split(':').collect();
        f.len() >= 4 && f[0] == "children" && f[3].split(',').any(|m| m == me)
    });
    Ok(Role { admin, child, system, user })
}

pub fn get(file: &Path) -> Result<serde_json::Value, String> {
    soon(nami().args(["config", "get", "--json", "--file"]).arg(file), None)
}

/// What the window itself waits for: nami's quick with these, and this stops it if it ever isn't.
fn soon(command: &mut Command, input: Option<&str>) -> Result<serde_json::Value, String> {
    let limit = std::time::Duration::from_secs(5);
    let out = match input {
        Some(input) => crate::bounded::told(command, input, limit),
        None => crate::bounded::output(command, limit),
    }
    .ok_or("nami didn't answer")?;
    if !out.status.success() {
        return Err(failed(&out.stdout, &out.stderr));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("nami config: {e}"))
}

/// What a `--json` command that failed said: its message with what to do (`{"error": {...}}`
/// on stdout), or else its stderr.
pub(crate) fn failed(stdout: &[u8], stderr: &[u8]) -> String {
    let said: Option<serde_json::Value> = serde_json::from_slice(stdout).ok();
    let error = said.as_ref().map(|s| &s["error"]);
    match (error.and_then(|e| e["message"].as_str()), error.and_then(|e| e["hint"].as_str()).filter(|h| !h.is_empty())) {
        (Some(m), Some(h)) => format!("{m} ({h})"),
        (Some(m), None) => m.to_string(),
        _ => without_notes(stderr),
    }
}

pub fn get_text(text: &str) -> Result<serde_json::Value, String> {
    soon(nami().args(["config", "get", "--json", "--file", "-"]), Some(text))
}

/// Change a nami file, keeping its comments: `op` is `nami config json`'s
/// ({"add": {"path": ["packages"], "value": "gimp"}}, set, unset, remove).
/// The edit goes on stdin, so a secret in it never shows in a process list.
pub fn edit(file: &Path, op: serde_json::Value) -> Result<(), String> {
    let before = std::fs::read_to_string(file).ok();
    let out = crate::bounded::told(nami().args(["config", "json", "-", "--file"]).arg(file), &op.to_string(), std::time::Duration::from_secs(if writable(file) { 10 } else { 120 })).ok_or("nami didn't answer")?;
    if !out.status.success() {
        return Err(said(&out.stderr));
    }
    noted(file, before, Some(op));
    Ok(())
}

/// `edit`, on one thread that writes them in the order given; the receiver gets how it went.
pub fn edit_in_turn(file: PathBuf, op: serde_json::Value) -> std::sync::mpsc::Receiver<Result<(), String>> {
    use std::sync::mpsc::{Sender, channel};
    type Job = (PathBuf, serde_json::Value, Sender<Result<(), String>>);
    static TURN: std::sync::OnceLock<std::sync::Mutex<Sender<Job>>> = std::sync::OnceLock::new();
    let turn = TURN.get_or_init(|| {
        let (send, jobs) = channel::<Job>();
        std::thread::spawn(move || {
            for (file, op, done) in jobs {
                let _ = done.send(edit(&file, op));
            }
        });
        std::sync::Mutex::new(send)
    });
    let (done, written) = channel();
    if let Ok(t) = turn.lock() {
        let _ = t.send((file, op, done));
    }
    written
}

/// What `nami config json` will make of `doc` for set, unset, add and remove (others show once
/// the file's read again).
pub fn apply_op(doc: &mut serde_json::Value, op: &serde_json::Value) {
    use serde_json::Value;
    if let Some(all) = op.as_array() {
        return all.iter().for_each(|op| apply_op(doc, op));
    }
    let Some((kind, body)) = op.as_object().and_then(|o| o.iter().next()) else { return };
    let Some(path) = body["path"].as_array().filter(|p| !p.is_empty() && p.iter().all(Value::is_string)) else { return };
    let keys: Vec<&str> = path.iter().filter_map(Value::as_str).collect();
    let (last, under) = keys.split_last().unwrap();
    let taking = kind == "unset" || kind == "remove";
    let mut at = doc;
    for key in under {
        if !at.is_object() {
            if taking {
                return;
            }
            *at = serde_json::json!({});
        }
        let map = at.as_object_mut().unwrap();
        // Taking away never makes the keys on its way.
        if taking && !map.contains_key(*key) {
            return;
        }
        at = map.entry(key.to_string()).or_insert(Value::Null);
    }
    if !at.is_object() {
        if taking {
            return;
        }
        *at = serde_json::json!({});
    }
    let map = at.as_object_mut().unwrap();
    let value = body.get("value").cloned().unwrap_or(Value::Null);
    match kind.as_str() {
        "set" => {
            map.insert(last.to_string(), value);
        }
        "unset" => {
            map.remove(*last);
        }
        "add" => match map.entry(last.to_string()).or_insert_with(|| Value::Array(Vec::new())) {
            Value::Array(list) if !list.contains(&value) => list.push(value),
            Value::Array(_) => {}
            other => *other = Value::Array(vec![value]),
        },
        "remove" => {
            if let Some(Value::Array(list)) = map.get_mut(*last) {
                list.retain(|v| *v != value);
            }
        }
        _ => {}
    }
}

pub struct Written {
    pub file: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
    pub op: Option<serde_json::Value>,
}

static WRITTEN: std::sync::Mutex<Vec<Written>> = std::sync::Mutex::new(Vec::new());

fn noted(file: &Path, before: Option<String>, op: Option<serde_json::Value>) {
    let after = std::fs::read_to_string(file).ok();
    if let Ok(mut w) = WRITTEN.lock() {
        // Only the last few, so a caller that never asks (the desktop) doesn't pile them up.
        if w.len() >= 8 {
            w.remove(0);
        }
        w.push(Written { file: file.to_path_buf(), before, after, op });
    }
}

pub fn written() -> Vec<Written> {
    WRITTEN.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
}

pub fn edit_text(text: &str, ops: &[serde_json::Value]) -> Result<String, String> {
    let mut text = text.to_string();
    for op in ops {
        let mut child = nami().args(["config", "json", &op.to_string(), "--file", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("can't run nami: {e}"))?;
        child.stdin.take().map(|mut i| i.write_all(text.as_bytes()));
        let out = child.wait_with_output().map_err(|e| format!("can't run nami: {e}"))?;
        if !out.status.success() {
            return Err(without_notes(&out.stderr));
        }
        text = String::from_utf8_lossy(&out.stdout).into_owned();
    }
    Ok(text)
}

/// Write a nami file's whole text. system.nami isn't the admins' to write: nami writes it for
/// them through its daemon once they've given their password (`nami config write`).
pub fn write(file: &Path, text: &str) -> Result<(), String> {
    let before = std::fs::read_to_string(file).ok();
    let done = write_only(file, text);
    if done.is_ok() {
        noted(file, before, None);
    }
    done
}

fn write_only(file: &Path, text: &str) -> Result<(), String> {
    let own =std::fs::OpenOptions::new().write(true).open(file).map(drop);
    match own {
        Ok(()) => std::fs::write(file, text).map_err(|e| format!("writing {}: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut child = nami().args(["config", "write", "--file"]).arg(file).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("can't run nami: {e}"))?;
            child.stdin.take().map(|mut i| i.write_all(text.as_bytes()));
            let out = child.wait_with_output().map_err(|e| format!("can't run nami: {e}"))?;
            if out.status.success() { Ok(()) } else { Err(said(&out.stderr)) }
        }
        // A new file: your first user.nami goes in ~/.config/nami, which may not be there yet.
        Err(_) => {
            if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::write(file, text).map_err(|e| format!("writing {}: {e}", file.display()))
        }
    }
}

/// Whether this person may write `file` themselves (system.nami is root's).
pub fn writable(file: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(file.as_os_str().as_encoded_bytes()) else { return false };
    // SAFETY: a valid C path.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// An admin's password for changes to `file`: the desktop asks (saying `about`), and the next
/// few minutes' changes don't ask again. Blocks until answered, so keep it off the window's thread.
pub fn unlock(file: &Path, about: &str) -> Result<(), String> {
    let out = nami().args(["config", "unlock", about, "--file"]).arg(file).stdin(Stdio::null()).output().map_err(|e| format!("can't run nami: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(said(&out.stderr)) }
}

/// Settings locked again: revoke polkit's cached admin password from this session too.
pub fn forget_password() {
    // The tests never touch the computer they run on.
    if cfg!(test) {
        return;
    }
    let tool = ["/run/current-system/sw/bin/pkcheck", "/usr/bin/pkcheck", "/bin/pkcheck"].into_iter().find(|p| Path::new(p).is_file());
    if let Some(pkcheck) = tool {
        let _ = Command::new(pkcheck).arg("--revoke-temp").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

/// A nami file's whole text: read here, or for a non-admin who unlocked, through nami's daemon.
pub fn read_text(file: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let out = crate::bounded::output(nami().args(["config", "get", "--text", "--file"]).arg(file), std::time::Duration::from_secs(10)).ok_or(e)?;
            if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, said(&out.stderr))) }
        }
        other => other,
    }
}

/// A new user.nami, as `nami install` writes one (cmd/files.rs, ensure_user_config): what you
/// have installed, from `nami export`. Without it the first install had no file to add the app to.
pub fn new_user_text() -> String {
    let have = crate::bounded::output(nami().arg("export"), std::time::Duration::from_secs(10))
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    new_user_text_from(&have)
}

fn new_user_text_from(export: &str) -> String {
    const SAID: &str = "// Your apps and settings; `nami apply` makes your profile match.\n";
    if crate::lang::is(export) {
        let body: String = export.lines().filter(|l| !l.starts_with("// Generated")).map(|l| format!("{l}\n")).collect();
        return format!("{SAID}{body}");
    }
    in_language("user", &login(), SAID, &yaml(export).unwrap_or_default())
}

pub fn login() -> String {
    std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "me".into())
}

/// A new nami file in nami's language: `comment` (its lines), then a `kind` block of `title` that
/// says `value`.
pub fn in_language(kind: &str, title: &str, comment: &str, value: &serde_yaml::Value) -> String {
    let start = format!("{comment}{kind} {} {{\n}}\n", crate::lang::name(title));
    let value = if value.is_mapping() { value.clone() } else { serde_yaml::Value::Mapping(Default::default()) };
    crate::lang::put(&start, &value).unwrap_or(start)
}

/// What nami said as it failed, for the window to show: without its notes (`note: both
/// package.nami and package.tray are in …/flatpak`), which aren't what went wrong, but read
/// as if they were, first. (Only notes: they're all it said, so they stay.)
/// What nami said on stderr, without its `note:` lines (a leftover file's, say), unless that's all.
fn without_notes(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let rest: Vec<&str> = text.lines().filter(|l| !l.starts_with("note: ")).collect();
    let rest = rest.join("\n");
    if rest.trim().is_empty() { text.trim().to_string() } else { rest.trim().to_string() }
}

pub fn said(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    last.strip_prefix("error: ").unwrap_or(last).to_string()
}

pub fn seal(file: &Path) -> Result<(), String> {
    // system.nami: nami sealed it as it wrote it.
    if std::fs::OpenOptions::new().write(true).open(file).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) {
        return Ok(());
    }
    text(&["secret", "seal", &file.to_string_lossy()]).map(|_| ())
}

pub enum Said {
    Line(String),
    Finished(Result<(), String>),
}

pub fn run(args: Vec<String>, input: Option<String>) -> UnboundedReceiver<Said> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        let mut cmd = nami();
        cmd.args(&args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.unbounded_send(Said::Finished(Err(format!("can't run nami: {e}"))));
                return;
            }
        };
        if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
            let _ = stdin.write_all(text.as_bytes());
        }
        let out = child.stdout.take().unwrap();
        let tx2 = tx.clone();
        let t = std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx2.unbounded_send(Said::Line(l));
            }
        });
        let mut last = Vec::new();
        for l in BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok) {
            if !l.trim().is_empty() {
                last.push(l.clone());
            }
            let _ = tx.unbounded_send(Said::Line(l));
        }
        let _ = t.join();
        let ok = child.wait().map(|s| s.success()).unwrap_or(false);
        let end = ended(ok, &last);
        let _ = tx.unbounded_send(Said::Finished(end));
    });
    rx
}

/// Why it failed, from what it said on stderr.
fn ended(ok: bool, said: &[String]) -> Result<(), String> {
    if ok { Ok(()) } else { Err(aur_unsaid(said).unwrap_or_else(|| crate::installs::last_lines(&said.join("\n")))) }
}

/// An install in a process of its own, which goes on when this window ends; `start` runs it, else
/// it's one that an earlier Settings started.
pub fn run_kept(job: crate::installs::Kept, start: Option<Vec<String>>) -> UnboundedReceiver<Said> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        if let Some(args) = start {
            if let Err(e) = job.start(&program(), &args) {
                let _ = tx.unbounded_send(Said::Finished(Err(format!("can't run nami: {e}"))));
                return;
            }
        }
        let end = job.follow(|l| tx.unbounded_send(Said::Line(l)).is_ok());
        let end = match end {
            Err(e) if e != crate::installs::ENDED => {
                let said: Vec<String> = std::fs::read_to_string(job.at.join("err")).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(String::from).collect();
                ended(false, &said)
            }
            end => end,
        };
        let _ = tx.unbounded_send(Said::Finished(end));
    });
    rx
}

#[derive(Deserialize, Clone)]
pub struct Entry {
    pub attr: String,
}

#[derive(Deserialize, Clone)]
pub struct Step {
    pub generation: u64,
    pub date: String,
    /// When, in seconds (0: no date of its own); `date` is the same in UTC.
    #[serde(default)]
    pub created: u64,
    pub current: bool,
    pub added: Vec<Entry>,
    pub removed: Vec<Entry>,
    pub changed: Vec<Entry>,
    pub files: usize,
}

impl Step {
    pub fn when(&self) -> String {
        #[cfg(unix)]
        if self.created > 0 {
            let tm = crate::clock::local(self.created as libc::time_t);
            return format!("{}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min);
        }
        self.date.clone()
    }
}

pub fn history() -> Result<Vec<Step>, String> {
    serde_json::from_value(soon(nami().args(["history", "--json"]).args(system_side()), None)?).map_err(|e| format!("nami history: {e}"))
}

/// The history this window shows and goes back in: on namiOS an admin's is the computer's
/// steps (`--system`, as `sudo nami history` is), anyone else's their own.
pub fn system_side() -> &'static [&'static str] {
    static IT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *IT.get_or_init(|| crate::look::on_namios() && is_admin()) { &["--system"] } else { &[] }
}

/// Whether whoever runs this is an admin, as nami counts them (src/profile.rs: `is_admin_user`):
/// in wheel, sudo or admin, by name or primary group. Root isn't (it needs no daemon), and nobody
/// is on a Mac, where the computer's apps change with sudo (there's no polkit).
pub fn is_admin() -> bool {
    if crate::look::MAC {
        return false;
    }
    #[cfg(unix)]
    {
        let uid = unsafe { libc::getuid() };
        if uid == 0 {
            return false;
        }
        let Some((name, gid)) = std::fs::read_to_string("/etc/passwd").ok().and_then(|p| {
            p.lines().find_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                (f.len() >= 4 && f[2].parse::<u32>().ok() == Some(uid)).then(|| Some((f[0].to_string(), f[3].parse::<u32>().ok()?))).flatten()
            })
        }) else { return false };
        std::fs::read_to_string("/etc/group").unwrap_or_default().lines().any(|l| {
            let f: Vec<&str> = l.split(':').collect();
            f.len() >= 4 && ["wheel", "sudo", "admin"].contains(&f[0]) && (f[3].split(',').any(|m| m == name) || f[2].parse::<u32>().ok() == Some(gid))
        })
    }
    #[cfg(not(unix))]
    false
}

#[derive(Deserialize, Clone)]
pub struct StepDiff {
    #[serde(default)]
    pub files: Vec<crate::file_diff::FileDiff>,
}

pub fn diff(from: u64, to: u64) -> Result<StepDiff, String> {
    serde_json::from_value(soon(nami().args(["diff", &from.to_string(), &to.to_string(), "--json"]).args(system_side()), None)?).map_err(|e| format!("nami diff: {e}"))
}

#[derive(Deserialize, Clone)]
pub struct Problem {
    pub line: usize,
    pub message: String,
    pub severity: String,
    #[serde(default)]
    pub hint: Option<String>,
}

impl Problem {
    pub fn said(&self) -> String {
        match self.hint.as_deref().filter(|h| !h.is_empty()) {
            Some(h) => format!("{} ({h})", self.message),
            None => self.message.clone(),
        }
    }
}

/// What `nami check` says of `text` as the file `name` (user.nami, system.nami, package.nami) in `base`.
pub fn check(text: &str, name: &str, base: &Path) -> Result<Vec<Problem>, String> {
    let dir = std::env::temp_dir().join(format!("nami-gui-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(name);
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    let out = nami().args(["check", &file.to_string_lossy(), "--base", &base.to_string_lossy(), "--json"]).output().map_err(|e| format!("can't run nami: {e}"))?;
    // With problems found it fails, but still prints them.
    serde_json::from_slice(&out.stdout).map_err(|_| without_notes(&out.stderr))
}

pub fn report_preview(message: &str, files: bool) -> Result<String, String> {
    let mut args = vec!["report", "--show", "--message", message];
    if !files {
        args.push("--no-files");
    }
    text(&args)
}

pub fn report_send(message: &str, files: bool) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Sent {
        id: String,
    }
    let mut args = vec!["report", "--yes", "--json", "--message", message];
    if !files {
        args.push("--no-files");
    }
    json::<Sent>(&args).map(|s| s.id)
}

/// Nami files changed since they were applied (`nami status`), each with its text as applied.
pub fn pending() -> Vec<(PathBuf, String)> {
    #[derive(Deserialize)]
    struct Pending {
        path: PathBuf,
        applied: String,
    }
    #[derive(Deserialize)]
    struct Status {
        #[serde(default)]
        pending: Vec<Pending>,
    }
    json::<Status>(&["status", "--json"]).map(|s| s.pending.into_iter().map(|p| (p.path, p.applied)).collect()).unwrap_or_default()
}

#[derive(Deserialize, Clone)]
pub struct Update {
    pub attr: String,
    pub from: String,
    pub to: String,
}

pub fn updates() -> Result<Vec<Update>, String> {
    json(&["upgrade", "--dry-run", "--json"])
}

#[derive(Deserialize, Clone)]
pub struct NamiVersion {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

pub fn nami_version() -> Result<NamiVersion, String> {
    json(&["self-update", "--check", "--json"])
}

/// Fetch the newest catalog (`nami update --refresh`; through the daemon unless root).
pub fn refresh_catalog() -> Result<(), String> {
    let out = nami().args(["update", "--refresh"]).stdin(Stdio::null()).output().map_err(|e| format!("can't run nami: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(without_notes(&out.stderr)) }
}

pub fn catalog_date() -> Option<String> {
    let v: serde_json::Value = json(&["status", "--json"]).ok()?;
    v["catalog"]["updated"].as_str().map(String::from)
}

#[derive(Deserialize, Clone)]
pub struct InstallDisk {
    pub device: String,
    pub model: String,
    pub bytes: u64,
    /// "none", "windows" (on a GPT disk: it can stay), "old" (MBR: it can't).
    pub windows: String,
    pub fits: bool,
    /// With Windows on it, asked as root (`install_disks_as_root`): the room next to it.
    #[serde(default)]
    pub next_to_windows: Option<Room>,
}

/// How much of a Windows disk namiOS can have: up to `most`, `default` offered first; C: is
/// `windows` bytes now. Or why none (`problem`: BitLocker, Windows asleep, no room).
#[derive(Deserialize, Clone, Default)]
pub struct Room {
    #[serde(default)]
    pub most: u64,
    #[serde(default)]
    pub default: u64,
    #[serde(default)]
    pub windows: u64,
    pub problem: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct InstallDisks {
    pub needs: u64,
    pub disks: Vec<InstallDisk>,
}

pub fn install_disks() -> Result<InstallDisks, String> {
    json(&["install-to", "--list", "--json"])
}

/// Start version `n` once, at the next start (`nami start-once`: through nami's daemon, which
/// asks for an admin's password as Go Back does).
pub fn start_once(n: u64) -> Result<(), String> {
    let out = nami().args(["start-once", &n.to_string()]).stdin(Stdio::null()).output().map_err(|e| format!("can't run nami: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let said = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    Err(said.lines().map(|l| l.trim().trim_start_matches("error: ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"))
}

/// pkexec, where the system has it (never one found first on PATH).
pub fn pkexec() -> &'static str {
    ["/run/wrappers/bin/pkexec", "/usr/bin/pkexec", "/bin/pkexec"].into_iter().find(|p| Path::new(p).is_file()).unwrap_or("/run/wrappers/bin/pkexec")
}

/// Where the system has nami, for what runs as root: one of these, never what NAMI says.
pub const NAMI_AS_ROOT: [&str; 3] = ["/nami/bin/nami", "/nix/var/nami/bin/nami", "/run/current-system/sw/bin/nami"];

/// nami, as root: through pkexec (namiOS's session from its ISO may, without a password).
fn nami_as_root() -> Command {
    let nami = NAMI_AS_ROOT.into_iter().find(|p| Path::new(p).is_file()).unwrap_or(NAMI_AS_ROOT[2]);
    let mut c = Command::new(pkexec());
    c.arg(nami);
    c
}

/// The disks as Install namiOS sees them: as root, so the room next to Windows is said too.
pub fn install_disks_as_root() -> Result<InstallDisks, String> {
    let out = nami_as_root().args(["install-to", "--list", "--json"]).stdin(Stdio::null()).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("nami install-to --list: {e}"))
}

/// Whether this runs from a nami USB drive, and on a nami-made OS: one `nami status` for both.
pub fn stick_and_nami_os() -> (bool, bool) {
    let v = json::<serde_json::Value>(&["status", "--json"]).unwrap_or_default();
    (v["from_stick"].as_bool().unwrap_or(false), v["nami_os"].as_bool().unwrap_or(false))
}

/// This computer's version, and the one waiting for its next start (update-notify's `state`).
pub fn os_versions() -> (Option<u64>, Option<u64>) {
    let version = |p: &str| std::fs::read_link(p).ok()?.to_str()?.rsplit("system-").next()?.parse().ok();
    let now: Option<u64> = version("/run/current-system");
    let new = std::fs::read_to_string("/run/nami-update/pending").ok().and_then(|t| t.trim().parse().ok());
    // In use already, but for its kernel: this version, once it's restarted.
    let kernel = |system: &str| std::fs::read_link(format!("/run/{system}/kernel")).ok();
    let old_kernel = kernel("booted-system").zip(kernel("current-system")).is_some_and(|(a, b)| a != b);
    (now, new.filter(|n| now.is_none_or(|c| *n > c)).or(now.filter(|_| old_kernel)))
}

/// nami's version as this computer started, and the one that made the version waiting for the
/// next start (update-notify writes both): What's New between an update and the restart.
pub fn os_nami_versions() -> (Option<String>, Option<String>) {
    let read = |f: &str| std::fs::read_to_string(format!("/run/nami-update/{f}")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    (read("started"), read("version"))
}

/// A newer version of the computer that couldn't start, so the one running started instead
/// (update-notify's state script writes "<that one> <the running one>" in
/// /run/nami-update/didnt-start, from the boot menu's entries out of starts): the two, each
/// with the namiOS that made it (its `nami-version`) when it says.
pub fn os_didnt_start() -> Option<((u64, Option<String>), (u64, Option<String>))> {
    let current = std::fs::read_link("/run/current-system").ok()?;
    let running: u64 = current.to_str()?.rsplit("system-").next()?.parse().ok()?;
    let text = std::fs::read_to_string("/run/nami-update/didnt-start").ok()?;
    let (failed, said_running) = didnt_start_of(&text)?;
    // (Said of a start before this one: not this computer's now.)
    if said_running != running || failed <= running {
        return None;
    }
    let os = current.parent()?;
    let made_by = |g: u64| std::fs::read_to_string(os.join(format!("system-{g}/nami-version"))).ok().map(|t| t.trim().to_string()).filter(|v| !v.is_empty() && v.len() <= 32 && v.starts_with(|c: char| c.is_ascii_digit()));
    Some(((failed, made_by(failed)), (running, made_by(running))))
}

/// /run/nami-update/didnt-start's text: "6 5" (the one that couldn't start, the one running).
pub fn didnt_start_of(text: &str) -> Option<(u64, u64)> {
    let mut w = text.split_whitespace().map(|n| n.parse().ok());
    let (failed, running) = (w.next()??, w.next()??);
    w.next().is_none().then_some((failed, running))
}

pub fn from_stick() -> bool {
    json::<serde_json::Value>(&["status", "--json"]).ok().and_then(|v| v["from_stick"].as_bool()).unwrap_or(false)
}

#[derive(Deserialize, Clone)]
pub struct Project {
    pub dir: String,
    #[serde(default)]
    pub file: String,
    pub name: String,
    #[serde(default)]
    pub packages: Vec<String>,
    #[serde(default)]
    pub tasks: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub services: Vec<String>,
}

pub fn projects() -> Result<Vec<Project>, String> {
    json(&["project", "list", "--json"])
}

#[derive(Deserialize, Clone)]
pub struct Service {
    pub name: String,
    pub state: String,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub ports: Vec<u16>,
}

pub fn services(dir: &str) -> Vec<Service> {
    // A Mac's nami doesn't run project services yet.
    if crate::look::MAC {
        return Vec::new();
    }
    nami().args(["project", "services", "--json"]).current_dir(dir).output().ok().filter(|o| o.status.success()).and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
}

/// A project's task (`nami run`) in its own process group, so Stop ends what it started too.
pub fn run_task(dir: &str, task: &str) -> (UnboundedReceiver<Said>, Option<u32>) {
    grouped(&["run", "--project", dir, task], dir)
}

pub fn follow_logs(dir: &str, service: &str) -> (UnboundedReceiver<Said>, Option<u32>) {
    grouped(&["logs", service, "--project", dir], dir)
}

fn grouped(args: &[&str], dir: &str) -> (UnboundedReceiver<Said>, Option<u32>) {
    use std::os::unix::process::CommandExt;
    let (tx, rx) = unbounded();
    let mut cmd = nami();
    cmd.args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.unbounded_send(Said::Finished(Err(format!("can't run nami: {e}"))));
            return (rx, None);
        }
    };
    let pid = child.id();
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let tx2 = tx.clone();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx2.unbounded_send(Said::Line(l));
        }
    });
    std::thread::spawn(move || {
        for l in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = tx.unbounded_send(Said::Line(l));
        }
        let ok = child.wait().map(|s| s.success()).unwrap_or(false);
        let _ = tx.unbounded_send(Said::Finished(if ok { Ok(()) } else { Err(String::new()) }));
    });
    (rx, Some(pid))
}

pub fn stop_task(group: u32) {
    // A Mac's kill takes no `--`, so the group is signalled directly.
    #[cfg(target_os = "macos")]
    {
        // SAFETY: a signal to a process group of ours.
        unsafe { libc::kill(-(group as libc::pid_t), libc::SIGTERM) };
        return;
    }
    #[allow(unreachable_code)]
    let _ = Command::new("kill").args(["-TERM", "--", &format!("-{group}")]).status();
}

/// What cleaning up now would free (`nami gc --now --dry-run`): old steps and unused downloads.
#[derive(Deserialize, Clone, Default, Debug)]
pub struct Cleanup {
    pub steps: Vec<u64>,
    pub paths: usize,
    pub bytes: u64,
    #[serde(default = "three")]
    pub keep: usize,
}

fn three() -> usize {
    3
}

pub fn cleanup() -> Result<Cleanup, String> {
    json(&["gc", "--now", "--dry-run", "--json"])
}

pub fn clean_up_now() -> Vec<(Vec<String>, Option<String>)> {
    vec![(vec!["gc".into(), "--now".into()], None)]
}

/// What `nami storage --json` says: the disk nami's store is on, what nami takes of it in parts
/// (each path counted once), the apps that take the most, and what Clean Up frees.
#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Storage {
    pub disk: Disk,
    pub total: u64,
    pub parts: Vec<StoragePart>,
    #[serde(default)]
    pub largest: Vec<BigApp>,
    pub cleanup: Freeing,
}

#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Disk {
    pub size: u64,
    pub used: u64,
    pub free: u64,
    /// A Mac's: the numbers are its APFS container's, which the Nix Store volume shares.
    #[serde(default)]
    pub container: bool,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct StoragePart {
    /// yours, everyone, projects, others, running, older, unused, casks, nami.
    pub part: String,
    pub bytes: u64,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct BigApp {
    pub attr: String,
    pub whose: String,
    /// What removing it frees (once its older changes go too).
    pub adds: u64,
}

/// What Clean Up frees: your old changes and (where it's freed now) the computer's, past the
/// newest `cleanup:` keeps, and what nothing uses then.
#[derive(Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Freeing {
    #[serde(default)]
    pub yours: Vec<u64>,
    #[serde(default)]
    pub computers: Vec<u64>,
    pub paths: usize,
    pub bytes: u64,
    #[serde(default = "three")]
    pub keep: usize,
    /// Whether Clean Up frees the space itself (an administrator; on a Mac, with one's password).
    #[serde(default)]
    pub now: bool,
}

pub fn storage() -> Result<Storage, String> {
    json(&["storage", "--json"])
}

// ---------- backups (the backup package's nami-backup) ----------

#[derive(Deserialize, Clone, Default)]
pub struct Backups {
    /// None: not set up.
    pub to: Option<String>,
    #[serde(default)]
    pub when: String,
    pub done: Option<u64>,
    pub tried: Option<u64>,
    pub since: Option<u64>,
    /// The newest backup from before this computer was made (again).
    pub before: Option<BackupDay>,
    #[serde(default)]
    pub said: String,
    /// Newest first.
    #[serde(default)]
    pub days: Vec<BackupDay>,
}

#[derive(Deserialize, Clone)]
pub struct BackupDay {
    pub id: String,
    /// `2026-10-26T11:31:39.15+01:00`
    pub time: String,
    pub files: Option<u64>,
    pub bytes: Option<u64>,
}

fn nami_backup() -> Command {
    Command::new(std::env::var_os("NAMI_BACKUP").unwrap_or_else(|| "nami-backup".into()))
}

pub fn backups() -> Result<Backups, String> {
    let out = match nami_backup().arg("status").output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Backups::default()),
        Err(e) => return Err(format!("can't run nami-backup: {e}")),
    };
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("nami-backup status: {e}"))
}

#[derive(Clone)]
pub struct UsbDisk {
    pub label: String,
    pub bytes: u64,
    /// Its file system's UUID: the backups go to this disk alone, not another with its label.
    pub uuid: Option<String>,
}

pub fn usb_disks() -> Vec<UsbDisk> {
    let Ok(out) = Command::new("lsblk").args(["-J", "-b", "-o", "LABEL,SIZE,HOTPLUG,TYPE,UUID"]).output() else { return Vec::new() };
    usb_disks_in(&out.stdout)
}

/// The USB disks with a label in what `lsblk -J -b -o LABEL,SIZE,HOTPLUG,TYPE,UUID` says.
fn usb_disks_in(json: &[u8]) -> Vec<UsbDisk> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
    fn walk(v: &serde_json::Value, hot: bool, out: &mut Vec<UsbDisk>) {
        for d in v.as_array().into_iter().flatten() {
            let hot = hot || d["hotplug"].as_bool() == Some(true) || d["hotplug"].as_str() == Some("1");
            if let Some(label) = d["label"].as_str().filter(|l| hot && !l.is_empty()) {
                let uuid = d["uuid"].as_str().filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).map(String::from);
                out.push(UsbDisk { label: label.to_string(), bytes: d["size"].as_u64().or_else(|| d["size"].as_str().and_then(|s| s.parse().ok())).unwrap_or(0), uuid });
            }
            walk(&d["children"], hot, out);
        }
    }
    let mut disks = Vec::new();
    walk(&v["blockdevices"], false, &mut disks);
    disks
}

#[cfg(test)]
#[test]
fn a_usb_disk_is_known_by_its_file_systems_uuid() {
    let said = br#"{"blockdevices": [
        {"label": null, "size": 64000000000, "hotplug": true, "type": "disk", "uuid": null, "children": [
            {"label": "Backups", "size": 63000000000, "hotplug": true, "type": "part", "uuid": "1c0e7a52-9f3b-4d1e-8a0c-2b7f6e5d4c3a"}
        ]},
        {"label": "Inside", "size": 500000000000, "hotplug": false, "type": "part", "uuid": "aaaa-bbbb"},
        {"label": "Odd", "size": "1000", "hotplug": "1", "type": "part", "uuid": "x y"}
    ]}"#;
    let disks = usb_disks_in(said);
    assert_eq!(disks.len(), 2);
    assert_eq!((disks[0].label.as_str(), disks[0].uuid.as_deref()), ("Backups", Some("1c0e7a52-9f3b-4d1e-8a0c-2b7f6e5d4c3a")));
    assert_eq!((disks[1].label.as_str(), disks[1].uuid.as_deref(), disks[1].bytes), ("Odd", None, 1000));
}

/// Back up now (`systemctl start nami-backup-now`: an admin's password, through polkit).
pub fn back_up_now() -> Result<(), String> {
    let out = Command::new("systemctl").args(["start", "nami-backup-now.service"]).output().map_err(|e| format!("can't run systemctl: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(without_notes(&out.stderr)) }
}

pub fn my_backups() -> Result<serde_json::Value, String> {
    json(&["backup", "status", "--json"])
}

/// A backup of the person's home now (as them: no admin), and what it said.
pub fn my_backup_now() -> Result<String, String> {
    let out = nami().args(["backup", "now"]).output().map_err(|e| format!("can't run nami: {e}"))?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()) } else { Err(said(&out.stderr)) }
}

/// The system's nami-backup: what restores as root (never one NAMI_BACKUP names).
pub const NAMI_BACKUP_AS_ROOT: &str = "/run/current-system/sw/bin/nami-backup";

/// Bring `paths` back as backup `id` has them (as root, through pkexec).
pub fn restore(id: &str, paths: &[String]) -> Result<(), String> {
    let out = Command::new(pkexec()).arg(NAMI_BACKUP_AS_ROOT).arg("restore").arg(id).args(paths).output().map_err(|e| format!("can't run pkexec: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("The restore failed.").to_string()) }
}

// ---------- bringing your files (nami import <disk> --home) ----------

#[derive(Clone)]
pub struct OldDisk {
    pub device: String,
    pub label: Option<String>,
    pub bytes: u64,
    pub usb: bool,
    /// Where it's mounted (None: not yet).
    pub root: Option<String>,
    pub kind: Option<String>,
    /// `Ubuntu 22.04.4 LTS`, `Windows`, whose files.
    pub name: Option<String>,
}

impl OldDisk {
    pub fn title(&self) -> String {
        match (self.kind.as_deref(), &self.name) {
            (Some("copied"), Some(who)) => format!("Copy of {who}'s files"),
            (_, Some(n)) => n.clone(),
            _ => self.label.clone().unwrap_or_else(|| "Disk".into()),
        }
    }

    pub fn line(&self) -> String {
        let size = if self.bytes >= 1_000_000_000_000 { format!("{:.1} TB", self.bytes as f64 / 1e12) } else { format!("{} GB", self.bytes / 1_000_000_000) };
        let label = self.label.clone().filter(|l| Some(l) != self.name.as_ref());
        let what = match (&label, self.usb) {
            (Some(l), true) => format!("USB disk “{l}”"),
            (None, true) => "USB disk".into(),
            (Some(l), false) => format!("“{l}” on this computer"),
            (None, false) => "On this computer".into(),
        };
        let open = if self.root.is_none() { " · Not mounted" } else { "" };
        format!("{what} · {size}{open}")
    }
}

fn kind_of(root: &Path) -> Option<(String, String, String)> {
    let at = root.display().to_string();
    if root.join("Windows/System32").is_dir() && root.join("Users").is_dir() {
        return Some(("windows".into(), "Windows".into(), at));
    }
    if root.join("var/lib/dpkg/status").is_file() {
        let release = std::fs::read_to_string(root.join("etc/os-release")).unwrap_or_default();
        let name = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|n| n.trim_matches('"').to_string()).unwrap_or_else(|| "Linux".into());
        return Some(("linux".into(), name, at));
    }
    // A copy: at the top, or one folder down (`--home /media/disk/home`).
    let copied = |dir: &Path| std::fs::read_to_string(dir.join(".nami-home")).ok().map(|w| ("copied".to_string(), w.trim().to_string(), dir.display().to_string()));
    copied(root).or_else(|| std::fs::read_dir(root).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).find_map(|e| copied(&e.path())))
}

/// Disks with an old computer (or files copied for nami) on them, and unmounted ones that could have one.
pub fn old_disks() -> Vec<OldDisk> {
    let Ok(out) = Command::new("lsblk").args(["-J", "-b", "-o", "PATH,LABEL,FSTYPE,SIZE,MOUNTPOINT,TYPE,HOTPLUG"]).output() else { return Vec::new() };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else { return Vec::new() };
    let mut found = Vec::new();
    fn walk(v: &serde_json::Value, usb: bool, out: &mut Vec<OldDisk>) {
        for d in v.as_array().into_iter().flatten() {
            let usb = usb || d["hotplug"].as_bool() == Some(true);
            let s = |k: &str| d[k].as_str().filter(|x| !x.is_empty()).map(String::from);
            let bytes = d["size"].as_u64().or_else(|| d["size"].as_str().and_then(|x| x.parse().ok())).unwrap_or(0);
            let fs = s("fstype").unwrap_or_default();
            let fits = ["ntfs", "ext4", "ext3", "btrfs", "xfs", "exfat", "f2fs"].contains(&fs.as_str()) || (fs == "vfat" && bytes > 2_000_000_000);
            match s("mountpoint") {
                // This computer's own.
                Some(m) if m == "/" || m.starts_with("/boot") || m.starts_with("/nix") || m == "/home" || m.starts_with('[') => {}
                Some(m) => {
                    if let Some((kind, name, root)) = kind_of(Path::new(&m)) {
                        out.push(OldDisk { device: s("path").unwrap_or_default(), label: s("label"), bytes, usb, root: Some(root), kind: Some(kind), name: Some(name) });
                    }
                }
                None if fits => out.push(OldDisk { device: s("path").unwrap_or_default(), label: s("label"), bytes, usb, root: None, kind: None, name: None }),
                None => {}
            }
            walk(&d["children"], usb, out);
        }
    }
    walk(&v["blockdevices"], false, &mut found);
    found
}

/// Open a disk, as Files does (udisks: no password for a USB disk).
pub fn open_disk(device: &str) -> Result<(), String> {
    let out = Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b", device]).output().map_err(|e| format!("can't run udisksctl: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(without_notes(&out.stderr)) }
}

#[derive(Deserialize, Clone)]
pub struct HomePlan {
    pub kind: String,
    pub person: Option<String>,
    #[serde(default)]
    pub people: Vec<String>,
    #[serde(default)]
    pub items: Vec<HomeItem>,
}

#[derive(Deserialize, Clone)]
pub struct HomeItem {
    pub key: String,
    pub label: String,
    pub about: Option<String>,
    pub bytes: u64,
}

pub fn home_plan(root: &str, person: Option<&str>) -> Result<HomePlan, String> {
    let mut args = vec!["import", root, "--home", "--json"];
    if let Some(p) = person {
        args.extend(["--user", p]);
    }
    json(&args)
}

// ---------- your synced folders (the sync package's nami-sync) ----------

#[derive(Deserialize, Clone, Default)]
pub struct SyncStatus {
    pub id: String,
    #[serde(default)]
    pub folders: Vec<SyncFolder>,
    #[serde(default)]
    pub computers: Vec<SyncComputer>,
}

#[derive(Deserialize, Clone)]
pub struct SyncFolder {
    pub name: String,
    pub path: String,
    /// Syncthing's: idle, syncing, scanning, unknown...
    pub state: String,
    pub need: u64,
    pub bytes: u64,
}

#[derive(Deserialize, Clone)]
pub struct SyncComputer {
    pub name: String,
    pub id: String,
    pub online: bool,
}

// ---------- your setup on all your computers (`nami sync`) ----------

#[derive(Deserialize, Clone, Default)]
pub struct SetupSync {
    pub on: bool,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub computer: Option<String>,
    #[serde(default)]
    pub last: SetupLast,
    #[serde(default)]
    pub computers: Vec<SetupComputer>,
    #[serde(default)]
    pub entries: Vec<SetupEntry>,
    #[serde(default)]
    pub github_cli: bool,
}

#[derive(Deserialize, Clone, Default)]
pub struct SetupLast {
    #[serde(default)]
    pub tried: u64,
    #[serde(default)]
    pub ok: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub apply_error: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct SetupComputer {
    pub name: String,
    #[serde(default)]
    pub system: String,
    #[serde(default)]
    pub last: u64,
    #[serde(default)]
    pub this: bool,
}

/// One thing a sync changed here: "From laptop: added gimp", to undo.
#[derive(Deserialize, Clone)]
pub struct SetupEntry {
    pub id: u64,
    pub when: u64,
    #[serde(default)]
    pub from: Vec<String>,
    pub summary: String,
    #[serde(default)]
    pub clashes: Vec<SetupClash>,
    #[serde(default)]
    pub undone: bool,
}

#[derive(Deserialize, Clone)]
pub struct SetupClash {
    pub path: String,
    #[serde(default)]
    pub ours: Option<String>,
    #[serde(default)]
    pub theirs: Option<String>,
    pub took_theirs: bool,
}

impl SetupEntry {
    pub fn said(&self) -> String {
        let what = {
            let mut c = self.summary.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        };
        match self.from.as_slice() {
            [] => what,
            [one] => format!("From {one}: {}", self.summary),
            many => format!("From {}: {}", many.join(" and "), self.summary),
        }
    }
}

pub fn setup_sync() -> Result<SetupSync, String> {
    json(&["sync", "status", "--json"])
}

/// `nami sync on` (`repo`, else GitHub's via the browser): its steps, the GitHub code among them.
pub fn setup_sync_on(repo: Option<String>) -> UnboundedReceiver<Event> {
    let mut cmd = nami();
    cmd.args(["sync", "on", "--json"]);
    if let Some(r) = repo {
        cmd.arg(r);
    }
    steps(cmd, String::new())
}

pub fn setup_sync_run(args: &[&str]) -> Result<(), String> {
    let out = nami().arg("sync").args(args).stdin(Stdio::null()).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    Ok(())
}

/// `nami-sync status`; None when it isn't here (not set up, or not applied).
pub fn sync_status() -> Option<Result<SyncStatus, String>> {
    let out = match Command::new(std::env::var_os("NAMI_SYNC").unwrap_or_else(|| "nami-sync".into())).arg("status").output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(Err(format!("can't run nami-sync: {e}"))),
    };
    if !out.status.success() {
        return Some(Err(without_notes(&out.stderr)));
    }
    Some(serde_json::from_slice(&out.stdout).map_err(|e| format!("nami-sync status: {e}")))
}

// ---------- this computer (nami doctor --about, --hardware, the checks) ----------

pub fn about() -> Result<serde_json::Value, String> {
    let out = nami().args(["doctor", "--about", "--json"]).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(without_notes(&out.stderr));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("nami doctor --about: {e}"))
}

pub fn suggestions() -> Vec<Hardware> {
    nami().args(["doctor", "--hardware", "--json"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()).unwrap_or_default()
}

#[derive(Deserialize, serde::Serialize, Clone, Debug, PartialEq)]
pub struct Checked {
    pub check: String,
    pub ok: bool,
    pub saw: Option<String>,
}

pub fn checks() -> UnboundedReceiver<Checked> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        // Without the display: its desktop checks open and rearrange windows, not for a page that only looks.
        let Ok(mut child) = nami().args(["doctor", "--json"]).env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return };
        let Some(out) = child.stdout.take() else { return };
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(c) = serde_json::from_str::<Checked>(&line) {
                if tx.unbounded_send(c).is_err() {
                    break;
                }
            }
        }
        let _ = child.wait();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::Examples;

    #[test]
    fn an_edit_shows_before_it_is_written() {
        let mut doc = serde_json::json!({ "packages": ["gimp"], "namios": { "dock": { "on": true } } });
        super::apply_op(&mut doc, &serde_json::json!({ "add": { "path": ["packages"], "value": "vlc" } }));
        super::apply_op(&mut doc, &serde_json::json!({ "add": { "path": ["packages"], "value": "vlc" } }));
        super::apply_op(&mut doc, &serde_json::json!({ "remove": { "path": ["packages"], "value": "gimp" } }));
        super::apply_op(&mut doc, &serde_json::json!({ "set": { "path": ["namios", "keyboard", "keys"], "value": "mac" } }));
        super::apply_op(&mut doc, &serde_json::json!({ "unset": { "path": ["namios", "dock", "on"] } }));
        super::apply_op(&mut doc, &serde_json::json!({ "unset": { "path": ["nothing", "here"] } }));
        assert_eq!(doc, serde_json::json!({ "packages": ["vlc"], "namios": { "dock": {}, "keyboard": { "keys": "mac" } } }));
        let mut empty = serde_json::Value::Null;
        super::apply_op(&mut empty, &serde_json::json!({ "set": { "path": ["hostname"], "value": "ada" } }));
        assert_eq!(empty, serde_json::json!({ "hostname": "ada" }));
    }

    #[test]
    fn what_runs_as_root_is_the_systems_own() {
        // (Whatever NAMI and NAMI_BACKUP say: the system's own paths.)
        let c = super::nami_as_root();
        let program = c.get_program().to_string_lossy().into_owned();
        let first = c.get_args().next().unwrap().to_string_lossy().into_owned();
        assert!(program.starts_with('/') && program.ends_with("/pkexec"), "{program}");
        assert!(super::NAMI_AS_ROOT.contains(&first.as_str()), "{first}");
        assert!(super::NAMI_BACKUP_AS_ROOT.starts_with("/run/current-system/"));
    }

    #[test]
    fn what_failed_is_said_without_nami_s_notes() {
        let said = b"note: both package.nami and package.tray are in /etc/x/packages/flatpak: nami uses package.nami (package.tray can go)\nerror: the store is busy\n";
        assert_eq!(super::without_notes(said), "error: the store is busy");
        // (Only notes: they're what there is.)
        assert_eq!(super::without_notes(b"note: only this\n"), "note: only this");
        assert_eq!(super::without_notes(b"  plain  \n"), "plain");
    }

    #[test]
    fn a_new_user_file_is_what_nami_install_writes() {
        let start = format!("// Your apps and settings; `nami apply` makes your profile match.\nuser {} {{\n}}\n", crate::lang::name(&super::login()));
        // Nothing installed yet (or no nami to ask): an empty one.
        assert_eq!(super::new_user_text_from(""), start);
        // What's installed stays in it, so applying it doesn't take anything away.
        let t = super::new_user_text_from("// Generated by nami\nfrom nixpkgs import ripgrep\n\nuser ada {\n\tpackages {\n\t\tripgrep\n\t}\n}\n");
        assert_eq!(t, "// Your apps and settings; `nami apply` makes your profile match.\nfrom nixpkgs import ripgrep\n\nuser ada {\n\tpackages {\n\t\tripgrep\n\t}\n}\n");
        // From an older nami, in YAML.
        let t = super::new_user_text_from("packages:\n  - ripgrep\n  - cask:rectangle\n");
        assert!(t.contains("from nixpkgs import ripgrep\nfrom cask import rectangle\n") && crate::lang::from_str(&t).is_ok(), "{t}");
    }

    #[test]
    fn what_sets_up_the_system_is_known_by_its_package() {
        let e: Examples = serde_json::from_value(serde_json::json!({
            "computers": [{ "name": "namios" }],
            "packages": [{ "name": "docker", "computer": true }, { "name": "hello", "computer": false }, { "name": "old" }],
        }))
        .unwrap();
        assert!(e.sets_up_system("docker"));
        // An older nami says nothing: one person's, as before.
        assert!(!e.sets_up_system("hello") && !e.sets_up_system("old") && !e.sets_up_system("gimp"));
    }
}

/// Your file, as nami finds it (src/config/mod.rs, user_file): ~/.config/nami/user.nami
/// (`$XDG_CONFIG_HOME/nami` when that's set), or ~/user.nami in a home that has one.
pub fn user_file() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    user_file_with(&home, std::env::var_os("XDG_CONFIG_HOME").as_deref())
}

fn user_file_with(home: &Path, xdg_config_home: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    let dir = xdg_config_home.map(Path::new).filter(|p| p.is_absolute()).map_or_else(|| home.join(".config/nami"), |x| x.join("nami"));
    let (top, inside) = (existing(home.join("user.nami")), existing(dir.join("user.nami")));
    if top.symlink_metadata().is_ok() { top } else { inside }
}

/// A path as it's shown: in your home folder, with ~.
pub fn shown_path(p: &Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    match p.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() && home != Path::new("/") => format!("~/{}", rest.display()),
        _ => p.display().to_string(),
    }
}
