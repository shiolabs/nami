//! The whole computer in one file: `nami show --flat`, and /etc/nami/computer.flat.nami on a
//! computer nami makes. The system file merged with everything it includes, each value
//! saying which file it came from: the last file that has it, or for a list item the last
//! file whose list has it.

use std::cell::RefCell;

use serde_yaml::Value;

/// One file's own values, as recorded while a flat file is made.
#[derive(Debug, Clone, Default)]
pub(crate) struct Source {
    pub name: String,
    pub own: Value,
    /// How it wrote the packages it lists, where nami reads them otherwise.
    pub listed: Listed,
    /// The line of the top file that brought it, when that's another package (`namios-base`
    /// for namios-boot's): said after its name, `from namios-base`.
    pub via: Option<String>,
}

#[cfg(test)]
impl Source {
    pub fn new(name: &str, own: Value) -> Source {
        Source { name: name.to_string(), own, listed: Listed::default(), via: None }
    }
}

/// A file's `packages:` as written, beside the names nami reads them as.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Listed {
    /// A name and how the file wrote it: `go` as `nixpkgs:go`, `bat` as
    /// `github:ada/pkgs/packages/bat`.
    pub written: Vec<(String, String)>,
    /// The names that are a package folder it lists (`./go` is read as `go`): it lists that
    /// folder, not the package, so a file that lists `go` itself is the one shown.
    pub folders: Vec<String>,
}

impl Listed {
    /// `packages:` as the file wrote it (`raw`, before it's read): each `nixpkgs:` entry, by
    /// itself or in a group.
    pub fn of(raw: Option<&Value>) -> Listed {
        let mut items: Vec<Value> = raw.and_then(Value::as_sequence).cloned().unwrap_or_default();
        let _ = crate::config::ungroup(&mut items, "");
        let mut out = Listed::default();
        for item in &items {
            let name = match item {
                Value::Mapping(m) if m.len() == 1 => m.keys().next().and_then(crate::yaml_text::scalar_text),
                v => crate::yaml_text::scalar_text(v),
            };
            let Some(name) = name else { continue };
            let plain = crate::index::split_version(&name).0;
            if let Some(read) = plain.strip_prefix("nixpkgs:") {
                out.written.push((read.to_string(), plain.to_string()));
            }
        }
        out
    }

    /// `name` (without its version) as the file wrote it.
    fn written(&self, name: &str) -> Option<&str> {
        self.written.iter().find(|(n, _)| n == name).map(|(_, w)| w.as_str())
    }
}

thread_local! {
    /// Each file's own values, lowest first, while a flat file is made.
    static SOURCES: RefCell<Option<Vec<Source>>> = const { RefCell::new(None) };
}

pub(crate) fn recording() -> bool {
    SOURCES.with(|s| s.borrow().is_some())
}

pub(crate) fn record(source: &str, own: &Value, listed: Listed, via: Option<String>) {
    SOURCES.with(|s| {
        if let Some(list) = s.borrow_mut().as_mut() {
            list.push(Source { name: source.to_string(), own: own.clone(), listed, via });
        }
    })
}

/// The last file recorded whose `packages:` lists `item`.
pub(crate) fn lister(item: &str) -> Option<String> {
    SOURCES.with(|s| {
        let s = s.borrow();
        s.as_ref()?.iter().rev().find(|s| s.own.get("packages").and_then(Value::as_sequence).is_some_and(|l| l.iter().any(|p| p.as_str() == Some(item)))).map(|s| s.name.clone())
    })
}

pub(crate) fn mark() -> usize {
    SOURCES.with(|s| s.borrow().as_ref().map_or(0, Vec::len))
}

pub(crate) fn forget(from: usize) {
    SOURCES.with(|s| {
        if let Some(list) = s.borrow_mut().as_mut() {
            list.truncate(from);
        }
    })
}

/// The files recorded since `from` go underneath all the others, as they're merged there.
pub(crate) fn to_front(from: usize) {
    SOURCES.with(|s| {
        if let Some(list) = s.borrow_mut().as_mut() {
            let n = list.len() - from.min(list.len());
            list.rotate_right(n);
        }
    })
}

pub(crate) fn recorded<T>(f: impl FnOnce() -> T) -> (T, Vec<Source>) {
    SOURCES.with(|s| *s.borrow_mut() = Some(Vec::new()));
    let out = f();
    (out, SOURCES.with(|s| s.borrow_mut().take().unwrap_or_default()))
}

#[derive(Clone, Copy)]
enum Step<'a> {
    Key(&'a Value),
    Item(&'a Value),
}

/// Does a file's own value have what's at `path`? A file given as text is its `content:`.
fn has(v: &Value, path: &[Step]) -> bool {
    match path.split_first() {
        None => true,
        Some((Step::Key(k), rest)) => match v {
            Value::Mapping(m) => m.get(*k).is_some_and(|c| has(c, rest)),
            Value::String(_) => k.as_str() == Some("content") && rest.is_empty(),
            _ => false,
        },
        Some((Step::Item(i), _)) => v.as_sequence().is_some_and(|s| s.contains(i)),
    }
}

struct Writer<'a> {
    sources: &'a [Source],
    out: String,
}

/// A `packages:` item's name, without its version: `firefox` for `firefox@150`.
fn plain_name(item: &Value) -> Option<&str> {
    let name = match item {
        Value::Mapping(m) if m.len() == 1 => m.keys().next()?.as_str()?,
        v => v.as_str()?,
    };
    Some(crate::index::split_version(name).0)
}

impl Writer<'_> {
    /// The file the value at `path` came from: the last that has it, or for a value nami
    /// made, what it's under.
    fn blame(&self, path: &[Step]) -> &str {
        self.winner(path).map_or("?", |i| &self.sources[i].name)
    }

    fn winner(&self, path: &[Step]) -> Option<usize> {
        // A package is the file's that lists it, before one that lists a folder of its name.
        if let [Step::Key(k), Step::Item(i)] = path
            && k.as_str() == Some("packages")
        {
            let by_folder = |s: &Source| plain_name(i).is_some_and(|n| s.listed.folders.iter().any(|f| f == n));
            if let Some(at) = self.sources.iter().rposition(|s| has(&s.own, path) && !by_folder(s)) {
                return Some(at);
            }
        }
        (0..=path.len()).rev().find_map(|len| self.sources.iter().rposition(|s| has(&s.own, &path[..len])))
    }

    /// A map's keys, the winning file's first.
    fn ordered<'v>(&self, m: &'v serde_yaml::Mapping, path: &mut Vec<Step<'v>>) -> Vec<(&'v Value, &'v Value)> {
        let mut keys: Vec<(&Value, &Value)> = m.iter().collect();
        keys.sort_by_key(|(k, _)| {
            path.push(Step::Key(k));
            let w = self.winner(path);
            path.pop();
            std::cmp::Reverse(w)
        });
        keys
    }

    fn line(&mut self, text: &str, path: &[Step]) {
        let src = self.blame(path).to_string();
        self.out.push_str(text);
        self.out.push_str("  # ");
        self.out.push_str(&src);
        // Brought by a package the top file lists: by which of its lines.
        if let Some(via) = self.winner(path).and_then(|i| self.sources[i].via.as_deref()) {
            self.out.push_str(", from ");
            self.out.push_str(via);
        }
        self.out.push('\n');
    }

    /// `v` after `lead`, a key or a list's dash; `ind` is where what's inside it starts.
    fn node<'v>(&mut self, lead: &str, ind: usize, v: &'v Value, path: &mut Vec<Step<'v>>) {
        let item = lead.ends_with("- ");
        let sep = if item { "" } else { " " };
        let pad = " ".repeat(ind);
        // Everyone can read the flat file; a password's hash is only for
        // /etc/shadow, as on Ubuntu.
        if let [Step::Key(u), _, Step::Key(p)] = path.as_slice()
            && u.as_str() == Some("users") && p.as_str() == Some("password") {
                return self.line(&format!("{lead}{sep}(a hash; not shown)"), path);
            }
        match v {
            // Services as written: `- name`, or `- name:` with its setup.
            Value::Mapping(m) if !m.is_empty() && matches!(path.as_slice(), [Step::Key(k)] if k.as_str() == Some("services")) => {
                self.out.push_str(lead);
                self.out.push('\n');
                for (k, val) in self.ordered(m, path) {
                    path.push(Step::Key(k));
                    let setup: Option<serde_yaml::Mapping> = val.as_mapping().map(|m| m.iter().filter(|(k, _)| k.as_str() != Some("restart-on")).map(|(k, v)| (k.clone(), v.clone())).collect());
                    match setup.filter(|m| !m.is_empty()) {
                        None => self.line(&format!("{pad}- {}", scalar(k)), path),
                        Some(_) => {
                            let lead = format!("{pad}- {}:", scalar(k));
                            self.out.push_str(&lead);
                            self.out.push('\n');
                            let inner = " ".repeat(ind + 4);
                            for (sk, sv) in self.ordered(val.as_mapping().unwrap(), path) {
                                if sk.as_str() == Some("restart-on") {
                                    continue;
                                }
                                path.push(Step::Key(sk));
                                self.node(&format!("{inner}{}:", scalar(sk)), ind + 6, sv, path);
                                path.pop();
                            }
                        }
                    }
                    path.pop();
                }
            }
            Value::Mapping(m) if !m.is_empty() => {
                if !item {
                    self.out.push_str(lead);
                    self.out.push('\n');
                }
                for (i, (k, val)) in self.ordered(m, path).into_iter().enumerate() {
                    let key = format!("{}{}:", if item && i == 0 { lead } else { &pad }, scalar(k));
                    path.push(Step::Key(k));
                    self.node(&key, ind + 2, val, path);
                    path.pop();
                }
            }
            Value::Sequence(s) if !s.is_empty() && matches!(path.as_slice(), [Step::Key(k)] if k.as_str() == Some("packages")) => {
                self.out.push_str(lead);
                self.out.push('\n');
                for it in s {
                    path.push(Step::Item(it));
                    // As the file it's from wrote it: `nixpkgs:go`, a package's address.
                    let written = self.winner(path).zip(plain_name(it)).and_then(|(w, n)| self.sources[w].listed.written(n));
                    let entry = match it.as_str().map(crate::index::split_version) {
                        Some((name, Some(v))) => format!("{pad}- {}: {v}", written.unwrap_or(name)),
                        Some((name, None)) => format!("{pad}- {}", written.unwrap_or(name)),
                        None => match it.as_mapping().and_then(|m| m.iter().next()) {
                            Some((name, own)) => format!("{pad}- {}: {}", written.map_or_else(|| scalar(name), String::from), flow(own)),
                            None => format!("{pad}- {}", scalar(it)),
                        },
                    };
                    self.line(&entry, path);
                    path.pop();
                }
            }
            Value::Sequence(s) if !s.is_empty() => {
                if !item {
                    self.out.push_str(lead);
                    self.out.push('\n');
                }
                for (i, it) in s.iter().enumerate() {
                    let dash = format!("{}- ", if item && i == 0 { lead } else { &pad });
                    path.push(Step::Item(it));
                    self.node(&dash, dash.len(), it, path);
                    path.pop();
                }
            }
            Value::String(s) if block(s) => {
                let trailing = s.len() - s.trim_end_matches('\n').len();
                let chomp = match trailing {
                    0 => "-",
                    1 => "",
                    _ => "+",
                };
                self.line(&format!("{lead}{sep}|{chomp}"), path);
                let body = if trailing > 0 { &s[..s.len() - 1] } else { &s[..] };
                for l in body.split('\n') {
                    if !l.is_empty() {
                        self.out.push_str(&pad);
                        self.out.push_str(l);
                    }
                    self.out.push('\n');
                }
            }
            Value::Tagged(t) => {
                let text = format!("{lead}{sep}{}", serde_yaml::to_string(&Value::Tagged(t.clone())).unwrap_or_default().trim_end());
                self.line(&text, path);
            }
            _ => self.line(&format!("{lead}{sep}{}", scalar(v)), path),
        }
    }
}

/// Whether a text reads as itself as a `|` block.
fn block(s: &str) -> bool {
    s.contains('\n')
        && !s.trim().is_empty()
        && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
        && !s.split('\n').any(|l| !l.is_empty() && l.trim_matches(' ').is_empty())
        && s.split('\n').find(|l| !l.is_empty()).is_some_and(|l| !l.starts_with([' ', '\t']))
}

fn flow(v: &Value) -> String {
    match v {
        Value::Mapping(m) => format!("{{ {} }}", m.iter().map(|(k, v)| format!("{}: {}", scalar(k), flow(v))).collect::<Vec<_>>().join(", ")),
        _ => scalar(v),
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::Mapping(_) => "{}".into(),
        Value::Sequence(_) => "[]".into(),
        Value::String(s) if crate::secrets::marked(s).is_some() => format!("!secret {}", serde_json::to_string(crate::secrets::marked(s).unwrap()).unwrap()),
        Value::String(s) if s.contains('\n') => serde_json::to_string(s).unwrap(),
        _ => serde_yaml::to_string(v).unwrap_or_default().trim_end_matches('\n').to_string(),
    }
}

/// `merged` as YAML, each value's line ending in the file it came from.
pub(crate) fn text(merged: &Value, sources: &[Source]) -> String {
    let mut w = Writer { sources, out: String::new() };
    match merged {
        Value::Mapping(m) => {
            for (k, v) in w.ordered(m, &mut Vec::new()) {
                let mut path = vec![Step::Key(k)];
                w.node(&format!("{}:", scalar(k)), 2, v, &mut path);
            }
        }
        _ => w.node("", 0, merged, &mut Vec::new()),
    }
    w.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(s: &str) -> Value {
        serde_yaml::from_str(s).unwrap()
    }

    #[test]
    fn each_value_says_its_file() {
        let sources = vec![
            Source::new("packages/base/package.nami.yaml", y("{ hostname: nami, timezone: UTC, packages: [bash, sudo] }")),
            Source::new("system.nami.yaml", y("{ hostname: laptop, packages: [git, bash, firefox@150] }")),
        ];
        let merged = y("{ hostname: laptop, timezone: UTC, packages: [git, bash, firefox@150, sudo] }");
        let t = text(&merged, &sources);
        assert!(t.contains("hostname: laptop  # system.nami.yaml\n"), "{t}");
        assert!(t.contains("timezone: UTC  # packages/base/package.nami.yaml\n"), "{t}");
        assert!(t.contains("  - git  # system.nami.yaml\n"), "{t}");
        assert!(t.contains("  - bash  # system.nami.yaml\n"), "{t}");
        assert!(t.contains("  - firefox: 150  # system.nami.yaml\n"), "{t}");
        assert!(t.contains("  - sudo  # packages/base/package.nami.yaml\n"), "{t}");
    }

    #[test]
    fn text_is_a_block_and_secrets_stay_sealed() {
        let unit = "[Service]\nExecStart=/bin/true # not a comment\n\n  indented\n";
        let mut merged = Value::Mapping(Default::default());
        merged.as_mapping_mut().unwrap().insert("units".into(), y("{}"));
        merged["units"].as_mapping_mut().unwrap().insert("a.service".into(), unit.into());
        let sealed = format!("{}YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSBhYmMKZGVm", crate::secrets::MARK);
        merged.as_mapping_mut().unwrap().insert("wifi".into(), y("{ home: { password: x } }"));
        merged["wifi"]["home"]["password"] = sealed.clone().into();
        let sources = vec![Source::new("layers/x.nami.yaml", merged.clone())];
        let t = text(&merged, &sources);
        assert!(t.contains("  a.service: |  # layers/x.nami.yaml\n    [Service]\n"), "{t}");
        assert!(t.contains("    password: !secret \"YWdl"), "{t}");
        let back = y(&t);
        assert_eq!(back["units"], merged["units"]);
        // A user's password hash isn't for everyone's eyes.
        let merged = y("users: { ada: { admin: true, password: \"$6$salt$hash\" } }");
        let t = text(&merged, &[Source::new("system.nami.yaml", merged.clone())]);
        assert!(t.contains("password: (a hash; not shown)") && !t.contains("$6$"), "{t}");
    }

    #[test]
    fn file_options_come_from_the_file() {
        let sources = vec![
            Source::new("layers/a.nami.yaml", y("files: { /etc/x: \"hi\\n\" }")),
            Source::new("system.nami.yaml", y("files: { /etc/x: { restart: x.service } }")),
        ];
        let merged = y("files: { /etc/x: { content: \"hi\\n\", restart: x.service } }");
        let t = text(&merged, &sources);
        assert!(t.contains("content: \"hi\\n\"  # layers/a.nami.yaml") || t.contains("content: |  # layers/a.nami.yaml"), "{t}");
        assert!(t.contains("restart: x.service  # system.nami.yaml"), "{t}");
    }
}
