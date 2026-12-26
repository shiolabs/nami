//! A nami file's text as YAML: its versions and env values as written, the ways of writing
//! YAML that nami files leave out, and its mistakes in plain words.
//!
//! YAML reads `python3: 3.10` as the number 3.1, `PORT: 8080` as a number and `DEBUG: true` as
//! a bool. In a nami file those are text, so before the file is read each plain value in such
//! a place is marked `!!str`, found by the YAML parser itself: versions in `packages:` and
//! `version:`, `env:`/`exports:`/`environment:`, and the same under each of `services:`.
//!
//! nami files are a small, strict YAML with one way to write each thing: a key a line, an
//! item a line. Braces and brackets, anchors, tags and `---` still read, each with a warning
//! and the plain way to write it ([`strays`]). A mistake, like a tab or a list item out of
//! line, is said at its line with what to do ([`Mistake`]).

use std::borrow::Cow;
use std::ffi::CStr;
use std::mem::MaybeUninit;

use serde_yaml::Value;
use unsafe_libyaml as sys;

/// A YAML mistake in a nami file: its line and what to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Mistake {
    /// 1-based.
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub hint: Option<String>,
}

impl std::fmt::Display for Mistake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 { f.write_str(&self.message) } else { write!(f, "line {}: {}", self.line, self.message) }
    }
}

impl std::error::Error for Mistake {}

/// A way of writing YAML that nami files leave out, with the plain way to write it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stray {
    /// 1-based.
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub hint: Option<String>,
}

/// Every version and env value read as the text written.
pub fn from_str(text: &str) -> Result<Value, Mistake> {
    if crate::lang::is(text) {
        return crate::lang::from_str(text);
    }
    let scan = scan(text);
    if let Some(m) = scan.mistake {
        return Err(m);
    }
    serde_yaml::from_str(&with_spots(text, &scan.spots)).map_err(|e| serde_mistake(&scan, &e))
}

/// Unchanged when there are none, or when it isn't YAML. Lines stay where they are: only
/// `!!str ` is added before a value.
#[cfg(test)]
pub fn as_written(text: &str) -> Cow<'_, str> {
    let scan = scan(text);
    if scan.mistake.is_some() {
        return Cow::Borrowed(text);
    }
    with_spots(text, &scan.spots)
}

fn with_spots<'a>(text: &'a str, spots: &[usize]) -> Cow<'a, str> {
    if spots.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + spots.len() * 6);
    let mut last = 0;
    for &at in spots {
        if at < last || at > text.len() || !text.is_char_boundary(at) {
            return Cow::Borrowed(text);
        }
        out.push_str(&text[last..at]);
        out.push_str("!!str ");
        last = at;
    }
    out.push_str(&text[last..]);
    Cow::Owned(out)
}

/// The ways of writing YAML in `text` that nami files leave out, by line: braces and
/// brackets (empty ones, `[]` and `{}`, stay: there's no other way to write them), anchors and
/// `*` aliases, `<<:` merges, tags other than nami's own, and `---`. None when it isn't YAML.
pub fn strays(text: &str) -> Vec<Stray> {
    let scan = scan(text);
    if scan.mistake.is_some() {
        return Vec::new();
    }
    scan.strays
}

/// `text` with each brace and bracket collection written out a key a line, an item a line,
/// comments elsewhere kept. None when there's nothing to change, it isn't YAML, or one can't
/// be written out alone (a comment inside it, a map as a key). nami-gui's Developer mode offers it.
#[allow(dead_code)]
pub fn block_style(text: &str) -> Option<String> {
    let scan = scan(text);
    if scan.mistake.is_some() || scan.flows.is_empty() {
        return None;
    }
    let mut out = text.to_string();
    let mut changed = false;
    for f in scan.flows.iter().rev() {
        if let Some(with) = &f.with {
            out.replace_range(f.from..f.to, with);
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    let same = |a: &str, b: &str| match (from_str(a), from_str(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    same(text, &out).then_some(out)
}

/// `text` read as the value at `path` (`env.PORT`, or an item of `packages`): `nami config set
/// env.V 3.10` sets "3.10".
pub fn at(path: &[String], item: bool, text: &str) -> Option<Value> {
    if path.is_empty() {
        return from_str(text).ok();
    }
    let key = |k: &str| serde_yaml::to_string(&Value::from(k)).ok().map(|s| s.trim_end().to_string());
    let mut doc = String::new();
    for (d, k) in path.iter().enumerate() {
        doc += &format!("{}{}:\n", "  ".repeat(d), key(k)?);
    }
    let ind = "  ".repeat(path.len());
    for (i, line) in text.lines().enumerate() {
        let lead = match (i, item) {
            (0, true) => "- ",
            (_, true) => "  ",
            _ => "",
        };
        doc += &format!("{ind}{lead}{line}\n");
    }
    let mut v = &from_str(&doc).ok()?;
    for k in path {
        v = v.get(k.as_str())?;
    }
    Some(if item { v.as_sequence()?.first()?.clone() } else { v.clone() })
}

/// A number or bool alike: a value nami made itself, not read from a file, can be one.
pub fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Tagged(t) => scalar_text(&t.value),
        _ => None,
    }
}

/// For `deserialize_with` on an `env:` map.
pub fn text_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::collections::BTreeMap<String, String>, D::Error> {
    use serde::Deserialize;
    let raw = std::collections::BTreeMap::<String, Value>::deserialize(d)?;
    raw.into_iter()
        .map(|(k, v)| scalar_text(&v).map(|s| (k.clone(), s)).ok_or_else(|| serde::de::Error::custom(format!("env: {k}: a value is text, a number or true/false"))))
        .collect()
}

#[derive(Debug)]
enum Seg {
    Key(String),
    Item,
}

fn wants_text(path: &[Seg]) -> bool {
    use Seg::*;
    let k = |s: &Seg, name: &str| matches!(s, Key(k) if k == name);
    let inner = match path {
        [s, Item, Key(_), rest @ ..] | [s, Key(_), rest @ ..] if k(s, "services") => rest,
        _ => path,
    };
    let own = |p: &[Seg]| match p {
        [v] => k(v, "version"),
        [e, Key(_)] => k(e, "env") || k(e, "exports") || k(e, "environment"),
        // (In a source's group too: `- nixpkgs:`, and `- python3: 3.10` under it.)
        [p, Item, Key(_)] | [p, Item, Key(_), Item, Key(_)] => k(p, "packages"),
        [p, Item, Key(_), v] | [p, Item, Key(_), Item, Key(_), v] => k(p, "packages") && k(v, "version"),
        _ => false,
    };
    own(inner) || matches!(path, [b, v] if k(b, "bundle") && k(v, "version"))
}

fn is_null(s: &str) -> bool {
    matches!(s, "" | "~" | "null" | "Null" | "NULL")
}


/// Where an event is: a byte index, its 1-based line and its column.
#[derive(Debug, Clone, Copy, Default)]
struct Mark {
    index: usize,
    line: usize,
    column: usize,
}

fn mark(m: &sys::yaml_mark_t) -> Mark {
    Mark { index: m.index as usize, line: m.line as usize + 1, column: m.column as usize }
}

struct Frame {
    map: bool,
    flow: bool,
    /// None: the next scalar is a key.
    key: Option<String>,
    /// Where the key is written: its text's start and end, and its column.
    key_at: Option<(usize, usize, usize)>,
    /// YAML's complex keys.
    is_key: bool,
    /// Its keys so far, by line.
    seen: Vec<(String, usize)>,
    start: Mark,
}

/// A brace or bracket collection, and the text that writes it out a line at a time.
#[cfg_attr(not(test), allow(dead_code))]
struct Flow {
    from: usize,
    to: usize,
    /// None: it can't be written out alone (a comment in it, a map as a key).
    with: Option<String>,
}

enum Ev {
    Leaf(String),
    Start(bool, String),
    End,
}

enum Node {
    Leaf(String),
    Coll { map: bool, props: String, items: Vec<Node> },
}

/// Where a brace or bracket collection is: a key's value, a list item, the whole file, or a key.
enum Place {
    Value { key: String, column: usize, colon: usize },
    Item { column: usize },
    Root,
    Key,
}

struct Capture {
    depth: usize,
    start: Mark,
    map: bool,
    place: Place,
    evs: Vec<Ev>,
    /// The text of each value in it, to tell its comments.
    leaves: Vec<(usize, usize)>,
}

#[derive(Default)]
struct Scan {
    spots: Vec<usize>,
    strays: Vec<Stray>,
    flows: Vec<Flow>,
    mistake: Option<Mistake>,
    /// The line of each document's `---` after the first.
    docs: Vec<usize>,
    /// A key written twice in one map: the key, its first line and the line again.
    twice: Vec<(String, usize, usize)>,
    /// `*name`s with no `&name` before them, by line.
    unknown: Vec<(String, usize)>,
}

/// The text of a C string libyaml made; empty for none.
unsafe fn c_text(p: *const u8) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: libyaml's strings end with a nul, and live while the event or parser does.
    unsafe { CStr::from_ptr(p.cast()).to_string_lossy().into_owned() }
}

/// A collection's anchor and tag, as written before its `[` or `{`.
fn props(text: &str, at: usize) -> String {
    let rest = text.get(at..).unwrap_or("");
    rest[..rest.find(['[', '{']).unwrap_or(0)].trim().to_string()
}

/// The end of the line `at` is on, before its newline.
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].rfind('\n').map_or(0, |i| i + 1)
}

/// Up to 40 characters of `s`, for a message.
fn short(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 40 {
        return s.to_string();
    }
    format!("{}…", s.chars().take(39).collect::<String>())
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn stray(sc: &mut Scan, at: Mark, message: String, hint: Option<String>) {
    sc.strays.push(Stray { line: at.line, column: at.column + 1, message, hint });
}

/// An anchor or a tag on a value: nami's own tags, `!secret` and `!gvariant`, are its way.
fn note_props(sc: &mut Scan, text: &str, at: Mark, anchor: String, tag: String, anchors: &mut Vec<(String, usize)>) {
    if !anchor.is_empty() {
        stray(sc, at, format!("`&{anchor}` names a value to use again, and nami files write each value out where it's used"), Some(format!("take out `&{anchor}`, and write the value out where `*{anchor}` is")));
        anchors.push((anchor, at.line));
    }
    if tag.is_empty() || tag == "!secret" || tag == "!gvariant" {
        return;
    }
    let written = text.get(at.index..).unwrap_or("").split_whitespace().find(|w| w.starts_with('!')).unwrap_or(&tag).to_string();
    let (message, hint) = match tag.strip_prefix("tag:yaml.org,2002:") {
        Some("str") => (format!("`{written}` marks a value as text, and nami files use quotes for that"), format!("take out `{written}` and put the value in quotes")),
        Some(_) => (format!("`{written}` sets a value's type by hand, and nami files leave that to the value"), format!("take out `{written}`")),
        None => (format!("nami doesn't know the tag `{written}`"), "take it out; nami's own tags are !secret and !gvariant".to_string()),
    };
    stray(sc, at, message, Some(hint));
}

/// A list item a line indented further than the one above it: YAML reads the two as one
/// value, "git - ripgrep".
fn folded(text: &str, start: Mark, end: Mark, value: &str, stack: &[Frame]) -> Option<Mistake> {
    let src = text.get(start.index..end.index)?;
    let first = src.lines().next()?.trim();
    let (k, cont) = src.lines().enumerate().skip(1).find(|(_, l)| {
        let t = l.trim_start();
        t == "-" || t.starts_with("- ")
    })?;
    let cont = short(cont);
    let became = quoted(&short(value));
    let (message, hint) = match stack.last() {
        Some(f) if !f.map => (format!("`{cont}` is indented further than `- {first}` above it, so the two became one item, {became}"), "line them up: start each `- ` at the same column".to_string()),
        Some(f) => {
            let key = f.key.clone().unwrap_or_default();
            (format!("`{cont}` is under `{key}: {first}`, so it became part of that value, {became}"), format!("for a list, end the line at `{key}:` and line up each `- ` under it"))
        }
        None => (format!("`{cont}` became part of the text on line {}, {became}", start.line), format!("a key ends with a colon: `{first}:`")),
    };
    let line = start.line + k;
    let column = text.lines().nth(line - 1).map_or(0, |l| l.len() - l.trim_start().len()) + 1;
    Some(Mistake { line, column, message, hint: Some(hint) })
}

/// libyaml's words for a mistake, `problem` at `at` while reading what starts at `from`
/// (`context`), as what's wrong and what to do.
fn explain(text: &str, problem: &str, at: Mark, context: &str, from: Mark) -> Mistake {
    let line = |n: usize| -> &str { text.lines().nth(n.saturating_sub(1)).unwrap_or("") };
    let lead = |l: &str| l.len() - l.trim_start().len();
    let above = |n: usize| (1..n).rev().find(|&i| matches!(line(i).trim(), t if !t.is_empty() && !t.starts_with('#')));
    let m = |n: usize, message: String, hint: String| Mistake { line: n, column: lead(line(n)) + 1, message, hint: Some(hint) };
    let at_index = at.index.min(text.len());
    let here = line(at.line);
    let col = at_index - line_start(text, at_index).min(at_index);
    let col = (0..=col.min(here.len())).rev().find(|&c| here.is_char_boundary(c)).unwrap_or(0);
    let (before, tok) = here.split_at(col);
    let tok = tok.trim_end();
    let from_line = if context.is_empty() { at.line } else { from.line };

    let tabbed = |n: usize| line(n)[..lead(line(n))].contains('\t');
    if problem.contains("tab") || tok.starts_with('\t') || (problem.contains("cannot start any token") && tabbed(at.line)) {
        let n = (from_line.min(at.line)..=at.line).rev().find(|&n| tabbed(n)).unwrap_or(at.line);
        return m(n, "this line is indented with a tab, and nami files indent with spaces".into(), "replace the tab with spaces, lined up with the lines around it".into());
    }
    if let Some(n) = (1..=at.line).find(|&n| line(n).starts_with('%')).filter(|_| problem.contains("document start") || problem.contains("directive")) {
        return m(n, format!("`{}` lines aren't used in nami files", short(line(n).split_whitespace().next().unwrap_or("%"))), "take it out".into());
    }
    if context.contains("quoted scalar") {
        let start = line(from.line);
        if problem.contains("escape") {
            let open = from.index.saturating_sub(line_start(text, from.index)).min(start.len());
            let inner = start.get(open + 1..).unwrap_or("");
            let inner = inner.rfind('"').map_or(inner, |e| &inner[..e]);
            return m(from.line, "a backslash in double quotes starts an escape like \\n, and this one isn't".into(), format!("for text with backslashes, use single quotes: '{}'", inner.replace('\'', "''")));
        }
        return m(from.line, "the quote that starts on this line is never closed".into(), "end the value with the same quote mark it starts with".into());
    }
    if context.contains("flow sequence") || context.contains("flow mapping") {
        let (open, close, what) = if context.contains("sequence") { ('[', ']', "a list an item a line, each starting with `- `") } else { ('{', '}', "a map a key a line") };
        return m(from.line, format!("the `{open}` on this line isn't closed with `{close}`, or a comma is missing in it"), format!("nami files write {what}"));
    }
    if problem.contains("mapping values are not allowed") {
        let lead_text = &before[..lead(before)];
        let body = before.trim_start();
        let (dash, body) = match body.strip_prefix("- ") {
            Some(b) => ("- ", b),
            None => ("", body),
        };
        if let Some((key, _)) = body.split_once(": ") {
            let value = here[lead_text.len() + dash.len() + key.len() + 2..].trim();
            let value = value.split(" #").next().unwrap_or(value).trim();
            return m(at.line, "this value has a colon and a space in it, which YAML reads as another key".into(), format!("put the value in quotes: `{dash}{key}: {}`", quoted(value)));
        }
        if let Some(p) = above(at.line) {
            return m(at.line, format!("`{}` is indented further than `{}` above it", short(here), short(line(p))), format!("start it at the same column as `{}`", short(line(p))));
        }
    }
    if problem.contains("did not find expected key") {
        if tok == "-" || tok.starts_with("- ") {
            let item = (from_line.min(at.line)..at.line).rev().chain((1..from_line.min(at.line)).rev()).find(|&i| {
                let t = line(i).trim_start();
                t == "-" || t.starts_with("- ")
            });
            return match item {
                Some(i) if lead(line(i)) != lead(here) => m(at.line, format!("`{}` isn't lined up with `{}` on line {i}", short(tok), short(line(i))), "start each `- ` at the same column".into()),
                _ => m(at.line, format!("`{}` is a list item where a key belongs", short(tok)), "a list goes on the lines under its key, one step in".into()),
            };
        }
        if before.trim_end().ends_with(['"', '\'']) {
            return m(at.line, "there's more after the closing quote".into(), "put all of the value inside the quotes".into());
        }
        let key = |l: &str| {
            let t = l.trim_start();
            match t.strip_prefix("- ") {
                // A list item that's just a value (`- git`) is shown as written, not as a key.
                Some(item) if !item.contains(':') => t.trim_end().to_string(),
                _ => {
                    let t = t.strip_prefix("- ").unwrap_or(t);
                    format!("{}:", t.split(':').next().unwrap_or(t).trim())
                }
            }
        };
        if from_line != at.line {
            let (k, parent) = (short(&key(tok)), short(&key(line(from_line))));
            return match above(at.line).filter(|&p| p != from_line && lead(line(p)) > lead(here) && lead(here) > lead(line(from_line))) {
                Some(p) => {
                    let sibling = short(&key(line(p)));
                    m(at.line, format!("`{k}` is indented less than `{sibling}` above it, and more than `{parent}` on line {from_line}"), format!("line it up with `{sibling}` or with `{parent}`, by where it belongs"))
                }
                None => m(at.line, format!("`{k}` isn't lined up with `{parent}` on line {from_line}"), "keys at the same level start at the same column".into()),
            };
        }
    }
    if problem.contains("expected '-' indicator") {
        return m(at.line, format!("`{}` is in the list that starts on line {from_line}, but doesn't start with `- `", short(tok)), "start it with `- `, or move it out of the list".into());
    }
    if problem.contains("could not find expected ':'") {
        let word = short(line(from_line));
        let in_list = above(from_line).is_some_and(|p| line(p).trim_start().starts_with("- "));
        let hint = if in_list { format!("start it with `- ` like the line above, or end it with a colon if it's a key: `{word}:`") } else { format!("a key ends with a colon: `{word}:`") };
        return m(from_line, format!("`{word}` has no colon after it, so it isn't a key"), hint);
    }
    if problem.contains("block sequence entries are not allowed") {
        let key = before.trim_end().trim_end_matches(':').trim();
        return m(at.line, "a list can't start on the same line as its key".into(), format!("put `{}` on the line under `{key}:`, one step in", short(tok)));
    }
    if problem.contains("cannot start any token") {
        if let Some(c) = tok.chars().next().filter(|c| matches!(c, '@' | '`')) {
            let value = tok.split(" #").next().unwrap_or(tok).trim();
            let fixed = format!("{}{}", before.trim_start(), quoted(value));
            let hint = if fixed.contains('`') { "put it in quotes".to_string() } else { format!("put it in quotes: `{fixed}`") };
            return m(at.line, format!("a value can't start with {c} in YAML"), hint);
        }
    }
    if problem.contains("tag handle") {
        return m(at.line, format!("`{}` isn't a tag YAML knows", short(tok.split_whitespace().next().unwrap_or(tok))), "take it out".into());
    }
    m(at.line, format!("YAML can't read this line ({problem})"), "check that it's indented with spaces like the lines around it, and that each key ends with a colon".into())
}

/// serde_yaml's words for what the parser read but serde_yaml won't take, made plain.
fn serde_mistake(scan: &Scan, e: &serde_yaml::Error) -> Mistake {
    let said = e.to_string();
    let line = e.location().map_or(0, |l| l.line());
    let column = e.location().map_or(0, |l| l.column());
    let m = |line: usize, message: String, hint: &str| Mistake { line, column: 1, message, hint: Some(hint.into()) };
    if said.contains("more than one document") {
        return m(scan.docs.first().copied().unwrap_or(line), "`---` starts a second document here, and a nami file is one document".into(), "take out the `---`");
    }
    if let Some((key, first, again)) = scan.twice.first().filter(|_| said.contains("duplicate entry")) {
        return m(*again, format!("`{key}:` is written twice in the same place, first on line {first}"), "keep one, with what's under both in it");
    }
    if let Some((name, at)) = scan.unknown.first().filter(|_| said.contains("unknown anchor")) {
        return m(*at, format!("`*{name}` uses a value named `&{name}`, and there's none before it"), "write the value out here");
    }
    Mistake { line, column, message: said.split(" at line ").next().unwrap_or(&said).to_string(), hint: None }
}

fn tree(evs: &mut std::slice::Iter<'_, Ev>) -> Option<Node> {
    match evs.next()? {
        Ev::Leaf(s) => Some(Node::Leaf(s.clone())),
        Ev::Start(map, props) => {
            let mut items = Vec::new();
            while !matches!(evs.as_slice().first()?, Ev::End) {
                items.push(tree(evs)?);
            }
            evs.next();
            Some(Node::Coll { map: *map, props: props.clone(), items })
        }
        Ev::End => None,
    }
}

/// A value's text on one line: a quoted or plain value that goes on over lines is the same
/// with its lines joined by a space, unless a blank line is in it.
fn leaf(s: &str) -> Option<String> {
    if !s.contains('\n') {
        return Some(s.to_string());
    }
    let lines: Vec<&str> = s.lines().map(str::trim).collect();
    (!lines.iter().any(|l| l.is_empty())).then(|| lines.join(" "))
}

/// What follows `key:` on its line, and the lines under it, `ind` in.
fn under(n: &Node, ind: usize) -> Option<(String, Vec<String>)> {
    match n {
        Node::Leaf(s) => {
            let s = leaf(s)?;
            Some((if s.is_empty() { String::new() } else { format!(" {s}") }, Vec::new()))
        }
        Node::Coll { map, props, items } if items.is_empty() => {
            let props = if props.is_empty() { String::new() } else { format!(" {props}") };
            Some((format!("{props} {}", if *map { "{}" } else { "[]" }), Vec::new()))
        }
        Node::Coll { map, props, items } => {
            let props = if props.is_empty() { String::new() } else { format!(" {props}") };
            Some((props, if *map { entries(items, ind)? } else { list(items, ind)? }))
        }
    }
}

fn entries(items: &[Node], ind: usize) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for pair in items.chunks(2) {
        let Node::Leaf(k) = &pair[0] else { return None };
        let k = leaf(k).filter(|k| !k.is_empty())?;
        let (tail, rest) = under(pair.get(1)?, ind + 2)?;
        out.push(format!("{}{k}:{tail}", " ".repeat(ind)));
        out.extend(rest);
    }
    Some(out)
}

fn list(items: &[Node], ind: usize) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for n in items {
        out.extend(item(n, ind)?);
    }
    Some(out)
}

fn item(n: &Node, ind: usize) -> Option<Vec<String>> {
    let pad = " ".repeat(ind);
    match n {
        Node::Coll { map, props, items } if !items.is_empty() && props.is_empty() => {
            let mut lines = if *map { entries(items, ind + 2)? } else { list(items, ind + 2)? };
            lines[0] = format!("{pad}- {}", &lines[0][ind + 2..]);
            Some(lines)
        }
        other => {
            let (tail, rest) = under(other, ind + 2)?;
            let mut out = vec![format!("{pad}-{tail}")];
            out.extend(rest);
            Some(out)
        }
    }
}

/// A brace or bracket collection read through: its warning, with the lines that write it
/// out, and those lines in place of it for [`block_style`].
fn finish(sc: &mut Scan, text: &str, c: Capture, end: Mark) {
    if c.evs.len() <= 2 {
        return;
    }
    let node = tree(&mut c.evs.iter());
    // A secret written plainly, `{ "!secret": x }`: the one way to write it on its key's line.
    if let Some(Node::Coll { map: true, items, .. }) = &node
        && items.len() == 2
        && matches!(&items[0], Node::Leaf(k) if k == "\"!secret\"" || k == "'!secret'")
    {
        return;
    }
    let at_line = |column: usize, lines: Vec<String>| -> Vec<String> { lines.into_iter().map(|l| format!("{}{l}", " ".repeat(column))).collect() };
    // The lines that write it out, the first where it is (after its key or `- `).
    let (shown, here): (Option<Vec<String>>, Option<(usize, Vec<String>)>) = match (&node, &c.place) {
        (Some(n), Place::Value { key, column, colon }) => {
            let shown = under(n, 2).map(|(tail, rest)| [vec![format!("{key}:{tail}")], rest].concat());
            let here = under(n, column + 2).map(|(tail, rest)| (*colon, [vec![tail], rest].concat()));
            (shown, here)
        }
        (Some(n), Place::Item { column }) => {
            let shown = item(n, 0);
            let lead = format!("{}- ", " ".repeat(*column));
            let fits = text[line_start(text, c.start.index)..c.start.index] == lead;
            let here = item(n, *column).filter(|_| fits).map(|mut lines| {
                lines[0] = lines[0][column + 2..].to_string();
                (c.start.index, lines)
            });
            (shown, here)
        }
        (Some(Node::Coll { map, props, items }), Place::Root) if props.is_empty() => {
            let lines = if *map { entries(items, 0) } else { list(items, 0) };
            let fits = line_start(text, c.start.index) == c.start.index;
            (lines.clone(), lines.filter(|_| fits).map(|l| (c.start.index, at_line(0, l))))
        }
        _ => (None, None),
    };
    let message = if c.map { "braces write a map on one line, and nami files write a key a line" } else { "brackets write a list on one line, and nami files write an item a line" };
    let hint = shown.map(|l| format!("write it as:\n{}", l.join("\n")));
    stray(sc, c.start, message.to_string(), hint);
    // A comment inside it would be lost.
    let mut bare = text[c.start.index..end.index].to_string();
    for (a, b) in c.leaves.iter().rev() {
        bare.replace_range(a - c.start.index..b - c.start.index, "");
    }
    let to = line_end(text, end.index);
    let after = text[end.index..to].trim();
    let with = here.filter(|_| !bare.contains('#') && (after.is_empty() || after.starts_with('#'))).and_then(|(from, mut lines)| {
        if !text[from..c.start.index].trim().is_empty() {
            return None;
        }
        if !after.is_empty() {
            lines[0] = format!("{}  {after}", lines[0].trim_end());
        }
        Some((from, lines.join("\n")))
    });
    match with {
        Some((from, with)) => sc.flows.push(Flow { from, to, with: Some(with) }),
        None => sc.flows.push(Flow { from: c.start.index, to, with: None }),
    }
}

fn scan(text: &str) -> Scan {
    let mut sc = Scan::default();
    let mut stack: Vec<Frame> = Vec::new();
    let mut capture: Option<Capture> = None;
    let mut anchors: Vec<(String, usize)> = Vec::new();
    let mut docs = 0;
    // A `<<:` key's line: its `*name` is said with it.
    let mut merge = 0;
    fn done(stack: &mut [Frame]) {
        if let Some(f) = stack.last_mut().filter(|f| f.map) {
            f.key = None;
            f.key_at = None;
        }
    }
    fn wants_key(stack: &[Frame]) -> bool {
        stack.last().is_some_and(|f| f.map && f.key.is_none())
    }
    fn path(stack: &[Frame]) -> Vec<Seg> {
        stack.iter().map(|f| if f.map { Seg::Key(f.key.clone().unwrap_or_default()) } else { Seg::Item }).collect()
    }
    // SAFETY: the parser stays where it is (it points at itself while it
    // reads a string), reads `text` while it lives, and is deleted once;
    // each event is read only as its type says, and deleted once.
    unsafe {
        let mut parser = MaybeUninit::<sys::yaml_parser_t>::uninit();
        let parser = parser.as_mut_ptr();
        if sys::yaml_parser_initialize(parser).fail {
            sc.mistake = Some(Mistake { line: 0, column: 0, message: "can't read YAML here".into(), hint: None });
            return sc;
        }
        sys::yaml_parser_set_encoding(parser, sys::YAML_UTF8_ENCODING);
        sys::yaml_parser_set_input_string(parser, text.as_ptr(), text.len() as u64);
        loop {
            let mut event = MaybeUninit::<sys::yaml_event_t>::uninit();
            let event = event.as_mut_ptr();
            if sys::yaml_parser_parse(parser, event).fail {
                let p = &*parser;
                let problem = c_text(p.problem.cast());
                let context = c_text(p.context.cast());
                sc.mistake = Some(explain(text, &problem, mark(&p.problem_mark), &context, mark(&p.context_mark)));
                break;
            }
            let kind = (*event).type_;
            let start = mark(&(*event).start_mark);
            let end = mark(&(*event).end_mark);
            let src = || text.get(start.index..end.index).unwrap_or("").to_string();
            if let Some(c) = capture.as_mut() {
                match kind {
                    sys::YAML_SCALAR_EVENT | sys::YAML_ALIAS_EVENT => {
                        c.evs.push(Ev::Leaf(src()));
                        c.leaves.push((start.index, end.index));
                    }
                    sys::YAML_SEQUENCE_START_EVENT | sys::YAML_MAPPING_START_EVENT => c.evs.push(Ev::Start(kind == sys::YAML_MAPPING_START_EVENT, props(text, start.index))),
                    sys::YAML_SEQUENCE_END_EVENT | sys::YAML_MAPPING_END_EVENT => c.evs.push(Ev::End),
                    _ => {}
                }
            }
            match kind {
                sys::YAML_STREAM_END_EVENT => {
                    sys::yaml_event_delete(event);
                    break;
                }
                sys::YAML_DOCUMENT_START_EVENT => {
                    stack.clear();
                    docs += 1;
                    let d = &(*event).data.document_start;
                    if docs > 1 {
                        sc.docs.push(start.line);
                    } else if !d.implicit {
                        let n = text.lines().position(|l| l.starts_with("---")).map_or(start.line, |i| i + 1);
                        let directive = !d.version_directive.is_null() || d.tag_directives.start != d.tag_directives.end;
                        let what = if directive { "`%` lines and `---` start a YAML document" } else { "`---` starts a YAML document" };
                        stray(&mut sc, Mark { line: if directive { start.line } else { n }, ..start }, format!("{what}, and a nami file is one, so it isn't needed"), Some("take it out".into()));
                    }
                }
                sys::YAML_DOCUMENT_END_EVENT => {
                    if !(*event).data.document_end.implicit {
                        stray(&mut sc, start, "`...` ends a YAML document, and a nami file is one, so it isn't needed".into(), Some("take it out".into()));
                    }
                }
                sys::YAML_SCALAR_EVENT => {
                    let s = &(*event).data.scalar;
                    let value = String::from_utf8_lossy(std::slice::from_raw_parts(s.value, s.length as usize)).into_owned();
                    note_props(&mut sc, text, start, c_text(s.anchor), c_text(s.tag), &mut anchors);
                    let in_flow = stack.iter().any(|f| f.flow);
                    if wants_key(&stack) {
                        if value == "<<" && s.style == sys::YAML_PLAIN_SCALAR_STYLE && s.tag.is_null() {
                            stray(&mut sc, start, "`<<:` doesn't merge in nami files: `<<` is read as a key of its own".into(), Some("write the keys out here instead".into()));
                            merge = start.line;
                        }
                        if let Some(f) = stack.last_mut() {
                            if let Some((_, first)) = f.seen.iter().find(|(k, _)| *k == value) {
                                sc.twice.push((value.clone(), *first, start.line));
                            }
                            f.seen.push((value.clone(), start.line));
                            f.key = Some(value);
                            f.key_at = Some((start.index, end.index, start.column));
                        }
                    } else {
                        let plain = s.style == sys::YAML_PLAIN_SCALAR_STYLE && s.tag.is_null();
                        if plain && !is_null(&value) && wants_text(&path(&stack)) {
                            sc.spots.push(start.index);
                        }
                        if plain && !in_flow && end.line > start.line && sc.mistake.is_none() {
                            sc.mistake = folded(text, start, end, &value, &stack);
                        }
                        done(&mut stack);
                    }
                }
                sys::YAML_ALIAS_EVENT => {
                    let name = c_text((*event).data.alias.anchor);
                    match anchors.iter().rev().find(|(a, _)| *a == name) {
                        None => sc.unknown.push((name, start.line)),
                        Some((_, line)) if start.line != merge => {
                            let line = *line;
                            stray(&mut sc, start, format!("`*{name}` uses the value named on line {line} again, and nami files write each value out where it's used"), Some(format!("write that value out here instead of `*{name}`")));
                        }
                        Some(_) => {}
                    }
                    if wants_key(&stack) {
                        if let Some(f) = stack.last_mut() {
                            f.key = Some(String::new());
                        }
                    } else {
                        done(&mut stack);
                    }
                }
                sys::YAML_SEQUENCE_START_EVENT | sys::YAML_MAPPING_START_EVENT => {
                    let map = kind == sys::YAML_MAPPING_START_EVENT;
                    let (anchor, tag, flow) = if map {
                        let m = &(*event).data.mapping_start;
                        (m.anchor, m.tag, m.style == sys::YAML_FLOW_MAPPING_STYLE)
                    } else {
                        let q = &(*event).data.sequence_start;
                        (q.anchor, q.tag, q.style == sys::YAML_FLOW_SEQUENCE_STYLE)
                    };
                    note_props(&mut sc, text, start, c_text(anchor), c_text(tag), &mut anchors);
                    let is_key = wants_key(&stack);
                    if flow && capture.is_none() {
                        let place = match stack.last() {
                            _ if is_key => Place::Key,
                            None => Place::Root,
                            Some(f) if f.map => match f.key_at {
                                Some((from, to, column)) => {
                                    let colon = text[to..].find(':').map_or(to, |i| to + i + 1);
                                    Place::Value { key: text[from..to].to_string(), column, colon }
                                }
                                None => Place::Key,
                            },
                            Some(f) => Place::Item { column: f.start.column },
                        };
                        capture = Some(Capture { depth: stack.len(), start, map, place, evs: vec![Ev::Start(map, props(text, start.index))], leaves: Vec::new() });
                    }
                    stack.push(Frame { map, flow, key: None, key_at: None, is_key, seen: Vec::new(), start });
                }
                sys::YAML_SEQUENCE_END_EVENT | sys::YAML_MAPPING_END_EVENT => {
                    let f = stack.pop();
                    if capture.as_ref().is_some_and(|c| c.depth == stack.len()) {
                        if let Some(c) = capture.take() {
                            finish(&mut sc, text, c, end);
                        }
                    }
                    if f.is_some_and(|f| f.is_key) {
                        if let Some(p) = stack.last_mut() {
                            p.key = Some(String::new());
                        }
                    } else {
                        done(&mut stack);
                    }
                }
                _ => {}
            }
            sys::yaml_event_delete(event);
        }
        sys::yaml_parser_delete(parser);
    }
    sc.spots.sort_unstable();
    sc.strays.sort_by_key(|s| s.line);
    sc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(v: &'a Value, path: &[&str]) -> &'a Value {
        path.iter().fold(v, |v, k| match k.parse::<usize>() {
            Ok(i) => &v[i],
            Err(_) => &v[*k],
        })
    }

    #[test]
    fn versions_are_as_written_in_any_style() {
        for text in [
            "packages:\n  - python3: 3.10\n",
            "packages: [{python3: 3.10}]\n",
            "packages:\n  - \"python3\": 3.10\n",
            "packages:\n  - python3:\n      version: 3.10\n",
            "packages: [ { python3: { version: 3.10 } } ]\n",
        ] {
            let v = from_str(text).unwrap();
            let item = &v["packages"][0]["python3"];
            let got = item.as_str().or_else(|| item["version"].as_str());
            assert_eq!(got, Some("3.10"), "{text}");
        }
    }

    #[test]
    fn only_versions_and_env_are_text() {
        let text = "files:\n  ~/notes: { python3: 3.12 }\n  ~/a.yaml: { env: { A: 1.10 } }\npackages:\n  - python3: 3.10\n  - git:\n      ~/.gitconfig: { core: { x: 1.5 } }\nhistory: 5\nsettings:\n  org.gnome.desktop.interface: { text-scaling-factor: 1.25 }\n";
        let v = from_str(text).unwrap();
        assert_eq!(get(&v, &["packages", "0", "python3"]).as_str(), Some("3.10"));
        assert!(get(&v, &["files", "~/notes", "python3"]).is_number());
        assert!(get(&v, &["files", "~/a.yaml", "env", "A"]).is_number());
        assert!(get(&v, &["packages", "1", "git", "~/.gitconfig", "core", "x"]).is_number());
        assert!(v["history"].is_number());
        assert!(get(&v, &["settings", "org.gnome.desktop.interface", "text-scaling-factor"]).is_f64());
    }

    #[test]
    fn env_values_are_the_text_written() {
        let text = "env:\n  PORT: 8080\n  V: 3.10\n  DEBUG: true\n  OFF: no\n  EMPTY:\n  Q: \"x\"\nservices:\n  - api:\n      env: { WORKERS: 4 }\n      version: 1.10\nexports: { URL: 5 }\nbundle: { version: 2.0 }\n";
        let v = from_str(text).unwrap();
        assert_eq!(v["env"]["PORT"].as_str(), Some("8080"));
        assert_eq!(v["env"]["V"].as_str(), Some("3.10"));
        assert_eq!(v["env"]["DEBUG"].as_str(), Some("true"));
        assert_eq!(v["env"]["OFF"].as_str(), Some("no"));
        assert!(v["env"]["EMPTY"].is_null());
        assert_eq!(v["env"]["Q"].as_str(), Some("x"));
        assert_eq!(get(&v, &["services", "0", "api", "env", "WORKERS"]).as_str(), Some("4"));
        assert_eq!(get(&v, &["services", "0", "api", "version"]).as_str(), Some("1.10"));
        let v2 = from_str("services:\n  db: { env: { X: 1.0 } }\n").unwrap();
        assert_eq!(get(&v2, &["services", "db", "env", "X"]).as_str(), Some("1.0"));
        assert_eq!(v["exports"]["URL"].as_str(), Some("5"));
        assert_eq!(v["bundle"]["version"].as_str(), Some("2.0"));
    }

    #[test]
    fn a_value_in_its_place() {
        let p = |s: &str| s.split('.').map(String::from).collect::<Vec<_>>();
        assert_eq!(at(&p("env.V"), false, "3.10"), Some(Value::from("3.10")));
        assert_eq!(at(&p("env.DEBUG"), false, "true"), Some(Value::from("true")));
        assert_eq!(at(&p("history"), false, "5"), Some(Value::from(5)));
        let item = at(&p("packages"), true, "python3: 3.10").unwrap();
        assert_eq!(item["python3"].as_str(), Some("3.10"));
        let whole = at(&p("packages"), true, "vim:\n  version: 9.10").unwrap();
        assert_eq!(whole["vim"]["version"].as_str(), Some("9.10"));
    }

    /// The mistake in `text`: its line, message and hint.
    fn mistake(text: &str) -> (usize, String, String) {
        let m = from_str(text).unwrap_err();
        (m.line, m.message, m.hint.unwrap_or_default())
    }

    #[test]
    fn a_tab_that_indents_is_said_plainly() {
        for (text, line) in [("packages:\n\t- git\n", 2), ("packages:\n  - git\n\t- jq\n", 3), ("home:\n  env:\n\tA: b\n", 3), ("home:\n  env:\n  \tA: b\n", 3)] {
            let (n, msg, hint) = mistake(text);
            assert_eq!((n, msg.as_str()), (line, "this line is indented with a tab, and nami files indent with spaces"), "{text:?}");
            assert!(hint.contains("spaces"), "{hint}");
        }
        // A tab after a key's colon is only a space.
        assert_eq!(from_str("hostname:\tada\n").unwrap()["hostname"].as_str(), Some("ada"));
    }

    #[test]
    fn a_list_item_out_of_line_isnt_folded_into_the_one_above() {
        let (n, msg, hint) = mistake("packages:\n  - git\n   - ripgrep\n");
        assert_eq!(n, 3);
        assert_eq!(msg, "`- ripgrep` is indented further than `- git` above it, so the two became one item, \"git - ripgrep\"");
        assert_eq!(hint, "line them up: start each `- ` at the same column");
        let (n, msg, hint) = mistake("packages: git\n  - ripgrep\n");
        assert_eq!((n, msg.as_str()), (2, "`- ripgrep` is under `packages: git`, so it became part of that value, \"git - ripgrep\""));
        assert!(hint.contains("end the line at `packages:`"), "{hint}");
        let (n, msg, hint) = mistake("packages\n  - git\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (2, "`- git` became part of the text on line 1, \"packages - git\"", "a key ends with a colon: `packages:`"));
        // Text that goes on over lines is still text, and a quoted dash is meant.
        assert_eq!(from_str("about: a tool\n  that runs\n").unwrap()["about"].as_str(), Some("a tool that runs"));
        assert!(from_str("about: \"a tool\n  - that runs\"\n").is_ok());
    }

    #[test]
    fn keys_and_items_out_of_line() {
        let (n, msg, hint) = mistake("home:\n  env:\n    A: b\n   B: c\n");
        assert_eq!((n, msg.as_str()), (4, "`B:` is indented less than `A:` above it, and more than `env:` on line 2"));
        assert_eq!(hint, "line it up with `A:` or with `env:`, by where it belongs");
        let (n, msg, _) = mistake("packages:\n  - git\n env:\n  A: b\n");
        assert_eq!((n, msg.as_str()), (3, "`env:` is indented less than `- git` above it, and more than `packages:` on line 1"));
        let (n, msg, _) = mistake("home:\n    env: x\n  aliases: y\n");
        assert_eq!((n, msg.as_str()), (3, "`aliases:` is indented less than `env:` above it, and more than `home:` on line 1"));
        let (n, msg, hint) = mistake("packages:\n    - git\n  - jq\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (3, "`- jq` isn't lined up with `- git` on line 2", "start each `- ` at the same column"));
        let (n, msg, _) = mistake("home:\n  env:\n    A: b\n  - jq\n");
        assert_eq!((n, msg.as_str()), (4, "`- jq` is a list item where a key belongs"));
        let (n, msg, hint) = mistake("home:\n  env:\n    A: b\n     C: d\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (4, "`C: d` is indented further than `A: b` above it", "start it at the same column as `A: b`"));
        let (n, msg, _) = mistake("packages:\n  - git\n  : x\n");
        assert_eq!((n, msg.as_str()), (3, "`: x` is in the list that starts on line 2, but doesn't start with `- `"));
    }

    #[test]
    fn a_key_without_its_colon() {
        let (n, msg, hint) = mistake("packages:\n  - git\n  jq\n");
        assert_eq!((n, msg.as_str()), (3, "`jq` has no colon after it, so it isn't a key"));
        assert!(hint.starts_with("start it with `- ` like the line above"), "{hint}");
        let (n, _, hint) = mistake("home:\n  env:\n    A: b\n    C\nhostname: x\n");
        assert_eq!((n, hint.as_str()), (4, "a key ends with a colon: `C:`"));
    }

    #[test]
    fn values_that_need_quotes() {
        let (n, msg, hint) = mistake("hostname: run: fast\n");
        assert_eq!((n, msg.as_str()), (1, "this value has a colon and a space in it, which YAML reads as another key"));
        assert_eq!(hint, "put the value in quotes: `hostname: \"run: fast\"`");
        let (_, _, hint) = mistake("packages:\n  - git: setup: x  # mine\n");
        assert_eq!(hint, "put the value in quotes: `- git: \"setup: x\"`");
        let (n, msg, hint) = mistake("hostname: \"ada\" laptop\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (1, "there's more after the closing quote", "put all of the value inside the quotes"));
        let (n, msg, hint) = mistake("hostname: @ada\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (1, "a value can't start with @ in YAML", "put it in quotes: `hostname: \"@ada\"`"));
        let (n, msg, _) = mistake("hostname: \"ada\npackages:\n  - git\n");
        assert_eq!((n, msg.as_str()), (1, "the quote that starts on this line is never closed"));
        let (n, msg, hint) = mistake("files:\n  ~/a: \"C:\\dir\"\n");
        assert_eq!(n, 2);
        assert!(msg.contains("escape"), "{msg}");
        assert_eq!(hint, "for text with backslashes, use single quotes: 'C:\\dir'");
    }

    #[test]
    fn more_mistakes_in_plain_words() {
        let (n, msg, hint) = mistake("packages: - git\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (1, "a list can't start on the same line as its key", "put `- git` on the line under `packages:`, one step in"));
        let (n, msg, _) = mistake("packages: [git, jq\nhostname: x\n");
        assert_eq!((n, msg.as_str()), (1, "the `[` on this line isn't closed with `]`, or a comma is missing in it"));
        let (n, msg, hint) = mistake("packages:\n  - git\npackages:\n  - jq\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (3, "`packages:` is written twice in the same place, first on line 1", "keep one, with what's under both in it"));
        let (n, msg, hint) = mistake("packages:\n  - git\n---\nhostname: x\n");
        assert_eq!((n, msg.as_str(), hint.as_str()), (3, "`---` starts a second document here, and a nami file is one document", "take out the `---`"));
        assert_eq!(mistake("packages:\n  - git\n---\n").0, 3);
        let (n, msg, _) = mistake("hostname: *nope\n");
        assert_eq!((n, msg.as_str()), (1, "`*nope` uses a value named `&nope`, and there's none before it"));
        let (n, msg, _) = mistake("%YAML 1.2\npackages:\n  - git\n");
        assert_eq!((n, msg.as_str()), (1, "`%YAML` lines aren't used in nami files"));
        let m = from_str("packages:\n\t- git\n").unwrap_err();
        assert_eq!(m.to_string(), "line 2: this line is indented with a tab, and nami files indent with spaces");
    }

    fn strays_in(text: &str) -> Vec<(usize, String, Option<String>)> {
        strays(text).into_iter().map(|s| (s.line, s.message, s.hint)).collect()
    }

    #[test]
    fn braces_and_brackets_warn_with_the_lines_that_write_them_out() {
        let s = strays_in("packages: [git, jq]\nfiles:\n  ~/.gitconfig:\n    user: { name: Ada Lovelace, email: ada@example.com }\n");
        assert_eq!(s.len(), 2, "{s:?}");
        assert_eq!(s[0].0, 1);
        assert_eq!(s[0].1, "brackets write a list on one line, and nami files write an item a line");
        assert_eq!(s[0].2.as_deref(), Some("write it as:\npackages:\n  - git\n  - jq"));
        assert_eq!(s[1].0, 4);
        assert_eq!(s[1].1, "braces write a map on one line, and nami files write a key a line");
        assert_eq!(s[1].2.as_deref(), Some("write it as:\nuser:\n  name: Ada Lovelace\n  email: ada@example.com"));
        let s = strays_in("packages:\n  - { python3: 3.10, with: [numpy, { a: b }] }\n");
        assert_eq!(s.len(), 1, "one warning for the outermost: {s:?}");
        assert_eq!(s[0].2.as_deref(), Some("write it as:\n- python3: 3.10\n  with:\n    - numpy\n    - a: b"));
        // There's no other way to write an empty list or map.
        assert!(strays_in("packages: []\nenv: {}\nfiles:\n  ~/a.json:\n    list: []\n").is_empty());
        assert!(strays_in("packages:\n  - git\nenv:\n  A: b\n").is_empty());
    }

    #[test]
    fn anchors_merges_tags_and_documents_warn() {
        let s = strays_in("aliases: &al\n  ll: ls -l\nshell:\n  zsh:\n    aliases: *al\nfiles:\n  ~/a.toml:\n    <<: *al\n");
        assert_eq!(s.len(), 3, "{s:?}");
        assert_eq!((s[0].0, s[0].1.as_str()), (1, "`&al` names a value to use again, and nami files write each value out where it's used"));
        assert_eq!((s[1].0, s[1].1.as_str()), (5, "`*al` uses the value named on line 1 again, and nami files write each value out where it's used"));
        assert_eq!((s[2].0, s[2].1.as_str()), (8, "`<<:` doesn't merge in nami files: `<<` is read as a key of its own"));
        let s = strays_in("files:\n  ~/a.toml:\n    a: !!str 1.10\n    b: !!int 3\n    c: !foo x\n    d: !secret age1abc\n");
        assert_eq!(s.len(), 3, "nami's own !secret is its way: {s:?}");
        assert_eq!((s[0].0, s[0].1.as_str()), (3, "`!!str` marks a value as text, and nami files use quotes for that"));
        assert_eq!((s[1].0, s[1].1.as_str()), (4, "`!!int` sets a value's type by hand, and nami files leave that to the value"));
        assert_eq!((s[2].0, s[2].1.as_str()), (5, "nami doesn't know the tag `!foo`"));
        assert!(strays_in("settings:\n  a.b:\n    sources: !gvariant \"[('xkb', 'us')]\"\n").is_empty());
        let s = strays_in("---\npackages:\n  - git\n...\n");
        assert_eq!(s.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 4]);
        assert_eq!(s[0].1, "`---` starts a YAML document, and a nami file is one, so it isn't needed");
        // They still read as they did, so a file keeps applying.
        let v = from_str("---\npackages: [git, { python3: 3.10 }]\nenv: { V: 1.10 }\n").unwrap();
        assert_eq!(v["packages"][1]["python3"].as_str(), Some("3.10"));
        assert_eq!(v["env"]["V"].as_str(), Some("1.10"));
    }

    #[test]
    fn written_out_a_line_at_a_time() {
        let text = "# mine\npackages: [git, jq]  # tools\nenv: { EDITOR: nvim, PAGER: \"less -R\" }\npackages2:\n  - { python3: 3.10, with: [numpy] }\n  - [a, b]\n  - git:\n      ~/.gitconfig:\n        user: { name: Ada }\nempty: []\nlong: [\n  a, b,\n  c\n]\n";
        let out = block_style(text).unwrap();
        assert_eq!(out, "# mine\npackages:  # tools\n  - git\n  - jq\nenv:\n  EDITOR: nvim\n  PAGER: \"less -R\"\npackages2:\n  - python3: 3.10\n    with:\n      - numpy\n  - - a\n    - b\n  - git:\n      ~/.gitconfig:\n        user:\n          name: Ada\nempty: []\nlong:\n  - a\n  - b\n  - c\n");
        assert!(strays(&out).is_empty());
        assert_eq!(from_str(&out).unwrap(), from_str(text).unwrap());
        // A comment inside one would be lost: it's left for a person.
        assert_eq!(block_style("a: [x, # the x\n  y]\n"), None);
        assert_eq!(block_style("packages:\n  - git\n"), None);
    }

    #[test]
    fn a_recipes_version_is_text() {
        let v = from_str("name: hello\nversion: 1.10\n").unwrap();
        assert_eq!(v["version"].as_str(), Some("1.10"));
    }

    #[test]
    fn lines_stay_and_bad_yaml_is_left_to_serde() {
        let text = "packages:\n  - a: 1.0\n  - b: [\n";
        assert_eq!(as_written(text), text);
        assert!(from_str(text).is_err());
        let fine = "packages:\n  - a: 1.0\n";
        assert_eq!(as_written(fine).lines().count(), fine.lines().count());
    }

    #[test]
    fn anchors_and_complex_keys_dont_confuse_it() {
        let text = "x: &v 3.10\npackages:\n  - ? [a, b]\n    : 1\n  - c: 2.50\nenv: { A: *v }\n";
        let v = from_str(text).unwrap();
        assert_eq!(get(&v, &["packages", "1", "c"]).as_str(), Some("2.50"));
    }
}
