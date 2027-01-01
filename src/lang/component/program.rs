//! A component's program as its checked file says it: data, a view, and what a click does. No text
//! of the file is left to read, so `nami-component` (namios/component), which runs it, has only this.
//! The functions it can import from `std` are here too, by what they take and give.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What a value is. `Any`: not known, after a mistake or from a package that isn't here.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    Text,
    Number,
    YesNo,
    Time,
    Duration,
    Bytes,
    /// What fetch.image gives: its address, for image.show.
    Image,
    /// `none`, before anything has been set.
    Nothing,
    Any,
    List(Box<Shape>),
    Map(Box<Shape>),
    Record(Vec<Field>),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub shape: Shape,
    #[serde(default)]
    pub optional: bool,
}

impl Shape {
    pub fn said(&self) -> String {
        match self {
            Shape::Text => "text".into(),
            Shape::Number => "a number".into(),
            Shape::YesNo => "a yes-no".into(),
            Shape::Time => "a time".into(),
            Shape::Duration => "a duration".into(),
            Shape::Bytes => "bytes".into(),
            Shape::Image => "a picture".into(),
            Shape::Nothing => "none".into(),
            Shape::Any => "a value".into(),
            Shape::List(_) => "a list".into(),
            Shape::Map(_) => "a map".into(),
            Shape::Record(f) => format!("a block with {}", f.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")),
        }
    }
}

pub type Path = Vec<String>;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    Text(String),
    Path(Path),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Expr {
    Text(Vec<Part>),
    Number(f64),
    YesNo(bool),
    Nothing,
    Path(Path),
    /// A field's name, for a function on a list.
    Field(String),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Call {
    /// `math.add`, or a package's `networks.wifi`.
    pub function: String,
    pub args: Vec<Expr>,
    /// What it gives.
    pub shape: Shape,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// The component's state: kept, and set by controls and steps.
    Plain(serde_json::Value),
    Value(Expr),
    Call(Call),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Line {
    pub name: String,
    pub source: Source,
    pub shape: Shape,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Set(String, Source),
    Call(Call),
    If { when: Path, then: Vec<Step>, other: Vec<Step> },
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Element {
    pub kind: String,
    pub title: Option<Expr>,
    pub value: Option<Expr>,
    /// The state a control sets by itself.
    pub sets: Option<String>,
    pub fields: BTreeMap<String, Expr>,
    /// A choice's: value and label, or a list's name.
    pub options: Vec<(String, String)>,
    pub options_of: Option<Path>,
    pub steps: Option<Vec<Step>>,
    pub items: Vec<Item>,
    /// A shape's fields that are in an `if`, each over those before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub whens: Vec<When>,
    /// What a box does for each of `HANDS`, and for a key: `hover`, `key escape`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub on: BTreeMap<String, Vec<Step>>,
    /// Its menu: `input.choice` and `input.line`, with if and for around them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub menu: Vec<Item>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct When {
    pub when: Path,
    pub then: BTreeMap<String, Expr>,
    pub other: BTreeMap<String, Expr>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Item {
    Is(Box<Element>),
    If { when: Path, then: Vec<Item>, other: Vec<Item> },
    For { name: String, list: Path, data: Vec<Line>, items: Vec<Item>, empty: Option<Expr> },
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BarItem {
    Icon(String),
    Text(Expr),
    Countdown(Path),
    If { when: Path, then: Vec<BarItem>, other: Vec<BarItem> },
    /// In the island only, these three.
    Elapsed(Path),
    Click(Vec<Step>),
    Button { title: Expr, icon: String, steps: Vec<Step> },
}

/// A package's function: its command, run in a sandbox of its own (namios's `component_run`).
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Function {
    pub run: Vec<String>,
    pub takes: Vec<(String, Shape)>,
    pub returns: Option<Shape>,
    pub commands: Vec<String>,
    /// Which of its inputs name a folder or file it reads.
    pub files: Vec<String>,
    /// The package's folder, from the component's.
    pub folder: String,
    /// It keeps running and prints its answer again at each change (`watch` in place of `run`).
    #[serde(default)]
    pub watch: bool,
    /// One of `DESKTOP`'s, by the name it has there: no program runs for it.
    #[serde(default)]
    pub desktop: String,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Program {
    pub every: u64,
    /// Each after those it needs.
    pub data: Vec<Line>,
    pub view: Vec<Item>,
    /// What it shows on the desktop, and its size: small, medium or large.
    #[serde(default)]
    pub widget: Vec<Item>,
    #[serde(default)]
    pub size: String,
    /// A tile of Control Center, and its size: small is half its width, medium all of it, large
    /// that and twice as high.
    #[serde(default)]
    pub tile: Vec<Item>,
    #[serde(default)]
    pub tile_size: String,
    /// On its round button while it's small.
    #[serde(default)]
    pub tile_icon: String,
    /// What stands where namiOS's Dock would.
    #[serde(default)]
    pub dock: Vec<Item>,
    #[serde(default)]
    pub dock_at: Standing,
    /// What stands anywhere on the screen.
    #[serde(default)]
    pub screen: Vec<Item>,
    #[serde(default)]
    pub screen_at: Standing,
    pub bar: Vec<BarItem>,
    /// What the clock expands to show, from when a program of its package asks for it
    /// (`nami-desktop island show`) until there's nothing in it.
    #[serde(default)]
    pub island: Vec<BarItem>,
    /// Its results in Search, and the plain line in data that what's typed goes into.
    #[serde(default)]
    pub launcher: Vec<Item>,
    #[serde(default)]
    pub query: String,
    /// What it takes from the Share sheet (`SHARED`), and the line in data each goes into.
    #[serde(default)]
    pub share: BTreeMap<String, String>,
    /// What's done when the time in a line has come.
    pub at: Vec<(String, Vec<Step>)>,
    pub functions: BTreeMap<String, Function>,
    /// The hosts its addresses name.
    pub hosts: Vec<String>,
}

impl Program {
    /// Whether something tells it of changes, so that its bar item runs for as long as it's there.
    pub fn watches(&self) -> bool {
        self.data.iter().any(|l| matches!(&l.source, Source::Call(c) if self.functions.get(&c.function).is_some_and(|f| f.watch)))
    }
}

/// Where on the screen a block stands.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Standing {
    /// One of `STANDS`; "" for a Dock: at its edge, with windows kept clear of it.
    pub at: String,
    /// From there: to the right, and down.
    pub x: f64,
    pub y: f64,
    /// Over the windows, not under them.
    pub over: bool,
    /// Windows are kept clear of it: one at an edge.
    #[serde(default)]
    pub reserve: bool,
    /// As long as the edge it's at.
    #[serde(default)]
    pub stretch: bool,
    /// It stands in place of namiOS's bar.
    #[serde(default)]
    pub bar: bool,
    /// It draws the notifications as they arrive, in place of namiOS's banners.
    #[serde(default)]
    pub notifications: bool,
    /// It draws Search while that's open.
    #[serde(default)]
    pub search: bool,
    /// It draws the window switcher while that's open.
    #[serde(default)]
    pub switcher: bool,
    /// It draws All Apps while that's open.
    #[serde(default)]
    pub all_apps: bool,
    /// It draws the bar's calendar while that's open.
    #[serde(default)]
    pub calendar: bool,
    /// It draws the level after a volume or brightness key.
    #[serde(default)]
    pub level: bool,
    /// It stands in the bar's middle, in place of the island and the clock.
    #[serde(default)]
    pub island: bool,
    /// It draws the lock screen, but for the password field.
    #[serde(default)]
    pub lock: bool,
    /// The panel of namiOS's it draws while that's open, one of `PANELS`; "" for none.
    #[serde(default)]
    pub panel: String,
    /// Where on the lock screen the password field is, one of `STANDS`; "" for the bottom.
    #[serde(default)]
    pub password: String,
}

impl Standing {
    /// Shown only while namiOS has the keyboard for it.
    pub fn called(&self) -> bool {
        self.search || self.switcher || self.all_apps || self.calendar || self.lock || !self.panel.is_empty()
    }

    /// Drawn as something happens, over everything and on one screen.
    pub fn arrives(&self) -> bool {
        self.notifications || self.level
    }
}

/// The panels a component can draw in place of namiOS's: the word after `replaces`, what it has to
/// have in data for that, and how that is written.
pub const PANELS: [(&str, &str, &str); 8] = [
    ("battery", "battery.level", "charge battery.level in data, with from desktop import battery, and if charge { ... } in screen."),
    ("clipboard", "clipboard.history", "items clipboard.history in data, with from desktop import clipboard, and for i in items { ... } in screen."),
    ("do-not-disturb", "notifications.modes", "modes notifications.modes in data, with from desktop import notifications, and for m in modes { ... } in screen."),
    ("emoji", "emoji.found", "found emoji.found in data, with from desktop import emoji, and for e in found { ... } in screen."),
    ("network", "wifi.networks", "networks wifi.networks in data, with from desktop import wifi, and for n in networks { ... } in screen."),
    ("power", "session.choices", "choices session.choices in data, with from desktop import session, and for c in choices { ... } in screen."),
    ("shortcuts", "shortcuts.all", "all shortcuts.all in data, with from desktop import shortcuts, and for s in all { ... } in screen."),
    ("sound", "sound.level", "volume sound.level in data, with from desktop import sound, and a slider or a shape.box in screen."),
];

/// The names of everything `replaces` takes, in order.
pub fn replaceable() -> Vec<&'static str> {
    let mut all: Vec<&str> = ["all-apps", "bar", "calendar", "island", "level", "lock-screen", "notifications", "search", "switcher"].into_iter().chain(PANELS.map(|p| p.0)).collect();
    all.sort_unstable();
    all
}

/// Asked about even of a component that reaches nothing outside the desktop, by the names in `DESKTOP`.
#[allow(dead_code)] // (The desktop's.)
pub const PRIVATE: [&str; 1] = ["clipboard.history"];

/// What a component on the lock screen has of `DESKTOP`: nothing that shows, opens or changes what
/// is behind it.
pub const LOCKED: [&str; 13] = [
    "appearance.dark", "battery.level", "battery.charging", "media.next", "media.now", "media.previous", "media.toggle",
    "network.kind", "notifications.all", "sound.level", "sound.mute", "sound.muted", "sound.set",
];

pub const STANDS: [&str; 9] = ["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"];

/// What can be shared with a component: text, a web address, or a picture (its file's path).
pub const SHARED: [&str; 3] = ["text", "link", "image"];

/// What one of std's functions takes at a place.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Takes {
    Text,
    Number,
    /// A number, bytes, a duration or a time: what has an order.
    Ordered,
    YesNo,
    Time,
    Duration,
    List,
    Map,
    Record,
    Any,
    /// The name of a field of the list before it.
    Field,
    /// The same, or left out for a list of plain values.
    MaybeField,
    /// What the field before it is.
    LikeField,
    /// What the value before it is.
    LikeLast,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gives {
    Image,
    Text,
    Texts,
    Number,
    YesNo,
    Time,
    Duration,
    /// What it's given first.
    Same,
    /// What it's given second.
    Second,
    /// The list it's given, with that field in every item.
    Filled,
    /// One of the list's.
    One,
    /// What the list's field is.
    OfField,
    /// A list of those.
    Fields,
    /// A map's value.
    Value,
    Rows,
    /// The shape after it.
    Said,
    /// Nothing: a step, not a line in data.
    Done,
}

pub struct Std {
    pub name: &'static str,
    pub takes: &'static [Takes],
    pub gives: Gives,
    /// How it's written, and what it gives.
    pub says: &'static str,
}

const fn f(name: &'static str, takes: &'static [Takes], gives: Gives, says: &'static str) -> Std {
    Std { name, takes, gives, says }
}

/// What only a press may do, so nothing takes the clipboard or opens a page by itself.
pub const BY_A_PRESS: [&str; 3] = ["answer.send", "clipboard.copy", "link.open"];

pub const STD: &[Std] = &[
    // What std has only computes; the rest are the functions of `net` and `desktop` (`home`).
    f("answer.send", &[Takes::Any], Gives::Done, "answer.send value: what nami desktop show prints; the view closes. In a click"),
    f("clipboard.copy", &[Takes::Text], Gives::Done, "clipboard.copy text: the text on the clipboard. In a click"),
    f("fetch.image", &[Takes::Text], Gives::Image, "fetch.image \"https://host/{name}.jpg\": the picture at an address, for image.show"),
    f("fetch.json", &[Takes::Text], Gives::Said, "fetch.json \"https://host/path?q={name}\" { shape }: what the address answers, as JSON"),
    f("fetch.text", &[Takes::Text], Gives::Text, "fetch.text \"https://host/path\": what the address answers, as text"),
    f("link.open", &[Takes::Text], Gives::Done, "link.open \"https://host/page\": the page in the browser. In a click"),
    f("list.count", &[Takes::List], Gives::Number, "list.count list: how many items"),
    f("list.field", &[Takes::List, Takes::Field], Gives::Fields, "list.field list field: that field of each item, as a list"),
    f("list.fill", &[Takes::List, Takes::Field, Takes::Field], Gives::Filled, "list.fill list field other: the list, with other's value where field is missing"),
    f("list.first", &[Takes::List, Takes::Number], Gives::Same, "list.first list 8: the first 8 items"),
    f("list.from", &[Takes::List, Takes::Field, Takes::LikeField], Gives::Same, "list.from list field value: the items whose field is the value or more, or later"),
    f("list.item", &[Takes::List, Takes::Number], Gives::One, "list.item list 1: the first item"),
    f("list.last", &[Takes::List, Takes::Number], Gives::Same, "list.last list 8: the last 8 items"),
    f("list.max", &[Takes::List, Takes::MaybeField], Gives::OfField, "list.max list field: the largest"),
    f("list.min", &[Takes::List, Takes::MaybeField], Gives::OfField, "list.min list field: the smallest"),
    f("list.move", &[Takes::List, Takes::Any, Takes::LikeLast], Gives::Same, "list.move list a b: the list with its item a where b is"),
    f("list.order", &[Takes::List, Takes::Field, Takes::List], Gives::Same, "list.order list field values: the items in the order their field has in the values, the others after them"),
    f("list.rows", &[Takes::Record], Gives::Rows, "list.rows block: a block of lists of the same length, as a list of items with those fields"),
    f("list.sort", &[Takes::List, Takes::MaybeField], Gives::Same, "list.sort list field: the smallest or earliest first"),
    f("list.sort-down", &[Takes::List, Takes::MaybeField], Gives::Same, "list.sort-down list field: the largest or latest first"),
    f("list.sum", &[Takes::List, Takes::MaybeField], Gives::OfField, "list.sum list field: all of them added"),
    f("list.until", &[Takes::List, Takes::Field, Takes::LikeField], Gives::Same, "list.until list field value: the items whose field is less than the value, or earlier"),
    f("list.where", &[Takes::List, Takes::Field, Takes::LikeField], Gives::Same, "list.where list field value: the items whose field is the value"),
    f("list.without", &[Takes::List, Takes::Field, Takes::LikeField], Gives::Same, "list.without list field value: the items whose field isn't the value"),
    f("logic.and", &[Takes::YesNo, Takes::YesNo], Gives::YesNo, "logic.and a b: whether both are true"),
    f("logic.choose", &[Takes::YesNo, Takes::Any, Takes::LikeLast], Gives::Second, "logic.choose yes-no a b: a when it's true, else b"),
    f("logic.equal", &[Takes::Any, Takes::LikeLast], Gives::YesNo, "logic.equal a b: whether they're the same"),
    f("logic.greater", &[Takes::Ordered, Takes::LikeLast], Gives::YesNo, "logic.greater a b: whether a is more than b, or later"),
    f("logic.less", &[Takes::Ordered, Takes::LikeLast], Gives::YesNo, "logic.less a b: whether a is less than b, or earlier"),
    f("logic.not", &[Takes::YesNo], Gives::YesNo, "logic.not a: the opposite"),
    f("logic.or", &[Takes::YesNo, Takes::YesNo], Gives::YesNo, "logic.or a b: whether one of them is true"),
    f("map.get", &[Takes::Map, Takes::Any], Gives::Value, "map.get map key: the map's value for that key"),
    f("math.add", &[Takes::Ordered, Takes::Ordered], Gives::Same, "math.add a b"),
    f("math.divide", &[Takes::Ordered, Takes::Number], Gives::Same, "math.divide a b: missing when b is 0"),
    f("math.multiply", &[Takes::Ordered, Takes::Number], Gives::Same, "math.multiply a b"),
    f("math.round", &[Takes::Ordered, Takes::Number], Gives::Same, "math.round a 2: with at most 2 decimals"),
    f("math.subtract", &[Takes::Ordered, Takes::Ordered], Gives::Same, "math.subtract a b: a without b"),
    f("notifications.send", &[Takes::Text, Takes::Text], Gives::Done, "notifications.send \"Title\" \"Text\": a notification"),
    f("text.contains", &[Takes::Text, Takes::Text], Gives::YesNo, "text.contains text part: whether the part is in it, in any case"),
    f("text.number", &[Takes::Text], Gives::Number, "text.number text: the number it's written as, or missing"),
    f("text.split", &[Takes::Text, Takes::Text], Gives::Texts, "text.split text \",\": the parts as a list"),
    f("time.after", &[Takes::Duration], Gives::Time, "time.after \"25m\": the time 25 minutes from now. For a number of minutes in data, time.minutes makes it a duration first"),
    f("time.day", &[Takes::Time], Gives::Text, "time.day time: Mon"),
    f("time.in-minutes", &[Takes::Duration], Gives::Number, "time.in-minutes duration: how many minutes it is, as a number"),
    f("time.minutes", &[Takes::Number], Gives::Duration, "time.minutes 25: a number of minutes as a duration"),
    f("time.now", &[], Gives::Time, "time.now: the time now"),
    f("time.since", &[Takes::Time], Gives::Duration, "time.since time: how long ago"),
    f("time.today", &[], Gives::Time, "time.today: midnight, as today began"),
    f("time.until", &[Takes::Time], Gives::Duration, "time.until time: how long until then"),
];

/// What draws, for a view: `from ui import layout`. (Std is for values and works without a screen.)
#[allow(dead_code)] // (Each program uses a part.)
pub const PLACED: [(&str, &str); 13] = [
    ("image.show", "image.show \"cover.png\" { about \"...\" and size small }: a picture in the component's folder, or one in data that fetch.image gives"),
    ("layout.circle", "layout.circle 140 { from 180 and to 270 and item 56, then its elements }: on a circle of that radius, or a part of it in degrees from the top, clockwise. Its center is the circle's, also with a part of it. item is about how large one is"),
    ("layout.columns", "layout.columns { ... }: its elements side by side"),
    ("layout.grid", "layout.grid 3 { ... }: its elements in rows of 3, from 2 to 6"),
    ("layout.layers", "layout.layers { ... }: its elements on top of each other, centered; the first is the lowest"),
    ("layout.stack", "layout.stack { ... }: its elements under each other, as one of a columns or grid"),
    ("shape.box", "shape.box { direction row and padding 8 and fill panel, elements, click { ... } }: a box that is drawn as its file says"),
    ("shape.icon", "shape.icon \"moon\" { size 20 and color muted }: one of namiOS's icons"),
    ("shape.image", "shape.image app.icon { size 48 and radius 12 }: a picture, as image.show takes it, at a size of its own"),
    ("shape.line", "shape.line values { width 160 and height 40 and color accent }: a line through a list of numbers, the first at the left"),
    ("shape.path", "shape.path \"M 0 20 Q 40 0 80 20\" { width 80 and height 20 and color accent }: a path as SVG writes it, in points; fill colors what's in it"),
    ("shape.ring", "shape.ring value { max 100 and size 40 and thickness 4 }: how much of a whole, as a ring"),
    ("shape.text", "shape.text \"12 %\" { size 11 and weight medium and color muted }: text at a size of its own"),
];

/// What a field of a shape is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drawn {
    /// Between these.
    Number(f64, f64),
    /// One of `COLORS`, "#rrggbb", or "#rrggbbaa" with how solid it is.
    Color,
    Word(&'static [&'static str]),
    Text,
    YesNo,
}

/// In the light and the dark look each has namiOS's own value.
#[allow(dead_code)]
pub const COLORS: [&str; 15] = ["text", "muted", "accent", "on-accent", "surface", "panel", "ground", "soft", "line", "white", "black", "red", "orange", "green", "blue"];

/// From where it would be: to the right, and down.
const MOVED: Drawn = Drawn::Number(-4000., 4000.);
/// From the top, clockwise.
pub const DEGREES: Drawn = Drawn::Number(-360., 720.);

const ANY: Drawn = Drawn::Number(f64::MIN, f64::MAX);

/// A turn in so many seconds; below 0, counterclockwise.
const SPIN: Drawn = Drawn::Number(-3600., 3600.);

/// What every shape can do from `motion` (`from ui import motion`).
pub const MOVES: [(&str, Drawn); 4] = [
    ("motion.change", Drawn::Word(&["smooth", "quick", "bouncy"])),
    ("motion.enter", Drawn::Word(&["fade", "scale", "up", "down", "left", "right"])),
    ("motion.leave", Drawn::Word(&["fade", "scale", "up", "down", "left", "right"])),
    ("motion.delay", Drawn::Number(0., 5.)),
];

/// What a box can do for the pointer (`from ui import input`), and what `input` has in its steps.
pub const HANDS: [(&str, &[(&str, Shape)], &str); 5] = [
    ("input.hover", &[("on", Shape::YesNo)], "input.hover { set lit input.on }: the pointer came onto it, or left"),
    ("input.scroll", &[("dx", Shape::Number), ("dy", Shape::Number)], "input.scroll { ... }: input.dy is how far, down is more than 0"),
    ("input.drag", &[("dx", Shape::Number), ("dy", Shape::Number), ("across", Shape::Number), ("down", Shape::Number), ("up", Shape::Number), ("done", Shape::YesNo)], "input.drag { set level input.across }: how far from where it was pressed (dx, dy), where the pointer is in it from 0 to 100 (across from the left, down from the top, up from the bottom), and done once it's let go"),
    ("input.over", &[("item", Shape::Text)], "input.over { ... }: something with input.carry was dragged onto it; input.item is what it carries"),
    ("input.drop", &[("item", Shape::Text)], "input.drop { ... }: something with input.carry was let go on it; input.item is what it carries"),
];

/// The keys `input.key` knows besides letters and digits, as GPUI names them.
pub const KEYS: [&str; 12] = ["escape", "enter", "space", "tab", "up", "down", "left", "right", "home", "end", "delete", "backspace"];

pub fn is_key(k: &str) -> bool {
    KEYS.contains(&k) || k.len() == 1 && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub const DRAWN: [(&str, &[(&str, Drawn)]); 7] = [
    ("shape.box", &[
        ("width", Drawn::Number(0., 4000.)), ("height", Drawn::Number(0., 4000.)), ("padding", Drawn::Number(0., 200.)), ("gap", Drawn::Number(0., 200.)), ("radius", Drawn::Number(0., 2000.)),
        ("fill", Drawn::Color), ("border", Drawn::Color), ("opacity", Drawn::Number(0., 1.)), ("x", MOVED), ("y", MOVED), ("fill-end", Drawn::Color), ("fill-angle", Drawn::Number(0., 360.)), ("press-fill", Drawn::Color),
        ("direction", Drawn::Word(&["row", "column"])), ("align", Drawn::Word(&["start", "center", "end"])), ("justify", Drawn::Word(&["start", "center", "end", "between"])),
        ("about", Drawn::Text), ("grow", Drawn::Number(1., 3.)),
        ("shadow", Drawn::Word(&["soft", "deep"])), ("scroll", Drawn::Word(&["across", "down"])), ("max-width", Drawn::Number(0., 4000.)), ("max-height", Drawn::Number(0., 4000.)), ("wrap", Drawn::YesNo), ("clip", Drawn::YesNo), ("stretch", Drawn::YesNo),
    ]),
    ("shape.line", &[("width", Drawn::Number(4., 4000.)), ("height", Drawn::Number(4., 4000.)), ("color", Drawn::Color), ("fill", Drawn::Color), ("thickness", Drawn::Number(0.5, 60.)), ("least", ANY), ("most", ANY), ("opacity", Drawn::Number(0., 1.)), ("x", MOVED), ("y", MOVED)]),
    ("shape.path", &[("width", Drawn::Number(1., 4000.)), ("height", Drawn::Number(1., 4000.)), ("color", Drawn::Color), ("fill", Drawn::Color), ("thickness", Drawn::Number(0.5, 60.)), ("turn", Drawn::Number(-3600., 3600.)), ("spin", SPIN), ("opacity", Drawn::Number(0., 1.)), ("x", MOVED), ("y", MOVED)]),
    ("shape.icon", &[("spin", SPIN), ("size", Drawn::Number(6., 400.)), ("color", Drawn::Color), ("turn", Drawn::Number(-360., 360.)), ("x", MOVED), ("y", MOVED)]),
    ("shape.image", &[("size", Drawn::Number(6., 2000.)), ("width", Drawn::Number(6., 2000.)), ("height", Drawn::Number(6., 2000.)), ("radius", Drawn::Number(0., 1000.)), ("opacity", Drawn::Number(0., 1.)), ("x", MOVED), ("y", MOVED), ("about", Drawn::Text)]),
    ("shape.ring", &[("spin", SPIN), ("max", Drawn::Number(0., f64::MAX)), ("size", Drawn::Number(8., 2000.)), ("thickness", Drawn::Number(1., 200.)), ("color", Drawn::Color), ("ground", Drawn::Color), ("from", DEGREES), ("to", DEGREES), ("x", MOVED), ("y", MOVED), ("about", Drawn::Text)]),
    ("shape.text", &[("size", Drawn::Number(6., 400.)), ("max-width", Drawn::Number(10., 4000.)), ("weight", Drawn::Word(&["light", "normal", "medium", "semibold", "bold"])), ("color", Drawn::Color), ("font", Drawn::Word(&["sans", "mono"])), ("opacity", Drawn::Number(0., 1.)), ("x", MOVED), ("y", MOVED), ("align", Drawn::Word(&["start", "center", "end"]))]),
];

pub fn drawn(name: &str) -> Option<&'static [(&'static str, Drawn)]> {
    DRAWN.iter().find(|d| d.0 == name).map(|d| d.1)
}

/// All a shape can have in its block that isn't an element: its own, and `MOVES`.
pub fn fields(name: &str) -> Option<Vec<(&'static str, Drawn)>> {
    let carry = (name == "shape.box").then_some(("input.carry", Drawn::Text));
    drawn(name).map(|own| own.iter().chain(&MOVES).copied().chain(carry).collect())
}

/// `accent`, or `#3d9270`.
#[allow(dead_code)]
pub fn is_color(said: &str) -> bool {
    COLORS.contains(&said) || said.strip_prefix('#').is_some_and(|h| [6, 8].contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What the desktop knows and can do: `from desktop import keyboard`. A value changes by itself, as
/// one of a package's functions with `watch` does. An action is for a press alone.
#[allow(dead_code)] // (Each program uses a part.)
pub struct Desktop {
    pub name: &'static str,
    pub takes: &'static [(&'static str, Shape)],
    /// None: an action.
    pub gives: Option<fn() -> Shape>,
    /// There's not always one: no battery, nothing playing.
    pub optional: bool,
    pub says: &'static str,
    /// What a trial has in its place.
    pub example: &'static str,
    /// What a person is asked to allow, for what is theirs or changes something; "" for the rest.
    pub does: &'static str,
}

fn number() -> Shape {
    Shape::Number
}

fn yes_no() -> Shape {
    Shape::YesNo
}

fn words() -> Shape {
    Shape::Text
}

/// `optional`: its last fields that can be missing.
fn record(fields: &[(&str, Shape)], optional: usize) -> Shape {
    Shape::Record(fields.iter().enumerate().map(|(i, (name, shape))| Field { name: (*name).into(), shape: shape.clone(), optional: i + optional >= fields.len() }).collect())
}

fn notes() -> Shape {
    let buttons = list(record(&[("key", Shape::Text), ("label", Shape::Text)], 0));
    list(record(&[("id", Shape::Text), ("app", Shape::Text), ("title", Shape::Text), ("text", Shape::Text), ("urgent", Shape::YesNo), ("buttons", buttons), ("time", Shape::Time), ("icon", Shape::Image)], 2))
}

fn results() -> Shape {
    list(record(&[("id", Shape::Text), ("name", Shape::Text), ("about", Shape::Text), ("kind", Shape::Text), ("group", Shape::Text), ("symbol", Shape::Text), ("selected", Shape::YesNo), ("icon", Shape::Image)], 1))
}

const RESULTS: &str = r#"[{"id":"1","name":"Calendar","about":"Events and reminders","kind":"App","group":"Apps","symbol":"window","selected":true,"icon":"app:org.gnome.Calendar"},{"id":"2","name":"Calculator","about":"","kind":"App","group":"Apps","symbol":"window","selected":false,"icon":"app:org.gnome.Calculator"},{"id":"3","name":"Calendar 2027.pdf","about":"~/Documents","kind":"PDF","group":"Files","symbol":"file","selected":false}]"#;

/// December 2026, from Monday.
const DAYS: &str = r#"[{"id":"2026-11-30","day":30,"inside":false,"today":false,"picked":false,"events":0},{"id":"2026-12-01","day":1,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-02","day":2,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-03","day":3,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-04","day":4,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-05","day":5,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-06","day":6,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-07","day":7,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-08","day":8,"inside":true,"today":false,"picked":false,"events":1},{"id":"2026-12-09","day":9,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-10","day":10,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-11","day":11,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-12","day":12,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-13","day":13,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-14","day":14,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-15","day":15,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-16","day":16,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-17","day":17,"inside":true,"today":false,"picked":false,"events":2},{"id":"2026-12-18","day":18,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-19","day":19,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-20","day":20,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-21","day":21,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-22","day":22,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-23","day":23,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-24","day":24,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-25","day":25,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-26","day":26,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-27","day":27,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-28","day":28,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-29","day":29,"inside":true,"today":false,"picked":false,"events":0},{"id":"2026-12-30","day":30,"inside":true,"today":true,"picked":true,"events":2},{"id":"2026-12-31","day":31,"inside":true,"today":false,"picked":false,"events":0},{"id":"2027-01-01","day":1,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-02","day":2,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-03","day":3,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-04","day":4,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-05","day":5,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-06","day":6,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-07","day":7,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-08","day":8,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-09","day":9,"inside":false,"today":false,"picked":false,"events":0},{"id":"2027-01-10","day":10,"inside":false,"today":false,"picked":false,"events":0}]"#;

const NOTES: &str = r#"[{"id":"1","app":"Calendar","title":"Design review","text":"In 10 minutes","urgent":false,"buttons":[{"key":"snooze","label":"Snooze"}],"time":1798290000,"icon":"app:org.gnome.Calendar"}]"#;

fn list(of: Shape) -> Shape {
    Shape::List(Box::new(of))
}

fn devices() -> Shape {
    list(record(&[("id", Shape::Text), ("name", Shape::Text), ("symbol", Shape::Text), ("selected", Shape::YesNo)], 0))
}

const fn value(name: &'static str, gives: fn() -> Shape, says: &'static str, example: &'static str, does: &'static str) -> Desktop {
    Desktop { name, takes: &[], gives: Some(gives), optional: false, says, example, does }
}

const fn at_times(name: &'static str, gives: fn() -> Shape, says: &'static str, example: &'static str, does: &'static str) -> Desktop {
    Desktop { name, takes: &[], gives: Some(gives), optional: true, says, example, does }
}

const fn action(name: &'static str, takes: &'static [(&'static str, Shape)], says: &'static str, does: &'static str) -> Desktop {
    Desktop { name, takes, gives: None, optional: false, says, example: "", does }
}

/// A module's are beside each other.
pub const DESKTOP: &[Desktop] = &[
    value("appearance.dark", yes_no, "appearance.dark: whether the dark look is on", "false", ""),
    action("appearance.set-dark", &[("on", Shape::YesNo)], "appearance.set-dark on: the dark look, or the light with false. In a click or a switch", "Changes the dark and light look."),
    value("apps.all", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("icon", Shape::Image)], 0)), "apps.all: the installed apps, by name: id, name, icon", r#"[{"id":"org.gnome.Calendar","name":"Calendar","icon":"app:org.gnome.Calendar"},{"id":"org.gnome.Nautilus","name":"Files","icon":"app:org.gnome.Nautilus"},{"id":"firefox","name":"Firefox","icon":"app:firefox"}]"#, "Sees which apps are installed."),
    value("apps.found", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("icon", Shape::Image), ("group", Shape::Text), ("selected", Shape::YesNo)], 0)), "apps.found: what All Apps shows, in its groups, or what it finds for apps.typed: id, name, icon, group (empty when something is typed), selected", r#"[{"id":"org.gnome.Calendar","name":"Calendar","icon":"app:org.gnome.Calendar","group":"","selected":true},{"id":"org.gnome.Calculator","name":"Calculator","icon":"app:org.gnome.Calculator","group":"","selected":false},{"id":"org.gnome.Snapshot","name":"Camera","icon":"app:org.gnome.Snapshot","group":"","selected":false}]"#, ""),
    action("apps.open", &[("id", Shape::Text)], "apps.open id: opens the app, or its next window if it's open. In a click", "Opens apps."),
    value("apps.typed", words, "apps.typed: what is typed in All Apps", "ca", ""),
    value("battery.apps", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("icon", Shape::Image)], 1)), "battery.apps: the apps that use much energy, the most first: id, name, icon", r#"[{"id":"firefox","name":"Firefox","icon":"app:firefox"}]"#, "Sees which apps are open."),
    action("battery.choose-mode", &[("id", Shape::Text)], "battery.choose-mode id: turns on one of battery.modes. In a click", "Changes the power mode."),
    at_times("battery.level", number, "battery.level: the battery's charge, in percent. Missing without a battery", "82", ""),
    value("battery.modes", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("selected", Shape::YesNo)], 0)), "battery.modes: the power modes: id, name, selected. Empty when the computer has none", r#"[{"id":"power-saver","name":"Low Power","selected":false},{"id":"balanced","name":"Balanced","selected":true},{"id":"performance","name":"Performance","selected":false}]"#, ""),
    at_times("battery.status", words, "battery.status: what the battery does, as On battery, about 5 h 12 min left. Missing without a battery", "On battery, about 5 h 12 min left", ""),
    value("battery.charging", yes_no, "battery.charging: whether it is being charged", "false", ""),
    value("bluetooth.available", yes_no, "bluetooth.available: whether the computer has Bluetooth", "true", ""),
    value("bluetooth.devices", || list(record(&[("name", Shape::Text), ("connected", Shape::YesNo)], 0)), "bluetooth.devices: the paired devices: name, connected", r#"[{"name":"Headphones","connected":true},{"name":"Keyboard","connected":false}]"#, "Sees your Bluetooth devices."),
    value("bluetooth.on", yes_no, "bluetooth.on: whether Bluetooth is on", "true", ""),
    action("bluetooth.turn", &[("on", Shape::YesNo)], "bluetooth.turn on: turns Bluetooth on, or off with false. In a click or a switch", "Turns Bluetooth on and off."),
    at_times("brightness.level", number, "brightness.level: how bright the screen is, in percent. Missing when it can't be changed", "70", ""),
    action("brightness.set", &[("percent", Shape::Number)], "brightness.set percent: how bright the screen is, from 1 to 100. In a click or a slider", "Changes the brightness."),
    value("calendar.days", || list(record(&[("id", Shape::Text), ("day", Shape::Number), ("inside", Shape::YesNo), ("today", Shape::YesNo), ("picked", Shape::YesNo), ("events", Shape::Number)], 0)), "calendar.days: the six weeks shown, 42 days from the first weekday: id, day, inside (of the month), today, picked, events (how many)", DAYS, "Reads your calendar."),
    value("calendar.events", || list(record(&[("id", Shape::Text), ("title", Shape::Text), ("time", Shape::Text), ("place", Shape::Text)], 1)), "calendar.events: the picked day's events: id, title, time (09:30, or All day), place", r#"[{"id":"1","title":"Design review","time":"10:00","place":"Studio"},{"id":"2","title":"Lunch with Grace","time":"12:30"}]"#, "Reads your calendar."),
    value("calendar.month", words, "calendar.month: the month shown, as December 2026", "December 2026", ""),
    action("calendar.move", &[("months", Shape::Number)], "calendar.move months: goes that many months on, or back with a number below 0. In a click", ""),
    action("calendar.pick", &[("id", Shape::Text)], "calendar.pick id: picks a day of calendar.days, whose events are in calendar.events. In a click", ""),
    action("calendar.today", &[], "calendar.today: goes back to today. In a click", ""),
    value("calendar.weekdays", || list(Shape::Text), "calendar.weekdays: the seven weekdays' short names, from the first of the week", r#"["Mo","Tu","We","Th","Fr","Sa","Su"]"#, ""),
    action("clipboard.clear", &[], "clipboard.clear: removes all of clipboard.history. In a click", "Removes items from your clipboard history."),
    value("clipboard.history", || list(record(&[("id", Shape::Text), ("text", Shape::Text), ("selected", Shape::YesNo), ("picture", Shape::Image)], 1)), "clipboard.history: what was copied, newest first and 50 at most, or those with clipboard.typed in them: id, text (one line), selected, picture. Empty while the clipboard's panel is closed. Only for replaces clipboard", r#"[{"id":"3","text":"Design review moved to 10:30","selected":true},{"id":"2","text":"https://namios.dev","selected":false},{"id":"1","text":"12 Market Street, second floor","selected":false}]"#, "Reads your clipboard history: the text and pictures you copied. What a password manager marks as secret isn't in it."),
    action("clipboard.pick", &[("id", Shape::Text)], "clipboard.pick id: copies one of clipboard.history again, and closes the panel. In a click", ""),
    action("clipboard.remove", &[("id", Shape::Text)], "clipboard.remove id: removes one from clipboard.history. In a click", "Removes items from your clipboard history."),
    value("clipboard.typed", words, "clipboard.typed: what is typed in the clipboard's panel", "", ""),
    value("dock.apps", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("icon", Shape::Image), ("open", Shape::YesNo), ("windows", Shape::Number), ("focused", Shape::YesNo), ("pinned", Shape::YesNo)], 0)), "dock.apps: the apps pinned to the Dock, then the others that are open: id, name, icon, open, windows (how many), focused, pinned", r#"[{"id":"org.gnome.Nautilus","name":"Files","icon":"app:org.gnome.Nautilus","open":true,"windows":1,"focused":true,"pinned":true},{"id":"firefox","name":"Firefox","icon":"app:firefox","open":true,"windows":2,"focused":false,"pinned":true},{"id":"org.gnome.Calendar","name":"Calendar","icon":"app:org.gnome.Calendar","open":false,"windows":0,"focused":false,"pinned":true},{"id":"org.gnome.TextEditor","name":"Text Editor","icon":"app:org.gnome.TextEditor","open":false,"windows":0,"focused":false,"pinned":true}]"#, "Sees which apps are open."),
    action("dock.open", &[("id", Shape::Text)], "dock.open id: opens the app, or its next window if it's open. In a click", "Opens apps."),
    value("emoji.found", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("selected", Shape::YesNo)], 0)), "emoji.found: a page of the emoji, 64 at most, of the group shown or those found for emoji.typed: id (the emoji itself, for shape.text), name, selected. Empty while the emoji picker is closed", r#"[{"id":"😀","name":"Grinning Face","selected":true},{"id":"😃","name":"Grinning Face with Big Eyes","selected":false},{"id":"😄","name":"Grinning Face with Smiling Eyes","selected":false},{"id":"😊","name":"Smiling Face with Smiling Eyes","selected":false},{"id":"😍","name":"Smiling Face with Heart-Eyes","selected":false},{"id":"👍","name":"Thumbs Up","selected":false},{"id":"🎉","name":"Party Popper","selected":false},{"id":"❤️","name":"Red Heart","selected":false}]"#, ""),
    value("emoji.groups", devices, "emoji.groups: the groups of the emoji: id, name, symbol (for shape.icon), selected (the one shown)", r#"[{"id":"r","name":"Recently Used","symbol":"clock","selected":false},{"id":"s","name":"Smileys","symbol":"smile","selected":true},{"id":"n","name":"Nature","symbol":"leaf","selected":false}]"#, ""),
    action("emoji.move", &[("pages", Shape::Number)], "emoji.move pages: that many pages on, or back with a number below 0. In a click", ""),
    action("emoji.pick", &[("id", Shape::Text)], "emoji.pick id: types one of emoji.found in the app in front, and closes the picker. In a click", ""),
    action("emoji.show", &[("id", Shape::Text)], "emoji.show id: shows one of emoji.groups. In a click", ""),
    value("emoji.typed", words, "emoji.typed: what is typed in the emoji picker", "", ""),
    value("island.activities", || list(record(&[("id", Shape::Text), ("kind", Shape::Text), ("title", Shape::Text), ("detail", Shape::Text), ("symbol", Shape::Text), ("brief", Shape::YesNo), ("time", Shape::Text), ("percent", Shape::Number), ("running", Shape::YesNo), ("picture", Shape::Image)], 4)), "island.activities: what goes on now, the most important first: id, kind (airpods, bluetooth, charging, component, do-not-disturb, event, file, level, media, notification, recording, screenshot, setup or timer), title, detail, symbol (for shape.icon), brief (it leaves by itself after a few seconds), and at times time (as 4:32), percent, running, picture. Empty with nothing going on", r#"[{"id":"timer","kind":"timer","title":"Timer","detail":"","symbol":"clock","brief":false,"time":"4:32","percent":46,"running":true},{"id":"media","kind":"media","title":"Clair de lune","detail":"Claude Debussy","symbol":"music","brief":false,"running":true}]"#, "Sees what the Island shows: what is playing, timers, recordings, notifications and the next event."),
    action("island.press", &[("id", Shape::Text)], "island.press id: does what a press on it does in namiOS's Island: stops a recording, and opens the others. In a click", ""),
    value("keyboard.layout", words, "keyboard.layout: the keyboard layout in use, as DK. Empty when there is only one", "DK", ""),
    action("keyboard.next-layout", &[], "keyboard.next-layout: the next keyboard layout. In a click", "Changes the keyboard layout."),
    at_times("level.now", || record(&[("kind", Shape::Text), ("name", Shape::Text), ("percent", Shape::Number), ("muted", Shape::YesNo), ("symbol", Shape::Text)], 0), "level.now: what a volume or brightness key just changed: kind (volume, brightness or keyboard), name (of the output or the display), percent, muted, symbol (for shape.icon). Missing 1.5 seconds after the last press", r#"{"kind":"volume","name":"Speakers","percent":60,"muted":false,"symbol":"volume-2"}"#, ""),
    at_times("media.now", || record(&[("title", Shape::Text), ("app", Shape::Text), ("playing", Shape::YesNo), ("artist", Shape::Text), ("art", Shape::Image)], 2), "media.now: what plays, or is paused: title, app, playing, artist, art. Missing with nothing to play", r#"{"title":"Clair de lune","app":"Music","playing":true,"artist":"Claude Debussy"}"#, "Sees what is playing."),
    action("media.next", &[], "media.next: the next track. In a click", "Controls what is playing."),
    action("media.previous", &[], "media.previous: the track before. In a click", "Controls what is playing."),
    action("media.toggle", &[], "media.toggle: plays or pauses. In a click", "Controls what is playing."),
    value("memory.history", || list(number()), "memory.history: the memory in use in the last minute, in percent, a number for each second", "[31,38,45,52,36,43,50,34,41,48,32,39,46,53,37,44,51,35,42,49,33,40,47,31,38,45,52,36,43,50,34,41,48,32,39,64,71,55,62,69,53,60,67,51,40,47,31,38,45,52,36,43,50,34,41,48,32,39,46,53]", ""),
    value("memory.now", number, "memory.now: the memory in use, in percent", "42", ""),
    action("memory.show", &[], "memory.show: namiOS's memory panel. In a click", ""),
    value("network.kind", words, "network.kind: wired, wireless, or empty when offline", "wireless", ""),
    value("notifications.all", notes, "notifications.all: the notifications, newest first: id, app, title, text, urgent, buttons (key, label), time, icon", NOTES, "Reads your notifications."),
    action("notifications.choose-mode", &[("id", Shape::Text)], "notifications.choose-mode id: turns on one of notifications.modes, or Do Not Disturb off if that one is on. In a click", "Turns Do Not Disturb on and off."),
    value("notifications.modes", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("until", Shape::Text), ("selected", Shape::YesNo)], 0)), "notifications.modes: how long Do Not Disturb can be on, and Sleep, which makes the screen warmer too: id, name, until (as Until 19:00), selected", r#"[{"id":"on","name":"Do Not Disturb","until":"Until turned off","selected":true},{"id":"hour","name":"For 1 hour","until":"Until 10:41","selected":false},{"id":"evening","name":"Until this evening","until":"Until 19:00","selected":false},{"id":"tomorrow","name":"Until tomorrow morning","until":"Until tomorrow 08:00","selected":false},{"id":"sleep","name":"Sleep","until":"Until tomorrow 07:00","selected":false}]"#, ""),
    value("notifications.silent", yes_no, "notifications.silent: whether Do Not Disturb is on", "false", ""),
    action("notifications.silence", &[("on", Shape::YesNo)], "notifications.silence on: turns Do Not Disturb on, or off with false. In a click or a switch", "Turns Do Not Disturb on and off."),
    action("notifications.clear", &[], "notifications.clear: removes them all. In a click", "Removes notifications."),
    action("notifications.dismiss", &[("id", Shape::Text)], "notifications.dismiss id: removes one. In a click", "Removes notifications."),
    value("notifications.new", notes, "notifications.new: those shown as they arrive, newest first and 4 at most, as in notifications.all. One leaves after the time set in Settings, and stays in the list", NOTES, "Reads your notifications."),
    action("notifications.open", &[("id", Shape::Text)], "notifications.open id: what a press on it does: its app shows it. In a click", "Opens apps."),
    action("notifications.press", &[("id", Shape::Text), ("button", Shape::Text)], "notifications.press id button: presses one of its buttons, by its key. In a click", "Presses the buttons of notifications."),
    value("processor.history", || list(number()), "processor.history: the processor in use in the last minute, in percent, a number for each second", "[13,20,27,34,18,25,32,16,23,30,14,21,28,35,19,26,33,17,24,31,15,22,29,13,20,27,34,18,25,32,16,23,30,14,21,46,53,37,44,51,35,42,49,33,22,29,13,20,27,34,18,25,32,16,23,30,14,21,28,35]", ""),
    value("processor.now", number, "processor.now: the processor in use, in percent", "12", ""),
    action("processor.show", &[], "processor.show: namiOS's processor panel. In a click", ""),
    action("search.open", &[("id", Shape::Text)], "search.open id: what Return does with a result: opens it. In a click", "Opens what Search finds."),
    value("search.results", results, "search.results: what Search finds for search.text, best first in each group: id, name, about, kind, group, symbol (for shape.icon), selected, icon (an app's). Empty while Search is closed", RESULTS, "Reads what Search finds: apps, files and window titles."),
    value("search.text", words, "search.text: what is typed in Search", "cal", "Reads what you type in Search."),
    action("session.choose", &[("id", Shape::Text)], "session.choose id: does one of session.choices. namiOS asks first for the ones with asks. In a click", "Locks the screen and puts the computer to sleep. Restarts, shuts down and logs out after you confirm."),
    value("session.choices", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("symbol", Shape::Text), ("asks", Shape::YesNo)], 0)), "session.choices: what the power menu has: id (sleep, restart, earlier, shut-down, lock or log-out), name, symbol (for shape.icon), asks (namiOS asks before it does it)", r#"[{"id":"sleep","name":"Sleep","symbol":"moon","asks":false},{"id":"restart","name":"Restart","symbol":"restart","asks":true},{"id":"shut-down","name":"Shut Down","symbol":"power","asks":true},{"id":"lock","name":"Lock Screen","symbol":"lock","asks":false},{"id":"log-out","name":"Log Out Ada Lovelace","symbol":"log-out","asks":true}]"#, ""),
    action("session.lock", &[], "session.lock: locks the screen. In a click", "Locks the screen."),
    action("session.show", &[], "session.show: namiOS's panel to sleep, restart, shut down or log out. In a click", ""),
    action("session.sleep", &[], "session.sleep: puts the computer to sleep. In a click", "Puts the computer to sleep."),
    action("settings.show", &[("page", Shape::Text)], "settings.show page: opens a page of Settings: network, sound, notifications, power, bluetooth, keyboard or appearance. In a click", ""),
    value("shortcuts.all", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("group", Shape::Text), ("keys", list(Shape::Text)), ("combo", Shape::Text), ("selected", Shape::YesNo)], 0)), "shortcuts.all: the keyboard shortcuts, or those found for shortcuts.typed: id, name, group, keys (a list, for a cap each), combo (the same as Super+Q), selected. Those of a group are beside each other. Empty while the shortcut list is closed", r#"[{"id":"1","name":"Close the window","group":"Windows","keys":["Super","Q"],"combo":"Super+Q","selected":true},{"id":"2","name":"Switch between windows","group":"Windows","keys":["Super","Tab"],"combo":"Super+Tab","selected":false},{"id":"3","name":"Open Search","group":"Apps","keys":["Super","Space"],"combo":"Super+Space","selected":false},{"id":"4","name":"Take a screenshot","group":"Screenshots","keys":["Super","Shift","4"],"combo":"Super+Shift+4","selected":false}]"#, ""),
    action("shortcuts.run", &[("id", Shape::Text)], "shortcuts.run id: does what one of shortcuts.all does, and closes the list. In a click", "Does what a keyboard shortcut of namiOS does."),
    value("shortcuts.typed", words, "shortcuts.typed: what is typed in the shortcut list", "", ""),
    action("sound.choose", &[("id", Shape::Text)], "sound.choose id: uses one of sound.outputs or sound.inputs. In a click", "Changes where sound is played and which microphone is used."),
    value("sound.inputs", devices, "sound.inputs: the microphones: id, name, symbol (for shape.icon), selected", r#"[{"id":"52","name":"Built-in Microphone","symbol":"mic","selected":true}]"#, ""),
    at_times("sound.level", number, "sound.level: the volume, in percent. Missing without a sound device", "45", ""),
    value("sound.outputs", devices, "sound.outputs: where sound can be played: id, name, symbol (for shape.icon), selected", r#"[{"id":"47","name":"Speakers","symbol":"speaker","selected":true},{"id":"61","name":"Headphones","symbol":"headphones","selected":false},{"id":"70","name":"Studio Display","symbol":"speaker","selected":false}]"#, ""),
    value("sound.muted", yes_no, "sound.muted: whether the sound is off", "false", ""),
    action("sound.mute", &[("on", Shape::YesNo)], "sound.mute on: turns the sound off, or on with false. In a click or a switch", "Changes the volume."),
    action("sound.set", &[("percent", Shape::Number)], "sound.set percent: the volume, from 0 to 100. In a click or a slider", "Changes the volume."),
    value("switcher.apps", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("icon", Shape::Image), ("windows", Shape::Number), ("minimized", Shape::YesNo), ("selected", Shape::YesNo)], 0)), "switcher.apps: the open apps while the window switcher is shown, last used first: id, name, icon, windows (how many), minimized (all of them), selected", r#"[{"id":"org.gnome.Nautilus","name":"Files","icon":"app:org.gnome.Nautilus","windows":2,"minimized":false,"selected":true},{"id":"firefox","name":"Firefox","icon":"app:firefox","windows":1,"minimized":false,"selected":false}]"#, ""),
    action("switcher.open", &[("id", Shape::Text)], "switcher.open id: goes to that app or window, and closes the switcher. In a click", ""),
    value("switcher.windows", || list(record(&[("id", Shape::Text), ("title", Shape::Text), ("minimized", Shape::YesNo), ("selected", Shape::YesNo)], 0)), "switcher.windows: the windows of the selected app: id, title, minimized, selected", r#"[{"id":"1","title":"Documents","minimized":false,"selected":true},{"id":"2","title":"Downloads","minimized":false,"selected":false}]"#, "Reads the titles of open windows."),
    action("timer.add", &[("minutes", Shape::Number)], "timer.add minutes: gives the timer that many more minutes. In a click", ""),
    at_times("timer.now", || record(&[("left", Shape::Number), ("length", Shape::Number), ("time", Shape::Text), ("paused", Shape::YesNo)], 0), "timer.now: the timer that runs: left and length in seconds, time (what is left, as 4:32), paused. Missing without one", r#"{"left":272,"length":600,"time":"4:32","paused":false}"#, ""),
    action("timer.pause", &[("on", Shape::YesNo)], "timer.pause on: stops the timer for now, or goes on with false. In a click or a switch", ""),
    action("timer.start", &[("minutes", Shape::Number)], "timer.start minutes: starts a timer, in place of one that runs. In a click", ""),
    action("timer.stop", &[], "timer.stop: ends the timer. In a click", ""),
    at_times("wifi.network", words, "wifi.network: the Wi-Fi network it's on. Missing without one", "Home", "Sees the name of your Wi-Fi network."),
    value("wifi.available", yes_no, "wifi.available: whether the computer has Wi-Fi", "true", ""),
    action("wifi.join", &[("id", Shape::Text)], "wifi.join id: joins one of wifi.networks, or leaves it if it's connected. namiOS asks for the password of a new one. In a click", "Joins and leaves Wi-Fi networks."),
    value("wifi.networks", || list(record(&[("id", Shape::Text), ("name", Shape::Text), ("strength", Shape::Number), ("secured", Shape::YesNo), ("connected", Shape::YesNo), ("joining", Shape::YesNo), ("trouble", Shape::Text)], 1)), "wifi.networks: the Wi-Fi networks in reach, the one in use first, then the strongest: id, name, strength (in percent), secured, connected, joining, and at times trouble (why it couldn't be joined). Empty with Wi-Fi off", r#"[{"id":"Home","name":"Home","strength":88,"secured":true,"connected":true,"joining":false},{"id":"Studio","name":"Studio","strength":71,"secured":true,"connected":false,"joining":false},{"id":"Library","name":"Library","strength":40,"secured":false,"connected":false,"joining":false}]"#, "Sees the Wi-Fi networks around you."),
    value("wifi.on", yes_no, "wifi.on: whether Wi-Fi is on", "true", ""),
    action("wifi.show", &[], "wifi.show: namiOS's panel with the networks. In a click", ""),
    action("wifi.turn", &[("on", Shape::YesNo)], "wifi.turn on: turns Wi-Fi on, or off with false. In a click or a switch", "Turns Wi-Fi on and off."),
    value("windows.all", || list(record(&[("id", Shape::Text), ("app", Shape::Text), ("title", Shape::Text), ("icon", Shape::Image), ("focused", Shape::YesNo), ("minimized", Shape::YesNo), ("workspace", Shape::Text)], 1)), "windows.all: the open windows, last used first: id, app (its name), title, icon, focused, minimized, workspace (its id)", r#"[{"id":"1","app":"Files","title":"Documents","icon":"app:nami-files","focused":true,"minimized":false,"workspace":"1"},{"id":"2","app":"Firefox","title":"namiOS","icon":"app:firefox","focused":false,"minimized":false,"workspace":"1"}]"#, "Reads the titles of open windows."),
    value("windows.previews", || list(record(&[("id", Shape::Text), ("app", Shape::Text), ("title", Shape::Text), ("icon", Shape::Image), ("focused", Shape::YesNo), ("minimized", Shape::YesNo), ("workspace", Shape::Text), ("picture", Shape::Image), ("ratio", Shape::Number)], 1)), "windows.previews: windows.all with a live picture of each window: picture, and ratio (its width by its height). While they're shown, the window in use is drawn again each second and the others each 5", r#"[{"id":"1","app":"Files","title":"Documents","icon":"app:nami-files","focused":true,"minimized":false,"workspace":"1","picture":"window:1:1","ratio":1.6},{"id":"2","app":"Firefox","title":"namiOS","icon":"app:firefox","focused":false,"minimized":false,"workspace":"1","picture":"window:2:1","ratio":1.6}]"#, "Sees what your windows show."),
    action("windows.close", &[("id", Shape::Text)], "windows.close id: closes it, as its close button does. In a click", "Closes windows."),
    action("windows.minimize", &[("id", Shape::Text)], "windows.minimize id: minimizes it; windows.focus brings it back. In a click", ""),
    action("windows.move", &[("id", Shape::Text), ("workspace", Shape::Text)], "windows.move id workspace: moves it to the workspace with that id. In a click", ""),
    action("windows.focus", &[("id", Shape::Text)], "windows.focus id: brings it to the front. In a click", ""),
    value("workspaces.all", || list(record(&[("id", Shape::Text), ("number", Shape::Number), ("shown", Shape::YesNo), ("screen", Shape::Text)], 0)), "workspaces.all: the workspaces: id, number, shown, screen", r#"[{"id":"1","number":1,"shown":true,"screen":"eDP-1"},{"id":"2","number":2,"shown":false,"screen":"eDP-1"}]"#, ""),
    action("workspaces.show", &[("id", Shape::Text)], "workspaces.show id: goes to it. In a click", ""),
];

pub fn desktop_function(name: &str) -> Option<&'static Desktop> {
    DESKTOP.iter().find(|d| d.name == name)
}

/// Where a module of `STD` is imported from: `std` only computes, `net` asks other computers, and
/// what does something on this one is `desktop`'s.
fn home(module: &str) -> &'static str {
    match module {
        "fetch" => "net",
        "answer" | "clipboard" | "link" | "notifications" => "desktop",
        _ => "std",
    }
}

/// The modules of `std`, `net`, `ui` or `desktop`.
pub fn modules(from: &str) -> Vec<&'static str> {
    let module = |name: &'static str| name.split_once('.').map(|n| n.0);
    let mut all: Vec<&str> = match from {
        "ui" => PLACED.iter().filter_map(|l| module(l.0)).chain(["motion", "input"]).collect(),
        _ => STD.iter().filter_map(|s| module(s.name)).filter(|m| home(m) == from).collect(),
    };
    if from == "desktop" {
        all.extend(DESKTOP.iter().filter_map(|d| module(d.name)));
    }
    all.sort_unstable();
    all.dedup();
    all
}

/// What `std` had until 0.52, still read there.
pub const ONCE_IN_STD: [&str; 2] = ["fetch", "notify"];

/// A function's name now, of one it had until 0.52.
pub fn renamed(name: &str) -> &str {
    match name {
        "list.get" => "map.get",
        "notify.send" => "notifications.send",
        "time.count-minutes" => "time.in-minutes",
        _ => name,
    }
}

pub fn std_function(name: &str) -> Option<&'static Std> {
    STD.iter().find(|s| s.name == name)
}

/// The files of the pictures in a view, by the names it has for them; None for one whose name isn't
/// written in it.
#[allow(dead_code)]
pub fn pictures(items: &[Item], out: &mut Vec<Option<String>>) {
    for i in items {
        match i {
            Item::Is(c) if ["image.show", "shape.image"].contains(&c.kind.as_str()) => match c.title.as_ref() {
                Some(Expr::Text(p)) => match p.as_slice() {
                    [Part::Text(t)] => out.push(Some(t.clone())),
                    _ => out.push(None),
                },
                _ => out.push(None),
            },
            Item::Is(c) => pictures(&c.items, out),
            Item::If { then, other, .. } => {
                pictures(then, out);
                pictures(other, out);
            }
            Item::For { items, .. } => pictures(items, out),
        }
    }
}

/// A step of a path, each point as x and y from the box's top left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drawing {
    Move([f64; 2]),
    Line([f64; 2]),
    /// By way of one point, or of two.
    Quad([f64; 2], [f64; 2]),
    Cubic([f64; 2], [f64; 2], [f64; 2]),
    Arc { radii: [f64; 2], turned: f64, large: bool, sweep: bool, to: [f64; 2] },
    Close,
}

/// A path as SVG writes it (`M 0 20 L 40 0`), 2,000 steps at most.
pub fn path_of(text: &str) -> Result<Vec<Drawing>, String> {
    let mut words: Vec<String> = Vec::new();
    for c in text.chars() {
        let last = words.last_mut().filter(|w| w.bytes().all(|b| !b.is_ascii_alphabetic() || b == b'e') && !w.is_empty());
        match (c, last) {
            ('e', Some(w)) => w.push(c),
            (c, _) if c.is_ascii_alphabetic() => words.extend([c.to_string(), String::new()]),
            (c, _) if c.is_whitespace() || c == ',' => words.push(String::new()),
            ('-' | '+', Some(w)) if !w.ends_with('e') => words.push(c.to_string()),
            ('.', Some(w)) if w.contains('.') => words.push(c.to_string()),
            ('0'..='9' | '.' | '-' | '+', Some(w)) => w.push(c),
            ('0'..='9' | '.' | '-' | '+', None) => words.push(c.to_string()),
            (c, _) => return Err(format!("{c:?} isn't part of a path")),
        }
    }
    words.retain(|w| !w.is_empty());
    let (mut out, mut i): (Vec<Drawing>, usize) = (Vec::new(), 0);
    let (mut at, mut start, mut bend, mut step) = ([0.; 2], [0.; 2], None::<[f64; 2]>, ' ');
    while i < words.len() {
        match words[i].chars().next().filter(char::is_ascii_alphabetic) {
            Some(c) => (step, i) = (c, i + 1),
            None if matches!(step, ' ' | 'Z' | 'z') => return Err("it begins with a letter: M 0 0".into()),
            // (More numbers after a move are lines.)
            None => step = match step { 'M' => 'L', 'm' => 'l', s => s },
        }
        if out.is_empty() && !matches!(step, 'M' | 'm') {
            return Err("it begins with where to start: M 0 0".into());
        }
        let takes = match step.to_ascii_uppercase() { 'M' | 'L' | 'T' => 2, 'H' | 'V' => 1, 'Q' | 'S' => 4, 'C' => 6, 'A' => 7, 'Z' => 0, _ => return Err(format!("{step} isn't a step of a path. There are M, L, H, V, C, S, Q, T, A and Z.")) };
        let n: Vec<f64> = words.iter().skip(i).take(takes).map_while(|w| w.parse().ok().filter(|n: &f64| n.is_finite())).collect();
        if n.len() < takes {
            return Err(format!("{step} takes {takes} numbers, and here it has {}", n.len()));
        }
        i += takes;
        let from = if step.is_ascii_lowercase() { at } else { [0.; 2] };
        let p = |k: usize| [n[k] + from[0], n[k + 1] + from[1]];
        let mirrored = |b: Option<[f64; 2]>| b.map_or(at, |b| [2. * at[0] - b[0], 2. * at[1] - b[1]]);
        let was = out.last().copied();
        let (one, to, bent) = match step.to_ascii_uppercase() {
            'M' => {
                start = p(0);
                (Drawing::Move(p(0)), p(0), None)
            }
            'L' => (Drawing::Line(p(0)), p(0), None),
            'H' => { let to = [n[0] + from[0], at[1]]; (Drawing::Line(to), to, None) }
            'V' => { let to = [at[0], n[0] + from[1]]; (Drawing::Line(to), to, None) }
            'Q' => (Drawing::Quad(p(0), p(2)), p(2), Some(p(0))),
            'T' => { let by = mirrored(bend.filter(|_| matches!(was, Some(Drawing::Quad(..))))); (Drawing::Quad(by, p(0)), p(0), Some(by)) }
            'C' => (Drawing::Cubic(p(0), p(2), p(4)), p(4), Some(p(2))),
            'S' => { let by = mirrored(bend.filter(|_| matches!(was, Some(Drawing::Cubic(..))))); (Drawing::Cubic(by, p(0), p(2)), p(2), Some(p(0))) }
            'A' => (Drawing::Arc { radii: [n[0].abs(), n[1].abs()], turned: n[2], large: n[3] != 0., sweep: n[4] != 0., to: p(5) }, p(5), None),
            _ => (Drawing::Close, start, None),
        };
        out.push(one);
        (at, bend) = (to, bent);
        if out.len() > 2000 {
            return Err("a path has 2,000 steps at most".into());
        }
    }
    if out.is_empty() { Err("it has nothing in it: M 0 0 L 10 10".into()) } else { Ok(out) }
}
