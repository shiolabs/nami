//! `part level amount { ... }`: a piece of a view with values of its own, written above the
//! component or in a parts.nami it imports. A use of one is replaced by its lines before anything
//! is checked, with what it's given in the places of its names. So the program has no parts, and a
//! control in one can change the value it was given.

use std::collections::{BTreeMap, BTreeSet};

use super::super::{Import, Mistake, Node, Row, hinted, mistake, plain, text};
use super::{KINDS, TOP, mentions};

/// The lines of an imported file are from here on, a file's after another's.
pub const APART: usize = 1 << 24;
/// Parts in parts.
const DEEP: usize = 8;
/// The lines all uses together become.
const MOST: usize = 20_000;

#[derive(Clone)]
pub struct Part {
    pub takes: Vec<String>,
    pub rows: Vec<Row>,
    pub line: usize,
    pub used: bool,
}

/// What a file of parts has.
pub struct File {
    pub imports: Vec<Import>,
    pub parts: BTreeMap<String, Part>,
}

fn is_free(name: &str) -> bool {
    super::is_name(name) && !KINDS.iter().any(|k| k.name == name) && !TOP.contains(&name) && !["click", "change"].contains(&name)
}

/// The part after its word, checked for what can be seen without a use of it.
pub fn made(line: usize, words: &[String], rows: Vec<Row>, all: &mut BTreeMap<String, Part>) -> Result<(), Mistake> {
    let how = "part level amount { ... }: its name, then a name for each value it takes";
    let Some((name, takes)) = words.split_first() else { return Err(hinted(line, "part needs a name", how)) };
    if let Some(bad) = words.iter().find(|w| !is_free(w)) {
        return Err(hinted(line, format!("{bad} can't be a name here: it's taken, or not small letters, digits and -"), how));
    }
    if let Some(twice) = takes.iter().enumerate().find(|(i, t)| takes[..*i].contains(t)).map(|(_, t)| t) {
        return Err(mistake(line, format!("part {name} takes {twice} twice")));
    }
    if all.insert(name.clone(), Part { takes: takes.to_vec(), rows, line, used: false }).is_some() {
        return Err(hinted(line, format!("part {name} is there twice"), "Keep one."));
    }
    Ok(())
}

/// What a name in a part stands for at one use of it.
enum Is {
    Value(Node),
    Block(Vec<Row>),
}

/// The names a part makes itself: its for's, and those in their data.
fn own(rows: &[Row], out: &mut BTreeSet<String>) {
    for r in rows {
        if text(&r.name) == Some("for") {
            out.extend(r.values.first().and_then(text).map(String::from));
            for d in r.values.iter().filter_map(|v| if let Node::Rows(rows) = v { Some(rows) } else { None }).flatten().filter(|d| text(&d.name) == Some("data")) {
                d.values.iter().for_each(|v| if let Node::Rows(lines) = v { out.extend(lines.iter().filter_map(|l| text(&l.name)).map(String::from)) });
            }
        }
        r.values.iter().for_each(|v| if let Node::Rows(rows) = v { own(rows, out) });
    }
}

fn uses_as_block(rows: &[Row], name: &str) -> bool {
    rows.iter().any(|r| r.values.is_empty() && text(&r.name) == Some(name) || r.values.iter().any(|v| matches!(v, Node::Rows(rows) if uses_as_block(rows, name))))
}

/// `{amount}` in a text, with what amount is.
fn in_text(t: &str, is: &BTreeMap<String, Is>) -> String {
    let (mut out, mut rest) = (String::new(), t);
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with("{{") {
            out.push_str("{{");
            rest = &rest[2..];
            continue;
        }
        let Some(end) = rest.find('}') else { break };
        let said = rest[1..end].trim();
        let (name, field) = said.split_once('.').map_or((said, None), |(n, f)| (n, Some(f)));
        match (is.get(name), field) {
            (Some(Is::Value(Node::Text(t))), None) => out.push_str(t),
            (Some(Is::Value(Node::Word(w))), None) if !matches!(plain(w), serde_yaml::Value::String(_)) => out.push_str(w),
            (Some(Is::Value(Node::Word(w))), _) => out.push_str(&format!("{{{w}{}}}", field.map(|f| format!(".{f}")).unwrap_or_default())),
            _ => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

fn node(n: &Node, is: &BTreeMap<String, Is>) -> Node {
    match n {
        Node::Word(w) => {
            let (name, field) = w.split_once('.').map_or((w.as_str(), None), |(n, f)| (n, Some(f)));
            match (is.get(name), field) {
                (Some(Is::Value(v)), None) => v.clone(),
                (Some(Is::Value(Node::Word(to))), Some(f)) => Node::Word(format!("{to}.{f}")),
                _ => n.clone(),
            }
        }
        Node::Text(t) => Node::Text(in_text(t, is)),
        Node::Rows(rows) => Node::Rows(filled(rows, is, false)),
        n => n.clone(),
    }
}

fn filled(rows: &[Row], is: &BTreeMap<String, Is>, names: bool) -> Vec<Row> {
    let mut out = Vec::new();
    for r in rows {
        let name = text(&r.name).unwrap_or_default();
        if r.values.is_empty() && let Some(Is::Block(rows)) = is.get(name) {
            out.extend(rows.iter().cloned());
            continue;
        }
        let mut r = r.clone();
        r.values = match (name, r.values.as_slice()) {
            ("data", [Node::Rows(lines)]) => vec![Node::Rows(filled(lines, is, true))],
            (_, values) => values.iter().map(|v| node(v, is)).collect(),
        };
        if names && let Some(Is::Value(to)) = is.get(name) {
            r.name = to.clone();
        }
        out.push(r);
    }
    out
}

/// The uses in `rows` replaced by their parts' lines.
pub struct Placing<'a> {
    pub parts: &'a mut BTreeMap<String, Part>,
    pub wrong: Vec<Mistake>,
    uses: usize,
    lines: usize,
}

impl<'a> Placing<'a> {
    pub fn of(parts: &'a mut BTreeMap<String, Part>) -> Self {
        Placing { parts, wrong: Vec::new(), uses: 0, lines: 0 }
    }

    pub fn rows(&mut self, rows: &[Row], within: &mut Vec<String>) -> Vec<Row> {
        let mut out = Vec::new();
        for r in rows {
            let mut r = r.clone();
            for v in &mut r.values {
                if let Node::Rows(rows) = v {
                    *rows = self.rows(rows, within);
                }
            }
            let name = text(&r.name).unwrap_or_default().to_string();
            if self.parts.contains_key(&name) { out.extend(self.used(&name, r, within)) } else { out.push(r) }
        }
        out
    }

    fn used(&mut self, name: &str, r: Row, within: &mut Vec<String>) -> Vec<Row> {
        let Some(part) = self.parts.get_mut(name) else { return Vec::new() };
        part.used = true;
        let part = part.clone();
        if within.iter().any(|w| w == name) || within.len() >= DEEP {
            self.wrong.push(hinted(r.line, format!("{name} can't be here: {}", if within.len() >= DEEP { format!("parts go {DEEP} deep") } else { "a part doesn't use itself".into() }), "A for goes through a list."));
            return Vec::new();
        }
        let (mut given, takes) = (r.values, &part.takes);
        let blocks: Vec<bool> = takes.iter().map(|t| uses_as_block(&part.rows, t)).collect();
        // (A block is left out where there's nothing in it.)
        if given.len() + 1 == takes.len() && blocks.last() == Some(&true) {
            given.push(Node::Rows(Vec::new()));
        }
        if given.len() != takes.len() {
            let takes = if takes.is_empty() { "nothing".to_string() } else { takes.join(", ") };
            self.wrong.push(mistake(r.line, format!("{name} takes {takes}, and here it has {} value{}", given.len(), if given.len() == 1 { "" } else { "s" })));
            return Vec::new();
        }
        self.uses += 1;
        let mut is: BTreeMap<String, Is> = BTreeMap::new();
        let mut locals = BTreeSet::new();
        own(&part.rows, &mut locals);
        // (Told apart from the names where it's used; what's said of them leaves the end out.)
        is.extend(locals.into_iter().map(|l| (l.clone(), Is::Value(Node::Word(format!("{l}--{}", self.uses))))));
        for ((t, v), block) in takes.iter().zip(given).zip(&blocks) {
            match (v, block) {
                (Node::Rows(rows), true) => drop(is.insert(t.clone(), Is::Block(rows))),
                (v @ (Node::Word(_) | Node::Text(_)), false) => drop(is.insert(t.clone(), Is::Value(v))),
                (_, true) => self.wrong.push(mistake(r.line, format!("{name}: {t} is a block: {{ ... }}"))),
                (_, false) => self.wrong.push(mistake(r.line, format!("{name}: {t} is one value: a name, a number, or text in quotes"))),
            }
        }
        let rows = filled(&part.rows, &is, false);
        self.lines += count(&rows);
        if self.lines > MOST {
            self.wrong.push(mistake(r.line, format!("the parts here become more than {MOST} lines")));
            return Vec::new();
        }
        within.push(name.to_string());
        let out = self.rows(&rows, within);
        within.pop();
        out
    }
}

fn count(rows: &[Row]) -> usize {
    rows.iter().map(|r| 1 + r.values.iter().map(|v| if let Node::Rows(rows) = v { count(rows) } else { 0 }).sum::<usize>()).sum()
}

/// A part sees what it's given, and none of the component's own names.
pub fn reaches(part: &Part, names: &[&str]) -> Option<(usize, String)> {
    let mut mine = BTreeSet::new();
    own(&part.rows, &mut mine);
    mine.extend(part.takes.iter().cloned());
    fn look(rows: &[Row], names: &[&str]) -> Option<(usize, String)> {
        rows.iter().find_map(|r| {
            // (A field's own word, as in `fill line`, is the word.)
            let of_look = r.values.len() == 1 && matches!(&r.values[0], Node::Word(w) if super::program::COLORS.contains(&w.as_str()) || ["start", "center", "end", "between", "row", "column"].contains(&w.as_str()));
            names.iter().find(|n| !of_look && mentions(&r.values, n)).map(|n| (r.line, n.to_string())).or_else(|| r.values.iter().find_map(|v| if let Node::Rows(rows) = v { look(rows, names) } else { None }))
        })
    }
    look(&part.rows, &names.iter().copied().filter(|n| !mine.contains(*n)).collect::<Vec<_>>())
}

/// An imported file's parts as they're used here, `kit.level`, and its lines told apart.
pub fn moved(file: File, here: &str, nth: usize) -> File {
    let own: Vec<String> = file.parts.keys().cloned().collect();
    fn rows(all: &mut [Row], own: &[String], here: &str, by: usize) {
        for r in all {
            r.line += by;
            r.end += by;
            if let Node::Word(w) = &mut r.name && own.contains(w) {
                *w = format!("{here}.{w}");
            }
            r.values.iter_mut().for_each(|v| if let Node::Rows(more) = v { rows(more, own, here, by) });
        }
    }
    let by = APART * (nth + 1);
    let parts = file.parts.into_iter().map(|(name, mut p)| {
        rows(&mut p.rows, &own, here, by);
        p.line += by;
        (format!("{here}.{name}"), p)
    });
    File { parts: parts.collect(), imports: file.imports.into_iter().map(|i| Import { line: i.line + by, ..i }).collect() }
}
