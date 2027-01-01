//! `nami import`: a Nix setup as nami files. A flake's dev shell becomes
//! project.nami, a home-manager configuration user.nami, a NixOS or
//! nix-darwin configuration system.nami.
//!
//! A flake's configuration is evaluated by Nix and asked for a piece at a
//! time (evaluated.rs, session.rs, eval.nix), going on without an input
//! that can't be fetched (inputs.rs, call.nix); a file by itself is read
//! without Nix (nix/expr.rs). A service comes over where nixpkgs' package
//! ships the unit, the unit is one command, or all its NixOS module makes
//! of its settings has a place in nami (units.rs). Nothing is dropped silently: what has no
//! nami equivalent is written as a comment at the end of the file.
//!
//! A whole computer (`nami import /`) becomes a config repo: see moving.rs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_yaml::{Mapping, Value};

use crate::config_edit::{self, Op};
use crate::index::Index;
use crate::nix::expr::{Eval, Param, Thunk, Val, SYSTEM};

mod darwin;
mod dconf;
mod debian;
mod evaluated;
pub(crate) use evaluated::{is_file, NO_TIME, TOO_LONG};
pub(crate) use inputs::NOT_FETCHED;
mod generated;
mod hive;
mod hm;
mod inputs;
mod mise;
pub mod moving;
mod nixos;
pub mod stored;
mod packages;
mod programs;
mod tree;
mod units;
mod windows;

pub use stored::{set_cached, set_git};

/// What apt was asked for by hand here, each with its version and nami's match (crate::outside).
pub fn apt_by_hand(root: &Path, apps: &moving::Apps) -> Vec<(String, String, moving::Match)> {
    debian::by_hand(root, apps)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Flake,
    HomeManager,
    Nixos,
    Darwin,
    /// mise.toml, .tool-versions, or a file that only says a language's version.
    Mise,
}

impl Kind {
    /// The flake output with configurations of this kind.
    fn configurations(self) -> &'static str {
        match self {
            Kind::Flake | Kind::Mise => "devShells",
            Kind::HomeManager => "homeConfigurations",
            Kind::Nixos => "nixosConfigurations",
            Kind::Darwin => "darwinConfigurations",
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Kind::Flake => "a Nix dev shell",
            Kind::HomeManager => "a home-manager configuration",
            Kind::Nixos => "a NixOS configuration",
            Kind::Darwin => "a nix-darwin configuration",
            Kind::Mise => "a project's tool versions",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Tier {
    System,
    User,
    Project,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Unconverted {
    pub what: String,
    pub why: String,
    /// Only unknown because it was read without Nix (`nix eval` may know it).
    #[serde(skip)]
    soft: bool,
}

/// A program's settings file, in its own format, for the config repo.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramFile {
    /// The package file's name for it (`settings`, `keymap`).
    pub setting: String,
    /// Its place in your home, without `~/`.
    pub home: String,
    /// Its place in home/ next to the nami file: the same as `home`.
    pub repo: String,
    pub text: Vec<u8>,
}

/// How a value names a package's file, in place of its store path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ref {
    /// A program, by its name.
    Command(String),
    /// A file in the profile.
    Path(String),
}

impl Ref {
    fn text(&self) -> &str {
        match self {
            Ref::Command(s) | Ref::Path(s) => s,
        }
    }
}

/// Every system has these: a script that runs one doesn't need its package.
const BASICS: &[&str] = &[
    "bash", "bash-interactive", "bashInteractive", "bashNonInteractive", "coreutils", "coreutils-full", "dbus", "diffutils", "findutils", "gawk", "getent", "glibc", "gnugrep", "gnused", "gnutar", "gzip", "hostname", "hostname-debian", "iproute2", "kmod", "less", "ncurses",
    "procps", "shadow", "su", "sudo", "systemd", "systemdMinimal", "util-linux", "util-linuxMinimal", "which",
];

/// Of a file's source under /run (a decrypted secret).
const MADE_AT_START: &str = "which is only there once something has made it: a secret goes in the file itself, as `content secret \"...\"`";

const RUNS_AS: &str = " runs as ";

/// How a package's origin starts when nobody listed it: something else has its store path.
const FROM_PATH: &str = "a store path in ";

#[derive(Debug, Default)]
pub struct Found {
    pub packages: Vec<(String, String)>,
    /// How values name the packages that are here for a store path (`FROM_PATH`).
    pub refs: BTreeMap<String, BTreeSet<Ref>>,
    pub env: BTreeMap<String, String>,
    pub aliases: BTreeMap<String, String>,
    /// NixOS's `environment.variables`/`sessionVariables`: the computer's.
    pub system_env: BTreeMap<String, String>,
    pub shell: BTreeMap<String, String>,
    pub login_shell: Option<String>,
    /// home.files: path relative to ~ -> text, settings or `{ source: <absolute path> }`.
    pub files: BTreeMap<String, Value>,
    pub settings: BTreeMap<String, BTreeMap<String, Value>>,
    /// A program's settings, as its package file declares them: package -> setting -> value.
    /// For your user.nami they become [`ProgramFile`]s.
    pub package_settings: BTreeMap<String, BTreeMap<String, Value>>,
    /// Programs' own settings files, written into home/ next to the nami file and linked
    /// from there: package -> its files.
    pub program_files: BTreeMap<String, Vec<ProgramFile>>,
    /// Each a command, or its settings (crate::project::Task).
    pub tasks: BTreeMap<String, Value>,
    pub develop: bool,
    /// NixOS's are the computer's; after `retarget`, the target file's.
    pub services: BTreeMap<String, Value>,
    /// home-manager's: services that are yours (`systemctl --user`).
    pub user_services: BTreeMap<String, Value>,
    pub etc_files: BTreeMap<String, Value>,
    pub unfree: Option<bool>,
    /// Files home-manager generated that the mappings don't cover, copied to
    /// `home/<path>` next to a user.nami (`files/<path>` next to another nami file).
    pub generated: BTreeMap<String, generated::Generated>,
    pub top: Vec<(Vec<String>, Value)>,
    /// Files, by their place, and scripts, by name, that a value may name (see Conv::own).
    pub extras: BTreeMap<String, generated::Generated>,
    pub scripts: BTreeMap<String, packages::Folder>,
    /// Package folders written next to the nami file, and listed in it.
    pub folders: Vec<packages::Folder>,
    /// Nami files added to system.nami's `include:` (`ubuntu`, `docker`).
    pub includes: Vec<String>,
    /// People in a group that's a nami file's `users:`: (group, login, where it was said).
    pub group_members: Vec<(String, String, String)>,
    /// Keys set only if a nami file ends up included: (file, path, value).
    pub if_included: Vec<(String, Vec<String>, Value)>,
    pub unconverted: Vec<Unconverted>,
    pub warnings: Vec<String>,
    /// Notes said of several things alike: the note, and what it's about.
    alike: BTreeMap<String, Vec<String>>,
    /// Keys only namiOS has, and the command that does the same on another distribution.
    elsewhere: Vec<(String, String)>,
}

impl Found {
    fn skip(&mut self, what: impl Into<String>, why: impl Into<String>) {
        let u = Unconverted { what: what.into(), why: why.into(), soft: false };
        if !self.unconverted.contains(&u) {
            self.unconverted.push(u);
        }
    }
    fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }
    /// `what` with a note others have too: they're said together.
    fn note(&mut self, what: impl Into<String>, note: &str) {
        self.alike.entry(note.into()).or_default().push(what.into());
    }

    fn say_together(&mut self) {
        for (note, what) in std::mem::take(&mut self.alike) {
            self.warn(format!("{}: {note}", what.join(", ")));
        }
        const SHOWN: usize = 6;
        let all = std::mem::take(&mut self.elsewhere);
        if !all.is_empty() {
            let commands: Vec<&str> = all.iter().map(|(_, c)| c.as_str()).take(SHOWN).collect();
            let more = if all.len() > SHOWN { ", and so on" } else { "" };
            let keys: Vec<&str> = all.iter().map(|(k, _)| k.as_str()).take(SHOWN).collect();
            self.warn(format!("only namiOS uses these keys: {}{more}. On another distribution: `{}`{more}", keys.join(", "), commands.join(" && ")));
        }
    }

    fn package(&mut self, attr: &str, origin: &str) {
        if !self.packages.iter().any(|(a, _)| a == attr) {
            self.packages.push((attr.to_string(), origin.to_string()));
        }
    }
    pub fn include(&mut self, file: &str) {
        if !self.includes.iter().any(|f| f == file) {
            self.includes.push(file.to_string());
        }
    }
}

/// apps.yaml's packages that are nami files of their own on nami's computer
/// (`docker`), and the groups those files manage.
fn feature_tables() -> &'static (BTreeMap<String, String>, BTreeMap<String, String>) {
    static T: std::sync::OnceLock<(BTreeMap<String, String>, BTreeMap<String, String>)> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        #[derive(serde::Deserialize)]
        struct Tables {
            features: BTreeMap<String, String>,
            #[serde(rename = "feature-groups")]
            groups: BTreeMap<String, String>,
        }
        let t: Tables = serde_yaml::from_str(include_str!("import/apps.yaml")).expect("import/apps.yaml");
        (t.features, t.groups)
    })
}

/// Ubuntu's name for a package of nami's (docker: docker.io); None when the same.
pub(crate) fn deb_name(name: &str) -> Option<&'static str> {
    static DEB: std::sync::OnceLock<Vec<(String, Option<String>)>> = std::sync::OnceLock::new();
    let deb = DEB.get_or_init(|| {
        #[derive(serde::Deserialize)]
        struct Tables {
            deb: serde_yaml::Mapping,
        }
        let t: Tables = serde_yaml::from_str(include_str!("import/apps.yaml")).expect("import/apps.yaml");
        t.deb.into_iter().filter_map(|(k, v)| Some((k.as_str()?.to_string(), v.as_str().map(String::from)))).collect()
    });
    deb.iter().find(|(_, v)| v.as_deref() == Some(name)).map(|(k, _)| k.as_str())
}

pub(crate) fn feature_group(group: &str) -> Option<&'static str> {
    feature_tables().1.get(group).map(String::as_str)
}

/// For a computer nami made: a package that's more than an app (a daemon, a
/// group, settings) comes as its nami file, and people in its group get it.
pub(crate) fn features(found: &mut Found, packages: bool) {
    let (files, _) = feature_tables();
    if packages {
        let (feature, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut found.packages).into_iter().partition(|(a, _)| files.contains_key(a));
        found.packages = rest;
        for (a, _) in feature {
            found.include(&files[&a]);
        }
    }
    for (group, login, what) in std::mem::take(&mut found.group_members) {
        let file = feature_group(&group).unwrap_or(&group);
        let included = found.includes.iter().any(|f| f == file);
        // One of os.users already: the group is theirs, as usermod -aG has it.
        let me = found.top.iter_mut().find(|(p, _)| p.len() == 2 && p[0] == "users" && p[1] == login).and_then(|(_, v)| v.as_mapping_mut());
        match me {
            Some(m) if included => {
                let groups = m.entry("groups".into()).or_insert(Value::Sequence(Vec::new()));
                if let Value::Sequence(g) = groups
                    && !g.contains(&Value::String(group.clone())) {
                        g.push(Value::String(group));
                    }
            }
            _ if included => found.skip(what, format!("the {group} group: `{group}` in `groups` under users.{login}, on a computer nami made; elsewhere `sudo usermod -aG {group} {login}`")),
            _ => found.skip(what, format!("the {group} group: `{file}` in `packages` (`nami new <the computer's folder> --from {file}` copies it from nami's examples) and `{group}` in `groups` under users.{login} set it up on a computer nami made ({file} wasn't installed here)")),
        }
    }
    for (file, path, v) in std::mem::take(&mut found.if_included) {
        if found.includes.contains(&file) {
            found.top.push((path, v));
        }
    }
}

pub struct Catalog<'a> {
    /// Where it was read from, for the versions a package had.
    index: Option<&'a Index>,
    names: HashSet<&'a str>,
    python: Vec<&'a str>,
    paths: HashMap<&'a str, &'a str>,
    pnames: HashMap<&'a str, &'a str>,
    unversioned: HashSet<&'a str>,
}

fn pname(name: &str) -> &str {
    let mut cut = name.len();
    for (i, _) in name.match_indices('-') {
        if name[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            cut = i;
            break;
        }
    }
    &name[..cut]
}

impl<'a> Catalog<'a> {
    pub fn new(names: impl IntoIterator<Item = &'a str>) -> Self {
        let names: HashSet<&str> = names.into_iter().collect();
        let mut sets: HashMap<&str, usize> = HashMap::new();
        for set in names.iter().filter_map(|n| n.split_once('.').map(|(set, _)| set)) {
            if set.strip_prefix("python3").and_then(|r| r.strip_suffix("Packages")).is_some_and(|v| v.chars().all(|c| c.is_ascii_digit())) {
                *sets.entry(set).or_default() += 1;
            }
        }
        let mut python: Vec<&str> = sets.keys().copied().collect();
        python.sort_by_key(|s| std::cmp::Reverse((sets[s], *s)));
        Catalog { index: None, names, python, paths: HashMap::new(), pnames: HashMap::new(), unversioned: HashSet::new() }
    }

    pub fn from_index(index: &'a Index) -> Self {
        let mut c = Catalog::new(index.iter().map(|(a, _)| a));
        c.index = Some(index);
        for (attr, pkg) in index.iter() {
            c.pnames.insert(attr, pname(&pkg.name));
            if pname(&pkg.name) == pkg.name {
                c.unversioned.insert(attr);
            }
            for p in pkg.outputs.values().flatten() {
                c.paths.insert(p.as_str(), attr);
            }
        }
        c
    }

    /// A package with no version in its name, so a store path without one can be it.
    pub fn versionless(&self, name: &str) -> bool {
        self.has(name) && (self.pnames.is_empty() || self.unversioned.contains(name))
    }

    pub fn has(&self, attr: &str) -> bool {
        self.names.contains(attr)
    }

    /// The package whose home is the repository `owner/repo` on GitHub or GitLab.
    fn of_repository(&self, repo: &str) -> Option<&'a str> {
        let home = |h: &str| h.split_once("//").map(|(_, h)| h).and_then(|h| h.split_once('/')).filter(|(host, _)| ["github.com", "gitlab.com"].contains(host)).map(|(_, p)| p.trim_end_matches('/').to_lowercase());
        let repo = repo.to_lowercase();
        self.index?.iter().filter(|(a, p)| !a.contains('.') && p.homepage.as_deref().and_then(home).is_some_and(|h| h == repo)).map(|(a, _)| a).min_by_key(|a| (a.len(), *a))
    }

    /// The attribute whose package is called `pn` (`code` -> `vscode`), the
    /// shortest if several are.
    pub fn attr_for_pname(&self, pn: &str) -> Option<String> {
        // Another language's or system's package only shares the name.
        const OTHERS: &[&str] = &["haskellPackages.", "rPackages.", "freebsd.", "openbsd.", "netbsd.", "darwin.", "typstPackages."];
        self.pnames.iter().filter(|(_, n)| **n == pn).map(|(a, _)| *a).filter(|a| !OTHERS.iter().any(|o| a.starts_with(o))).min_by_key(|a| (a.len(), *a)).map(String::from)
    }

    pub fn resolve(&self, attr: &str) -> Option<String> {
        if self.has(attr) {
            return Some(attr.to_string());
        }
            // nixpkgs names a variant attribute with a dash too: `vscode.fhs` is `vscode-fhs`.
        let dashed = attr.replace('.', "-");
        if attr.contains('.') && self.has(&dashed) {
            return Some(dashed);
        }
        let (set, rest) = attr.split_once('.')?;
        let set = set.strip_suffix(".pkgs").unwrap_or(set);
        let pythonish = set == "pythonPackages" || set == "python3" || (set.starts_with("python3") && set.ends_with("Packages"));
        let rest = if set == "python3" { rest.strip_prefix("pkgs.")? } else { rest };
        if pythonish
            && let Some(hit) = self.python.iter().map(|p| format!("{p}.{rest}")).find(|a| self.has(a)) {
                return Some(hit);
            }
        const MOVED: &[&str] = &["nodePackages", "nodePackages_latest", "gnome", "gnome3", "haskellPackages", "python3Packages", "pythonPackages", "xfce", "mate", "libsForQt5", "plasma5Packages", "xorg"];
        let last = attr.rsplit('.').next()?;
        (MOVED.contains(&set) || pythonish).then_some(last).filter(|l| self.has(l)).map(String::from)
    }
}

pub fn detect(path: &Path, to: Option<Tier>) -> Result<(Kind, PathBuf)> {
    let file = if path.is_dir() {
        let names = ["flake.nix", "shell.nix", "home.nix", "configuration.nix", "default.nix"];
        match names.iter().map(|n| path.join(n)).find(|f| f.is_file()) {
            Some(f) => f,
            // (A dotfiles repo has its person's: its files go into home/, as they are.)
            None => return mise::detect(path).filter(|_| to == Some(Tier::Project) || !mise::among_dotfiles(path)).map(|f| (Kind::Mise, f)).with_context(|| format!("no flake.nix, shell.nix, home.nix or configuration.nix, and no mise.toml or .tool-versions, in {}", path.display())),
        }
    } else if path.is_file() {
        path.to_path_buf()
    } else {
        bail!("{} doesn't exist", path.display());
    };
    if mise::detect(&file).is_some() {
        return Ok((Kind::Mise, file));
    }
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let kind = match name {
        "flake.nix" | "shell.nix" => Kind::Flake,
        "home.nix" => Kind::HomeManager,
        "configuration.nix" => Kind::Nixos,
        _ => {
            let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let code: String = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
            let has = |s: &str| code.contains(s);
            if (has("outputs") && has("inputs")) || has("mkShell") {
                Kind::Flake
            } else if ["environment.systemPackages", "boot.", "networking.", "users.users", "system.stateVersion", "fileSystems"].iter().any(|s| has(s)) {
                Kind::Nixos
            } else if has("home.") || has("programs.") || has("dconf.") || has("xdg.") {
                Kind::HomeManager
            } else {
                match to {
                    Some(Tier::System) => Kind::Nixos,
                    Some(Tier::User) => Kind::HomeManager,
                    Some(Tier::Project) => Kind::Flake,
                    None => bail!("can't tell whether {} is a flake, a home-manager or a NixOS configuration; say which with --to project|user|system", file.display()),
                }
            }
        }
    };
    Ok((kind, file))
}

pub struct Reader {
    pub ev: Eval,
    pub found: Found,
    want: Option<Tier>,
    shells: hm::Shells,
    /// NixOS services whose module's result is known: `service` leaves them to units.rs.
    modules: BTreeSet<String>,
    /// The units those modules write.
    module_units: BTreeSet<String>,
    /// Evaluated: an unknown value says why it is, not what it's written as.
    evaluated: bool,
}

const SOFT: &str = "not a nixpkgs package, or not one nami can read without Nix";

impl Reader {
    pub fn new(want: Option<Tier>) -> Self {
        Reader { ev: Eval::default(), found: Found::default(), want, shells: hm::Shells::default(), modules: BTreeSet::new(), module_units: BTreeSet::new(), evaluated: false }
    }

    fn force(&self, t: &Thunk) -> Val {
        self.ev.force(t)
    }

    fn empty_args() -> Thunk {
        Thunk::val(Val::Attrs(Rc::new(BTreeMap::new())))
    }

    /// Returns what `file` turned out to be: a flake may hold a home-manager or
    /// NixOS configuration.
    pub fn read(&mut self, kind: Kind, file: &Path) -> Result<Kind> {
        let kind = match kind {
            Kind::Flake => self.read_flake(file)?,
            k => {
                let v = self.ev.eval_file(file)?;
                self.module(v, k, 0);
                k
            }
        };
        for (what, why) in self.ev.skipped.take() {
            self.found.skip(what, why);
        }
        for w in self.ev.warnings.take() {
            self.found.warn(w);
        }
        for p in self.ev.bin_refs.take() {
            if !self.found.packages.iter().any(|(a, _)| *a == p) {
                self.found.warn(format!("{p}: its program is used by name rather than by its store path, so it's added as a package"));
            }
            self.found.package(&p, "a ${pkgs…}/bin path");
        }
        for p in self.ev.share_refs.take() {
            self.found.package(&p, "a ${pkgs…}/share path in shell code");
        }
        self.finish(kind, file);
        Ok(kind)
    }

    fn finish(&mut self, kind: Kind, file: &Path) {
        self.finish_shells();
        self.found.say_together();
        // (Some of the accounts services run as are known by now.)
        let accounts = self.found.etc_files.get(nixos::SYSUSERS).and_then(Value::as_str).unwrap_or_default().to_string();
        let top = &self.found.top;
        let known = |u: &str| top.iter().any(|(p, _)| p.len() == 2 && p[0] == "users" && p[1] == u) || accounts.lines().any(|l| l.starts_with(&format!("u {u} ")));
        self.found.warnings.retain(|w| !w.split_once(RUNS_AS).and_then(|(_, r)| r.split_once(':')).is_some_and(|(u, _)| known(u)));
        if matches!(kind, Kind::Nixos | Kind::Darwin) && self.want == Some(Tier::User) {
            self.found.skip(
                if kind == Kind::Nixos { "the rest of the NixOS configuration" } else { "the rest of the nix-darwin configuration" },
                format!("the computer's: packages, services and /etc files go in system.nami (`sudo nami import {} --to system`)", file.display()),
            );
        }
    }

    fn read_flake(&mut self, file: &Path) -> Result<Kind> {
        let top = self.ev.eval_file(file)?;
        let top = match top {
            Val::Lambda(..) => self.ev.apply(top, Self::empty_args(), None),
            v => v,
        };
        if let Val::Shell(m) = &top {
            self.shell(m);
            return Ok(Kind::Flake);
        }
        let Val::Attrs(top) = top else { bail!("{} has no devShell (or outputs) nami can read", file.display()) };
        if let Some(Val::Attrs(inputs)) = top.get("inputs").map(|t| self.force(t)) {
            for (name, t) in inputs.iter() {
                let url = match self.force(t) {
                    Val::Str(s, _) => s,
                    Val::Attrs(m) => m.get("url").and_then(|t| self.force(t).str().map(String::from)).unwrap_or_default(),
                    _ => String::new(),
                };
                self.ev.set_input(name, &url);
            }
        }
        let Some(outputs) = top.get("outputs").map(|t| self.force(t)) else { bail!("{} has no outputs", file.display()) };
        if let Val::Lambda(p, _, _) = &outputs
            && let Param::Pat { fields, .. } = &**p {
                for (name, _) in fields {
                    self.ev.set_input(name, "");
                }
            }
        let out = self.ev.apply(outputs, Self::empty_args(), None);
        let Val::Attrs(out) = out else { bail!("couldn't read the outputs of {}", file.display()) };
        let order: &[Kind] = match self.want {
            // A NixOS configuration's home-manager users (yours) before a dev shell.
            Some(Tier::User) => &[Kind::HomeManager, Kind::Nixos, Kind::Darwin, Kind::Flake],
            Some(Tier::System) => &[Kind::Nixos, Kind::Darwin, Kind::Flake, Kind::HomeManager],
            _ => &[Kind::Flake, Kind::HomeManager, Kind::Nixos, Kind::Darwin],
        };
        for kind in order {
            match kind {
                Kind::Flake => {
                    if let Some(shell) = self.find_shell(&out) {
                        match shell {
                            Val::Shell(m) => self.shell(&m),
                            Val::Unknown(t) => self.found.unconverted.push(Unconverted { what: t, why: "a dev shell nami couldn't read without Nix".into(), soft: true }),
                            _ => self.found.skip("devShell", "not a mkShell nami can read"),
                        }
                        return Ok(Kind::Flake);
                    }
                }
                // (Never a flake's.)
                Kind::Mise => {}
                Kind::HomeManager | Kind::Nixos | Kind::Darwin => {
                    let key = kind.configurations();
                    let Some(Val::Attrs(configs)) = out.get(key).map(|t| self.force(t)) else { continue };
                    let Some(name) = self.pick(&configs, key) else { continue };
                    let config = self.force(&configs[&name]);
                    self.module(config, *kind, 0);
                    return Ok(*kind);
                }
            }
        }
        bail!("found no devShells, homeConfigurations or nixosConfigurations in {}", file.display())
    }

    fn pick(&mut self, configs: &BTreeMap<String, Thunk>, key: &str) -> Option<String> {
        let user = std::env::var("USER").unwrap_or_default();
        let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string();
        let name = configs
            .keys()
            .find(|n| !user.is_empty() && (**n == user || n.starts_with(&format!("{user}@"))))
            .or_else(|| configs.keys().find(|n| !host.is_empty() && **n == host))
            .or_else(|| configs.keys().next())?
            .clone();
        if configs.len() > 1 {
            let all: Vec<&str> = configs.keys().map(String::as_str).collect();
            self.found.warn(format!("{key} has {}; imported {name}", all.join(", ")));
        }
        Some(name)
    }

    /// `devShells.<system>.default` (or the only one), or the older `devShell.<system>`.
    fn find_shell(&mut self, out: &BTreeMap<String, Thunk>) -> Option<Val> {
        for key in ["devShells", "devShell"] {
            let Some(Val::Attrs(systems)) = out.get(key).map(|t| self.force(t)) else { continue };
            let system = if systems.contains_key(SYSTEM) {
                SYSTEM.to_string()
            } else {
                let first = systems.keys().next()?.clone();
                self.found.warn(format!("{key} has nothing for {SYSTEM}; read {first}'s"));
                first
            };
            let v = self.force(&systems[&system]);
            if key == "devShell" {
                return Some(v);
            }
            let Val::Attrs(shells) = v else { return Some(v) };
            let name = if shells.contains_key("default") { "default".to_string() } else { shells.keys().next()?.clone() };
            for other in shells.keys().filter(|n| **n != name) {
                self.found.skip(format!("devShells.{system}.{other}"), "one shell per project file: only the default is imported");
            }
            return Some(self.force(&shells[&name]));
        }
        None
    }

    fn shell(&mut self, m: &BTreeMap<String, Thunk>) {
        for (k, t) in m {
            let v = self.force(t);
            match k.as_str() {
                "packages" | "nativeBuildInputs" | "buildInputs" | "propagatedBuildInputs" | "propagatedNativeBuildInputs" | "depsBuildBuild" => {
                    let items = self.ev.list(&v);
                    // Libraries to build against: a build environment, as `nix develop` gives.
                    if k == "buildInputs" && !items.is_empty() {
                        self.found.develop = true;
                    }
                    for item in items {
                        self.package(item, &format!("devShell {k}"), true);
                    }
                }
                "inputsFrom" => {
                    if !self.ev.list(&v).is_empty() {
                        self.found.skip("inputsFrom", "the build inputs of other derivations: list the tools you need under packages");
                    }
                }
                "shellHook" => self.shell_hook(&v),
                "name" | "pname" | "version" | "meta" | "passthru" | "stdenv" => {}
                "env" => {
                    if let Val::Attrs(env) = v {
                        for (name, t) in env.iter() {
                            let v = self.force(t);
                            self.env(name, &v, &format!("env.{name}"), false);
                        }
                    }
                }
                _ => self.env(k, &v, k, false),
            }
        }
    }

    fn shell_hook(&mut self, v: &Val) {
        let Val::Str(text, _) = v else {
            self.found.skip("shellHook", "couldn't read it");
            return;
        };
        let mut rest = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let export = line.strip_prefix("export ").and_then(|r| r.split_once('=')).filter(|(n, _)| valid_env_name(n));
            match export {
                Some((name, value)) => {
                    let value = value.trim();
                    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))).unwrap_or(value);
                    if value.contains(['$', '`']) {
                        rest.push(line);
                    } else {
                        self.found.env.entry(name.to_string()).or_insert_with(|| value.to_string());
                    }
                }
                None => rest.push(line),
            }
        }
        if !rest.is_empty() {
            let first: String = rest[0].chars().take(60).collect();
            let lines = if rest.len() == 1 { "a line".to_string() } else { format!("{} lines", rest.len()) };
            self.found.skip("shellHook", format!("{lines} of shell nami doesn't run when entering the project: `{first}`"));
        }
    }

    fn env(&mut self, name: &str, v: &Val, what: &str, home: bool) {
        if !valid_env_name(name) {
            self.found.skip(what, "not a valid variable name");
            return;
        }
        let value = match v {
            Val::Null => return,
            Val::Str(s, true) => s.clone(),
            Val::Int(n) => n.to_string(),
            Val::Float(f) => f.to_string(),
            Val::Bool(b) => if *b { "1".into() } else { String::new() },
            Val::Path(p) => p.display().to_string(),
            Val::Str(..) => return self.found.skip(what, "refers to Nix store paths or options nami can't know"),
            // NixOS joins a list with ':'.
            Val::List(_) => match self.strs(v) {
                Some(items) => items.join(":"),
                None => return self.found.skip(what, "a list with values only Nix knows"),
            },
            Val::Unknown(why) if self.evaluated => return self.found.skip(what, why),
            Val::Unknown(t) => return self.found.skip(what, format!("computed by Nix (`{t}`)")),
            _ => return self.found.skip(what, "not a plain value"),
        };
        // Your own file may name your home; a project's is shared.
        let value = match (&self.ev.home_dir, home) {
            (Some(h), true) => value.replace("${HOME}", h).replace("$HOME", h),
            _ => value,
        };
        self.found.env.entry(name.to_string()).or_insert(value);
    }

    fn package(&mut self, item: Val, origin: &str, tasks: bool) {
        match item {
            Val::Pkg(p) if !p.is_empty() => self.found.package(&p, origin),
            Val::WithPkgs(interp, items) => {
                self.found.package(&interp, origin);
                for t in items.iter() {
                    let v = self.force(t);
                    self.package(v, origin, tasks);
                }
            }
            Val::Script { name, text, exact, inputs } => {
                if tasks && exact {
                    self.found.tasks.entry(name).or_insert_with(|| text.trim_end().into());
                    for t in inputs {
                        let v = self.force(&t);
                        self.package(v, origin, tasks);
                    }
                } else {
                    match packages::script(&name, &text).filter(|_| exact) {
                        Some(f) => {
                            self.found.folder(f);
                            for t in inputs {
                                let v = self.force(&t);
                                self.package(v, origin, tasks);
                            }
                        }
                        None => self.found.skip(format!("{origin}: {name}"), "a script with something in it only Nix builds"),
                    }
                }
            }
            Val::Null => {}
            Val::Unknown(why) if self.evaluated => self.found.skip(format!("{origin}: a package"), why),
            Val::Unknown(t) => self.found.unconverted.push(Unconverted { what: t, why: SOFT.into(), soft: true }),
            Val::Str(s, _) => self.found.skip(s, "a string, not a package"),
            Val::Path(p) => self.found.skip(p.display().to_string(), "a local Nix file: a package only Nix can build"),
            _ => self.found.skip(origin, "not a package"),
        }
    }

    fn module(&mut self, v: Val, kind: Kind, depth: usize) {
        if depth > 8 {
            return self.found.skip("imports", "nested too deeply");
        }
        // Your user file from a NixOS configuration: only what's yours in it
        // (home-manager.users.<you>, users.users.<you>.packages, user units).
        let user_only = kind == Kind::Nixos && self.want == Some(Tier::User);
        let v = match v {
            Val::Lambda(..) => self.ev.apply(v, Self::empty_args(), None),
            Val::Path(p) => {
                if p.file_name().is_some_and(|n| n == "hardware-configuration.nix") {
                    if user_only {
                        return;
                    }
                    return self.found.skip("hardware-configuration.nix", "this machine's disks and drivers: NixOS-only");
                }
                match self.ev.import(&p) {
                    Ok(v) => return self.module(v, kind, depth + 1),
                    Err(e) => return self.found.skip(p.display().to_string(), format!("couldn't read it: {e:#}")),
                }
            }
            Val::Config(modules) => {
                for t in modules.iter() {
                    let m = self.force(t);
                    self.module(m, kind, depth + 1);
                }
                return;
            }
            v => v,
        };
        let m = match v {
            Val::Attrs(m) => m,
            Val::Null => return,
            Val::Unknown(_) if user_only => return,
            Val::Unknown(t) if t.starts_with("home-manager.nixosModules") || t.starts_with("home-manager.darwinModules") => return,
            Val::Unknown(t) if t.starts_with("nixos-hardware.") => return self.found.skip(t, "tweaks for this computer's model: NixOS-only (the distro's kernel and firmware cover most)"),
            Val::Unknown(t) => return self.found.skip(t, "a module nami couldn't read"),
            _ => return self.found.skip("a module", "not something nami can read"),
        };
        let structural = ["config", "options", "imports", "meta", "_file", "key", "disabledModules"];
        let m = if m.contains_key("config") && m.keys().all(|k| structural.contains(&k.as_str())) {
            if let Some(imports) = m.get("imports") {
                let v = self.force(imports);
                self.imports(&v, kind, depth);
            }
            match self.force(&m["config"]) {
                Val::Attrs(c) => c,
                _ => return,
            }
        } else {
            m
        };
        if kind == Kind::Darwin {
            return self.darwin(&m, depth);
        }
        let nixos = kind == Kind::Nixos;
        for (k, t) in m.iter() {
            if user_only && !matches!(k.as_str(), "imports" | "home-manager" | "users" | "programs" | "systemd") {
                continue;
            }
            let v = self.force(t);
            if matches!(v, Val::Null) {
                continue;
            }
            match k.as_str() {
                "imports" => self.imports(&v, kind, depth),
                "options" | "meta" | "_file" | "key" | "_module" | "disabledModules" => {}
                "programs" => {
                    for (name, t) in self.attrs(&v) {
                        let pv = self.force(&t);
                        if user_only {
                            self.nixos_user_units(&name, &pv);
                        } else {
                            self.program(&name, &pv, kind);
                        }
                    }
                }
                "boot" if nixos => self.boot(&v),
                "time" | "networking" | "i18n" | "console" if nixos && self.nixos_os(k, &v) => {}
                "home" if !nixos => self.home(&v),
                "xdg" if !nixos => {
                    for (k, t) in self.attrs(&v) {
                        let xv = self.force(&t);
                        match k.as_str() {
                            "configFile" => self.files(&xv, ".config/", "xdg.configFile"),
                            "dataFile" => self.files(&xv, ".local/share/", "xdg.dataFile"),
                            "enable" => {}
                            _ => self.found.skip(format!("xdg.{k}"), "no nami equivalent"),
                        }
                    }
                }
                "dconf" if !nixos => {
                    if let Some(Val::Attrs(s)) = self.ev.select(&v, "settings") {
                        self.dconf(&s);
                    }
                }
                "environment" if nixos => self.environment(&v),
                "gtk" if !nixos => self.gtk(&v),
                "fonts" => {
                    for (k, t) in self.attrs(&v) {
                        let fv = self.force(&t);
                        match k.as_str() {
                            "packages" | "fonts" => {
                                for item in self.ev.list(&fv) {
                                    self.package(item, &format!("fonts.{k}"), false);
                                }
                            }
                            "fontconfig" | "enableDefaultPackages" => {}
                            _ => self.found.skip(format!("fonts.{k}"), "font configuration: no nami equivalent"),
                        }
                    }
                }
                "users" if nixos => self.users(&v),
                "home-manager" if nixos => {
                    let users = self.ev.select(&v, "users").map(|u| self.attrs(&u)).unwrap_or_default();
                    for (user, t) in users {
                        if self.want == Some(Tier::User) && self.is_me(&user, users_len(&v, &self.ev)) {
                            let hm = self.force(&t);
                            self.module(hm, Kind::HomeManager, depth + 1);
                        } else {
                            self.found.skip(format!("home-manager.users.{user}"), format!("{user}'s home-manager settings: import them into your user.nami with `nami import <file> --to user`"));
                        }
                    }
                }
                "nixpkgs" => self.nixpkgs(&v),
                "launchd" if !nixos => self.hm_launchd(&v),
                "services" => {
                    for (s, t) in self.attrs(&v) {
                        let sv = self.force(&t);
                        self.service(&s, &sv, kind);
                    }
                }
                "system" if nixos => {
                    for (s, _) in self.attrs(&v).into_iter().filter(|(s, _)| s != "stateVersion") {
                        self.found.skip(format!("system.{s}"), "NixOS system configuration: no nami equivalent");
                    }
                }
                "news" | "manual" | "targets" | "submoduleSupport" if !nixos => {}
                "systemd" => self.systemd(&v, kind),
                "virtualisation" if nixos => self.virtualisation(&v),
                _ if nixos => self.found.skip(k, "NixOS system configuration: nami manages packages, not the OS"),
                _ => self.found.skip(k, "no nami equivalent"),
            }
        }
    }

    fn nixpkgs(&mut self, v: &Val) {
        if let Some(o) = self.ev.select(v, "overlays")
            && !self.ev.list(&o).is_empty() {
                self.found.skip("nixpkgs.overlays", "nami uses nixpkgs without overlays; packages an overlay adds or changes aren't in the catalog");
            }
        if let Some(c) = self.ev.select(v, "config") {
            if let Some(Val::Bool(false)) = self.ev.select(&c, "allowUnfree") {
                self.found.unfree = Some(false);
            }
            if let Some(p) = self.ev.select(&c, "permittedInsecurePackages").and_then(|p| self.strs(&p)).filter(|p| !p.is_empty()) {
                self.found.skip(
                    "nixpkgs.config.permittedInsecurePackages",
                    format!("allowed here though nixpkgs marks them insecure ({}); nami's catalog leaves insecure packages out, so what needs them may not install", p.join(", ")),
                );
            }
        }
    }

    fn imports(&mut self, v: &Val, kind: Kind, depth: usize) {
        for item in self.ev.list(v) {
            self.module(item, kind, depth + 1);
        }
    }

    fn attrs(&self, v: &Val) -> Vec<(String, Thunk)> {
        match v {
            Val::Attrs(m) => m.iter().map(|(k, t)| (k.clone(), t.clone())).collect(),
            _ => Vec::new(),
        }
    }

    fn is_me(&self, user: &str, users: usize) -> bool {
        users == 1 || self.ev.user.as_deref() == Some(user)
    }

    fn home(&mut self, v: &Val) {
        for (k, t) in self.attrs(v) {
            let hv = self.force(&t);
            match k.as_str() {
                "packages" => {
                    for item in self.ev.list(&hv) {
                        self.package(item, "home.packages", false);
                    }
                }
                "sessionVariables" => {
                    for (name, t) in self.attrs(&hv) {
                        let v = self.force(&t);
                        self.env(&name, &v, &format!("home.sessionVariables.{name}"), true);
                    }
                }
                "shellAliases" => self.aliases(&hv, "home.shellAliases"),
                "file" => self.files(&hv, "", "home.file"),
                "pointerCursor" => self.pointer_cursor(&hv),
                "sessionPath" => match self.strs(&hv) {
                    Some(dirs) if !dirs.is_empty() => {
                        let dirs = dirs.join(":");
                        let path = self.found.env.entry("PATH".into()).or_insert_with(|| "$PATH".into());
                        *path = format!("{dirs}:{path}");
                    }
                    Some(_) => {}
                    None => self.found.skip("home.sessionPath", "refers to values only Nix knows"),
                },
                "username" | "homeDirectory" | "stateVersion" | "enableNixpkgsReleaseCheck" => {}
                _ => self.found.skip(format!("home.{k}"), "no nami equivalent"),
            }
        }
    }

    fn aliases(&mut self, v: &Val, what: &str) {
        for (name, t) in self.attrs(v) {
            match self.force(&t) {
                Val::Str(s, true) => {
                    self.found.aliases.entry(name).or_insert(s);
                }
                Val::Null => {}
                _ => self.found.skip(format!("{what}.{name}"), "refers to values only Nix knows"),
            }
        }
    }

    fn files(&mut self, v: &Val, prefix: &str, what: &str) {
        for (name, t) in self.attrs(v) {
            let spec = self.force(&t);
            let what = format!("{what}.\"{name}\"");
            let Val::Attrs(s) = spec else {
                if !matches!(spec, Val::Null) {
                    self.found.skip(what, "not a { text } or { source }");
                }
                continue;
            };
            let get = |r: &Self, k: &str| s.get(k).map(|t| r.force(t));
            if matches!(get(self, "enable"), Some(Val::Bool(false))) {
                continue;
            }
            let mut rel = match get(self, "target") {
                Some(Val::Str(t, true)) => t,
                _ => name.clone(),
            };
            if let Some(h) = &self.ev.home_dir {
                rel = rel.strip_prefix(&format!("{h}/")).map(String::from).unwrap_or(rel);
            }
            let rel = format!("{prefix}{}", rel.trim_start_matches("~/"));
            if rel.starts_with('/') || rel.split('/').any(|c| c == "..") {
                self.found.skip(what, "outside your home directory");
                continue;
            }
            let content = match (get(self, "text"), get(self, "source")) {
                (Some(Val::Str(text, true)), _) => Value::String(text),
                (Some(Val::Str(..)), _) => {
                    self.found.skip(format!("{what}.text"), "refers to Nix store paths or options nami can't know");
                    continue;
                }
                (_, Some(Val::Path(p))) if p.starts_with("/run") => {
                    self.found.skip(what, format!("{}, {MADE_AT_START}", p.display()));
                    continue;
                }
                (_, Some(Val::Str(p, true))) if p.starts_with("/run/") => {
                    self.found.skip(what, format!("{p}, {MADE_AT_START}"));
                    continue;
                }
                (_, Some(Val::Path(p))) if !p.starts_with("/nix/store") => {
                    if !p.exists() {
                        self.found.warn(format!("{what}: {} doesn't exist", p.display()));
                    }
                    source(&p.display().to_string())
                }
                // (One of the flake's own files is copied to its place itself: read_generated.)
                (_, Some(Val::Str(p, true))) if p.starts_with('/') && !p.starts_with("/nix/store") && !p.contains(evaluated::EXTRAS) => source(&p),
                (_, Some(_)) => {
                    self.found.skip(format!("{what}.source"), "built by Nix, not a file next to your config");
                    continue;
                }
                _ => {
                    self.found.skip(what, "neither text nor source");
                    continue;
                }
            };
            if matches!(get(self, "executable"), Some(Val::Bool(true))) {
                // A program: in home/, where a file keeps its mode.
                if let Value::String(t) = &content {
                    self.found.generated.insert(rel, generated::Generated::Program(t.clone()));
                    continue;
                }
                self.found.warn(format!("{what}: {} has to be executable (`chmod +x`)", content["source"].as_str().unwrap_or_default()));
            }
            if get(self, "onChange").is_some() {
                self.found.skip(format!("{what}.onChange"), "nami doesn't run commands when a file changes");
            }
            self.found.files.entry(rel).or_insert(content);
        }
    }

    /// `dconf.settings."org/gnome/desktop/interface".color-scheme` ->
    /// `settings: org.gnome.desktop.interface: color-scheme`.
    fn dconf(&mut self, m: &BTreeMap<String, Thunk>) {
        for (path, t) in m {
            let path = path.trim_matches('/');
            // Each custom key binding is at a path of its own.
            let schema = match path.starts_with(dconf::CUSTOM_KEYS) {
                true => format!("{}:/{path}/", dconf::CUSTOM_SCHEMA),
                false => path.replace('/', "."),
            };
            for (key, t) in self.attrs(&self.force(t)) {
                let v = self.force(&t);
                let what = format!("dconf.settings.\"{path}\".{key}");
                if let Some(Val::Str(g, true)) = self.ev.select(&v, "__gvariant") {
                    let tagged = serde_yaml::value::TaggedValue { tag: serde_yaml::value::Tag::new("gvariant"), value: Value::String(g) };
                    self.found.settings.entry(schema.clone()).or_default().entry(key).or_insert(Value::Tagged(Box::new(tagged)));
                    continue;
                }
                match self.ev.to_yaml(&v) {
                    Ok(y) if crate::settings::gvariant(&y).is_ok() => {
                        self.found.settings.entry(schema.clone()).or_default().entry(key).or_insert(y);
                    }
                    Ok(_) => self.found.skip(what, "not text, a number, true/false or a list"),
                    Err(why) => self.found.skip(what, format!("{why}: nami settings are text, numbers, true/false or lists")),
                }
            }
        }
    }

    fn environment(&mut self, v: &Val) {
        for (k, t) in self.attrs(v) {
            let ev = self.force(&t);
            match k.as_str() {
                "systemPackages" => {
                    for item in self.ev.list(&ev) {
                        self.package(item, "environment.systemPackages", false);
                    }
                }
                "variables" | "sessionVariables" => {
                    for (name, t) in self.attrs(&ev) {
                        let v = self.force(&t);
                        let mine = self.found.env.remove(&name);
                        self.env(&name, &v, &format!("environment.{k}.{name}"), false);
                        if let Some(value) = self.found.env.remove(&name) {
                            self.found.system_env.entry(name.clone()).or_insert(value);
                        }
                        if let Some(m) = mine {
                            self.found.env.insert(name, m);
                        }
                    }
                }
                "shellAliases" => self.aliases(&ev, "environment.shellAliases"),
                "etc" => self.etc(&ev),
                _ => self.found.skip(format!("environment.{k}"), "NixOS system configuration: no nami equivalent"),
            }
        }
    }

    /// `users.users.<user>.shell`: true when the user's entry in the system file says it.
    fn login_shell(&mut self, user: &str, v: &Val, person: bool) -> Option<String> {
        let user_only = self.want == Some(Tier::User);
        let Some(sh) = self.ev.select(v, "shell").filter(|s| !matches!(s, Val::Null)) else { return None };
        let name = match &sh {
            Val::Pkg(p) => p.clone(),
            v => v.str().map(|s| s.rsplit('/').next().unwrap_or(s).to_string()).unwrap_or_else(|| "it".into()),
        };
        if user_only && crate::home::LOGIN_SHELLS.contains(&name.as_str()) {
            self.found.login_shell = Some(name.clone());
            self.found.package(&name, &format!("users.users.{user}.shell"));
        } else if person && crate::home::LOGIN_SHELLS.contains(&name.as_str()) {
            self.found.package(&name, &format!("users.users.{user}.shell"));
            self.found.elsewhere.push((format!("users.{user}.login-shell"), format!("sudo chsh -s \"$(command -v {name})\" {user}")));
            return Some(name);
        } else if name != "bash" {
            self.found.skip(
                format!("users.users.{user}.shell"),
                format!("the login shell: nami doesn't change it; run `chsh -s \"$(command -v {name})\"` (the path has to be in /etc/shells)"),
            );
        }
        None
    }

    fn users(&mut self, v: &Val) {
        let users = self.ev.select(v, "users").map(|u| self.attrs(&u)).unwrap_or_default();
        let n = users.len();
        let user_only = self.want == Some(Tier::User);
        let mut accounts = String::new();
        for (user, t) in users {
            let uv = self.force(&t);
            if user_only && !self.is_me(&user, n) {
                continue;
            }
            if !user_only && (!user.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') || user.chars().any(|c| c.is_ascii_uppercase())) {
                self.found.skip(format!("users.users.{user}"), "a login is lowercase letters, digits, - and _, starting with a letter");
                continue;
            }
            // A person, not a service account.
            let person = matches!(self.ev.select(&uv, "isNormalUser"), Some(Val::Bool(true)));
            if !user_only && matches!(self.ev.select(&uv, "isSystemUser"), Some(Val::Bool(true))) {
                accounts += &self.service_account(&user, &uv);
                continue;
            }
            let shell = if user_only || person { self.login_shell(&user, &uv, person && !user_only) } else { None };
            let groups = self.ev.select(&uv, "extraGroups").and_then(|g| self.strs(&g)).unwrap_or_default();
            // (Several files may each add the same one.)
            let mut seen = BTreeSet::new();
            let groups: Vec<String> = groups.into_iter().filter(|g| seen.insert(g.clone())).collect();
            let what = format!("users.users.{user}.extraGroups");
            let (feature, mut more): (Vec<String>, Vec<String>) = groups.into_iter().partition(|g| feature_group(g).is_some());
            for f in feature {
                self.found.group_members.push((f, user.clone(), what.clone()));
            }
            if !user_only && person {
                let mut me = Mapping::new();
                // An admin if in wheel.
                if more.iter().any(|g| g == "wheel") {
                    more.retain(|g| g != "wheel");
                    me.insert("admin".into(), Value::Bool(true));
                }
                if let Some(Val::Str(d, true)) = self.ev.select(&uv, "description") {
                    me.insert("name".into(), Value::String(d));
                }
                if !more.is_empty() {
                    self.found.elsewhere.push((format!("users.{user}"), format!("sudo usermod -aG {} {user}", more.join(","))));
                    me.insert("groups".into(), Value::Sequence(std::mem::take(&mut more).into_iter().map(Value::String).collect()));
                }
                let keys = self.ev.select(&uv, "openssh").and_then(|o| self.ev.select(&o, "authorizedKeys")).and_then(|k| self.ev.select(&k, "keys")).map(|k| self.ev.list(&k)).unwrap_or_default();
                let (mut good, mut bad) = (Vec::new(), 0);
                for k in keys {
                    match k {
                        Val::Str(k, true) if good.contains(&Value::String(k.trim().into())) => {}
                        Val::Str(k, true) if crate::config::computer::ssh_key(k.trim()).is_ok() => good.push(Value::String(k.trim().into())),
                        _ => bad += 1,
                    }
                }
                if !good.is_empty() {
                    me.insert("ssh-key".into(), if good.len() == 1 { good.remove(0) } else { Value::Sequence(good) });
                }
                if let Some(sh) = shell {
                    me.insert("login-shell".into(), Value::String(sh));
                }
                if bad > 0 {
                    self.found.skip(format!("users.users.{user}.openssh.authorizedKeys.keys"), format!("{bad} of them with options in front, or not whole: put them in ~/.ssh/authorized_keys"));
                }
                self.found.top.push((path(&["users", &user]), Value::Mapping(me)));
                self.password(&user, &uv);
            }
            if !more.is_empty() {
                self.found.skip(what, format!("`sudo usermod -aG {} {user}`", more.join(",")));
            }
            let Some(pkgs) = self.ev.select(&uv, "packages") else { continue };
            if user_only {
                for item in self.ev.list(&pkgs) {
                    self.package(item, &format!("users.users.{user}.packages"), false);
                }
            } else if !self.ev.list(&pkgs).is_empty() {
                self.found.skip(format!("users.users.{user}.packages"), format!("{user}'s own apps: import them into their user.nami with `nami import <file> --to user`"));
            }
        }
        if user_only {
            return;
        }
        for (group, t) in self.ev.select(v, "groups").map(|g| self.attrs(&g)).unwrap_or_default() {
            let g = self.force(&t);
            let id = match self.ev.select(&g, "gid") {
                Some(Val::Int(n)) => n.to_string(),
                _ => "-".into(),
            };
            accounts += &format!("g {group} {id}\n");
            for m in self.ev.select(&g, "members").and_then(|m| self.strs(&m)).unwrap_or_default() {
                accounts += &format!("m {m} {group}\n");
            }
        }
        if !accounts.is_empty() {
            self.found.etc_files.entry(nixos::SYSUSERS.into()).or_insert(Value::String(accounts));
            self.found.warn(format!("{}: the accounts and groups for services are made at the next start, or now with `sudo systemd-sysusers`", nixos::SYSUSERS));
        }
    }

    /// A service's account, as a line of sysusers.d.
    fn service_account(&mut self, user: &str, v: &Val) -> String {
        let text = |r: &Self, k: &str| match r.ev.select(v, k) {
            Some(Val::Str(s, true)) if !s.is_empty() => Some(s),
            Some(Val::Path(p)) => Some(p.display().to_string()),
            _ => None,
        };
        let id = match self.ev.select(v, "uid") {
            Some(Val::Int(n)) => n.to_string(),
            _ => "-".into(),
        };
        if let Some(g) = text(self, "group").filter(|g| g != user) {
            self.found.skip(format!("users.users.{user}.group"), format!("its own group is {user}, and `sudo usermod -g {g} {user}` changes it"));
        }
        // (The shell's store path became a program's name: not a path sysusers takes.)
        let shell = text(self, "shell").filter(|s| s.starts_with('/'));
        let home = text(self, "home").unwrap_or_else(|| "-".into());
        let mut out = format!("u {user} {id} \"{}\" {home}{}\n", text(self, "description").unwrap_or_default().replace('"', "'"), shell.map(|s| format!(" {s}")).unwrap_or_default());
        for g in self.ev.select(v, "extraGroups").and_then(|g| self.strs(&g)).unwrap_or_default() {
            out += &format!("m {user} {g}\n");
        }
        self.password(user, v);
        out
    }

    fn password(&mut self, user: &str, v: &Val) {
        for k in ["password", "hashedPassword", "initialPassword", "initialHashedPassword", "hashedPasswordFile", "passwordFile"] {
            if self.ev.select(v, k).is_some_and(|p| !matches!(p, Val::Null) && !matches!(&p, Val::Str(s, _) if s == "!" || s == "*")) {
                self.found.skip(format!("users.users.{user}.{k}"), format!("passwords aren't imported: `sudo passwd {user}`"));
                return;
            }
        }
    }

    /// Docker becomes nami's docker package; VMs, libvirtd and the like are listed.
    fn virtualisation(&mut self, v: &Val) {
        for (k, t) in self.attrs(v) {
            let x = self.force(&t);
            match k.as_str() {
                "docker" => self.docker(&x),
                "podman" => self.podman(&x),
                _ => self.found.skip(format!("virtualisation.{k}"), "NixOS system configuration: nami manages packages, not the OS"),
            }
        }
    }

    fn docker(&mut self, v: &Val) {
        let Val::Attrs(m) = v else { return };
        let get = |r: &Self, k: &str| m.get(k).map(|t| r.force(t)).filter(|v| !matches!(v, Val::Null));
        let rootless = get(self, "rootless");
        let rootless_on = rootless.as_ref().and_then(|r| self.ev.select(r, "enable")).is_some_and(|e| matches!(e, Val::Bool(true)));
        if !matches!(get(self, "enable"), Some(Val::Bool(true))) && !rootless_on {
            return;
        }
        self.found.include("docker");
        self.found.warn("virtualisation.docker: `docker` (nami's docker example, copied next to the computer's folder) runs Docker on a computer nami made (`nami usb`); on another distro install its own (docker.io), and its settings are that one's /etc/docker/daemon.json all the same");
        if rootless_on {
            self.found.skip("virtualisation.docker.rootless", "rootless Docker isn't set up on nami's computer: dockerd runs as root, as on Ubuntu, and the docker group's people (`docker` in a person's `groups`) use it without sudo");
        }
        let mut settings = Mapping::new();
        for (opt, key) in [("storageDriver", "storage-driver"), ("logDriver", "log-driver"), ("liveRestore", "live-restore")] {
            if let Some(x) = get(self, opt) {
                match self.ev.to_yaml(&x) {
                    Ok(y) => {
                        settings.insert(key.into(), y);
                    }
                    Err(why) => self.found.skip(format!("virtualisation.docker.{opt}"), why),
                }
            }
        }
        let daemon = get(self, "daemon").and_then(|d| self.ev.select(&d, "settings"));
        match daemon.map(|d| self.ev.to_yaml(&d)) {
            None => {}
            Some(Ok(Value::Mapping(s))) => settings.extend(s),
            Some(Ok(_)) => self.found.skip("virtualisation.docker.daemon.settings", "not a set of settings"),
            Some(Err(why)) => self.found.skip("virtualisation.docker.daemon.settings", why),
        }
        if !settings.is_empty() {
            let file = Mapping::from_iter([("content".into(), Value::Mapping(settings)), ("restarts".into(), Value::String("docker.service".into()))]);
            self.found.etc_files.entry("/etc/docker/daemon.json".into()).or_insert(Value::Mapping(file));
        }
        let why = |s: &str| s.to_string();
        let notes: [(&str, String); 6] = [
            ("enableOnBoot", why("dockerd starts with the computer and through its socket, as on Ubuntu")),
            ("autoPrune", why("no timer prunes images: `docker system prune` (or a service with `at` in system.nami)")),
            ("extraOptions", why("dockerd's flags: give their daemon.json keys instead (`/etc/docker/daemon.json` in `files`)")),
            ("listenOptions", why("dockerd listens on /run/docker.sock: its \"hosts\" key in daemon.json for more")),
            ("extraPackages", why("dockerd's PATH is nixpkgs' docker's own")),
            ("enableNvidia", why("NVIDIA's container toolkit isn't set up by nami")),
        ];
        for (opt, why) in notes {
            let set = match get(self, opt) {
                None | Some(Val::Bool(false)) => false,
                Some(Val::List(l)) => !l.is_empty(),
                Some(Val::Attrs(a)) => !a.is_empty(),
                _ => true,
            };
            // enableOnBoot is on by default: only `false` is news.
            let set = if opt == "enableOnBoot" { matches!(get(self, opt), Some(Val::Bool(false))) } else { set };
            if set {
                self.found.skip(format!("virtualisation.docker.{opt}"), why);
            }
        }
        if let Some(Val::Pkg(p)) = get(self, "package")
            && p != "docker" && !p.starts_with("docker_") {
                self.found.skip("virtualisation.docker.package", format!("{p}: nami's computer runs nixpkgs' docker"));
            }
    }

    /// Only the package: its settings aren't carried over.
    fn podman(&mut self, v: &Val) {
        let Val::Attrs(m) = v else { return };
        let get = |r: &Self, k: &str| m.get(k).map(|t| r.force(t)).filter(|v| !matches!(v, Val::Null));
        if !matches!(get(self, "enable"), Some(Val::Bool(true))) {
            return;
        }
        self.found.package("podman", "virtualisation.podman");
        if matches!(get(self, "dockerCompat"), Some(Val::Bool(true))) {
            self.found.skip("virtualisation.podman.dockerCompat", "a `docker` command that's podman: `alias docker=podman` in your user.nami's aliases:");
        }
        for (k, _) in m.iter().filter(|(k, _)| !matches!(k.as_str(), "enable" | "dockerCompat" | "package")) {
            let set = match get(self, k) {
                None | Some(Val::Bool(false)) => false,
                Some(Val::List(l)) => !l.is_empty(),
                Some(Val::Attrs(a)) => !a.is_empty(),
                _ => true,
            };
            if set {
                self.found.skip(format!("virtualisation.podman.{k}"), "a NixOS module setting nami can't reproduce");
            }
        }
    }

    fn program(&mut self, name: &str, v: &Val, kind: Kind) {
        let Val::Attrs(m) = v else {
            if !matches!(v, Val::Null) {
                self.found.skip(format!("programs.{name}"), "not readable");
            }
            return;
        };
        let enabled = match m.get("enable").map(|t| self.force(t)) {
            Some(Val::Bool(b)) => Some(b),
            Some(Val::Null) | None => None,
            Some(_) => {
                self.found.warn(format!("couldn't tell whether programs.{name} is enabled; took it as yes"));
                Some(true)
            }
        };
        if enabled == Some(false) {
            return;
        }
        if enabled == Some(true) {
            let pkg = match m.get("package").map(|t| self.force(t)) {
                Some(Val::Pkg(p)) => Some(p),
                Some(Val::Null) => None,
                Some(_) => {
                    self.found.skip(format!("programs.{name}.package"), "not a nixpkgs package");
                    None
                }
                None => program_package(name, kind).map(String::from),
            };
            if let Some(p) = pkg {
                self.found.package(&p, &format!("programs.{name}.enable"));
            }
        }
        self.shell_program_start(name, enabled, kind);
        // Programs whose options are one config file, written whole.
        if enabled != Some(false) && (name == "tmux" || (name == "ssh" && kind == Kind::HomeManager)) {
            if name == "tmux" {
                self.tmux(m, kind);
            } else {
                self.ssh_config(m);
            }
            return;
        }
        let mut git = Mapping::new();
        let shell = matches!(name, "bash" | "zsh" | "fish");
        let hm = kind == Kind::HomeManager;
        // Options a package file of nami's maps onto its program's settings (its `import:`).
        let declared = if hm { crate::package_settings::for_module(&format!("programs.{name}")) } else { None };
        // A shell's options may name package files (`${pkgs.x}/share/...`),
        // down to its plugins' sources.
        self.ev.shell_text.set(shell);
        for (k, t) in m.iter().filter(|(k, _)| *k != "enable" && *k != "package") {
            let v = self.force(t);
            if self.shell_option(name, k, &v, kind) {
                continue;
            }
            let empty = match &v {
                Val::Null | Val::Bool(false) => true,
                Val::List(l) => l.is_empty(),
                Val::Attrs(a) => a.is_empty(),
                Val::Str(s, _) => s.is_empty(),
                _ => false,
            };
            if empty {
                continue;
            }
            let what = format!("programs.{name}.{k}");
            if let (Val::Unknown(why), true) = (&v, self.evaluated) {
                self.found.skip(what, why);
                continue;
            }
            let on = matches!(v, Val::Bool(true));
            if let Some(d) = &declared
                && self.package_option(d, &what, k, &v)
            {
                continue;
            }
            match (name, k.as_str()) {
                (_, "shellAliases") if shell => self.aliases(&v, &what),
                ("fish", "shellAbbrs") => self.aliases(&v, &what),
                ("zsh", "sessionVariables") => {
                    for (n, t) in self.attrs(&v) {
                        let ev = self.force(&t);
                        self.env(&n, &ev, &format!("{what}.{n}"), true);
                    }
                }
                ("git", _) if self.git(&mut git, k, &v) => {}
                (_, k) if !hm && self.nixos_program_option(name, k, &v) => {}
                ("zsh", k) if hm && self.zsh_option(k, &v) => {}
                ("fzf", k) if self.fzf_option(k, &v) => {}
                ("bash", k) if hm && self.bash_option(k, &v) => {}
                ("fish", k) if hm && self.fish_option(k, &v) => {}
                ("neovim", "viAlias") if on => {
                    self.found.aliases.entry("vi".into()).or_insert("nvim".into());
                }
                ("neovim", "vimAlias") if on => {
                    self.found.aliases.entry("vim".into()).or_insert("nvim".into());
                }
                ("neovim" | "vim" | "helix" | "emacs" | "kakoune" | "nano", "defaultEditor") if on => {
                    let cmd = match name {
                        "neovim" => "nvim",
                        "helix" => "hx",
                        "kakoune" => "kak",
                        n => n,
                    };
                    self.found.env.entry("EDITOR".into()).or_insert(cmd.into());
                }
                ("starship", "settings") => self.settings_file(".config/starship.toml", &v, &what),
                ("alacritty", "settings") => self.settings_file(".config/alacritty/alacritty.toml", &v, &what),
                ("helix", "settings") => self.settings_file(".config/helix/config.toml", &v, &what),
                ("helix", "languages") => self.settings_file(".config/helix/languages.toml", &v, &what),
                (_, k) if k.starts_with("enable") && k.ends_with("Integration") => {
                    self.found.skip(what, "shell integration: add the tool's init line to your shell's rc yourself")
                }
                _ => self.found.skip(what, "no nami equivalent"),
            }
        }
        self.ev.shell_text.set(false);
        if kind == Kind::Nixos && enabled == Some(true) {
            self.nixos_program_extras(name, m);
        }
        if name == "claude-code" {
            self.claude_plugin();
        }
        if !git.is_empty() {
            if let Some(user) = git.remove("user") {
                git = Mapping::from_iter(std::iter::once((Value::String("user".into()), user)).chain(git));
            }
            match self.found.files.contains_key(".config/git/config") {
                true => self.found.warn("programs.git: kept home.file.\".config/git/config\" rather than writing one from programs.git"),
                false => {
                    self.found.package_settings.entry("git".into()).or_default().insert("config".into(), Value::Mapping(git));
                }
            }
        }
    }

    /// Claude Code reads language servers and Home Manager's MCP servers from a plugin: its
    /// manifest, and the option that loads it in an alias, as Home Manager's wrapper passes it.
    fn claude_plugin(&mut self) {
        let Some(s) = self.found.package_settings.get_mut("claude-code").filter(|s| s.contains_key("language-servers") || s.contains_key("mcp-servers")) else { return };
        let text = |s: &str| Value::String(s.into());
        s.insert("plugin".into(), Value::Mapping([(text("name"), text("nami")), (text("description"), text("Language servers and MCP servers from the nami setup"))].into_iter().collect()));
        self.found.aliases.entry("claude".into()).or_insert("claude --plugin-dir ~/.claude/nami-plugin".into());
    }

    /// False: not an option it knows.
    fn git(&mut self, cfg: &mut Mapping, key: &str, v: &Val) -> bool {
        let what = format!("programs.git.{key}");
        let mut set = |section: &str, k: &str, val: Value| {
            let s = cfg.entry(Value::String(section.into())).or_insert_with(|| Value::Mapping(Mapping::new()));
            if let Value::Mapping(s) = s {
                s.insert(Value::String(k.into()), val);
            }
        };
        match key {
            "userName" | "userEmail" => match v.str() {
                Some(s) => set("user", if key == "userName" { "name" } else { "email" }, Value::String(s.into())),
                None => self.found.skip(what, "refers to values only Nix knows"),
            },
            "aliases" => {
                for (n, t) in self.attrs(v) {
                    match self.force(&t) {
                        Val::Str(s, true) => set("alias", &n, Value::String(s)),
                        _ => self.found.skip(format!("{what}.{n}"), "refers to values only Nix knows"),
                    }
                }
            }
            "extraConfig" | "settings" => match self.ev.to_yaml(v) {
                Ok(Value::Mapping(m)) => merge_yaml(cfg, m),
                Ok(_) => self.found.skip(what, "written as text: copy it into your repo as files/git/config, linked from ~/.config/git/config"),
                Err(why) => self.found.skip(what, why),
            },
            "ignores" => {
                let lines: Option<Vec<String>> = self.ev.list(v).iter().map(|v| v.str().map(String::from)).collect();
                match lines {
                    Some(l) => {
                        self.found.package_settings.entry("git".into()).or_default().entry("ignore".into()).or_insert(Value::String(l.join("\n") + "\n"));
                    }
                    None => self.found.skip(what, "refers to values only Nix knows"),
                }
            }
            "signing" => {
                if let Some(key) = self.ev.select(v, "key").and_then(|k| k.str().map(String::from)) {
                    set("user", "signingKey", Value::String(key));
                }
                if let Some(Val::Bool(true)) = self.ev.select(v, "signByDefault") {
                    set("commit", "gpgSign", Value::Bool(true));
                    set("tag", "gpgSign", Value::Bool(true));
                }
            }
            "lfs" => {
                if let Some(Val::Bool(true)) = self.ev.select(v, "enable") {
                    self.found.package("git-lfs", "programs.git.lfs.enable");
                    let lfs: Mapping = serde_yaml::from_str("lfs: { clean: git-lfs clean -- %f, smudge: git-lfs smudge -- %f, process: git-lfs filter-process, required: true }").unwrap();
                    merge_yaml(cfg, Mapping::from_iter([(Value::String("filter".into()), Value::Mapping(lfs))]));
                }
            }
            _ => return false,
        }
        true
    }

    /// `programs.<name>.<k>` as its package's settings, by the package file's `import:`.
    /// False: it says nothing of the option.
    fn package_option(&mut self, d: &crate::package_settings::Declared, what: &str, k: &str, v: &Val) -> bool {
        if let Some((_, why)) = d.import.skip.iter().find(|(o, _)| o == k) {
            self.found.skip(what, why.clone());
            return true;
        }
        if let Some((_, t)) = d.import.options.iter().find(|(o, _)| o == k) {
            self.package_setting(d, t, v, what);
            return true;
        }
        // Options of options: `telemetry.mode`.
        let prefix = format!("{k}.");
        if !d.import.options.iter().any(|(o, _)| o.starts_with(&prefix)) {
            return false;
        }
        for (sub, t) in self.attrs(v) {
            let sv = self.force(&t);
            if matches!(sv, Val::Null) {
                continue;
            }
            let full = format!("{what}.{sub}");
            match d.import.options.iter().find(|(o, _)| *o == format!("{prefix}{sub}")) {
                Some((_, target)) => self.package_setting(d, target, &sv, &full),
                None => self.found.skip(full, "no nami equivalent"),
            }
        }
        true
    }

    fn package_setting(&mut self, d: &crate::package_settings::Declared, t: &crate::package_settings::Target, v: &Val, what: &str) {
        use crate::package_settings::Format;
        let Some(f) = d.file(&t.setting) else {
            return self.found.skip(what, format!("{}'s {} are for another kind of computer", d.package, t.setting));
        };
        // A file named by its path is copied from it; text is the file's text.
        let one = |r: &Self, v: &Val| -> std::result::Result<Value, String> {
            match v {
                Val::Path(p) if f.format == Format::Lines => Ok(source(&p.display().to_string())),
                v => r.ev.to_yaml(v),
            }
        };
        let value = if t.each {
            match self.strs(v) {
                Some(items) => Ok(Value::Mapping(items.into_iter().map(|i| (Value::String(i), Value::Bool(true))).collect())),
                None => Err("a list nami can't read".to_string()),
            }
        } else if f.path.contains('*') {
            // One file each: their text, or the file it names.
            self.attrs(v).into_iter().map(|(n, t)| one(self, &self.force(&t)).map(|x| (Value::String(n), x))).collect::<std::result::Result<Mapping, _>>().map(Value::Mapping)
        } else {
            one(self, v)
        };
        let mut value = match value {
            Ok(x) => x,
            Err(why) => return self.found.skip(what, why),
        };
        // (go's GOPRIVATE and the like: several, with commas.)
        if f.format == Format::Env && let Value::Mapping(m) = &mut value {
            for x in m.values_mut() {
                if let Value::Sequence(l) = x && let Some(l) = l.iter().map(|i| i.as_str()).collect::<Option<Vec<_>>>() {
                    *x = Value::String(l.join(","));
                }
            }
        }
        // An env file's ~/ is your home wherever it is.
        if f.format == Format::Env
            && let (Some(home), Value::Mapping(m)) = (self.ev.home_dir.clone(), &mut value)
        {
            for x in m.values_mut() {
                if let Value::String(s) = x
                    && let Some(rest) = s.strip_prefix(&format!("{}/", home.trim_end_matches('/')))
                {
                    *s = format!("~/{rest}");
                }
            }
        }
        let value = t.at.iter().rev().fold(value, |inner, k| Value::Mapping(Mapping::from_iter([(Value::String(k.clone()), inner)])));
        let at = self.found.package_settings.entry(d.package.clone()).or_default().entry(t.setting.clone()).or_insert(Value::Null);
        *at = if at.is_null() { value } else { crate::package_settings::merge(std::mem::take(at), value) };
    }

    fn settings_file(&mut self, rel: &str, v: &Val, what: &str) {
        match self.ev.to_yaml(v) {
            Ok(y @ Value::Mapping(_)) => {
                self.found.files.entry(rel.into()).or_insert(y);
            }
            Ok(_) => self.found.skip(what, "not a set of settings"),
            Err(why) => self.found.skip(what, why),
        }
    }

    fn add_service(&mut self, name: &str, value: Value, what: &str, user_units: bool) {
        match crate::services::parse(name, &value).and_then(|s| crate::services::check_tier(&s, user_units)) {
            Ok(_) => {
                let map = if user_units { &mut self.found.user_services } else { &mut self.found.services };
                map.entry(name.to_string()).or_insert(value);
            }
            Err(e) => self.found.skip(what, format!("{e:#}")),
        }
    }

    fn strs(&self, v: &Val) -> Option<Vec<String>> {
        match v {
            Val::Str(s, true) => Some(vec![s.clone()]),
            Val::List(_) => self.ev.list(v).iter().map(|i| i.str().map(String::from)).collect(),
            _ => None,
        }
    }

    /// nami runs a unit a package ships, so only services whose package has one
    /// come over; the module's other settings are listed unless they're a
    /// plain config file.
    fn service(&mut self, name: &str, v: &Val, kind: Kind) {
        let what = format!("services.{name}");
        let Val::Attrs(m) = v else {
            if !matches!(v, Val::Null) {
                self.found.skip(what, "not readable");
            }
            return;
        };
        let get = |r: &Self, k: &str| m.get(k).map(|t| r.force(t)).filter(|v| !matches!(v, Val::Null));
        let enabled = match get(self, "enable") {
            Some(Val::Bool(b)) => b,
            None => false,
            Some(_) => return self.found.skip(format!("{what}.enable"), "couldn't tell whether it's enabled"),
        };
        if matches!(get(self, "enable"), Some(Val::Bool(false))) {
            return;
        }
        let nixos = kind == Kind::Nixos;
        if nixos && name == "udev" {
            return self.udev(&m);
        }
        if nixos && self.modules.contains(name) {
            return;
        }
        if nixos && name == "xserver" {
            self.xkb_hint(v);
        }
        if nixos && DISTRO_SERVICES.contains(&name) {
            return self.found.skip(what, "part of the desktop or the system, which the distribution (and namiOS) sets up");
        }
        let mut handled: Vec<&str> = vec!["enable"];
        match (nixos, name) {
            (true, "openssh") => {
                handled.extend(["settings", "ports"]);
                if enabled {
                    self.found.skip(&what, "NixOS writes sshd.service itself and nixpkgs' openssh ships no unit: use the distro's SSH server (openssh-server); its settings are converted to an sshd_config.d file");
                }
                let (settings, ports) = (get(self, "settings"), get(self, "ports"));
                self.sshd_config(settings, ports);
            }
            (true, "tailscale") if enabled => {
                handled.extend(["port", "extraDaemonFlags", "package"]);
                let package = match get(self, "package") {
                    Some(Val::Pkg(p)) => p,
                    _ => "tailscale".into(),
                };
                // Its unit runs `tailscaled --port=${PORT} $FLAGS`; NixOS's default port.
                let port = match get(self, "port") {
                    None => Some("41641".to_string()),
                    Some(Val::Int(n)) => Some(n.to_string()),
                    Some(_) => None,
                };
                let Some(port) = port else { return self.found.skip(format!("{what}.port"), "refers to values only Nix knows") };
                let mut env = Mapping::new();
                env.insert("PORT".into(), Value::String(port));
                match get(self, "extraDaemonFlags").map(|f| self.strs(&f)) {
                    None => {}
                    Some(Some(flags)) if !flags.is_empty() => {
                        env.insert("FLAGS".into(), Value::String(flags.join(" ")));
                    }
                    Some(Some(_)) => {}
                    Some(None) => self.found.skip(format!("{what}.extraDaemonFlags"), "refers to values only Nix knows"),
                }
                if let Some(Val::Str(u, true)) = get(self, "permitCertUid") {
                    env.insert("TS_PERMIT_CERT_UID".into(), Value::String(u));
                }
                if let Some(Val::Str(i, true)) = get(self, "interfaceName") {
                    let flags = env.entry("FLAGS".into()).or_insert(Value::String(String::new()));
                    if let Value::String(f) = flags {
                        *f = format!("{f} --tun={i}").trim().to_string();
                    }
                }
                handled.extend(["permitCertUid", "interfaceName", "useRoutingFeatures", "extraUpFlags", "extraSetFlags", "authKeyFile", "authKeyParameters", "openFirewall"]);
                // Subnet routing or an exit node needs forwarding, as NixOS turns on.
                if let Some(Val::Str(r, true)) = get(self, "useRoutingFeatures") {
                    if r == "server" || r == "both" {
                        let e = self.found.etc_files.entry(nixos::SYSCTL.into()).or_insert(Value::String(String::new()));
                        if let Value::String(t) = e {
                            t.push_str("net.ipv4.conf.all.forwarding = 1\nnet.ipv6.conf.all.forwarding = 1\n");
                        }
                    }
                    if r == "client" || r == "both" {
                        self.found.skip(format!("{what}.useRoutingFeatures"), "using subnet routes or an exit node: set the firewall's reverse-path check to loose, if the distro's firewall has one");
                    }
                }
                let flags: Vec<String> = ["extraUpFlags", "extraSetFlags"].iter().filter_map(|k| get(self, k).and_then(|v| self.strs(&v))).flatten().collect();
                if !flags.is_empty() || get(self, "authKeyFile").is_some() {
                    let key = if get(self, "authKeyFile").is_some() { " --auth-key=file:<the key file>" } else { "" };
                    self.found.skip(format!("{what}.extraUpFlags"), format!("NixOS runs `tailscale up` for you; once, by hand: `sudo tailscale up {}{key}`", flags.join(" ")));
                }
                if matches!(get(self, "openFirewall"), Some(Val::Bool(true))) {
                    self.found.skip(format!("{what}.openFirewall"), "nami doesn't manage the firewall: open UDP 41641 with the distro's firewall tool");
                }
                let value = Value::Mapping(Mapping::from_iter([("package".into(), Value::String(package)), ("env".into(), Value::Mapping(env))]));
                self.add_service("tailscaled", value, &what, false);
            }
            (true, "syncthing") if enabled => {
                handled.push("user");
                match get(self, "user") {
                    // The package's template unit, run as that user.
                    Some(Val::Str(u, true)) => self.add_service(&format!("syncthing@{u}"), Value::Bool(true), &what, false),
                    None => self.found.skip(&what, "NixOS runs it as a `syncthing` user it creates, and nami doesn't create users: add `syncthing@<user>` under `services` for the user it should run as"),
                    Some(_) => self.found.skip(format!("{what}.user"), "refers to values only Nix knows"),
                }
            }
            (true, "postgresql") if enabled => {
                return self.found.skip(what, "NixOS writes postgresql's unit (initdb, the data directory, ensureDatabases...) and the package ships none: use the distro's postgresql, or write a service with run:");
            }
            (false, "syncthing") if enabled => self.add_service("syncthing", Value::Bool(true), &what, true),
            (true, n) if enabled && DISTRO_SERVICES.contains(&n) => {
                return self.found.skip(what, "part of the desktop or the system, which the distribution (and namiOS) sets up");
            }
            _ if enabled => {
                let why = if nixos { "a NixOS module: a service of your own in system.nami (`run`), or the distribution's package, can take its place" } else { "a home-manager module: a service of your own in user.nami (`run`) can take its place" };
                return self.found.skip(what, why);
            }
            _ => return self.found.skip(what, "settings for a service that isn't enabled here: no nami equivalent"),
        }
        let module = if nixos { "a NixOS module setting nami can't reproduce (the module writes the unit from it)" } else { "a home-manager module setting nami can't reproduce" };
        for (k, t) in m.iter().filter(|(k, _)| !handled.contains(&k.as_str())) {
            let empty = match self.force(t) {
                Val::Null | Val::Bool(false) => true,
                Val::List(l) => l.is_empty(),
                Val::Attrs(a) => a.is_empty(),
                _ => false,
            };
            if !empty {
                self.found.skip(format!("{what}.{k}"), module);
            }
        }
    }

    /// As NixOS writes them: yes/no, lists joined. Only plain values.
    fn sshd_config(&mut self, settings: Option<Val>, ports: Option<Val>) {
        let mut lines = Vec::new();
        if let Some(p) = ports {
            for item in self.ev.list(&p) {
                match item {
                    Val::Int(n) => lines.push(format!("Port {n}")),
                    _ => self.found.skip("services.openssh.ports", "refers to values only Nix knows"),
                }
            }
        }
        match settings {
            Some(Val::Attrs(s)) => {
                for (k, t) in s.iter() {
                    let v = self.force(t);
                    let what = format!("services.openssh.settings.{k}");
                    let value = match &v {
                        Val::Null => continue,
                        Val::Bool(b) => (if *b { "yes" } else { "no" }).to_string(),
                        Val::Int(n) => n.to_string(),
                        Val::Str(s, true) => s.clone(),
                        Val::List(_) => {
                            let items: Option<Vec<String>> = self.ev.list(&v).iter().map(|i| match i {
                                Val::Str(s, true) => Some(s.clone()),
                                Val::Int(n) => Some(n.to_string()),
                                _ => None,
                            }).collect();
                            match items {
                                Some(i) if i.is_empty() => continue,
                                Some(i) => i.join(if matches!(k.as_str(), "Ciphers" | "Macs" | "KexAlgorithms") { "," } else { " " }),
                                None => {
                                    self.found.skip(what, "refers to values only Nix knows");
                                    continue;
                                }
                            }
                        }
                        _ => {
                            self.found.skip(what, "refers to values only Nix knows");
                            continue;
                        }
                    };
                    if value.contains('\n') || !k.chars().all(|c| c.is_ascii_alphanumeric()) {
                        self.found.skip(what, "not an sshd_config line");
                        continue;
                    }
                    lines.push(format!("{k} {value}"));
                }
            }
            None => {}
            Some(_) => self.found.skip("services.openssh.settings", "not readable"),
        }
        if lines.is_empty() {
            return;
        }
        let text = format!("# services.openssh from the NixOS configuration (nami import)\n{}\n", lines.join("\n"));
        self.found.etc_files.entry(SSHD_DROPIN.into()).or_insert(Value::String(text));
        self.found.warn(format!("{SSHD_DROPIN}: sshd reads it only if /etc/ssh/sshd_config has `Include /etc/ssh/sshd_config.d/*.conf` (Debian, Ubuntu, Fedora and Arch have it); reload sshd after `nami apply`"));
    }

    fn etc(&mut self, v: &Val) {
        for (name, t) in self.attrs(v) {
            let spec = self.force(&t);
            let what = format!("environment.etc.\"{name}\"");
            let Val::Attrs(s) = spec else {
                if !matches!(spec, Val::Null) {
                    self.found.skip(what, "not a { text } or { source }");
                }
                continue;
            };
            let get = |r: &Self, k: &str| s.get(k).map(|t| r.force(t)).filter(|v| !matches!(v, Val::Null));
            if matches!(get(self, "enable"), Some(Val::Bool(false))) {
                continue;
            }
            let rel = match get(self, "target") {
                Some(Val::Str(t, true)) => t,
                _ => name.clone(),
            };
            let path = match crate::etc::check_path(&format!("/etc/{}", rel.trim_start_matches('/'))) {
                Ok(p) => p,
                Err(e) => {
                    let msg = e.to_string();
                    self.found.skip(what, msg.split_once(": ").map(|(_, why)| why.to_string()).unwrap_or(msg));
                    continue;
                }
            };
            let mode = match get(self, "mode") {
                None => None,
                Some(Val::Str(m, true)) if m == "symlink" || m == "direct-symlink" => None,
                Some(Val::Str(m, true)) if u32::from_str_radix(&m, 8).is_ok_and(|n| n <= 0o777) => Some(m),
                Some(_) => {
                    self.found.skip(format!("{what}.mode"), "not a mode nami can set (octal, no setuid bits)");
                    None
                }
            };
            for k in ["user", "group", "uid", "gid"] {
                match get(self, k) {
                    None | Some(Val::Int(0)) => {}
                    Some(Val::Str(u, true)) if u == "root" || u == "+0" => {}
                    Some(_) => self.found.skip(format!("{what}.{k}"), "nami's /etc files are owned by root"),
                }
            }
            let content = match (get(self, "text"), get(self, "source")) {
                (Some(Val::Str(text, true)), _) => Value::String(text),
                (Some(Val::Str(..)), _) => {
                    self.found.skip(format!("{what}.text"), "refers to Nix store paths or options nami can't know");
                    continue;
                }
                (_, Some(Val::Path(p))) if p.starts_with("/run") => {
                    self.found.skip(what, format!("{}, {MADE_AT_START}", p.display()));
                    continue;
                }
                (_, Some(Val::Str(p, true))) if p.starts_with("/run/") => {
                    self.found.skip(what, format!("{p}, {MADE_AT_START}"));
                    continue;
                }
                (_, Some(Val::Path(p))) => {
                    if !p.exists() {
                        self.found.warn(format!("{what}: {} doesn't exist", p.display()));
                    }
                    source(&p.display().to_string())
                }
                (_, Some(Val::Str(p, true))) if p.starts_with('/') && !p.starts_with("/nix/store") => source(&p),
                (_, Some(_)) => {
                    self.found.skip(format!("{what}.source"), "built by Nix, not a file next to your config");
                    continue;
                }
                _ => {
                    self.found.skip(what, "neither text nor source");
                    continue;
                }
            };
            let value = match (mode, content) {
                (None, c) => c,
                (Some(m), Value::Mapping(mut src)) => {
                    src.insert("mode".into(), Value::String(m));
                    Value::Mapping(src)
                }
                (Some(m), c) => Value::Mapping(Mapping::from_iter([("content".into(), c), ("mode".into(), Value::String(m))])),
            };
            self.found.etc_files.entry(path).or_insert(value);
        }
    }

    /// Units come over only when they're one command nami can run.
    fn systemd(&mut self, v: &Val, kind: Kind) {
        let nixos = kind == Kind::Nixos;
        for (k, t) in self.attrs(v) {
            let sv = self.force(&t);
            match (nixos, k.as_str()) {
                (true, "timers") => {}
                (true, "services") if self.want != Some(Tier::User) => {
                    for (name, t) in self.attrs(&sv).into_iter().filter(|(n, _)| !self.module_units.contains(n)).collect::<Vec<_>>() {
                        let u = self.force(&t);
                        self.nixos_unit(&name, &u, false);
                    }
                }
                (true, "user") if self.want == Some(Tier::User) => {
                    for (name, t) in self.ev.select(&sv, "services").map(|s| self.attrs(&s)).unwrap_or_default() {
                        let u = self.force(&t);
                        self.nixos_unit(&name, &u, true);
                    }
                }
                (true, _) if self.want == Some(Tier::User) => {}
                (true, "user") => self.found.skip("systemd.user", "user units for everyone: put services: in each person's user.nami instead (`nami import <file> --to user` converts them)"),
                (true, "tmpfiles") => self.tmpfiles(&sv),
                (false, "user") => {
                    for (k, t) in self.attrs(&sv) {
                        match k.as_str() {
                            "services" => {
                                for (name, t) in self.attrs(&self.force(&t)) {
                                    let u = self.force(&t);
                                    self.hm_unit(&name, &u);
                                }
                            }
                            "startServices" | "systemctlPath" | "enable" | "timers" => {}
                            _ => self.found.skip(format!("systemd.user.{k}"), "no nami equivalent: nami's services are .service units"),
                        }
                    }
                }
                _ if nixos => self.found.skip(format!("systemd.{k}"), "NixOS system configuration: nami's services are .service units"),
                _ => self.found.skip(format!("systemd.{k}"), "no nami equivalent"),
            }
        }
        if nixos && self.want != Some(Tier::User) {
            self.timers(v, "systemd.timers", "timerConfig", false);
        } else if let Some(user) = self.ev.select(v, "user") {
            self.timers(&user, "systemd.user.timers", if nixos { "timerConfig" } else { "Timer" }, true);
        }
    }

    /// Timers, once their services are read: a service of nami's says itself when it runs. `keys`:
    /// where a timer's own settings are.
    fn timers(&mut self, v: &Val, what: &str, keys: &str, yours: bool) {
        for (name, t) in self.ev.select(v, "timers").map(|t| self.attrs(&t)).unwrap_or_default() {
            let timer = self.force(&t);
            if matches!(self.ev.select(&timer, "enable"), Some(Val::Bool(false))) || (!yours && self.module_units.contains(&name)) {
                continue;
            }
            let settings = self.ev.select(&timer, keys).map(|c| self.attrs(&c)).unwrap_or_default();
            let settings: Option<Vec<(String, Vec<String>)>> = settings.into_iter().map(|(k, t)| self.unit_values(&self.force(&t)).map(|v| (k, v))).collect();
            let Some(settings) = settings else {
                self.found.skip(format!("{what}.{name}"), "refers to values only Nix knows");
                continue;
            };
            let map = if yours { &mut self.found.user_services } else { &mut self.found.services };
            if let Err(why) = add_timer(map, &name, settings) {
                self.found.skip(format!("{what}.{name}"), why);
            }
        }
    }

    fn unit_values(&self, v: &Val) -> Option<Vec<String>> {
        match v {
            Val::Bool(b) => Some(vec![if *b { "yes" } else { "no" }.into()]),
            Val::Int(n) => Some(vec![n.to_string()]),
            Val::Str(s, true) if !s.contains('\n') => Some(vec![s.clone()]),
            Val::Path(p) => Some(vec![p.display().to_string()]),
            Val::List(_) => self.ev.list(v).iter().map(|x| self.unit_values(x)).collect::<Option<Vec<_>>>().map(|l| l.concat()),
            _ => None,
        }
    }

    fn nixos_unit(&mut self, name: &str, v: &Val, user_unit: bool) {
        let what = if user_unit { format!("systemd.user.services.{name}") } else { format!("systemd.services.{name}") };
        let Val::Attrs(m) = v else {
            if !matches!(v, Val::Null) {
                self.found.skip(what, "not readable");
            }
            return;
        };
        const UNIT_KEYS: &[(&str, &str)] = &[
            ("before", "Before"), ("requires", "Requires"), ("bindsTo", "BindsTo"), ("partOf", "PartOf"), ("conflicts", "Conflicts"), ("requisite", "Requisite"),
            ("upholds", "Upholds"), ("onFailure", "OnFailure"), ("onSuccess", "OnSuccess"), ("documentation", "Documentation"),
            ("startLimitIntervalSec", "StartLimitIntervalSec"), ("startLimitBurst", "StartLimitBurst"),
        ];
        const SCRIPTS: &[(&str, &str)] = &[("preStart", "ExecStartPre"), ("postStart", "ExecStartPost"), ("preStop", "ExecStop"), ("postStop", "ExecStopPost"), ("reload", "ExecReload")];
        let mut c = Custom::default();
        let (mut script, mut wanted_by, mut packages) = (None, None, Vec::new());
        for (k, t) in m.iter() {
            let v = self.force(t);
            if matches!(v, Val::Null) || matches!(&v, Val::List(l) if l.is_empty()) || matches!(&v, Val::Attrs(a) if a.is_empty()) {
                continue;
            }
            let plain = self.strs(&v);
            match k.as_str() {
                "enable" => match v {
                    Val::Bool(false) => return,
                    Val::Bool(true) => {}
                    _ => c.other.push("enable".into()),
                },
                "script" => script = Some(v),
                "description" | "after" | "wants" | "wantedBy" | "requiredBy" | "startAt" if plain.is_none() => c.other.push(format!("{k} (refers to values only Nix knows)")),
                "description" => c.description = plain.map(|d| d.join(" ")),
                "after" => c.after.extend(plain.unwrap_or_default()),
                "wants" => {
                    for w in plain.unwrap_or_default() {
                        if w != "network-online.target" {
                            c.raw("Unit", "Wants", vec![w]);
                        }
                    }
                }
                "wantedBy" => wanted_by = plain,
                "requiredBy" => c.raw("Install", "RequiredBy", plain.unwrap_or_default()),
                "aliases" => c.raw("Install", "Alias", plain.unwrap_or_default()),
                "startAt" => {
                    let at = plain.unwrap_or_default();
                    if at.len() > 1 {
                        c.raw("Timer", "OnCalendar", at[1..].to_vec());
                    }
                    c.at = at.first().cloned();
                }
                "environment" => {
                    for (n, t) in self.attrs(&v) {
                        let value = match self.force(&t) {
                            Val::Str(s, true) => s,
                            Val::Int(i) => i.to_string(),
                            Val::Path(p) => p.display().to_string(),
                            Val::Null => continue,
                            _ => {
                                c.other.push(format!("environment.{n} (refers to values only Nix knows)"));
                                continue;
                            }
                        };
                        c.env.insert(n, value);
                    }
                }
                "path" => {
                    for item in self.ev.list(&v) {
                        match item {
                            Val::Pkg(p) if !p.is_empty() => packages.push(p),
                            _ => c.other.push("path (not only packages)".into()),
                        }
                    }
                }
                "serviceConfig" => {
                    for (sk, st) in self.attrs(&v) {
                        let sv = self.force(&st);
                        let s = self.strs(&sv);
                        match (sk.as_str(), s.as_deref()) {
                            (_, _) if matches!(sv, Val::Null) => {}
                            ("ExecStart", Some([one])) if !one.contains('%') => c.run = Some(one.clone()),
                            ("User", Some([u])) => c.user = Some(u.clone()),
                            ("DynamicUser", _) if matches!(sv, Val::Bool(true)) => c.dynamic = true,
                            ("Restart", Some([r])) => c.restart = Some(r.clone()),
                            ("WorkingDirectory", Some([d])) if d.starts_with('/') => c.dir = Some(d.clone()),
                            ("Type", Some([t])) if t == "simple" || t == "exec" => {}
                            ("Environment", Some(list)) => {
                                for kv in list.iter().flat_map(|l| l.split_whitespace()) {
                                    match kv.trim_matches('"').split_once('=') {
                                        Some((n, val)) if valid_env_name(n) => {
                                            c.env.insert(n.into(), val.into());
                                        }
                                        _ => c.other.push(format!("serviceConfig.Environment ({kv})")),
                                    }
                                }
                            }
                            _ => match self.unit_values(&sv) {
                                Some(vals) => c.raw("Service", &sk, vals),
                                None => c.other.push(format!("serviceConfig.{sk} (refers to values only Nix knows)")),
                            },
                        }
                    }
                }
                "unitConfig" => {
                    for (uk, ut) in self.attrs(&v) {
                        let uv = self.force(&ut);
                        match self.unit_values(&uv) {
                            Some(vals) => c.raw("Unit", &uk, vals),
                            None if matches!(uv, Val::Null) => {}
                            None => c.other.push(format!("unitConfig.{uk} (refers to values only Nix knows)")),
                        }
                    }
                }
                k if SCRIPTS.iter().any(|(n, _)| *n == k) => {
                    let key = SCRIPTS.iter().find(|(n, _)| *n == k).unwrap().1;
                    match &v {
                        Val::Str(text, true) => c.raw("Service", key, vec![crate::services::script_exec(text)]),
                        _ => c.other.push(format!("{k} (refers to store paths or options nami can't know)")),
                    }
                }
                k if UNIT_KEYS.iter().any(|(n, _)| *n == k) => {
                    let key = UNIT_KEYS.iter().find(|(n, _)| *n == k).unwrap().1;
                    match self.unit_values(&v) {
                        Some(vals) => c.raw("Unit", key, vals),
                        None => c.other.push(format!("{k} (refers to values only Nix knows)")),
                    }
                }
                // How NixOS restarts it on rebuilds: nami restarts what changed.
                "restartIfChanged" | "stopIfChanged" | "restartTriggers" | "reloadTriggers" | "reloadIfChanged" | "enableStrictShellChecks" | "scriptArgs" | "notSocketActivated" => {}
                _ => c.other.push(k.clone()),
            }
        }
        match script {
            Some(_) if c.run.is_some() => c.other.push("script and ExecStart both".into()),
            Some(Val::Str(text, true)) => {
                let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
                match lines.as_slice() {
                    // One plain command reads better as run:.
                    [one] if !one.contains(['|', '&', ';', '<', '>', '$', '`', '(', ')', '*', '?', '~', '"', '\'', '\\', '%']) => c.run = Some(one.to_string()),
                    _ => c.script = Some(text),
                }
            }
            Some(_) => return self.found.skip(format!("{what}.script"), "refers to store paths or options nami can't know"),
            None => {}
        }
        if c.run.is_none() && c.script.is_none() && c.other.is_empty() {
            // Its settings as a drop-in, for a unit every distribution with systemd has.
            if user_unit || !units::on_every_system(name) {
                return self.found.skip(what, format!("it changes a unit NixOS or a package makes: `{name}.service {{ ... }}` under `services` does that, once a package with that unit is installed"));
            }
            c.after.retain(|a| a.contains('.'));
            return match c.change() {
                // (Only how NixOS restarts it on rebuilds.)
                Ok(Value::Mapping(m)) if m.is_empty() => {}
                Ok(v) => self.add_service(&format!("{name}.service"), v, &what, false),
                Err(why) => self.found.skip(what, why),
            };
        }
        // NixOS runs a service as root unless it says otherwise; nami's default is a fresh user.
        if c.user.is_none() && !c.dynamic && !user_unit {
            c.user = Some("root".into());
        }
        let default_targets = |t: &String| t == "multi-user.target" || t == "default.target" || (!user_unit && t == "graphical.target");
        match wanted_by.as_deref() {
            None | Some([]) if c.at.is_none() => {
                c.enable = Some(false);
                self.found.note(&what, "isn't wantedBy anything, so it's installed, not started (`enable false`), as on NixOS");
            }
            None | Some([]) => {}
            Some(w) if w.iter().all(default_targets) => {}
            Some(w) => c.raw("Install", "WantedBy", w.to_vec()),
        }
        let user = c.user.clone().filter(|u| u != "root");
        match c.value() {
            Ok(value) => {
                for p in packages {
                    self.found.package(&p, &format!("{what}.path"));
                }
                if let Some(u) = user {
                    self.found.warn(format!("{what}{RUNS_AS}{u}: NixOS creates the users it's told about, nami doesn't (`useradd --system {u}`, or drop `user:` for a fresh one each run)"));
                }
                self.add_service(name, value, &what, user_unit);
            }
            Err(why) => self.found.skip(what, why),
        }
    }

    /// home-manager units use systemd's own keys: ExecStart is the command.
    fn hm_unit(&mut self, name: &str, v: &Val) {
        let what = format!("systemd.user.services.{name}");
        let Val::Attrs(m) = v else {
            if !matches!(v, Val::Null) {
                self.found.skip(what, "not readable");
            }
            return;
        };
        let mut c = Custom::default();
        let mut installed = false;
        for (section, t) in m.iter() {
            let sv = self.force(t);
            if !["Unit", "Service", "Install", "Timer"].contains(&section.as_str()) {
                if !matches!(sv, Val::Null) && !matches!(&sv, Val::Attrs(a) if a.is_empty()) {
                    c.other.push(section.clone());
                }
                continue;
            }
            for (k, t) in self.attrs(&sv) {
                let v = self.force(&t);
                if matches!(v, Val::Null) {
                    continue;
                }
                let s = self.strs(&v);
                match (section.as_str(), k.as_str(), s) {
                    ("Unit", "Description", Some(d)) => c.description = Some(d.join(" ")),
                    ("Unit", "After", Some(a)) => c.after.extend(a.iter().flat_map(|u| u.split_whitespace().map(String::from))),
                    ("Service", "ExecStart", Some(e)) if e.iter().all(|x| user_specifiers(x).is_some()) && one_command(&e).is_some() => match one_command(&e.iter().filter_map(|x| user_specifiers(x)).collect::<Vec<_>>()) {
                        Some(Ok(run)) => c.run = Some(run),
                        Some(Err(script)) => c.script = Some(script),
                        None => {}
                    },
                    ("Service", "Environment", Some(e)) => {
                        for kv in e.iter().flat_map(|l| l.split_whitespace()) {
                            match kv.trim_matches('"').split_once('=') {
                                Some((n, val)) if valid_env_name(n) => {
                                    c.env.insert(n.into(), val.into());
                                }
                                _ => c.other.push(format!("Service.Environment ({kv})")),
                            }
                        }
                    }
                    ("Service", "Restart", Some(r)) if r.len() == 1 => c.restart = Some(r[0].clone()),
                    ("Service", "WorkingDirectory", Some(d)) if d.len() == 1 && d[0].starts_with('/') => c.dir = Some(d[0].clone()),
                    ("Service", "Type", Some(t)) if t == ["simple"] || t == ["exec"] => {}
                    ("Install", "WantedBy", Some(w)) if w.iter().all(|t| t == "default.target") => installed = true,
                    ("Install", "WantedBy", Some(w)) => {
                        installed = true;
                        c.raw("Install", "WantedBy", w);
                    }
                    _ => match self.unit_values(&v) {
                        Some(vals) => c.raw(section, &k, vals),
                        None => c.other.push(format!("{section}.{k} (refers to values only Nix knows)")),
                    },
                }
            }
        }
        if c.run.is_none() && c.script.is_none() && c.other.is_empty() {
            return self.found.skip(what, "no ExecStart: nami's services run a command");
        }
        if !installed {
            c.enable = Some(false);
            self.found.note(&what, "no Install.WantedBy, so it's installed, not started (`enable false`), as with home-manager");
        }
        match c.value() {
            Ok(value) => self.add_service(name, value, &what, true),
            Err(why) => self.found.skip(what, why),
        }
    }
}

/// A person's unit's command without systemd's % specifiers: the ones there's a variable for, as
/// that. None: it has others.
fn user_specifiers(cmd: &str) -> Option<String> {
    let (mut out, mut chars) = (String::new(), cmd.chars());
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        out += match chars.next()? {
            '%' => "%",
            't' => "${XDG_RUNTIME_DIR}",
            'h' => "${HOME}",
            _ => return None,
        };
    }
    // The program itself can't be a variable.
    (!out.starts_with("${")).then_some(out)
}

/// A unit's commands: one as `run` (Ok), several plain ones as a script's lines (Err).
fn one_command(starts: &[String]) -> Option<std::result::Result<String, String>> {
    match starts {
        [] => None,
        [one] => Some(Ok(one.clone())),
        all if all.iter().all(|c| !c.contains(['$', '"', '\'', '\\', '*', '?', ';', '&', '|', '<', '>', '(', ')', '#', '~', '`'])) => Some(Err(all.join("\n") + "\n")),
        _ => None,
    }
}

/// Gives the service a timer starts the timer's settings.
fn add_timer(services: &mut BTreeMap<String, Value>, name: &str, settings: Vec<(String, Vec<String>)>) -> std::result::Result<(), String> {
    let (mut at, mut rest, mut unit) = (Vec::new(), Mapping::new(), name.to_string());
    for (k, v) in settings {
        match k.as_str() {
            "Unit" => unit = v.concat(),
            "OnCalendar" => at = v,
            _ => {
                rest.insert(k.into(), if v.len() == 1 { Value::String(v[0].clone()) } else { Value::Sequence(v.into_iter().map(Value::String).collect()) });
            }
        }
    }
    let Some(service) = services.get_mut(unit.trim_end_matches(".service")).and_then(Value::as_mapping_mut).filter(|m| m.contains_key("run") || m.contains_key("script")) else {
        return Err("the service it starts isn't converted".into());
    };
    if !at.is_empty() {
        service.insert("at".into(), Value::String(at.remove(0)));
    } else if !rest.keys().filter_map(Value::as_str).any(|k| k.starts_with("On")) {
        return Err(format!("it has no time ({}): `at` in the service {unit} says when it runs", rest.keys().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
    }
    service.remove("enable");
    if !at.is_empty() {
        rest.insert("OnCalendar".into(), Value::Sequence(at.into_iter().map(Value::String).collect()));
    }
    if !rest.is_empty() {
        let systemd = service.entry("systemd".into()).or_insert_with(|| Value::Mapping(Mapping::new()));
        if let Value::Mapping(s) = systemd {
            s.insert("Timer".into(), Value::Mapping(rest));
        }
    }
    Ok(())
}

const SSHD_DROPIN: &str = "/etc/ssh/sshd_config.d/10-nami.conf";

/// NixOS services `service` converts by their settings.
const MAPPED_SERVICES: &[&str] = &["openssh", "tailscale", "syncthing"];

/// NixOS `services.*` that are the distro's job on any other Linux.
const DISTRO_SERVICES: &[&str] = &[
    "xserver", "displayManager", "desktopManager", "libinput", "pipewire", "pulseaudio", "printing", "avahi", "udev", "dbus", "logind",
    "journald", "resolved", "timesyncd", "getty", "fwupd", "upower", "power-profiles-daemon", "thermald", "blueman", "gnome", "flatpak", "udisks2",
    "accounts-daemon", "greetd", "fstrim", "speechd", "gvfs", "geoclue2", "fprintd", "tlp", "acpid", "chrony", "ntp", "colord",
];

#[derive(Default)]
struct Custom {
    run: Option<String>,
    script: Option<String>,
    at: Option<String>,
    env: BTreeMap<String, String>,
    after: Vec<String>,
    user: Option<String>,
    dynamic: bool,
    restart: Option<String>,
    dir: Option<String>,
    description: Option<String>,
    enable: Option<bool>,
    raw: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    other: Vec<String>,
}

impl Custom {
    fn raw(&mut self, section: &str, key: &str, vals: Vec<String>) {
        // (X-SwitchMethod and the like say how Nix's tools restart it.)
        if !vals.is_empty() && !key.starts_with("X-") {
            self.raw.entry(section.into()).or_default().entry(key.into()).or_default().extend(vals);
        }
    }

    /// Settings for a unit that's there already.
    fn change(self) -> std::result::Result<Value, String> {
        self.as_value(false)
    }

    fn value(self) -> std::result::Result<Value, String> {
        self.as_value(true)
    }

    fn as_value(mut self, whole: bool) -> std::result::Result<Value, String> {
        if !self.other.is_empty() {
            self.other.dedup();
            return Err(format!("has {}, which nami can't carry over: write that part of the service yourself", self.other.join(", ")));
        }
        if whole && self.run.is_none() && self.script.is_none() {
            return Err("no ExecStart or script".into());
        }
        if self.run.as_deref().is_some_and(|r| r.contains('%')) {
            return Err("uses systemd's % specifiers, which nami's run: doesn't".into());
        }
        // A made-up user for the service: NixOS's DynamicUser, nami's default without user:.
        if self.dynamic {
            self.user = None;
        }
        let s = |v: String| Value::String(v);
        let mut m = Mapping::new();
        if let Some(run) = self.run {
            m.insert("run".into(), s(run));
        }
        if let Some(script) = self.script {
            m.insert("script".into(), s(script));
        }
        if let Some(at) = self.at {
            m.insert("at".into(), s(at));
        }
        if !self.env.is_empty() {
            m.insert("env".into(), Value::Mapping(self.env.into_iter().map(|(k, v)| (s(k), s(v))).collect()));
        }
        if !self.after.is_empty() {
            m.insert("after".into(), Value::Sequence(self.after.into_iter().map(s).collect()));
        }
        for (k, v) in [("user", self.user), ("restart", self.restart), ("dir", self.dir), ("description", self.description)] {
            if let Some(v) = v {
                m.insert(k.into(), s(v));
            }
        }
        if let Some(e) = self.enable {
            m.insert("enable".into(), Value::Bool(e));
        }
        if !self.raw.is_empty() {
            let sections: Mapping = self
                .raw
                .into_iter()
                .map(|(sec, keys)| {
                    let keys: Mapping = keys.into_iter().map(|(k, v)| (s(k), if v.len() == 1 { s(v[0].clone()) } else { Value::Sequence(v.into_iter().map(s).collect()) })).collect();
                    (s(sec), Value::Mapping(keys))
                })
                .collect();
            m.insert("systemd".into(), Value::Mapping(sections));
        }
        Ok(Value::Mapping(m))
    }
}

fn users_len(v: &Val, ev: &Eval) -> usize {
    ev.select(v, "users").and_then(|u| u.attrs().map(|m| m.len())).unwrap_or(0)
}

fn valid_env_name(n: &str) -> bool {
    n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn source(path: &str) -> Value {
    Value::Mapping(Mapping::from_iter([(Value::String("source".into()), Value::String(path.into()))]))
}

fn merge_yaml(a: &mut Mapping, b: Mapping) {
    for (k, v) in b {
        match (a.get_mut(&k), v) {
            (Some(Value::Mapping(x)), Value::Mapping(y)) => merge_yaml(x, y),
            (_, v) => {
                a.insert(k, v);
            }
        }
    }
}

fn program_package(name: &str, kind: Kind) -> Option<&str> {
    Some(match name {
        // Settings for something that's there anyway, or home-manager itself.
        "home-manager" | "man" | "info" | "bash" | "command-not-found" | "dconf" | "nix-ld" | "xwayland" | "gnupg" | "ssh" | "fuse" | "nix-index-database" | "texlive" => return None,
        "gpg" => "gnupg",
        "password-store" => "pass",
        "adb" => "android-tools",
        "appimage" => "appimage-run",
        "kdeconnect" => "kdePackages.kdeconnect-kde",
        "nm-applet" => "networkmanagerapplet",
        "java" => "jdk",
        "neovim" => "neovim",
        "git" if kind == Kind::Nixos => "git",
        n => n,
    })
}

#[derive(Debug, serde::Deserialize)]
pub struct NixPkg {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub pname: String,
    #[serde(default)]
    pub out: String,
}

const NIX_APPLY: &str = "d: map (p: { name = p.name or \"\"; pname = p.pname or \"\"; out = builtins.unsafeDiscardStringContext (p.outPath or \"\"); }) ((d.packages or []) ++ (d.nativeBuildInputs or []) ++ (d.buildInputs or []) ++ (d.propagatedBuildInputs or []))";

/// Never required: None means "read statically".
fn nix_shell_packages(flake_dir: &Path, timeout: Duration) -> Option<Vec<NixPkg>> {
    let (root, dir) = evaluated::repo_of(flake_dir);
    let until = Instant::now() + timeout;
    let mut asking = crate::flake_ask::Asking::start(&root, &dir, SYSTEM, until).ok()?;
    let of = |shell: &str| format!("({NIX_APPLY}) {shell}");
    let some = [of(&format!("s.devShells.{SYSTEM}.default")), of(&format!("s.devShell.{SYSTEM}"))];
    let got = asking.ask("outputs", &some, &Default::default(), true, until).ok()?;
    got.into_iter().find_map(Result::ok).and_then(|v| serde_json::from_value(v).ok())
}

fn merge_nix(found: &mut Found, pkgs: &[NixPkg], catalog: Option<&Catalog>) {
    let attr_of = |p: &NixPkg| -> Option<String> {
        let by_path = catalog.and_then(|c| c.paths.get(p.out.as_str()).map(|a| a.to_string()));
        let pname = if p.pname.is_empty() { pname(&p.name).to_string() } else { p.pname.clone() };
        by_path.or_else(|| match catalog {
            Some(c) => c.has(&pname).then_some(pname),
            None => Some(pname),
        })
    };
    let same = |attr: &str, p: &NixPkg, mapped: Option<&str>| -> bool {
        let pn = if p.pname.is_empty() { pname(&p.name) } else { p.pname.as_str() };
        mapped == Some(attr)
            || attr.rsplit('.').next() == Some(pn)
            || attr.starts_with(&format!("{pn}_"))
            || catalog.and_then(|c| c.pnames.get(attr)).is_some_and(|n| *n == pn || n.ends_with(&format!("-{pn}")))
    };
    found.unconverted.retain(|u| !u.soft);
    for p in pkgs {
        let pn = if p.pname.is_empty() { pname(&p.name).to_string() } else { p.pname.clone() };
        if found.tasks.contains_key(&pn) || found.tasks.contains_key(&p.name) {
            continue;
        }
        let mapped = attr_of(p);
        if found.packages.iter().any(|(a, _)| same(a, p, mapped.as_deref())) {
            continue;
        }
        match mapped {
            Some(a) => found.package(&a, "nix eval"),
            None => found.skip(&p.name, "in the dev shell (says `nix eval`), but not in the catalog"),
        }
    }
    found.warn("read the dev shell's packages with `nix eval` too");
}

fn check_packages(found: &mut Found, catalog: Option<&Catalog>) {
    let mut out: Vec<(String, String)> = Vec::new();
    for (attr, origin) in std::mem::take(&mut found.packages) {
        let name = match catalog.filter(|_| !attr.contains(':')) {
            None => Some(attr.clone()),
            Some(c) => c.resolve(&attr),
        };
        match name {
            Some(n) => {
                if n != attr {
                    found.warn(format!("{attr} is {n} in the catalog"));
                }
                if !out.iter().any(|(a, _)| *a == n) {
                    out.push((n, origin));
                }
            }
            None if origin.starts_with("programs.") => found.skip(origin, format!("no package {attr} in the catalog")),
            None => found.skip(attr, "not in the catalog"),
        }
    }
    if catalog.is_none() && !out.is_empty() {
        found.warn("no catalog on this machine, so package names weren't checked (`nami update` fetches one)");
    }
    found.packages = out;
}

/// Leaves out the packages only a store path brought, when what it was in wasn't converted, or it's
/// a program every system has.
fn only_what_is_used(found: &mut Found) {
    if found.refs.is_empty() && found.extras.is_empty() && found.scripts.is_empty() {
        return;
    }
    let mut text = String::new();
    let mut add = |v: &Value| text += &serde_yaml::to_string(v).unwrap_or_default();
    found.files.values().chain(found.etc_files.values()).chain(found.services.values()).for_each(&mut add);
    found.settings.values().flat_map(BTreeMap::values).chain(found.package_settings.values().flat_map(BTreeMap::values)).for_each(&mut add);
    for t in found.env.values().chain(found.aliases.values()).chain(found.shell.values()).chain(found.tasks.values().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>().iter()) {
        text += t;
        text.push('\n');
    }
    for t in found.program_files.values().flatten().map(|f| f.text.as_slice()).chain(found.generated.values().filter_map(|g| match g {
        generated::Generated::Text(t) | generated::Generated::Program(t) | generated::Generated::Link(t) => Some(t.as_bytes()),
        _ => None,
    })) {
        text += &String::from_utf8_lossy(t);
        text.push('\n');
    }
    for (_, t) in found.folders.iter().flat_map(|f| &f.files) {
        text += &String::from_utf8_lossy(t);
        text.push('\n');
    }
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    // (YAML may fold a long line where it has a space, and escapes quotes: a path is one word.)
    let named = |text: &str, w: &str| {
        let w = w.trim_start_matches("\"$(").trim_end_matches(")\"");
        text.match_indices(w).any(|(i, _)| !text[..i].chars().next_back().is_some_and(word) && !text[i + w.len()..].chars().next().is_some_and(|c| word(c) || c == '/'))
    };
    // The files and scripts that are named, and those they name.
    let (mut extras, mut scripts) = (std::mem::take(&mut found.extras), std::mem::take(&mut found.scripts));
    // A file in /etc that's one of them is that one, not a link to it.
    for v in found.etc_files.values_mut() {
        let own = v.get("source").and_then(Value::as_str).and_then(|s| extras.get(s));
        match own {
            Some(generated::Generated::Text(t)) => *v = Value::String(t.clone()),
            Some(generated::Generated::Bytes(b)) if std::str::from_utf8(b).is_ok() => *v = Value::String(String::from_utf8_lossy(b).into_owned()),
            _ => {}
        }
    }
    loop {
        let before = extras.len() + scripts.len();
        for place in extras.keys().cloned().collect::<Vec<_>>() {
            if !(named(&text, &place) || text.contains(&format!("{place}/"))) {
                continue;
            }
            let file = extras.remove(&place).unwrap();
            if let generated::Generated::Text(t) = &file {
                text += t;
            }
            match place.split_once(&format!("/{}/", evaluated::EXTRAS)) {
                Some((_, name)) => {
                    found.generated.insert(format!("{}/{name}", evaluated::EXTRAS), file);
                }
                None => {
                    let v = match file {
                        generated::Generated::Text(t) => Value::String(t),
                        generated::Generated::Dir(d) => source(&d.display().to_string()),
                        generated::Generated::Bytes(b) => match String::from_utf8(b) {
                            Ok(t) => Value::String(t),
                            Err(_) => {
                                found.unconverted.push(Unconverted { what: place.clone(), why: "a file of the flake's that isn't text: copy it there".into(), soft: false });
                                continue;
                            }
                        },
                        _ => continue,
                    };
                    found.etc_files.insert(place, v);
                }
            }
        }
        for name in scripts.keys().cloned().collect::<Vec<_>>() {
            if named(&text, &name) || named(&text, &format!("bin/{name}")) {
                let f = scripts.remove(&name).unwrap();
                text += &f.files.iter().map(|(_, t)| String::from_utf8_lossy(t)).collect::<String>();
                found.folder(f);
            }
        }
        if extras.len() + scripts.len() == before {
            break;
        }
    }
    let refs = std::mem::take(&mut found.refs);
    found.packages.retain(|(p, origin)| {
        let Some(refs) = refs.get(p).filter(|_| origin.starts_with(FROM_PATH)) else { return true };
        refs.iter().any(|r| match r {
            Ref::Command(c) => !BASICS.contains(&p.as_str()) && named(&text, c),
            Ref::Path(f) => named(&text, f) && !(BASICS.contains(&p.as_str()) && f.ends_with("/bin")),
        })
    });
}

/// Move what the tier has no place for into `unconverted`, and make `source:`
/// paths relative to the target.
fn retarget(found: &mut Found, tier: Tier, target_dir: &Path) {
    let elsewhere = |what: &str| match tier {
        Tier::System => format!("system.nami holds the system's apps; {what} go in your user.nami (--to user)"),
        Tier::Project => format!("a project file has no {what}; they go in your user.nami (--to user)"),
        Tier::User => format!("{what} belong in a project's project.nami (--to project)"),
    };
    let mut moved = Vec::new();
    if tier == Tier::System {
        features(found, false);
    } else {
        let why = "the computer's: it goes in system.nami, /etc/nami/system.nami (--to system)";
        moved.extend(std::mem::take(&mut found.includes).into_iter().map(|f| (format!("- {f}"), why.to_string())));
        for (group, login, what) in std::mem::take(&mut found.group_members) {
            moved.push((what, format!("the {group} group: the computer's (`sudo usermod -aG {group} {login}`, or `{group}` in `groups` under users.{login} in system.nami)")));
        }
        found.if_included.clear();
    }
    if tier != Tier::User {
        moved.extend(std::mem::take(&mut found.aliases).into_keys().map(|k| (format!("alias {k}"), elsewhere("aliases"))));
        moved.extend(std::mem::take(&mut found.shell).into_keys().map(|k| (format!("shell.{k}"), elsewhere("shell startup lines"))));
        moved.extend(std::mem::take(&mut found.generated).into_keys().map(|k| (format!("home file {k}"), elsewhere("dotfiles"))));
        moved.extend(std::mem::take(&mut found.files).into_keys().map(|k| (format!("home file {k}"), elsewhere("dotfiles"))));
        moved.extend(std::mem::take(&mut found.settings).into_keys().map(|k| (format!("settings {k}"), elsewhere("desktop settings"))));
        moved.extend(std::mem::take(&mut found.package_settings).into_keys().map(|k| (format!("{k}'s settings"), elsewhere("programs' settings"))));
    }
    if tier == Tier::System {
        moved.extend(std::mem::take(&mut found.env).into_keys().map(|k| (format!("env {k}"), elsewhere("environment variables"))));
    }
    let system_env = std::mem::take(&mut found.system_env);
    if tier == Tier::System && !system_env.is_empty() {
        for (path, text) in nixos::env_files(&system_env) {
            found.etc_files.entry(path.into()).or_insert(Value::String(text));
        }
    } else {
        let why = "the computer's environment: it goes in system.nami as /etc/environment.d and /etc/profile.d files (--to system)";
        moved.extend(system_env.into_keys().map(|k| (format!("env {k}"), why.to_string())));
    }
    if tier != Tier::Project {
        moved.extend(std::mem::take(&mut found.tasks).into_keys().map(|k| (format!("task {k}"), elsewhere("tasks"))));
        found.develop = false;
    }
    // Services: the computer's (NixOS) go in system.nami, yours
    // (home-manager) in the user file; /etc files in system.nami.
    let system_services = std::mem::take(&mut found.services);
    let user_services = std::mem::take(&mut found.user_services);
    let etc_files = std::mem::take(&mut found.etc_files);
    let to_system = |what: &str| format!("{what} go in system.nami, /etc/nami/system.nami (--to system)");
    let (keep, other, other_why) = match tier {
        Tier::System => (system_services, user_services, elsewhere("your own services")),
        Tier::User => (user_services, system_services, to_system("the computer's services")),
        Tier::Project => {
            moved.extend(user_services.into_keys().map(|k| (format!("service {k}"), elsewhere("services"))));
            (BTreeMap::new(), system_services, to_system("the computer's services"))
        }
    };
    found.services = keep;
    moved.extend(other.into_keys().map(|k| (format!("service {k}"), other_why.clone())));
    if tier == Tier::System {
        found.etc_files = etc_files;
    } else {
        moved.extend(etc_files.into_keys().map(|k| (format!("file {k}"), to_system("files under /etc"))));
    }
    for (what, why) in moved {
        found.skip(what, why);
    }
    if tier == Tier::User {
        program_files(found, &target_dir.join(crate::dotfiles::HOME));
    }
    for v in found.files.values_mut().chain(found.etc_files.values_mut()) {
        if let Value::Mapping(m) = v
            && let Some(Value::String(src)) = m.get_mut("source")
                && let Ok(rel) = Path::new(src.as_str()).strip_prefix(target_dir) {
                    *src = format!("./{}", rel.display());
                }
    }
}

/// Each program's settings as its own file, in its own format, at its place in home/
/// (`home_dir`), as `nami home adopt` keeps them (see dotfiles.rs). A file home/ has already
/// with other text stays as it is.
fn program_files(found: &mut Found, home_dir: &Path) {
    let all = crate::package_settings::builtins();
    let target_dir = home_dir.parent().unwrap_or(home_dir);
    for (pkg, settings) in std::mem::take(&mut found.package_settings) {
        let Some(d) = all.iter().find(|d| d.package == pkg) else { continue };
        for (name, value) in settings {
            let what = format!("{pkg}'s {name}");
            let Some(f) = d.file(&name) else {
                found.skip(what, "for another kind of computer");
                continue;
            };
            match crate::package_settings::file_texts(f, &value, &what, target_dir) {
                Ok(files) => {
                    for (home, text) in files {
                        match std::fs::read(home_dir.join(&home)) {
                            // There already, the same: nothing to do.
                            Ok(b) if b == text => continue,
                            Ok(_) => {
                                found.skip(format!("{what}: ~/{home}"), format!("{}/{home} is in your setup already, so nami leaves it alone", crate::dotfiles::HOME));
                                continue;
                            }
                            Err(_) => {}
                        }
                        found.program_files.entry(pkg.clone()).or_default().push(ProgramFile { setting: name.clone(), repo: home.clone(), home, text });
                    }
                }
                Err(e) => found.skip(what, format!("{e:#}")),
            }
        }
    }
}

/// An entry without its version: `nodejs@22`, `npm:prettier@3`.
fn plain_name(entry: &str) -> &str {
    match crate::index::split_version(entry) {
        (n, None) if n.contains(':') => crate::lang::versioned(n).map_or(n, |(n, _)| n),
        (n, _) => n,
    }
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn lookup<'v>(v: &'v Value, path: &[String]) -> Option<&'v Value> {
    path.iter().try_fold(v, |v, k| v.get(k.as_str()))
}

/// Merge `found` into a nami file's text, never replacing what's set. Returns
/// the new text, what was added, and what was kept as the file had it.
pub fn merge(text: &str, found: &Found, tier: Tier, source_name: &str) -> Result<(String, Vec<String>, Vec<String>)> {
    let mut text = if text.trim().is_empty() { format!("# Imported from {source_name} by `nami import`.\n") } else { text.to_string() };
    let existing: Value = crate::lang::read(&text).unwrap_or(Value::Null);
    let (mut added, mut kept) = (Vec::new(), Vec::new());
    let mut ops: Vec<Op> = Vec::new();
    let with_versions: Vec<String> = crate::config::listed_packages(&text).into_iter().map(|(n, _)| n).collect();
    let listed: Vec<String> = with_versions.iter().map(|n| crate::index::split_version(n).0.to_string()).collect();
    for f in &found.folders {
        if !listed.contains(&f.entry()) {
            added.push(format!("package {} (from the flake)", f.entry()));
            ops.extend(crate::config::add_package(&text, &f.entry())?);
        }
    }
    // nami's example packages are copied into the repo (see `new::copy_packages`).
    for f in &found.includes {
        let entry = f.clone();
        if !listed.iter().any(|l| crate::config::entry_name(l) == f) {
            added.push(format!("package {entry} (from nami's examples)"));
            ops.extend(crate::config::add_package(&text, &entry)?);
        }
    }
    for (p, _) in &found.packages {
        if let Some(had) = with_versions.iter().find(|l| plain_name(l) == plain_name(p)) {
            if had != p && plain_name(p) != p {
                kept.push(format!("package {p}: kept {had}"));
            }
            continue;
        }
        if !listed.contains(p) && found.login_shell.as_ref() != Some(p) {
            added.push(format!("package {p}"));
            ops.extend(crate::config::add_package(&text, p)?);
        }
    }
    if let Some(sh) = found.login_shell.as_ref().filter(|_| existing.get("login-shell").is_none()) {
        // Where it's listed already, by itself or in a group (`- nixpkgs:` listing `- fish`).
        let has = crate::config::listed_at(&text).into_iter().find(|(n, _, _)| crate::index::split_version(n).0 == sh);
        let own_setup = |w: &Value| w.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.values().next()).and_then(Value::as_mapping).cloned();
        if !has.as_ref().is_some_and(|(_, w, _)| own_setup(w).is_some_and(|o| o.contains_key("login-shell"))) {
            let mut shell = Mapping::from_iter([(Value::from("login-shell"), Value::Bool(true))]);
            match has {
                // `login-shell: true` goes under it there, its other setup kept.
                Some((_, w, list)) => {
                    let key = match &w {
                        Value::Mapping(m) => m.keys().next().and_then(crate::yaml_text::scalar_text),
                        v => crate::yaml_text::scalar_text(v),
                    }
                    .unwrap_or_else(|| sh.clone());
                    let item = [list, vec![format!("- {key}")]].concat();
                    if own_setup(&w).is_none() {
                        // `- fish: 3.7` keeps its version, under it.
                        if let Some(v) = w.as_mapping().and_then(|m| m.values().next()).filter(|v| !v.is_null()) {
                            shell.insert("version".into(), v.clone());
                        }
                        ops.push(Op::Replace { path: item[..item.len() - 1].to_vec(), value: w, with: Value::Mapping(Mapping::from_iter([(Value::from(key.as_str()), Value::Mapping(shell))])) });
                    } else {
                        ops.push(Op::Set { path: [item, vec!["login-shell".into()]].concat(), value: Value::Bool(true) });
                    }
                }
                None => ops.push(Op::Add { path: path(&["packages"]), value: Value::Mapping(Mapping::from_iter([(Value::from(sh.as_str()), Value::Mapping(shell))])) }),
            }
            added.push(format!("login-shell {sh} (terminals open it)"));
        }
    }
    // A program's own file goes in home/, linked from there; its package is listed.
    for (pkg, files) in &found.program_files {
        let own = crate::config::listed_packages(&text).into_iter().find(|(n, _)| crate::index::split_version(n).0 == pkg).and_then(|(_, w)| w.get(pkg.as_str()).cloned());
        for f in files {
            let key = format!("~/{}", f.home);
            match crate::drift::spec_entry(&existing, &f.home) {
                Some((_, old)) => kept.push(format!("{pkg} {key}: kept {}", serde_yaml::to_string(old).unwrap_or_default().trim())),
                // The settings the earlier way, under the package: they stay.
                None if own.as_ref().and_then(|o| o.get(f.setting.as_str())).is_some() => kept.push(format!("{pkg}'s {}: kept as the file gives it", f.setting)),
                None => added.push(format!("{pkg}'s {key}, linked from {}/{}", crate::dotfiles::HOME, f.repo)),
            }
        }
        if !listed.contains(pkg) && !found.packages.iter().any(|(p, _)| p == pkg) && found.login_shell.as_ref() != Some(pkg) {
            added.push(format!("package {pkg}"));
            ops.extend(crate::config::add_package(&text, pkg)?);
        }
    }
    if tier == Tier::User {
        for (k, _) in found.generated.iter().filter(|(_, g)| !matches!(g, generated::Generated::Link(_))) {
            added.push(format!("home file {k} (as home-manager made it), linked from {}/{k}", crate::dotfiles::HOME));
        }
    }
    let mut set = |p: Vec<String>, value: Value, label: String| match lookup(&existing, &p) {
        Some(old) if *old == value => {}
        Some(old) => kept.push(format!("{label}: kept {}", serde_yaml::to_string(old).unwrap_or_default().trim())),
        None => {
            added.push(label);
            ops.push(Op::Set { path: p, value });
        }
    };
    let home = |rest: &[&str]| -> Vec<String> {
        let mut p = path(rest);
        if tier != Tier::Project && p[0] == "files" {
            p[1] = format!("~/{}", p[1]);
        }
        p
    };
    for (k, v) in &found.env {
        set(home(&["env", k]), Value::String(v.clone()), format!("env {k}"));
    }
    for (k, v) in &found.aliases {
        set(home(&["aliases", k]), Value::String(v.clone()), format!("alias {k}"));
    }
    for (k, v) in &found.shell {
        set(home(&["shell", k]), Value::String(v.clone()), format!("shell.{k}"));
    }
    for (k, v) in &found.files {
        set(home(&["files", k]), as_settings(k, v), format!("home file {k}"));
    }
    for (k, g) in &found.generated {
        let from = match g {
            generated::Generated::Link(p) => p.clone(),
            // A person's: in home/, linked from there with nothing in the file.
            _ if tier == Tier::User => continue,
            _ => format!("./{GENERATED_DIR}/{k}"),
        };
        let src = Value::Mapping(Mapping::from_iter([(Value::String("source".into()), Value::String(from))]));
        set(home(&["files", k]), src, format!("home file {k} (as home-manager made it)"));
    }
    for (schema, keys) in &found.settings {
        for (k, v) in keys {
            set(path(&["settings", schema, k]), v.clone(), format!("setting {schema} {k}"));
        }
    }
    for (k, v) in &found.tasks {
        set(path(&["tasks", k]), v.clone(), format!("task {k}"));
    }
    for (k, v) in &found.etc_files {
        set(path(&["files", k]), as_settings(k, v), format!("file {k}"));
    }
    for (p, v) in &found.top {
        set(p.clone(), v.clone(), p.join("."));
    }
    for (k, v) in &found.services {
        match lookup(&existing, &path(&["services", k])) {
            Some(old) if old == v => {}
            Some(old) => kept.push(format!("service {k}: kept {}", serde_yaml::to_string(old).unwrap_or_default().trim())),
            None => {
                added.push(format!("service {k}"));
                let item = if *v == Value::Bool(true) { Value::from(k.as_str()) } else { Value::Mapping(Mapping::from_iter([(Value::from(k.as_str()), v.clone())])) };
                ops.push(Op::Add { path: path(&["services"]), value: item });
            }
        }
    }
    if found.unfree == Some(false) && tier != Tier::Project && existing.get("unfree").is_none() {
        added.push("unfree: false".into());
        ops.push(Op::Set { path: path(&["unfree"]), value: Value::Bool(false) });
    }
    if found.develop && tier == Tier::Project && existing.get("develop").is_none() {
        added.push("develop: true".into());
        ops.push(Op::Set { path: path(&["develop"]), value: Value::Bool(true) });
    }
    // Trailing comments (an earlier import's notes) stay at the end rather
    // than joining the last key's block.
    let lines: Vec<&str> = text.lines().collect();
    let mark = if crate::lang::is(&text) { "//" } else { "#" };
    let body_end = lines.iter().rposition(|l| !l.trim().is_empty() && !l.trim_start().starts_with(mark)).map_or(lines.len(), |i| i + 1);
    let mut tail = lines[body_end..].join("\n").trim().to_string();
    text = lines[..body_end].join("\n") + "\n";
    // The computer's own keys first (its name, its people), then its packages.
    ops.sort_by_key(|op| match op {
        Op::Set { path, .. } | Op::Add { path, .. } if path.first().is_some_and(|k| crate::config::COMPUTER_KEYS.contains(&k.as_str())) => 0,
        Op::Set { path, .. } | Op::Add { path, .. } if path.first().is_some_and(|k| k == "packages") => 1,
        _ => 2,
    });
    let mut unconverted = found.unconverted.clone();
    for op in &together(ops, &existing) {
        match config_edit::apply(&text, op) {
            Ok(t) => text = t,
            // (One entry that can't be written doesn't cost the others.)
            Err(e) => unconverted.push(Unconverted { what: op_label(op), why: format!("it couldn't be written to the file: {e:#}").replace('\n', " "), soft: false }),
        }
    }
    if !unconverted.is_empty() {
        let mut block = format!("{mark} Not converted from {source_name} (nami import):\n");
        for (what, why) in by_reason(&unconverted) {
            block += &format!("{mark}   {}: {why}\n", what.replace('\n', " "));
        }
        if !tail.contains(block.trim_end()) {
            tail = format!("{tail}\n\n{block}").trim().to_string();
        }
    }
    if !tail.is_empty() {
        text = format!("{}\n\n{tail}\n", text.trim_end());
    }
    Ok((text, added, kept))
}

/// The keys set under one the file doesn't have yet (`files`, `settings`), and the packages and
/// services added to none, as one edit each: every edit reads the whole file again, and there can be hundreds.
fn together(ops: Vec<Op>, existing: &Value) -> Vec<Op> {
    fn put(m: &mut Mapping, path: &[String], value: Value) {
        let Some((key, rest)) = path.split_first() else { return };
        if rest.is_empty() {
            m.insert(key.as_str().into(), value);
        } else if let Value::Mapping(inner) = m.entry(key.as_str().into()).or_insert_with(|| Value::Mapping(Mapping::new())) {
            put(inner, rest, value);
        }
    }
    let mut out: Vec<Op> = Vec::new();
    for op in ops {
        let (path, list) = match &op {
            Op::Set { path, .. } if path.len() > 1 => (path, false),
            Op::Add { path, .. } if path.len() == 1 && ["packages", "services"].contains(&path[0].as_str()) => (path, true),
            _ => {
                out.push(op);
                continue;
            }
        };
        if existing.get(path[0].as_str()).is_some() {
            out.push(op);
            continue;
        }
        let top = path[0].clone();
        if !matches!(out.last(), Some(Op::Set { path, .. }) if path.len() == 1 && path[0] == top) {
            out.push(Op::Set { path: vec![top], value: if list { Value::Sequence(Vec::new()) } else { Value::Mapping(Mapping::new()) } });
        }
        match (out.last_mut(), op) {
            (Some(Op::Set { value: Value::Mapping(m), .. }), Op::Set { path, value }) => put(m, &path[1..], value),
            (Some(Op::Set { value: Value::Sequence(l), .. }), Op::Add { value, .. }) => l.push(value),
            (_, op) => out.push(op),
        }
    }
    out
}

/// What isn't converted, all that's for the same reason together.
fn by_reason(all: &[Unconverted]) -> Vec<(String, &str)> {
    let mut out: Vec<(String, &str)> = Vec::new();
    for u in all {
        match out.iter_mut().find(|(_, why)| *why == u.why) {
            Some((what, _)) => {
                what.push_str(", ");
                what.push_str(&u.what);
            }
            None => out.push((u.what.clone(), &u.why)),
        }
    }
    out
}

fn op_label(op: &Op) -> String {
    match op {
        Op::Set { path, .. } | Op::Add { path, .. } | Op::Unset { path } | Op::Remove { path, .. } | Op::Replace { path, .. } => path.join("."),
    }
}

pub struct Options {
    pub path: PathBuf,
    pub to: Option<Tier>,
    pub file: Option<PathBuf>,
    /// Which of a flake's configurations, and whose home-manager settings in it.
    pub host: Option<String>,
    pub user: Option<String>,
    pub dry_run: bool,
    pub json: bool,
}

#[derive(Serialize)]
struct Report<'a> {
    kind: Kind,
    target: String,
    packages: Vec<&'a str>,
    env: &'a BTreeMap<String, String>,
    aliases: &'a BTreeMap<String, String>,
    shell: &'a BTreeMap<String, String>,
    files: Vec<&'a str>,
    /// Programs' settings files written next to the nami file (files/...).
    linked: Vec<&'a str>,
    settings: Vec<&'a str>,
    tasks: &'a BTreeMap<String, Value>,
    services: &'a BTreeMap<String, Value>,
    etc_files: Vec<&'a str>,
    unconverted: &'a [Unconverted],
    warnings: &'a [String],
    yaml: &'a str,
}

pub struct Plan {
    pub kind: Kind,
    pub tier: Tier,
    pub target: PathBuf,
    pub found: Found,
    pub yaml: String,
    pub added: Vec<String>,
    pub kept: Vec<String>,
    /// Programs' settings files it writes next to the nami file: `files/...`, and the text.
    pub writes: Vec<(String, Vec<u8>)>,
}

pub fn plan(opts: &Options, catalog: Option<&Catalog>) -> Result<Plan> {
    let path = std::path::absolute(&opts.path)?;
    let (kind, file) = detect(&path, opts.to)?;
    if kind == Kind::Mise {
        return plan_mise(opts, catalog, &file);
    }
    let dir = file.parent().unwrap_or(Path::new("/")).to_path_buf();
    let is_flake = file.file_name().is_some_and(|n| n == "flake.nix");
    let evaluates = is_flake && opts.to != Some(Tier::Project);
    let mut reader = Reader::new(opts.to);
    // A flake's NixOS or home-manager configuration is evaluated, whatever its shape; the reader
    // of files as they're written is the fallback.
    let (mut evaluated, mut why_not) = (None, None);
    if evaluates {
        let secs = std::env::var("NAMI_IMPORT_NIX_TIMEOUT").ok().and_then(|s| s.parse().ok()).unwrap_or(900);
        match evaluated::evaluate(&dir, opts.to, opts.host.as_deref(), opts.user.as_deref(), Instant::now() + Duration::from_secs(secs)) {
            Ok(Some(e)) => evaluated = Some(e),
            Ok(None) => {}
            Err(why) if why.starts_with(evaluated::WHICH) || why.starts_with(evaluated::NOT_THERE) => {
                return Err(crate::errors::coded_hint(crate::errors::Code::InvalidArgs, why, "Say which: `nami import <flake> --host <name>`"));
            }
            Err(why) => {
                reader.found.warn(format!("the flake couldn't be evaluated ({why}), so its files were read as they're written"));
                why_not = Some(why);
            }
        }
    }
    let kind = match &mut evaluated {
        Some(e) => {
            let tier = opts.to.unwrap_or(if e.kind == Kind::HomeManager { Tier::User } else { Tier::System });
            reader.read_evaluated(e, catalog, tier, &file)
        }
        None => match reader.read(kind, &file) {
            Ok(k) => k,
            Err(e) => {
                if let Some(why) = why_not {
                    return Err(e.context(format!("the flake couldn't be evaluated either: {why}")));
                }
                return Err(e);
            }
        },
    };
    let mut found = reader.found;
    if evaluated.is_none() && kind == Kind::Flake && is_flake {
        let secs = std::env::var("NAMI_IMPORT_NIX_TIMEOUT").ok().and_then(|s| s.parse().ok()).unwrap_or(30);
        if let Some(pkgs) = nix_shell_packages(&dir, Duration::from_secs(secs)) {
            merge_nix(&mut found, &pkgs, catalog);
        }
    }
    check_packages(&mut found, catalog);
    let tier = opts.to.unwrap_or(match kind {
        Kind::Flake | Kind::Mise => Tier::Project,
        Kind::HomeManager => Tier::User,
        Kind::Nixos | Kind::Darwin => Tier::System,
    });
    let target = match (&opts.file, tier) {
        (Some(f), _) => std::path::absolute(f)?,
        (None, Tier::Project) => crate::oldnames::find_in(&dir, crate::project::FILE),
        (None, Tier::User) => crate::config::user_file(),
        (None, Tier::System) => crate::config::system_file(),
    };
    retarget(&mut found, tier, &crate::cmd::files::base_of(&target));
    only_what_is_used(&mut found);
    unsayable(&mut found, tier);
    let text = std::fs::read_to_string(&target).unwrap_or_default();
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (yaml, added, kept) = merge(&crate::convert::started(&target, &text), &found, tier, &name)?;
    let writes = writes(&text, &found);
    Ok(Plan { kind, tier, target, found, yaml, added, kept, writes })
}

/// mise's files, or another's that says versions: a project's, or a person's own (`~/.config/mise`).
fn plan_mise(opts: &Options, catalog: Option<&Catalog>, file: &Path) -> Result<Plan> {
    anyhow::ensure!(opts.host.is_none() && opts.user.is_none(), "--host and --user are for a flake with several configurations");
    let tier = opts.to.unwrap_or(if mise::global(file) { Tier::User } else { Tier::Project });
    let mut found = mise::read(file, catalog)?;
    if catalog.is_none() && !found.packages.is_empty() {
        found.warn("no catalog on this machine, so package names weren't checked (`nami update` fetches one)");
    }
    found.say_together();
    let target = match (&opts.file, tier) {
        (Some(f), _) => std::path::absolute(f)?,
        (None, Tier::Project) => crate::oldnames::find_in(&mise::root_of(file), crate::project::FILE),
        (None, Tier::User) => crate::config::user_file(),
        (None, Tier::System) => crate::config::system_file(),
    };
    retarget(&mut found, tier, &crate::cmd::files::base_of(&target));
    let text = std::fs::read_to_string(&target).unwrap_or_default();
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (yaml, added, kept) = merge(&crate::convert::started(&target, &text), &found, tier, &name)?;
    Ok(Plan { kind: Kind::Mise, tier, target, found, yaml, added, kept, writes: Vec::new() })
}

/// A file in a format nami writes itself whose settings its language can't say: your own stays a
/// file, in home/; another is listed.
fn unsayable(found: &mut Found, tier: Tier) {
    let sayable = |rel: &str, v: &Value| {
        let settings = as_settings(rel, v);
        // (A setting that's called as a file's own options are would be one.)
        if matches!(v, Value::String(_)) && ["source", "content"].iter().any(|k| settings.get(k).is_some()) {
            return false;
        }
        let op = Op::Set { path: path(&["files", rel]), value: settings };
        matches!(v, Value::String(_)) && !crate::home::settings_only(rel) || config_edit::apply("packages:\n  - x\n", &op).is_ok_and(|_| crate::convert::convert_in("packages:\n  - x\n", "user", "x", None).is_ok_and(|t| config_edit::apply(&t, &op).is_ok()))
    };
    // Settings from another version of an app: a key it doesn't have here, or a value it doesn't take.
    for (schema, keys) in std::mem::take(&mut found.settings) {
        for (key, v) in keys {
            let why = match crate::settings::check_key(&schema, &key, &v) {
                crate::settings::KeyCheck::KeyMissing(_) => "a setting the app here doesn't have",
                crate::settings::KeyCheck::NotAllowed(_) => "a value the app here doesn't take",
                _ => {
                    found.settings.entry(schema.clone()).or_default().insert(key, v);
                    continue;
                }
            };
            found.skip(format!("settings.{schema}.{key}"), why);
        }
    }
    for (rel, v) in std::mem::take(&mut found.files) {
        let named = if tier == Tier::Project { rel.clone() } else { format!("~/{rel}") };
        if sayable(&named, &v) {
            found.files.insert(rel, v);
            continue;
        }
        let text = match &v {
            Value::String(t) => Some(t.clone()),
            v => crate::home::render(&rel, v).ok(),
        };
        match text.filter(|_| tier == Tier::User) {
            Some(t) => {
                found.generated.insert(rel, generated::Generated::Text(t));
            }
            None => found.skip(format!("home file {rel}"), "its settings can't be written in a nami file"),
        }
    }
    for (p, v) in std::mem::take(&mut found.etc_files) {
        if sayable(&p, &v) {
            found.etc_files.insert(p, v);
        } else {
            found.skip(p, "its settings can't be written in a nami file: put it next to system.nami, with `source`");
        }
    }
}

/// A file in a format nami writes itself (JSON, TOML, gitconfig...), as settings.
fn as_settings(rel: &str, v: &Value) -> Value {
    match v {
        Value::String(t) if crate::home::settings_only(rel) => match crate::drift::parse(rel, t).ok().flatten() {
            Some(m) => m,
            None => v.clone(),
        },
        _ => v.clone(),
    }
}

/// The program files `merge` links that the nami file didn't have yet.
fn writes(text: &str, found: &Found) -> Vec<(String, Vec<u8>)> {
    let existing: Value = crate::lang::read(text).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for (pkg, files) in &found.program_files {
        let own = crate::config::listed_packages(text).into_iter().find(|(n, _)| crate::index::split_version(n).0 == pkg).and_then(|(_, w)| w.get(pkg.as_str()).cloned());
        for f in files {
            if crate::drift::spec_entry(&existing, &f.home).is_none() && own.as_ref().and_then(|o| o.get(f.setting.as_str())).is_none() {
                out.push((f.repo.clone(), f.text.clone()));
            }
        }
    }
    out
}

/// Writes the program files into `dir`, the home/ folder next to the nami file.
fn write_program_files(dir: &Path, writes: &[(String, Vec<u8>)]) -> Result<()> {
    for (repo, text) in writes {
        let to = dir.join(repo);
        if std::fs::read(&to).ok().as_deref() == Some(text.as_slice()) {
            continue;
        }
        std::fs::create_dir_all(to.parent().unwrap_or(dir)).with_context(|| format!("creating {}", to.parent().unwrap_or(dir).display()))?;
        std::fs::write(&to, text).with_context(|| format!("writing {}", to.display()))?;
    }
    Ok(())
}

pub fn run(opts: Options, index: Option<&Index>) -> Result<()> {
    let catalog = index.map(Catalog::from_index);
    let plan = plan(&opts, catalog.as_ref())?;
    let f = &plan.found;
    if opts.json {
        let report = Report {
            kind: plan.kind,
            target: plan.target.display().to_string(),
            packages: f.packages.iter().map(|(a, _)| a.as_str()).collect(),
            env: &f.env,
            aliases: &f.aliases,
            shell: &f.shell,
            files: f.files.keys().chain(f.generated.keys()).map(String::as_str).collect(),
            linked: plan.writes.iter().map(|(r, _)| r.as_str()).collect(),
            settings: f.settings.keys().map(String::as_str).collect(),
            tasks: &f.tasks,
            services: &f.services,
            etc_files: f.etc_files.keys().map(String::as_str).collect(),
            unconverted: &f.unconverted,
            warnings: &f.warnings,
            yaml: &plan.yaml,
        };
        println!("{}", serde_json::to_string(&report)?);
    }
    if !opts.dry_run {
        let base = crate::cmd::files::base_of(&plan.target);
        if !f.generated.is_empty() {
            let dir = base.join(if plan.tier == Tier::User { crate::dotfiles::HOME } else { GENERATED_DIR });
            let ours: BTreeMap<String, generated::Generated> = f.generated.iter().filter(|(k, g)| plan.tier != Tier::User || matches!(g, generated::Generated::Link(_)) || std::fs::symlink_metadata(dir.join(k)).is_err()).map(|(k, g)| (k.clone(), g.clone())).collect();
            generated::write(&ours, &dir).with_context(|| format!("writing {}", dir.display()))?;
        }
        write_program_files(&base.join(crate::dotfiles::HOME), &plan.writes)?;
        packages::write(&f.folders, &base).with_context(|| format!("writing {}", base.join(packages::DIR).display()))?;
        if plan.target == crate::config::system_file() {
            crate::cmd::setup::system_dir(&crate::config::hostname().unwrap_or_else(|| "computer".into()))?;
        }
        write(&plan.target, &plan.yaml)?;
        if plan.tier == Tier::System {
            crate::new::copy_packages(plan.target.parent().unwrap_or(Path::new(".")), &f.includes)?;
        }
    } else if !opts.json {
        print!("{}", plan.yaml);
    }
    if !opts.json {
        summary(&plan, opts.dry_run);
    }
    Ok(())
}

/// Where generated files are copied, next to the nami file.
const GENERATED_DIR: &str = "files";

fn write(target: &Path, yaml: &str) -> Result<()> {
    if std::fs::read_to_string(target).ok().as_deref() == Some(yaml) {
        return Ok(());
    }
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(target, yaml).map_err(|e| {
        let hint = if e.kind() == std::io::ErrorKind::PermissionDenied && *target == crate::config::system_file() {
            " (admins can edit system.nami once it exists: run `sudo nami apply` once, or import with --file)"
        } else {
            ""
        };
        anyhow::anyhow!("can't write {}: {e}{hint}", target.display())
    })?;
    // Likely to become a repo: this computer's own files stay out of it.
    if *target == crate::config::user_file() {
        crate::machine::ignore_own_files(target.parent().unwrap());
    }
    Ok(())
}

fn summary(plan: &Plan, dry_run: bool) {
    let f = &plan.found;
    let mut out = String::new();
    let verb = if dry_run { "would add" } else { "added" };
    if plan.added.is_empty() {
        out += &format!("nothing new for {} (from {})\n", plan.target.display(), plan.kind.describe());
    } else {
        out += &format!("{verb} to {} (from {}):\n", plan.target.display(), plan.kind.describe());
        for a in &plan.added {
            out += &format!("  + {a}\n");
        }
    }
    for k in &plan.kept {
        out += &format!("  = {k} (the file already says so)\n");
    }
    if !plan.writes.is_empty() {
        let dir = plan.target.parent().unwrap_or(Path::new("."));
        out += &format!("{} in {}:\n", if dry_run { "would write" } else { "wrote" }, dir.display());
        for (repo, _) in &plan.writes {
            out += &format!("  + {repo}\n");
        }
    }
    if !f.unconverted.is_empty() {
        out += &format!("not converted ({}, listed at the end of the file):\n", f.unconverted.len());
        for (what, why) in by_reason(&f.unconverted) {
            out += &format!("  - {what}: {why}\n");
        }
    }
    for w in &f.warnings {
        out += &format!("note: {w}\n");
    }
    if !dry_run {
        let next = match plan.tier {
            Tier::Project => {
                let dir = plan.target.parent().unwrap_or(Path::new("."));
                if std::env::current_dir().ok().as_deref() == Some(dir) { "nami shell".to_string() } else { format!("nami shell {}", dir.display()) }
            }
            _ => {
                // A plain `nami apply` applies root's file as the computer's.
                if plan.target == crate::config::user_file() && !crate::profile::is_root() {
                    "nami apply".to_string()
                } else if plan.target == crate::config::system_file() {
                    "sudo nami apply".to_string()
                } else {
                    format!("nami apply {}", plan.target.display())
                }
            }
        };
        out += &format!("next: {next}\n");
    }
    if dry_run {
        eprint!("{out}");
    } else {
        print!("{out}");
    }
}

/// Whether a path is a plain one below the folder it's joined to.
fn stays_inside(rel: &str) -> bool {
    !rel.is_empty() && Path::new(rel).components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/import").join(name)
    }

    fn read(name: &str, to: Option<Tier>) -> (Kind, Found) {
        let (kind, file) = detect(&fixture(name), to).unwrap();
        let mut r = Reader::new(to);
        let kind = r.read(kind, &file).unwrap();
        (kind, r.found)
    }

    fn attrs(f: &Found) -> Vec<&str> {
        f.packages.iter().map(|(a, _)| a.as_str()).collect()
    }

    fn unconverted(f: &Found) -> Vec<&str> {
        f.unconverted.iter().map(|u| u.what.as_str()).collect()
    }

    #[test]
    fn flake_with_flake_utils() {
        let (kind, f) = read("flake-utils", None);
        assert_eq!(kind, Kind::Flake);
        assert_eq!(attrs(&f), ["openssl", "pkg-config", "rustc", "cargo", "rust-analyzer", "nodejs_22", "python313", "python313Packages.requests", "python313Packages.rich", "jq", "cargo-watch"]);
        assert_eq!(f.env.get("RUST_BACKTRACE").map(String::as_str), Some("1"));
        assert_eq!(f.env.get("RUST_LOG").map(String::as_str), Some("debug"));
        assert_eq!(f.env.get("DATABASE_URL").map(String::as_str), Some("postgres://localhost/dev"));
        assert_eq!(f.tasks.get("dev").and_then(Value::as_str), Some("cargo watch -x run"));
        assert!(f.develop, "buildInputs mean a build environment");
        let u = unconverted(&f);
        assert!(u.contains(&"shellHook") && u.iter().any(|w| w.contains("callPackage")), "{u:?}");
        assert!(!f.env.contains_key("LD_LIBRARY_PATH") && u.contains(&"LD_LIBRARY_PATH"), "{u:?}");
    }

    #[test]
    fn flake_with_dev_shells_per_system() {
        let (kind, f) = read("devshells/flake.nix", None);
        assert_eq!(kind, Kind::Flake);
        assert_eq!(attrs(&f), ["go", "gopls", "golangci-lint", "delve"]);
        assert_eq!(f.env.get("CGO_ENABLED").map(String::as_str), Some("0"));
        assert!(unconverted(&f).contains(&"devShells.x86_64-linux.ci"));
        assert!(!f.develop);
    }

    #[test]
    fn home_manager() {
        let (kind, f) = read("home/home.nix", None);
        assert_eq!(kind, Kind::HomeManager);
        let a = attrs(&f);
        for p in ["ripgrep", "fd", "htop", "nerd-fonts.fira-code", "git", "neovim", "starship", "direnv", "eza"] {
            assert!(a.contains(&p), "{p} missing from {a:?}");
        }
        assert!(!a.contains(&"steam"), "optionals false: {a:?}");
        assert_eq!(f.env.get("EDITOR").map(String::as_str), Some("nvim"));
        assert_eq!(f.env.get("GOPATH").map(String::as_str), Some(format!("{}/go", std::env::var("HOME").unwrap()).as_str()));
        assert_eq!(f.aliases.get("ll").map(String::as_str), Some("eza -l"));
        assert_eq!(f.aliases.get("gs").map(String::as_str), Some("git status"));
        assert_eq!(f.aliases.get("vim").map(String::as_str), Some("nvim"));
        // Git's own files: its config and its ignores.
        let git = serde_yaml::to_string(&f.package_settings["git"]["config"]).unwrap();
        assert!(git.contains("name: Ada") && git.contains("defaultBranch: main") && git.contains("co: checkout") && git.contains("rebase: true"), "{git}");
        assert_eq!(f.package_settings["git"]["ignore"], Value::String(".direnv\nresult\n".into()));
        assert_eq!(f.files[".config/starship.toml"]["add_newline"], Value::Bool(false));
        assert_eq!(f.files[".vimrc"], Value::String("set number\nsyntax on\n".into()));
        let src = f.files[".config/nvim"]["source"].as_str().unwrap();
        assert!(src.ends_with("tests/fixtures/import/home/dotfiles/nvim"), "{src}");
        assert_eq!(f.settings["org.gnome.desktop.interface"]["color-scheme"], Value::String("prefer-dark".into()));
        assert_eq!(f.settings["org.gnome.desktop.wm.preferences"]["num-workspaces"], Value::Number(4.into()));
        let u = unconverted(&f);
        // bash's init, then the tools hooking into it, then nami's project
        // hook in place of nix-direnv.
        assert_eq!(f.shell["bash"], "set -o vi\neval \"$(direnv hook bash)\"\neval \"$(starship init bash)\"\neval \"$(nami hook bash)\"\n");
        assert_eq!(f.env["PATH"], "$HOME/.local/bin:$PATH", "home.sessionPath, before the rest of PATH");
        for w in ["programs.neovim.plugins", "services.gpg-agent"] {
            assert!(u.contains(&w), "{w} not in {u:?}");
        }
        assert!(u.iter().any(|w| w.contains("repeat-interval")), "{u:?}");
        assert!(f.services.is_empty());
        assert_eq!(f.user_services["syncthing"], Value::Bool(true));
        let sync: Value = serde_yaml::from_str("run: rclone bisync remote:notes /home/ada/notes\nenv: { RCLONE_VERBOSE: '1' }\nafter: [network-online.target]\ndescription: Sync my notes").unwrap();
        assert_eq!(f.user_services["notes-sync"], sync);
        assert!(a.contains(&"rclone"), "{a:?}");
        // The rest of a unit comes along as systemd keys.
        let watcher: Value = serde_yaml::from_str("run: /home/ada/bin/watch\nsystemd: { Service: { ExecStartPre: /home/ada/bin/prepare } }").unwrap();
        assert_eq!(f.user_services["watcher"], watcher);
    }

    #[test]
    fn nixos() {
        let (kind, f) = read("nixos/configuration.nix", None);
        assert_eq!(kind, Kind::Nixos);
        assert_eq!(attrs(&f), ["vim", "wget", "git", "firefox", "htop", "noto-fonts", "steam", "zsh", "curl", "podman", "hello"]);
        // Docker: its nami file and settings; the docker group's people
        // once the file is the system's (retarget), when they're os.users.
        assert_eq!(f.includes, ["docker"]);
        let tops: BTreeMap<String, Value> = f.top.iter().map(|(p, v)| (p.join("."), v.clone())).collect();
        let yv = |s: &str| -> Value { serde_yaml::from_str(s).unwrap() };
        assert_eq!(tops["users.ada"], yv("{ admin: true, name: Ada, groups: [networkmanager] }"));
        assert_eq!(f.etc_files["/etc/docker/daemon.json"], yv("{ content: { log-driver: json-file, data-root: /srv/docker, registry-mirrors: [https://mirror.example.org], default-address-pools: [{ base: 172.30.0.0/16, size: 24 }] }, restarts: docker.service }"));
        assert_eq!(f.group_members, [("docker".to_string(), "ada".to_string(), "users.users.ada.extraGroups".to_string())]);
        let u = unconverted(&f);
        for w in ["virtualisation.docker.autoPrune", "virtualisation.podman.dockerCompat", "virtualisation.podman.defaultNetwork", "virtualisation.libvirtd"] {
            assert!(u.contains(&w), "{w} not in {u:?}");
        }
        let mut sys = Found { includes: f.includes.clone(), top: f.top.clone(), group_members: f.group_members.clone(), ..Default::default() };
        retarget(&mut sys, Tier::System, Path::new("/"));
        assert!(sys.top.iter().any(|(p, v)| p.join(".") == "users.ada" && *v == yv("{ admin: true, name: Ada, groups: [networkmanager, docker] }")), "{:?}", sys.top);
        assert!(!sys.unconverted.iter().any(|u| u.what.contains("extraGroups")), "{:?}", sys.unconverted);
        let mut user = Found { includes: f.includes.clone(), group_members: f.group_members.clone(), ..Default::default() };
        retarget(&mut user, Tier::User, Path::new("/"));
        assert!(user.top.is_empty() && unconverted(&user) == ["- docker", "users.users.ada.extraGroups"], "{:?}", user.unconverted);
        let u = unconverted(&f);
        for w in ["hardware-configuration.nix", "boot.loader", "services.openssh", "users.users.ada.packages", "home-manager.users.ada",
            "services.openssh.openFirewall", "services.xserver", "services.tailscale.useRoutingFeatures", "services.syncthing.dataDir", "services.postgresql",
            "environment.etc.\"sudoers\"", "environment.etc.\"resolv.conf\".source", "systemd.services.nix-daemon"] {
            assert!(u.contains(&w), "{w} not in {u:?}");
        }
        assert!(!u.iter().any(|w| w.starts_with("services.printing")), "off: says nothing: {u:?}");
        let why = |what: &str| f.unconverted.iter().find(|u| u.what == what).unwrap().why.clone();
        assert!(why("services.openssh").contains("ships no unit"));
        assert!(why("environment.etc.\"sudoers\"").contains("sudoers.d"));
        assert_eq!(f.services["backup"], serde_yaml::from_str::<Value>("script: |\n  cd /srv\n  tar czf /backup/srv.tgz .\nuser: root").unwrap(), "several lines: a script");
        assert_eq!((&tops["timezone"], &tops["hostname"]), (&yv("Europe/Copenhagen"), &yv("laptop")));
        assert!(f.warnings.iter().any(|w| w.contains("timedatectl set-timezone Europe/Copenhagen")), "elsewhere: {:?}", f.warnings);
        let y = |s: &str| -> Value { serde_yaml::from_str(s).unwrap() };
        assert_eq!(f.services["tailscaled"], y("package: tailscale\nenv: { PORT: '41641' }"));
        assert_eq!(f.services["syncthing@ada"], Value::Bool(true));
        assert_eq!(f.services["myapp"], y("run: hello --greeting hi\nenv: { PORT: '8080', RUST_LOG: info }\nafter: [network-online.target]\nuser: myapp\nrestart: always\ndescription: My app"));
        assert_eq!(f.services["ping"], y("run: ping -c1 example.org\nuser: root"), "NixOS runs it as root");
        assert_eq!(f.services.len(), 5, "{:?}", f.services.keys());
        assert_eq!(f.etc_files["/etc/motd"], Value::String("Welcome to the laptop.\n".into()));
        let app = &f.etc_files["/etc/myapp/config.toml"];
        assert!(app["source"].as_str().unwrap().ends_with("tests/fixtures/import/nixos/myapp.toml") && app["mode"] == "0640", "{app:?}");
        assert_eq!(f.etc_files[SSHD_DROPIN].as_str().unwrap().lines().skip(1).collect::<Vec<_>>(),
            ["Port 2222", "AllowUsers ada backup", "KexAlgorithms curve25519-sha256,sntrup761x25519-sha512", "PasswordAuthentication no", "PermitRootLogin no"]);
        assert_eq!(f.etc_files[nixos::TMPFILES], Value::String("d /srv 0755 root root -\n".into()));
        assert_eq!(f.etc_files.len(), 5, "{:?}", f.etc_files.keys());
        let (_, f) = read("nixos/configuration.nix", Some(Tier::User));
        assert!(attrs(&f).contains(&"thunderbird") && f.aliases.contains_key("update"), "{:?}", attrs(&f));
    }

    #[test]
    fn nixos_system_file_is_valid_and_lints_clean() {
        let (_, mut f) = read("nixos/configuration.nix", None);
        check_packages(&mut f, None);
        let dir = fixture("nixos");
        retarget(&mut f, Tier::System, &dir);
        assert_eq!(f.etc_files["/etc/myapp/config.toml"]["source"], Value::String("./myapp.toml".into()));
        let (text, added, _) = merge("", &f, Tier::System, "configuration.nix").unwrap();
        let dir = {
            let to = std::env::temp_dir().join(format!("nami-nixos-import-{}/laptop", std::process::id()));
            std::fs::create_dir_all(&to).unwrap();
            for e in std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_file()) {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
            crate::new::copy_packages(&to, &f.includes).unwrap();
            to
        };
        let diags = crate::config::check_tier(&text, &dir, None, crate::config::Tier::System);
        let errors: Vec<_> = diags.iter().filter(|d| d.severity == crate::config::Severity::Error).map(|d| &d.message).collect();
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        assert!(added.contains(&"service syncthing@ada".to_string()) && added.contains(&"file /etc/motd".to_string()), "{added:?}");
        let parsed = crate::config::load_text(&text, "t", &dir).unwrap();
        assert_eq!(crate::services::parse_all(&parsed.services).unwrap().len(), 5);
        for f in ["/etc/docker/daemon.json", "/etc/motd", "/etc/myapp/config.toml", "/etc/ssh/sshd_config.d/10-nami.conf", "/etc/tmpfiles.d/60-nami.conf"] {
            assert!(parsed.files.contains_key(f), "no {f}: {:?}", parsed.files.keys().collect::<Vec<_>>());
        }
        // The same configuration into a user file: the computer's services and /etc files are pointed at, once.
        let (_, mut f) = read("nixos/configuration.nix", Some(Tier::User));
        retarget(&mut f, Tier::User, &dir);
        assert!(f.services.is_empty() && f.etc_files.is_empty());
        assert!(f.unconverted.iter().any(|u| u.what == "the rest of the NixOS configuration" && u.why.contains("--to system")), "{:?}", f.unconverted);
    }

    #[test]
    fn shells_and_desktop_look() {
        let (_, f) = read("shells/home.nix", None);
        assert_eq!(
            f.shell["zsh"],
            [
                "bindkey -v",
                "autoload -U compinit && compinit",
                "setopt autocd",
                "setopt HIST_IGNORE_DUPS\nSAVEHIST=50000\nsetopt SHARE_HISTORY\nHISTSIZE=50000",
                "ZSH_AUTOSUGGEST_HIGHLIGHT_STYLE='fg=#888'",
                "source \"$(nami_share zsh/plugins/zsh-autosuggestions/zsh-autosuggestions.zsh zsh-autosuggestions/zsh-autosuggestions.zsh)\"",
                "source \"$(nami_share zsh-nix-shell)\"/nix-shell.plugin.zsh",
                "alias -g G='| grep'",
                "source \"$(nami_share zsh/plugins/you-should-use/you-should-use.plugin.zsh)\"\nbindkey '^R' history-incremental-search-backward",
                "eval \"$(zoxide init zsh)\"",
                "source <(fzf --zsh)",
                "eval \"$(atuin init zsh)\"",
                "source \"$(nami_share zsh-syntax-highlighting/zsh-syntax-highlighting.zsh zsh/plugins/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh)\"",
                "source \"$(nami_share zsh/plugins/zsh-history-substring-search/zsh-history-substring-search.zsh zsh-history-substring-search/zsh-history-substring-search.zsh)\"",
                "bindkey '^[[A' history-substring-search-up\nbindkey '^[[B' history-substring-search-down",
            ]
            .map(|l| format!("{l}\n"))
            .concat()
        );
        assert_eq!(
            f.shell["fish"],
            "function gst\ngit status\nend\nfunction mkcd --description 'make and enter'\nmkdir -p $argv[1]; and cd $argv[1]\nend\nset fish_greeting\nzoxide init fish | source\natuin init fish | source\n",
            "fzf's fish integration is off"
        );
        assert!(!f.shell.contains_key("bash"), "bash isn't enabled, so nothing hooks into it");
        assert_eq!(f.aliases.get("ll").map(String::as_str), Some("eza -l"));
        let a = attrs(&f);
        for p in ["zsh-autosuggestions", "zsh-syntax-highlighting", "zsh-history-substring-search", "zsh-nix-shell", "zsh-you-should-use", "bibata-cursors", "gnome-themes-extra", "papirus-icon-theme", "zoxide", "eza"] {
            assert!(a.contains(&p), "{p} missing from {a:?}");
        }
        let u = unconverted(&f);
        for w in ["programs.zsh.plugins.fetched", "programs.atuin.enableNushellIntegration", "programs.kitty.shellIntegration"] {
            assert!(u.contains(&w), "{w} not in {u:?}");
        }
        assert_eq!(f.env["XCURSOR_THEME"], "Bibata-Modern-Classic");
        assert_eq!(f.env["XCURSOR_SIZE"], "32");
        assert!(f.files[".icons/default/index.theme"].as_str().unwrap().contains("Inherits=Bibata-Modern-Classic"));
        let gtk3 = &f.files[".config/gtk-3.0/settings.ini"]["Settings"];
        assert_eq!(gtk3["gtk-theme-name"], "Adwaita-dark");
        assert_eq!(gtk3["gtk-icon-theme-name"], "Papirus-Dark");
        assert_eq!(gtk3["gtk-font-name"], "Inter 11");
        assert_eq!(gtk3["gtk-cursor-theme-size"], 32);
        assert_eq!(gtk3["gtk-application-prefer-dark-theme"], 1);
        assert!(f.files[".config/gtk-4.0/settings.ini"]["Settings"].get("gtk-application-prefer-dark-theme").is_none(), "gtk3.extraConfig is GTK 3's");
        assert_eq!(f.files[".config/gtk-3.0/bookmarks"], Value::String("file:///home/sam/Projects\n".into()));
        let gnome = &f.settings["org.gnome.desktop.interface"];
        assert_eq!((gnome["cursor-theme"].as_str(), gnome["icon-theme"].as_str(), gnome["font-name"].as_str()), (Some("Bibata-Modern-Classic"), Some("Papirus-Dark"), Some("Inter 11")));
        assert_eq!(
            f.files[".config/tmux/tmux.conf"].as_str().unwrap(),
            "set -g base-index 1\nsetw -g pane-base-index 1\nset -g status-keys vi\nset -g mode-keys vi\nset -g mouse on\nunbind C-b\nset -g prefix C-a\nbind C-a send-prefix\n\
             run-shell 'for f in ~/.local/state/nami/profile/share/tmux-plugins/sensible/*.tmux; do \"$f\"; done'\nset -g @resurrect-strategy-nvim 'session'\n\
             run-shell 'for f in ~/.local/state/nami/profile/share/tmux-plugins/resurrect/*.tmux; do \"$f\"; done'\nbind r source-file ~/.config/tmux/tmux.conf\n"
        );
        assert!(a.contains(&"tmuxPlugins.resurrect") && a.contains(&"tmux"), "{a:?}");
        assert_eq!(
            f.files[".ssh/config"].as_str().unwrap(),
            "Include ~/.ssh/config.d/*\n\nHost zeta\n  HostName zeta.example.org\n\nHost work\n  HostName 10.0.0.5\n  IdentitiesOnly yes\n  IdentityFile ~/.ssh/work\n  LocalForward 8080 localhost:80\n  Port 2222\n\nHost *.example.org\n  ForwardAgent yes\n  User sam\n\nHost *\n  ServerAliveInterval 60\n"
        );
        assert_eq!(f.env["FZF_DEFAULT_COMMAND"], "fd --type f");
        assert_eq!(f.env["FZF_DEFAULT_OPTS"], "--height 40% --border");
        let (mut f, dir) = (f, fixture("shells"));
        retarget(&mut f, Tier::User, &dir);
        let (text, _, _) = merge("", &f, Tier::User, "home.nix").unwrap();
        let diags = crate::config::check(&text, crate::config::USER_FILE, &dir, None);
        let errors: Vec<_> = diags.iter().filter(|d| d.severity == crate::config::Severity::Error).map(|d| &d.message).collect();
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        let parsed = crate::config::parse_config(&text, crate::config::USER_FILE).unwrap();
        assert!(parsed.home.unwrap().shell["zsh"].contains("compinit"));
    }

    #[test]
    fn nixos_flake_for_the_user_and_the_system() {
        // --to user: the NixOS configuration's home-manager user and user
        // units, not its dev shell or the computer's packages.
        let (kind, f) = read("nixos-desktop", Some(Tier::User));
        assert_eq!(kind, Kind::Nixos);
        assert_eq!(attrs(&f), ["ripgrep", "fish", "starship"]);
        assert_eq!(f.shell["fish"], "starship init fish | source\n");
        assert_eq!(f.login_shell.as_deref(), Some("fish"), "users.users.sam.shell: terminals open fish");
        assert_eq!(f.aliases.get("g").map(String::as_str), Some("git"));
        let y = |s: &str| -> Value { serde_yaml::from_str(s).unwrap() };
        assert_eq!(f.user_services["notes"], y("run: notes-server --port 4000\ndescription: Notes server"), "a user unit: no user: root");
        let why = |f: &Found, what: &str| f.unconverted.iter().find(|u| u.what == what).map(|u| u.why.clone()).unwrap_or_else(|| panic!("{what} not in {:?}", unconverted(f)));
        assert!(why(&f, "users.users.sam.extraGroups").contains("usermod -aG wheel,video sam"));
        assert!(!unconverted(&f).iter().any(|w| *w == "users.users.sam.shell"));
        assert!(why(&f, "the rest of the NixOS configuration").contains("--to system"));
        assert!(!unconverted(&f).iter().any(|w| w.starts_with("boot") || w.starts_with("i18n")), "the computer's settings aren't listed one by one: {:?}", unconverted(&f));

        let (_, mut f) = read("nixos-desktop", Some(Tier::System));
        let a = attrs(&f);
        for p in ["htop", "hyprland", "xdg-desktop-portal-hyprland", "firefox", "localsend"] {
            assert!(a.contains(&p), "{p} missing from {a:?}");
        }
        assert!(!a.contains(&"ripgrep") && !a.contains(&"nixfmt"), "{a:?}");
        let text_of = |f: &Found, p: &str| f.etc_files[p].as_str().map(String::from).unwrap_or_default();
        let e = |p: &str| text_of(&f, p);
        assert_eq!(e(nixos::SYSCTL), "net.ipv4.ip_forward = 1\nvm.swappiness = 10\n");
        assert_eq!(e(nixos::MODULES_LOAD), "v4l2loopback\n");
        assert_eq!(e(nixos::MODPROBE), "blacklist pcspkr\noptions v4l2loopback exclusive_caps=1\n");
        assert_eq!(e(nixos::TMPFILES), "d /srv/media 0775 sam users\n");
        assert!(e(nixos::UDEV_RULES).contains("idVendor"));
        assert_eq!(f.etc_files["/etc/firefox/policies/policies.json"], y("policies: { DisableTelemetry: true }"));
        assert_eq!(f.etc_files["/etc/gitconfig"], y("init: { defaultBranch: main }"));
        assert_eq!(f.unfree, Some(false));
        for (what, says) in [
            ("i18n.extraLocaleSettings", "localectl set-locale LC_TIME=de_DE.UTF-8"),
            ("console.keyMap", "localectl set-keymap uk"),
            ("programs.localsend.openFirewall", "firewall"),
            ("systemd.user", "--to user"),
        ] {
            assert!(why(&f, what).contains(says), "{what}: {}", why(&f, what));
        }
        assert!(f.warnings.iter().any(|w| w.contains("wayland-sessions")), "{:?}", f.warnings);
        let top = |k: &str| f.top.iter().find(|(p, _)| *p == [k]).map(|(_, v)| v.as_str().unwrap().to_string());
        assert_eq!((top("keyboard"), top("language")), (Some("gb(extd)".into()), Some("en_GB.UTF-8".into())));
        retarget(&mut f, Tier::System, &fixture("nixos-desktop"));
        assert!(text_of(&f, nixos::ENVIRONMENT_D).contains("MOZ_ENABLE_WAYLAND=1"));
        assert!(text_of(&f, nixos::PROFILE_D).contains("export MOZ_ENABLE_WAYLAND='1'"));
        let (text, _, _) = merge("", &f, Tier::System, "flake.nix").unwrap();
        let diags = crate::config::check_tier(&text, &fixture("nixos-desktop"), None, crate::config::Tier::System);
        let errors: Vec<_> = diags.iter().filter(|d| d.severity == crate::config::Severity::Error).map(|d| &d.message).collect();
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        assert!(text.contains("\nunfree: false\n"), "{text}");
    }

    #[test]
    fn a_timer_is_its_services_own() {
        let mut services = BTreeMap::from([("backup".to_string(), serde_yaml::from_str::<Value>("{ run: backup, enable: false }").unwrap()), ("nix".to_string(), Value::Bool(true))]);
        let set = |k: &str, v: &str| (k.to_string(), vec![v.to_string()]);
        add_timer(&mut services, "nightly", vec![set("Unit", "backup.service"), set("OnCalendar", "daily"), set("RandomizedDelaySec", "1h")]).unwrap();
        assert_eq!(services["backup"], serde_yaml::from_str::<Value>("{ run: backup, at: daily, systemd: { Timer: { RandomizedDelaySec: 1h } } }").unwrap());
        assert!(add_timer(&mut services, "backup", vec![set("Persistent", "yes")]).unwrap_err().contains("Persistent"));
        let mut boot = BTreeMap::from([("tick".to_string(), serde_yaml::from_str::<Value>("{ run: tick, enable: false }").unwrap())]);
        add_timer(&mut boot, "tick", vec![set("OnBootSec", "5min")]).unwrap();
        assert_eq!(boot["tick"], serde_yaml::from_str::<Value>("{ run: tick, systemd: { Timer: { OnBootSec: 5min } } }").unwrap());
        assert!(add_timer(&mut services, "gone", vec![set("OnCalendar", "daily")]).unwrap_err().contains("isn't converted"));
    }

    #[test]
    fn settings_called_as_a_files_options() {
        let mut f = Found::default();
        f.files.insert("x.json".into(), Value::String("{\"source\": \"#fff\", \"a\": 1}".into()));
        unsayable(&mut f, Tier::User);
        assert!(f.files.is_empty() && matches!(&f.generated["x.json"], generated::Generated::Text(t) if t.contains("#fff")));
    }

    #[test]
    fn settings_the_language_cant_say_stay_a_file() {
        let mut f = Found::default();
        let odd = "{\"packages\": [{\"a\": 1}, \"b\"], \"x\": 1}";
        f.files.insert(".config/a.json".into(), Value::String(odd.into()));
        f.files.insert(".config/b.json".into(), Value::String("{\"x\": 1}".into()));
        f.files.insert(".config/c.txt".into(), Value::String("text".into()));
        unsayable(&mut f, Tier::User);
        // Whichever it can say: nothing is lost, and what's left can be merged.
        assert_eq!(f.files.len() + f.generated.len(), 3);
        assert!(f.files.contains_key(".config/b.json") && f.files.contains_key(".config/c.txt"), "{:?}", f.files);
        let name = Path::new("user.nami");
        let (text, _, _) = merge(&crate::convert::started(name, ""), &f, Tier::User, "home.nix").unwrap();
        assert!(crate::lang::read::<Value>(&text).is_ok(), "{text}");
    }

    #[test]
    fn many_edits_are_one() {
        let set = |p: &[&str], v: i64| Op::Set { path: path(p), value: v.into() };
        let add = |v: &str| Op::Add { path: path(&["services"]), value: v.into() };
        let ops = vec![set(&["files", "a"], 1), set(&["files", "b"], 2), set(&["settings", "s", "k"], 3), set(&["settings", "s", "l"], 4), set(&["env", "X"], 5), add("one"), add("two")];
        let y = |s: &str| -> Value { serde_yaml::from_str(s).unwrap() };
        let done: Vec<(String, Value)> = together(ops, &y("{ env: { Y: 1 } }")).into_iter().map(|o| match o {
            Op::Set { path, value } | Op::Add { path, value } => (path.join("."), value),
            _ => panic!(),
        }).collect();
        assert_eq!(done, [("files".into(), y("{ a: 1, b: 2 }")), ("settings".into(), y("{ s: { k: 3, l: 4 } }")), ("env.X".into(), y("5")), ("services".into(), y("[one, two]"))]);
    }

    #[test]
    fn a_persons_units_commands() {
        assert_eq!(user_specifiers("ssh-agent -D -a %t/agent").as_deref(), Some("ssh-agent -D -a ${XDG_RUNTIME_DIR}/agent"));
        assert_eq!(user_specifiers("date +%%s").as_deref(), Some("date +%s"));
        assert!(user_specifiers("%h/bin/x").is_none() && user_specifiers("x %i").is_none());
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(one_command(&v(&["a b"])), Some(Ok("a b".into())));
        assert_eq!(one_command(&v(&["a b", "c d"])), Some(Err("a b\nc d\n".into())));
        assert_eq!(one_command(&v(&["a $b", "c"])), None);
    }

    #[test]
    fn the_same_reason_is_said_once() {
        let u = |what: &str, why: &str| Unconverted { what: what.into(), why: why.into(), soft: false };
        assert_eq!(by_reason(&[u("a", "x"), u("b", "y"), u("c", "x")]), [("a, c".to_string(), "x"), ("b".to_string(), "y")]);
    }

    #[test]
    fn a_store_paths_package_only_where_it_is_used() {
        let store = |p: &str| (p.to_string(), format!("{FROM_PATH}setting"));
        let path = |p: &str| Ref::Path(format!("/nix/var/nami/profiles/default{p}"));
        let mut f = Found {
            packages: vec![store("curl"), store("jq"), store("coreutils"), store("webfs"), store("nginx"), ("jq".into(), "home.packages".into())],
            refs: BTreeMap::from([
                ("curl".into(), BTreeSet::from([Ref::Command("curl".into())])),
                ("jq".into(), BTreeSet::from([Ref::Command("jq".into())])),
                ("coreutils".into(), BTreeSet::from([Ref::Command("cat".into())])),
                ("webfs".into(), BTreeSet::from([path("/etc/mime.types")])),
                ("nginx".into(), BTreeSet::from([path("")])),
            ]),
            ..Default::default()
        };
        f.services.insert("x".into(), Value::String("curl x | cat; my-jq; /nix/var/nami/profiles/default/etc/mime.types".into()));
        only_what_is_used(&mut f);
        // jq is only another word's part, and coreutils is on every system.
        assert_eq!(f.packages.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["curl", "webfs", "jq"]);
    }

    #[test]
    fn nasty_shapes() {
        let (_, f) = read("nasty/shell.nix", None);
        // A Mac's read also has its `isDarwin` list.
        let mut want = vec!["gnumake", "hello", "cowsay", "lolcat", "python3", "python3Packages.numpy", "nodePackages.typescript"];
        if crate::index::MAC {
            want.insert(4, "darwin.apple_sdk.frameworks.Security");
        }
        assert_eq!(attrs(&f), want);
        assert!(unconverted(&f).contains(&"nixpkgs overlays"), "{:?}", f.unconverted);
        assert_eq!(f.env.get("GREETING").map(String::as_str), Some("hello, world"));
        assert_eq!(f.env.get("MULTI").map(String::as_str), Some("a b"));
        assert!(unconverted(&f).contains(&"PROJECT_ROOT"), "{:?}", f.unconverted);
    }

    #[test]
    fn catalog_renames_and_rejects() {
        let c = Catalog::new(["hello", "cowsay", "python3", "python313Packages.numpy", "python312Packages.numpy", "typescript", "gnumake", "gnome-tweaks", "vscode-fhs"]);
        assert_eq!(c.resolve("vscode.fhs").as_deref(), Some("vscode-fhs"));
        assert_eq!(c.resolve("python3Packages.numpy").as_deref(), Some("python313Packages.numpy"));
        assert_eq!(c.resolve("python3.pkgs.numpy").as_deref(), Some("python313Packages.numpy"));
        assert_eq!(c.resolve("nodePackages.typescript").as_deref(), Some("typescript"));
        assert_eq!(c.resolve("gnome.gnome-tweaks").as_deref(), Some("gnome-tweaks"));
        assert_eq!(c.resolve("rust-bin.stable.latest.default"), None);
        let (_, mut f) = read("nasty/shell.nix", None);
        check_packages(&mut f, Some(&c));
        assert_eq!(attrs(&f), ["gnumake", "hello", "cowsay", "python3", "python313Packages.numpy", "typescript"]);
        assert!(f.unconverted.iter().any(|u| u.what == "lolcat" && u.why == "not in the catalog"));
    }

    #[test]
    fn merging_keeps_comments_and_values() {
        let existing = "# my project\npackages:\n  - jq   # for scripts\nenv:\n  RUST_LOG: info  # quieter\n";
        let (_, mut f) = read("flake-utils", None);
        check_packages(&mut f, None);
        retarget(&mut f, Tier::Project, Path::new("/nowhere"));
        let (text, added, kept) = merge(existing, &f, Tier::Project, "flake.nix").unwrap();
        assert!(text.starts_with("# my project\npackages:\n  - jq   # for scripts\n"), "{text}");
        assert!(text.contains("RUST_LOG: info  # quieter"), "{text}");
        assert!(kept.iter().any(|k| k.starts_with("env RUST_LOG")), "{kept:?}");
        assert!(added.contains(&"package rustc".to_string()) && !added.contains(&"package jq".to_string()));
        assert!(text.contains("\n# Not converted from flake.nix (nami import):\n#   LD_LIBRARY_PATH: computed by Nix (`pkgs.lib.makeLibraryPath [ pkgs.openssl ]`)\n") && text.contains("#   shellHook: a line of shell"), "{text}");
        let mut parsed: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        crate::config::package_map(&mut parsed, "t").unwrap();
        let parsed: crate::project::Project = serde_yaml::from_value(parsed).unwrap();
        assert_eq!(parsed.tasks["dev"].run.as_deref(), Some("cargo watch -x run"));
        assert_eq!(parsed.develop, Some(true));
        let (again, added, _) = merge(&text, &f, Tier::Project, "flake.nix").unwrap();
        assert_eq!(again, text);
        assert!(added.is_empty());
        // Another import: its keys go above the earlier notes, its notes below them.
        let mut more = Found::default();
        more.env.insert("EXTRA".into(), "1".into());
        more.skip("something", "a reason");
        let (text, _, _) = merge(&text, &more, Tier::Project, "shell.nix").unwrap();
        let (env_at, notes_at) = (text.find("EXTRA: '1'").unwrap(), text.find("# Not converted from flake.nix").unwrap());
        assert!(env_at < notes_at && text.ends_with("\n\n# Not converted from shell.nix (nami import):\n#   something: a reason\n"), "{text}");
    }

    #[test]
    fn a_login_shell_goes_under_its_package_where_it_is() {
        let f = Found { login_shell: Some("fish".into()), ..Default::default() };
        let cases = [
            // In a group: under it there, its comment kept, not listed again.
            ("packages:\n  - nixpkgs:\n      - jq\n      - fish  # mine\n", "packages:\n  - nixpkgs:\n      - jq\n      - fish:  # mine\n          login-shell: true\n"),
            // In a group with its own setup: that stays.
            (
                "packages:\n  - nixpkgs:\n      - fish:\n          ~/.config/fish/config.fish: { source: ./home/config.fish }\n      - jq\n",
                "packages:\n  - nixpkgs:\n      - fish:\n          ~/.config/fish/config.fish: { source: ./home/config.fish }\n          login-shell: true\n      - jq\n",
            ),
            // By itself, as written.
            ("packages:\n  - nixpkgs:fish\n  - jq\n", "packages:\n  - nixpkgs:fish:\n      login-shell: true\n  - jq\n"),
            ("packages:\n  - jq\n", "packages:\n  - jq\n  - fish:\n      login-shell: true\n"),
        ];
        for (before, after) in cases {
            let (text, added, _) = merge(before, &f, Tier::User, "home.nix").unwrap();
            assert_eq!(text, after);
            assert_eq!(added, ["login-shell fish (terminals open it)"]);
            let (again, added, _) = merge(&text, &f, Tier::User, "home.nix").unwrap();
            assert!(again == text && added.is_empty(), "{again}");
        }
    }

    /// A scratch folder for a nami file, with the files it links written in it.
    fn repo_with(name: &str, f: &Found) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        write_program_files(&d.join(crate::dotfiles::HOME), &writes("", f)).unwrap();
        d
    }

    fn errors_in(text: &str, dir: &Path) -> Vec<String> {
        let diags = crate::config::check(text, crate::config::USER_FILE, dir, None);
        diags.iter().filter(|d| d.severity == crate::config::Severity::Error).map(|d| d.message.clone()).collect()
    }

    #[test]
    fn user_file_is_valid_and_lints_clean() {
        let (_, mut f) = read("home/home.nix", None);
        check_packages(&mut f, None);
        let dir = fixture("home");
        retarget(&mut f, Tier::User, &dir);
        assert_eq!(f.files[".config/nvim"]["source"], Value::String("./dotfiles/nvim".into()));
        let (text, _, _) = merge("", &f, Tier::User, "home.nix").unwrap();
        // Checked where git's files are written, with the repo's dotfiles there too.
        let repo = repo_with("home", &f);
        std::os::unix::fs::symlink(dir.join("dotfiles"), repo.join("dotfiles")).unwrap();
        let errors = errors_in(&text, &repo);
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        // git's files in home/, nothing about them in the file: git listed once, by its name.
        assert!(text.contains("  - git\n") && !text.contains("source: ./files/git") && !text.contains("home/.config/git"), "{text}");
        assert_eq!(text.matches("- git").count(), 1, "{text}");
        let config = std::fs::read_to_string(repo.join("home/.config/git/config")).unwrap();
        assert!(config.starts_with("[user]\n") && config.contains("\tname = Ada\n") && config.contains("\temail = ada@example.org\n"), "{config}");
        assert_eq!(std::fs::read_to_string(repo.join("home/.config/git/ignore")).unwrap(), ".direnv\nresult\n");
        assert!(text.contains("  ~/.vimrc: |\n    set number\n"), "{text}");
        assert!(text.contains("\nservices:\n") && text.contains("  - syncthing\n") && text.contains("  - notes-sync:\n      run: rclone bisync"), "{text}");
        std::fs::remove_dir_all(&repo).unwrap();
    }

    /// The Home Manager module from a person's issue, as written there: every option becomes
    /// its program's own file, except what Claude Code has nowhere nami can write to.
    #[test]
    fn programs_options_become_their_own_files() {
        let (kind, mut f) = read("issue2/default.nix", None);
        assert_eq!(kind, Kind::HomeManager);
        let yv = |s: &str| -> Value { serde_yaml::from_str(s).unwrap() };
        assert_eq!(unconverted(&f), ["programs.claude-code.plugins"], "{:?}", f.unconverted);
        let home = std::env::var("HOME").unwrap();
        let s = &f.package_settings;
        assert_eq!(s["go"]["env"], yv("GOPATH: ~/Developer/.go"));
        let zed = &s["zed-editor"]["settings"];
        assert_eq!(zed["auto_install_extensions"], yv("golangci-lint: true"));
        // lib.getExe pkgs.gopls: the program by its name, never a store path.
        assert_eq!(zed["lsp"]["gopls"]["binary"]["path"], Value::String("gopls".into()));
        for p in ["air", "delve", "gofumpt", "golangci-lint", "golangci-lint-langserver", "gopls", "go"] {
            assert!(attrs(&f).contains(&p), "{p}: {:?}", attrs(&f));
        }
        assert!(f.files.is_empty(), "{:?}", f.files);

        // Each program's file into home/, the program listed.
        check_packages(&mut f, None);
        let dir = fixture("issue2");
        retarget(&mut f, Tier::User, &dir);
        assert!(f.package_settings.is_empty());
        let (text, added, _) = merge("", &f, Tier::User, "default.nix").unwrap();
        let go = if crate::index::MAC { "Library/Application Support/go" } else { ".config/go" };
        for p in ["go", "zed-editor", "helix", "claude-code"] {
            assert_eq!(text.matches(&format!("  - {p}\n")).count(), 1, "{p} once: {text}");
        }
        assert!(!text.contains("settings:") && !text.contains("source:"), "no settings: keys, no source: lines: {text}");
        assert!(added.contains(&"zed-editor's ~/.config/zed/settings.json, linked from home/.config/zed/settings.json".to_string()), "{added:?}");
        assert!(text.contains("#   programs.claude-code.plugins: nami does not download Claude Code plugins"), "{text}");
        assert!(text.contains("claude: claude --plugin-dir ~/.claude/nami-plugin"), "{text}");
        let repo = repo_with("issue2", &f);
        let errors = errors_in(&text, &repo);
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        let read = |p: &str| std::fs::read_to_string(repo.join(p)).unwrap();
        // Go reads its env file as it is: your home's full path.
        assert_eq!(read(&format!("home/{go}/env")), format!("GOPATH={}/Developer/.go\n", home.trim_end_matches('/')));
        assert_eq!(read(&format!("home/{go}/telemetry/mode")), "off");
        let zed: serde_json::Value = serde_json::from_str(&read("home/.config/zed/settings.json")).unwrap();
        assert_eq!(zed["lsp"]["gopls"]["initialization_options"]["gofumpt"], serde_json::Value::Bool(true));
        assert_eq!(zed["languages"]["Go"]["language_servers"], serde_json::json!(["gopls", "golangci-lint"]));
        assert_eq!(read("home/.config/helix/languages.toml"), "[language-server.gopls.config]\ngofumpt = true\n");
        let lsp: serde_json::Value = serde_json::from_str(&read("home/.claude/nami-plugin/.lsp.json")).unwrap();
        assert_eq!(lsp, serde_json::json!({ "go": { "args": ["serve"], "command": "gopls", "extensionToLanguage": { ".go": "go" } } }));
        assert!(read("home/.claude/nami-plugin/.claude-plugin/plugin.json").contains("\"name\": \"nami\""));
        assert!(read("home/.claude/rules/go.md").ends_with("- GOPATH is `~/Developer/.go`.\n"));
        // It reads as nami reads it: the files linked from home/.
        std::fs::write(repo.join("user.nami"), &text).unwrap();
        let config = crate::config::load(&repo.join("user.nami")).unwrap();
        let files = &config.home.unwrap().files;
        assert_eq!(files[".config/zed/settings.json"], yv("source: ./home/.config/zed/settings.json"));
        // Again, into the same folder: nothing new, nothing written twice.
        let (_, mut f) = super::tests::read("issue2/default.nix", None);
        check_packages(&mut f, None);
        retarget(&mut f, Tier::User, &repo);
        let (again, added, _) = merge(&text, &f, Tier::User, "default.nix").unwrap();
        assert_eq!(again, text);
        assert!(added.is_empty() && writes(&text, &f).is_empty(), "{added:?}");
        std::fs::remove_dir_all(&repo).unwrap();
    }

    /// Each program the package files know, as its own file in its own format.
    #[test]
    fn each_programs_file_in_its_own_format() {
        let (_, mut f) = read("programs/default.nix", None);
        check_packages(&mut f, None);
        let dir = fixture("programs");
        retarget(&mut f, Tier::User, &dir);
        assert!(f.unconverted.is_empty(), "{:?}", f.unconverted);
        let (text, _, _) = merge("", &f, Tier::User, "default.nix").unwrap();
        assert!(!text.contains("source:"), "{text}");
        let repo = repo_with("programs", &f);
        let mut written = crate::dotfiles::files_in(&repo.join("home"));
        written.sort();
        assert_eq!(
            written,
            [
                ".claude/CLAUDE.md",
                ".claude/rules/go.md",
                ".claude/rules/review.md",
                ".claude/settings.json",
                ".config/git/config",
                ".config/git/ignore",
                ".config/helix/config.toml",
                ".config/helix/languages.toml",
                ".config/zed/keymap.json",
                ".config/zed/settings.json",
            ]
        );
        let errors = errors_in(&text, &repo);
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        let read = |p: &str| std::fs::read_to_string(repo.join(p)).unwrap();
        assert_eq!(read("home/.config/zed/settings.json"), "{\n  \"vim_mode\": true\n}\n");
        let keymap: serde_json::Value = serde_json::from_str(&read("home/.config/zed/keymap.json")).unwrap();
        assert_eq!(keymap, serde_json::json!([{ "context": "Workspace", "bindings": { "ctrl-shift-t": "workspace::NewTerminal" } }]));
        assert_eq!(read("home/.config/helix/config.toml"), "theme = \"onedark\"\n\n[editor]\nline-number = \"relative\"\n");
        assert!(read("home/.config/git/config").contains("[init]\n\tdefaultBranch = main\n"));
        assert_eq!(read("home/.config/git/ignore"), ".direnv\n");
        assert_eq!(read("home/.claude/settings.json"), "{\n  \"includeCoAuthoredBy\": false\n}\n");
        // A file the module names is copied as it is.
        assert_eq!(read("home/.claude/CLAUDE.md"), "Answer in British English.\n");
        assert_eq!(read("home/.claude/rules/review.md"), "- Read the diff twice.\n");
        assert_eq!(read("home/.claude/rules/go.md"), "- Use gofumpt.\n");
        std::fs::remove_dir_all(&repo).unwrap();
    }

    /// A setup from before keeps its settings under the package: import adds no file for them.
    #[test]
    fn settings_already_under_a_package_stay() {
        let (_, mut f) = read("programs/default.nix", None);
        retarget(&mut f, Tier::User, &fixture("programs"));
        let before = "packages:\n  - zed-editor:\n      settings:\n        vim_mode: false\n";
        let (text, _, kept) = merge(before, &f, Tier::User, "default.nix").unwrap();
        assert!(text.starts_with("packages:\n  - zed-editor:\n      settings:\n        vim_mode: false\n") && !text.contains("source:"), "{text}");
        assert!(kept.contains(&"zed-editor's settings: kept as the file gives it".to_string()), "{kept:?}");
        let w = writes(before, &f);
        assert!(!w.iter().any(|(r, _)| r == ".config/zed/settings.json") && w.iter().any(|(r, _)| r == ".config/zed/keymap.json"), "{:?}", w.iter().map(|(r, _)| r).collect::<Vec<_>>());
    }

    #[test]
    fn system_file_takes_only_packages() {
        let (_, mut f) = read("home/home.nix", None);
        retarget(&mut f, Tier::System, Path::new("/etc/nami"));
        assert!(f.env.is_empty() && f.files.is_empty() && f.aliases.is_empty() && f.settings.is_empty() && f.services.is_empty());
        assert!(f.unconverted.iter().any(|u| u.what == "env EDITOR" && u.why.contains("--to user")));
        assert!(f.unconverted.iter().any(|u| u.what == "service syncthing" && u.why.contains("--to user")));
    }
}
