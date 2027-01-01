//! `on macos { ... }`: the lines of a file that are for some computers. A condition is a fact that
//! doesn't change: the system, the processor, the computer's name. What's in the block is added to
//! the block it's in; it never takes away or replaces. So a file is one value for each kind of
//! computer, all of them known without being on one, and every one is checked wherever the file is.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::RwLock;

use super::*;

const SYSTEMS: [&str; 2] = ["linux", "macos"];
const PROCESSORS: [&str; 2] = ["x86", "arm"];
/// The blocks that can have an `on` block.
const IN: [&str; 5] = ["system", "user", "project", "package", "setup"];

/// What a condition can ask of a computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub system: &'static str,
    pub processor: &'static str,
    /// Its name, when it isn't to be looked up.
    pub host: Option<String>,
}

static INSTEAD: RwLock<Option<Facts>> = RwLock::new(None);
static HOST: std::sync::OnceLock<fn() -> Option<String>> = std::sync::OnceLock::new();

thread_local! {
    static WITHIN: RefCell<Vec<Facts>> = const { RefCell::new(Vec::new()) };
}

/// How this computer's name is found, said once. (Until then, as Linux's kernel has it.)
#[allow(dead_code)] // (nami's apps leave it.)
pub fn host_is(name: fn() -> Option<String>) {
    let _ = HOST.set(name);
}

fn this_host() -> Option<String> {
    match HOST.get() {
        Some(f) => f(),
        None => std::fs::read_to_string("/proc/sys/kernel/hostname").ok().map(|h| h.trim().to_string()),
    }
}

#[allow(dead_code)] // (nami's commands.)
impl Facts {
    /// The computer files are read for: this one, unless another was named.
    pub fn now() -> Facts {
        if let Some(f) = WITHIN.with(|w| w.borrow().last().cloned()) {
            return f;
        }
        INSTEAD.read().ok().and_then(|f| f.clone()).unwrap_or_else(Facts::here)
    }

    pub fn here() -> Facts {
        Facts { system: if cfg!(target_os = "macos") { "macos" } else { "linux" }, processor: if cfg!(target_arch = "aarch64") { "arm" } else { "x86" }, host: None }
    }

    /// `macos-arm`, as `--for` takes it.
    pub fn of(name: &str) -> Option<Facts> {
        let (s, p) = name.split_once('-')?;
        Some(Facts { system: SYSTEMS.into_iter().find(|x| *x == s)?, processor: PROCESSORS.into_iter().find(|x| *x == p)?, host: None })
    }

    /// Files are read for this one in all of nami from here on (`--for`, and making another's system).
    pub fn everywhere(self) {
        if let Ok(mut f) = INSTEAD.write() {
            *f = Some(self);
        }
    }

    /// `f`, with files read for this one, on this thread.
    pub fn within<T>(self, f: impl FnOnce() -> T) -> T {
        struct Out;
        impl Drop for Out {
            fn drop(&mut self) {
                WITHIN.with(|w| w.borrow_mut().pop());
            }
        }
        WITHIN.with(|w| w.borrow_mut().push(self));
        let _out = Out;
        f()
    }

    /// Whether it's the same kind of computer: packages for one are for the other.
    pub fn same_kind(&self, other: &Facts) -> bool {
        (self.system, self.processor) == (other.system, other.processor)
    }

    pub fn is_named(&self, name: &str) -> bool {
        match &self.host {
            Some(h) => h == name,
            None => this_host().as_deref() == Some(name),
        }
    }
}

impl std::fmt::Display for Facts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.system, self.processor)?;
        match self.host.as_deref().filter(|h| !h.is_empty()) {
            Some(h) => write!(f, ", host {h}"),
            None => Ok(()),
        }
    }
}

/// The names `--for` takes.
#[allow(dead_code)]
pub fn kinds_of_computer() -> Vec<String> {
    SYSTEMS.iter().flat_map(|s| PROCESSORS.iter().map(move |p| format!("{s}-{p}"))).collect()
}

/// A condition: a system, a processor, both, or a name.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct On {
    system: Option<&'static str>,
    processor: Option<&'static str>,
    host: Option<String>,
}

impl On {
    pub(super) fn holds(&self, f: &Facts) -> bool {
        self.system.is_none_or(|s| s == f.system) && self.processor.is_none_or(|p| p == f.processor) && self.host.as_deref().is_none_or(|h| f.is_named(h))
    }
}

impl std::fmt::Display for On {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let host = self.host.as_deref().map(|h| format!("host {}", edit::name(h)));
        write!(f, "on {}", [self.system, self.processor, host.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "))
    }
}

/// One `on` block: its lines, and where in the text it is.
pub(super) struct Branch {
    pub on: On,
    pub rows: Vec<Row>,
    pub line: usize,
    pub end: usize,
    /// The names it has by an import.
    pub uses: HashSet<String>,
    /// Where on `line` it starts, past its `{`, its `}`, and past that.
    from: usize,
    open: usize,
    close: (usize, usize),
}

const VALID: &str = "A condition is macos or linux, a processor (arm or x86) after it or alone, or host and the computer's name: on macos, on linux arm, on arm, on host laptop.";

fn condition(line: usize, words: &[Node]) -> Result<On, Mistake> {
    let none = On { system: None, processor: None, host: None };
    let said: Vec<&str> = words.iter().map(|w| text(w).unwrap_or_default()).collect();
    let system = |w: &str| SYSTEMS.into_iter().find(|s| *s == w);
    let processor = |w: &str| PROCESSORS.into_iter().find(|p| *p == w);
    match said.as_slice() {
        [] => Err(hinted(line, "on needs a condition", VALID)),
        ["host"] => Err(hinted(line, "on host needs the computer's name", VALID)),
        ["host", name] if !name.is_empty() => Ok(On { host: Some(name.to_string()), ..none }),
        ["host", ..] => Err(hinted(line, "on host takes one name", VALID)),
        [w] if system(w).is_some() => Ok(On { system: system(w), ..none }),
        [w] if processor(w).is_some() => Ok(On { processor: processor(w), ..none }),
        [s, p] if system(s).is_some() && processor(p).is_some() => Ok(On { system: system(s), processor: processor(p), ..none }),
        [p, s] if system(s).is_some() && processor(p).is_some() => Err(hinted(line, format!("on {p} {s}: the system goes first"), format!("Write on {s} {p}."))),
        all => {
            let bad = all.iter().find(|w| system(w).is_none() && processor(w).is_none()).unwrap_or(&all[all.len() - 1]);
            let meant = match bad.to_lowercase().as_str() {
                "mac" | "darwin" | "osx" | "macosx" => Some("macos"),
                "gnu/linux" | "namios" => Some("linux"),
                "aarch64" | "arm64" | "silicon" => Some("arm"),
                "x86_64" | "x86-64" | "amd64" | "x64" | "intel" => Some("x86"),
                _ => None,
            };
            let hint = meant.map_or(VALID.to_string(), |m| format!("Write {m}. {VALID}"));
            Err(hinted(line, format!("{bad} isn't a condition of on"), hint))
        }
    }
}

impl Reader {
    /// The `on` block whose `on` was just read, at `from` on its line.
    pub(super) fn on(&mut self, line: usize, from: usize) -> Result<Branch, Mistake> {
        let mut words = Vec::new();
        while matches!(self.peek(), Token::Word(_) | Token::Text(_)) {
            words.push(self.value()?);
        }
        let on = condition(line, &words)?;
        if *self.peek() != Token::Mark('{') {
            return Err(hinted(line, format!("{on} needs a {{ on its line"), "What's for those computers goes in { }."));
        }
        let open = self.here().to;
        self.at += 1;
        let rows = self.rows(line)?;
        let last = &self.tokens[self.at - 1];
        let (end, close) = (last.end, (last.from, last.to));
        if let Some(r) = rows.iter().find(|r| matches!(&r.name, Node::Word(w) if w == "on")) {
            return Err(hinted(r.line, "on can't be in another on", "Write the whole condition in one, on linux arm, or two blocks beside each other."));
        }
        if !matches!(self.peek(), Token::End | Token::Eof | Token::Mark('}')) {
            return Err(mistake(end, "one thing to a line"));
        }
        Ok(Branch { on, rows, line, end, uses: HashSet::new(), from, open, close })
    }
}

/// Where a source has nothing for a system: `(source, system, processor)`.
const NOT_THERE: [(&str, Option<&str>, Option<&str>, &str); 5] = [
    ("appstore", Some("linux"), None, "the App Store's apps are for macOS"),
    ("flathub", Some("macos"), None, "Flathub's apps are for Linux"),
    ("bundle", Some("macos"), None, "bundles are for Linux"),
    ("aur", Some("macos"), None, "the AUR's packages are for x86 Linux"),
    ("aur", None, Some("arm"), "the AUR's packages are for x86 Linux"),
];

/// Why `source` has nothing for the computer `f`. None: it can have.
#[allow(dead_code)]
pub fn not_there(source: &str, f: &Facts) -> Option<&'static str> {
    NOT_THERE.iter().find(|(s, system, processor, _)| *s == source && (*system == Some(f.system) || *processor == Some(f.processor))).map(|(.., why)| *why)
}

/// A package in the block from a source that has none for those computers.
fn from_elsewhere(on: &On, rows: &[Row]) -> Result<(), Mistake> {
    let wrong = |name: &str, line: usize| -> Result<(), Mistake> {
        let Some((source, _)) = name.split_once(':') else { return Ok(()) };
        match NOT_THERE.iter().find(|(s, system, processor, _)| *s == source && (system.is_some() && *system == on.system || processor.is_some() && *processor == on.processor)) {
            Some((.., why)) => Err(hinted(line, format!("{name} can't be in {on}: {why}"), "Take it out, or put it in a block for the computers it's for.")),
            None => Ok(()),
        }
    };
    for r in rows {
        let listed = text(&r.name).is_some_and(|k| PACKAGES.contains(&k));
        match r.values.as_slice() {
            [Node::Rows(of)] => {
                if listed {
                    of.iter().try_for_each(|m| wrong(text(&m.name).unwrap_or_default(), m.line))?;
                }
                from_elsewhere(on, of)?;
            }
            [v] if listed => wrong(text(v).unwrap_or_default(), r.line)?,
            _ => {}
        }
    }
    Ok(())
}

/// Two lines that can't both be: what they give, and where.
struct Clash {
    what: String,
    why: Option<String>,
    lines: (usize, usize),
}

fn clash(what: &str, a: &Row, b: &Row) -> Clash {
    Clash { what: what.to_string(), why: None, lines: (a.line.min(b.line), a.line.max(b.line)) }
}

/// `from`'s settings added to `into`'s, both the block at `path`.
fn add(kind: &str, path: &[&str], into: &mut Vec<Row>, from: &[Row]) -> Result<(), Clash> {
    // (A package's tests are by their titles.)
    let test = |r: &Row| (kind == "package" && path.is_empty() && text(&r.name) == Some("test")).then(|| r.values.first().and_then(text).unwrap_or_default().to_string());
    for r in from {
        let k = text(&r.name).unwrap_or_default();
        let Some(had) = into.iter_mut().find(|h| text(&h.name) == Some(k) && test(h) == test(r)) else {
            into.push(r.clone());
            continue;
        };
        if let Some(title) = test(r) {
            let is = |r: &Row| r.values.get(1).and_then(|b| super::a_test(&title, b, r.line).ok());
            if is(had) != is(r) {
                return Err(clash(&title, had, r));
            }
            continue;
        }
        let is = |r: &Row| r.values.first().and_then(|v| if path.is_empty() { word(kind, k, v, r.line) } else { under(path, k, v, r.line) }.ok());
        let inner: Vec<&str> = path.iter().copied().chain([k]).collect();
        let blocks = matches!((had.values.as_slice(), r.values.as_slice()), ([Node::Rows(_)], [Node::Rows(_)]));
        let set = holds_set(path, k) || path.is_empty() && k == "desktop" && blocks;
        if set {
            // (A person's one key, `ssh-key "..."`, is a set of one.)
            let all = |r: &Row| match r.values.as_slice() {
                [Node::Rows(of)] => of.clone(),
                [v] => vec![Row { name: v.clone(), values: Vec::new(), line: r.line, end: r.end, name_to: 0, value_from: 0, of_desktop: None }],
                _ => Vec::new(),
            };
            if is(had) == is(r) {
                continue;
            }
            let mut both = all(had);
            all(r).iter().try_for_each(|m| join(&inner, &mut both, m))?;
            had.values = vec![Node::Rows(both)];
        } else if blocks {
            if let ([Node::Rows(a)], [Node::Rows(b)]) = (had.values.as_mut_slice(), r.values.as_slice()) {
                add("", &inner, a, b)?;
            }
        } else if is(had).is_none() || is(had) != is(r) {
            return Err(clash(k, had, r));
        }
    }
    Ok(())
}

/// One more in the set at `path`. A name alone is the same as one with an empty block, and
/// `nodejs 22` as `nodejs { version 22 }`.
fn join(path: &[&str], into: &mut Vec<Row>, m: &Row) -> Result<(), Clash> {
    let name = text(&m.name).unwrap_or_default();
    let versions = matches!(path.last(), Some(&("packages" | "with")));
    let program = |n: &str| n.strip_prefix("nixpkgs:").or(n.strip_prefix("nami:")).unwrap_or(n).to_string();
    // (nixpkgs' program with the setup nami has for it, and without.)
    if let Some(had) = into.iter().find(|h| path == ["packages"] && text(&h.name) != Some(name) && text(&h.name).is_some_and(|h| program(h) == program(name) && is_set_up(&program(name)))) {
        return Err(Clash { why: Some("one with its setup and one without".into()), ..clash(&program(name), had, m) });
    }
    let Some(had) = into.iter_mut().find(|h| text(&h.name) == Some(name)) else {
        into.push(m.clone());
        return Ok(());
    };
    let at = |r: &Row, v: &Node| Row { name: Node::Word("version".into()), values: vec![v.clone()], line: r.line, end: r.end, name_to: 0, value_from: 0, of_desktop: None };
    let inner: Vec<&str> = path.iter().copied().chain([name]).collect();
    let (h, w) = (had.values.first().cloned(), m.values.first().cloned());
    match (h, w) {
        (None, None) => {}
        (None, Some(v)) if versions || matches!(v, Node::Rows(_)) => had.values = vec![v],
        (Some(v), None) if versions || matches!(v, Node::Rows(_)) => {}
        (Some(Node::Rows(mut a)), Some(Node::Rows(b))) => {
            add("", &inner, &mut a, &b)?;
            had.values = vec![Node::Rows(a)];
        }
        (Some(Node::Rows(mut a)), Some(v)) if versions => {
            add("", &inner, &mut a, &[at(m, &v)])?;
            had.values = vec![Node::Rows(a)];
        }
        (Some(v), Some(Node::Rows(b))) if versions => {
            let mut a = vec![at(had, &v)];
            add("", &inner, &mut a, &b)?;
            had.values = vec![Node::Rows(a)];
        }
        _ => {
            if member(path, had).ok() != member(path, m).ok() {
                return Err(clash(name, had, m));
            }
        }
    }
    Ok(())
}

impl Section {
    /// The computer it's read for: a computer's own file says its name.
    pub(super) fn facts(&self) -> Facts {
        let f = Facts::now();
        if f.host.is_none() && self.kind == "system" && !self.title.is_empty() { Facts { host: Some(self.title.clone()), ..f } } else { f }
    }

    /// The first of each kind of computer its `on` blocks tell apart: the blocks that hold differ.
    pub(super) fn computers(&self) -> Vec<Facts> {
        told_apart(&[self], &self.facts())
    }

    fn holding(&self, f: &Facts) -> Vec<bool> {
        self.on.iter().map(|b| b.on.holds(f)).collect()
    }

    /// Its lines on the computer `f`: the block's own, and those of each `on` that holds, in order.
    pub(super) fn rows_on(&self, f: &Facts) -> Result<Vec<Row>, Mistake> {
        let Node::Rows(own) = &self.body else { return Ok(Vec::new()) };
        let mut all = own.clone();
        for b in self.on.iter().filter(|b| b.on.holds(f)) {
            add(&self.kind, &[], &mut all, &b.rows).map_err(|c| {
                let (a, z) = c.lines;
                let why = c.why.map_or(String::new(), |w| format!(", {w}"));
                hinted(z, format!("{} has two values on {f}: line {a} and line {z}{why}", c.what), "An on block only adds. Keep one of them, or give each a block for other computers.")
            })?;
        }
        Ok(all)
    }

    /// Whether its `on` blocks agree, on every computer.
    pub(super) fn agrees(&self) -> Result<(), Mistake> {
        for (i, b) in self.on.iter().enumerate() {
            if let Some(first) = self.on[..i].iter().find(|o| o.on == b.on) {
                return Err(hinted(b.line, format!("{} is given twice, first on line {}", b.on, first.line), "Put what's in both in one."));
            }
            from_elsewhere(&b.on, &b.rows)?;
        }
        self.computers().iter().try_for_each(|f| self.rows_on(f).map(drop))
    }
}

/// The first of each kind of computer the `on` blocks of all of `of` tell apart, `here`'s kind first:
/// what's said is about that one when it can be.
fn told_apart(of: &[&Section], here: &Facts) -> Vec<Facts> {
    let mut hosts: Vec<String> = of.iter().flat_map(|s| s.on.iter().filter_map(|b| b.on.host.clone())).collect();
    hosts.sort();
    hosts.dedup();
    hosts.insert(0, String::new());
    let first = |all: [&'static str; 2], mine: &str| if all[0] == mine { all } else { [all[1], all[0]] };
    let mut out: Vec<(Vec<bool>, Facts)> = Vec::new();
    for system in first(SYSTEMS, here.system) {
        for processor in first(PROCESSORS, here.processor) {
            for host in &hosts {
                let f = Facts { system, processor, host: Some(host.clone()) };
                let hold = all_holding(of, &f);
                if !out.iter().any(|(h, _)| *h == hold) {
                    out.push((hold, f));
                }
            }
        }
    }
    out.into_iter().map(|(_, f)| f).collect()
}

fn all_holding(of: &[&Section], f: &Facts) -> Vec<bool> {
    of.iter().flat_map(|s| s.holding(f)).collect()
}

/// `src` with the parts in `gone` (line, column, to line, column) as spaces: everything else stays
/// where it was, to the byte.
fn blanked(src: &str, gone: &[((usize, usize), (usize, usize))]) -> String {
    let starts: Vec<usize> = std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let mut out = src.as_bytes().to_vec();
    for ((l, c), (m, d)) in gone {
        for b in &mut out[starts[l - 1] + c..(starts[m - 1] + d).min(src.len())] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// `src` with only the parts `keep` says (None: the block's own lines; else which `on`), and only the
/// imports those use. `plain`: an `on` kept is its lines alone, for any computer.
fn only(src: &str, f: &File, s: &Section, keep: &dyn Fn(Option<usize>) -> bool, plain: bool) -> String {
    let mut gone = Vec::new();
    let mut used: HashSet<&String> = HashSet::new();
    if keep(None) {
        used.extend(&s.uses);
    } else if let Node::Rows(rows) = &s.body {
        let len = |l: usize| src.split('\n').nth(l - 1).map_or(0, str::len);
        gone.extend(rows.iter().map(|r| ((r.line, 0), (r.end, len(r.end)))));
    }
    for (i, b) in s.on.iter().enumerate() {
        if !keep(Some(i)) {
            gone.push(((b.line, b.from), (b.end, b.close.1)));
            continue;
        }
        used.extend(&b.uses);
        if plain {
            gone.push(((b.line, b.from), (b.line, b.open)));
            gone.push(((b.end, b.close.0), (b.end, b.close.1)));
        }
    }
    let len = |l: usize| src.split('\n').nth(l - 1).map_or(0, str::len);
    for i in f.imports.iter().filter(|i| !used.contains(&i.here)) {
        let rest = f.imports.iter().any(|o| o.all == i.all && used.contains(&o.here));
        let (a, z) = if rest { (i.line, i.line) } else { i.all };
        gone.push(((a, 0), (z, len(z))));
    }
    blanked(src, &gone)
}

fn with_on(src: &str) -> Option<File> {
    // (Most files have none, which is quick to see.)
    if !(src.contains("{ on") || src.lines().any(|l| l.trim_start().starts_with("on"))) || !is(src) {
        return None;
    }
    file(src).ok().filter(|f| f.sections.first().is_some_and(|s| !s.on.is_empty()))
}

/// Whether the file has an `on` block.
#[allow(dead_code)]
pub fn has_on(src: &str) -> bool {
    with_on(src).is_some()
}

/// The file as the computer it's read for has it: what's for others is blank, and all the rest on
/// the line it was.
#[allow(dead_code)]
pub fn seen_here(src: &str) -> String {
    let Some(f) = with_on(src) else { return src.to_string() };
    let s = &f.sections[0];
    let hold = s.holding(&s.facts());
    only(src, &f, s, &|p| p.is_none_or(|i| hold[i]), false)
}

/// For a computer's own file that says its name: this kind of computer, by that name. None when it's
/// known already (`--for-host`), or the file says none.
#[allow(dead_code)]
pub fn names_its_computer(src: &str) -> Option<Facts> {
    let first = src.lines().map(str::trim).find(|l| l.starts_with("system "))?;
    let f = Facts::now();
    if f.host.is_some() || first.split_whitespace().nth(1) == Some("{") || !is(src) {
        return None;
    }
    file(src).ok()?.sections.first().filter(|s| s.kind == "system" && !s.title.is_empty()).map(|s| Facts { host: Some(s.title.clone()), ..f })
}

/// The `on` block `line` is in, and whether it holds here.
#[allow(dead_code)]
pub fn on_at(src: &str, line: usize) -> Option<(String, bool)> {
    let f = with_on(src)?;
    let s = &f.sections[0];
    s.on.iter().find(|b| (b.line..=b.end).contains(&line)).map(|b| (b.on.to_string(), b.on.holds(&s.facts())))
}

/// One computer of each other kind the file tells apart.
#[allow(dead_code)]
pub fn other_computers(src: &str) -> Vec<Facts> {
    other_computers_of(&[src])
}

/// One computer of each other kind these files together tell apart: a file, and those it lists.
#[allow(dead_code)]
pub fn other_computers_of(files: &[&str]) -> Vec<Facts> {
    let read: Vec<File> = files.iter().filter_map(|t| with_on(t)).collect();
    let all: Vec<&Section> = read.iter().map(|f| &f.sections[0]).collect();
    if all.is_empty() {
        return Vec::new();
    }
    let here = files.first().and_then(|t| names_its_computer(t)).unwrap_or_else(Facts::now);
    let mine = all_holding(&all, &here);
    told_apart(&all, &here).into_iter().filter(|f| all_holding(&all, f) != mine).collect()
}

/// The file's own lines, and each `on` block's, as a file of only those: all on the line and column
/// they were.
#[allow(dead_code)]
pub fn parts(src: &str) -> Vec<String> {
    let Some(f) = with_on(src) else { return vec![src.to_string()] };
    let s = &f.sections[0];
    (0..=s.on.len()).map(|n| only(src, &f, s, &|p| p.map_or(0, |i| i + 1) == n, true)).collect()
}

/// Whether a key of [`raw`] is an `on` block.
#[allow(dead_code)]
pub fn is_on(key: &str) -> bool {
    key.strip_prefix("on ").is_some_and(|c| condition(0, &c.split(' ').map(|w| Node::Text(w.trim_matches('"').into())).collect::<Vec<_>>()).is_ok())
}

/// The file as it's written: its own settings, and each `on` block under its condition, `on macos`.
#[allow(dead_code)]
pub fn raw(src: &str) -> Result<Value, Mistake> {
    let Some(f) = with_on(src) else { return from_str(src) };
    from_str(src)?;
    let s = &f.sections[0];
    let Node::Rows(own) = &s.body else { return from_str(src) };
    let mut out = mapping_of(&s.kind, &s.title, own)?;
    for b in &s.on {
        out.insert(b.on.to_string().into(), mapping_of(&s.kind, "", &b.rows)?.into());
    }
    Ok(Value::Mapping(out))
}

/// Where each thing in the file is, as [`raw`] has it: what's in an `on` block under that.
#[allow(dead_code)]
pub fn raw_places(src: &str) -> Result<Vec<(Vec<String>, usize, usize)>, Mistake> {
    let f = file(src)?;
    let mut out = Vec::new();
    for s in f.sections.iter().filter(|s| !s.on.is_empty()) {
        for b in &s.on {
            let at = vec![b.on.to_string()];
            out.push((at.clone(), b.line, b.end));
            out.extend(edit::places_of(&s.kind, &at, &b.rows)?);
        }
    }
    let mut own = edit::own_places(&f)?;
    own.extend(out);
    Ok(own)
}

/// What's in the `on` blocks that don't hold here: the condition, and where it is in the block.
#[allow(dead_code)]
pub fn places_elsewhere(src: &str) -> Vec<(String, Vec<String>, usize)> {
    let Some(f) = with_on(src) else { return Vec::new() };
    let s = &f.sections[0];
    let here = s.facts();
    let mut out = Vec::new();
    for b in s.on.iter().filter(|b| !b.on.holds(&here)) {
        for (p, line, _) in edit::places_of(&s.kind, &[], &b.rows).unwrap_or_default() {
            out.push((b.on.to_string(), p, line));
        }
    }
    out
}

/// Whether two values of a file are the same: the order of a set's names means nothing.
#[allow(dead_code)]
pub fn same_sets(a: &Value, b: &Value) -> bool {
    fn go(v: &mut Value, path: &mut Vec<String>) {
        match v {
            Value::Mapping(m) => {
                for (k, v) in m.iter_mut() {
                    let Some(k) = k.as_str() else { continue };
                    let k = if path.is_empty() { word_of(k) } else { k };
                    path.push(k.to_string());
                    go(v, path);
                    path.pop();
                }
            }
            Value::Sequence(l) => {
                let at: Vec<&str> = path.iter().map(String::as_str).collect();
                let Some((k, of)) = at.split_last() else { return };
                if !(holds_set(of, k) || of.is_empty() && *k == "desktop") {
                    return;
                }
                for v in l.iter_mut() {
                    go(v, path);
                }
                l.sort_by_cached_key(|v| serde_yaml::to_string(v).unwrap_or_default());
            }
            _ => {}
        }
    }
    let of = |v: &Value| {
        let mut v = v.clone();
        go(&mut v, &mut Vec::new());
        v
    };
    a == b || of(a) == of(b)
}

/// The kinds of blocks that can't have one: said where it's written.
pub(super) fn not_in(kind: &str, rows: &[Row]) -> Result<(), Mistake> {
    match rows.iter().find(|r| matches!(&r.name, Node::Word(w) if w == "on") && matches!(r.values.last(), Some(Node::Rows(_)))) {
        Some(r) if !takes_on(kind) => Err(hinted(r.line, format!("{kind} has no on blocks"), format!("They go in {}.", IN.join(", ")))),
        _ => Ok(()),
    }
}

pub(super) fn takes_on(kind: &str) -> bool {
    IN.contains(&kind)
}

#[cfg(test)]
#[path = "on_tests.rs"]
mod tests;
