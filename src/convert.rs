//! `nami convert`: a YAML nami file in nami's own language ([`crate::lang`]), with its comments,
//! its order and the blank lines between its parts. What it means is checked to be the same
//! before anything's shown.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_yaml::{Mapping, Value};
use unsafe_libyaml as sys;

/// A key or a list's item in the YAML: its path, as [`crate::lang::places`] has them, and the line
/// it starts and ends on.
struct Place {
    path: Vec<String>,
    line: usize,
}

/// What the file `file`, in YAML, says in the language.
pub fn text_of(file: &Path, text: &str) -> Result<String> {
    let file_name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
    let stem = crate::oldnames::strip_extension(&file_name).unwrap_or(&file_name).to_string();
    // (Where the file links to; one that isn't there yet, by its folder.)
    let place = || file.canonicalize().ok().or_else(|| Some(std::path::absolute(file).ok()?.parent()?.canonicalize().ok()?.join("x")));
    let folder = || place().and_then(|f| Some(f.parent()?.file_name()?.to_string_lossy().to_string())).unwrap_or_else(|| "package".into());
    let (kind, title) = match stem.as_str() {
        "system" | "computer" => ("system", String::new()),
        "package" => ("package", folder()),
        "checks" => ("test", String::new()),
        // (In a computer's folder, <computer>/<login>/user.nami: that person's.)
        "user" => ("user", file.parent().and_then(crate::config::person_of).or_else(crate::profile::login).unwrap_or_else(|| "me".into())),
        "project" => ("project", folder()),
        "agents" => ("agents", String::new()),
        "component" | "plugin" => ("component", folder()),
        // A service of a project (services/postgres), or a setup that others list.
        _ if folder() == "services" || is_service(text) => ("service", stem.clone()),
        _ => ("setup", stem.clone()),
    };
    convert_in(text, kind, &title, file.parent())
}

pub fn run(file: Option<PathBuf>, write: bool) -> Result<()> {
    let file = file.unwrap_or_else(crate::config::user_file);
    let file = crate::oldnames::find(&file);
    let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    ensure!(!crate::lang::is(&text), "{} is in nami's language already", file.display());
    let new = text_of(&file, &text)?;
    if !write {
        print!("{new}");
        return Ok(());
    }
    for line in crate::bring::bring(&[file], &PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())))? {
        println!("✓ {line}");
    }
    Ok(())
}

#[cfg(test)]
pub fn convert(yaml: &str, kind: &str, title: &str) -> Result<String> {
    convert_in(yaml, kind, title, None)
}

/// `text`, what `file` has, to edit: one with nothing in it yet (or only YAML's comments) starts in
/// the language, `user ada {` and `}`. One in YAML stays so: it's brought as a whole (src/bring.rs).
pub fn started(file: &Path, text: &str) -> String {
    let empty = !crate::lang::is(text) && crate::yaml_text::from_str(text).is_ok_and(|v| v.is_null() || v.as_mapping().is_some_and(Mapping::is_empty));
    if empty { text_of(file, text).unwrap_or_else(|_| text.to_string()) } else { text.to_string() }
}

/// `text`, what `file` has, with the edits made: a file with nothing in it yet is [`started`] first,
/// and left as it is when they change nothing.
pub fn edited(file: &Path, text: &str, ops: &[crate::config_edit::Op]) -> Result<String> {
    let start = started(file, text);
    let new = ops.iter().try_fold(start.clone(), |t, op| crate::config_edit::apply(&t, op))?;
    Ok(if new == start { text.to_string() } else { new })
}

/// A folder of someone's package, copied here: its files in the language. One that can't be said in
/// it stays as it is, and is read so.
pub fn folder(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| crate::oldnames::has_nami_extension(p)) {
        let Ok(text) = std::fs::read_to_string(&e) else { continue };
        if crate::lang::is(&text) {
            continue;
        }
        let to = e.with_file_name(crate::oldnames::current(&show(&e)));
        if let Ok(new) = text_of(&e, &text) {
            if (to == e || !to.exists()) && std::fs::write(&to, new).is_ok() && to != e {
                let _ = std::fs::remove_file(&e);
            }
        }
    }
}

fn show(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A service's file says how it runs; a setup never does.
fn is_service(yaml: &str) -> bool {
    crate::yaml_text::from_str(yaml).ok().is_some_and(|v| v.get("run").is_some())
}

/// The names in `packages:` as where they're from: a folder beside the file (`base`) a path, and
/// what nami's own package lists of nami's own as nami's.
fn from_where(m: &mut Mapping, kind: &str, folder: &str, base: Option<&Path>) -> HashMap<String, String> {
    let mut now = HashMap::new();
    let alone = matches!(kind, "package" | "project" | "service");
    let ours = kind == "package" && crate::new::is_package(folder);
    let beside = base.filter(|_| !alone || kind == "project").and_then(crate::config::packages_dir);
    // Where nixpkgs' program never has the setup nami has for it, that goes unsaid.
    let whole = kind == "setup" || kind == "system" && crate::config::is_whole_computer(&Value::Mapping(m.clone()));
    let mine = |n: &str| crate::new::sets_up(n) && (kind == "user" || kind == "system" && !whole);
    let place = |n: &str| -> Option<String> {
        if let Some(n) = n.strip_prefix("nixpkgs:").filter(|n| mine(n) && (kind == "system" || crate::new::sets_up_system(n))) {
            return Some(n.to_string());
        }
        // (`nixpkgs:atuin` is atuin, where nothing else has the name.)
        if let Some(n) = n.strip_prefix("nixpkgs:").filter(|n| !crate::new::is_package(n)) {
            return Some(n.to_string());
        }
        // (A setup or a service it lists is in nami's language too: ./work.nami.)
        if let Some(n) = n.strip_suffix(".nami.yaml") {
            return Some(format!("{n}.nami"));
        }
        if !crate::config::is_bare_name(n) {
            return None;
        }
        // A name alone was the folder of that name in packages/: named by where it is, as an import
        // says one place. (nami's own, copied there by nami, is still what an import from nami takes,
        // where it takes nami's setup at all.)
        let now = crate::oldnames::package(n).unwrap_or(n);
        if let Some(d) = beside.as_ref().map(|d| if crate::oldnames::is_file(&d.join(now).join("package.nami")) { d.join(now) } else { d.join(n) }).filter(|d| crate::oldnames::is_file(&d.join("package.nami"))) {
            let alone = crate::new::sets_up(now) && if kind == "user" { crate::new::sets_up_system(now) } else { !whole };
            if kind == "project" || alone || !crate::new::is_own_copy(&d, now) {
                let at = crate::config::relative_to(&d, &std::fs::canonicalize(base?).ok()?);
                return Some(if at.starts_with('.') { at } else { format!("./{at}") });
            }
        }
        if matches!(kind, "project" | "service") {
            return None;
        }
        let own = crate::new::is_package(crate::oldnames::package(n).unwrap_or(n));
        // In a package, a name alone is nixpkgs', but for what nami's own list of each other. (The
        // program one sets up, of its own name, is nixpkgs' too.)
        if kind == "package" {
            return own.then(|| if ours && n != folder { format!("nami:{n}") } else { format!("nixpkgs:{n}") });
        }
        match &beside {
            // (A name alone had nami's setup only with a folder of it in packages/: else it's the
            // program, and stays so.)
            here if own && crate::new::in_nixpkgs(crate::oldnames::package(n).unwrap_or(n)) && base.is_some() && !mine(n) && here.as_ref().is_none_or(|d| !crate::oldnames::is_file(&d.join(crate::oldnames::package(n).unwrap_or(n)).join("package.nami"))) => Some(format!("nixpkgs:{n}")),
            _ => None,
        }
    };
    // A service's own file is in nami's language too.
    for p in m.get_mut("services").and_then(Value::as_sequence_mut).into_iter().flatten() {
        let new = |n: &str| n.strip_suffix(".nami.yaml").map(|n| format!("{n}.nami"));
        match p {
            Value::String(s) => {
                if let Some(at) = new(s) {
                    now.insert(s.clone(), at.clone());
                    *s = at;
                }
            }
            Value::Mapping(o) if o.len() == 1 => {
                if let Some((was, at, v)) = o.iter().next().and_then(|(k, v)| Some((k.as_str()?.to_string(), new(k.as_str()?)?, v.clone()))) {
                    now.insert(was, at.clone());
                    *o = [(at.into(), v)].into_iter().collect();
                }
            }
            _ => {}
        }
    }
    for p in m.get_mut("packages").and_then(Value::as_sequence_mut).into_iter().flatten() {
        match p {
            Value::String(s) => {
                if let Some(at) = place(s) {
                    now.insert(s.clone(), at.clone());
                    *s = at;
                }
            }
            Value::Mapping(o) if o.len() == 1 => {
                let to = o.iter().next().and_then(|(k, v)| Some((k.as_str()?.to_string(), place(k.as_str()?)?, v.clone())));
                if let Some((was, at, v)) = to {
                    now.insert(was, at.clone());
                    *o = [(at.into(), v)].into_iter().collect();
                }
            }
            _ => {}
        }
    }
    now
}

/// `yaml`, in the folder `base`, as a `kind` block named `title` (when it has no name of its own).
pub fn convert_in(yaml: &str, kind: &str, title: &str, base: Option<&Path>) -> Result<String> {
    crate::lang::ours_are(crate::new::is_package, crate::new::sets_up, crate::new::in_nixpkgs);
    let mut value = crate::yaml_text::from_str(yaml)?;
    if value.is_null() {
        value = Value::Mapping(Mapping::new());
    }
    secrets(&mut value);
    ungroup(&mut value, title)?;
    crate::lang::normal(&mut value);
    let Value::Mapping(m) = &mut value else { bail!("a nami file is settings: `key: value` lines") };
    let mut moved = HashMap::new();
    let from = from_where(m, kind, title, base);
    if kind == "package" {
        one_list(m, &mut moved)?;
    }
    let key = if kind == "system" { "hostname" } else { "name" };
    let has_name = matches!(kind, "system" | "package" | "component");
    // (Another version of a package in the catalog has that one's name, when it says none.)
    let title = m.get(key).filter(|_| has_name).or_else(|| m.get("extends").filter(|_| kind == "package")).and_then(Value::as_str).unwrap_or(title).to_string();
    let named = m.contains_key(key);
    if kind == "package" && !named && ["source", "install", "build", "patches", "version", "deps"].iter().any(|k| m.contains_key(*k)) {
        m.insert("name".into(), title.as_str().into());
    }
    let start = if kind == "test" { String::new() } else { if kind == "agents" || kind == "system" && !named { format!("{kind} {{\n}}\n") } else { format!("{kind} {} {{\n}}\n", crate::lang::name(&title)) } };
    let mut new = crate::lang::put(&start, &value).map_err(|m| anyhow!("{}", m.message))?;
    if kind == "test" {
        new = new.trim_start_matches('\n').to_string();
    }
    let same = |t: &str| -> Result<()> {
        let got = crate::lang::from_str(t).map_err(|m| anyhow!("{m}"))?;
        ensure!(got == value, "this file has something nami's language can't say the same way yet, so it stays YAML");
        Ok(())
    };
    same(&new)?;
    let new = with_comments(yaml, &new, &moved, &from)?;
    same(&new)?;
    Ok(new)
}

/// `- cask:` with a list under it: each is imported from there here, as every package is.
fn ungroup(v: &mut Value, title: &str) -> Result<()> {
    let Some(m) = v.as_mapping_mut() else { return Ok(()) };
    if let Some(l) = m.get_mut("packages").and_then(Value::as_sequence_mut) {
        crate::config::ungroup(l, title)?;
    }
    for s in m.get_mut("services").and_then(Value::as_sequence_mut).into_iter().flatten().filter_map(Value::as_mapping_mut).flat_map(|s| s.values_mut()) {
        if let Some(l) = s.get_mut("packages").and_then(Value::as_sequence_mut) {
            crate::config::ungroup(l, title)?;
        }
    }
    Ok(())
}

/// `{ "!secret": x }`, YAML's plain way to write one, is a secret here as with its tag.
fn secrets(v: &mut Value) {
    if let Some(inner) = v.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.get("!secret")).cloned() {
        *v = Value::Tagged(Box::new(serde_yaml::value::TaggedValue { tag: serde_yaml::value::Tag::new("secret"), value: inner }));
        return;
    }
    match v {
        Value::Mapping(m) => m.values_mut().for_each(secrets),
        Value::Sequence(l) => l.iter_mut().for_each(secrets),
        _ => {}
    }
}

/// What builds it, what it links to and what it opens as it runs, as the one `requires`.
fn one_list(m: &mut Mapping, moved: &mut HashMap<String, String>) -> Result<()> {
    const LISTS: [&str; 3] = ["build-deps", "deps", "runtime-deps"];
    let had: Vec<Value> = m.get("runtime-deps").and_then(Value::as_sequence).cloned().unwrap_or_default();
    let mut all: Vec<Value> = Vec::new();
    for x in LISTS.iter().filter_map(|k| m.get(*k)?.as_sequence()).flatten() {
        if !all.contains(x) {
            all.push(x.clone());
        }
    }
    if all.is_empty() || m.keys().all(|k| k != "build-deps" && k != "deps") {
        return Ok(());
    }
    // Only one made ready elsewhere looks for all of them; another says which it opens itself.
    let ready = all.iter().any(|d| d == "autoPatchelfHook");
    if !ready {
        all.retain(|d| !had.contains(d) || ["build-deps", "deps"].iter().any(|k| m.get(*k).and_then(Value::as_sequence).is_some_and(|l| l.contains(d))));
    }
    let first = LISTS.iter().find(|k| m.contains_key(**k)).copied().unwrap_or("deps");
    let mut out = Mapping::new();
    for (k, v) in std::mem::take(m) {
        match k.as_str() {
            Some("runtime-deps") if !ready => {
                out.insert("runtime-deps".into(), v);
            }
            Some(k) if k == first => {
                out.insert("deps".into(), all.clone().into());
            }
            Some(k) if LISTS.contains(&k) => {}
            _ => {
                out.insert(k, v);
            }
        }
    }
    *m = out;
    crate::lang::one_list(m);
    for k in LISTS.iter().filter(|k| ready || **k != "runtime-deps") {
        moved.insert((*k).into(), "deps".into());
    }
    Ok(())
}

/// `new` with the comments and blank lines `yaml` has, each by what it's about.
fn with_comments(yaml: &str, new: &str, moved: &HashMap<String, String>, from: &HashMap<String, String>) -> Result<String> {
    let rows: Vec<&str> = yaml.lines().collect();
    let (places, texts) = places(yaml)?;
    let there: HashMap<Vec<String>, (usize, usize)> = crate::lang::places(new).map_err(|m| anyhow!("{m}"))?.into_iter().map(|(p, a, b)| (p, (a, b))).collect();
    // Where something is here: itself, else what it's in.
    let find = |p: &[String]| {
        let mut p = p.to_vec();
        if let Some(to) = p.first().and_then(|k| moved.get(k)) {
            p[0] = to.clone();
        }
        // (One in a group, `- cask:` and `- ghostty` under it: cask:ghostty.)
        if let [k, source, name, ..] = p.as_slice() {
            if let Some(one) = source.strip_prefix("- ").filter(|s| k == "packages" && crate::config::sources().contains(s)).and_then(|s| Some(format!("- {s}:{}", name.strip_prefix("- ")?))) {
                p.splice(1..3, [one]);
            }
        }
        // (A package by where it's from: `- nami:base`.)
        if p.first().is_some_and(|k| k == "packages" || k == "services") {
            if let Some(at) = p.get(1).and_then(|n| from.get(n.strip_prefix("- ")?)) {
                p[1] = format!("- {at}");
            }
        }
        while !p.is_empty() {
            if let Some(at) = there.get(&p) {
                return Some(*at);
            }
            p.pop();
        }
        None
    };
    let in_text = |line: usize| texts.iter().any(|(a, b)| line > *a && line <= *b);
    let lines: Vec<String> = new.lines().map(String::from).collect();
    let mut before: HashMap<usize, Vec<String>> = HashMap::new();
    let mut after = before.clone();
    let mut tails: HashMap<usize, String> = HashMap::new();
    let pad = |l: &str| l[..l.len() - l.trim_start().len()].to_string();
    let as_comment = |c: &str| format!("//{}", &c.trim()[1..]);
    // The file's opening comment stays over all of it.
    let mut head = Vec::new();
    let mut i = 0;
    while i < rows.len() && rows[i].starts_with('#') {
        head.push(as_comment(rows[i]));
        i += 1;
    }
    while i < rows.len() {
        let (line, from) = (i + 1, i);
        let r = rows[i].trim();
        if in_text(line) || !(r.is_empty() || r.starts_with('#')) {
            i += 1;
            if in_text(line) {
                continue;
            }
            // A comment after what's on the line: the innermost it can be about.
            if let Some(at) = crate::config_edit::comment_start(rows[from]).filter(|&c| c > 0 && !texts.iter().any(|(a, b)| *a == line && b > a)) {
                if let Some((first, last)) = places.iter().rev().find(|p| p.line == line).and_then(|p| find(&p.path)) {
                    let c = as_comment(&rows[from][at..]);
                    // (Not after a backtick that opens text, which it would end.)
                    if tails.contains_key(&first) || first != last && !lines[first - 1].ends_with(['{', '[']) {
                        before.entry(first).or_default().push(format!("{}{c}", pad(&lines[first - 1])));
                    } else {
                        tails.insert(first, format!("  {c}"));
                    }
                }
            }
            continue;
        }
        while i < rows.len() && !in_text(i + 1) && (rows[i].trim().is_empty() || rows[i].trim().starts_with('#')) {
            i += 1;
        }
        let said = &rows[from..i];
        let next = places.iter().find(|p| p.line > i);
        let deep = |l: &str| l.len() - l.trim_start().len();
        // Further in than what comes next: it's the last word of what came before.
        let mut split = 0;
        while split < said.len() && !said[split].trim().is_empty() && deep(said[split]) > next.map_or(0, |n| deep(rows[n.line - 1])) {
            split += 1;
        }
        let (of_last, of_next) = said.split_at(split);
        if let Some((first, last)) = places.iter().rev().find(|p| p.line <= from && of_last.first().is_some_and(|c| deep(rows[p.line - 1]) <= deep(c))).and_then(|p| find(&p.path)) {
            after.entry(last).or_default().extend(of_last.iter().map(|c| format!("{}{}", pad(&lines[first - 1]), as_comment(c))));
        }
        match next.and_then(|n| find(&n.path)) {
            Some((first, _)) => {
                let p = pad(&lines[first - 1]);
                let blank_first = before.get(&first).is_none_or(Vec::is_empty);
                let to = before.entry(first).or_default();
                for c in of_next {
                    match c.trim() {
                        // (One blank line is enough, and none opens a block.)
                        "" if to.last().is_some_and(String::is_empty) || blank_first && to.is_empty() && first >= 2 && lines[first - 2].ends_with('{') => {}
                        "" => to.push(String::new()),
                        c => to.push(format!("{p}{}", as_comment(c))),
                    }
                }
            }
            None => {
                let end = lines.len();
                let to = after.entry(end).or_default();
                to.extend(of_next.iter().filter(|c| !c.trim().is_empty()).map(|c| as_comment(c)));
            }
        }
    }
    let mut out = head;
    for (i, l) in lines.iter().enumerate() {
        out.extend(before.remove(&(i + 1)).unwrap_or_default());
        out.push(format!("{l}{}", tails.remove(&(i + 1)).unwrap_or_default()));
        out.extend(after.remove(&(i + 1)).unwrap_or_default());
    }
    let mut out = out.join("\n");
    out.push('\n');
    Ok(out)
}

/// The keys and items of `yaml`, in order, and the lines its texts are on (first and last).
fn places(yaml: &str) -> Result<(Vec<Place>, Vec<(usize, usize)>)> {
    struct Level {
        map: bool,
        key: Option<String>,
        items: usize,
        path: Vec<String>,
        /// The item its first key is the name of, `- git:`, by its place in what's found.
        item: Option<usize>,
    }
    let (mut out, mut texts): (Vec<Place>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
    let mut stack: Vec<Level> = Vec::new();
    // SAFETY: as yaml_text's scan: the parser stays where it is, reads `yaml` while it lives, and
    // is deleted once; each event is read only as its type says, and deleted once.
    unsafe {
        let mut parser = std::mem::MaybeUninit::<sys::yaml_parser_t>::uninit();
        let parser = parser.as_mut_ptr();
        ensure!(!sys::yaml_parser_initialize(parser).fail, "can't read YAML here");
        sys::yaml_parser_set_encoding(parser, sys::YAML_UTF8_ENCODING);
        sys::yaml_parser_set_input_string(parser, yaml.as_ptr(), yaml.len() as u64);
        loop {
            let mut event = std::mem::MaybeUninit::<sys::yaml_event_t>::uninit();
            let event = event.as_mut_ptr();
            if sys::yaml_parser_parse(parser, event).fail {
                sys::yaml_parser_delete(parser);
                bail!("this isn't YAML nami reads");
            }
            let kind = (*event).type_;
            let line = (*event).start_mark.line as usize + 1;
            let end = (*event).end_mark;
            if kind == sys::YAML_SCALAR_EVENT || kind == sys::YAML_SEQUENCE_START_EVENT || kind == sys::YAML_MAPPING_START_EVENT {
                let scalar = (kind == sys::YAML_SCALAR_EVENT).then(|| {
                    let s = &(*event).data.scalar;
                    String::from_utf8_lossy(std::slice::from_raw_parts(s.value, s.length as usize)).into_owned()
                });
                if scalar.is_some() {
                    // (A block text's end is the start of the line after it.)
                    let last = end.line as usize + usize::from(end.column > 0);
                    if last > line {
                        texts.push((line, last));
                    }
                }
                let is_key = stack.last().is_some_and(|l| l.map && l.key.is_none());
                if let (true, Some(k)) = (is_key, scalar.clone()) {
                    let item = stack.last_mut().and_then(|l| l.item.take());
                    if let Some(level) = stack.last_mut() {
                        level.key = Some(k.clone());
                        // `- git:` is git, in the list; what's under it is git's.
                        if let Some(i) = item {
                            let path: &mut Vec<String> = &mut out[i].path;
                            if let Some(last) = path.last_mut() {
                                *last = format!("- {k}");
                            }
                            level.path = path.clone();
                            level.key = Some(String::new());
                        } else {
                            let mut path = level.path.clone();
                            path.push(k);
                            out.push(Place { path, line });
                        }
                    }
                } else {
                    let mut path = Vec::new();
                    let mut item = None;
                    if let Some(l) = stack.last_mut() {
                        path = l.path.clone();
                        if l.map {
                            path.extend(l.key.clone().filter(|k| !k.is_empty()));
                        } else {
                            path.push(match &scalar {
                                Some(s) if is_set(&l.path) => format!("- {s}"),
                                _ => format!("- {}", l.items),
                            });
                            l.items += 1;
                            out.push(Place { path: path.clone(), line });
                            item = Some(out.len() - 1).filter(|_| kind == sys::YAML_MAPPING_START_EVENT && is_set(&l.path));
                        }
                        if scalar.is_some() && l.map {
                            l.key = None;
                        }
                    }
                    if scalar.is_none() {
                        stack.push(Level { map: kind == sys::YAML_MAPPING_START_EVENT, key: None, items: 0, path, item });
                    }
                }
            } else if kind == sys::YAML_SEQUENCE_END_EVENT || kind == sys::YAML_MAPPING_END_EVENT {
                stack.pop();
                if let Some(l) = stack.last_mut().filter(|l| l.map) {
                    l.key = None;
                }
            }
            sys::yaml_event_delete(event);
            if kind == sys::YAML_STREAM_END_EVENT {
                break;
            }
        }
        sys::yaml_parser_delete(parser);
    }
    Ok((out, texts))
}

/// A list whose items are names here: `packages`, not another program's.
fn is_set(path: &[String]) -> bool {
    match path {
        // (A source's group: `- cask:`.)
        [k, g] if k == "packages" && g.strip_prefix("- ").is_some_and(|g| crate::config::sources().contains(&g)) => true,
        [k] => ["packages", "without", "desktop", "services", "deps", "build-deps", "runtime-deps", "setuid", "patches", "name-lookup", "configure-flags", "cargo-flags", "cmake-flags", "go-flags", "make-flags", "meson-flags", "allow", "sources"].contains(&k.as_str()),
        [f, _, k] => f == "files" && (k == "tools" || k == "packages"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name alone, with no packages/ folder beside the file: nixpkgs' where nixpkgs has it, else nami's.
    #[test]
    fn a_name_alone_is_from_where_it_is() {
        let d = std::env::temp_dir().join(format!("nami-convert-alone-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("system.nami.yaml");
        std::fs::write(&f, "packages:\n  - base\n  - vscode\n  - backup\n  - docker\n  - htop\n").unwrap();
        let t = text_of(&f, &std::fs::read_to_string(&f).unwrap()).unwrap();
        let from = |s: &str| t.split(&format!("from {s} import {{\n")).nth(1).unwrap().split("}\n").next().unwrap().split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!((from("nami"), from("nixpkgs")), (vec!["base".to_string(), "backup".into()], vec!["vscode".to_string(), "docker".into(), "htop".into()]), "{t}");
        // (A whole computer, which had docker without its setup: it stays so.)
        assert!(t.contains("docker {\n\t\t\texclude setup\n"), "{t}");
        let read = |t: &str, n: &str| crate::config::merged(t, n, &d).unwrap();
        let plain = |v: Value| serde_json::to_string(&v).unwrap().replace("nixpkgs:", "");
        assert_eq!(plain(read(&std::fs::read_to_string(&f).unwrap(), "system.nami.yaml")), plain(read(&t, "system.nami")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A name alone in YAML was the folder of that name in packages/: converted it's imported from
    /// there, and means the same.
    #[test]
    fn a_name_alone_is_the_folder_it_was() {
        let d = std::env::temp_dir().join(format!("nami-convert-folder-{}", std::process::id()));
        for p in ["git", "jq", "docker"] {
            std::fs::create_dir_all(d.join("packages").join(p)).unwrap();
            std::fs::write(d.join("packages").join(p).join("package.nami"), format!("package {p} {{\n\tenvironment {{\n\t\tFOLDER_{p} \"1\"\n\t}}\n}}\n")).unwrap();
        }
        let yaml = "packages:\n  - git\n  - jq\n  - docker\n  - htop\n";
        for (file, now) in [("system.nami.yaml", "system.nami"), ("user.nami.yaml", "user.nami"), ("project.nami.yaml", "project.nami")] {
            let t = text_of(&d.join(file), yaml).unwrap();
            assert!(t.starts_with("from ./packages import {\n\tgit\n\tjq\n\tdocker\n}\nfrom nixpkgs import htop\n"), "{file}: {t}");
            let read = |t: &str, n: &str| match file.starts_with("project") {
                true => crate::config::load_project(t, n, &d).unwrap().0,
                false => crate::config::merged(t, n, &d).unwrap(),
            };
            let (was, is) = (read(yaml, file), read(&t, now));
            assert!(["git", "jq", "docker"].iter().all(|p| serde_json::to_string(&is).unwrap().contains(&format!("FOLDER_{p}"))), "{file}: {is:?}");
            assert_eq!(was.get("env"), is.get("env"), "{file}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Grouped by source in YAML, each imported from there here.
    #[test]
    fn a_group_is_imports() {
        let yaml = "packages:\n  - cask:\n      - ghostty  # the terminal\n      - zed\n  - nixpkgs:\n      - ripgrep\n      # The one the site needs.\n      - nodejs: 22\n      - python3: 3.10\n  - ./dev\n";
        let t = convert(yaml, "user", "ada").unwrap();
        assert_eq!(t, "from cask import {\n\tghostty\n\tzed\n}\nfrom nixpkgs import {\n\tripgrep\n\tnodejs\n\tpython3\n}\nfrom . import dev\n\nuser ada {\n\tpackages {\n\t\tghostty  // the terminal\n\t\tzed\n\t\tripgrep\n\t\t// The one the site needs.\n\t\tnodejs 22\n\t\tpython3 3.10\n\t\tdev\n\t}\n}\n");
    }

    #[test]
    fn a_file_with_its_comments() {
        let yaml = "# Ada's setup.\n# On every computer.\npackages:\n  - ripgrep   # for grep\n  # Editors.\n  - vim\n  - python3: 3.10\n  - github:shiolabs/nami-packages/packages/atuin\n  - ../shared/packages/lint\n  - git:   # mine\n      ~/.gitconfig:\n        user:\n          name: Ada Lovelace  # me\n  # More to come.\n\n# What's no one package's.\nenv:\n  EDITOR: vim\n  LEVEL: 010\n\nfiles:\n  ~/bin/hi:\n    mode: \"0755\"\n    content: |\n      #!/bin/sh\n      # Not a comment of this file.\n      echo hi\n  # One line.\n  ~/.x: |\n    a # b\nhistory: 10\n# The end.\n";
        let want = "// Ada's setup.\n// On every computer.\nfrom nixpkgs import {\n\tripgrep\n\tvim\n\tpython3\n\tgit\n}\nfrom github.com/shiolabs/nami-packages import atuin\nfrom ../shared/packages import lint\n\nuser ada {\n\tpackages {\n\t\tripgrep  // for grep\n\t\t// Editors.\n\t\tvim\n\t\tpython3 3.10\n\t\tatuin\n\t\tlint\n\t\tgit {  // mine\n\t\t\t~/.gitconfig {\n\t\t\t\tuser {\n\t\t\t\t\tname \"Ada Lovelace\"  // me\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t\t// More to come.\n\t}\n\n\t// What's no one package's.\n\tenvironment {\n\t\tEDITOR \"vim\"\n\t\tLEVEL \"010\"\n\t}\n\n\tfiles {\n\t\t~/bin/hi {\n\t\t\tmode \"0755\"\n\t\t\tcontent `\n\t\t\t\t#!/bin/sh\n\t\t\t\t# Not a comment of this file.\n\t\t\t\techo hi\n\t\t\t\t`\n\t\t}\n\t\t// One line.\n\t\t~/.x `\n\t\t\ta # b\n\t\t\t`\n\t}\n\thistory 10\n}\n// The end.\n";
        let got = convert(yaml, "user", "ada").unwrap();
        assert_eq!(got, want, "\n{got}");
    }

    #[test]
    fn what_cant_be_said_the_same_stays() {
        assert_eq!(convert("name: a\nversion: \"1\"\nruntime-deps:\n  - wayland\n", "package", "a").unwrap(), "from nixpkgs import wayland\n\npackage a {\n\tversion 1\n\truntime-requires {\n\t\twayland\n\t}\n}\n");
        assert_eq!(convert("name: a\nversion: \"1\"\nbuild-deps:\n  - cmake  # builds it\ndeps:\n  - zlib\n  - cmake\n", "package", "x").unwrap(), "from nixpkgs import {\n\tcmake\n\tzlib\n}\n\npackage a {\n\tversion 1\n\trequires {\n\t\tcmake  // builds it\n\t\tzlib\n\t}\n}\n");
        assert_eq!(convert("", "user", "ada").unwrap(), "user ada {\n}\n");
        assert_eq!(convert("says hi:\n  run: hello\n  expect: ^Hello\n", "test", "").unwrap(), "test \"says hi\" {\n\tcommand \"hello\"\n\texpect \"^Hello\"\n}\n");
    }

    /// Every real file (NAMI_CONVERT: folders with them): the same value, and every comment there.
    #[test]
    #[ignore]
    fn every_real_file() {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
                if e.is_dir() { walk(&e, out) } else { out.push(e) }
            }
        }
        let mut files = Vec::new();
        for d in std::env::var("NAMI_CONVERT").unwrap().split(':') {
            walk(Path::new(d), &mut files);
        }
        let (mut n, mut bad) = (0, Vec::new());
        for f in files {
            let kind = match f.file_name().unwrap().to_str().unwrap() {
                "package.nami.yaml" => "package",
                "checks.nami.yaml" => "test",
                "system.nami.yaml" => "system",
                "user.nami.yaml" => "user",
                "project.nami.yaml" => "project",
                n if n.ends_with(".nami.yaml") && f.parent().is_some_and(|d| d.ends_with("services")) => "service",
                _ => continue,
            };
            n += 1;
            let text = std::fs::read_to_string(&f).unwrap();
            let folder = f.parent().and_then(|d| d.file_name()).unwrap().to_string_lossy().into_owned();
            // (nami-packages' own docker isn't nami's.)
            let folder = if f.to_string_lossy().contains("nami-lang") { "x".into() } else { folder };
            match convert(&text, kind, &folder) {
                Err(e) => bad.push(format!("{}: {e:#}", f.display())),
                Ok(new) => {
                    let (_, texts) = places(&text).unwrap();
                    for (i, l) in text.lines().enumerate().filter(|(i, _)| !texts.iter().any(|(a, b)| i + 1 > *a && i + 1 <= *b)) {
                        let c = if l.trim_start().starts_with('#') { Some(l.trim()) } else { crate::config_edit::comment_start(l).map(|c| l[c..].trim()) };
                        if let Some(c) = c.filter(|c| !new.contains(&format!("//{}", &c[1..]))) {
                            bad.push(format!("{}:{}: lost {c}", f.display(), i + 1));
                        }
                    }
                }
            }
        }
        println!("{n} files, {} wrong", bad.len());
        assert!(bad.is_empty(), "{}", bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }
}
