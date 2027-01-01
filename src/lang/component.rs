//! A component that says what it shows: `data`, `view` and `bar` in component.nami, read into a
//! [`Program`] with its names, functions and shapes checked. Only here has the language `if`,
//! `else`, `for` and the call of an imported function; in every other file they're mistakes.
//!
//! A line in `data` is a plain value or one call on names, never a call in a call. So every
//! program ends, and what a component can reach is read from its file: the hosts in its addresses,
//! and what the packages it imports say of their functions.

#[path = "component/program.rs"]
pub mod program;
#[path = "component/reference.rs"]
pub mod reference;
#[path = "../duration.rs"]
mod duration;
#[path = "component/part.rs"]
mod part;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::Value;

use super::{hinted, mistake, plain, text, tokens, Import, Mistake, Node, Reader, Row, Token};
use program::*;

/// What a component imports from by a word.
pub const FROM: [&str; 4] = ["std", "net", "desktop", "ui"];

/// The words of a block of the component, for a line that starts with one it hasn't.
const TOP: [&str; 15] = ["about", "places", "every", "state", "data", "view", "bar", "control-center-tile", "dock", "screen", "island", "launcher", "at", "widget", "share"];
const PLACES: [&str; 9] = ["bar", "control-center", "control-center-tile", "dock", "island", "launcher", "screen", "widget", "settings"];
/// The room beside the clock.
const ISLAND_BUTTONS: usize = 2;
const SIZES: [&str; 3] = ["small", "medium", "large"];
/// What a widget hasn't: it takes no keys, doesn't scroll, and is dragged by the pointer.
const NOT_ON_A_WIDGET: [(&str, &str); 3] = [("text-field", "it takes the keyboard"), ("choice", "its options need a pop-up"), ("slider", "dragging moves the widget")];
/// Each time starts the component.
const SOONEST: u64 = 30;

/// A component and all that's wrong in its file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Component {
    pub name: String,
    pub about: String,
    pub places: Vec<String>,
    pub program: Program,
    /// What isn't wrong but likely not meant.
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Has {
    Nothing,
    Text,
    Number,
    YesNo,
    List,
    /// Anything that can be shown, and it can be left out.
    Shown,
}

/// An element: what its second value is, its fields, and its steps.
struct Kind {
    name: &'static str,
    titled: bool,
    value: Has,
    fields: &'static [(&'static str, Has)],
    steps: &'static str,
}

const fn kind(name: &'static str, titled: bool, value: Has, fields: &'static [(&'static str, Has)], steps: &'static str) -> Kind {
    Kind { name, titled, value, fields, steps }
}

const KINDS: [Kind; 10] = [
    kind("section", false, Has::Nothing, &[("note", Has::Text)], ""),
    kind("row", true, Has::Shown, &[("detail", Has::Shown), ("icon", Has::Text)], "click"),
    kind("switch", true, Has::YesNo, &[("detail", Has::Shown)], "change"),
    kind("choice", true, Has::Text, &[("detail", Has::Shown)], "change"),
    kind("button", true, Has::Nothing, &[("title", Has::Text), ("detail", Has::Shown), ("main", Has::YesNo)], "click"),
    kind("text", true, Has::Nothing, &[("headline", Has::YesNo)], ""),
    kind("text-field", true, Has::Shown, &[("detail", Has::Shown), ("placeholder", Has::Text)], "change"),
    kind("slider", true, Has::Number, &[("min", Has::Number), ("max", Has::Number), ("step", Has::Number), ("unit", Has::Text), ("detail", Has::Shown)], "change"),
    kind("progress", true, Has::Number, &[("max", Has::Number), ("detail", Has::Shown)], ""),
    kind("chart", true, Has::List, &[("x", Has::Nothing), ("y", Has::Nothing), ("kind", Has::Nothing), ("unit", Has::Text)], ""),
];

/// What `dock` and `screen` haven't: they never have the keyboard.
const NO_KEYBOARD: [(&str, &str); 2] = [("text-field", "it takes the keyboard"), ("choice", "its options need a pop-up")];

/// The line of a command in the bar or a widget: how components were before they said what they show.
/// It ran as the person, outside any sandbox, so none is run now.
fn command(rows: &[Row]) -> Option<usize> {
    rows.iter().filter(|r| matches!(text(&r.name), Some("bar" | "widget"))).find_map(|r| match r.values.as_slice() {
        [Node::Rows(of)] => of.iter().find(|r| text(&r.name) == Some("run")).map(|r| r.line),
        _ => None,
    })
}

/// The name of a component from before, which isn't run.
#[allow(dead_code)] // (The desktop's.)
pub fn from_before(src: &str) -> Option<String> {
    let o = opened(src).ok()?;
    command(&o.rows).map(|_| o.title)
}

/// The block's word. (Until 0.52 it was `plugin`: a file that has it is read the same.)
pub(super) const WORDS: [&str; 2] = ["component", "plugin"];
/// A component's file, by its name now and before 0.52.
pub const FILES: [&str; 2] = ["component.nami", "plugin.nami"];

/// Whether the block in `src` is a component's.
pub(super) fn starts(src: &str) -> bool {
    src.lines().any(|l| WORDS.iter().any(|w| l.strip_prefix(w).is_some_and(|r| r.starts_with(' '))))
}

struct Opened {
    imports: Vec<Import>,
    parts: BTreeMap<String, part::Part>,
    title: String,
    rows: Vec<Row>,
    line: usize,
}

/// The imports and the one block of a file, before any word in it is known.
fn opened(src: &str) -> Result<Opened, Mistake> {
    let mut r = Reader { tokens: tokens(src)?, at: 0, deep: 0, takes_on: false, long: true, on: Vec::new() };
    let (mut imports, mut parts): (Vec<Import>, _) = (Vec::new(), BTreeMap::new());
    loop {
        r.skip();
        let (t, line) = r.next();
        match t {
            Token::Word(w) if w == "part" => part_of(&mut r, line, &mut parts)?,
            Token::Word(w) if w == "from" => {
                let these = super::import(&mut r, line)?;
                let end = r.ended();
                imports.extend(these.into_iter().map(|(here, address, at)| Import { here, address, line: at, all: (line, end) }));
            }
            Token::Word(w) if WORDS.contains(&w.as_str()) || w == "package" => {
                let title = match r.next().0 {
                    Token::Word(s) | Token::Text(s) => s,
                    _ => return Err(mistake(line, format!("{w} needs a name"))),
                };
                let Node::Rows(rows) = r.value()? else { return Err(mistake(line, format!("{w} {title} needs a {{ on its line"))) };
                r.skip();
                return match r.next() {
                    (Token::Eof, _) => Ok(Opened { imports, parts, title, rows, line }),
                    (_, at) => Err(mistake(at, format!("nothing comes after the {w}'s block"))),
                };
            }
            _ => return Err(mistake(line, "a component's file has its imports, its parts, and then component \"Name\" {")),
        }
    }
}

/// `part level amount { ... }`, from after its word.
fn part_of(r: &mut Reader, line: usize, parts: &mut BTreeMap<String, part::Part>) -> Result<(), Mistake> {
    let mut words = Vec::new();
    while let Token::Word(w) = r.peek().clone() {
        r.next();
        words.push(w);
    }
    let Node::Rows(rows) = r.value()? else { return Err(hinted(line, "a part needs a { on its line", "part level amount { ... }")) };
    part::made(line, &words, rows, parts)
}

/// A parts.nami: imports, and parts for a component that imports it.
fn parts_file(src: &str) -> Result<part::File, Mistake> {
    let mut r = Reader { tokens: tokens(src)?, at: 0, deep: 0, takes_on: false, long: true, on: Vec::new() };
    let mut out = part::File { imports: Vec::new(), parts: BTreeMap::new() };
    loop {
        r.skip();
        let (t, line) = r.next();
        match t {
            Token::Eof if out.parts.is_empty() => return Err(hinted(line, "it has no parts", "part level amount { ... }")),
            Token::Eof => return Ok(out),
            Token::Word(w) if w == "from" => {
                let these = super::import(&mut r, line)?;
                let end = r.ended();
                for (here, address, at) in these {
                    if !["std:", "ui:", "desktop:"].iter().any(|m| address.starts_with(m)) {
                        return Err(hinted(at, format!("a file of parts can't import {here}"), "It imports from std, ui and desktop. What a package's function gives, the component gives the part."));
                    }
                    out.imports.push(Import { here, address, line: at, all: (line, end) });
                }
            }
            Token::Word(w) if w == "part" => part_of(&mut r, line, &mut out.parts)?,
            _ => return Err(mistake(line, "a file of parts has its imports and parts: part level amount { ... }")),
        }
    }
}

/// The component in `src`; `package` has the text of a package.nami at a path from its folder.
#[allow(dead_code)] // (nami's app reads them so.)
pub fn read(src: &str, package: &dyn Fn(&str) -> Option<String>) -> Result<Component, Vec<Mistake>> {
    checked(opened(src).map_err(|m| vec![m])?, Some(package), false)
}

/// What does something for a press, and reads nothing.
const SHOWN_HAS: [&str; 4] = ["answer", "clipboard", "link", "notifications"];

/// One that's shown once (`nami desktop show`). It has no access: what it shows is in the file.
#[allow(dead_code)] // (The desktop's.)
pub fn read_shown(src: &str) -> Result<Component, Vec<Mistake>> {
    let o = opened(src).map_err(|m| vec![m])?;
    let has = |i: &&Import| i.address.split_once(':').is_some_and(|(from, m)| ["std", "ui"].contains(&from) || from == "desktop" && SHOWN_HAS.contains(&m));
    if let Some(i) = o.imports.iter().find(|i| !has(i)) {
        return Err(vec![hinted(i.line, format!("a view that's shown can't import {}", i.here), format!("It has std, ui, and {} from desktop. Put what it shows in data.", SHOWN_HAS.join(", ")))]);
    }
    let line = o.line;
    let p = checked(o, None, true)?;
    // (Of notifications it has only send.)
    if let Some((name, _)) = p.program.functions.iter().find(|f| !f.1.desktop.is_empty()) {
        return Err(vec![hinted(line, format!("a view that's shown can't use {name}"), "It reads nothing of the desktop. Put what it shows in data.")]);
    }
    if let Some(h) = p.program.hosts.first() {
        return Err(vec![hinted(line, format!("a view that's shown can't ask {h}"), "Ask it first, and put the answer in data. A picture goes in a file beside the view.")]);
    }
    let mut pictures = Vec::new();
    program::pictures(&p.program.view, &mut pictures);
    if pictures.contains(&None) {
        return Err(vec![hinted(line, "in a view that's shown, a picture's file name can't have { } in it", "The command that shows it sends the files, so each is named: image.show \"cover.png\".")]);
    }
    Ok(p)
}

/// What's wrong in a component's block that can be seen without its packages. (`from_str`'s.)
pub(super) fn first_mistake(src: &str) -> Result<Component, Mistake> {
    checked(opened(src)?, None, false).map_err(|mut all| all.swap_remove(0))
}

/// Where a value can come from by its name, the innermost last.
type Scope = Vec<(String, Shape, bool)>;

struct Checker<'a> {
    wrong: Vec<Mistake>,
    notes: Vec<String>,
    modules: Vec<(&'a str, usize)>,
    /// The packages' functions by the name each has here; None for one that isn't here to read.
    packages: BTreeMap<String, Option<BTreeMap<String, Function>>>,
    used: HashSet<String>,
    /// The names whose values are plain: what `set` and controls change.
    state: BTreeSet<String>,
    hosts: Vec<String>,
    /// Its own parts and those it imports, `kit.level`.
    parts: BTreeMap<String, part::Part>,
    /// The modules only an imported file of parts has, and where that file's lines are from.
    lent: HashSet<String>,
    files: Vec<(String, usize)>,
}

/// `shown`: once, by a command, so it needs no places and can answer.
fn checked(mut o: Opened, package: Option<&dyn Fn(&str) -> Option<String>>, shown: bool) -> Result<Component, Vec<Mistake>> {
    if let Some(line) = command(&o.rows) {
        return Err(vec![hinted(line, "a component's bar and widget can't run a command", "It would run outside the sandbox. Put it in a function of a package in the component's folder: nami component new shows how.")]);
    }
    let mut c = Checker { wrong: Vec::new(), notes: Vec::new(), modules: Vec::new(), packages: BTreeMap::new(), used: HashSet::new(), state: BTreeSet::new(), hosts: Vec::new(), parts: std::mem::take(&mut o.parts), lent: HashSet::new(), files: Vec::new() };
    let mut out = Component { name: o.title.clone(), ..Default::default() };
    c.imports(&o.imports, package);
    c.place(&mut o.rows);
    let o = o;
    let mut had: HashSet<&str> = HashSet::new();
    let (mut state, mut data, mut at): (&[Row], &[Row], Vec<(&Row, String)>) = (&[], &[], Vec::new());
    for r in &o.rows {
        let name = text(&r.name).unwrap_or_default();
        if name != "at" && !had.insert(name) {
            c.say(hinted(r.line, format!("{name} is given twice"), "Keep one."));
            continue;
        }
        match (name, r.values.as_slice()) {
            ("about", [Node::Text(t)]) => out.about = t.clone(),
            ("about", _) => c.say(hinted(r.line, "about is one sentence in quotes", "about \"Departures from one stop.\"")),
            ("places", [Node::Rows(rows)]) => {
                for r in rows {
                    let place = text(&r.name).unwrap_or_default();
                    if !PLACES.contains(&place) || !r.values.is_empty() {
                        c.say(mistake(r.line, format!("places has no {place}. It has one or more of: bar, control-center, control-center-tile, dock, island, launcher, screen, widget, settings, one to a line.")));
                    }
                    out.places.push(place.to_string());
                }
            }
            // (A number alone is seconds, as in all of nami's files.)
            ("every", [v]) => match text(v).map(duration::seconds) {
                Some(Ok(n)) if (SOONEST..=86400).contains(&n) => out.program.every = n,
                Some(Err(why)) => c.say(mistake(r.line, format!("every: {why}"))),
                _ => c.say(hinted(r.line, format!("every is {SOONEST}s at least, and a day at most"), "every \"60s\"")),
            },
            ("every", _) => c.say(hinted(r.line, "every is how often what it shows is read again", "every \"60s\"")),
            ("state", [Node::Rows(rows)]) => state = rows,
            ("data", [Node::Rows(rows)]) => data = rows,
            ("view" | "bar" | "control-center-tile" | "dock" | "screen" | "island" | "launcher" | "widget" | "share", [Node::Rows(_)]) => {}
            ("at", [Node::Word(n), Node::Rows(_)]) => at.push((r, n.clone())),
            ("at", _) => c.say(hinted(r.line, "at takes a time's name and what to do then", "at ends { ... }, with ends a line in state")),
            ("places" | "state" | "data" | "view" | "bar" | "control-center-tile" | "dock" | "screen" | "island" | "launcher" | "widget" | "share", _) => c.say(mistake(r.line, format!("{name} is a block: {name} {{ ... }}"))),
            ("access", _) => c.say(hinted(r.line, "a component has no access of its own", "namiOS reads the hosts from its addresses, and a package's function names its commands.")),
            _ => c.say(mistake(r.line, format!("a component has no {name}. It has: {}.", TOP.join(", ")))),
        }
    }
    let rows = |name: &str| o.rows.iter().find(|r| text(&r.name) == Some(name)).and_then(|r| match r.values.as_slice() { [Node::Rows(rows)] => Some(rows.as_slice()), _ => None });
    // Where it stands, and what it shows.
    let stands = |r: &Row| ["at", "x", "y", "layer", "reserve", "stretch", "replaces", "password"].contains(&text(&r.name).unwrap_or_default());
    let rest = |rows: Option<&[Row]>| rows.unwrap_or_default().iter().filter(|r| !stands(r)).cloned().collect::<Vec<Row>>();
    let screen = &rest(rows("screen"));
    let (view, dock, bar, island) = (rows("view").unwrap_or_default(), &rest(rows("dock")), rows("bar").unwrap_or_default(), rows("island").unwrap_or_default());
    // Its size, and what it shows.
    let (sizes, widget): (Vec<Row>, Vec<Row>) = rows("widget").unwrap_or_default().iter().cloned().partition(|r| text(&r.name) == Some("size"));
    let (tile_sizes, tile): (Vec<Row>, Vec<Row>) = rows("control-center-tile").unwrap_or_default().iter().cloned().partition(|r| text(&r.name) == Some("size"));
    let (tile_icons, tile): (Vec<Row>, Vec<Row>) = tile.into_iter().partition(|r| text(&r.name) == Some("icon"));
    let (queries, launcher): (Vec<Row>, Vec<Row>) = rows("launcher").unwrap_or_default().iter().cloned().partition(|r| text(&r.name) == Some("query"));
    // Every name first, then what sets a `none`, and with those the shapes.
    let mut scope = c.names(state, data);
    let data: &[Row] = &[state, data].concat();
    let steps: Vec<&[Row]> = [view, dock, screen, &widget, &tile, island, &launcher].into_iter().chain(at.iter().filter_map(|(r, _)| match &r.values[1] { Node::Rows(rows) => Some(rows.as_slice()), _ => None })).collect();
    for _ in 0..3 {
        let (wrong, notes, hosts) = (c.wrong.clone(), c.notes.clone(), c.hosts.clone());
        c.computed(data, &mut scope);
        c.set_later(&steps, &mut scope);
        (c.wrong, c.notes, c.hosts) = (wrong, notes, hosts);
    }
    out.program.data = c.computed(data, &mut scope);
    out.program.view = c.items(view, &mut scope, &["view"]);
    out.program.widget = c.items(&widget, &mut scope, &["widget"]);
    out.program.size = c.size(&sizes, "medium");
    out.program.tile = c.items(&tile, &mut scope, &["control-center-tile"]);
    out.program.tile_size = c.size(&tile_sizes, "small");
    match tile_icons.as_slice() {
        [] => {}
        [r] if let [v] = r.values.as_slice() && text(v).is_some() => out.program.tile_icon = text(v).unwrap_or_default().into(),
        [.., r] => c.say(hinted(r.line, "icon is one icon's name", "icon \"sun\"")),
    }
    out.program.dock = c.items(dock, &mut scope, &["dock"]);
    out.program.dock_at = c.standing(rows("dock").unwrap_or_default().iter().filter(|r| stands(r)), Standing { over: true, ..Default::default() });
    out.program.screen = c.items(screen, &mut scope, &["screen"]);
    out.program.screen_at = c.standing(rows("screen").unwrap_or_default().iter().filter(|r| stands(r)), Standing { at: "center".into(), ..Default::default() });
    out.program.bar = c.bar("bar", bar, &scope);
    out.program.launcher = c.items(&launcher, &mut scope, &["launcher"]);
    match queries.as_slice() {
        [] if launcher.is_empty() => {}
        [] => c.say(hinted(o.line, "the launcher block needs query: the line in state that what's typed goes into", "query phrase, with phrase \"\" in state")),
        [r, ..] => match r.values.as_slice() {
            [Node::Word(name)] => match scope.iter().find(|s| s.0 == *name) {
                Some((_, Shape::Text | Shape::Any | Shape::Nothing, _)) if c.state.contains(name) => out.program.query = name.clone(),
                Some(_) => c.say(hinted(r.line, format!("query {name}: {name} has to be plain text in state, as what's typed is put there"), format!("{name} \"\""))),
                None => c.no_name(r.line, name, &scope),
            },
            _ => c.say(hinted(r.line, "query takes the name of a line in state", "query phrase, with phrase \"\" in state")),
        },
    }
    out.program.island = c.bar("island", island, &scope);
    fn buttons(items: &[BarItem]) -> usize {
        // (Of an if and its else, the one with more.)
        items.iter().map(|i| match i { BarItem::Button { .. } => 1, BarItem::If { then, other, .. } => buttons(then).max(buttons(other)), _ => 0 }).sum()
    }
    if buttons(&out.program.island) > ISLAND_BUTTONS {
        c.say(hinted(o.line, format!("the island has room for {ISLAND_BUTTONS} buttons at a time"), "Put the others in view, or each in an if."));
    }
    for (r, name) in &at {
        match scope.iter().find(|s| s.0 == *name) {
            Some((_, Shape::Time | Shape::Any | Shape::Nothing, _)) if c.state.contains(name) => {}
            Some(_) => c.say(mistake(r.line, format!("at {name}: {name} has to be a time that's set, such as ends none"))),
            None => c.no_name(r.line, name, &scope),
        }
        let Node::Rows(rows) = &r.values[1] else { continue };
        let steps = c.steps(rows, &scope);
        fn by_a_press<'a>(steps: &'a [Step], action: &dyn Fn(&str) -> bool) -> Option<&'a str> {
            steps.iter().find_map(|s| match s {
                Step::Call(c) => Some(c.function.as_str()).filter(|f| BY_A_PRESS.contains(f) || action(f)),
                Step::If { then, other, .. } => by_a_press(then, action).or_else(|| by_a_press(other, action)),
                Step::Set(..) => None,
            })
        }
        let action = |name: &str| name.split_once('.').and_then(|(m, f)| c.packages.get(m)?.as_ref()?.get(f)).is_some_and(|f| !f.desktop.is_empty());
        if let Some(f) = by_a_press(&steps, &action) {
            c.say(hinted(r.line, format!("at {name}: {f} needs a press"), "It goes in a click."));
        }
        out.program.at.push((name.clone(), steps));
    }
    for r in rows("share").unwrap_or_default() {
        let what = text(&r.name).unwrap_or_default();
        let [Node::Word(name)] = r.values.as_slice() else {
            c.say(hinted(r.line, format!("{what} takes the name of a line in state"), "share { text phrase }, with phrase \"\" in state"));
            continue;
        };
        if !SHARED.contains(&what) {
            c.say(mistake(r.line, format!("share has no {what}. It has one or more of: {}, one to a line.", SHARED.join(", "))));
            continue;
        }
        match scope.iter().find(|s| s.0 == *name) {
            Some((_, Shape::Text | Shape::Any | Shape::Nothing, _)) if c.state.contains(name) => {}
            Some(_) => c.say(hinted(r.line, format!("{what} {name}: {name} has to be plain text in state, as what's shared is put there"), format!("{name} \"\""))),
            None => c.no_name(r.line, name, &scope),
        }
        if out.program.share.insert(what.into(), name.clone()).is_some() {
            c.say(hinted(r.line, format!("{what} is given twice"), "Keep one."));
        }
    }
    let places = |p: &str| out.places.iter().any(|x| x == p);
    if out.places.is_empty() && !shown {
        c.say(mistake(o.line, "places is missing. It has one or more of: bar, dock, island, launcher, screen, widget, settings, one to a line."));
    }
    let opens = places("bar") || places("settings") || places("control-center") || !["control-center-tile", "dock", "screen", "widget", "island", "launcher"].iter().any(|p| places(p));
    // A press on the bar's item does something itself, so there's no panel to have a view.
    let pressed = has_click(&out.program.bar);
    if pressed && !view.is_empty() && !places("settings") {
        c.say(hinted(o.line, "there's a view, and the bar's click is in place of the panel that shows it", "Take one of them out."));
    }
    if view.is_empty() && opens && !(pressed && !places("settings")) {
        c.say(mistake(o.line, "view is missing. It's what the panel or the page shows."));
    }
    // (A press on a tile opens the view, when there is one.)
    if !view.is_empty() && !opens && !places("control-center-tile") && rows("share").is_none() {
        c.say(mistake(o.line, "there's a view, but places has none of bar, control-center, control-center-tile and settings, where it would be shown"));
    }
    if view.is_empty() && !opens && rows("share").is_some() {
        c.say(mistake(o.line, "view is missing. It's what's shown when something is shared with the component."));
    }
    if places("widget") && widget.is_empty() {
        c.say(hinted(o.line, "places has widget, so the component needs a widget block", "widget { size small and text \"{name}\", one to a line }"));
    }
    if !places("widget") && !widget.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's a widget block, but places has no widget"));
    }
    if places("control-center-tile") && tile.is_empty() {
        c.say(hinted(o.line, "places has control-center-tile, so the component needs a control-center-tile block", "control-center-tile { size small and switch \"Lamp\" on, one to a line }"));
    }
    if !places("control-center-tile") && !tile.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's a control-center-tile block, but places has no control-center-tile"));
    }
    if places("dock") && dock.is_empty() {
        c.say(hinted(o.line, "places has dock, so the component needs a dock block", "dock { for app in apps { ... } }, with apps dock.apps in data"));
    }
    if !places("dock") && !dock.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's a dock block, but places has no dock"));
    }
    if places("screen") && screen.is_empty() {
        c.say(hinted(o.line, "places has screen, so the component needs a screen block", "screen { at top-right and text \"{name}\", one to a line }"));
    }
    for (is, what) in [(out.program.dock_at.notifications, "notifications"), (out.program.dock_at.search, "search"), (out.program.dock_at.switcher, "switcher"), (out.program.dock_at.all_apps, "all-apps"), (out.program.dock_at.calendar, "calendar"), (out.program.dock_at.level, "level"), (out.program.dock_at.island, "island"), (out.program.dock_at.lock, "lock-screen"), (!out.program.dock_at.panel.is_empty(), out.program.dock_at.panel.as_str())] {
        if is {
            c.say(hinted(o.line, format!("replaces {what} is for a screen block"), "places { screen }"));
        }
    }
    if !places("screen") && !screen.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's a screen block, but places has no screen"));
    }
    if places("bar") && bar.is_empty() {
        c.say(hinted(o.line, "places has bar, so the component needs a bar block", "bar { icon \"clock\" and text \"{name}\", one to a line }"));
    }
    if !places("bar") && !bar.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's a bar block, but places has no bar"));
    }
    if places("launcher") && launcher.is_empty() {
        c.say(hinted(o.line, "places has launcher, so the component needs a launcher block", "launcher { query phrase and for r in results { row r.name }, one to a line }"));
    }
    if !places("launcher") && !launcher.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's a launcher block, but places has no launcher"));
    }
    if places("island") && island.is_empty() {
        c.say(hinted(o.line, "places has island, so the component needs an island block", "island { icon \"mic\" and text \"{name}\", one to a line }"));
    }
    if !places("island") && !island.is_empty() && !out.places.is_empty() {
        c.say(mistake(o.line, "there's an island block, but places has no island"));
    }
    if !shown && c.used.contains("answer") {
        c.say(hinted(o.line, "answer.send is for a view shown with nami desktop show", "A component that stays has nobody to answer."));
    }
    // (A line with a mistake isn't read to its end, and may be where it's used.)
    let whole = c.wrong.is_empty();
    for i in &o.imports {
        if whole && !c.used.contains(&i.here) {
            c.say(hinted(i.line, format!("{} is imported and never used", i.here), "Take the import out."));
        }
    }
    out.program.every = out.program.every.max(if out.program.every == 0 { 60 } else { SOONEST });
    out.program.functions = c.packages.iter().filter_map(|(name, f)| Some((name, f.as_ref()?))).flat_map(|(name, fs)| fs.iter().map(move |(f, how)| (format!("{name}.{f}"), how.clone()))).filter(|(name, _)| c.used.contains(name)).collect();
    let stands = &out.program.screen_at;
    for (is, what, needs, hint) in [
        (stands.notifications, "notifications", "notifications.new", "new notifications.new in data, with from desktop import notifications, and for n in new { ... } in screen."),
        (stands.search, "search", "search.results", "typed search.text and found search.results in data, with from desktop import search, and for r in found { ... } in screen."),
        (stands.switcher, "switcher", "switcher.apps", "apps switcher.apps in data, with from desktop import switcher, and for a in apps { ... } in screen."),
        (stands.all_apps, "all-apps", "apps.found", "typed apps.typed and found apps.found in data, with from desktop import apps, and for a in found { ... } in screen."),
        (stands.calendar, "calendar", "calendar.days", "days calendar.days in data, with from desktop import calendar, and for d in days { ... } in screen."),
        (stands.level, "level", "level.now", "now level.now in data, with from desktop import level, and if now { ... } in screen."),
        (stands.island, "island", "island.activities", "live island.activities in data, with from desktop import island, and for a in live { ... } in screen."),
    ].into_iter().chain(program::PANELS.map(|(what, needs, hint)| (stands.panel == what, what, needs, hint))) {
        if is && !out.program.functions.values().any(|f| f.desktop == needs) {
            c.say(hinted(o.line, format!("it replaces {what}, and has no {needs}"), hint));
        }
    }
    // What was copied is shown, and can't leave: no host, no program and no address is given it.
    if let Some((name, _)) = out.program.functions.iter().find(|f| f.1.desktop == "clipboard.history") {
        if stands.panel != "clipboard" {
            c.say(hinted(o.line, format!("{name} is only for a component that replaces clipboard"), "screen { at top-right and replaces clipboard, one to a line }"));
        }
        if let Some((other, _)) = out.program.functions.iter().find(|f| f.1.desktop.is_empty()) {
            c.say(hinted(o.line, format!("it reads the clipboard history, and {other} runs a program"), "A component with clipboard.history has std, ui and desktop only."));
        }
        if let Some(h) = c.hosts.first() {
            c.say(hinted(o.line, format!("it reads the clipboard history, and asks {h}"), "A component with clipboard.history has std, ui and desktop only."));
        }
        if serde_json::to_string(&out.program).unwrap_or_default().contains("\"link.open\"") {
            c.say(hinted(o.line, "it reads the clipboard history, and opens links", "An address can take what was copied with it. clipboard.pick copies it."));
        }
    }
    // (Whoever is at a locked computer can press it.)
    if stands.lock {
        for (name, f) in &out.program.functions {
            if f.desktop.is_empty() {
                c.say(hinted(o.line, format!("it replaces lock-screen, and {name} runs a program: the lock screen runs none"), "What it shows is from std and desktop."));
            } else if !program::LOCKED.contains(&f.desktop.as_str()) {
                c.say(hinted(o.line, format!("the lock screen has no {}", f.desktop), format!("From desktop it has: {}.", program::LOCKED.join(", "))));
            }
        }
        let whole = serde_json::to_string(&out.program).unwrap_or_default();
        for does in ["clipboard.copy", "link.open"] {
            if whole.contains(&format!("\"{does}\"")) {
                c.say(mistake(o.line, format!("the lock screen has no {does}")));
            }
        }
    }
    if places("settings") && out.program.functions.values().any(|f| !f.desktop.is_empty()) {
        c.say(hinted(o.line, "places has settings, and Settings doesn't have what desktop has", "What's from desktop is for the bar, the Dock, the screen, the island, widgets and Search."));
    }
    if pressed && c.wrong.is_empty() && !out.program.watches() {
        c.say(hinted(o.line, "the bar has a click, and nothing in data watches", "Only an item that keeps running can take a press: it needs a function with watch, in data. Without a click a press opens the view."));
    }
    out.program.hosts = std::mem::take(&mut c.hosts);
    out.notes = std::mem::take(&mut c.notes);
    if c.wrong.is_empty() {
        return Ok(out);
    }
    for m in &mut c.wrong {
        // (In an imported file of parts: said at its import.)
        if let Some((file, line)) = c.files.get((m.line / part::APART).wrapping_sub(1)) {
            (m.message, m.line) = (format!("{file}:{}: {}", m.line % part::APART, m.message), *line);
        }
    }
    c.wrong.sort_by_key(|m| m.line);
    let mut had = HashSet::new();
    c.wrong.retain(|m| had.insert((m.line, m.message.clone())));
    Err(c.wrong)
}

fn is_name(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_lowercase()) && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !["if", "else", "for", "in", "set", "value", "data", "empty", "none", "true", "false"].contains(&w)
}

/// `{name}` and `{name.field}` in a text, `{{` being a `{`.
fn parts(t: &str) -> Result<Vec<Part>, String> {
    let (mut out, mut said, mut rest) = (Vec::new(), String::new(), t);
    while let Some(at) = rest.find(['{', '}']) {
        said.push_str(&rest[..at]);
        let brace = &rest[at..];
        if brace.starts_with("{{") || brace.starts_with("}}") {
            said.push_str(&brace[..1]);
            rest = &brace[2..];
            continue;
        }
        let Some(end) = brace.find('}').filter(|e| *e > 0) else { return Err(format!("a {} in a text is written twice: {0}{0}", &brace[..1])) };
        let name = brace[1..end].trim();
        if name.is_empty() || !name.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))) {
            return Err(format!("{{{name}}}: a text takes a name in {{ }}, such as {{total}} or {{d.line}}. What has to be worked out is a line in data."));
        }
        if !said.is_empty() {
            out.push(Part::Text(std::mem::take(&mut said)));
        }
        out.push(Part::Path(name.split('.').map(String::from).collect()));
        rest = &brace[end + 1..];
    }
    said.push_str(rest);
    if !said.is_empty() || out.is_empty() {
        out.push(Part::Text(said));
    }
    Ok(out)
}

fn literal(n: &Node) -> Option<Value> {
    Some(match n {
        Node::Text(t) => t.as_str().into(),
        Node::Word(w) => match plain(w) {
            serde_yaml::Value::Bool(b) => b.into(),
            serde_yaml::Value::Null => Value::Null,
            serde_yaml::Value::Number(n) => serde_json::Number::from_f64(n.as_f64()?)?.into(),
            _ => return None,
        },
        Node::List(l) => l.iter().map(|i| literal(&i.node)).collect::<Option<Vec<_>>>()?.into(),
        Node::Rows(rows) => rows.iter().map(|r| match r.values.as_slice() {
            [v] => Some((text(&r.name)?.to_string(), literal(v)?)),
            _ => None,
        }).collect::<Option<serde_json::Map<_, _>>>()?.into(),
        Node::Tagged(..) => return None,
    })
}

fn shape_of(v: &Value) -> Shape {
    match v {
        Value::Null => Shape::Nothing,
        Value::Bool(_) => Shape::YesNo,
        Value::Number(_) => Shape::Number,
        Value::String(_) => Shape::Text,
        Value::Array(l) => Shape::List(Box::new(l.first().map_or(Shape::Any, shape_of))),
        Value::Object(m) => Shape::Map(Box::new(m.values().next().map_or(Shape::Any, shape_of))),
    }
}

/// A shape as it's written after a name: `text`, `list time`, `list { ... }`, `text optional`.
fn shape(line: usize, of: &str, values: &[Node]) -> Result<(Shape, bool), Mistake> {
    let words: Vec<&str> = values.iter().filter_map(text).collect();
    let mut rest: Vec<&Node> = values.iter().collect();
    let optional = words.contains(&"optional");
    rest.retain(|n| text(n) != Some("optional"));
    let one = |n: Option<&&Node>| -> Result<Shape, Mistake> {
        Ok(match n {
            Some(Node::Word(w)) => match w.as_str() {
                "text" => Shape::Text,
                "number" => Shape::Number,
                "yes-no" => Shape::YesNo,
                "time" => Shape::Time,
                "duration" => Shape::Duration,
                "bytes" => Shape::Bytes,
                w => return Err(hinted(line, format!("{of}: {w} isn't what a value can be"), "text, number, yes-no, time, duration, bytes, a block { } of fields, or list or map before one of these. optional after it, when it can be missing.")),
            },
            Some(Node::Rows(rows)) => {
                let mut fields = Vec::new();
                for r in rows {
                    let name = text(&r.name).unwrap_or_default();
                    let (shape, optional) = shape(r.line, name, &r.values)?;
                    if fields.iter().any(|f: &Field| f.name == name) {
                        return Err(hinted(r.line, format!("{name} is given twice"), "Keep one."));
                    }
                    fields.push(Field { name: name.into(), shape, optional });
                }
                Shape::Record(fields)
            }
            _ => return Err(hinted(line, format!("{of} needs what it is after it"), format!("{of} text, or number, yes-no, time, duration, bytes, a block {{ }}, or list and one of these."))),
        })
    };
    let shape = match text_of(&rest) {
        Some("list") => Shape::List(Box::new(one(rest.get(1))?)),
        Some("map") => Shape::Map(Box::new(one(rest.get(1))?)),
        _ if rest.len() > 1 => return Err(mistake(line, format!("{of} is one thing: {}", words.join(" ")))),
        _ => one(rest.first())?,
    };
    Ok((shape, optional))
}

fn text_of<'a>(n: &[&'a Node]) -> Option<&'a str> {
    match n.first() {
        Some(Node::Word(w)) => Some(w),
        _ => None,
    }
}

/// The functions of a package.nami.
#[allow(dead_code)] // (read's.)
fn functions(src: &str, folder: &str) -> Result<BTreeMap<String, Function>, Mistake> {
    let o = opened(src)?;
    let Some(Row { values, line, .. }) = o.rows.iter().find(|r| text(&r.name) == Some("functions")) else { return Err(mistake(o.line, "it has no functions { ... }")) };
    functions_in(values, *line, folder)
}

pub(super) fn functions_in(values: &[Node], line: usize, folder: &str) -> Result<BTreeMap<String, Function>, Mistake> {
    let [Node::Rows(rows)] = values else { return Err(mistake(line, "functions is a block: functions { ... }")) };
    let mut out = BTreeMap::new();
    for r in rows {
        let name = text(&r.name).unwrap_or_default();
        let [Node::Rows(says)] = r.values.as_slice() else { return Err(hinted(r.line, format!("the function {name} is a block"), "run, takes, returns and access, one to a line")) };
        if !is_name(name) {
            return Err(mistake(r.line, format!("{name:?} can't be a function's name. It has small letters, digits and -.")));
        }
        let mut f = Function { folder: folder.into(), ..Default::default() };
        for s in says {
            match (text(&s.name).unwrap_or_default(), s.values.as_slice()) {
                ("run" | "watch", _) if !f.run.is_empty() => return Err(hinted(s.line, format!("{name} has two programs"), "run is one that ends with its answer. watch is one that keeps running and prints its answer again at each change.")),
                (how @ ("run" | "watch"), [Node::Text(t)]) => (f.run, f.watch) = (vec![t.clone()], how == "watch"),
                (how @ ("run" | "watch"), [Node::List(l)]) => (f.run, f.watch) = (l.iter().filter_map(|i| text(&i.node)).map(String::from).collect(), how == "watch"),
                ("run" | "watch", _) => return Err(hinted(s.line, "run is a command, and its first words in [ ]", "run \"./sizes\", or run [ \"./log\" \"add\" ]")),
                ("takes", [Node::Rows(rows)]) => {
                    for r in rows {
                        let name = text(&r.name).unwrap_or_default();
                        let (shape, _) = shape(r.line, name, &r.values)?;
                        if matches!(shape, Shape::Record(_) | Shape::List(_) | Shape::Map(_)) {
                            return Err(mistake(r.line, format!("{name}: a command is given text, number, yes-no, time, duration or bytes")));
                        }
                        f.takes.push((name.into(), shape));
                    }
                }
                ("returns", values) if !values.is_empty() => f.returns = Some(shape(s.line, "returns", values)?.0),
                ("access", [Node::Rows(rows)]) => {
                    for a in rows {
                        let names = match a.values.as_slice() {
                            [Node::Rows(rows)] => rows.iter().map(|r| text(&r.name).unwrap_or_default().to_string()).collect::<Vec<_>>(),
                            _ => return Err(mistake(a.line, "access has blocks with one name to a line: commands { ... }")),
                        };
                        match text(&a.name).unwrap_or_default() {
                            "commands" => f.commands = names,
                            "files" => f.files = names,
                            "network" => return Err(hinted(a.line, "a package's function can't reach the network", "Fetch it in the component, with fetch.json, and give the function the value.")),
                            other => return Err(mistake(a.line, format!("access has no {other}. It has commands and files."))),
                        }
                    }
                }
                ("takes" | "access" | "returns", _) => return Err(mistake(s.line, format!("{} is a block", text(&s.name).unwrap_or_default()))),
                (other, _) => return Err(mistake(s.line, format!("a function has no {other}. It has run or watch, takes, returns and access."))),
            }
        }
        if f.run.is_empty() {
            return Err(hinted(r.line, format!("{name} has no run"), "run \"./sizes\": the program in the package's folder"));
        }
        if f.watch && (!f.takes.is_empty() || f.returns.is_none()) {
            return Err(hinted(r.line, if f.returns.is_none() { format!("{name} watches, and returns nothing") } else { format!("{name} watches, and takes values") }, "A program that keeps running is started once, without values, and prints what it returns: watch \"./battery\", returns { percent number }."));
        }
        if let Some(w) = f.files.iter().find(|w| !f.takes.iter().any(|(n, s)| n == *w && *s == Shape::Text)) {
            return Err(hinted(r.line, format!("access files has {w}, which {name} doesn't take as text"), "files names the inputs that hold a folder or a file."));
        }
        if let Some(c) = f.commands.iter().find(|c| c.is_empty() || c.starts_with(['.', '-']) || !c.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))) {
            return Err(hinted(r.line, format!("access commands: {c:?} isn't a command's name"), "The name alone, such as nmcli, without a path or arguments."));
        }
        let program = &f.run[0];
        if program.strip_prefix("./").is_none_or(|p| p.is_empty() || p.split('/').any(|p| p == "..")) {
            return Err(hinted(r.line, format!("{name} runs {program}, which isn't in the package's folder"), "run \"./sizes\": a program beside package.nami. It can start the commands in access."));
        }
        out.insert(name.to_string(), f);
    }
    Ok(out)
}

/// "Closes windows." after a subject: "closes windows".
#[allow(dead_code)]
pub fn said_after(does: &str) -> String {
    let does = does.trim_end_matches('.');
    does.chars().take(1).flat_map(char::to_lowercase).chain(does.chars().skip(1)).collect()
}

/// Whether a value of `is` can go where `wants` is.
fn fits(is: &Shape, wants: &Shape) -> bool {
    match (is, wants) {
        (Shape::Any | Shape::Nothing, _) | (_, Shape::Any | Shape::Nothing) => true,
        (Shape::List(a), Shape::List(b)) | (Shape::Map(a), Shape::Map(b)) => fits(a, b),
        (Shape::Record(_), Shape::Record(_)) => true,
        // Both are counted.
        (Shape::Number, Shape::Bytes) | (Shape::Bytes, Shape::Number) => true,
        _ => is == wants,
    }
}

impl Checker<'_> {
    fn say(&mut self, mut m: Mistake) {
        m.message = own_names(&m.message);
        m.hint = m.hint.map(|h| own_names(&h));
        self.wrong.push(m);
    }

    /// The uses of parts replaced by their lines.
    fn place(&mut self, rows: &mut [Row]) {
        if self.parts.is_empty() {
            return;
        }
        let blocks = |r: &Row| !["state", "data", "places"].contains(&text(&r.name).unwrap_or_default());
        let names: Vec<String> = rows.iter().filter(|r| ["state", "data"].contains(&text(&r.name).unwrap_or_default())).flat_map(|r| r.values.iter()).filter_map(|v| if let Node::Rows(rows) = v { Some(rows) } else { None }).flatten().filter_map(|r| text(&r.name)).map(String::from).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let reach: Vec<_> = self.parts.iter().filter_map(|(name, p)| part::reaches(p, &names).map(|(line, what)| (line, name.clone(), what))).collect();
        for (line, name, what) in reach.into_iter().filter(|r| r.0 < part::APART) {
            self.say(hinted(line, format!("part {name} sees only what it's given, and {what} is the component's"), format!("Give it: part {name} ... {what} {{, and {name} ... {what} where it's used.")));
        }
        let mut parts = std::mem::take(&mut self.parts);
        let mut placing = part::Placing::of(&mut parts);
        for r in rows.iter_mut().filter(|r| blocks(r)) {
            for v in &mut r.values {
                if let Node::Rows(rows) = v {
                    *rows = placing.rows(rows, &mut Vec::new());
                }
            }
        }
        for m in std::mem::take(&mut placing.wrong) {
            self.say(m);
        }
        for (name, p) in &parts {
            match name.split_once('.') {
                Some((here, _)) if p.used => drop(self.used.insert(here.into())),
                None if !p.used => self.note(format!("line {}: part {name} isn't used", p.line)),
                _ => {}
            }
        }
        self.parts = parts;
    }

    fn note(&mut self, n: String) {
        // (Of an imported file's lines, only what's wrong is said.)
        if n.strip_prefix("line ").and_then(|n| n.split(':').next()?.parse::<usize>().ok()).is_some_and(|l| l >= part::APART) {
            return;
        }
        if !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }

    fn imports(&mut self, imports: &[Import], package: Option<&dyn Fn(&str) -> Option<String>>) {
        for i in imports {
            let here = i.here.clone();
            // (One a file of parts brought is now the component's too.)
            if self.lent.contains(&here) && i.line < part::APART {
                self.lent.remove(&here);
                continue;
            }
            if self.packages.contains_key(&here) || self.modules.iter().any(|m| m.0 == here) {
                self.say(hinted(i.line, format!("{here} is imported twice"), "Give one another name: import ... as ..."));
                continue;
            }
            if let Some((from, module)) = i.address.split_once(':').filter(|a| FROM.contains(&a.0) && !(a.0 == "desktop" && DESKTOP.iter().any(|d| d.name.split_once('.').is_some_and(|n| n.0 == a.1)))) {
                let all = modules(from);
                let once: &[&'static str] = if from == "std" { &program::ONCE_IN_STD } else { &[] };
                let other = FROM.into_iter().find(|f| *f != from && modules(f).contains(&module));
                match all.iter().chain(once).find(|m| **m == module) {
                    Some(m) if here == *m => self.modules.push((m, i.line)),
                    Some(m) => self.say(mistake(i.line, format!("{m} from {from} keeps its name"))),
                    None if other.is_some() => self.say(hinted(i.line, format!("{module} is in {}, not in {from}", other.unwrap_or_default()), format!("from {} import {module}", other.unwrap_or_default()))),
                    None => self.say(mistake(i.line, format!("{from} has no {module}. It has: {}.", all.join(", ")))),
                }
            } else if let Some(module) = i.address.strip_prefix("desktop:") {
                // Read as a package whose functions watch: only where the answer is from differs.
                let of: BTreeMap<String, Function> = DESKTOP.iter().filter_map(|d| {
                    let (m, name) = d.name.split_once('.')?;
                    (m == module).then(|| (name.to_string(), Function { takes: d.takes.iter().map(|(n, s)| (n.to_string(), s.clone())).collect(), returns: d.gives.map(|of| of()), watch: d.gives.is_some(), desktop: d.name.into(), ..Default::default() }))
                }).collect();
                self.packages.insert(here, Some(of));
            } else if let Some(src) = package.filter(|p| i.address.starts_with("./") && p(&format!("{}/package.nami", i.address)).is_none()).and_then(|p| p(&format!("{}/parts.nami", i.address))) {
                let at = format!("{}/parts.nami", i.address);
                match parts_file(&src) {
                    Err(m) => self.say(Mistake { line: i.line, message: format!("{at}:{}: {}", m.line, m.message), ..m }),
                    Ok(file) => {
                        let file = part::moved(file, &here, self.files.len());
                        self.files.push((at, i.line));
                        for i in &file.imports {
                            if !self.packages.contains_key(&i.here) && !self.modules.iter().any(|m| m.0 == i.here) {
                                self.lent.insert(i.here.clone());
                                self.imports(std::slice::from_ref(i), None);
                            }
                        }
                        self.parts.extend(file.parts);
                    }
                }
            } else if i.address.starts_with("./") {
                let at = format!("{}/package.nami", i.address);
                let found = package.map(|p| p(&at).ok_or_else(|| mistake(i.line, format!("there's no {at}"))).and_then(|t| functions(&t, &i.address).map_err(|m| mistake(i.line, format!("{at}:{}: {}{}", m.line, m.message, m.hint.map(|h| format!(". {h}")).unwrap_or_default())))));
                match found {
                    Some(Err(m)) => {
                        self.say(m);
                        self.packages.insert(here, None);
                    }
                    Some(Ok(f)) => drop(self.packages.insert(here, Some(f))),
                    None => drop(self.packages.insert(here, None)),
                }
            } else {
                self.say(hinted(i.line, format!("a component can't import {here} from there yet"), "It imports from std, net, desktop and ui, and packages in its own folder: from ./functions import networks"));
            }
        }
    }

    fn no_name(&mut self, line: usize, name: &str, scope: &Scope) {
        if modules("desktop").contains(&name) {
            return self.say(hinted(line, format!("{name} isn't imported"), format!("At the top of the file: from desktop import {name}")));
        }
        let near = scope.iter().map(|s| s.0.as_str()).find(|n| near(n, name));
        self.say(hinted(line, format!("there's no {name} here"), near.map_or(format!("A name is a line in state or data, or a for's. Text goes in quotes: \"{name}\"."), |n| format!("Is it {n}?"))));
    }

    /// The names in `state` and `data`, the plain ones with their shapes. (Until 0.52 there was
    /// only `data`, with the plain values in it too: they're read as state.)
    fn names(&mut self, state: &[Row], data: &[Row]) -> Scope {
        let mut scope: Scope = Vec::new();
        for (r, of) in state.iter().map(|r| (r, "state")).chain(data.iter().map(|r| (r, "data"))) {
            let name = text(&r.name).unwrap_or_default().to_string();
            if !is_name(&name) {
                self.say(mistake(r.line, format!("{name} can't be a name in {of}. It starts with a small letter, and if, else, for, in, set, value, data, empty and none are taken.")));
                continue;
            }
            if self.modules.iter().any(|m| m.0 == name) || self.packages.contains_key(&name) {
                self.say(hinted(r.line, format!("{name} is imported, so it can't be a name in {of} too"), "Give the line another name."));
                continue;
            }
            if scope.iter().any(|s| s.0 == name) {
                self.say(hinted(r.line, format!("{name} is there twice, in state or data"), "Keep one. A component changes a value with set, in click, change or at."));
                continue;
            }
            let value = match r.values.as_slice() {
                [Node::Text(t)] if !parts(t).is_ok_and(|p| matches!(p.as_slice(), [Part::Text(_)])) => None,
                [v] => literal(v),
                _ => None,
            };
            match (of, value.is_some()) {
                // (Read on as a line of data, so only this is said of it.)
                ("state", false) => self.say(hinted(r.line, format!("{name} is worked out, so it's a line in data"), "state has plain values, which a control or set changes: a text, a number, true, false, none, a list or a block.")),
                (_, false) => {}
                (_, true) => drop(self.state.insert(name.clone())),
            }
            if of == "data" && value.is_some() {
                self.note(format!("line {}: {name} is a plain value, which goes in state {{ }}. data has what is worked out.", r.line));
            }
            let shape = value.as_ref().map_or(Shape::Any, shape_of);
            scope.push((name, shape.clone(), shape == Shape::Nothing));
        }
        scope
    }

    /// Every line of `data`, each after those it needs, and the shapes of the computed ones.
    fn computed(&mut self, rows: &[Row], scope: &mut Scope) -> Vec<Line> {
        let mut out: Vec<Line> = Vec::new();
        let mut left: Vec<&Row> = Vec::new();
        for r in rows {
            let name = text(&r.name).unwrap_or_default();
            if !scope.iter().any(|s| s.0 == name) || out.iter().any(|l| l.name == name) || left.iter().any(|l| text(&l.name) == Some(name)) {
                continue;
            }
            if self.state.contains(name) {
                let (shape, value) = (scope.iter().find(|s| s.0 == name).map_or(Shape::Any, |s| s.1.clone()), r.values.first().and_then(literal).unwrap_or_default());
                out.push(Line { name: name.into(), source: Source::Plain(value), shape });
            } else {
                left.push(r);
            }
        }
        // Until no line is left whose names are all there.
        while !left.is_empty() {
            let names: Vec<&str> = left.iter().filter_map(|r| text(&r.name)).collect();
            let needs = |r: &Row| names.iter().copied().filter(|n| mentions(&r.values, n)).collect::<Vec<_>>();
            let Some(at) = left.iter().position(|r| needs(r).is_empty()) else {
                // Round and round from the first: what it needs, and what that needs.
                let mut round = vec![names[0]];
                loop {
                    let next = needs(left[names.iter().position(|n| n == round.last().unwrap_or(&"")).unwrap_or(0)])[0];
                    if let Some(from) = round.iter().position(|n| *n == next) {
                        round.drain(..from);
                        round.push(next);
                        break;
                    }
                    round.push(next);
                }
                let line = left[names.iter().position(|n| *n == round[0]).unwrap_or(0)].line;
                self.say(hinted(line, format!("these lines need each other: {}", round.join(" needs ")), "One of them has to be a value in state."));
                return out;
            };
            let r = left.remove(at);
            let name = text(&r.name).unwrap_or_default().to_string();
            let (source, shape, optional) = self.source(r.line, &name, &r.values, scope);
            if let Some(s) = scope.iter_mut().find(|s| s.0 == name) {
                (s.1, s.2) = (shape.clone(), optional);
            }
            out.push(Line { name, source, shape });
        }
        out
    }

    /// What a line that starts as `none` becomes: the shape the first step gives it that sets it.
    fn set_later(&mut self, blocks: &[&[Row]], scope: &mut Scope) {
        fn sets<'a>(rows: &'a [Row], out: &mut Vec<&'a Row>) {
            for r in rows {
                if text(&r.name) == Some("set") && r.values.len() >= 2 {
                    out.push(r);
                }
                r.values.iter().for_each(|v| if let Node::Rows(rows) = v { sets(rows, out) });
            }
        }
        let mut all = Vec::new();
        blocks.iter().for_each(|b| sets(b, &mut all));
        for r in all {
            let name = text(&r.values[0]).unwrap_or_default();
            if !scope.iter().any(|s| s.0 == name && s.1 == Shape::Nothing) {
                continue;
            }
            let shape = self.source(r.line, name, &r.values[1..], scope).1;
            if shape != Shape::Any && let Some(s) = scope.iter_mut().find(|s| s.0 == name) {
                s.1 = shape;
            }
        }
    }

    /// A value or one call, its shape, and whether it can be missing.
    fn source(&mut self, line: usize, name: &str, values: &[Node], scope: &Scope) -> (Source, Shape, bool) {
        let nothing = (Source::Value(Expr::Nothing), Shape::Any, true);
        match values {
            [] => self.say(hinted(line, format!("{name} has no value"), "A plain value, or a function and what it takes.")),
            [Node::Word(w), args @ ..] if self.is_call(w) => {
                let (call, optional) = self.call(line, w, args, scope);
                if call.shape == Shape::Nothing {
                    self.say(hinted(line, format!("{w} does something and gives nothing back"), "It goes in click, change or at, on a line of its own."));
                }
                let shape = call.shape.clone();
                return (Source::Call(call), shape, optional);
            }
            [one] => {
                if let Some(v) = literal(one).filter(|v| !v.is_string()) {
                    let shape = shape_of(&v);
                    return (Source::Plain(v), shape, false);
                }
                if !matches!(one, Node::Word(_) | Node::Text(_)) {
                    self.say(mistake(line, format!("{name}: a block or list of plain values has only text, numbers, true and false in it")));
                    return nothing;
                }
                let (e, shape, optional) = self.expr(line, one, scope);
                return (Source::Value(e), shape, optional);
            }
            [first, ..] => {
                let said: Vec<&str> = values.iter().filter_map(text).collect();
                let sum = said.iter().any(|w| ["+", "-", "*", "/", "==", "=", "<", ">", "and", "or", "?"].contains(w));
                let hint = if sum { "The language has no operators: they're functions, as math.add a b, or logic.equal a b.".to_string() } else { "A function comes first, with its module: math.multiply amount rate.".into() };
                let first = text(first).unwrap_or("{");
                if first.contains('.') && !sum && self.module_of(line, first) {
                    return nothing;
                }
                self.say(hinted(line, format!("{name} takes one value or one function"), hint));
            }
        }
        nothing
    }

    /// Whether `w` is written as a function: `math.add`, with math imported or one of std's.
    fn is_call(&self, w: &str) -> bool {
        w.split_once('.').is_some_and(|(m, f)| !f.contains('.') && m != "input" && (self.modules.iter().any(|x| x.0 == m) || self.packages.contains_key(m)))
    }

    /// Whether ui's module is imported for this line, and says so if not.
    fn has_ui(&mut self, line: usize, module: &str) -> bool {
        if !self.modules.iter().any(|m| m.0 == module) {
            self.say(hinted(line, format!("{module} isn't imported"), format!("At the top of the file: from ui import {module}")));
            return false;
        }
        self.is_lent(line, module);
        self.used.insert(module.into());
        true
    }

    /// One of input's, in a box: what it does for the pointer or a key, or its menu.
    fn hand(&mut self, f: &Row, name: &str, scope: &mut Scope, within: &[&str], out: &mut Element) {
        if !self.has_ui(f.line, "input") {
            return;
        }
        if let Some((_, gives, says)) = program::HANDS.iter().find(|h| h.0 == name) {
            let [Node::Rows(steps)] = f.values.as_slice() else { return self.say(hinted(f.line, format!("{name} is a block with what to do"), *says)) };
            if within.contains(&"widget") {
                return self.say(hinted(f.line, format!("a widget can't have {name}"), "On the desktop it's moved by dragging it. It has click."));
            }
            let deep = scope.len();
            scope.push(("input".into(), Shape::Record(gives.iter().map(|(n, s)| Field { name: n.to_string(), shape: s.clone(), optional: false }).collect()), false));
            let steps = self.steps(steps, scope);
            scope.truncate(deep);
            if out.on.insert(name["input.".len()..].into(), steps).is_some() {
                self.say(hinted(f.line, format!("{name} is given twice"), "Keep one."));
            }
            return;
        }
        match (name, f.values.as_slice()) {
            ("input.key", [k, Node::Rows(steps)]) => match text(k).filter(|k| program::is_key(k)) {
                Some(k) => {
                    let steps = self.steps(steps, scope);
                    if out.on.insert(format!("key {k}"), steps).is_some() {
                        self.say(hinted(f.line, format!("input.key \"{k}\" is given twice"), "Keep one."));
                    }
                }
                None => self.say(hinted(f.line, format!("input.key: {} isn't a key it knows", written(k)), format!("A letter or a digit, or: {}.", program::KEYS.join(", ")))),
            },
            ("input.key", _) => self.say(hinted(f.line, "input.key takes a key and what to do", "input.key \"escape\" { set open false }")),
            ("input.menu", [Node::Rows(rows)]) => {
                let mut inner = within.to_vec();
                inner.push("input.menu");
                out.menu = self.items(rows, scope, &inner);
                if rows.is_empty() {
                    self.say(hinted(f.line, "input.menu has nothing in it", "input.menu { input.choice \"Close\" { ... } }"));
                }
            }
            ("input.menu", _) => self.say(hinted(f.line, "input.menu is a block with its choices", "input.menu { input.choice \"Close\" { ... } }")),
            ("input.choice" | "input.line", _) => self.say(hinted(f.line, format!("{name} goes in a menu"), "input.menu { input.choice \"Close\" { ... } }")),
            _ => self.say(mistake(f.line, format!("there's no {name}. input has: {}, input.key, input.menu, input.carry.", program::HANDS.map(|h| h.0).join(", ")))),
        }
    }

    /// Only a file of parts imported it, and this line isn't in one.
    fn is_lent(&mut self, line: usize, w: &str) -> bool {
        let module = w.split('.').next().unwrap_or_default();
        let is = line < part::APART && self.lent.contains(module);
        if is {
            self.say(hinted(line, format!("{module} isn't imported here"), "The file of parts has its imports for itself."));
        }
        is
    }

    /// Says that a function's module isn't imported, if that's what's wrong.
    fn module_of(&mut self, line: usize, w: &str) -> bool {
        let m = w.split('.').next().unwrap_or_default();
        // (desktop's need the whole name: a list called windows is a person's own.)
        let from = FROM.into_iter().find(|f| if *f == "desktop" { desktop_function(w).is_some() || std_function(w).is_some() } else { modules(f).contains(&m) });
        if let Some(from) = from {
            self.say(hinted(line, format!("{m} isn't imported"), format!("At the top of the file: from {from} import {m}")));
        }
        from.is_some()
    }

    fn from_desktop(&self, module: &str) -> bool {
        self.packages.get(module).and_then(Option::as_ref).is_some_and(|fs| fs.values().any(|f| !f.desktop.is_empty()))
    }

    fn call(&mut self, line: usize, name: &str, values: &[Node], scope: &Scope) -> (Call, bool) {
        let (module, function) = name.split_once('.').unwrap_or((name, ""));
        self.is_lent(line, name);
        self.used.insert(module.to_string());
        let mut out = Call { function: name.into(), args: Vec::new(), shape: Shape::Any };
        if let Some(package) = self.packages.get(module).filter(|_| std_function(name).is_none() || !self.from_desktop(module)) {
            let Some(package) = package.clone() else { return (out, true) };
            let Some(f) = package.get(function).cloned() else {
                self.say(mistake(line, format!("{module} has no function {function}. It has: {}.", package.keys().map(String::as_str).collect::<Vec<_>>().join(", "))));
                return (out, true);
            };
            self.used.insert(name.to_string());
            out.shape = f.returns.clone().unwrap_or(Shape::Nothing);
            let takes = f.takes.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(" ");
            if values.len() != f.takes.len() {
                self.say(mistake(line, format!("{name} takes {}, and here it's given {}", if f.takes.is_empty() { "nothing".to_string() } else { format!("{}: {name} {takes}", f.takes.len()) }, values.len())));
                return (out, true);
            }
            let mut missing = program::desktop_function(&f.desktop).is_some_and(|d| d.optional);
            for (v, (what, wants)) in values.iter().zip(&f.takes) {
                let (e, is, optional) = self.arg(line, v, scope);
                missing |= optional;
                if !fits(&is, wants) {
                    self.say(mistake(line, format!("{name}: {what} is {}, and {} is {}", wants.said(), written(v), is.said())));
                }
                out.args.push(e);
            }
            return (out, missing);
        }
        let name = program::renamed(name);
        out.function = name.into();
        let Some(f) = std_function(name) else {
            let has: Vec<&str> = STD.iter().map(|s| s.name).filter(|n| n.starts_with(&format!("{module}."))).collect();
            self.say(mistake(line, format!("there's no {name}. {module} has: {}.", has.join(", "))));
            return (out, true);
        };
        // What it gives, said after it.
        let mut values = values;
        if f.gives == Gives::Said {
            let words = values.iter().skip(f.takes.len()).count();
            if words == 0 {
                self.say(hinted(line, format!("{name} needs the shape of what it gives"), "Only the fields you use: fetch.json \"https://...\" { date text }, or list { name text } for a list."));
                return (out, true);
            }
            match shape(line, name, &values[f.takes.len()..]) {
                Ok((s, _)) => out.shape = s,
                Err(m) => self.say(m),
            }
            values = &values[..f.takes.len()];
        }
        let least = f.takes.iter().filter(|t| **t != Takes::MaybeField).count();
        if values.len() < least || values.len() > f.takes.len() {
            // (A call in a call is the likeliest reason.)
            if let Some(w) = values.iter().filter_map(text).find(|w| self.is_call(w)) {
                self.say(nested(line, w));
            } else {
                self.say(hinted(line, format!("{name} takes {}, and here it's given {}", if f.takes.is_empty() { "nothing".to_string() } else { f.takes.len().to_string() }, values.len()), f.says));
            }
            return (out, true);
        }
        let (mut shapes, mut missing): (Vec<Shape>, bool) = (Vec::new(), false);
        // The list's fields, for the names of them.
        for (i, (v, takes)) in values.iter().zip(f.takes).enumerate() {
            if matches!(takes, Takes::Field | Takes::MaybeField) {
                let Some(field) = text(v) else {
                    self.say(hinted(line, format!("{name}: a field's name goes here"), f.says));
                    return (out, true);
                };
                // (Two things by one name on a line would read as either.)
                if let Some(s) = scope.iter().find(|s| s.0 == field) {
                    let has = matches!(shapes.first(), Some(Shape::List(of)) if matches!(&**of, Shape::Record(f) if f.iter().any(|f| f.name == field)));
                    let (what, hint) = if has {
                        (format!("{name}: {field} is a field of the items of {} and also a name here", written(&values[0])), format!("Give the line {field} in data another name. Here the field is meant."))
                    } else {
                        (format!("{name} takes the name of a field there, and {field} is {} in data", s.1.said()), f.says.to_string())
                    };
                    self.say(hinted(line, what, hint));
                    shapes.push(Shape::Any);
                    out.args.push(Expr::Field(field.into()));
                    continue;
                }
                let of = match shapes.first() {
                    Some(Shape::List(of)) => (**of).clone(),
                    _ => Shape::Any,
                };
                let (shape, optional) = match &of {
                    Shape::Record(fields) => match fields.iter().find(|f| f.name == field) {
                        Some(f) => (f.shape.clone(), f.optional),
                        None => {
                            self.say(hinted(line, format!("{name}: the items of {} have no {field}", written(&values[0])), format!("They have: {}.", fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "))));
                            (Shape::Any, false)
                        }
                    },
                    Shape::Any => (Shape::Any, false),
                    other => {
                        self.say(mistake(line, format!("{name}: {} is a list of {}, which has no fields", written(&values[0]), other.said())));
                        (Shape::Any, false)
                    }
                };
                if optional && f.gives != Gives::Filled {
                    self.note(format!("line {line}: an item without {field} is left out, as it's optional. list.fill gives it another field's value."));
                }
                if i == 2 && f.gives == Gives::Filled && !fits(&shape, &shapes[1]) {
                    self.say(mistake(line, format!("{name}: {field} is {}, not {}", shape.said(), shapes[1].said())));
                }
                shapes.push(shape);
                out.args.push(Expr::Field(field.into()));
                continue;
            }
            // A duration is written as in all of nami's files: "25m".
            if let (Takes::Duration, Node::Text(t)) = (takes, v) {
                match duration::seconds(t) {
                    Ok(n) if !t.trim().bytes().all(|b| b.is_ascii_digit()) => out.args.push(Expr::Number(n as f64)),
                    _ => self.say(mistake(line, format!("{name}: {t:?} isn't a duration (like {})", duration::EXAMPLES))),
                }
                shapes.push(Shape::Duration);
                continue;
            }
            let (e, is, optional) = self.arg(line, v, scope);
            missing |= optional && !matches!(f.name, "logic.equal") && !(f.name == "logic.choose" && i > 0);
            let last = shapes.last().cloned().unwrap_or(Shape::Any);
            let ordered = matches!(is, Shape::Number | Shape::Bytes | Shape::Duration | Shape::Time);
            let ok = match takes {
                Takes::Text => fits(&is, &Shape::Text),
                Takes::Number => fits(&is, &Shape::Number),
                Takes::Ordered => ordered || matches!(is, Shape::Any | Shape::Nothing),
                Takes::YesNo => fits(&is, &Shape::YesNo),
                Takes::Time => fits(&is, &Shape::Time),
                Takes::Duration => fits(&is, &Shape::Duration),
                Takes::List => matches!(is, Shape::List(_) | Shape::Any | Shape::Nothing),
                Takes::Map => matches!(is, Shape::Map(_) | Shape::Any | Shape::Nothing),
                Takes::Record => matches!(is, Shape::Record(_) | Shape::Any | Shape::Nothing),
                Takes::Any | Takes::Field | Takes::MaybeField => true,
                Takes::LikeField | Takes::LikeLast => fits(&is, &last),
            };
            if !ok {
                let wants = match takes {
                    Takes::Text => "text".to_string(),
                    Takes::Number => "a number".into(),
                    Takes::Ordered => "a number, bytes, a duration or a time".into(),
                    Takes::YesNo => "a yes-no".into(),
                    Takes::Time => "a time".into(),
                    Takes::Duration => "a duration".into(),
                    Takes::List => "a list".into(),
                    Takes::Map => "a map".into(),
                    Takes::Record => "a block of lists".into(),
                    _ => last.said(),
                };
                self.say(hinted(line, format!("{name} takes {wants} there, and {} is {}", written(v), is.said()), f.says));
            }
            shapes.push(is);
            out.args.push(e);
        }
        if module == "fetch" {
            self.host(line, name, out.args.first());
        }
        let first = shapes.first().cloned().unwrap_or(Shape::Any);
        let item = |s: &Shape| match s { Shape::List(i) => (**i).clone(), _ => Shape::Any };
        out.shape = match f.gives {
            Gives::Image => Shape::Image,
            Gives::Text => Shape::Text,
            Gives::Texts => Shape::List(Box::new(Shape::Text)),
            Gives::Number => Shape::Number,
            Gives::YesNo => Shape::YesNo,
            Gives::Time => Shape::Time,
            Gives::Duration => Shape::Duration,
            // The time between two.
            Gives::Same if name == "math.subtract" && first == Shape::Time && shapes.get(1) == Some(&Shape::Time) => Shape::Duration,
            Gives::Same => first,
            Gives::Second => shapes.get(1).cloned().filter(|s| *s != Shape::Nothing).or(shapes.get(2).cloned()).unwrap_or(Shape::Any),
            Gives::Filled => match item(&first) {
                Shape::Record(mut fields) => {
                    let field = |i: usize| match out.args.get(i) { Some(Expr::Field(f)) => f.clone(), _ => String::new() };
                    let other = fields.iter().find(|f| f.name == field(2)).is_some_and(|f| f.optional);
                    if let Some(f) = fields.iter_mut().find(|f| f.name == field(1)) {
                        f.optional = other;
                    }
                    Shape::List(Box::new(Shape::Record(fields)))
                }
                _ => first,
            },
            Gives::One => item(&first),
            Gives::OfField => shapes.get(1).cloned().unwrap_or_else(|| item(&first)),
            Gives::Fields => Shape::List(Box::new(shapes.get(1).cloned().unwrap_or(Shape::Any))),
            Gives::Value => match first { Shape::Map(v) => *v, _ => Shape::Any },
            Gives::Rows => match first {
                Shape::Record(fields) => {
                    if let Some(f) = fields.iter().find(|f| !matches!(f.shape, Shape::List(_) | Shape::Any)) {
                        self.say(hinted(line, format!("list.rows: {} is {}, not a list", f.name, f.shape.said()), "Every field of the block is a list, as in time list time."));
                    }
                    Shape::List(Box::new(Shape::Record(fields.into_iter().map(|f| Field { shape: item(&f.shape), ..f }).collect())))
                }
                _ => Shape::Any,
            },
            Gives::Said => out.shape,
            Gives::Done => Shape::Nothing,
        };
        // What there may be none of.
        let can_miss = matches!(f.name, "map.get" | "list.item" | "list.max" | "list.min" | "text.number" | "math.divide");
        (out, missing || can_miss)
    }

    /// The host an address names, which has to be written in it.
    fn host(&mut self, line: usize, name: &str, address: Option<&Expr>) {
        let start = match address {
            Some(Expr::Text(parts)) => match parts.first() {
                Some(Part::Text(t)) => (t.clone(), parts.len() == 1),
                _ => (String::new(), true),
            },
            _ => (String::new(), true),
        };
        let hint = "The address starts with https:// and the host as they are, and a / after it: \"https://api.example.com/rates?base={have}\". So it's known which hosts a component asks.";
        let host = start.0.split_once("://").filter(|(s, _)| *s == "https" || *s == "http").map(|(s, rest)| (s, rest.split(['/', '?', '#']).next().unwrap_or_default(), rest.contains(['/', '?', '#'])));
        match host {
            Some((scheme, host, ends)) if (ends || start.1) && is_host(host) => {
                if scheme == "http" && host.contains('.') && !host.ends_with(".local") && !host.ends_with(".lan") && !host.split(':').next().unwrap_or(host).bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                    self.say(mistake(line, format!("{name}: {host} is asked with https://, not http://")));
                }
                if !self.hosts.iter().any(|h| h == host) {
                    self.hosts.push(host.to_string());
                }
            }
            _ => self.say(hinted(line, format!("{name}: the address doesn't say its host"), hint)),
        }
    }

    /// A value given to a function or shown: never a call.
    fn arg(&mut self, line: usize, n: &Node, scope: &Scope) -> (Expr, Shape, bool) {
        if let Some(w) = text(n).filter(|w| matches!(n, Node::Word(_)) && self.is_call(w)) {
            self.say(nested(line, w));
            return (Expr::Nothing, Shape::Any, true);
        }
        self.expr(line, n, scope)
    }

    fn expr(&mut self, line: usize, n: &Node, scope: &Scope) -> (Expr, Shape, bool) {
        match n {
            Node::Text(t) => match parts(t) {
                Ok(parts) => {
                    let mut missing = false;
                    for p in &parts {
                        if let Part::Path(p) = p {
                            let (shape, optional) = self.path(line, p, scope);
                            missing |= optional;
                            if shape == Shape::Image {
                                self.say(hinted(line, format!("{{{}}} is a picture, which can't be in a text", p.join(".")), format!("image.show {}", p.join("."))));
                            } else if matches!(shape, Shape::List(_) | Shape::Map(_) | Shape::Record(_)) {
                                self.say(mistake(line, format!("{{{}}} is {}, which can't be in a text. Name one of its fields.", p.join("."), shape.said())));
                            }
                        }
                    }
                    (Expr::Text(parts), Shape::Text, missing)
                }
                Err(why) => {
                    self.say(mistake(line, why));
                    (Expr::Nothing, Shape::Any, false)
                }
            },
            Node::Word(w) => match plain(w) {
                serde_yaml::Value::Bool(b) => (Expr::YesNo(b), Shape::YesNo, false),
                serde_yaml::Value::Null => (Expr::Nothing, Shape::Nothing, true),
                serde_yaml::Value::Number(n) => (Expr::Number(n.as_f64().unwrap_or_default()), Shape::Number, false),
                _ => {
                    let path: Path = w.split('.').map(String::from).collect();
                    let (shape, optional) = self.path(line, &path, scope);
                    (Expr::Path(path), shape, optional)
                }
            },
            _ => {
                self.say(mistake(line, "a value here is a name, a number, true, false, none, or text in quotes"));
                (Expr::Nothing, Shape::Any, false)
            }
        }
    }

    fn path(&mut self, line: usize, path: &Path, scope: &Scope) -> (Shape, bool) {
        let Some((_, mut shape, mut optional)) = scope.iter().rev().find(|s| s.0 == path[0]).cloned() else {
            if path[0] == "input" && self.modules.iter().any(|m| m.0 == "input") {
                let of: Vec<&str> = program::HANDS.iter().filter(|h| path.get(1).is_none_or(|f| h.1.iter().any(|x| x.0 == f))).map(|h| h.0).collect();
                self.say(hinted(line, format!("{} isn't there here", path.join(".")), format!("The steps of {} have it.", if of.is_empty() { program::HANDS.map(|h| h.0).join(", ") } else { of.join(", ") })));
            } else if !(path.len() > 1 && self.module_of(line, &path[0])) {
                self.no_name(line, &path[0], scope);
            }
            return (Shape::Any, false);
        };
        for (i, field) in path.iter().enumerate().skip(1) {
            let whole = path[..i].join(".");
            shape = match shape {
                Shape::Any | Shape::Nothing => return (Shape::Any, optional),
                Shape::Record(fields) => match fields.iter().find(|f| f.name == *field) {
                    Some(f) => {
                        optional |= f.optional;
                        f.shape.clone()
                    }
                    None => {
                        self.say(hinted(line, format!("{whole} has no {field}"), format!("It has: {}. Its shape says which fields there are.", fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "))));
                        return (Shape::Any, false);
                    }
                },
                Shape::Map(_) => {
                    self.say(hinted(line, format!("{whole} is a map, so {field} isn't its field"), format!("map.get {whole} \"{field}\" gives the value for a key.")));
                    return (Shape::Any, false);
                }
                Shape::List(_) => {
                    self.say(hinted(line, format!("{whole} is a list, so it has no {field}"), format!("for item in {whole} {{ ... }} shows each. list.item {whole} 1 is the first, on a line in data.")));
                    return (Shape::Any, false);
                }
                other => {
                    self.say(mistake(line, format!("{whole} is {}, so it has no {field}", other.said())));
                    return (Shape::Any, false);
                }
            };
        }
        (shape, optional)
    }

    fn when(&mut self, r: &Row, scope: &Scope) -> Option<Path> {
        let words: Vec<&str> = r.values.iter().filter_map(text).collect();
        match r.values.as_slice() {
            [Node::Word(w), Node::Rows(_)] if !self.is_call(w) => {
                let path: Path = w.split('.').map(String::from).collect();
                self.path(r.line, &path, scope);
                Some(path)
            }
            _ => {
                self.say(hinted(r.line, format!("if takes one name: if {} isn't one", words.join(" ")), "Give what it asks a line in data, last logic.equal round 4, and write if last { ... }. A name is no when it's false, missing, or empty."));
                None
            }
        }
    }

    /// The rows in blocks: each `if` with the `else` after it.
    fn else_of<'r>(&mut self, rows: &'r [Row], i: usize) -> Option<&'r [Row]> {
        match rows.get(i + 1) {
            Some(r) if text(&r.name) == Some("else") => match r.values.as_slice() {
                [Node::Rows(rows)] => Some(rows),
                _ => {
                    self.say(hinted(r.line, "else is a block of its own: else { ... }", "For another question, an if goes in it."));
                    Some(&[])
                }
            },
            _ => None,
        }
    }

    fn alone(&mut self, r: &Row, rows: &[Row], i: usize) {
        if i == 0 || text(&rows[i - 1].name) != Some("if") {
            self.say(mistake(r.line, "else comes right after the } of an if"));
        }
    }

    /// A widget's: medium if it doesn't say.
    /// `first`: what it is when it isn't said.
    fn size(&mut self, rows: &[Row], first: &str) -> String {
        if let Some(r) = rows.get(1) {
            self.say(hinted(r.line, "size is given twice", "Keep one."));
        }
        let Some(r) = rows.first() else { return first.into() };
        match r.values.as_slice() {
            [v] if text(v).is_some_and(|s| SIZES.contains(&s)) => text(v).unwrap_or_default().into(),
            _ => {
                self.say(hinted(r.line, "size is small, medium or large", format!("size {first}")));
                first.into()
            }
        }
    }

    fn standing<'a>(&mut self, rows: impl Iterator<Item = &'a Row>, mut out: Standing) -> Standing {
        let (mut had, mut line, mut line_of_password) = (HashSet::new(), 0, 0);
        for r in rows {
            let name = text(&r.name).unwrap_or_default();
            line = if ["reserve", "stretch"].contains(&name) { r.line } else { line };
            if !had.insert(name) {
                self.say(hinted(r.line, format!("{name} is given twice"), "Keep one."));
            }
            let said = match r.values.as_slice() { [v] => text(v).unwrap_or_default(), _ => "" };
            match name {
                "at" if STANDS.contains(&said) => out.at = said.into(),
                "at" => self.say(mistake(r.line, format!("at is one of: {}", STANDS.join(", ")))),
                "layer" if ["desktop", "top"].contains(&said) => out.over = said == "top",
                "stretch" if ["true", "false"].contains(&said) => out.stretch = said == "true",
                "stretch" => self.say(mistake(r.line, "stretch is true or false: whether it is as long as the edge it is at")),
                "reserve" if ["true", "false"].contains(&said) => out.reserve = said == "true",
                "reserve" => self.say(mistake(r.line, "reserve is true or false: whether windows are kept clear of it")),
                "replaces" if said == "bar" => out.bar = true,
                "replaces" if said == "notifications" => (out.notifications, out.over) = (true, true),
                "replaces" if said == "search" => (out.search, out.over) = (true, true),
                "replaces" if said == "switcher" => (out.switcher, out.over) = (true, true),
                "replaces" if said == "all-apps" => (out.all_apps, out.over) = (true, true),
                "replaces" if said == "calendar" => (out.calendar, out.over) = (true, true),
                "replaces" if said == "level" => (out.level, out.over) = (true, true),
                "replaces" if said == "island" => (out.island, out.over) = (true, true),
                "replaces" if said == "lock-screen" => (out.lock, out.over) = (true, true),
                "replaces" if program::PANELS.iter().any(|p| p.0 == said) => (out.panel, out.over) = (said.into(), true),
                "password" if STANDS.contains(&said) => (out.password, line_of_password) = (said.into(), r.line),
                "password" => self.say(mistake(r.line, format!("password is where the lock screen's password field is, one of: {}", STANDS.join(", ")))),
                "replaces" => self.say(hinted(r.line, format!("replaces is one of: {}. It is what of namiOS's it stands in place of", program::replaceable().join(", ")), "For the Dock, the component has a dock block, and dock in places.")),
                "layer" => self.say(mistake(r.line, "layer is desktop, under the windows, or top, over them")),
                axis => match said.parse::<f64>().ok().filter(|n| n.abs() <= 4000.) {
                    Some(n) if axis == "x" => out.x = n,
                    Some(n) => out.y = n,
                    None => self.say(mistake(r.line, format!("{axis} is a number of pixels, from -4000 to 4000"))),
                },
            }
        }
        if (out.reserve || out.stretch) && (out.at.contains('-') || ["", "center"].contains(&out.at.as_str())) {
            self.say(mistake(line, "reserve and stretch are for what is at an edge: at top, bottom, left or right"));
        }
        if line_of_password > 0 && !out.lock {
            self.say(hinted(line_of_password, "password is for a component that replaces the lock screen", "replaces lock-screen"));
        }
        out
    }

    fn items(&mut self, rows: &[Row], scope: &mut Scope, within: &[&str]) -> Vec<Item> {
        let mut out = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let name = text(&r.name).unwrap_or_default();
            match name {
                "if" => {
                    let other = self.else_of(rows, i).map(|o| self.items(o, scope, within)).unwrap_or_default();
                    let Some(Node::Rows(then)) = r.values.last() else {
                        self.when(r, scope);
                        continue;
                    };
                    let (when, then) = (self.when(r, scope), self.items(then, scope, within));
                    out.push(Item::If { when: when.unwrap_or_default(), then, other });
                }
                "else" => self.alone(r, rows, i),
                "for" => out.extend(self.each(r, scope, within)),
                "empty" => self.say(hinted(r.line, "empty goes in a for", "for d in soon { ... and empty \"No departures.\" }: it's shown when the list has nothing in it.")),
                _ => out.extend(self.element(r, scope, within).map(|c| Item::Is(Box::new(c)))),
            }
        }
        out
    }

    fn each(&mut self, r: &Row, scope: &mut Scope, within: &[&str]) -> Option<Item> {
        let [Node::Word(name), Node::Word(is_in), Node::Word(list), Node::Rows(rows)] = r.values.as_slice() else {
            self.say(hinted(r.line, "for takes a name, in, and a list", "for d in departures { ... }"));
            return None;
        };
        if is_in != "in" || !is_name(name) || scope.iter().any(|s| s.0 == *name) {
            self.say(hinted(r.line, format!("for {name} {is_in}: a new name comes first, then in"), "for d in departures { ... }"));
            return None;
        }
        let list: Path = list.split('.').map(String::from).collect();
        let item = match self.path(r.line, &list, scope).0 {
            Shape::List(item) => *item,
            Shape::Any | Shape::Nothing => Shape::Any,
            other => {
                self.say(mistake(r.line, format!("for goes through a list, and {} is {}", list.join("."), other.said())));
                Shape::Any
            }
        };
        let deep = scope.len();
        scope.push((name.clone(), item, false));
        let (mut data, mut empty, mut rest) = (Vec::new(), None, Vec::new());
        for r in rows {
            match (text(&r.name).unwrap_or_default(), r.values.as_slice()) {
                ("data", [Node::Rows(lines)]) => {
                    for l in lines {
                        let name = text(&l.name).unwrap_or_default().to_string();
                        if !is_name(&name) || scope.iter().any(|s| s.0 == name) {
                            self.say(mistake(l.line, format!("{name} is taken, or can't be a name in data")));
                            continue;
                        }
                        let (source, shape, optional) = self.source(l.line, &name, &l.values, scope);
                        if matches!(&source, Source::Call(c) if !std_function(&c.function).is_some_and(|f| f.name == "fetch.image" || !f.name.starts_with("fetch."))) {
                            self.say(hinted(l.line, format!("{name}: a request or a package's function can't be asked for each item"), "The package's function can give all of it in one list."));
                        }
                        scope.push((name.clone(), shape.clone(), optional));
                        data.push(Line { name, source, shape });
                    }
                }
                ("empty", [v]) => empty = Some(self.arg(r.line, v, &scope[..deep].to_vec()).0),
                _ => rest.push(r.clone()),
            }
        }
        let items = self.items(&rest, scope, within);
        scope.truncate(deep);
        Some(Item::For { name: name.clone(), list, data, items, empty })
    }

    fn element(&mut self, r: &Row, scope: &mut Scope, within: &[&str]) -> Option<Element> {
        let name = text(&r.name).unwrap_or_default();
        // (An import that isn't here to read, or a part said to be wrong already.)
        if name.split_once('.').is_some_and(|(m, _)| self.packages.get(m) == Some(&None)) || self.is_lent(r.line, name) {
            return None;
        }
        if within.last() == Some(&"input.menu") {
            let mut out = Element { kind: name.into(), ..Default::default() };
            match (name, r.values.as_slice()) {
                ("input.line", []) => {}
                ("input.choice", [t, Node::Rows(steps)]) => {
                    let (e, shape, _) = self.arg(r.line, t, scope);
                    self.shown(r.line, name, "title", &shape);
                    out.title = Some(e);
                    out.steps = Some(self.steps(steps, scope));
                }
                _ => {
                    self.say(hinted(r.line, "a menu has input.choice and input.line in it, with if, else and for", "input.choice \"Close\" { ... }"));
                    return None;
                }
            }
            return self.has_ui(r.line, "input").then_some(out);
        }
        if let Some((m, _)) = name.split_once('.') && let Some(of) = Some(self.parts.keys().filter_map(|p| p.strip_prefix(m)?.strip_prefix('.')).collect::<Vec<_>>()).filter(|of| !of.is_empty()) {
            let of = of.join(", ");
            self.say(mistake(r.line, format!("there's no part {name}. {m} has: {of}.")));
            return None;
        }
        if let Some((m, _)) = name.split_once('.').filter(|(m, _)| PLACED.iter().any(|p| p.0.split_once('.').is_some_and(|p| p.0 == *m)) && !self.packages.contains_key(*m)) {
            return self.placed(r, m, name, scope, within);
        }
        let Some(k) = KINDS.iter().find(|k| k.name == name) else {
            let hint = match name {
                "set" => "set goes in click, change or at.".to_string(),
                "list" => "for d in departures { row ... } shows a list.".into(),
                "data" => "data is a block of the component, or in a for.".into(),
                "text_field" | "input" | "field" => "Is it text-field?".into(),
                _ if self.is_call(name) => "A function is a line in data, and the view has its name.".into(),
                "size" if let Some(block) = ["widget", "control-center-tile"].iter().find(|p| within.contains(p)) => format!("size is a line of the {block} block itself."),
                _ => format!("There are: {}, and if, else and for.", KINDS.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")),
            };
            self.say(hinted(r.line, format!("there's no element {name}"), hint));
            return None;
        };
        if within.contains(&"widget") && let Some((_, why)) = NOT_ON_A_WIDGET.iter().find(|n| n.0 == name) {
            self.say(hinted(r.line, format!("a widget can't have a {name}: {why}"), "Put it in view. A press on the widget opens that."));
            return None;
        }
        if within.contains(&"control-center-tile") && let Some((_, why)) = NO_KEYBOARD.iter().find(|n| n.0 == name) {
            self.say(hinted(r.line, format!("a tile can't have a {name}: {why}"), "Put it in view. A press on the tile opens that."));
            return None;
        }
        if let Some(place) = ["dock", "screen"].iter().find(|p| within.contains(p)) && let Some((_, why)) = NO_KEYBOARD.iter().find(|n| n.0 == name) {
            self.say(mistake(r.line, format!("{place} can't have a {name}: {why}")));
            return None;
        }
        if within.contains(&"launcher") && name != "row" {
            self.say(hinted(r.line, format!("the launcher can't have a {name}: its results are rows"), "row r.name { detail r.about and click { ... } }, with if, else and for around it."));
            return None;
        }
        if name == "section" && let Some(outer) = within.iter().find(|w| **w == "section" || w.starts_with("layout.")) {
            self.say(mistake(r.line, format!("a section can't be in a {outer}. Put it beside.")));
        }
        let mut out = Element { kind: name.into(), ..Default::default() };
        let (values, block) = match r.values.split_last() {
            Some((Node::Rows(rows), values)) => (values, Some(rows.as_slice())),
            _ => (r.values.as_slice(), None),
        };
        let most = 1 + usize::from(k.value != Has::Nothing);
        if values.len() > most || values.is_empty() && k.titled {
            let has = match name { "text" => "text \"Words\"".to_string(), "button" => "button \"Label\" { click { ... } }".into(), "row" => "row \"Title\" value".into(), "section" => "section \"Title\" { ... }".into(), _ => format!("{name} \"Title\" name {{ ... }}") };
            self.say(hinted(r.line, format!("{name} takes {}", if most == 1 { "one value" } else { "a title and a value" }), format!("{has}. Its other fields go in {{ }}, one to a line.")));
            return None;
        }
        if let Some(t) = values.first() {
            let (e, shape, _) = self.arg(r.line, t, scope);
            self.shown(r.line, name, "title", &shape);
            out.title = Some(e);
        }
        if let Some(v) = values.get(1) {
            let (e, shape, _) = self.arg(r.line, v, scope);
            let ok = match k.value {
                Has::YesNo => fits(&shape, &Shape::YesNo),
                Has::Number => fits(&shape, &Shape::Number) || shape == Shape::Duration,
                Has::List => matches!(shape, Shape::List(_) | Shape::Any | Shape::Nothing),
                Has::Text => matches!(shape, Shape::Text | Shape::Number | Shape::Any | Shape::Nothing),
                _ => {
                    self.shown(r.line, name, "value", &shape);
                    true
                }
            };
            if !ok {
                self.say(mistake(r.line, format!("{name}: {} is {}, and it has to be {}", written(v), shape.said(), match k.value { Has::YesNo => "a yes-no", Has::Number => "a number", Has::List => "a list", _ => "text" })));
            }
            if k.steps == "change" && let Expr::Path(p) = &e && p.len() == 1 && self.state.contains(&p[0]) {
                out.sets = Some(p[0].clone());
            }
            if name == "chart" {
                self.chart(r, block.unwrap_or_default(), &shape, &mut out);
            }
            out.value = Some(e);
        } else if !matches!(k.value, Has::Nothing | Has::Shown) || name == "text-field" {
            self.say(hinted(r.line, format!("{name} needs what it shows after its title"), format!("{name} \"Title\" name, with name a line in state")));
        }
        let mut items = Vec::new();
        let mut had = HashSet::new();
        for f in block.unwrap_or_default() {
            let field = text(&f.name).unwrap_or_default();
            if name == "section" && !(field == "note" && f.values.len() == 1) {
                items.push(f.clone());
                continue;
            }
            if !had.insert(field) {
                self.say(hinted(f.line, format!("{field} is given twice"), "Keep one."));
            }
            match (field, f.values.as_slice()) {
                (s, [Node::Rows(steps)]) if s == k.steps && !s.is_empty() => {
                    let deep = scope.len();
                    if s == "change" {
                        let shape = match k.value { Has::YesNo => Shape::YesNo, Has::Number => Shape::Number, _ => Shape::Text };
                        scope.push(("value".into(), shape, false));
                    }
                    out.steps = Some(self.steps(steps, scope));
                    scope.truncate(deep);
                }
                (s, _) if s == k.steps && !s.is_empty() => self.say(mistake(f.line, format!("{s} is a block with what to do: {s} {{ ... }}"))),
                ("options", [Node::Rows(rows)]) if name == "choice" => {
                    for o in rows {
                        let value = text(&o.name).unwrap_or_default();
                        match o.values.as_slice() {
                            [] => out.options.push((value.into(), value.into())),
                            [l] if text(l).is_some() => out.options.push((value.into(), text(l).unwrap_or_default().into())),
                            _ => self.say(hinted(o.line, "an option is its value, and what it's called if that's something else", "\"9001\" \"Central\"")),
                        }
                    }
                }
                ("options", [Node::Word(w)]) if name == "choice" => {
                    let path: Path = w.split('.').map(String::from).collect();
                    let (shape, _) = self.path(f.line, &path, scope);
                    if !fits(&shape, &Shape::List(Box::new(Shape::Text))) {
                        self.say(mistake(f.line, format!("options is a block of texts or a list of text, and {w} is {}", shape.said())));
                    }
                    out.options_of = Some(path);
                }
                ("options", _) if name == "choice" => self.say(hinted(f.line, "options is a block, one to a line, or a list's name", "options { EUR and DKK, one to a line }")),
                _ => {
                    let Some((_, has)) = k.fields.iter().find(|x| x.0 == field) else {
                        let look = ["color", "colour", "font", "size", "style", "width", "height", "background", "padding", "margin", "bold", "weight", "align"].iter().any(|w| field.contains(w));
                        let mut all: Vec<&str> = k.fields.iter().map(|x| x.0).collect();
                        all.extend((name == "choice").then_some("options"));
                        all.extend((!k.steps.is_empty()).then_some(k.steps));
                        self.say(mistake(f.line, format!("{name} has no {field}.{} It has: {}.", if look { " namiOS draws every element itself, so a component can't set its look." } else { "" }, all.join(", "))));
                        continue;
                    };
                    let [v] = f.values.as_slice() else {
                        self.say(mistake(f.line, format!("{field} takes one value")));
                        continue;
                    };
                    // (A chart's own, read with its list.)
                    if *has == Has::Nothing {
                        continue;
                    }
                    let (e, shape, _) = match (field, v) {
                        ("icon", Node::Word(w)) => (Expr::Text(vec![Part::Text(w.clone())]), Shape::Text, false),
                        _ => self.arg(f.line, v, scope),
                    };
                    let ok = match has { Has::YesNo => fits(&shape, &Shape::YesNo), Has::Number => fits(&shape, &Shape::Number) || shape == Shape::Duration, Has::Text => fits(&shape, &Shape::Text), _ => { self.shown(f.line, name, field, &shape); true } };
                    if !ok {
                        self.say(mistake(f.line, format!("{name}: {field} is {}, and {} is {}", match has { Has::YesNo => "true or false", Has::Number => "a number", _ => "text in quotes" }, written(v), shape.said())));
                    }
                    out.fields.insert(field.into(), e);
                }
            }
        }
        if name == "section" {
            let mut inner = within.to_vec();
            inner.push("section");
            if let Some(n) = block.unwrap_or_default().iter().find(|f| text(&f.name) == Some("note")) && let [v] = n.values.as_slice() {
                out.fields.insert("note".into(), self.arg(n.line, v, scope).0);
            }
            if items.is_empty() {
                self.say(mistake(r.line, "a section has elements in it: section \"Title\" { ... }"));
            }
            out.items = self.items(&items, scope, &inner);
        }
        if name == "choice" && out.options.is_empty() && out.options_of.is_none() {
            self.say(hinted(r.line, "choice needs options", "options { ... }, one to a line: \"9001\" \"Central\""));
        }
        if name == "button" && out.steps.is_none() {
            self.say(mistake(r.line, "button needs click { ... }: what it does"));
        }
        if k.steps == "change" && out.sets.is_none() && out.steps.is_none() && out.value.is_some() {
            self.say(hinted(r.line, format!("{name} shows a value that isn't in state, so it needs change {{ ... }}"), "In change, value is the new one: change { networks.encrypt n.id value }"));
        }
        Some(out)
    }

    /// One of ui's elements: a picture, or a layout with the elements in it.
    fn placed(&mut self, r: &Row, module: &str, name: &str, scope: &mut Scope, within: &[&str]) -> Option<Element> {
        if !self.modules.iter().any(|m| m.0 == module) {
            self.module_of(r.line, name);
            return None;
        }
        self.used.insert(module.into());
        let Some((is, says)) = PLACED.iter().find(|l| l.0 == name) else {
            self.say(mistake(r.line, format!("there's no {name}. {module} has: {}.", PLACED.iter().filter_map(|l| l.0.strip_prefix(module)?.strip_prefix('.')).collect::<Vec<_>>().join(", "))));
            return None;
        };
        if let Some(place) = ["widget", "launcher"].iter().find(|p| within.contains(p)) {
            self.say(hinted(r.line, format!("the {place} can't have {name}"), "It's for view."));
            return None;
        }
        if module == "image" {
            return self.image(r, says, scope);
        }
        if module == "shape" {
            return self.drawn(r, name, says, scope, within);
        }
        if within.iter().filter(|w| w.starts_with("layout.")).count() >= 4 {
            self.say(mistake(r.line, "layouts go 4 deep at most"));
            return None;
        }
        if *is == "layout.circle" {
            return self.circle(r, is, says, scope, within);
        }
        let grid = *is == "layout.grid";
        let (across, rows) = match r.values.as_slice() {
            [Node::Rows(rows)] if !grid => (None, rows),
            [n, Node::Rows(rows)] if grid && matches!(text(n).and_then(|n| n.parse::<u8>().ok()), Some(2..=6)) => (text(n).and_then(|n| n.parse().ok()).map(Expr::Number), rows),
            _ => {
                self.say(hinted(r.line, format!("{name} is {}", if grid { "a number from 2 to 6 and a block" } else { "a block" }), *says));
                return None;
            }
        };
        if rows.is_empty() {
            self.say(hinted(r.line, format!("{name} has nothing in it"), *says));
        }
        let mut inner = within.to_vec();
        inner.push(is);
        Some(Element { kind: name.into(), value: across, items: self.items(rows, scope, &inner), ..Default::default() })
    }

    fn circle(&mut self, r: &Row, is: &str, says: &str, scope: &mut Scope, within: &[&str]) -> Option<Element> {
        let [radius, Node::Rows(rows)] = r.values.as_slice() else {
            self.say(hinted(r.line, "layout.circle is its radius and a block", says));
            return None;
        };
        let mut out = Element { kind: is.into(), ..Default::default() };
        out.value = self.look(r.line, is, "its radius", program::Drawn::Number(0., 2000.), radius, scope);
        let (fields, items): (Vec<Row>, Vec<Row>) = rows.iter().cloned().partition(|f| ["from", "to", "item"].contains(&text(&f.name).unwrap_or_default()));
        for f in &fields {
            let field = text(&f.name).unwrap_or_default();
            let [v] = f.values.as_slice() else {
                self.say(mistake(f.line, format!("{field} takes one value")));
                continue;
            };
            let has = if field == "item" { program::Drawn::Number(0., 1000.) } else { program::DEGREES };
            out.fields.extend(self.look(f.line, is, field, has, v, scope).map(|e| (field.to_string(), e)));
        }
        if items.is_empty() {
            self.say(hinted(r.line, format!("{is} has nothing in it"), says));
        }
        let mut inner = within.to_vec();
        inner.push("layout.circle");
        out.items = self.items(&items, scope, &inner);
        Some(out)
    }

    fn image(&mut self, r: &Row, says: &str, scope: &mut Scope) -> Option<Element> {
        let (file, block) = match r.values.as_slice() {
            [f @ (Node::Text(_) | Node::Word(_))] => (f, [].as_slice()),
            [f @ (Node::Text(_) | Node::Word(_)), Node::Rows(rows)] => (f, rows.as_slice()),
            _ => {
                self.say(hinted(r.line, "image.show takes a file's name in quotes, or a picture in data", says));
                return None;
            }
        };
        let from = self.picture(r.line, "image.show", file, scope);
        let mut out = Element { kind: "image.show".into(), title: Some(from), ..Default::default() };
        for f in block {
            match (text(&f.name).unwrap_or_default(), f.values.as_slice()) {
                ("about", [v]) => {
                    let (e, shape, _) = self.arg(f.line, v, scope);
                    self.shown(f.line, "image.show", "about", &shape);
                    out.fields.insert("about".into(), e);
                }
                ("size", [v]) if matches!(text(v), Some("small" | "medium")) => drop(out.fields.insert("size".into(), Expr::Text(vec![Part::Text(text(v).unwrap_or_default().into())]))),
                ("size", _) => self.say(hinted(f.line, "size is small or medium", "Without it the picture is as wide as its place.")),
                (other, _) => self.say(mistake(f.line, format!("image.show has no {other}. It has: about, size."))),
            }
        }
        if !out.fields.contains_key("about") {
            self.note(format!("line {}: image.show has no about, which is what a screen reader says", r.line));
        }
        Some(out)
    }

    /// What a picture is named by: a file in the component's folder, or one in data.
    fn picture(&mut self, line: usize, name: &str, file: &Node, scope: &Scope) -> Expr {
        let (from, shape, _) = self.arg(line, file, scope);
        let of_data = matches!(file, Node::Word(_));
        let start = match &from {
            Expr::Text(parts) => match parts.first() { Some(Part::Text(t)) => t.as_str(), _ => "" },
            _ => "",
        };
        if of_data {
            if !matches!(shape, Shape::Image | Shape::Any) {
                self.say(hinted(line, format!("{name} takes a picture, and {} is {}", written(file), shape.said()), "A line in data: cover fetch.image \"https://...\", then image.show cover. A file's name is in quotes."));
            }
        } else if start.contains("://") {
            self.say(hinted(line, format!("{name} asks for nothing: a view only shows data"), "A line in data: cover fetch.image \"https://...\", then image.show cover. In a for, its own data block has the line."));
        } else if start.is_empty() || start.starts_with(['/', '~']) || text(file).is_some_and(|t| t.split('/').any(|p| p == "..")) {
            self.say(hinted(line, format!("{name}: the file is in the component's folder"), "image.show \"images/{kind}.png\""));
        }
        from
    }

    /// A shape: its fields are how it looks (`program::DRAWN`). What else is in a box is an element.
    fn drawn(&mut self, r: &Row, name: &str, says: &str, scope: &mut Scope, within: &[&str]) -> Option<Element> {
        let fields = program::fields(name)?;
        let is_box = name == "shape.box";
        if within.iter().filter(|w| w.starts_with("shape.")).count() >= 10 {
            self.say(mistake(r.line, "boxes go 10 deep at most"));
            return None;
        }
        let (values, block) = match r.values.split_last() {
            Some((Node::Rows(rows), values)) => (values, rows.as_slice()),
            _ => (r.values.as_slice(), [].as_slice()),
        };
        if values.len() != usize::from(!is_box) {
            self.say(hinted(r.line, format!("{name} takes {}", if is_box { "a block" } else { "one value, then a block" }), says));
            return None;
        }
        let mut out = Element { kind: name.into(), ..Default::default() };
        match (name, values.first()) {
            ("shape.image", Some(v)) => out.title = Some(self.picture(r.line, name, v, scope)),
            ("shape.line", Some(v)) => {
                let (e, shape, _) = self.arg(r.line, v, scope);
                if !fits(&shape, &Shape::List(Box::new(Shape::Number))) {
                    self.say(hinted(r.line, format!("shape.line: {} is {}, and it has to be a list of numbers", written(v), shape.said()), "list.field days high gives a field of each item."));
                }
                out.value = Some(e);
            }
            ("shape.path", Some(Node::Text(t))) if !t.contains('{') && let Err(why) = program::path_of(t) => self.say(hinted(r.line, format!("shape.path: {why}"), says)),
            ("shape.icon", Some(v)) => {
                let (e, shape, _) = self.arg(r.line, v, scope);
                if !fits(&shape, &Shape::Text) {
                    self.say(mistake(r.line, format!("{name}: {} is {}, and an icon is named by text", written(v), shape.said())));
                }
                out.title = Some(e);
            }
            ("shape.ring", Some(v)) => {
                let (e, shape, _) = self.arg(r.line, v, scope);
                if !fits(&shape, &Shape::Number) && shape != Shape::Duration {
                    self.say(mistake(r.line, format!("{name}: {} is {}, and it has to be a number", written(v), shape.said())));
                }
                out.value = Some(e);
            }
            (_, Some(v)) => {
                let (e, shape, _) = self.arg(r.line, v, scope);
                self.shown(r.line, name, "text", &shape);
                out.title = Some(e);
            }
            _ => {}
        }
        let (mut items, mut had) = (Vec::new(), HashSet::new());
        for (i, f) in block.iter().enumerate() {
            let field = text(&f.name).unwrap_or_default();
            // Fields in an if; what else is in it stays an if around elements.
            let split = |v: Option<&Node>| match v { Some(Node::Rows(rows)) => rows.iter().cloned().partition::<Vec<Row>, _>(|r| fields.iter().any(|x| Some(x.0) == text(&r.name))), _ => Default::default() };
            if field == "else" && i > 0 && text(&block[i - 1].name) == Some("if") && !split(block[i - 1].values.last()).0.is_empty() | !split(f.values.last()).0.is_empty() {
                continue;
            }
            if field == "if" {
                let after = block.get(i + 1).filter(|r| text(&r.name) == Some("else"));
                let ((then, kept), (other, others)) = (split(f.values.last()), split(after.and_then(|r| r.values.last())));
                if !then.is_empty() || !other.is_empty() || !is_box {
                    let mut look = |rows: &[Row]| {
                        let mut out = BTreeMap::new();
                        for r in rows {
                            let (at, is) = fields.iter().find(|x| Some(x.0) == text(&r.name)).copied().expect("one of its fields");
                            match r.values.as_slice() {
                                [v] => out.extend(self.look(r.line, name, at, is, v, scope).map(|e| (at.to_string(), e))),
                                _ => self.say(mistake(r.line, format!("{at} takes one value"))),
                            }
                        }
                        out
                    };
                    let (then, other) = (look(&then), look(&other));
                    let when = self.when(f, scope);
                    out.whens.push(When { when: when.unwrap_or_default(), then, other });
                    if let Some(r) = kept.first().or(others.first()).filter(|_| !is_box) {
                        self.say(mistake(r.line, format!("{name} has no {}. It has: {}.", text(&r.name).unwrap_or_default(), fields.iter().map(|x| x.0).filter(|f| !f.contains('.')).collect::<Vec<_>>().join(", "))));
                    } else {
                        let block = |r: &Row, rows: Vec<Row>| { let mut r = r.clone(); if let Some(v) = r.values.last_mut() { *v = Node::Rows(rows); } r };
                        if !kept.is_empty() || !others.is_empty() {
                            items.push(block(f, kept));
                            items.extend(after.filter(|_| !others.is_empty()).map(|r| block(r, others)));
                        }
                    }
                    continue;
                }
            }
            let known = fields.iter().find(|x| x.0 == field);
            if (known.is_some() || field == "click") && !had.insert(field) {
                self.say(hinted(f.line, format!("{field} is given twice"), "Keep one."));
            }
            match (known, f.values.as_slice()) {
                (Some((_, is)), [v]) => {
                    if let Some(e) = self.look(f.line, name, field, *is, v, scope) {
                        out.fields.insert(field.into(), e);
                    }
                }
                (Some(_), _) => self.say(mistake(f.line, format!("{field} takes one value"))),
                (None, [Node::Rows(steps)]) if is_box && field == "click" => out.steps = Some(self.steps(steps, scope)),
                (None, _) if is_box && field.starts_with("input.") => self.hand(f, field, scope, within, &mut out),
                (None, _) if is_box => items.push(f.clone()),
                _ => self.say(mistake(f.line, format!("{name} has no {field}. It has: {}.", fields.iter().map(|x| x.0).filter(|f| !f.contains('.')).collect::<Vec<_>>().join(", ")))),
            }
        }
        if is_box {
            let mut inner = within.to_vec();
            inner.push("shape.box");
            // (One with nothing in it is a line, a dot or a gap.)
            out.items = self.items(&items, scope, &inner);
            if out.fields.contains_key("grow") && !(out.steps.is_some() && out.fields.contains_key("width") && out.fields.contains_key("height")) {
                self.say(hinted(r.line, "shape.box: grow needs width, height and click", "It grows under the pointer from the size it has, as something to press."));
            }
            if out.steps.is_some() && !out.fields.contains_key("about") {
                self.note(format!("line {}: shape.box has a click and no about, which is what a screen reader says", r.line));
            }
        }
        Some(out)
    }

    /// A field of a shape: written in the file, or a value in data.
    fn look(&mut self, line: usize, name: &str, field: &str, is: program::Drawn, v: &Node, scope: &Scope) -> Option<Expr> {
        use program::Drawn;
        if let Some((module, _)) = field.split_once('.') && !self.has_ui(line, module) {
            return None;
        }
        let of_data = matches!(v, Node::Word(w) if scope.iter().any(|s| Some(s.0.as_str()) == w.split('.').next()));
        let word = text(v).unwrap_or_default();
        let known = match is {
            Drawn::Word(of) => of.contains(&word),
            Drawn::Color => program::is_color(word),
            _ => false,
        };
        // (Its own words come first: a line called text doesn't change what color text is.)
        if known {
            return Some(Expr::Text(vec![Part::Text(word.into())]));
        }
        let has = match is {
            Drawn::Word(of) => format!("one of: {}", of.join(", ")),
            Drawn::Color => format!("a color in quotes, such as \"#3d9270\" (\"#3d927080\": half see-through), or one of: {}", program::COLORS.join(", ")),
            Drawn::Number(least, _) if least < -1e9 => "a number".into(),
            Drawn::YesNo => "true or false".into(),
            Drawn::Number(least, most) if most > 1e9 => format!("a number from {least}"),
            Drawn::Number(least, most) => format!("a number from {least} to {most}"),
            Drawn::Text => "text".into(),
        };
        if matches!(is, Drawn::Word(_) | Drawn::Color) && !of_data {
            self.say(mistake(line, format!("{name}: {field} is {has}")));
            return None;
        }
        let (e, shape, _) = self.arg(line, v, scope);
        let ok = match (is, &e) {
            (Drawn::Number(least, most), Expr::Number(n)) => (least..=most).contains(n),
            (Drawn::Number(..), _) => fits(&shape, &Shape::Number),
            (Drawn::YesNo, _) => fits(&shape, &Shape::YesNo),
            _ => fits(&shape, &Shape::Text),
        };
        if !ok {
            self.say(mistake(line, format!("{name}: {field} is {has}, and {} is {}", written(v), shape.said())));
        }
        Some(e)
    }

    fn chart(&mut self, r: &Row, block: &[Row], shape: &Shape, out: &mut Element) {
        let field = |f: &str| block.iter().find(|r| text(&r.name) == Some(f)).and_then(|r| r.values.first()).and_then(text);
        let item = match shape { Shape::List(i) => (**i).clone(), _ => Shape::Any };
        for f in ["x", "y"] {
            let Some(name) = field(f) else {
                if matches!(item, Shape::Record(_)) {
                    self.say(hinted(r.line, format!("chart needs {f}"), "x and y name the fields: x day and y hours, one to a line"));
                }
                continue;
            };
            let at = block.iter().find(|r| text(&r.name) == Some(f)).map_or(r.line, |r| r.line);
            match &item {
                Shape::Record(fields) => match fields.iter().find(|x| x.name == name) {
                    None => self.say(mistake(at, format!("chart: the items have no {name}. They have: {}.", fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")))),
                    Some(x) if f == "y" && !matches!(x.shape, Shape::Number | Shape::Bytes | Shape::Duration | Shape::Any) => self.say(mistake(at, format!("chart: y is a number, and {name} is {}", x.shape.said()))),
                    _ => {}
                },
                Shape::Any => {}
                other => self.say(mistake(at, format!("chart: the items are {}, which has no fields. Leave out x and y.", other.said()))),
            }
            out.fields.insert(f.into(), Expr::Field(name.into()));
        }
        match field("kind") {
            None | Some("bars" | "line") => drop(field("kind").map(|k| out.fields.insert("kind".into(), Expr::Field(k.into())))),
            Some(other) => self.say(mistake(r.line, format!("chart: kind is bars or line, not {other}"))),
        }
    }

    /// Whether a value can be shown as text.
    fn shown(&mut self, line: usize, of: &str, what: &str, shape: &Shape) {
        if matches!(shape, Shape::List(_) | Shape::Map(_) | Shape::Record(_) | Shape::Image) {
            self.say(mistake(line, format!("{of}: its {what} is {}, which isn't one value", shape.said())));
        }
    }

    fn steps(&mut self, rows: &[Row], scope: &Scope) -> Vec<Step> {
        let mut out = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let name = text(&r.name).unwrap_or_default();
            match name {
                "set" => {
                    let [Node::Word(to), values @ ..] = r.values.as_slice() else {
                        self.say(hinted(r.line, "set takes a name in state and its new value", "set stop \"9001\", or set ends time.after 25"));
                        continue;
                    };
                    let (source, shape, _) = self.source(r.line, to, values, scope);
                    let was = scope.iter().find(|s| s.0 == *to).map(|s| s.1.clone());
                    match was {
                        None => self.no_name(r.line, to, scope),
                        Some(_) if !self.state.contains(to) => self.say(hinted(r.line, format!("{to} is computed, so it can't be set"), "Set what it's computed from.")),
                        Some(was) if !fits(&shape, &was) => self.say(mistake(r.line, format!("{to} is {}, and this is {}", was.said(), shape.said()))),
                        _ => {}
                    }
                    if matches!(&source, Source::Call(c) if c.function.starts_with("fetch.") || std_function(&c.function).is_none()) {
                        self.say(hinted(r.line, format!("set {to}: a request or a package's function goes in data"), "It's asked again by itself when what it takes changes."));
                    }
                    out.push(Step::Set(to.clone(), source));
                }
                "if" => {
                    let other = self.else_of(rows, i).map(|o| self.steps(o, scope)).unwrap_or_default();
                    let when = self.when(r, scope);
                    let Some(Node::Rows(then)) = r.values.last() else { continue };
                    let then = self.steps(then, scope);
                    out.push(Step::If { when: when.unwrap_or_default(), then, other });
                }
                "else" => self.alone(r, rows, i),
                w if self.is_call(w) => {
                    let (call, _) = self.call(r.line, w, &r.values, scope);
                    if !matches!(call.shape, Shape::Nothing | Shape::Any) {
                        self.say(hinted(r.line, format!("{w} gives {} that nothing takes", call.shape.said()), "A function that gives something is a line in data."));
                    }
                    out.push(Step::Call(call));
                }
                w if w.contains('.') && self.module_of(r.line, w) => {}
                other => self.say(hinted(r.line, format!("{other} isn't something to do"), "There are: set name value, a function such as notify.send \"Title\" \"Text\", and if.")),
            }
        }
        out
    }

    /// The bar's line, or the island's (`of`), which can do something too.
    fn bar(&mut self, of: &str, rows: &[Row], scope: &Scope) -> Vec<BarItem> {
        let island = of == "island";
        let mut out = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            match (text(&r.name).unwrap_or_default(), r.values.as_slice()) {
                ("icon", [n]) if text(n).is_some() => out.push(BarItem::Icon(text(n).unwrap_or_default().into())),
                ("text", [v]) => {
                    let (e, shape, _) = self.arg(r.line, v, scope);
                    self.shown(r.line, of, "text", &shape);
                    out.push(BarItem::Text(e));
                }
                (word @ ("countdown" | "elapsed"), [Node::Word(w)]) if word == "countdown" || island => {
                    let path: Path = w.split('.').map(String::from).collect();
                    let (shape, _) = self.path(r.line, &path, scope);
                    if !fits(&shape, &Shape::Time) {
                        self.say(mistake(r.line, format!("{word} takes a time, and {w} is {}", shape.said())));
                    }
                    out.push(if word == "countdown" { BarItem::Countdown(path) } else { BarItem::Elapsed(path) });
                }
                ("click", [Node::Rows(steps)]) => out.push(BarItem::Click(self.steps(steps, scope))),
                ("click", _) => self.say(mistake(r.line, "click is a block with what to do: click { ... }")),
                ("button", [title, Node::Rows(block)]) if island => {
                    let (title, shape, _) = self.arg(r.line, title, scope);
                    self.shown(r.line, "button", "title", &shape);
                    let (mut icon, mut does) = (String::new(), None);
                    for f in block {
                        match (text(&f.name).unwrap_or_default(), f.values.as_slice()) {
                            ("icon", [n]) if text(n).is_some() => icon = text(n).unwrap_or_default().into(),
                            ("click", [Node::Rows(steps)]) => does = Some(self.steps(steps, scope)),
                            (other, _) => self.say(mistake(f.line, format!("a button in the island has no {other} like this. It has: icon \"stop\" and click {{ ... }}."))),
                        }
                    }
                    match does {
                        Some(steps) => out.push(BarItem::Button { title, icon, steps }),
                        None => self.say(mistake(r.line, "button needs click { ... }: what it does")),
                    }
                }
                ("button", _) if island => self.say(hinted(r.line, "button takes a title and what it does", "button \"Cancel\" { click { ... } }")),
                ("if", values) => {
                    let other = self.else_of(rows, i).map(|o| self.bar(of, o, scope)).unwrap_or_default();
                    let when = self.when(r, scope);
                    let Some(Node::Rows(then)) = values.last() else { continue };
                    out.push(BarItem::If { when: when.unwrap_or_default(), then: self.bar(of, then, scope), other });
                }
                ("else", _) => self.alone(r, rows, i),
                ("run", _) => self.say(hinted(r.line, "this component says what it shows, so its bar runs nothing", "bar has icon, text, countdown and click.")),
                (other, _) => self.say(mistake(r.line, format!("{of} has no {other}. It has: icon, text, countdown, {}if and else.", if island { "elapsed, click, button, " } else { "click, " }))),
            }
        }
        out
    }
}

fn has_click(items: &[BarItem]) -> bool {
    items.iter().any(|i| match i {
        BarItem::Click(_) => true,
        BarItem::If { then, other, .. } => has_click(then) || has_click(other),
        _ => false,
    })
}

/// Whether two names are likely meant to be one: a letter more, less or other.
fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    a.len().max(b.len()) > 2 && (a.len() - start - end).max(b.len() - start - end) <= 1
}

fn nested(line: usize, w: &str) -> Mistake {
    hinted(line, format!("{w} is given to another function"), "One function to a line: give it a name of its own in data, and use the name.")
}

/// What's said with a part's own names, told apart by their uses, as they're written: `d--2` is d.
fn own_names(said: &str) -> String {
    let (mut out, mut rest) = (String::new(), said);
    while let Some(at) = rest.find("--") {
        let digits = rest[at + 2..].bytes().take_while(u8::is_ascii_digit).count();
        let named = digits > 0 && rest[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        out.push_str(&rest[..if named { at } else { at + 2 }]);
        rest = &rest[at + 2 + if named { digits } else { 0 }..];
    }
    out + rest
}

fn written(n: &Node) -> String {
    match n {
        Node::Text(t) => format!("{t:?}"),
        _ => text(n).unwrap_or("this").to_string(),
    }
}

/// Whether a line's values name `name`, as a word or in a text.
fn mentions(values: &[Node], name: &str) -> bool {
    values.iter().any(|v| match v {
        Node::Word(w) => w.split('.').next() == Some(name),
        Node::Text(t) => parts(t).is_ok_and(|p| p.iter().any(|p| matches!(p, Part::Path(p) if p[0] == name))),
        _ => false,
    })
}

pub fn is_host(host: &str) -> bool {
    let (name, port) = host.split_once(':').map_or((host, None), |(n, p)| (n, Some(p)));
    port.is_none_or(|p| p.parse::<u16>().is_ok_and(|p| p > 0)) && !name.is_empty() && name.split('.').all(|part| !part.is_empty() && !part.starts_with('-') && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

#[cfg(test)]
#[path = "component/tests.rs"]
mod tests;
