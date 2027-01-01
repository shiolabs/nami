//! What a component can import, for a person to look up: `nami component functions`, and the
//! website's page (site/src/data/docs/component-functions.json, which a test keeps the same). All of
//! it is from the tables the checker reads, so it says what is checked.
#![allow(dead_code)] // (Each program uses a part.)

use serde::Serialize;
use serde_json::Value;

use super::program::{self, DESKTOP, DRAWN, Drawn, Gives, HANDS, MOVES, PLACED, STD, Shape, Takes};

#[derive(Serialize, Debug)]
pub struct Entry {
    /// What the file imports it from: `std`.
    pub from: &'static str,
    /// What it imports: `list`.
    pub module: &'static str,
    pub name: &'static str,
    /// `value`, `function`, `action` or `element`.
    pub kind: &'static str,
    /// How it's written.
    pub written: String,
    pub about: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub takes: Vec<String>,
    /// Its type, as a file writes one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gives: String,
    /// There isn't always one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    /// What a person is asked to allow.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub asks: &'static str,
    /// What its block can have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<(String, String)>,
    /// A value as it may be; of a list, its first item.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub example: Value,
}

pub fn written(shape: &Shape) -> String {
    fn at(shape: &Shape, deep: usize) -> String {
        match shape {
            Shape::Text => "text".into(),
            Shape::Number => "number".into(),
            Shape::YesNo => "yes-no".into(),
            Shape::Time => "time".into(),
            Shape::Duration => "duration".into(),
            Shape::Bytes => "bytes".into(),
            Shape::Image => "picture".into(),
            Shape::Nothing => "none".into(),
            Shape::Any => "any".into(),
            Shape::List(of) => format!("list {}", at(of, deep)),
            Shape::Map(of) => format!("map {}", at(of, deep)),
            Shape::Record(fields) => {
                let tabs = "\t".repeat(deep + 1);
                let lines: String = fields.iter().map(|f| format!("{tabs}{} {}{}\n", f.name, at(&f.shape, deep + 1), if f.optional { " optional" } else { "" })).collect();
                format!("{{\n{lines}{}}}", "\t".repeat(deep))
            }
        }
    }
    at(shape, 0)
}

fn takes(t: Takes) -> &'static str {
    match t {
        Takes::Text => "text",
        Takes::Number => "number",
        Takes::Ordered => "number, bytes, duration or time",
        Takes::YesNo => "yes-no",
        Takes::Time => "time",
        Takes::Duration => "duration",
        Takes::List => "list",
        Takes::Map => "map",
        Takes::Record => "block of lists",
        Takes::Any => "any",
        Takes::Field => "a field's name",
        Takes::MaybeField => "a field's name, left out for a list of plain values",
        Takes::LikeField => "a value of the field's type",
        Takes::LikeLast => "the same type as the one before",
    }
}

fn gives(g: Gives, of: &[Takes]) -> &'static str {
    match g {
        Gives::Image => "picture",
        Gives::Text => "text",
        Gives::Texts => "list text",
        Gives::Number => "number",
        Gives::YesNo => "yes-no",
        Gives::Time => "time",
        Gives::Duration => "duration",
        Gives::Same if of.first() == Some(&Takes::List) => "a list with the same fields",
        Gives::Same => "the same type as the first value",
        Gives::Second => "the same type as the second value",
        Gives::Filled => "a list with the same fields",
        Gives::One => "one item of the list",
        Gives::OfField => "the field's type",
        Gives::Fields => "a list of the field's type",
        Gives::Value => "the map's value",
        Gives::Rows => "list, each item a block",
        Gives::Said => "the shape written after it",
        Gives::Done => "",
    }
}

fn drawn(d: Drawn) -> String {
    let n = |n: f64| if n.abs() > 1e9 { None } else { Some(n.to_string()) };
    match d {
        Drawn::Number(a, b) => match (n(a), n(b)) {
            (Some(a), Some(b)) => format!("number, {a} to {b}"),
            (Some(a), None) => format!("number, {a} or more"),
            _ => "number".into(),
        },
        Drawn::Color => "color".into(),
        Drawn::Word(words) => words.join(", "),
        Drawn::Text => "text".into(),
        Drawn::YesNo => "yes-no".into(),
    }
}

/// `list.count list: how many items`, in two.
fn split(says: &str) -> (String, String) {
    let (written, about) = says.split_once(": ").unwrap_or((says, ""));
    let mut about = about.to_string();
    if let Some(first) = about.get(..1).map(str::to_uppercase) {
        about.replace_range(..1, &first);
    }
    if !about.is_empty() && !about.ends_with('.') {
        about.push('.');
    }
    (written.into(), about)
}

fn from_of(module: &str) -> &'static str {
    ["std", "net", "ui"].into_iter().find(|f| program::modules(f).contains(&module)).unwrap_or("desktop")
}

fn entry(name: &'static str, kind: &'static str, says: &str) -> Entry {
    let module = name.split_once('.').map_or(name, |n| n.0);
    let (written, about) = split(says);
    Entry { from: from_of(module), module, name, kind, written, about, takes: vec![], gives: String::new(), missing: false, asks: "", fields: vec![], example: Value::Null }
}

/// All of them: by library, each module's beside each other.
pub fn all() -> Vec<Entry> {
    let mut out: Vec<Entry> = STD
        .iter()
        .map(|f| Entry { takes: f.takes.iter().map(|t| takes(*t).into()).collect(), gives: gives(f.gives, f.takes).into(), ..entry(f.name, if f.gives == Gives::Done { "action" } else { "function" }, f.says) })
        .collect();
    out.extend(DESKTOP.iter().map(|d| {
        let example = match serde_json::from_str(d.example) {
            Ok(Value::Array(all)) => all.into_iter().next().unwrap_or_default(),
            Ok(v) => v,
            Err(_) if d.example.is_empty() => Value::Null,
            Err(_) => d.example.into(),
        };
        Entry {
            takes: d.takes.iter().map(|(name, shape)| format!("{name} {}", written(shape))).collect(),
            gives: d.gives.map(|g| written(&g())).unwrap_or_default(),
            missing: d.optional,
            asks: d.does,
            example,
            ..entry(d.name, if d.gives.is_some() { "value" } else { "action" }, d.says)
        }
    }));
    out.extend(PLACED.iter().map(|(name, says)| {
        let own = DRAWN.iter().find(|d| d.0 == *name).map(|d| d.1).unwrap_or_default();
        Entry { fields: own.iter().map(|(f, d)| (f.to_string(), drawn(*d))).collect(), ..entry(name, "element", says) }
    }));
    out.extend(MOVES.iter().map(|(name, d)| Entry { takes: vec![drawn(*d)], ..entry(name, "element", match *name {
        "motion.change" => "motion.change smooth: how a new width, color, opacity or place is moved to",
        "motion.enter" => "motion.enter up: how it comes when it is new in the view",
        "motion.leave" => "motion.leave fade: how it goes when it is no longer in the view",
        _ => "motion.delay 0.05: the seconds before it comes",
    }) }));
    out.extend(HANDS.iter().map(|(name, has, says)| Entry { fields: has.iter().map(|(f, s)| (format!("input.{f}"), written(s))).collect(), ..entry(name, "element", says) }));
    let at = |e: &Entry| ["std", "net", "desktop", "ui"].iter().position(|f| *f == e.from);
    out.sort_by(|a, b| (at(a), a.module, a.name).cmp(&(at(b), b.module, b.name)));
    out
}

/// Those of a library (`std`), a module (`windows`) or one by its name.
pub fn named(asked: &str) -> Vec<Entry> {
    all().into_iter().filter(|e| [e.from, e.module, e.name].contains(&asked)).collect()
}

/// In a terminal.
pub fn text(e: &Entry) -> String {
    let mut out = format!("{}\n", e.written);
    let mut line = |said: String| out.push_str(&format!("  {}\n", said.replace('\n', "\n  ").replace('\t', "  ")));
    if !e.about.is_empty() {
        line(e.about.clone());
    }
    if !e.takes.is_empty() {
        line(format!("takes: {}", e.takes.join("; ")));
    }
    if !e.gives.is_empty() {
        line(format!("gives: {}{}", e.gives, if e.missing { ", or nothing" } else { "" }));
    }
    e.fields.iter().for_each(|(f, d)| line(format!("{f}: {d}")));
    if !e.asks.is_empty() {
        line(format!("asks for access: {}", e.asks));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_as_a_file_writes_them() {
        let one = |name: &str| named(name).pop().unwrap();
        assert!(one("windows.all").gives.starts_with("list {\n\tid text\n"));
        assert!(one("battery.level").missing && one("battery.level").gives == "number");
        assert_eq!((one("windows.move").kind, one("windows.move").takes), ("action", vec!["id text".to_string(), "workspace text".into()]));
        assert_eq!(one("list.where").takes, ["list", "a field's name", "a value of the field's type"]);
        assert!(one("shape.ring").fields.contains(&("size".into(), "number, 8 to 2000".into())));
        assert_eq!((named("net").len(), named("nothing").len()), (3, 0));
        let all = all();
        for from in ["std", "net", "desktop", "ui"] {
            assert!(program::modules(from).iter().all(|m| all.iter().any(|e| e.from == from && e.module == *m)), "{from}");
        }
        assert!(all.iter().all(|e| !e.written.is_empty() && !e.from.is_empty()));
    }

    /// The website's list is what the checker knows. (`NAMI_GOLDEN=write` writes it again.)
    #[test]
    fn the_websites_list_is_this_one() {
        let at = std::path::Path::new(option_env!("NAMI_TREE").unwrap_or(env!("CARGO_MANIFEST_DIR"))).ancestors().map(|d| d.join("site/src/data/docs")).find(|d| d.is_dir());
        let Some(at) = at else { return };
        let (file, now) = (at.join("component-functions.json"), serde_json::to_string_pretty(&all()).unwrap() + "\n");
        if std::env::var("NAMI_GOLDEN").is_ok_and(|v| v == "write") {
            std::fs::write(&file, &now).unwrap();
        }
        // (As values: nami sorts an object's keys, the desktop's programs keep them as written.)
        let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
        let (file, now) = (read(&std::fs::read_to_string(&file).unwrap_or_default()), read(&now));
        assert!(now.is_array() && file == now, "the website's list is another: NAMI_GOLDEN=write cargo test the_websites_list");
    }
}
