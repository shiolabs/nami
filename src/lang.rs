//! nami's own language, read beside YAML: `system laptop { packages { firefox } }`. A file in it
//! becomes the same [`Value`] its YAML would, so everything after reading is the same for both.
//! What each word is, and why there are so few: lab/lang/README.md.
//!
//! One rule: a line is a name, with a value or a block after it when it takes one. Whether a
//! block is a set (`packages`) or settings is the word's to say, never a guess from what's in it.
//! An import becomes the address nami reads that package by today.

// (By its path, for nami's app, which has this file by its own.)
#[path = "lang/all.rs"]
#[allow(dead_code)] // (nami check's.)
pub mod all;
#[path = "lang/edit.rs"]
mod edit;
#[allow(unused_imports)] // (nami's apps use some of them.)
pub use edit::{bare, desktop_roles, name, places, put, put_raw, quote};
#[path = "lang/component.rs"]
pub mod component;
#[path = "lang/on.rs"]
mod on;
#[allow(unused_imports)] // (nami's apps use some of them.)
pub use on::{has_on, host_is, is_on, kinds_of_computer, names_its_computer, not_there, on_at, other_computers, other_computers_of, parts, places_elsewhere, raw, raw_places, same_sets, seen_here, Facts};

use serde_yaml::value::{Tag, TaggedValue};
use serde_yaml::{Mapping, Value};

use crate::yaml_text::Mistake;

/// The blocks a file has one of (of `test`, any number): a computer, a person on it, a package, a
/// `setup` that several of those list, a project and a service of one, a component or a theme of
/// namiOS's desktop, and what agents may do.
// (`design`: a style until 0.56.)
const KINDS: [&str; 12] = ["system", "user", "package", "setup", "project", "service", "component", "theme", "style", "design", "agents", "test"];
/// Words whose block is a set of names.
const SETS: [&str; 7] = ["packages", "exclude", "services", "requires", "runtime-requires", "setuid", "libraries"];
/// nami's own lists whose order counts, in `[ ]`: text, which may come twice (`--features a --features b`).
const LISTS: [&[&str]; 17] = [
    &["patches"],
    &["name-lookup"],
    &["configure-flags"],
    &["cargo-flags"],
    &["cmake-flags"],
    &["go-flags"],
    &["make-flags"],
    &["meson-flags"],
    &["boot", "kernel-options"],
    &["namios", "dock", "pinned"],
    &["namios", "launcher", "favourites"],
    &["namios", "keyboard", "layouts"],
    &["namios", "controls", "order"],
    &["namios", "widgets", "cities"],
    &["namios", "bar", "left"],
    &["namios", "bar", "center"],
    &["namios", "bar", "right"],
];
/// And further in, by where they are (`*`: whichever name): every list of nami's own. A list in
/// another program's settings is in `[ ]`.
const INNER_SETS: [&[&str]; 33] = [
    &["packages", "*", "with"],
    &["services", "*", "packages"],
    &["services", "*", "after"],
    &["services", "*", "restart-on"],
    &["files", "*", "tools"],
    &["files", "*", "packages"],
    &["files", "*", "reload"],
    &["files", "*", "restarts"],
    &["users", "*", "groups"],
    &["users", "*", "exclude"],
    &["users", "*", "ssh-key"],
    &["tasks", "*", "depends"],
    &["tasks", "*", "inputs"],
    &["tasks", "*", "outputs"],
    &["authentication", "all"],
    &["boot", "microcode"],
    &["boot", "initrd-programs"],
    &["boot", "initrd-modules"],
    &["drivers", "firmware"],
    &["drivers", "graphics"],
    &["drivers", "graphics-32bit"],
    &["drivers", "kernel-modules"],
    &["hardware", "pci"],
    &["hardware", "usb"],
    &["bundle", "sandbox", "files"],
    &["bundle", "sandbox", "devices"],
    &["namios", "startup"],
    &["namios", "components"],
    // (Its name until 0.52.)
    &["namios", "plugins"],
    &["namios", "notifications", "off"],
    &["namios", "backups", "leave-out"],
    // Control Center's tiles, in the order they stand.
    &["namios", "controls"],
    // (What was in it until 0.55, beside `order`: `was_controls`.)
    &["namios", "controls", "off"],
];
const FILE_SETS: [&str; 2] = ["tools", "packages"];
/// An agents file's: what they may do, and from where they may install.
const AGENT_SETS: [&str; 2] = ["allow", "sources"];
const PACKAGES: [&str; 12] = ["packages", "exclude", "requires", "runtime-requires", "desktop", "login-screen", "kernel", "compositor", "lock-screen", "notifications", "extends", "tools"];
/// What a desktop is made of, each from one package.
const ROLES: [&str; 4] = ["compositor", "shell", "lock-screen", "notifications"];
/// Where a package can come from besides a folder and a repository, by the name it's imported
/// from: nami's own, nixpkgs, and the others, which YAML has in front (`flathub:org.gimp.GIMP`).
const SOURCES: [&str; 20] = ["nami", "nixpkgs", "flathub", "aur", "cask", "formula", "appstore", "pypi", "npm", "crates", "go", "gem", "dotnet", "hackage", "luarocks", "swift", "conda", "github", "gitlab", "forgejo"];
/// Of those, where a program is a repository's releases: `from github import sharkdp/bat`.
const FORGES: [&str; 3] = ["github", "gitlab", "forgejo"];

/// Whether `name` is a repository as `source` has them: GitHub's owner/repo, GitLab's
/// group/project (a group can have groups), and a Forgejo server's with the server first.
fn is_repo(source: &str, name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    let ok = |p: &&str| !p.is_empty() && **p != *"." && **p != *".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    parts.iter().all(ok)
        && match source {
            "github" => parts.len() == 2,
            "gitlab" => parts.len() >= 2,
            _ => parts.len() == 3 && parts[0].contains('.'),
        }
}

/// `github:o/r#x` as a file's import has it, `from github.com/o/r import x`: the package's place
/// in its repository. None for one at a branch or in a folder, which a file has by its address.
#[allow(dead_code)] // (Each program uses a part.)
pub fn imported(entry: &str) -> Option<String> {
    let (repo, name) = entry.strip_prefix("github:")?.split_once('#')?;
    let fine = is_repo("github", repo) && is_repo("github", &format!("x/{name}")) && !name.ends_with(".nami");
    fine.then(|| format!("github:{repo}/packages/{name}"))
}

/// What `from github.com/o/r import x` is when the repository has no package folder of that
/// name: what its project.nami provides, or its flake has.
#[allow(dead_code)] // (Each program uses a part.)
pub fn of_import(address: &str) -> Option<String> {
    let (repo, name) = address.strip_prefix("github:")?.split_once("/packages/")?;
    Some(format!("github:{repo}#{name}")).filter(|e| imported(e).as_deref() == Some(address))
}

/// x of `github:o/r#x` and of `github:o/r/packages/x`.
#[allow(dead_code)] // (Each program uses a part.)
pub fn name_in_repo(entry: &str) -> Option<&str> {
    let rest = entry.strip_prefix("github:")?;
    rest.split_once('#').or_else(|| rest.rsplit_once("/packages/").filter(|(_, n)| !n.contains('/'))).map(|(_, n)| n)
}

/// The name an import has in the file without `as`: a repository's own, `sharkdp/bat` being
/// bat; any other source's name as it is.
fn own_name<'a>(source: &str, name: &'a str) -> &'a str {
    if FORGES.contains(&source) { name.rsplit('/').next().unwrap_or(name) } else { name }
}

/// What's wrong with `name` from one of [`FORGES`], and how it's written.
fn not_a_repo(line: usize, source: &str, name: &str) -> Mistake {
    if let ("github", Some((repo, package))) = (source, name.split_once("/packages/")) {
        return hinted(line, format!("from github imports a repository's releases, written owner/repo, and {name} is a package in one"), format!("A package in a repository: from github.com/{repo} import {package}"));
    }
    match source {
        "github" => hinted(line, format!("{name} isn't a repository on GitHub"), "Its releases are imported as owner/repo: from github import sharkdp/bat"),
        "gitlab" => hinted(line, format!("{name} isn't a project on GitLab"), "Its releases are imported as group/project: from gitlab import gitlab-org/cli as glab"),
        _ => hinted(line, format!("{name} doesn't say its server"), "Forgejo runs on many: from forgejo import codeberg.org/owner/repo"),
    }
}
/// Words with another name in YAML.
const YAML: [(&str, &str); 6] = [("runtime-requires", "runtime-deps"), ("exclude", "without"), ("environment", "env"), ("requires", "deps"), ("authentication", "login"), ("build-environment", "build-env")];
/// YAML's names, for whoever writes one here.
const WAS: [(&str, &str); 7] = [("without", "exclude"), ("env", "environment"), ("deps", "requires"), ("build-deps", "requires"), ("runtime-deps", "runtime-requires"), ("login", "authentication"), ("build-env", "build-environment")];

/// Whether `k`, in the block at `path`, holds a set.
fn holds_set(path: &[&str], k: &str) -> bool {
    match path {
        [] => SETS.contains(&k) || AGENT_SETS.contains(&k),
        _ => INNER_SETS.iter().any(|at| at.len() == path.len() + 1 && at.iter().zip(path.iter().chain([&k])).all(|(a, b)| *a == "*" || a == b)),
    }
}

/// Whether `k`, in the block at `path`, is a list of nami's own whose order counts.
fn holds_list(path: &[&str], k: &str) -> bool {
    LISTS.iter().any(|at| at.split_last().is_some_and(|(last, of)| *last == k && of == path))
}

/// One name where nami also takes several (`after: network.target`), as the set it is here.
pub fn normal(v: &mut Value) {
    fn go(v: &mut Value, path: &mut Vec<String>) {
        match v {
            Value::Mapping(m) => {
                for (k, v) in m.iter_mut() {
                    let Some(k) = k.as_str() else { continue };
                    let k = if path.is_empty() { word_of(k) } else { k };
                    let at: Vec<&str> = path.iter().map(String::as_str).collect();
                    // (A person's one key is written as text.)
                    if !path.is_empty() && k != "ssh-key" && v.is_string() && (holds_set(&at, k) || holds_list(&at, k)) {
                        *v = Value::Sequence(vec![std::mem::take(v)]);
                    }
                    path.push(k.to_string());
                    go(v, path);
                    path.pop();
                }
            }
            // `npm:prettier@3` is prettier, at 3: the version goes after the name where it's listed.
            Value::Sequence(l) if path.last().is_some_and(|k| k == "packages") => {
                for v in l.iter_mut() {
                    if let Some((n, at)) = v.as_str().and_then(versioned).map(|(n, at)| (n.to_string(), at.to_string())) {
                        *v = Value::Mapping([(n.into(), at.into())].into_iter().collect());
                    }
                    if path.len() == 1 {
                        go(v, path);
                    }
                }
            }
            // (`- git: { ... }`: git's own.)
            Value::Sequence(l) if path.len() == 1 => l.iter_mut().for_each(|v| go(v, path)),
            _ => {}
        }
    }
    go(v, &mut Vec::new());
}

/// Homebrew's: what's after an `@` is part of the name (`temurin@21` and `temurin` are two casks).
const AT_IN_NAMES: [&str; 2] = ["cask", "formula"];

/// A package's name or address, and the version after its `@`. (`npm:@scope/tool` has none; a
/// repository's `@ref`, a folder's name and Homebrew's names are something else.)
pub fn versioned(s: &str) -> Option<(&str, &str)> {
    // (`github:owner/repo@v2#tool` is a commit of the repository, `github:owner/repo@2` a release.)
    let source = s.split_once(':').is_none_or(|(from, rest)| SOURCES.contains(&from) && !AT_IN_NAMES.contains(&from) && (from != "github" || is_repo(from, rest.split('@').next().unwrap_or(rest))));
    s.rsplit_once('@').filter(|(n, v)| source && !n.is_empty() && !n.ends_with([':', '/']) && !n.starts_with(['.', '/', '~']) && !v.is_empty() && !v.contains(['/', ':', '#']))
}

/// The blocks that can go without a name: the rules are for every agent, and a computer that says
/// none keeps the name it has.
const NAMELESS: [&str; 2] = ["agents", "system"];

/// How a file nami makes for reading starts (`nami show --flat`): what it lists is by the names
/// nami has, with no imports.
pub const GENERATED: &str = "// Generated by nami from ";

/// For an editor: the blocks a file can have.
#[allow(dead_code)]
pub fn kinds() -> &'static [&'static str] {
    &KINDS
}

/// Whether packages can be imported `from <name>`, one of nami's sources.
#[allow(dead_code)] // (nami's import.)
pub fn is_source(name: &str) -> bool {
    SOURCES.contains(&name)
}

/// The word here for a key of nami's (`without`: exclude), and back.
#[allow(dead_code)]
pub fn word_of(key: &str) -> &str {
    YAML.iter().find(|(_, y)| *y == key).map_or(key, |(here, _)| here)
}

#[allow(dead_code)]
pub fn key_of(word: &str) -> &str {
    yaml_key(word)
}

/// Whether a word at the top of a block has a set of names, and whether they're packages.
#[allow(dead_code)]
pub fn is_set_word(word: &str) -> bool {
    SETS.contains(&word) || AGENT_SETS.contains(&word)
}

#[allow(dead_code)]
pub fn has_packages(word: &str) -> bool {
    PACKAGES.contains(&word)
}

/// Which block a file in the language is: `system`, `user`, `package`...
pub fn kind(text: &str) -> Option<&'static str> {
    if !is(text) {
        return None;
    }
    if component::starts(text) {
        return Some("component");
    }
    file(text).ok()?.sections.first().and_then(|s| KINDS.into_iter().find(|k| *k == s.kind))
}

/// The name after the block's word: `project shop {` is shop.
#[allow(dead_code)] // (nami's commands.)
pub fn title(text: &str) -> Option<String> {
    if !is(text) {
        return None;
    }
    file(text).ok()?.sections.into_iter().next().map(|s| s.title).filter(|t| !t.is_empty())
}

/// The words further in with another name in YAML: a service's `environment` (env), in each of
/// `services` and for a Mac alone; and what a person does without, `exclude` as everywhere.
fn inner_words(top: &mut Mapping, here: bool) {
    fn go(m: &mut Mapping, here: bool) {
        let (from, to) = if here { ("env", "environment") } else { ("environment", "env") };
        if m.contains_key(from) {
            *m = std::mem::take(m).into_iter().map(|(k, v)| (if k == from { to.into() } else { k }, v)).collect();
        }
        if let Some(Value::Mapping(mac)) = m.get_mut("macos") {
            go(mac, here);
        }
    }
    for (_, person) in top.get_mut("users").and_then(Value::as_mapping_mut).into_iter().flatten() {
        let (from, to) = if here { ("without", "exclude") } else { ("exclude", "without") };
        if let Some(m) = person.as_mapping_mut().filter(|m| m.contains_key(from)) {
            *m = std::mem::take(m).into_iter().map(|(k, v)| (if k == from { to.into() } else { k }, v)).collect();
        }
    }
    for s in top.get_mut("services").and_then(Value::as_sequence_mut).into_iter().flatten() {
        for (_, its) in s.as_mapping_mut().into_iter().flatten() {
            if let Value::Mapping(m) = its {
                go(m, here);
            }
        }
    }
}

/// Whether `text` is in the language: what it says first is one of its blocks or an import.
/// (In YAML a key ends in `:`, so `system laptop {` is never the start of any.)
pub fn is(text: &str) -> bool {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("//")).unwrap_or_default();
    let mut words = first.split_whitespace();
    match (words.next(), words.next()) {
        (Some("from"), Some(_)) => words.next() == Some("import"),
        (Some(k), Some("{")) => NAMELESS.contains(&k),
        (Some(k), Some(title)) => (KINDS.contains(&k) || component::WORDS.contains(&k)) && !title.starts_with(':') && first.ends_with(['{', '}', '"', '`']),
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Mark(char),
    End,
    Eof,
}

/// A token, the lines it's on, and where in the first it starts and in the last it ends.
#[derive(Debug, Clone)]
struct At {
    token: Token,
    line: usize,
    end: usize,
    from: usize,
    to: usize,
}

fn mistake(line: usize, message: impl Into<String>) -> Mistake {
    Mistake { line, column: 1, message: message.into(), hint: None }
}

fn hinted(line: usize, message: impl Into<String>, hint: impl Into<String>) -> Mistake {
    Mistake { hint: Some(hint.into()), ..mistake(line, message) }
}

fn tokens(src: &str) -> Result<Vec<At>, Mistake> {
    let rows: Vec<&str> = src.split('\n').collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let (row, line) = (rows[at].trim_end_matches('\r'), at + 1);
        at += 1;
        let mut rest = row.trim_start();
        while !rest.is_empty() && !rest.starts_with("//") {
            let from = row.len() - rest.len();
            let c = rest.chars().next().unwrap_or_default();
            match c {
                '{' | '}' | '[' | ']' => {
                    out.push(At { token: Token::Mark(c), line, end: line, from, to: from + 1 });
                    rest = &rest[1..];
                }
                '"' => {
                    let (text, used) = quoted(rest, line)?;
                    out.push(At { token: Token::Text(text), line, end: line, from, to: from + used });
                    rest = &rest[used..];
                }
                // Text of several lines, up to a backtick on a line of its own, indented as that is.
                '`' if rest.trim_end() == "`" => {
                    let end = (at..rows.len()).find(|&i| rows[i].trim() == "`").ok_or_else(|| hinted(line, "this text is never closed", "End it with a ` on a line of its own."))?;
                    let pad = &rows[end][..rows[end].len() - rows[end].trim_start().len()];
                    let mut text = String::new();
                    for (i, r) in rows[at..end].iter().enumerate() {
                        let r = r.trim_end_matches('\r');
                        match r.strip_prefix(pad) {
                            Some(r) => text.push_str(r),
                            None if r.trim().is_empty() => {}
                            None => return Err(hinted(at + i + 1, "this line starts left of the ` that ends its text", "Indent it as far as that `.")),
                        }
                        text.push('\n');
                    }
                    out.push(At { token: Token::Text(text), line, end: end + 1, from, to: pad.len() + 1 });
                    (at, rest) = (end + 1, "");
                }
                '`' => {
                    let end = rest[1..].find('`').ok_or_else(|| hinted(line, "this ` is never closed on its line", "Text of several lines starts after a ` that ends its line."))?;
                    out.push(At { token: Token::Text(rest[1..=end].to_string()), line, end: line, from, to: from + end + 2 });
                    rest = &rest[end + 2..];
                }
                _ => {
                    let end = rest.find(|c: char| c.is_whitespace() || "{}[]\"`".contains(c)).unwrap_or(rest.len());
                    out.push(At { token: Token::Word(rest[..end].to_string()), line, end: line, from, to: from + end });
                    rest = &rest[end..];
                }
            }
            rest = rest.trim_start();
        }
        out.push(At { token: Token::End, line, end: line, from: row.len(), to: row.len() });
    }
    out.push(At { token: Token::Eof, line: rows.len(), end: rows.len(), from: 0, to: 0 });
    Ok(out)
}

/// The text of a `"..."` at the start of `s`, and how much of it that was.
fn quoted(s: &str, line: usize) -> Result<(String, usize), Mistake> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, i + 1)),
            '\\' => match chars.next().map(|(_, c)| c) {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('e') => out.push('\u{1b}'),
                Some(c @ ('"' | '\\')) => out.push(c),
                Some('u') => {
                    let hex: String = chars.by_ref().map(|(_, c)| c).skip_while(|c| *c == '{').take_while(|c| *c != '}').collect();
                    out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).ok_or_else(|| mistake(line, format!("\\u{{{hex}}} is no character")))?);
                }
                Some(c) => return Err(hinted(line, format!("\\{c} means nothing in \"...\""), "Text in `...` is taken as it is.")),
                None => break,
            },
            c => out.push(c),
        }
    }
    Err(hinted(line, "this \" is never closed on its line", "Text of several lines goes between backticks."))
}

/// What's written, before its word says what it is.
#[derive(Debug, Clone)]
enum Node {
    Word(String),
    Text(String),
    Tagged(String, String),
    Rows(Vec<Row>),
    List(Vec<Item>),
}

#[derive(Debug, Clone)]
struct Row {
    name: Node,
    values: Vec<Node>,
    line: usize,
    /// The line it ends on, and where in its first line its name ends and its value starts.
    end: usize,
    name_to: usize,
    value_from: usize,
    /// The lines of the `desktop <name> { ... }` it's from, on that row and on each role in it.
    of_desktop: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
struct Item {
    node: Node,
    line: usize,
    end: usize,
}

struct Reader {
    tokens: Vec<At>,
    at: usize,
    /// How many blocks in it is, and whether the file's own can have an `on`; those it had.
    deep: usize,
    takes_on: bool,
    /// Whether a line can have more than two values: a component's calls (lang/component.rs).
    long: bool,
    on: Vec<on::Branch>,
}

impl Reader {
    fn here(&self) -> &At {
        &self.tokens[self.at.min(self.tokens.len() - 1)]
    }
    /// The line what was read last ends on.
    fn ended(&self) -> usize {
        self.tokens[self.at.saturating_sub(1).min(self.tokens.len() - 1)].end
    }
    fn peek(&self) -> &Token {
        &self.here().token
    }
    fn next(&mut self) -> (Token, usize) {
        let t = self.here().clone();
        self.at += 1;
        (t.token, t.line)
    }
    fn skip(&mut self) {
        while *self.peek() == Token::End {
            self.at += 1;
        }
    }
    fn value(&mut self) -> Result<Node, Mistake> {
        let (t, line) = self.next();
        Ok(match t {
            Token::Text(s) => Node::Text(s),
            Token::Word(w) if w == "secret" || w == "gvariant" => match self.peek().clone() {
                Token::Text(s) => {
                    self.at += 1;
                    Node::Tagged(w, s)
                }
                _ => Node::Word(w),
            },
            Token::Word(w) => Node::Word(w),
            Token::Mark('{') => Node::Rows(self.rows(line)?),
            Token::Mark('[') => Node::List(self.list(line)?),
            _ => return Err(mistake(line, "a value is missing here")),
        })
    }
    fn rows(&mut self, opened: usize) -> Result<Vec<Row>, Mistake> {
        self.deep += 1;
        let mut out = Vec::new();
        loop {
            self.skip();
            let (name_from, name_to) = (self.here().from, self.here().to);
            let (t, line) = self.next();
            let name = match t {
                Token::Mark('}') => {
                    self.deep -= 1;
                    return Ok(out);
                }
                Token::Word(w) if w == "on" && self.deep == 1 && self.takes_on => {
                    let b = self.on(line, name_from)?;
                    self.on.push(b);
                    continue;
                }
                Token::Eof => return Err(mistake(opened, "this { is never closed")),
                Token::Word(w) => Node::Word(w),
                Token::Text(s) => Node::Text(s),
                Token::Mark(c) => return Err(mistake(line, format!("{c} where a name should start the line"))),
                Token::End => continue,
            };
            let mut values = Vec::new();
            let value_from = self.here().from;
            while !matches!(self.peek(), Token::End | Token::Eof | Token::Mark('}')) {
                values.push(self.value()?);
                if values.len() > 2 && !self.long || matches!(values.last(), Some(Node::Rows(_))) {
                    break;
                }
            }
            if self.long && *self.peek() == Token::Word("else".into()) {
                return Err(hinted(self.here().line, "else goes on a line of its own", "}, then else { on the next line."));
            }
            if values.len() > 2 && !self.long || !matches!(self.peek(), Token::End | Token::Eof | Token::Mark('}')) {
                if self.long && matches!(values.last(), Some(Node::Rows(_))) && *self.peek() == Token::Word("optional".into()) {
                    return Err(hinted(self.here().line, "optional goes before the block", "user optional { ... }"));
                }
                return Err(hinted(line, "one thing to a line", "Several names go in { }, one to a line."));
            }
            let end = self.ended();
            out.push(Row { name, values, line, end, name_to, value_from, of_desktop: None });
        }
    }
    fn list(&mut self, opened: usize) -> Result<Vec<Item>, Mistake> {
        let mut out = Vec::new();
        loop {
            self.skip();
            match self.peek() {
                Token::Mark(']') => {
                    self.at += 1;
                    return Ok(out);
                }
                Token::Eof => return Err(mistake(opened, "this [ is never closed")),
                _ => {
                    let line = self.here().line;
                    let node = self.value()?;
                    out.push(Item { node, line, end: self.ended() });
                }
            }
        }
    }
}

/// How a package at `address` is imported: from where, its name there, and the name to give it
/// here. None for one that needs no import, or can't be.
pub fn import_of(address: &str) -> Option<(String, String, String)> {
    let (from, name) = if let Some((source, name)) = address.split_once(':').filter(|(s, n)| SOURCES.contains(s) && (*s != "github" || !n.contains('#') && is_repo(s, n.split('@').next().unwrap_or(n)))) {
        (source.to_string(), name)
    } else if let Some(rest) = address.strip_prefix("github:") {
        let (repo, name) = rest.split_once("/packages/").filter(|(repo, n)| repo.split('/').count() == 2 && !n.contains(['/', '@', '#']))?;
        (format!("github.com/{repo}"), name)
    } else {
        // (A file, `./work.nami.yaml`, isn't a package.)
        let (folder, name) = address.rsplit_once('/').filter(|(d, n)| d.starts_with('.') && !n.contains(".nami"))?;
        (folder.to_string(), name)
    };
    if !bare(&from) || !bare(name) {
        return None;
    }
    // org.gimp.GIMP is gimp; @scope/tool@3, golang.org/x/tools/gopls and owner/tap/app their last part.
    // (A Go module's /v4 is its version: github.com/mikefarah/yq/v4 is yq.)
    let major = |p: &str| from == "go" && p.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    let last = name.rsplit('/').find(|p| !major(p)).unwrap_or(name);
    // (Homebrew's temurin@21 is temurin-21.)
    let last = if AT_IN_NAMES.contains(&from.as_str()) { last.replace('@', "-") } else { last.split('@').next().unwrap_or(last).to_string() };
    let last = last.as_str();
    let here = if from == "flathub" { last.rsplit('.').next().unwrap_or(last).to_lowercase() } else { last.to_string() };
    Some((from, name.to_string(), if bare(&here) { here } else { name.to_string() }))
}

/// The names an import brings: as it has them here, their addresses, and their lines.
fn import(r: &mut Reader, line: usize) -> Result<Vec<(String, String, usize)>, Mistake> {
    let Token::Word(source) = r.next().0 else { return Err(mistake(line, "from needs a folder or an address")) };
    if component::FROM.contains(&source.as_str()) && !r.long {
        return Err(hinted(line, format!("{source} is for a component that says what it shows"), "Only component.nami has data, view and functions."));
    }
    let address = |name: &str| if component::FROM.contains(&source.as_str()) || SOURCES.contains(&source.as_str()) {
        Some(format!("{source}:{name}"))
    } else { match source.split_once('/').or(Some((source.as_str(), ""))) {
        _ if source == "." || source == ".." || source.starts_with("./") || source.starts_with("../") => Some(format!("{}/{name}", source.trim_end_matches('/'))),
        Some(("github.com", repo)) if repo.split('/').count() == 2 && repo.split('/').all(|p| !p.is_empty()) => Some(format!("github:{repo}/packages/{name}")),
        _ => None,
    } };
    if address("x").is_none() {
        // (A forge's address where its word goes.)
        let releases = match source.split_once('/') {
            _ if source == "github.com" => Some("from github import owner/repo".to_string()),
            _ if source == "gitlab.com" => Some("from gitlab import group/project".to_string()),
            Some(("gitlab.com", repo)) => Some(format!("from gitlab import {repo}")),
            Some((host, repo)) if host.contains('.') && host != "github.com" && is_repo("forgejo", &source) => Some(format!("from forgejo import {host}/{repo}")),
            _ => None,
        };
        if let Some(r) = releases {
            return Err(hinted(line, format!("{source} isn't somewhere nami imports from"), format!("A repository's releases: {r}")));
        }
        return Err(hinted(line, format!("{source} isn't somewhere nami imports from"), format!("A folder is written ./desktops, a repository github.com/owner/name, and the others are {}.", SOURCES.join(", "))));
    }
    if r.next().0 != Token::Word("import".into()) {
        return Err(mistake(line, format!("from {source} needs import, and the names")));
    }
    let many = *r.peek() == Token::Mark('{');
    r.at += usize::from(many);
    let mut out = Vec::new();
    loop {
        if many {
            r.skip();
        }
        let (t, at) = r.next();
        let name = match t {
            Token::Mark('}') if many => return Ok(out),
            Token::Word(w) if w == "*" => return Err(hinted(at, "import takes names, not everything", "Write the ones this file uses.")),
            Token::Word(w) => w,
            _ => return Err(mistake(at, "import needs the names it brings")),
        };
        // (One place for a version, whichever name it goes with.)
        let version = |name: &str, v: &str| hinted(at, "an import has no version", format!("It goes where the package is listed: {name} {v}"));
        if let Some((n, v)) = versioned(&name).filter(|_| !AT_IN_NAMES.contains(&source.as_str())) {
            return Err(version(n.rsplit('/').next().unwrap_or(n), v));
        }
        if FORGES.contains(&source.as_str()) && !is_repo(&source, &name) {
            return Err(not_a_repo(at, &source, &name));
        }
        let mut here = own_name(&source, &name).to_string();
        if *r.peek() == Token::Word("as".into()) {
            r.at += 1;
            let Token::Word(w) = r.next().0 else { return Err(mistake(at, format!("{name} as what?"))) };
            here = w;
        }
        match r.peek().clone() {
            Token::End | Token::Eof | Token::Mark('}') => {}
            Token::Word(v) if v.starts_with(|c: char| c.is_ascii_digit()) => return Err(version(&here, &v)),
            _ => return Err(hinted(at, "one name to a line", format!("Several go in {{ }}, one to a line: from {source} import {{"))),
        }
        out.push((here, address(&name).unwrap_or_default(), at));
        if !many {
            return Ok(out);
        }
    }
}

/// A number or a yes/no when it's written as one; else the word. (`version` and a package's never are.)
fn plain(w: &str) -> Value {
    match w {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "none" => Value::Null,
        _ => {
            let digits = w.strip_prefix('-').unwrap_or(w);
            let whole = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && (digits == "0" || !digits.starts_with('0'));
            let decimal = digits.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()));
            match (whole, decimal) {
                (true, _) => w.parse::<i64>().map(Value::from).unwrap_or_else(|_| w.into()),
                (_, true) => w.parse::<f64>().map(Value::from).unwrap_or_else(|_| w.into()),
                _ => w.into(),
            }
        }
    }
}

fn data(n: &Node) -> Result<Value, Mistake> {
    Ok(match n {
        // (1.10 the number is 1.1: whichever was meant is said, never one taken for the other.)
        Node::Word(w) if plain(w).is_f64() && w.contains('.') && w.ends_with('0') && !w.ends_with(".0") => {
            return Err(Mistake { hint: Some(format!("As text it's \"{w}\", and as a number {}.", w.trim_end_matches('0'))), ..mistake(0, format!("{w} is a number that ends in 0, which would be lost")) });
        }
        Node::Word(w) => plain(w),
        Node::Text(s) => Value::String(s.clone()),
        Node::Tagged(t, s) => Value::Tagged(Box::new(TaggedValue { tag: Tag::new(t.clone()), value: Value::String(s.clone()) })),
        Node::List(l) => Value::Sequence(l.iter().map(|i| data(&i.node)).collect::<Result<_, _>>()?),
        Node::Rows(rows) => settings(rows, &|_, n, _| data(n))?,
    })
}

fn text(n: &Node) -> Option<&str> {
    match n {
        Node::Word(s) | Node::Text(s) => Some(s),
        _ => None,
    }
}

type Reads<'a> = &'a dyn Fn(&str, &Node, usize) -> Result<Value, Mistake>;

/// A block of settings: each line a name and its value, none twice.
fn settings(rows: &[Row], read: Reads) -> Result<Value, Mistake> {
    let mut out = Mapping::new();
    let mut lines = std::collections::HashMap::new();
    for r in rows {
        let name = text(&r.name).unwrap_or_default();
        let value = match r.values.as_slice() {
            [] => return Err(mistake(r.line, format!("{name} has no value"))),
            [v] => read(name, v, r.line).map_err(|m| if m.line == 0 { Mistake { line: r.line, ..m } } else { m })?,
            _ => return Err(hinted(r.line, format!("{name} takes one value"), "Several go in { }, one to a line.")),
        };
        if let Some(first) = lines.insert(name.to_string(), r.line) {
            return Err(hinted(r.line, format!("{name} is given twice, first on line {first}"), "Keep one."));
        }
        out.insert(name.into(), value);
    }
    Ok(Value::Mapping(out))
}

/// The set at `path`: names, one to a line, each once; one with a version or a setup of its own
/// is a `name: that`.
fn set(path: &[&str], n: &Node, line: usize) -> Result<Value, Mistake> {
    let word = path.last().copied().unwrap_or_default();
    let rows = match n {
        Node::Rows(rows) => rows,
        // (One way to write it: one more is one more line.)
        Node::Word(_) | Node::Text(_) => return Err(hinted(line, format!("{word} takes names in {{ }}, one to a line"), format!("{word} {{, {} on a line of its own, and }}.", text(n).unwrap_or_default()))),
        _ => return Err(hinted(line, format!("{word} takes names"), format!("{word} {{ ... }}, one to a line."))),
    };
    let mut out = Vec::new();
    let mut had = std::collections::HashSet::new();
    for r in rows {
        let name = text(&r.name).unwrap_or_default();
        if name == "true" || name == "false" {
            return Err(mistake(r.line, format!("{word} takes names, and {name} is a yes or no")));
        }
        // (Flags may well come twice: they're text.)
        if matches!(r.name, Node::Word(_)) && !had.insert(name.to_string()) {
            return Err(hinted(r.line, format!("{name} is in {word} twice"), "Keep one."));
        }
        out.push(member(path, r)?);
    }
    Ok(Value::Sequence(out))
}

/// One line of the set at `path`.
fn member(path: &[&str], r: &Row) -> Result<Value, Mistake> {
    let name = text(&r.name).unwrap_or_default();
    Ok(match r.values.as_slice() {
        [] => name.into(),
        // A version is what's written: 3.10 is no 3.1.
        [Node::Word(v)] => Value::Mapping([(name.into(), Value::from(v.as_str()))].into_iter().collect()),
        [Node::Rows(rows)] => {
            let inner: Vec<&str> = path.iter().copied().chain([name]).collect();
            Value::Mapping([(name.into(), settings(rows, &|k, n, l| under(&inner, k, n, l))?)].into_iter().collect())
        }
        [v] => Value::Mapping([(name.into(), data(v)?)].into_iter().collect()),
        _ => return Err(mistake(r.line, "one thing to a line")),
    })
}

/// The list called `word`, in the order it's written.
fn ordered(word: &str, n: &Node, line: usize) -> Result<Value, Mistake> {
    let wrong = |hint: String| hinted(line, format!("{word} is a list, in [ ]: its order counts"), hint);
    match n {
        Node::List(items) => items
            .iter()
            .map(|i| text(&i.node).map(Value::from).ok_or_else(|| mistake(i.line, format!("{word} has a name or text at each place"))))
            .collect::<Result<_, _>>()
            .map(Value::Sequence),
        Node::Word(w) => Err(wrong(format!("Write {word} [{w}]."))),
        Node::Text(t) => Err(wrong(format!("Write {word} [{}].", edit::quote(t)))),
        _ => Err(wrong(format!("Write {word} [ ... ], not {{ ... }}."))),
    }
}

fn word(kind: &str, name: &str, n: &Node, line: usize) -> Result<Value, Mistake> {
    if let Some((_, now)) = WAS.iter().find(|(was, _)| *was == name) {
        return Err(hinted(line, format!("{name} is YAML's word"), format!("Here it's {now}.")));
    }
    if SETS.contains(&name) {
        return set(&[name], n, line);
    }
    if holds_list(&[], name) {
        return ordered(name, n, line);
    }
    match (name, n) {
        ("desktop", Node::Rows(_)) => set(&[name], n, line),
        _ if kind == "agents" && AGENT_SETS.contains(&name) => set(&[name], n, line),
        ("functions", _) if kind == "package" => {
            let all = component::functions_in(std::slice::from_ref(n), line, "")?;
            serde_yaml::to_value(all).map_err(|e| mistake(line, e.to_string()))
        }
        ("version", Node::Word(v)) => Ok(v.as_str().into()),
        ("source", Node::Word(s)) if kind == "package" => {
            let key = if s.starts_with("./") || s.starts_with("../") { "path" } else { "url" };
            Ok(Value::Mapping([(key.into(), Value::from(s.as_str()))].into_iter().collect()))
        }
        (_, Node::Rows(rows)) => settings(rows, &|k, n, l| under(&[name], k, n, l)),
        _ => data(n),
    }
}

/// The value of `k` in the block at `path`: another program's settings, but for what nami knows.
fn under(path: &[&str], k: &str, n: &Node, line: usize) -> Result<Value, Mistake> {
    match (path, n) {
        // Each variable is text, whatever it looks like.
        (["environment" | "aliases" | "exports"] | ["services", _, "environment"], Node::Text(_) | Node::Tagged(..)) => data(n),
        (["users", _], _) if k == "without" => Err(hinted(line, "without is YAML's word", "Here it's exclude.")),
        (["services", _], _) if k == "env" => Err(hinted(line, "env is YAML's word", "Here it's environment.")),
        (["environment" | "aliases" | "exports"] | ["services", _, "environment"], _) => Err(hinted(line, format!("{k} needs text"), format!("Put it in quotes: {k} \"{}\"", text(n).unwrap_or("...")))),
        // (One key is its text; several, a set.)
        (["users", _], Node::Word(_) | Node::Text(_)) if k == "ssh-key" => data(n),
        // (An octal number, never the number 755.)
        (["files", _], Node::Word(m)) if k == "mode" => Ok(m.as_str().into()),
        // (3.10 is no 3.1.)
        (["packages", _], Node::Word(v)) if k == "version" => Ok(v.as_str().into()),
        _ => {
            let inner: Vec<&str> = path.iter().copied().chain([k]).collect();
            match n {
                _ if holds_set(path, k) && !was_controls(path, k, n) => set(&inner, n, line),
                _ if holds_list(path, k) => ordered(k, n, line),
                Node::Rows(rows) => settings(rows, &|k, n, l| under(&inner, k, n, l)),
                _ => data(n),
            }
        }
    }
}

/// Whether `n` is `controls` as it was until 0.55: `order [...]` and `off { ... }`.
fn was_controls(path: &[&str], k: &str, n: &Node) -> bool {
    path == ["namios"] && k == "controls" && matches!(n, Node::Rows(rows) if rows.iter().any(|r| matches!((text(&r.name), r.values.as_slice()), (Some("order"), [Node::List(_)]) | (Some("off"), [Node::Rows(_)]))))
}

/// A block of the file: `system laptop { ... }`, or a test and what it says.
struct Section {
    kind: String,
    title: String,
    /// Its own lines, without its `on` blocks.
    body: Node,
    on: Vec<on::Branch>,
    /// The names its own lines have by an import.
    uses: std::collections::HashSet<String>,
    line: usize,
    end: usize,
    /// Where its title is on its line.
    title_at: (usize, usize),
}

#[derive(Clone)]
struct Import {
    /// The name it has here, and the address nami reads it by.
    here: String,
    address: String,
    /// Its own line, and the lines of the whole `from ... import ...`.
    line: usize,
    all: (usize, usize),
}

struct File {
    imports: Vec<Import>,
    sections: Vec<Section>,
    /// The packages it names by their address itself, `aur:yay`, with no import.
    direct: std::collections::HashSet<String>,
}

fn file(src: &str) -> Result<File, Mistake> {
    let mut r = Reader { tokens: tokens(src)?, at: 0, deep: 0, takes_on: false, long: false, on: Vec::new() };
    let mut out = File { imports: Vec::new(), sections: Vec::new(), direct: Default::default() };
    loop {
        r.skip();
        let (t, line) = r.next();
        let kind = match t {
            Token::Eof => break,
            Token::Word(w) if w == "from" => {
                let these = import(&mut r, line)?;
                let end = r.ended();
                for (here, address, at) in these {
                    if out.imports.iter().any(|o| o.here == here) {
                        return Err(hinted(at, format!("{here} is imported twice"), "Give one another name: import ... as ..."));
                    }
                    out.imports.push(Import { here, address, line: at, all: (line, end) });
                }
                continue;
            }
            Token::Word(w) if KINDS.contains(&w.as_str()) => w,
            Token::Word(w) => return Err(hinted(line, format!("{w}: a file has a block named {}", KINDS.join(", ")), "It starts as `package hello {`.")),
            _ => return Err(mistake(line, format!("a file has a block named {}", KINDS.join(", ")))),
        };
        let title_at = (r.here().from, r.here().to);
        // (Two can go without one.)
        let title = match r.peek().clone() {
            Token::Mark('{') if NAMELESS.contains(&&*kind) => String::new(),
            _ => match r.next().0 {
            Token::Word(s) | Token::Text(s) => s,
            _ => return Err(mistake(line, format!("{kind} needs a name"))),
            },
        };
        // (nami reads one computer, person or package from a file; the checks have a file of their own.)
        if let Some(first) = out.sections.first().filter(|s| s.kind != kind || kind != "test") {
            return Err(hinted(line, format!("this file has a {} already", first.kind), format!("Put this {kind} in a file of its own.")));
        }
        if out.sections.iter().any(|s| s.title == title) {
            return Err(mistake(line, format!("there's a test {title:?} already")));
        }
        r.takes_on = on::takes_on(&kind);
        let mut body = r.value()?;
        let mut on = std::mem::take(&mut r.on);
        if let Node::Rows(rows) = &mut body {
            on::not_in(&kind, rows)?;
            if let Some(r) = rows.iter().find(|r| kind != "test" && matches!(r.values.last(), Some(Node::Rows(_))) && matches!(&r.name, Node::Word(w) if ["if", "else", "for", "data", "view"].contains(&w.as_str()))) {
                return Err(hinted(r.line, format!("a {kind} has no {}", text(&r.name).unwrap_or_default()), "Only a component has data, view, if, else and for. nami's other files say how things are, and nothing is worked out in them."));
            }
            rows.iter_mut().for_each(|r| by_name(&kind, r));
            its_roles(&kind, rows)?;
        }
        for b in &mut on {
            b.rows.iter_mut().for_each(|r| by_name(&kind, r));
            its_roles(&kind, &mut b.rows)?;
        }
        if kind != "test" && !matches!(body, Node::Rows(_)) {
            return Err(mistake(line, format!("{kind} {title} needs a {{ on its line")));
        }
        out.sections.push(Section { kind, title, body, on, uses: Default::default(), line, end: r.ended(), title_at });
    }
    let loose = src.starts_with(GENERATED);
    for s in out.sections.iter_mut().filter(|s| s.kind != "test") {
        if let Node::Rows(rows) = &mut s.body {
            resolve(&s.kind, &s.title, loose, rows, &out.imports, &mut s.uses, &mut out.direct)?;
        }
        for b in &mut s.on {
            resolve(&s.kind, &s.title, loose, &mut b.rows, &out.imports, &mut b.uses, &mut out.direct)?;
        }
    }
    let used = |i: &Import| out.sections.iter().any(|s| s.uses.contains(&i.here) || s.on.iter().any(|b| b.uses.contains(&i.here)));
    match out.imports.iter().find(|i| !used(i)) {
        Some(i) => Err(hinted(i.line, format!("{} is imported and never used", i.here), "List it under packages, or take the import out.")),
        None => Ok(out),
    }
}

/// `provides kernel { ... }` is `provides { kernel { ... } }`, a level less to read. A package's role
/// that needs nothing said is its name alone, there and in a `provides { ... }` of several.
fn by_name(kind: &str, r: &mut Row) {
    if text(&r.name) == Some("provides") && kind == "package" {
        if matches!(r.values.as_slice(), [Node::Word(_)]) {
            r.values.push(Node::Rows(Vec::new()));
        } else if let [Node::Rows(roles)] = r.values.as_mut_slice() {
            roles.iter_mut().filter(|r| r.values.is_empty()).for_each(|r| r.values.push(Node::Rows(Vec::new())));
        }
    }
    if text(&r.name) == Some("provides") && matches!(r.values.as_slice(), [Node::Word(_), Node::Rows(_)]) {
        let block = r.values.pop();
        let name = r.values.pop();
        if let (Some(name), Some(block)) = (name, block) {
            let (line, end) = (r.line, r.end);
            r.values.push(Node::Rows(vec![Row { name, values: vec![block], line, end, name_to: 0, value_from: 0, of_desktop: None }]));
        }
    }
}

/// A computer's desktop with a package of its own for a role: `desktop namios-desktop { shell dux }`
/// is `desktop namios-desktop` and `shell dux`, as they were written before 0.53 and YAML has them.
fn its_roles(kind: &str, rows: &mut Vec<Row>) -> Result<(), Mistake> {
    if kind != "system" {
        return Ok(());
    }
    let mut roles = Vec::new();
    for r in rows.iter_mut().filter(|r| text(&r.name) == Some("desktop")) {
        if let [Node::Rows(several)] = r.values.as_slice() {
            if let Some(d) = several.iter().find(|d| matches!(d.values.last(), Some(Node::Rows(_)))) {
                let d_name = text(&d.name).unwrap_or_default();
                return Err(hinted(d.line, format!("{d_name} has a block, among several desktops"), format!("A role is replaced on a computer with one desktop: desktop {d_name} {{ ... }}.")));
            }
        }
        if !matches!(r.values.as_slice(), [Node::Word(_) | Node::Text(_), Node::Rows(_)]) {
            continue;
        }
        let Some(Node::Rows(its)) = r.values.pop() else { continue };
        r.of_desktop = Some((r.line, r.end));
        for mut role in its {
            let word = text(&role.name).unwrap_or_default();
            if !ROLES.contains(&word) {
                return Err(hinted(role.line, format!("{word} isn't a role of a desktop"), format!("Its roles are {}, each with a package: shell dux.", ROLES.join(", "))));
            }
            if !matches!(role.values.as_slice(), [Node::Word(_) | Node::Text(_)]) {
                return Err(hinted(role.line, format!("{word} takes one package"), format!("Write {word} and the package's name.")));
            }
            role.of_desktop = r.of_desktop;
            roles.push(role);
        }
    }
    rows.extend(roles);
    Ok(())
}

/// The file as the value its YAML would be, on the computer it's read for ([`Facts::now`]). What's
/// wrong in an `on` block is said on every computer.
pub fn from_str(src: &str) -> Result<Value, Mistake> {
    // One that says what it shows has a language of its own in its block.
    if component::starts(src) {
        let p = component::first_mistake(src)?;
        let places: Vec<Value> = p.places.into_iter().map(Value::from).collect();
        return Ok(Value::Mapping([("name".into(), Value::from(p.name)), ("about".into(), p.about.into()), ("places".into(), places.into())].into_iter().collect()));
    }
    let f = file(src)?;
    let mut out = Mapping::new();
    for s in &f.sections {
        if s.kind == "test" {
            out.insert(s.title.as_str().into(), a_test(&s.title, &s.body, s.line)?);
            continue;
        }
        let Node::Rows(rows) = &s.body else { continue };
        if s.on.is_empty() {
            out.extend(mapping_of(&s.kind, &s.title, rows)?);
            continue;
        }
        mapping_of(&s.kind, "", rows)?;
        for b in &s.on {
            mapping_of(&s.kind, "", &b.rows)?;
        }
        s.agrees()?;
        out.extend(mapping_of(&s.kind, &s.title, &s.rows_on(&s.facts())?)?);
    }
    Ok(Value::Mapping(out))
}

/// The lines of a `kind` block named `title`, as YAML would have them.
fn mapping_of(kind: &str, title: &str, rows: &[Row]) -> Result<Mapping, Mistake> {
    let mut out = Mapping::new();
    let (tests, rows) = split_tests(rows)?;
    if let Some((_, row)) = tests.first().filter(|_| kind != "package") {
        return Err(hinted(row.line, format!("a {kind} has no tests of its own"), "What to check on a computer goes in a checks.nami, next to a package."));
    }
    if let Some((r, of)) = rows.iter().find_map(|r| Some((r, match text(&r.name)? { "mac" => "macos", "linux" => "linux", _ => return None }))).filter(|_| ["system", "user", "setup"].contains(&kind)) {
        return Err(hinted(r.line, format!("{} isn't a key", text(&r.name).unwrap_or_default()), format!("Lines for one kind of computer go in: on {of} {{ ... }}")));
    }
    let Value::Mapping(body) = settings(&rows, &|name, n, line| word(kind, name, n, line))? else { return Ok(out) };
    if let Some(key) = titled(kind, |k| body.contains_key(k)).filter(|_| !title.is_empty()) {
        out.insert(key.into(), title.into());
    }
    for (k, v) in body {
        out.insert(yaml_key(k.as_str().unwrap_or_default()).into(), v);
    }
    if !tests.is_empty() {
        let tests = tests.iter().map(|(title, r)| Ok((title.as_str().into(), a_test(title, &r.values[1], r.line)?))).collect::<Result<Mapping, Mistake>>()?;
        out.insert("test".into(), tests.into());
    }
    one_list(&mut out);
    inner_words(&mut out, false);
    Ok(out)
}

/// What a block's title is: the computer's name, or a built package's. (One that only sets things
/// up has its folder's, and a person their login's.)
fn titled(kind: &str, has: impl Fn(&str) -> bool) -> Option<&'static str> {
    match kind {
        "system" => Some("hostname"),
        "component" | "theme" | "style" | "design" => Some("name"),
        "package" if ["source", "install", "build", "patches", "version", "requires"].iter().any(|k| has(k)) => Some("name"),
        _ => None,
    }
}

fn yaml_key(word: &str) -> &str {
    YAML.iter().find(|(here, _)| *here == word).map_or(word, |(_, y)| y)
}

/// `test `command` "what it says"`, or by a name: `test "it runs" { command ... expect ... }`.
fn a_test(title: &str, body: &Node, line: usize) -> Result<Value, Mistake> {
    Ok(match body {
        Node::Text(expect) => Value::Mapping([("run".into(), Value::from(title)), ("expect".into(), expect.as_str().into())].into_iter().collect()),
        Node::Rows(rows) => {
            let Value::Mapping(m) = settings(rows, &|k, n, l| match (k, n) {
                ("command" | "expect", Node::Text(_)) => data(n),
                ("command" | "expect", _) => Err(hinted(l, format!("{k} needs text"), format!("Put it in quotes: {k} \"{}\"", text(n).unwrap_or("...")))),
                _ => Err(hinted(l, format!("a test has no {k}"), "It has command, and expect: what it has to say.")),
            })?
            else {
                return Err(mistake(line, "a test is a command and the text it has to say"));
            };
            if let Some(k) = ["command", "expect"].iter().find(|k| !m.contains_key(**k)) {
                return Err(mistake(line, format!("the test {title:?} has no {k}")));
            }
            m.into_iter().map(|(k, v)| (if k == "command" { "run".into() } else { k }, v)).collect::<Mapping>().into()
        }
        _ => return Err(mistake(line, "a test is a command and the text it has to say")),
    })
}

/// A package's own tests among its lines, by their titles, and the rest.
fn split_tests(rows: &[Row]) -> Result<(Vec<(String, &Row)>, Vec<Row>), Mistake> {
    let (mut tests, mut rest): (Vec<(String, &Row)>, Vec<Row>) = (Vec::new(), Vec::new());
    for r in rows {
        if text(&r.name) != Some("test") {
            rest.push(r.clone());
            continue;
        }
        let [Node::Word(title) | Node::Text(title), _] = r.values.as_slice() else {
            return Err(hinted(r.line, "a test is a command and the text it has to say", "test `hello` \"Hello\", or test \"says hello\" { command ... expect ... }"));
        };
        if tests.iter().any(|(t, _)| t == title) {
            return Err(mistake(r.line, format!("there's a test {title:?} already")));
        }
        tests.push((title.clone(), r));
    }
    Ok((tests, rest))
}

/// A nami file's text, in either language, as what's wanted of it. (For what reads one apart from
/// [`crate::yaml_text::from_str`], which reads both too.)
pub fn read<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, serde_yaml::Error> {
    if !is(text) {
        return serde_yaml::from_str(text);
    }
    serde_yaml::from_value(from_str(text).map_err(|m| <serde_yaml::Error as serde::de::Error>::custom(m))?)
}

/// Where a file's secrets are: each `secret "..."`, from its `secret` to the end of its text, by
/// byte, with its line, how far in the line is, and what it says.
pub fn secrets(src: &str) -> Result<Vec<(usize, usize, usize, usize, String)>, Mistake> {
    let starts: Vec<usize> = std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let all = tokens(src)?;
    let mut out = Vec::new();
    let mut lists = 0;
    for (i, t) in all.iter().enumerate() {
        match t.token {
            Token::Mark('[') => lists += 1,
            Token::Mark(']') => lists -= 1,
            _ => {}
        }
        // (At the start of a line it's a name, a setting called secret; but in a list a value.)
        let named = lists == 0 && (i == 0 || matches!(all[i - 1].token, Token::End | Token::Mark('{')));
        let (Token::Word(w), Some(At { token: Token::Text(said), end, to, .. })) = (&t.token, all.get(i + 1)) else { continue };
        if w == "secret" && !named {
            let row = &src[starts[t.line - 1]..];
            let pad = row.len() - row.trim_start_matches([' ', '\t']).len();
            out.push((starts[t.line - 1] + t.from, starts[end - 1] + to, t.line, pad, said.clone()));
        }
    }
    Ok(out)
}

/// What points the programs of a package made ready elsewhere at their libraries.
const READY: &str = "autoPatchelfHook";

/// What a package made ready elsewhere requires, it may also open as it runs, and that can't be
/// seen in it: it finds all of it. Worked out from the one list, whenever that changes. (Another
/// says those itself: `runtime-requires`.)
pub fn one_list(package: &mut Mapping) {
    let runs = package.get("deps").and_then(Value::as_sequence).filter(|all| all.iter().any(|d| d == READY)).map(|all| all.iter().filter(|d| *d != READY).cloned().collect::<Vec<Value>>());
    if let Some(runs) = runs {
        package.insert("runtime-deps".into(), runs.into());
    }
}

type Is = fn(&str) -> bool;
/// nami's own; those that are nixpkgs' program with its setup; and what's nixpkgs' unless it says.
static OURS: std::sync::OnceLock<(Is, Is, Is)> = std::sync::OnceLock::new();

/// Which names are nami's own packages, and which of those are only the setup of nixpkgs' program of
/// that name: in YAML a name alone is one of those, or else nixpkgs'. (Said once; until it
/// is, none is.)
pub fn ours_are(is: Is, sets_up: Is, in_nixpkgs: Is) {
    let _ = OURS.set((is, sets_up, in_nixpkgs));
}

fn is_ours(name: &str) -> bool {
    OURS.get().is_some_and(|(is, ..)| is(name.split('@').next().unwrap_or(name)))
}

/// `nixpkgs:ripgrep` is `ripgrep`: the catalog's packages are nixpkgs', and the prefix only
/// says so. Anything else stays as it is: `github:`, `flathub:`, paths and URLs.
pub fn strip_nixpkgs(name: &str) -> &str {
    match name.strip_prefix("nixpkgs:") {
        Some(rest) if !rest.is_empty() && !rest.contains(':') && !rest.starts_with(['.', '/', '~', '@', '-']) => rest,
        _ => name,
    }
}

/// A name someone gives (`vscode`, `nixpkgs:docker`) as a file in the language has it: nixpkgs'
/// where nixpkgs has it too, and with nami's setup of it.
pub fn from_nixpkgs(given: &str) -> String {
    let name = strip_nixpkgs(given);
    if !is_set_up(name) && is_ours(name) && in_nixpkgs(name) {
        format!("nixpkgs:{name}")
    } else if is_set_up(name) {
        name.to_string()
    } else {
        given.to_string()
    }
}

fn in_nixpkgs(name: &str) -> bool {
    OURS.get().is_none_or(|(.., is)| is(name.split('@').next().unwrap_or(name)))
}

/// Whether nami has the setup of nixpkgs' `name`, which comes with it.
fn is_set_up(name: &str) -> bool {
    OURS.get().is_some_and(|(_, sets_up, _)| sets_up(name.split('@').next().unwrap_or(name)))
}

/// nixpkgs' program that `name`, as YAML has it in `packages`, is without the setup nami has for
/// it: `docker { exclude setup }`. (In the package that is the setup, `title`, that goes unsaid.)
fn alone<'a>(kind: &str, title: &str, word: &str, name: &'a str) -> Option<&'a str> {
    name.strip_prefix("nixpkgs:").filter(|n| word == "packages" && !matches!(kind, "project" | "service") && *n != title && is_set_up(n))
}

/// `address` (`nixpkgs:firefox`, `../packages/lint`) as `word` has it in YAML.
fn in_yaml(kind: &str, title: &str, word: &str, address: &str) -> String {
    if word == "services" {
        return if address.starts_with("nami:") { address.to_string() } else { format!("{address}.nami") };
    }
    match address.split_once(':') {
        // A program with the setup nami has for it. (What a package builds with is the program alone.)
        Some(("nixpkgs", n)) if alone(kind, title, word, address).is_some() => if kind == "package" { format!("nami:{n}") } else { n.to_string() },
        // A package's `packages:` have the catalog's by name, and nami's by where they are.
        Some(("nixpkgs", n)) if word == "packages" && !matches!(kind, "project" | "service") && is_ours(n) => format!("nixpkgs:{n}"),
        Some(("nixpkgs", n)) => n.to_string(),
        // (A project's and a service's too: a name alone there is nixpkgs'.)
        Some(("nami", n)) if matches!(kind, "package" | "project" | "service") && word == "packages" => format!("nami:{n}"),
        Some(("nami", n)) if word.ends_with("requires") => format!("../{n}"),
        Some(("nami", n)) => n.to_string(),
        _ => address.to_string(),
    }
}

/// The package `name` as the file `text` reads it in its lists: `nixpkgs:gimp` and `gimp` are one
/// there, by its import. (nixpkgs' docker without its setup stays said, but for one person's file,
/// which has no setup of it.)
#[allow(dead_code)] // (nami's edits ask.)
pub fn named_in(text: &str, name: &str) -> String {
    let (kind, title) = file(text).ok().and_then(|f| f.sections.into_iter().next().map(|s| (s.kind, s.title))).unwrap_or_default();
    if kind != "user" && alone(&kind, &title, "packages", name).is_some() {
        return name.to_string();
    }
    in_yaml(&kind, &title, "packages", &address_of(&kind, "packages", name))
}

/// Whether what's in `word` is imported: packages, and the files a project's services are.
fn is_imported(kind: &str, word: &str) -> bool {
    // (`shell`: a computer's is a package, a person's has lines in it.)
    PACKAGES.contains(&word) || kind == "project" && word == "services" || kind == "system" && word == "shell"
}

/// The address of what YAML has as `name` there.
fn address_of(kind: &str, word: &str, name: &str) -> String {
    if word == "services" {
        return name.strip_suffix(".nami").unwrap_or(name).to_string();
    }
    let theirs = match word {
        "packages" => matches!(kind, "package" | "project" | "service"),
        "requires" | "runtime-requires" | "extends" | "tools" => true,
        _ => false,
    };
    if let Some(n) = name.strip_prefix("nami:").filter(|n| is_set_up(n)) {
        format!("nixpkgs:{n}")
    } else if is_addressed(word, name) {
        name.to_string()
    } else if !theirs && is_ours(name) && !is_set_up(name) {
        format!("nami:{name}")
    } else {
        format!("nixpkgs:{name}")
    }
}

/// Whether `name` says itself where it is: a source in front, a folder, a file. (Or is a service,
/// `exclude cups.service`.)
fn is_addressed(word: &str, name: &str) -> bool {
    name.contains(':') || name.starts_with(['.', '/', '~']) || name.contains(".nami") || word == "exclude" && [".service", ".socket", ".timer", ".path", ".target", ".mount"].iter().any(|u| name.ends_with(u))
}

/// The packages a block names, as YAML has them: each by the import that brought it. `direct`:
/// those the file names by their address itself.
fn resolve(kind: &str, title: &str, loose: bool, rows: &mut [Row], imports: &[Import], used: &mut std::collections::HashSet<String>, direct: &mut std::collections::HashSet<String>) -> Result<(), Mistake> {
    let mut one = |word: &str, node: &mut Node, line: usize| -> Result<(), Mistake> {
        let (Node::Word(name) | Node::Text(name)) = node else { return Ok(()) };
        if let Some(i) = imports.iter().find(|i| i.here == *name) {
            used.insert(i.here.clone());
            if let Some(n) = i.address.strip_prefix("nami:").filter(|n| word != "services" && is_set_up(n)) {
                return Err(hinted(i.line, format!("{n} is nixpkgs' program"), format!("Import it from there, and its setup comes with it: from nixpkgs import {n}")));
            }
            *node = Node::Word(in_yaml(kind, title, word, &i.address));
        } else if is_addressed(word, name) {
            direct.insert(name.clone());
        } else if word == "services" {
            // One the project says itself, here: `web { run "npm start" }`.
        } else if loose {
            // (Said by the file: the whole computer in one, which nami writes and nobody edits.)
        } else {
            let at = if !in_nixpkgs(name) && matches!(kind, "system" | "user" | "setup") { "nami" } else { "nixpkgs" };
            return Err(hinted(line, format!("{name}: where is it from?"), format!("Import it at the top: from {at} import {name}")));
        }
        Ok(())
    };
    let mut names = |word: &str, r: &mut Row| -> Result<(), Mistake> {
        match r.values.as_mut_slice() {
            [Node::Rows(of)] => {
                for m in of {
                    // (`cask [ ... ]`: a source's own, by its name.)
                    let group = matches!(m.values.as_slice(), [Node::List(_)]) && text(&m.name).is_some_and(|n| SOURCES.contains(&n));
                    if !group {
                        one(word, &mut m.name, m.line)?;
                        without_setup(kind, title, word, m)?;
                    }
                }
                Ok(())
            }
            [node] => one(word, node, r.line),
            [] => Ok(()),
            _ => Err(hinted(r.line, format!("{word} has more than a name on its line"), format!("One with a version or a setup goes in {{ }}, on a line of its own: {word} {{ ... }}."))),
        }
    };
    for r in rows {
        let word = text(&r.name).unwrap_or_default().to_string();
        // `extends syncthing 2.1`, which YAML has as syncthing@2.1.
        if let ("extends", [Node::Word(_), Node::Word(v)]) = (word.as_str(), r.values.as_slice()) {
            let v = v.clone();
            let mut alone = Row { values: vec![r.values[0].clone()], ..r.clone() };
            names("extends", &mut alone)?;
            r.values[0] = alone.values.remove(0);
            let name = text(&r.values[0]).unwrap_or_default().to_string();
            r.values = vec![Node::Word(format!("{name}@{v}"))];
            continue;
        }
        if is_imported(kind, &word) && word != "tools" {
            names(&word, r)?;
            // What a project's own service runs with.
            if let ("services", [Node::Rows(of)]) = (word.as_str(), r.values.as_mut_slice()) {
                for m in of {
                    let [Node::Rows(its)] = m.values.as_mut_slice() else { continue };
                    for o in its.iter_mut().filter(|o| text(&o.name) == Some("packages")) {
                        names("packages", o)?;
                    }
                }
            }
        } else if word == "files" {
            // What makes a file: its `tools`, and the packages it's made from.
            let [Node::Rows(files)] = r.values.as_mut_slice() else { continue };
            for f in files {
                let [Node::Rows(of)] = f.values.as_mut_slice() else { continue };
                for o in of.iter_mut().filter(|o| text(&o.name).is_some_and(|n| FILE_SETS.contains(&n))) {
                    names("tools", o)?;
                }
            }
        }
    }
    Ok(())
}

/// `docker { exclude setup }`: nixpkgs' program alone, as `nixpkgs:docker` is in YAML.
fn without_setup(kind: &str, title: &str, word: &str, m: &mut Row) -> Result<(), Mistake> {
    let [Node::Rows(of)] = m.values.as_mut_slice() else { return Ok(()) };
    let Some(at) = of.iter().position(|r| word == "packages" && text(&r.name) == Some("exclude")) else { return Ok(()) };
    let line = of[at].line;
    if !matches!(of[at].values.as_slice(), [v] if text(v) == Some("setup")) {
        return Err(hinted(line, "a package's exclude is for its setup", "Write exclude setup, for the program alone. Packages and services to leave out go in the file's own exclude."));
    }
    let name = text(&m.name).unwrap_or_default();
    let program = name.strip_prefix("nixpkgs:").or(name.strip_prefix("nami:")).unwrap_or(name);
    let it = format!("nixpkgs:{program}");
    if OURS.get().is_some() && alone(kind, title, word, &it).is_none() {
        return Err(hinted(line, format!("nami has no setup for {program}"), "Take the line out: it's the program alone already."));
    }
    m.name = Node::Word(it);
    of.remove(at);
    if of.is_empty() {
        m.values.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(s: &str) -> Value {
        crate::yaml_text::from_str(s).unwrap()
    }
    fn wrong(s: &str) -> (usize, String) {
        let m = from_str(s).unwrap_err();
        (m.line, m.message)
    }

    /// A program from a repository's releases, and what's in a repository, told apart.
    #[test]
    fn releases_and_whats_in_a_repository() {
        let v = from_str("from github import sharkdp/bat\nfrom gitlab import gitlab-org/cli as glab\nfrom forgejo import codeberg.org/mergiraf/mergiraf\nfrom github.com/ada/nami-packages import fzf\n\nuser ada {\n\tpackages {\n\t\tbat\n\t\tglab 1.50\n\t\tmergiraf\n\t\tfzf\n\t}\n}\n").unwrap();
        assert_eq!(v, yaml("packages:\n  - github:sharkdp/bat\n  - gitlab:gitlab-org/cli: \"1.50\"\n  - forgejo:codeberg.org/mergiraf/mergiraf\n  - github:ada/nami-packages/packages/fzf\n"));
        let hint = |import: &str| {
            let m = from_str(&format!("{import}\nuser ada {{\n\tpackages {{\n\t\tx\n\t}}\n}}\n")).unwrap_err();
            format!("{} | {}", m.message, m.hint.unwrap_or_default())
        };
        assert_eq!(hint("from github import ada/nami-packages/packages/x"), "from github imports a repository's releases, written owner/repo, and ada/nami-packages/packages/x is a package in one | A package in a repository: from github.com/ada/nami-packages import x");
        assert!(hint("from github import bat").contains("bat isn't a repository on GitHub | Its releases are imported as owner/repo"));
        assert!(hint("from forgejo import owner/repo").contains("doesn't say its server"));
        assert!(hint("from gitlab import cli").contains("isn't a project on GitLab"));
        assert!(hint("from github.com import sharkdp/bat").contains("A repository's releases: from github import owner/repo"));
        assert!(hint("from gitlab.com/gitlab-org/cli import glab").contains("from gitlab import gitlab-org/cli"));
        assert!(hint("from codeberg.org/mergiraf/mergiraf import mergiraf").contains("from forgejo import codeberg.org/mergiraf/mergiraf"));
        assert!(hint("from github import sharkdp/bat@0.27").contains("an import has no version | It goes where the package is listed: bat 0.27"));
        // On a line: a release's version, a repository's commit.
        assert_eq!(versioned("github:sharkdp/bat@0.27"), Some(("github:sharkdp/bat", "0.27")));
        assert_eq!(versioned("github:alice/os/gaming.nami@v2"), None);
        assert_eq!(versioned("github:acme/tools@v2#greet"), None);
        assert_eq!(import_of("github:ada/tools/packages/lint"), Some(("github.com/ada/tools".into(), "lint".into(), "lint".into())));
    }

    #[test]
    fn a_computer_is_the_value_its_yaml_is() {
        let here = r#"
// Ada's laptop.
from ./desktops import hyprland-desktop
from github.com/shiolabs/nami-packages import {
	miniflux
	atuin as history
}
from nixpkgs import {
	firefox
	python3
	git
	printing
}

system laptop {
	timezone Europe/Copenhagen
	packages {
		firefox
		python3 3.10
		hyprland-desktop
		miniflux
		history
		git {
			~/.gitconfig {
				user { name "Ada Lovelace" }
			}
		}
	}
	exclude {
		printing
	}
	environment {
		LEVEL "010"
	}
	files {
		/etc/hello {
			mode 0755
			content `
				#!/bin/sh

				  echo "`hostname`"
				`
		}
		/etc/list.json { sizes [1 2.5 "3"] }
	}
}
"#;
        assert!(is(here));
        let there = "hostname: laptop\ntimezone: Europe/Copenhagen\npackages:\n  - firefox\n  - python3: 3.10\n  - ./desktops/hyprland-desktop\n  - github:shiolabs/nami-packages/packages/miniflux\n  - github:shiolabs/nami-packages/packages/atuin\n  - git:\n      ~/.gitconfig:\n        user:\n          name: Ada Lovelace\nwithout:\n  - printing\nenv:\n  LEVEL: \"010\"\nfiles:\n  /etc/hello:\n    mode: \"0755\"\n    content: |\n      #!/bin/sh\n\n        echo \"`hostname`\"\n  /etc/list.json:\n    sizes: [1, 2.5, \"3\"]\n";
        assert_eq!(from_str(here).unwrap(), yaml(there));
    }

    #[test]
    fn a_package_has_one_list_of_what_it_requires() {
        let p = from_str("from nixpkgs import {\n\tautoPatchelfHook\n\tlibgcc.lib\n}\npackage bat-bin {\n\tversion 0.27\n\tsource https://example.org/bat.tar.gz\n\trequires {\n\t\tautoPatchelfHook\n\t\tlibgcc.lib\n\t}\n}\n").unwrap();
        assert_eq!(p, yaml("name: bat-bin\nversion: 0.27\nsource:\n  url: https://example.org/bat.tar.gz\ndeps:\n  - autoPatchelfHook\n  - libgcc.lib\nruntime-deps:\n  - libgcc.lib\n"));
        let p = from_str("from nixpkgs import zlib\npackage tool {\n\tsource ./src\n\trequires {\n\t\tzlib\n\t}\n}\n").unwrap();
        assert_eq!(p, yaml("name: tool\nsource:\n  path: ./src\ndeps:\n  - zlib\n"));
        // One that only sets things up is named by its folder, as in YAML.
        assert_eq!(from_str("from nixpkgs import jq\npackage look {\n\tpackages {\n\t\tjq\n\t}\n}\n").unwrap(), yaml("packages:\n  - jq\n"));
    }

    #[test]
    fn a_folder_above_is_one_too() {
        let p = |s: &str| from_str(&format!("from {s} import vpn\nuser a {{\n\tpackages {{\n\t\tvpn\n\t}}\n}}\n"));
        for (from, at) in [("..", "../vpn"), (".", "./vpn"), ("../shared/", "../shared/vpn")] {
            assert_eq!(p(from).unwrap(), yaml(&format!("packages:\n  - {at}\n")));
        }
        assert!(p("shared").is_err() && p("github.com/ada").is_err() && p("https://github.com/a/b").is_err());
    }

    #[test]
    fn a_package_has_several_roles() {
        let p = "package bar {\n\tprovides {\n\t\tdesktop\n\t\tshell {\n\t\t\tservice bar\n\t\t}\n\t\tnotifications\n\t}\n}\n";
        let v = from_str(p).unwrap();
        assert_eq!(v, yaml("provides:\n  desktop: {}\n  shell:\n    service: bar\n  notifications: {}\n"));
        assert_eq!(edit::put(p, &v).unwrap(), p, "as it was");
        let mut w = v.clone();
        w["provides"].as_mapping_mut().unwrap().insert("lock-screen".into(), yaml("command: lock it"));
        let got = edit::put(p, &w).unwrap();
        assert_eq!(from_str(&got).unwrap(), w, "{got}");
        assert!(got.contains("\t\tnotifications\n") && got.contains("\t\tlock-screen {\n\t\t\tcommand \"lock it\"\n\t\t}\n"), "{got}");
        assert_eq!(from_str("package d {\n\tprovides desktop\n}\n").unwrap(), yaml("provides:\n  desktop: {}\n"));
        // Only a role is its name alone.
        assert!(from_str("package d {\n\tprovides {\n\t\tshell {\n\t\t\tservice\n\t\t}\n\t}\n}\n").unwrap_err().to_string().contains("has no value"));
    }

    #[test]
    fn a_computer_picks_a_role() {
        let t = "from nami import namios-desktop\nfrom ./packages import dux\n\nsystem x {\n\tdesktop namios-desktop\n\tshell dux\n\tlock-screen dux\n}\n";
        let v = from_str(t).unwrap();
        assert_eq!((v["shell"].as_str(), v["lock-screen"].as_str()), (Some("./packages/dux"), Some("./packages/dux")));
        // In the desktop's block it's the same.
        let within = "from nami import namios-desktop\nfrom ./packages import dux\n\nsystem x {\n\tdesktop namios-desktop {\n\t\tshell dux\n\t\tlock-screen dux\n\t}\n}\n";
        assert_eq!(from_str(within).unwrap(), v);
        assert_eq!((edit::put(within, &v).unwrap(), edit::put(t, &v).unwrap()), (within.to_string(), t.to_string()), "each stays as it's written");
        // A person's shell is their lines.
        let mine = "user ada {\n\tshell {\n\t\tzsh \"echo\"\n\t}\n}\n";
        assert_eq!(from_str(mine).unwrap(), yaml("shell:\n  zsh: echo\n"));
        assert_eq!(edit::put(mine, &from_str(mine).unwrap()).unwrap(), mine);
        // Written with its import, as `nami config` does.
        let mut w = from_str("from nixpkgs import firefox\n\nsystem x {\n\tpackages {\n\t\tfirefox\n\t}\n}\n").unwrap();
        w.as_mapping_mut().unwrap().insert("shell".into(), "./packages/dux".into());
        let got = edit::put("from nixpkgs import firefox\n\nsystem x {\n\tpackages {\n\t\tfirefox\n\t}\n}\n", &w).unwrap();
        assert!(got.contains("from ./packages import dux\n") && got.contains("shell") && got.lines().any(|l| l.split_whitespace().eq(["shell", "dux"])), "{got}");
    }

    #[test]
    fn a_desktops_block_is_edited_in_place() {
        let head = "from nami import {\n\tnamios-base\n\tnamios-desktop\n}\nfrom ./packages import {\n\tdux\n\ttoasts\n}\n\n";
        let t = format!("{head}system x {{\n\tpackages {{\n\t\tnamios-base\n\t}}\n\tdesktop namios-desktop {{ // mine\n\t\t// the bar\n\t\tshell dux // Dux\n\t\tnotifications toasts\n\t}}\n\ttimezone UTC\n}}\n");
        let v = from_str(&t).unwrap();
        let with = |f: &dyn Fn(&mut Mapping)| {
            let mut w = v.clone();
            f(w.as_mapping_mut().unwrap());
            let got = edit::put(&t, &w).unwrap();
            assert_eq!(from_str(&got).unwrap(), w, "{got}");
            assert_eq!(edit::put(&got, &w).unwrap(), got, "once");
            got
        };
        // One changed, one more, one less, and all of them gone: the rest and its comments stay.
        let got = with(&|m| drop(m.insert("notifications".into(), "./packages/dux".into())));
        assert!(got.contains("\tdesktop namios-desktop { // mine\n\t\t// the bar\n\t\tshell dux // Dux\n\t\tnotifications dux\n\t}\n"), "{got}");
        let got = with(&|m| drop(m.insert("lock-screen".into(), "./packages/dux".into())));
        assert!(got.contains("\t\tnotifications toasts\n\t\tlock-screen dux\n\t}\n\ttimezone UTC\n"), "{got}");
        let got = with(&|m| drop(m.shift_remove("notifications")));
        assert!(got.contains("{ // mine\n\t\t// the bar\n\t\tshell dux // Dux\n\t}\n") && !got.contains("toasts"), "{got}");
        let got = with(&|m| ["shell", "notifications"].iter().for_each(|k| drop(m.shift_remove(*k))));
        assert!(got.contains("\n\tdesktop namios-desktop // mine\n\ttimezone UTC\n") && !got.contains("dux"), "{got}");
        let got = with(&|m| drop(m.insert("desktop".into(), "niri-desktop".into())));
        assert!(got.contains("\tdesktop niri-desktop { // mine\n\t\t// the bar\n"), "{got}");
        let got = with(&|m| ["desktop", "shell", "notifications"].iter().for_each(|k| drop(m.shift_remove(*k))));
        assert!(!got.contains("desktop") && !got.contains("mine"), "{got}");
        // Several desktops have no block: each role is a line of the computer's.
        let got = with(&|m| drop(m.insert("desktop".into(), yaml("- namios-desktop\n- niri-desktop\n"))));
        assert!(got.contains("\n\tshell dux\n"), "{got}");
        // The first role of a desktop without any opens the block, and a new file has it so.
        let bare = "from nami import namios-desktop\n\nsystem x {\n\tdesktop namios-desktop // mine\n\ttimezone UTC\n}\n";
        let mut w = from_str(bare).unwrap();
        w.as_mapping_mut().unwrap().insert("shell".into(), "./packages/dux".into());
        let got = edit::put(bare, &w).unwrap();
        assert_eq!(from_str(&got).unwrap(), w, "{got}");
        assert!(got.contains("\tdesktop namios-desktop { // mine\n\t\tshell dux\n\t}\n\ttimezone UTC\n"), "{got}");
        let got = edit::put("system x {\n}\n", &w).unwrap();
        assert!(got.contains("\tdesktop namios-desktop {\n\t\tshell dux\n\t}\n"), "{got}");
        // On one line, or with nothing in it, it stays as it is too.
        for t in ["{ shell dux }", "{\n\t}"] {
            let from = if t.contains("dux") { "from ./packages import dux\n" } else { "" };
            let t = format!("from nami import namios-desktop\n{from}\nsystem x {{\n\tdesktop namios-desktop {t}\n}}\n");
            let mut w = from_str(&t).unwrap();
            assert_eq!(edit::put(&t, &w).unwrap(), t);
            w.as_mapping_mut().unwrap().insert("lock-screen".into(), "./packages/dux".into());
            let got = edit::put(&t, &w).unwrap();
            assert!(from_str(&got).unwrap() == w && got.contains("\t\tlock-screen dux\n\t}\n"), "{got}");
        }
        // And in an `on` block.
        let on = "from nami import namios-desktop\nfrom ./packages import dux\n\nsystem x {\n\ttimezone UTC\n\ton linux {\n\t\tdesktop namios-desktop {\n\t\t\tshell dux\n\t\t}\n\t}\n}\n";
        let v = raw(on).unwrap();
        assert_eq!(edit::put_raw(on, &v).unwrap(), on);
        for (t, says) in [
            ("desktop namios-desktop {\n\t\tpackages dux\n\t}", "packages isn't a role of a desktop"),
            ("desktop namios-desktop {\n\t\tshell {\n\t\t\tdux\n\t\t}\n\t}", "shell takes one package"),
            ("desktop namios-desktop {\n\t\tshell dux\n\t}\n\tshell dux", "shell is given twice"),
            ("desktop {\n\t\tnamios-desktop {\n\t\t\tshell dux\n\t\t}\n\t\tniri-desktop\n\t}", "among several desktops"),
        ] {
            let e = from_str(&format!("from nami import namios-desktop\nfrom ./packages import dux\n\nsystem x {{\n\t{t}\n}}\n")).unwrap_err().to_string();
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn a_desktop_of_before_is_written_as_roles() {
        let old = "from nixpkgs import sway\n\n// Ours.\npackage d {\n\tprovides desktop {\n\t\tsession      sway\n\t\tlock-command \"swaylock -f\"\n\t}\n\tpackages {\n\t\tsway // a compositor\n\t}\n}\n";
        let now = edit::desktop_roles(old).unwrap().unwrap();
        assert_eq!(now, "from nixpkgs import sway\n\n// Ours.\npackage d {\n\tprovides {\n\t\tdesktop\n\t\tcompositor {\n\t\t\tsession \"sway\"\n\t\t}\n\t\tlock-screen {\n\t\t\tcommand \"swaylock -f\"\n\t\t}\n\t}\n\tpackages {\n\t\tsway // a compositor\n\t}\n}\n");
        assert_eq!(edit::desktop_roles(&now).unwrap(), None, "once");
        assert_eq!(edit::desktop_roles("package k {\n\tprovides kernel {\n\t\tpackage-set linux_zen\n\t}\n}\n").unwrap(), None);
        // Its comments stay with what they're about.
        let old = "package d {\n\tprovides desktop {\n\t\t// As sway.desktop has it.\n\t\tsession sway  // sway's\n\t\tlock-command \"x http://y\"  // locks\n\t\t// The end.\n\t}\n}\n";
        let now = edit::desktop_roles(old).unwrap().unwrap();
        assert!(now.contains("\t\tcompositor {\n\t\t\t// As sway.desktop has it.\n\t\t\tsession \"sway\"  // sway's\n"), "{now}");
        assert!(now.contains("\t\tlock-screen {\n\t\t\t// The end.\n\t\t\tcommand \"x http://y\"  // locks\n"), "{now}");
        assert!(from_str(&now).is_ok());
    }

    #[test]
    fn a_package_provides_a_desktop_and_a_computer_picks_it() {
        let p = "from nixpkgs import hyprland\n\npackage hyprland-desktop {\n\tprovides desktop {\n\t\tsession      hyprland\n\t\tlock-command \"hyprlock\"\n\t}\n\tpackages {\n\t\thyprland\n\t}\n}\n";
        let v = from_str(p).unwrap();
        assert_eq!(v, yaml("provides:\n  desktop:\n    session: hyprland\n    lock-command: hyprlock\npackages:\n  - hyprland\n"));
        assert_eq!(put(p, &v).unwrap(), p);
        let mut w = v.clone();
        w["provides"]["desktop"]["session"] = "sway".into();
        assert_eq!(put(p, &w).unwrap(), p.replace("session      hyprland", "session      \"sway\""));
        assert_eq!(put("package hyprland-desktop {\n}\n", &v).unwrap(), p.replace("session      hyprland", "session \"hyprland\""));
        let c = "from ./desktops import hyprland-desktop\n\nsystem x {\n\tdesktop hyprland-desktop\n}\n";
        let v = from_str(c).unwrap();
        assert_eq!(v, yaml("hostname: x\ndesktop: ./desktops/hyprland-desktop\n"));
        assert_eq!(put(c, &v).unwrap(), c);
        assert_eq!(put(c, &yaml("hostname: x\ndesktop: sway\n")).unwrap(), "from nixpkgs import sway\n\nsystem x {\n\tdesktop sway\n}\n");
        assert_eq!(from_str("from nixpkgs import {\n\ta\n\tb\n}\nsystem x {\n\tdesktop {\n\t\ta\n\t\tb\n\t}\n}\n").unwrap()["desktop"], yaml("- a\n- b\n"));
    }

    #[test]
    fn checks_are_tests() {
        let t = from_str("test `rg --version` \"ripgrep\"\ntest \"it runs\" {\n\tcommand `systemctl is-active x`\n\texpect  \"^active\"\n}\n").unwrap();
        assert_eq!(t, yaml("rg --version:\n  run: rg --version\n  expect: ripgrep\nit runs:\n  run: systemctl is-active x\n  expect: ^active\n"));
    }

    #[test]
    fn from_every_source() {
        let text = "// Ada's.\nfrom flathub import org.gimp.GIMP as gimp\nfrom npm import {\n\tprettier\n\t@biomejs/biome as biome\n}\nfrom nixpkgs import git\n\nuser ada {\n\tpackages {\n\t\tgit\n\t\tgimp\n\t\tprettier\n\t\tbiome 2.1\n\t\taur:yay  // still read\n\t}\n}\n";
        let v = from_str(text).unwrap();
        assert_eq!(v["packages"], yaml("- git\n- flathub:org.gimp.GIMP\n- npm:prettier\n- \"npm:@biomejs/biome\": \"2.1\"\n- aur:yay\n"));
        assert_eq!(put(text, &v).unwrap(), text, "one written with its source in front stays");
        // One added brings its import: into the place's own when it has several, else a line.
        let with = |more: &[&str]| {
            let mut w = v.clone();
            w["packages"].as_sequence_mut().unwrap().extend(more.iter().map(|m| Value::from(*m)));
            let t = put(text, &w).unwrap();
            assert_eq!(from_str(&t).unwrap(), w, "{t}");
            t
        };
        let t = with(&["npm:typescript"]);
        assert!(t.contains("\t@biomejs/biome as biome\n\ttypescript\n}\n") && t.contains("still read\n\t\ttypescript\n"), "{t}");
        let t = with(&["flathub:org.inkscape.Inkscape"]);
        assert!(t.contains("from flathub import {\n\torg.gimp.GIMP as gimp\n\torg.inkscape.Inkscape as inkscape\n}\n"), "{t}");
        let t = with(&["github:ada/tools/packages/lint", "go:golang.org/x/tools/gopls"]);
        assert!(t.contains("from nixpkgs import git\nfrom github.com/ada/tools import lint\nfrom go import golang.org/x/tools/gopls as gopls\n\nuser ada"), "{t}");
        // A repository's releases: by the repository's name, with no `as`.
        let t = with(&["github:sharkdp/bat", "gitlab:group/sub/tool", "forgejo:codeberg.org/mergiraf/mergiraf", "github:acme/tools#greet"]);
        assert!(t.contains("from github import sharkdp/bat\nfrom gitlab import group/sub/tool\nfrom forgejo import codeberg.org/mergiraf/mergiraf\n\nuser ada") && t.contains("\t\tbat\n\t\ttool\n\t\tmergiraf\n\t\tgithub:acme/tools#greet\n"), "{t}");
        // Its name is taken: one that says where it's from.
        let t = with(&["aur:git", "cask:git"]);
        assert!(t.contains("from aur import git as git-aur\nfrom cask import git as git-cask\n"), "{t}");
        // The first import of a file goes over it all.
        let t = put("user ada {\n}\n", &yaml("packages:\n  - git\n  - crates:ripgrep\n")).unwrap();
        assert_eq!(t, "from nixpkgs import git\nfrom crates import ripgrep\n\nuser ada {\n\tpackages {\n\t\tgit\n\t\tripgrep\n\t}\n}\n");
        // And goes with the last use of what it brought.
        assert_eq!(put(&t, &yaml("packages:\n  - git\n")).unwrap(), "from nixpkgs import git\n\nuser ada {\n\tpackages {\n\t\tgit\n\t}\n}\n");
        // Always: a name alone doesn't say where it's from.
        assert_eq!(wrong("user a {\n\tpackages {\n\t\tfirefox\n\t}\n}\n"), (3, "firefox: where is it from?".into()));
        assert_eq!(wrong("package a {\n\trequires {\n\t\tzlib\n\t}\n}\n"), (3, "zlib: where is it from?".into()));
        assert_eq!(wrong("from flatub import x\nuser a { }\n"), (1, "flatub isn't somewhere nami imports from".into()));
    }

    /// A version goes after a name where it's listed, never on its import.
    #[test]
    fn a_version_has_one_place() {
        let text = "from npm import {\n\tprettier\n\t@scope/tool as tool\n}\nfrom nixpkgs import nodejs\n\nuser ada {\n\tpackages {\n\t\tprettier 3\n\t\tnodejs 22\n\t\ttool\n\t}\n}\n";
        let v = yaml("packages:\n  - npm:prettier: \"3\"\n  - nodejs: \"22\"\n  - npm:@scope/tool\n");
        assert_eq!(from_str(text).unwrap(), v);
        let was = yaml("packages:\n  - npm:prettier@3\n  - nodejs@22\n  - npm:@scope/tool\n");
        assert_eq!(from_str(&put("user ada {\n}\n", &was).unwrap()).unwrap(), v);
        for (import, says) in [("nodejs@22 as node", "nodejs 22"), ("nodejs 22", "nodejs 22")] {
            let m = from_str(&format!("from nixpkgs import {import}\n\nuser ada {{\n\tpackages {{\n\t\tnode\n\t}}\n}}\n")).unwrap_err();
            assert_eq!((m.line, m.message.as_str()), (1, "an import has no version"));
            assert!(m.hint.unwrap().ends_with(says));
        }
        assert_eq!(wrong("from nixpkgs import jq git\nuser a { }\n"), (1, "one name to a line".into()));
        let block = "from nixpkgs import python3\n\nuser ada {\n\tpackages {\n\t\tpython3 {\n\t\t\tversion 3.10\n\t\t}\n\t}\n}\n";
        let v = yaml("packages:\n  - python3:\n      version: \"3.10\"\n");
        assert_eq!((from_str(block).unwrap(), put("user ada {\n}\n", &v).unwrap()), (v, block.to_string()));
        let one = "from nixpkgs import syncthing\n\npackage mine {\n\textends syncthing 2.1\n}\n";
        assert_eq!(from_str(one).unwrap()["extends"], "syncthing@2.1");
        assert_eq!(put("package mine {\n}\n", &yaml("extends: syncthing@2.1\n")).unwrap(), one);
        assert_eq!(put(one, &yaml("extends: syncthing@2.2\n")).unwrap(), one.replace("2.1", "2.2"));
        // In another program's settings, a number that isn't what's written is a mistake.
        let app = |v: &str| from_str(&format!("user a {{\n\tfiles {{\n\t\t~/x.json {{\n\t\t\tv {v}\n\t\t}}\n\t}}\n}}\n"));
        assert_eq!((app("1.10").unwrap_err().line, app("[1.5 1.10]").is_err()), (4, true));
        assert!(app("1.5").is_ok() && app("1.0").is_ok() && app("\"1.10\"").is_ok() && app("100").is_ok());
        // nami's own lists are in [ ]: in order, twice when it's said twice, each as it's written.
        let flags = |v: &str| from_str(&format!("package p {{\n\tcargo-flags {v}\n}}\n"));
        let v = flags("[\"--features\" a \"--features\" 1.10]").unwrap();
        assert_eq!(serde_json::to_string(&v["cargo-flags"]).unwrap(), r#"["--features","a","--features","1.10"]"#);
        assert!(flags("{\n\t\ta\n\t}").unwrap_err().hint.unwrap().contains("[ ... ]"));
        assert_eq!(flags("a").unwrap_err().hint.unwrap(), "Write cargo-flags [a].");
        let dock = "system {\n\tnamios {\n\t\tdock {\n\t\t\tpinned [\n\t\t\t\tfirefox  // first\n\t\t\t\tfiles\n\t\t\t]\n\t\t}\n\t}\n}\n";
        let mut v = from_str(dock).unwrap();
        for want in [vec!["firefox", "files", "terminal"], vec!["files", "firefox"], vec!["files"], vec![]] {
            v["namios"]["dock"]["pinned"] = Value::Sequence(want.iter().map(|s| Value::from(*s)).collect());
            let text = put(dock, &v).unwrap();
            assert_eq!(from_str(&text).unwrap(), v, "{text}");
        }
        v["namios"]["dock"]["pinned"] = Value::Sequence(["firefox", "files", "terminal"].iter().map(|s| Value::from(*s)).collect());
        assert_eq!(put(dock, &v).unwrap(), dock.replace("files\n", "files\n\t\t\t\tterminal\n"));
        v["namios"]["dock"]["pinned"] = Value::Sequence(["files", "firefox"].iter().map(|s| Value::from(*s)).collect());
        assert_eq!(put(dock, &v).unwrap(), dock.replace("firefox  // first\n\t\t\t\tfiles\n", "files\n\t\t\t\tfirefox  // first\n"));
        // A set has one way to be written too.
        assert_eq!(wrong("from nixpkgs import jq\nuser a {\n\tpackages jq\n}\n"), (3, "packages takes names in { }, one to a line".into()));
        // YAML had no mac: either: `on macos` is what it's for.
        for (key, on) in [("mac", "on macos {"), ("linux", "on linux {")] {
            let m = from_str(&format!("user a {{\n\t{key} {{\n\t\tpackages {{\n\t\t\tjq\n\t\t}}\n\t}}\n}}\n")).unwrap_err();
            assert_eq!((m.line, m.message), (2, format!("{key} isn't a key")));
            assert!(m.hint.unwrap().contains(on));
        }
    }

    /// The other files nami has, each a block of its own.
    #[test]
    fn projects_services_components_agents_and_setups() {
        let component = yaml("component \"DNS\" {\n\tplaces {\n\t\tsettings\n\t}\n\tdata {\n\t\ton true\n\t}\n\tview {\n\t\tswitch \"On\" on\n\t}\n}\n");
        assert_eq!(serde_json::to_string(&component).unwrap(), r#"{"name":"DNS","about":"","places":["settings"]}"#);
        let same = |text: &str, y: &str| {
            assert!(is(text), "{text}");
            let v = from_str(text).unwrap_or_else(|m| panic!("{m}\n{text}"));
            assert_eq!(v, yaml(y), "{text}");
            assert_eq!(put(text, &v).unwrap(), text);
            let start = format!("{}\n}}\n", text.lines().find(|l| l.ends_with('{') && !l.starts_with("from")).unwrap());
            let made = put(&start, &v).unwrap_or_else(|m| panic!("{m}\n{start}"));
            assert_eq!(from_str(&made).unwrap(), v, "{made}");
        };
        same("from nixpkgs import {\n\trustc\n\tcargo\n}\n\nproject shop {\n\tpackages {\n\t\trustc\n\t\tcargo\n\t}\n\tenvironment {\n\t\tPORT \"8080\"\n\t}\n\ttasks {\n\t\tbuild \"cargo build\"\n\t\tci {\n\t\t\trun     \"cargo test\"\n\t\t\tdepends {\n\t\t\t\tbuild\n\t\t\t}\n\t\t}\n\t}\n\tservices {\n\t\tpostgres\n\t\t./services/queue.nami {\n\t\t\tport 5433\n\t\t}\n\t}\n}\n", "packages:\n  - rustc\n  - cargo\nenv:\n  PORT: \"8080\"\ntasks:\n  build: cargo build\n  ci:\n    run: cargo test\n    depends:\n      - build\nservices:\n  - postgres\n  - ./services/queue.nami:\n      port: 5433\n");
        same("from nixpkgs import postgresql\n\nservice postgres {\n\tabout    \"PostgreSQL, the database\"\n\tpackages {\n\t\tpostgresql\n\t}\n\tport     5432\n\trun      `postgres -D {state}/data`\n\tas-root  false\n\texports {\n\t\tPGPORT \"{port}\"\n\t}\n}\n", "about: PostgreSQL, the database\npackages:\n  - postgresql\nport: 5432\nrun: postgres -D {state}/data\nas-root: false\nexports:\n  PGPORT: \"{port}\"\n");
        same("agents {\n\tallow {\n\t\tinstall\n\t\tremove\n\t}\n\tsources {\n\t\tnixpkgs\n\t}\n\tmax-download \"4 GB\"\n\ttry-first    true\n}\n", "allow:\n  - install\n  - remove\nsources:\n  - nixpkgs\nmax-download: 4 GB\ntry-first: true\n");
        same("from nixpkgs import jq\n\nsetup work {\n\ttimezone UTC\n\tpackages {\n\t\tjq\n\t}\n}\n", "timezone: UTC\npackages:\n  - jq\n");
        same("from nixpkgs import {\n\tglib\n\tgtk4\n}\n\npackage app {\n\tversion 1.0\n\trequires {\n\t\tglib\n\t}\n\truntime-requires {\n\t\tgtk4\n\t}\n}\n", "name: app\nversion: \"1.0\"\ndeps:\n  - glib\nruntime-deps:\n  - gtk4\n");
    }

    /// A project's service files are imported as packages are; one it says itself isn't.
    #[test]
    fn a_projects_services_are_imported() {
        let text = "from ./services import {\n\tpostgres\n\tredis as cache\n}\n\nproject shop {\n\tservices {\n\t\tpostgres {\n\t\t\tport 5433\n\t\t}\n\t\tcache\n\t\tweb {\n\t\t\trun \"npm start\"\n\t\t}\n\t}\n}\n";
        let v = yaml("services:\n  - ./services/postgres.nami:\n      port: 5433\n  - ./services/redis.nami\n  - web:\n      run: npm start\n");
        assert_eq!(from_str(text).unwrap(), v);
        assert_eq!(put(text, &v).unwrap(), text);
        assert_eq!(put("project shop {\n}\n", &v).unwrap(), text.replace("redis as cache", "redis").replace("\t\tcache\n", "\t\tredis\n"));
        // nami's own, with no file here.
        let own = "from nami import postgres\n\nproject shop {\n\tservices {\n\t\tpostgres {\n\t\t\tport 5433\n\t\t}\n\t}\n}\n";
        let theirs = yaml("services:\n  - nami:postgres:\n      port: 5433\n");
        assert_eq!(from_str(own).unwrap(), theirs);
        assert_eq!(put("project shop {\n}\n", &theirs).unwrap(), own);
        // Taken out, its import goes too.
        let one = yaml("services:\n  - ./services/redis.nami\n");
        assert_eq!(put(text, &one).unwrap(), "from ./services import {\n\tredis as cache\n}\n\nproject shop {\n\tservices {\n\t\tcache\n\t}\n}\n");
        // By its path still, for whoever writes it so.
        let direct = "project shop {\n\tservices {\n\t\t./services/redis.nami\n\t}\n}\n";
        assert_eq!(from_str(direct).unwrap(), one);
        assert_eq!(put(direct, &one).unwrap(), direct);
        assert_eq!(wrong("from ./services import redis\nproject shop {\n}\n").1, "redis is imported and never used");
        // A computer's are its packages' own, by their names.
        assert!(from_str("system x {\n\tservices {\n\t\tdocker.socket\n\t}\n}\n").is_ok());
    }

    /// Every list of nami's own is a set; another program's is in `[ ]`.
    #[test]
    fn namis_own_lists_are_sets() {
        let text = "from nixpkgs import {\n\tpython3\n\tgit\n}\n\nuser ada {\n\tpackages {\n\t\tpython3 {\n\t\t\twith {\n\t\t\t\tnumpy\n\t\t\t\trequests\n\t\t\t}\n\t\t}\n\t\tgit {\n\t\t\t~/.gitconfig {\n\t\t\t\talias [\"st\" \"co\"]\n\t\t\t}\n\t\t}\n\t}\n\tservices {\n\t\tweb {\n\t\t\trun \"web\"\n\t\t\tafter {\n\t\t\t\tnetwork-online.target\n\t\t\t}\n\t\t}\n\t}\n\tnamios {\n\t\tdock {\n\t\t\tpinned [firefox org.gnome.Nautilus]\n\t\t}\n\t}\n}\n";
        let mut v = yaml("packages:\n  - python3:\n      with: [numpy, requests]\n  - git:\n      ~/.gitconfig:\n        alias: [st, co]\nservices:\n  - web:\n      run: web\n      after: network-online.target\nnamios:\n  dock:\n    pinned: [firefox, org.gnome.Nautilus]\n");
        assert_eq!(put("user ada {\n}\n", &v).unwrap(), text, "one name where several go is a set too");
        normal(&mut v);
        assert_eq!(v["services"][0]["web"]["after"], yaml("[network-online.target]"));
        assert_eq!(from_str(text).unwrap(), v);
        // Changed line by line, however far in.
        let mut more = v.clone();
        more["packages"][0]["python3"]["with"].as_sequence_mut().unwrap().push("django".into());
        assert_eq!(put(text, &more).unwrap(), text.replacen("\t\t\t\trequests\n", "\t\t\t\trequests\n\t\t\t\tdjango\n", 1));
        assert_eq!(wrong("system x {\n\tboot {\n\t\tinitrd-modules [\"a\"]\n\t}\n}\n"), (3, "initrd-modules takes names".into()));
        assert_eq!(wrong("system x {\n\tboot {\n\t\tkernel-options {\n\t\t\ta\n\t\t}\n\t}\n}\n"), (3, "kernel-options is a list, in [ ]: its order counts".into()));
        // A project's own service: what it runs with is imported too.
        let own = "from nixpkgs import nodejs\n\nproject shop {\n\tservices {\n\t\tworker {\n\t\t\trun \"node w.js\"\n\t\t\tpackages {\n\t\t\t\tnodejs\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let v = yaml("services:\n  - worker:\n      run: node w.js\n      packages: [nodejs]\n");
        assert_eq!(from_str(own).unwrap(), v);
        assert_eq!(put("project shop {\n}\n", &v).unwrap(), own);
    }

    /// Control Center's tiles, in their order, some with a size; and the form before it.
    #[test]
    fn control_centers_tiles() {
        let file = |body: &str| format!("user ada {{\n\tnamios {{\n\t\tcontrols {{\n{body}\t\t}}\n\t}}\n}}\n");
        let text = file("\t\t\twifi\n\t\t\tsound medium\n\t\t\tdesk-lamp\n\t\t\tdark\n");
        let v = yaml("namios:\n  controls: [wifi, sound: medium, desk-lamp, dark]\n");
        assert_eq!(from_str(&text).unwrap(), v);
        assert_eq!(put("user ada {\n}\n", &v).unwrap(), text);
        // One moved, one sized and one gone.
        let next = yaml("namios:\n  controls: [dark, wifi, sound: medium, desk-lamp: large]\n");
        assert_eq!(put(&text, &next).unwrap(), file("\t\t\tdark\n\t\t\twifi\n\t\t\tsound medium\n\t\t\tdesk-lamp large\n"));
        assert_eq!(put(&text, &yaml("namios:\n  controls: [wifi, dark]\n")).unwrap(), file("\t\t\twifi\n\t\t\tdark\n"));
        assert_eq!(wrong(&file("\t\t\twifi\n\t\t\twifi\n")), (5, "wifi is in controls twice".into()));
        // A comment goes with its tile.
        let said = file("\t\t\twifi  // first\n\t\t\t// The desk's.\n\t\t\tdesk-lamp\n");
        assert_eq!(put(&said, &yaml("namios:\n  controls: [desk-lamp, wifi: medium]\n")).unwrap(), file("\t\t\t// The desk's.\n\t\t\tdesk-lamp\n\t\t\twifi medium  // first\n"));
        let was = file("\t\t\torder [timer vpn]\n\t\t\toff {\n\t\t\t\tvpn\n\t\t\t}\n");
        let old = yaml("namios:\n  controls: { order: [timer, vpn], off: [vpn] }\n");
        assert_eq!(from_str(&was).unwrap(), old);
        assert_eq!(put(&was, &old).unwrap(), was);
        assert_eq!(put(&was, &v).unwrap(), text);
    }

    /// One word for variables, in a service too.
    #[test]
    fn a_services_environment() {
        let text = "user ada {\n\tservices {\n\t\tweb {\n\t\t\trun \"web\"\n\t\t\tenvironment {\n\t\t\t\tPORT \"8080\"\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let mut v = yaml("services:\n  - web:\n      run: web\n      env:\n        PORT: 8080\n");
        assert_eq!(from_str(text).unwrap(), v);
        assert_eq!(put("user ada {\n}\n", &v).unwrap(), text);
        v["services"][0]["web"]["env"]["PORT"] = "9".into();
        assert_eq!(put(text, &v).unwrap(), text.replace("8080", "9"));
        assert!(places(text).unwrap().iter().any(|(p, l, _)| p.join("/") == "services/- web/env/PORT" && *l == 6));
        // And one for leaving out.
        let child = "system x {\n\tusers {\n\t\tsam {\n\t\t\tchild true\n\t\t\texclude {\n\t\t\t\tsteam\n\t\t\t\tdiscord\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let v = yaml("hostname: x\nusers:\n  sam:\n    child: true\n    without: [steam, discord]\n");
        assert_eq!(from_str(child).unwrap(), v);
        assert_eq!(put("system x {\n}\n", &v).unwrap(), child);
        assert_eq!(wrong("from nixpkgs import nodejs\nproject x {\n\tpackages nodejs 22\n}\n"), (3, "packages has more than a name on its line".into()));
        assert_eq!(wrong("user a {\n\tservices {\n\t\tw {\n\t\t\tenv { A \"b\" }\n\t\t}\n\t}\n}\n"), (4, "env is YAML's word".into()));
    }

    #[test]
    fn the_first_import_goes_below_the_files_own_comment() {
        let v = yaml("packages: [jq]\n");
        assert_eq!(put("// Mine.\n// All of it.\nuser ada {\n}\n", &v).unwrap(), "// Mine.\n// All of it.\nfrom nixpkgs import jq\n\nuser ada {\n\tpackages {\n\t\tjq\n\t}\n}\n");
        assert_eq!(put("// Mine.\n\nuser ada {\n}\n", &v).unwrap(), "// Mine.\nfrom nixpkgs import jq\n\nuser ada {\n\tpackages {\n\t\tjq\n\t}\n}\n");
    }

    /// A computer that says no name of its own.
    #[test]
    fn a_system_can_go_without_a_name() {
        let v = yaml("unfree: false\n");
        let text = "system {\n\tunfree false\n}\n";
        assert_eq!(put("system {\n}\n", &v).unwrap(), text);
        assert_eq!(from_str(text).unwrap(), v);
        let named = yaml("hostname: web\nunfree: false\n");
        assert_eq!(put(text, &named).unwrap(), text.replace("system {", "system web {"));
        assert_eq!(put(&text.replace("system {", "system web {"), &v).unwrap(), text);
    }

    #[test]
    fn a_package_says_what_it_has_to_do() {
        let text = "package hello {\n\tversion 2.12.1\n\tsource  https://example.org/hello.tar.gz\n\n\t// It greets.\n\ttest `hello` \"^Hello\"\n\ttest \"in Danish\" {\n\t\tcommand `LANG=da_DK hello`\n\t\texpect  \"Hej\"  // or so\n\t}\n}\n";
        let v = from_str(text).unwrap();
        assert_eq!(v["test"], yaml("hello:\n  run: hello\n  expect: ^Hello\nin Danish:\n  run: LANG=da_DK hello\n  expect: Hej\n"));
        assert_eq!(put(text, &v).unwrap(), text);
        assert_eq!(from_str(&put("package hello {\n}\n", &v).unwrap()).unwrap(), v);
        // One changed, one gone, one new: the rest stays.
        let mut w = v.clone();
        w["test"]["hello"]["expect"] = "^Hi".into();
        w["test"].as_mapping_mut().unwrap().shift_remove("in Danish");
        w["test"]["its version"] = yaml("run: hello --version\nexpect: \"2.12\"\n");
        let t = put(text, &w).unwrap();
        assert_eq!(from_str(&t).unwrap(), w, "{t}");
        assert!(t.contains("\t// It greets.\n\ttest \"hello\" {\n\t\tcommand \"hello\"\n\t\texpect \"^Hi\"\n\t}\n\ttest \"its version\" {\n") && !t.contains("Danish"), "{t}");
        assert_eq!(wrong("package a {\n\ttest \"x\" {\n\t\tcommand \"y\"\n\t}\n}\n"), (2, "the test \"x\" has no expect".into()));
        assert_eq!(wrong("package a {\n\ttest \"x\" {\n\t\trun \"y\"\n\t}\n}\n"), (3, "a test has no run".into()));
        assert_eq!(wrong("package a {\n\ttest \"x\"\n}\n"), (2, "a test is a command and the text it has to say".into()));
        assert_eq!(wrong("system a {\n\ttest \"x\" \"y\"\n}\n"), (2, "a system has no tests of its own".into()));
    }

    #[test]
    fn a_person_has_groups_and_keys() {
        let text = "system web {\n\tusers {\n\t\tada {\n\t\t\tadmin   true\n\t\t\tgroups {\n\t\t\t\tdocker\n\t\t\t}\n\t\t\tssh-key \"ssh-ed25519 AAAA ada\"\n\t\t}\n\t\tsam {\n\t\t\tssh-key {\n\t\t\t\t\"ssh-ed25519 AAAA one\"\n\t\t\t\t\"ssh-ed25519 AAAA two\"\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let v = from_str(text).unwrap();
        assert_eq!(v, yaml("hostname: web\nusers:\n  ada:\n    admin: true\n    groups:\n      - docker\n    ssh-key: ssh-ed25519 AAAA ada\n  sam:\n    ssh-key:\n      - ssh-ed25519 AAAA one\n      - ssh-ed25519 AAAA two\n"));
        assert_eq!(put(text, &v).unwrap(), text);
        assert_eq!(from_str(&put("system web {\n}\n", &v).unwrap()).unwrap(), v);
        // Down to one, it's still a list.
        let mut w = v.clone();
        w["users"]["sam"]["ssh-key"] = Value::Sequence(vec!["ssh-ed25519 AAAA two".into()]);
        w["users"]["ada"]["groups"] = Value::Sequence(vec!["docker".into(), "kvm".into()]);
        let t = put(text, &w).unwrap();
        assert!(t.contains("\t\t\tgroups  {\n\t\t\t\tdocker\n\t\t\t\tkvm\n\t\t\t}\n") || t.contains("\t\t\tgroups {\n\t\t\t\tdocker\n\t\t\t\tkvm\n\t\t\t}\n"), "{t}");
        assert_eq!(from_str(&t).unwrap(), w);
        assert_eq!(from_str(&put("system web {\n}\n", &w).unwrap()).unwrap(), w);
    }

    #[test]
    fn mistakes_are_on_their_line() {
        assert_eq!(wrong("from nixpkgs import git\nsystem x {\n\tpackages {\n\t\tgit\n\t\tgit\n\t}\n}\n"), (5, "git is in packages twice".into()));
        assert_eq!(wrong("system x {\n\ttimezone UTC\n\ttimezone UTC\n}\n"), (3, "timezone is given twice, first on line 2".into()));
        assert_eq!(wrong("system x {\n\tpackages git vim emacs\n}\n"), (2, "one thing to a line".into()));
        assert_eq!(wrong("system x {\n\tpackages {\n\t\tgit\n"), (2, "this { is never closed".into()));
        assert_eq!(wrong("user a {\n\tenvironment {\n\t\tLEVEL 010\n\t}\n}\n"), (3, "LEVEL needs text".into()));
        assert_eq!(wrong("user a {\n\tenv { A \"b\" }\n}\n"), (2, "env is YAML's word".into()));
        assert_eq!(wrong("from ./d import vpn\nuser a {\n}\n"), (1, "vpn is imported and never used".into()));
        assert_eq!(wrong("from ./d import *\nuser a { }\n"), (1, "import takes names, not everything".into()));
        assert_eq!(wrong("user a {\n\thistory 5\n}\nuser b { }\n"), (4, "this file has a user already".into()));
    }

    #[test]
    fn yaml_is_never_taken_for_it() {
        for y in ["packages:\n  - git\n", "system: x\n", "# system laptop {\npackages: []\n", "", "name: package\n", "test: \"a\"\n", "\"test it\":\n  run: x\n"] {
            assert!(!is(y), "{y:?}");
        }
        for l in ["system laptop {\n", "// hi\n\nuser ada { }\n", "from ./x import y\n", "test `a` \"b\"\n"] {
            assert!(is(l), "{l:?}");
        }
    }

    /// Every real file: NAMI_LANG_PAIRS is a folder of x.nami, and x.json what it has to be
    /// (lab/lang/lang.py pairs).
    #[test]
    #[ignore]
    fn real_files_are_the_same() {
        let dir = std::env::var("NAMI_LANG_PAIRS").unwrap();
        let (mut n, mut bad) = (0, Vec::new());
        for f in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "nami")) {
            let want: Value = serde_yaml::from_str(&std::fs::read_to_string(f.with_extension("json")).unwrap()).unwrap();
            n += 1;
            match from_str(&std::fs::read_to_string(&f).unwrap()) {
                Ok(got) if got == want => {}
                Ok(_) => bad.push(format!("{}: differs", f.display())),
                Err(m) => bad.push(format!("{}: {m}", f.display())),
            }
        }
        assert!(bad.is_empty() && n > 0, "{} of {n}:\n{}", bad.len(), bad.join("\n"));
    }
}
