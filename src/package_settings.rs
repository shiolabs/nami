//! A program's own settings, from a few lines under its package.
//!
//! A package file says which config files its program reads (`settings-files:`): where each
//! is, its format, and optionally defaults, where the person's settings go inside it, and
//! the kinds of values it takes. A person then writes the settings under the package:
//!
//! ```yaml
//! packages:
//!   - zed-editor:
//!       settings:              # the file the package names `settings`
//!         vim_mode: true
//! ```
//!
//! nami renders the file (the package's defaults, then the person's values over them) and
//! writes it as a `files:` entry: managed, undoable, with the same rules as the rest.
//!
//! The same package file can say how `nami import` reads a Home Manager module's options
//! into those settings (`import:`), so a mapping is a file anyone can add or change.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, ensure, Result};
use serde_yaml::{Mapping, Value};

/// Where `packages:` puts what's under each package that is its settings, until
/// [`expand`] turns them into files. Never written in a file.
pub const KEY: &str = "package-settings";

/// The package file's keys this module reads; they're neither build nor setup.
pub const DECLARE: &str = "settings-files";
pub const IMPORT: &str = "import";

/// What's under a package already means something else: never a setting's name.
const RESERVED: &[&str] = &["version", "with", "key", "replace", "service", "services", "login-shell"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Json,
    Toml,
    Yaml,
    Ini,
    Gitconfig,
    Env,
    Lines,
}

impl Format {
    pub const NAMES: &[&str] = &["json", "toml", "yaml", "ini", "gitconfig", "env", "lines"];

    fn parse(s: &str) -> Option<Format> {
        Some(match s {
            "json" => Format::Json,
            "toml" => Format::Toml,
            "yaml" | "yml" => Format::Yaml,
            "ini" => Format::Ini,
            "gitconfig" => Format::Gitconfig,
            "env" => Format::Env,
            "lines" => Format::Lines,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Toml => "toml",
            Format::Yaml => "yaml",
            Format::Ini => "ini",
            Format::Gitconfig => "gitconfig",
            Format::Env => "env",
            Format::Lines => "lines",
        }
    }

    /// Whether settings are a map (else text, or a list of lines).
    fn structured(self) -> bool {
        !matches!(self, Format::Lines)
    }

    /// The format a `files:` entry of this name is written in by its name alone, so the
    /// settings can stay settings there (and an app's own edits to a mutable one merge).
    fn by_name(path: &str) -> Option<Format> {
        let name = path.rsplit('/').next().unwrap_or(path);
        if name == ".gitconfig" || name == "gitconfig" || path.ends_with("git/config") {
            return Some(Format::Gitconfig);
        }
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
        match ext.as_str() {
            "json" => Some(Format::Json),
            "toml" => Some(Format::Toml),
            "yaml" | "yml" => Some(Format::Yaml),
            "ini" => Some(Format::Ini),
            _ => None,
        }
    }
}

/// The kind of value a setting takes, for `nami check`.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Bool,
    List,
    Map,
    OneOf(Vec<String>),
}

impl Kind {
    fn parse(v: &Value) -> Option<Kind> {
        Some(match v {
            Value::String(s) => match s.as_str() {
                "text" => Kind::Text,
                "number" => Kind::Number,
                "true/false" | "bool" => Kind::Bool,
                "list" => Kind::List,
                "map" => Kind::Map,
                _ => return None,
            },
            Value::Sequence(l) => Kind::OneOf(l.iter().map(|x| crate::yaml_text::scalar_text(x)).collect::<Option<_>>()?),
            _ => return None,
        })
    }

    fn fits(&self, v: &Value) -> bool {
        match (self, v) {
            (Kind::Text, Value::String(_)) | (Kind::Number, Value::Number(_)) | (Kind::Bool, Value::Bool(_)) | (Kind::List, Value::Sequence(_)) | (Kind::Map, Value::Mapping(_)) => true,
            (Kind::OneOf(l), v) => crate::yaml_text::scalar_text(v).is_some_and(|s| l.contains(&s)),
            (_, Value::Tagged(t)) => self.fits(&t.value),
            _ => false,
        }
    }

    fn said(&self) -> String {
        match self {
            Kind::Text => "text".into(),
            Kind::Number => "a number".into(),
            Kind::Bool => "true or false".into(),
            Kind::List => "a list".into(),
            Kind::Map => "a map".into(),
            Kind::OneOf(l) => format!("one of {}", l.join(", ")),
        }
    }
}

/// One config file a package's program reads.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsFile {
    /// The name a person writes under the package.
    pub name: String,
    /// `~/...` (a person's) or `/etc/...` (the computer's), for this kind of computer. A `*`
    /// in its last part makes one file per key of the person's settings.
    pub path: String,
    pub format: Format,
    pub defaults: Option<Value>,
    /// Where in the file the person's settings go.
    pub at: Vec<String>,
    /// Kept writable, for a program that saves to it itself.
    pub mutable: bool,
    /// The kind of the whole value, and of keys in it (dotted paths).
    pub kind: Option<Kind>,
    pub keys: BTreeMap<String, Kind>,
}

/// Where one Home Manager option goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub setting: String,
    pub at: Vec<String>,
    /// A list whose items each become a key set to true (`[a, b]` is `{a: true, b: true}`).
    pub each: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Import {
    /// The module's options' place: `programs.zed-editor`.
    pub home_manager: Option<String>,
    /// Option (a dotted path under the module) -> setting.
    pub options: Vec<(String, Target)>,
    /// Options nami knows it can't bring, and why.
    pub skip: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Declared {
    pub package: String,
    pub files: Vec<SettingsFile>,
    pub import: Import,
}

impl Declared {
    pub fn file(&self, name: &str) -> Option<&SettingsFile> {
        self.files.iter().find(|f| f.name == name)
    }
}

fn key_path(v: Option<&Value>, what: &str) -> Result<Vec<String>> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(s.split('.').map(String::from).collect()),
        Some(Value::Sequence(l)) => l.iter().map(|k| crate::yaml_text::scalar_text(k).ok_or_else(|| anyhow!("{what}: a key path, like editor.font or [editor, font]"))).collect(),
        Some(_) => bail!("{what}: a key path, like editor.font or [editor, font]"),
    }
}

fn valid_name(n: &str) -> bool {
    n.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !RESERVED.contains(&n)
}

/// The path for this kind of computer: one path, or `{ linux: ..., mac: ... }`.
fn path_here(v: &Value, what: &str) -> Result<Option<String>> {
    let path = match v {
        Value::String(s) => Some(s.clone()),
        Value::Mapping(m) => {
            for k in m.keys() {
                ensure!(matches!(k.as_str(), Some("linux" | "mac")), "{what}: path: one path, or `linux:` and `mac:` each with its own");
            }
            m.get(if crate::index::MAC { "mac" } else { "linux" }).map(|p| p.as_str().map(String::from).ok_or_else(|| anyhow!("{what}: path: a path"))).transpose()?
        }
        _ => bail!("{what}: path: a path, like ~/.config/app/settings.json"),
    };
    if let Some(p) = &path {
        let rest = p.strip_prefix("~/").or_else(|| p.strip_prefix("/etc/"));
        ensure!(rest.is_some_and(|r| !r.is_empty()), "{what}: path: {p}: a file in a person's home (~/...) or the computer's /etc (/etc/...)");
        let rest = rest.unwrap();
        for part in rest.split('/') {
            ensure!(!part.is_empty() && part != "." && part != "..", "{what}: path: {p}: no '..', '.' or empty parts");
        }
        let (dir, last) = rest.rsplit_once('/').unwrap_or(("", rest));
        ensure!(!dir.contains('*') && last.matches('*').count() <= 1, "{what}: path: {p}: a `*` goes once, in the file's name (one file per key)");
    }
    Ok(path)
}

/// A package file's `settings-files:` and `import:`, as declared. None: it declares none.
pub fn declared(text: &str, package: &str) -> Result<Option<Declared>> {
    let v: Value = crate::yaml_text::from_str(text)?;
    declared_in(&v, package)
}

fn declared_in(v: &Value, package: &str) -> Result<Option<Declared>> {
    let Some(decl) = v.get(DECLARE) else {
        ensure!(v.get(IMPORT).is_none(), "{IMPORT}: says where a module's options go among the package's settings: it needs {DECLARE}: too");
        return Ok(None);
    };
    let decl = decl.as_mapping().ok_or_else(|| anyhow!("{DECLARE}: a map: each setting's name, with its file under it (path:, format:)"))?;
    let mut files = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    for (k, spec) in decl {
        let name = k.as_str().filter(|n| valid_name(n)).ok_or_else(|| {
            anyhow!("{DECLARE}: {}: a setting's name is a plain word, like settings or keymap (not {})", crate::secrets::key_text(k), RESERVED.join(", "))
        })?;
        let what = format!("{DECLARE}: {name}");
        let m = spec.as_mapping().ok_or_else(|| anyhow!("{what}: its file: path: and format:"))?;
        for key in m.keys() {
            let key = key.as_str().unwrap_or_default();
            ensure!(["path", "format", "defaults", "at", "mutable", "type", "keys"].contains(&key), "{what}: {key}: isn't one of path, format, defaults, at, mutable, type, keys");
        }
        let format = m.get("format").and_then(Value::as_str).ok_or_else(|| anyhow!("{what}: format: one of {}", Format::NAMES.join(", ")))?;
        let format = Format::parse(format).ok_or_else(|| anyhow!("{what}: format: {format}: one of {}", Format::NAMES.join(", ")))?;
        let Some(path) = path_here(m.get("path").ok_or_else(|| anyhow!("{what}: path: where the program reads it"))?, &what)? else { continue };
        ensure!(!paths.contains(&path), "{what}: {path} is another setting's file too");
        paths.push(path.clone());
        let at = key_path(m.get("at"), &format!("{what}: at"))?;
        ensure!(at.is_empty() || format.structured(), "{what}: at: is for settings in a map; a {} file is its text", format.name());
        let defaults = m.get("defaults").cloned();
        if let Some(d) = &defaults {
            ensure!(!format.structured() || d.is_mapping(), "{what}: defaults: a map of settings");
            ensure!(!path.contains('*'), "{what}: defaults: a file per key has none");
        }
        let kind = m.get("type").map(|t| Kind::parse(t).ok_or_else(|| anyhow!("{what}: type: text, number, true/false, list, map, or a list of the values it takes"))).transpose()?;
        let mut keys = BTreeMap::new();
        if let Some(ks) = m.get("keys") {
            for (kk, t) in ks.as_mapping().ok_or_else(|| anyhow!("{what}: keys: each key (a dotted path) with its type"))? {
                let kk = crate::yaml_text::scalar_text(kk).ok_or_else(|| anyhow!("{what}: keys: each is a key, like vim_mode or editor.font"))?;
                let t = Kind::parse(t).ok_or_else(|| anyhow!("{what}: keys: {kk}: text, number, true/false, list, map, or a list of the values it takes"))?;
                keys.insert(kk, t);
            }
        }
        let mutable = match m.get("mutable") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => bail!("{what}: mutable: true or false"),
        };
        files.push(SettingsFile { name: name.to_string(), path, format, defaults, at, mutable, kind, keys });
    }
    let import = match v.get(IMPORT) {
        None => Import::default(),
        Some(i) => import_of(i, &files)?,
    };
    Ok(Some(Declared { package: package.to_string(), files, import }))
}

fn import_of(v: &Value, files: &[SettingsFile]) -> Result<Import> {
    let m = v.as_mapping().ok_or_else(|| anyhow!("{IMPORT}: home-manager: (the module, like programs.zed-editor) and options:"))?;
    let mut out = Import::default();
    for (k, val) in m {
        match k.as_str() {
            Some("home-manager") => {
                let p = val.as_str().filter(|p| p.starts_with("programs.") && p.len() > 9 && !p[9..].contains('.')).ok_or_else(|| anyhow!("{IMPORT}: home-manager: the module's options, like programs.zed-editor"))?;
                out.home_manager = Some(p.to_string());
            }
            Some("options") => {
                for (opt, t) in val.as_mapping().ok_or_else(|| anyhow!("{IMPORT}: options: each module option with the setting it goes to"))? {
                    let opt = opt.as_str().ok_or_else(|| anyhow!("{IMPORT}: options: each is an option, like userSettings"))?.to_string();
                    let what = format!("{IMPORT}: options: {opt}");
                    let target = match t {
                        Value::String(s) => Target { setting: s.clone(), at: Vec::new(), each: false },
                        Value::Mapping(tm) => {
                            for key in tm.keys() {
                                ensure!(matches!(key.as_str(), Some("to" | "at" | "each")), "{what}: to:, at: and each: (true: a list's items each become a key set to true)");
                            }
                            Target {
                                setting: tm.get("to").and_then(Value::as_str).ok_or_else(|| anyhow!("{what}: to: the setting it goes to"))?.to_string(),
                                at: key_path(tm.get("at"), &format!("{what}: at"))?,
                                each: tm.get("each").and_then(Value::as_bool).unwrap_or(false),
                            }
                        }
                        _ => bail!("{what}: the setting it goes to, or {{ to:, at: }}"),
                    };
                    // A file this computer doesn't have (a Mac's only) is fine: nothing to import into.
                    if let Some(f) = files.iter().find(|f| f.name == target.setting) {
                        ensure!(target.at.is_empty() || f.format.structured(), "{what}: at: {} is a {} file", f.name, f.format.name());
                    }
                    out.options.push((opt, target));
                }
            }
            Some("not-converted") => {
                for (opt, why) in val.as_mapping().ok_or_else(|| anyhow!("{IMPORT}: not-converted: each option with why nami can't bring it"))? {
                    let opt = opt.as_str().ok_or_else(|| anyhow!("{IMPORT}: not-converted: each is an option"))?;
                    let why = why.as_str().ok_or_else(|| anyhow!("{IMPORT}: not-converted: {opt}: why, in a sentence"))?;
                    out.skip.push((opt.to_string(), why.to_string()));
                }
            }
            _ => bail!("{IMPORT}: {}: isn't one of home-manager, options, not-converted", crate::secrets::key_text(k)),
        }
    }
    ensure!(out.home_manager.is_some() || (out.options.is_empty() && out.skip.is_empty()), "{IMPORT}: home-manager: which module's options these are, like programs.zed-editor");
    Ok(out)
}

/// nami's own package files with settings (examples/packages/<name>/).
pub fn builtins() -> Vec<Declared> {
    static ALL: std::sync::OnceLock<Vec<Declared>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        crate::new::example_packages()
            .into_iter()
            .filter_map(|(name, text)| {
                let v: Value = crate::yaml_text::from_str(text).ok()?;
                v.get(DECLARE)?;
                let package = program_name(&v).unwrap_or(name);
                declared_in(&v, &package).ok().flatten()
            })
            .collect()
    })
    .clone()
}

/// The catalog's program a package file is: what `extends:` names, else its `name:`.
fn program_name(v: &Value) -> Option<String> {
    let p = v.get("extends").or_else(|| v.get("name"))?.as_str()?;
    Some(crate::index::split_version(p.trim()).0.to_string())
}

/// The package whose module is `programs.<name>`, among nami's own.
pub fn for_module(module: &str) -> Option<Declared> {
    builtins().into_iter().find(|d| d.import.home_manager.as_deref() == Some(module))
}

thread_local! {
    /// Package folders read while loading a file: name in `packages:` -> its package file.
    static READ: std::cell::RefCell<BTreeMap<String, (String, String)>> = Default::default();
}

/// A package folder's file, as merge.rs reads it, by the names it may be listed by.
pub fn remember(names: &[&str], package: &str, text: &str) {
    if !text.contains(DECLARE) {
        return;
    }
    READ.with(|r| {
        let mut r = r.borrow_mut();
        for n in names {
            r.insert(n.to_string(), (package.to_string(), text.to_string()));
        }
    });
}

/// What `entry` (as listed in `packages:`) declares: its folder's package file, the nearest
/// packages/ folder's of its name, else nami's own.
pub fn lookup(entry: &str, base: &Path) -> Result<Option<Declared>> {
    let plain = crate::index::split_version(entry).0;
    if let Some((package, text)) = READ.with(|r| {
        let r = r.borrow();
        r.get(entry).or_else(|| r.get(plain)).cloned()
    }) {
        return declared(&text, &package);
    }
    let dir = if crate::build::Builder::is_recipe(entry) {
        Some(base.join(entry))
    } else if crate::config::is_plain_entry(entry) {
        crate::config::packages_dir(base).map(|d| d.join(plain))
    } else {
        None
    };
    if let Some(dir) = dir
        && let Ok(text) = std::fs::read_to_string(crate::oldnames::find_in(&dir, crate::build::RECIPE_FILE))
    {
        let v: Value = crate::yaml_text::from_str(&text)?;
        let package = program_name(&v).unwrap_or_else(|| crate::config::entry_name(entry).to_string());
        if v.get(DECLARE).is_some() {
            return declared_in(&v, &package);
        }
    }
    Ok(builtins().into_iter().find(|d| d.package == plain))
}

/// `a.b` inside `v`, made as needed.
fn at_path(v: Value, at: &[String]) -> Value {
    at.iter().rev().fold(v, |inner, k| Value::Mapping(Mapping::from_iter([(Value::String(k.clone()), inner)])))
}

/// `over` on `under`: maps key by key, keeping `under`'s order; anything else is `over`'s.
pub fn merge(under: Value, over: Value) -> Value {
    match (under, over) {
        (Value::Mapping(mut a), Value::Mapping(b)) => {
            for (k, v) in b {
                match a.get_mut(&k) {
                    // In its place: the order stays the defaults'.
                    Some(old) => *old = merge(std::mem::take(old), v),
                    None => {
                        a.insert(k, v);
                    }
                }
            }
            Value::Mapping(a)
        }
        (_, over) => over,
    }
}

fn lookup_key<'v>(v: &'v Value, dotted: &str) -> Option<&'v Value> {
    dotted.split('.').try_fold(v, |v, k| v.get(k))
}

/// The person's settings checked against the kinds the package says.
fn check_kinds(f: &SettingsFile, value: &Value, what: &str) -> Result<()> {
    if let Some(k) = &f.kind {
        ensure!(k.fits(value), "{what}: {} is {}", show(value), k.said());
    }
    for (key, k) in &f.keys {
        if let Some(v) = lookup_key(value, key) {
            ensure!(k.fits(v), "{what}: {key}: {} is {}, not {}", show(v), k.said(), kind_word(v));
        }
    }
    Ok(())
}

fn kind_word(v: &Value) -> &'static str {
    match v {
        Value::String(_) => "text",
        Value::Number(_) => "a number",
        Value::Bool(_) => "true or false",
        Value::Sequence(_) => "a list",
        Value::Mapping(_) => "a map",
        Value::Null => "empty",
        Value::Tagged(_) => "tagged",
    }
}

fn show(v: &Value) -> String {
    crate::yaml_text::scalar_text(v).map(|s| format!("{s:?}")).unwrap_or_else(|| format!("this {}", kind_word(v).trim_start_matches("a ")))
}

/// The file's text: `value` in `format`.
pub fn render(format: Format, value: &Value) -> Result<String> {
    let as_name = |n: &str| crate::home::render(n, value);
    match format {
        Format::Json => as_name("settings.json"),
        Format::Toml => as_name("settings.toml"),
        Format::Yaml => as_name("settings.yaml"),
        Format::Ini => as_name("settings.ini"),
        Format::Gitconfig => as_name("gitconfig"),
        // As `go env -w` writes it: KEY=value, nothing quoted.
        Format::Env => {
            let m = value.as_mapping().ok_or_else(|| anyhow!("env settings are a map, NAME: value"))?;
            let mut out = String::new();
            for (k, v) in m {
                let k = crate::yaml_text::scalar_text(k).filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).ok_or_else(|| anyhow!("{}: a variable's name is letters, digits and _", crate::secrets::key_text(k)))?;
                let v = crate::yaml_text::scalar_text(v).ok_or_else(|| anyhow!("{k}: a plain value (text, a number or true/false)"))?;
                ensure!(!v.contains('\n'), "{k}: one line");
                out += &format!("{k}={}\n", home_path(&v));
            }
            Ok(out)
        }
        Format::Lines => match value {
            Value::String(s) => Ok(s.clone()),
            Value::Sequence(l) => {
                let lines: Option<Vec<String>> = l.iter().map(crate::yaml_text::scalar_text).collect();
                Ok(lines.ok_or_else(|| anyhow!("a list of lines, each plain text"))?.iter().map(|l| format!("{l}\n")).collect())
            }
            v => crate::yaml_text::scalar_text(v).ok_or_else(|| anyhow!("text, or a list of lines")),
        },
    }
}

/// `~/x` as the full path: an env file's values are read as they are.
fn home_path(v: &str) -> String {
    match (v.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if !home.is_empty() => format!("{}/{rest}", home.trim_end_matches('/')),
        _ => v.to_string(),
    }
}

/// The `files:` entries one setting makes: path -> what `files:` takes.
pub fn files_for(f: &SettingsFile, value: &Value, what: &str) -> Result<Vec<(String, Value)>> {
    if let Some((head, tail)) = f.path.split_once('*') {
        let m = value.as_mapping().ok_or_else(|| anyhow!("{what}: a map: each name with its text (one file each, {})", f.path))?;
        let mut out = Vec::new();
        for (k, v) in m {
            let n = crate::yaml_text::scalar_text(k).filter(|n| !n.is_empty() && !n.starts_with('.') && !n.contains(['/', '\\', '*'])).ok_or_else(|| anyhow!("{what}: {}: a plain file name", crate::secrets::key_text(k)))?;
            let one = SettingsFile { path: format!("{head}{n}{tail}"), ..f.clone() };
            out.extend(files_for(&one, v, &format!("{what}: {n}"))?);
        }
        return Ok(out);
    }
    // A file of the person's own, copied as it is.
    if let Value::Mapping(m) = value
        && m.len() == 1
        && m.contains_key("source")
    {
        return Ok(vec![(f.path.clone(), value.clone())]);
    }
    check_kinds(f, value, what)?;
    let mine = at_path(value.clone(), &f.at);
    let whole = match &f.defaults {
        Some(d) => merge(d.clone(), mine),
        None => mine,
    };
    let content = if Format::by_name(&f.path) == Some(f.format) {
        render(f.format, &whole).map_err(|e| anyhow!("{what}: {e:#}"))?;
        whole
    } else {
        Value::String(render(f.format, &whole).map_err(|e| anyhow!("{what}: {e:#}"))?)
    };
    let content = if f.mutable { Value::Mapping(Mapping::from_iter([("content".into(), content), ("mutable".into(), Value::Bool(true))])) } else { content };
    Ok(vec![(f.path.clone(), content)])
}

/// The files one setting makes, each its path in a person's home (no `~/`) and its text in
/// the program's own format: what `nami import` writes into a config repo. A file it names
/// (`{ source: ... }`) is read from `base`.
pub fn file_texts(f: &SettingsFile, value: &Value, what: &str, base: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for (path, content) in files_for(f, value, what)? {
        let rel = path.strip_prefix("~/").ok_or_else(|| anyhow!("{what}: {path} isn't in a person's home"))?.to_string();
        let content = match content {
            Value::Mapping(m) if m.contains_key("mutable") && m.contains_key("content") => m["content"].clone(),
            c => c,
        };
        let text = match &content {
            Value::Mapping(m) if m.len() == 1 && m.contains_key("source") => {
                let src = m["source"].as_str().ok_or_else(|| anyhow!("{what}: source: a path"))?;
                std::fs::read(base.join(src)).map_err(|e| anyhow!("{what}: can't read {src}: {e}"))?
            }
            Value::String(s) => s.clone().into_bytes(),
            v => render(f.format, v).map_err(|e| anyhow!("{what}: {e:#}"))?.into_bytes(),
        };
        out.push((rel, text));
    }
    Ok(out)
}

/// The settings under each package in `value` (see [`KEY`]) as `files:` entries. `name` is
/// the file's, for what's said; `base` its folder, to find package folders.
pub fn expand(value: &mut Value, name: &str, base: &Path) -> Result<()> {
    let Some(m) = value.as_mapping_mut() else { return Ok(()) };
    let Some(all) = m.remove(KEY) else { return Ok(()) };
    let Value::Mapping(all) = all else { bail!("{name}: {KEY}: isn't a key: a program's settings go under its package") };
    let person = crate::config::Scope::of(name, &Value::Mapping(m.clone())) == crate::config::Scope::User;
    let mut made: Vec<(String, Value, String)> = Vec::new();
    for (pkg, settings) in all {
        let pkg = pkg.as_str().unwrap_or_default().to_string();
        let shown = crate::config::entry_name(&pkg).to_string();
        let Value::Mapping(settings) = settings else { continue };
        let decl = lookup(&pkg, base).map_err(|e| anyhow!("{name}: packages: {shown}: its package file: {e:#}"))?;
        for (k, v) in settings {
            let key = k.as_str().unwrap_or_default();
            let what = format!("{name}: packages: {shown}: {key}");
            let Some(decl) = &decl else {
                bail!("{what}: under a package go its files (~/... or /etc/...), its desktop settings (by schema, like org.gnome.TextEditor), login-shell:, version:, replace: or a Python's with:");
            };
            let Some(f) = decl.file(key) else {
                let names: Vec<&str> = decl.files.iter().map(|f| f.name.as_str()).collect();
                bail!("{what}: isn't one of {shown}'s settings ({})", if names.is_empty() { "it has none on this computer".to_string() } else { names.join(", ") });
            };
            if person {
                ensure!(f.path.starts_with("~/"), "{what}: writes {}, the computer's: give it in system.nami.yaml", f.path);
            } else {
                ensure!(f.path.starts_with('/'), "{what}: writes {}, in a person's home: give it in their user.nami.yaml", f.path);
            }
            for (path, content) in files_for(f, &v, &what)? {
                made.push((path, content, what.clone()));
            }
        }
    }
    let files = m.entry("files".into()).or_insert_with(|| Value::Mapping(Mapping::new()));
    let files = files.as_mapping_mut().ok_or_else(|| anyhow!("{name}: files: should be a map"))?;
    for (path, content, what) in made {
        let k = Value::String(path.clone());
        ensure!(!files.contains_key(&k), "{what}: {path} is in files: too; give it in one place");
        files.insert(k, content);
    }
    if files.is_empty() {
        m.remove("files");
    }
    Ok(())
}

/// What a package file's settings write, for its effects: path and format each.
pub fn effects(text: &str) -> Vec<(String, &'static str)> {
    let Ok(v) = crate::yaml_text::from_str(text) else { return Vec::new() };
    match declared_in(&v, "") {
        Ok(Some(d)) => d.files.iter().map(|f| (f.path.clone(), f.format.name())).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(s: &str) -> Value {
        serde_yaml::from_str(s).unwrap()
    }

    const ZED: &str = "extends: zed-editor\nsettings-files:\n  settings:\n    path: ~/.config/zed/settings.json\n    format: json\n    defaults: { telemetry: { metrics: false }, theme: One Dark }\n    keys: { vim_mode: true/false, auto_install_extensions: map }\n";

    fn decl(text: &str) -> Declared {
        declared(text, "pkg").unwrap().unwrap()
    }

    #[test]
    fn renders_each_format() {
        let v = y("a: 1\nsection: { key: v }");
        assert_eq!(render(Format::Json, &v).unwrap(), "{\n  \"a\": 1,\n  \"section\": {\n    \"key\": \"v\"\n  }\n}\n");
        assert_eq!(render(Format::Toml, &v).unwrap(), "a = 1\n\n[section]\nkey = \"v\"\n");
        assert_eq!(render(Format::Yaml, &v).unwrap(), "a: 1\nsection:\n  key: v\n");
        assert_eq!(render(Format::Ini, &v).unwrap(), "a = 1\n[section]\nkey = v\n");
        assert_eq!(render(Format::Gitconfig, &y("remote: { origin: { url: x } }")).unwrap(), "[remote \"origin\"]\n\turl = x\n");
        assert_eq!(render(Format::Env, &y("GOPATH: /x/go\nGOFLAGS: -mod=mod -trimpath")).unwrap(), "GOPATH=/x/go\nGOFLAGS=-mod=mod -trimpath\n");
        assert!(render(Format::Env, &y("A: \"two\\nlines\"")).is_err());
        assert_eq!(render(Format::Lines, &y("off")).unwrap(), "off");
        assert_eq!(render(Format::Lines, &y("[a, b]")).unwrap(), "a\nb\n");
    }

    #[test]
    fn an_env_file_gets_the_full_home_path() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(render(Format::Env, &y("GOPATH: ~/Developer/.go")).unwrap(), format!("GOPATH={}/Developer/.go\n", home.trim_end_matches('/')));
    }

    #[test]
    fn the_persons_settings_go_over_the_defaults() {
        let d = decl(ZED);
        let f = d.file("settings").unwrap();
        let out = files_for(f, &y("theme: Ayu\ntelemetry: { diagnostics: false }\nvim_mode: true"), "x").unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "~/.config/zed/settings.json");
        // The defaults' keys first, in their order; the person's values win; maps merge.
        assert_eq!(serde_json::to_string(&out[0].1).unwrap(), r#"{"telemetry":{"metrics":false,"diagnostics":false},"theme":"Ayu","vim_mode":true}"#);
        // The same settings always give the same file.
        assert_eq!(files_for(f, &y("vim_mode: true\ntheme: Ayu\ntelemetry: { diagnostics: false }"), "x").unwrap(), out);
    }

    #[test]
    fn at_puts_them_inside_the_file() {
        let d = decl("settings-files:\n  langs:\n    path: ~/.config/x/conf.toml\n    format: toml\n    at: [tool, languages]\n");
        let out = files_for(d.file("langs").unwrap(), &y("go: { indent: 4 }"), "x").unwrap();
        assert_eq!(out[0].1, y("tool: { languages: { go: { indent: 4 } } }"));
    }

    #[test]
    fn a_format_the_name_doesnt_say_is_written_as_text() {
        let d = decl("settings-files:\n  env:\n    path: { linux: ~/.config/go/env, mac: \"~/Library/Application Support/go/env\" }\n    format: env\n  telemetry:\n    path: ~/.config/go/telemetry/mode\n    format: lines\n    type: [on, off, local]\n");
        let env = files_for(d.file("env").unwrap(), &y("GOPATH: /src/go"), "x").unwrap();
        let want = if crate::index::MAC { "~/Library/Application Support/go/env" } else { "~/.config/go/env" };
        assert_eq!(env, vec![(want.to_string(), Value::String("GOPATH=/src/go\n".into()))]);
        assert_eq!(files_for(d.file("telemetry").unwrap(), &y("off"), "x").unwrap()[0].1, Value::String("off".into()));
        let e = files_for(d.file("telemetry").unwrap(), &y("maybe"), "go: telemetry").unwrap_err().to_string();
        assert_eq!(e, "go: telemetry: \"maybe\" is one of on, off, local");
    }

    #[test]
    fn a_star_makes_a_file_per_key() {
        let d = decl("settings-files:\n  rules:\n    path: ~/.claude/rules/*.md\n    format: lines\n");
        let out = files_for(d.file("rules").unwrap(), &y("go: \"- gofumpt\\n\"\nown: { source: ./rules/own.md }"), "x").unwrap();
        assert_eq!(out, vec![("~/.claude/rules/go.md".to_string(), Value::String("- gofumpt\n".into())), ("~/.claude/rules/own.md".to_string(), y("source: ./rules/own.md"))]);
        assert!(files_for(d.file("rules").unwrap(), &y("../x: hi"), "x").is_err());
    }

    #[test]
    fn mutable_files_stay_writable() {
        let d = decl("settings-files:\n  settings:\n    path: ~/.claude/settings.json\n    format: json\n    mutable: true\n");
        let out = files_for(d.file("settings").unwrap(), &y("model: opus"), "x").unwrap();
        assert_eq!(out[0].1, y("content: { model: opus }\nmutable: true"));
    }

    #[test]
    fn settings_files_are_said_before_install() {
        let lines: Vec<String> = crate::effects::of_text(ZED, crate::effects::Scope::User, false).iter().map(crate::effects::line).collect();
        assert_eq!(lines, ["its settings file: ~/.config/zed/settings.json (json)"]);
    }

    #[test]
    fn kinds_are_checked() {
        let d = decl(ZED);
        let e = files_for(d.file("settings").unwrap(), &y("vim_mode: yes please"), "zed-editor: settings").unwrap_err().to_string();
        assert_eq!(e, "zed-editor: settings: vim_mode: \"yes please\" is true or false, not text");
        assert!(files_for(d.file("settings").unwrap(), &y("auto_install_extensions: [a]"), "x").is_err());
    }

    #[test]
    fn declarations_are_checked() {
        let bad = |t: &str| declared(t, "p").unwrap_err().to_string();
        assert!(bad("settings-files:\n  s: { path: ~/.x.json, format: xml }").contains("one of json, toml"), "{}", bad("settings-files:\n  s: { path: ~/.x.json, format: xml }"));
        assert!(bad("settings-files:\n  s: { path: /home/ada/x.json, format: json }").contains("a file in a person's home"));
        assert!(bad("settings-files:\n  s: { path: ~/../x.json, format: json }").contains("no '..'"));
        assert!(bad("settings-files:\n  version: { path: ~/x.json, format: json }").contains("plain word"));
        assert!(bad("settings-files:\n  a: { path: ~/x.json, format: json }\n  b: { path: ~/x.json, format: json }").contains("another setting's file"));
        assert!(bad("settings-files:\n  s: { path: ~/x, format: lines, at: a }").contains("a lines file is its text"));
        assert!(bad("import: { home-manager: programs.x }").contains("needs settings-files"));
        assert!(bad("settings-files:\n  s: { path: ~/x.json, format: json }\nimport: { home-manager: services.x }").contains("like programs.zed-editor"));
        assert_eq!(declared("name: x\nversion: 1", "p").unwrap(), None);
    }

    #[test]
    fn import_options_are_read() {
        let d = decl("settings-files:\n  settings: { path: ~/.config/zed/settings.json, format: json }\nimport:\n  home-manager: programs.zed-editor\n  options:\n    userSettings: settings\n    extensions: { to: settings, at: auto_install_extensions, each: true }\n  not-converted:\n    userKeymaps: not yet\n");
        assert_eq!(d.import.home_manager.as_deref(), Some("programs.zed-editor"));
        assert_eq!(d.import.options[1], ("extensions".to_string(), Target { setting: "settings".into(), at: vec!["auto_install_extensions".into()], each: true }));
        assert_eq!(d.import.skip, vec![("userKeymaps".to_string(), "not yet".to_string())]);
    }

    #[test]
    fn namis_own_package_files_read() {
        let all = builtins();
        for p in ["zed-editor", "helix", "go", "git", "claude-code", "aerospace"] {
            assert!(all.iter().any(|d| d.package == p), "{p}: {:?}", all.iter().map(|d| &d.package).collect::<Vec<_>>());
        }
        // Each example with settings-files: reads, and its import names settings it has.
        for (name, text) in crate::new::example_packages() {
            if text.contains(DECLARE) {
                let d = declared(text, &name).unwrap_or_else(|e| panic!("{name}: {e:#}")).unwrap();
                for (opt, t) in &d.import.options {
                    assert!(d.file(&t.setting).is_some(), "{name}: {opt} -> {}", t.setting);
                }
            }
        }
        assert_eq!(for_module("programs.zed-editor").unwrap().package, "zed-editor");
    }
}
