//! Changing a file by what it should say: [`put`] takes the text and the value it's to have, and
//! changes the lines that differ, no others. Its comments, order and layout stay. (A lens, as
//! programming-language research calls it: what's read back is what was put, and putting back
//! what was read changes nothing. The tests hold it to both, on every real file.)

use super::*;

/// The words that name the package a part of the computer is.
const PICKS: [&str; 7] = ["desktop", "login-screen", "kernel", "compositor", "shell", "lock-screen", "notifications"];

/// Lines `from..to` (from 0) become `with`.
struct Change {
    from: usize,
    to: usize,
    with: Vec<String>,
}

struct Editor<'a> {
    lines: Vec<&'a str>,
    /// Each line's trailing comment, `  // mine`, with the space before it.
    comments: Vec<&'a str>,
    /// One step of indentation, as the file has it.
    step: String,
    /// The file's, and those what's new needs (on no line yet).
    imports: Vec<Import>,
    changes: Vec<Change>,
    kind: String,
    title: String,
    /// The imports that `on` blocks this edit leaves as they are have.
    kept: std::collections::HashSet<String>,
}

/// `text` as the value `want`, in nami's keys (as [`from_str`] gives them). What an `on` block that
/// holds here has is changed there; what's new goes in the block's own lines; and an `on` block for
/// other computers stays as it is.
pub fn put(text: &str, want: &Value) -> Result<String, Mistake> {
    write(text, want, false)
}

/// The same for all of the file, as [`super::raw`] gives it: its `on` blocks each under its condition.
#[allow(dead_code)] // (nami sync's.)
pub fn put_raw(text: &str, want: &Value) -> Result<String, Mistake> {
    write(text, want, true)
}

/// A package from before a desktop was four roles, `provides desktop { session ... lock-command ... }`,
/// as it's written now: a desktop, that is its own compositor and lock screen. None when it isn't
/// one. (Which package is its shell and its notifications, the old form didn't say.)
pub fn desktop_roles(text: &str) -> Result<Option<String>, Mistake> {
    let mut v = super::raw(text)?;
    let mut changed = false;
    let mut split = |m: &mut Mapping| {
        let Some(Value::Mapping(roles)) = m.get_mut("provides") else { return };
        let Some(Value::Mapping(was)) = roles.get("desktop").cloned() else { return };
        if was.is_empty() {
            return;
        }
        let mut now = Mapping::new();
        for (k, v) in std::mem::take(roles) {
            if k != "desktop" {
                now.insert(k, v);
                continue;
            }
            now.insert(k, Value::Mapping(Mapping::new()));
            for (old, role, new) in [("session", "compositor", "session"), ("lock-command", "lock-screen", "command")] {
                if let Some(said) = was.get(old) {
                    now.insert(role.into(), Value::Mapping([(new.into(), said.clone())].into_iter().collect()));
                }
            }
        }
        *roles = now;
        changed = true;
    };
    if let Value::Mapping(m) = &mut v {
        split(m);
        m.iter_mut().filter(|(k, _)| k.as_str().is_some_and(super::is_on)).filter_map(|(_, v)| v.as_mapping_mut()).for_each(split);
    }
    if changed { put_raw(text, &v).map(|now| Some(with_comments_of(text, now))) } else { Ok(None) }
}

/// `now`, with the comments `was` had in its `provides desktop { }`: each on or above the line that
/// says the same.
fn with_comments_of(was: &str, now: String) -> String {
    let mut found: Vec<(&str, Vec<String>, String)> = Vec::new();
    let (mut inside, mut above) = (false, Vec::new());
    for l in was.lines() {
        let said = l.trim();
        if !inside {
            inside = said.starts_with("provides desktop {") || said.starts_with("desktop {");
        } else if said.starts_with("//") {
            above.push(said.to_string());
        } else if said.starts_with('}') {
            inside = false;
            if let Some(last) = found.last_mut().filter(|_| !above.is_empty()) {
                last.1.append(&mut above);
            }
        } else if let Some(key) = [("session", "session "), ("lock-command", "command ")].iter().find(|(old, _)| said.split_whitespace().next() == Some(old)).map(|k| k.1) {
            // (After the value: a command can have // in it, as an address has.)
            let after = said.rfind('"').map_or(0, |i| i + 1);
            let beside = said[after..].find("//").map(|i| said[after + i..].to_string()).unwrap_or_default();
            found.push((key, std::mem::take(&mut above), beside));
        }
    }
    if found.iter().all(|f| f.1.is_empty() && f.2.is_empty()) {
        return now;
    }
    let mut out = String::new();
    let mut within = false;
    for l in now.lines() {
        let said = l.trim();
        within |= said.starts_with("compositor {") || said.starts_with("lock-screen {");
        let at = found.iter().position(|f| within && said.starts_with(f.0));
        let Some((_, above, beside)) = at.map(|i| found.remove(i)) else {
            out += &format!("{l}\n");
            continue;
        };
        within = false;
        let pad = &l[..l.len() - l.trim_start().len()];
        above.iter().for_each(|c| out += &format!("{pad}{c}\n"));
        out += &if beside.is_empty() { format!("{l}\n") } else { format!("{l}  {beside}\n") };
    }
    out
}

fn write(text: &str, want: &Value, raw: bool) -> Result<String, Mistake> {
    let f = file(text)?;
    let Value::Mapping(want) = want else { return Err(mistake(1, "a file is settings")) };
    let part = |m: Mapping| {
        let mut v = Value::Mapping(m);
        normal(&mut v);
        let Value::Mapping(mut m) = v else { return Mapping::new() };
        inner_words(&mut m, true);
        m
    };
    let on = |k: &Value| k.as_str().is_some_and(|k| raw && super::is_on(k));
    let theirs: Vec<(String, Mapping)> = want.iter().filter(|(k, _)| on(k)).map(|(k, v)| (k.as_str().unwrap_or_default().to_string(), part(v.as_mapping().cloned().unwrap_or_default()))).collect();
    let want = &part(want.iter().filter(|(k, _)| !on(k)).map(|(k, v)| (k.clone(), v.clone())).collect());
    let lines: Vec<&str> = text.lines().collect();
    let mut comments = vec![""; lines.len()];
    for (i, end) in tokens(text)?.windows(2).filter(|w| w[1].token == Token::End && w[0].token != Token::End).map(|w| (w[0].end - 1, w[0].to)) {
        comments[i] = lines[i].get(end..).filter(|c| c.trim_start().starts_with("//")).unwrap_or("");
    }
    let step = lines.iter().map(|l| &l[..l.len() - l.trim_start().len()]).find(|p| !p.is_empty()).unwrap_or("\t").to_string();
    let kept = match raw {
        true => Default::default(),
        false => f.sections.iter().flat_map(|s| s.on.iter().filter(|b| !b.on.holds(&s.facts()))).flat_map(|b| b.uses.iter().cloned()).collect(),
    };
    let mut e = Editor { lines, comments, step, imports: f.imports, changes: Vec::new(), kind: f.sections.first().map(|s| s.kind.clone()).unwrap_or_default(), title: f.sections.first().map(|s| s.title.clone()).unwrap_or_default(), kept };
    if f.sections.iter().all(|s| s.kind == "test") {
        e.tests(&f.sections, want)?;
    } else {
        let all: Vec<&Mapping> = std::iter::once(want).chain(theirs.iter().map(|(_, m)| m)).collect();
        e.needed(&f.direct, &all);
        for s in &f.sections {
            e.section(s, want, raw.then_some(&theirs))?;
        }
        e.unused(&all);
    }
    Ok(e.written())
}

/// nami's keys, as the words they are here.
fn in_words(m: Mapping) -> Mapping {
    m.into_iter().map(|(k, v)| (k.as_str().and_then(|k| YAML.iter().find(|(_, y)| *y == k)).map_or(k.clone(), |(here, _)| (*here).into()), v)).collect()
}

/// `want` shared out over the parts of a block that make it (its own lines first, then each `on` that
/// holds): `held`, which are `was` together. Each keeps what it has of it, a change goes where the
/// thing is, and what no part has goes in the one at `home`.
fn share(path: &[&str], want: Option<&Value>, was: Option<&Value>, held: &[Option<&Value>], home: usize) -> Vec<Option<Value>> {
    let mut out: Vec<Option<Value>> = vec![None; held.len()];
    let Some(want) = want else { return out };
    if Some(want) == was {
        return held.iter().map(|h| h.cloned()).collect();
    }
    if held.iter().all(Option::is_none) {
        out[home] = Some(want.clone());
        return out;
    }
    let all = |is: fn(&Value) -> bool| held.iter().flatten().all(|h| is(h));
    let set = path.split_last().is_some_and(|(k, of)| holds_set(of, k) || of.is_empty() && *k == "desktop");
    match want {
        Value::Mapping(w) if !w.is_empty() && all(Value::is_mapping) => {
            let mut parts = vec![Mapping::new(); held.len()];
            for (k, v) in w {
                let inner: Vec<&str> = path.iter().copied().chain([k.as_str().unwrap_or_default()]).collect();
                let theirs: Vec<Option<&Value>> = held.iter().map(|h| h.and_then(|h| h.get(k))).collect();
                for (part, v) in parts.iter_mut().zip(share(&inner, Some(v), was.and_then(|w| w.get(k)), &theirs, home)) {
                    v.map(|v| part.insert(k.clone(), v));
                }
            }
            for ((o, part), h) in out.iter_mut().zip(parts).zip(held) {
                *o = (!part.is_empty() || h.and_then(Value::as_mapping).is_some_and(Mapping::is_empty)).then_some(Value::Mapping(part));
            }
        }
        Value::Sequence(w) if set && !w.is_empty() && all(Value::is_sequence) => {
            let mut parts: Vec<Vec<Value>> = vec![Vec::new(); held.len()];
            let find = |v: Option<&Value>, n: &str| v.and_then(Value::as_sequence).into_iter().flatten().find(|v| member_name(v).as_deref() == Some(n)).cloned();
            for v in w {
                let name = member_name(v).unwrap_or_default();
                let theirs: Vec<Option<Value>> = held.iter().map(|h| find(*h, &name)).collect();
                let Some(first) = theirs.iter().position(Option::is_some) else {
                    parts[home].push(v.clone());
                    continue;
                };
                if find(was, &name).as_ref() == Some(v) {
                    parts.iter_mut().zip(theirs).for_each(|(p, t)| p.extend(t));
                    continue;
                }
                // Its version and its settings, each where they are. (`nodejs 22` is `version 22`.)
                let its = |v: &Value| one(v).map(|(_, v)| v.clone()).filter(|v| !v.is_null()).map(|v| if v.is_mapping() { v } else { Value::Mapping([("version".into(), v)].into_iter().collect()) });
                let had: Vec<Option<Value>> = theirs.iter().map(|t| t.as_ref().and_then(its)).collect();
                let inner: Vec<&str> = path.iter().copied().chain([name.as_str()]).collect();
                let given = share(&inner, its(v).as_ref(), find(was, &name).as_ref().and_then(its).as_ref(), &had.iter().map(Option::as_ref).collect::<Vec<_>>(), first);
                let short = one(v).is_some_and(|(_, v)| !v.is_mapping());
                for (i, g) in given.into_iter().enumerate().filter(|(i, _)| theirs[*i].is_some()) {
                    let short = short || theirs[i].as_ref().and_then(one).is_some_and(|(_, v)| !v.is_mapping());
                    parts[i].push(match g {
                        None => name.as_str().into(),
                        Some(Value::Mapping(m)) if short && m.len() == 1 && m.contains_key("version") => Value::Mapping([(name.as_str().into(), m["version"].clone())].into_iter().collect()),
                        Some(g) => Value::Mapping([(name.as_str().into(), g)].into_iter().collect()),
                    });
                }
            }
            for ((o, part), h) in out.iter_mut().zip(parts).zip(held) {
                *o = (!part.is_empty() || h.and_then(Value::as_sequence).is_some_and(Vec::is_empty)).then_some(Value::Sequence(part));
            }
        }
        _ => {
            for (o, _) in out.iter_mut().zip(held).filter(|(_, h)| h.is_some()) {
                *o = Some(want.clone());
            }
        }
    }
    out
}

fn member_name(v: &Value) -> Option<String> {
    crate::yaml_text::scalar_text(v).or_else(|| one(v).map(|(k, _)| k.to_string()))
}

/// Where each thing in the file is: its path (a set's names as `- name`, all in nami's keys), and
/// the lines it's on. What's in an `on` block that holds here is where it would be without; what
/// both have is the block's own line.
pub fn places(text: &str) -> Result<Vec<(Vec<String>, usize, usize)>, Mistake> {
    let f = file(text)?;
    let mut out = own_places(&f)?;
    for s in f.sections.iter().filter(|s| !s.on.is_empty()) {
        let here = s.facts();
        for b in s.on.iter().filter(|b| b.on.holds(&here)) {
            for p in places_of(&s.kind, &[], &b.rows)? {
                if !out.iter().any(|(o, _, _)| *o == p.0) {
                    out.push(p);
                }
            }
        }
    }
    Ok(out)
}

/// [`places`] of the file's own lines, without its `on` blocks.
pub(super) fn own_places(f: &File) -> Result<Vec<(Vec<String>, usize, usize)>, Mistake> {
    let mut out = Vec::new();
    for s in &f.sections {
        let Node::Rows(of) = &s.body else { continue };
        if s.kind == "test" {
            let at = vec![s.title.clone()];
            out.push((at.clone(), s.line, s.end));
            out.extend(places_of("", &at, of)?);
        } else {
            out.extend(places_of(&s.kind, &[], of)?);
        }
    }
    Ok(out)
}

/// The places of a block's lines, `at` where it is.
pub(super) fn places_of(kind: &str, at: &[String], of: &[Row]) -> Result<Vec<(Vec<String>, usize, usize)>, Mistake> {
    fn rows(kind: &str, path: &[&str], at: &[String], of: &[Row], out: &mut Vec<(Vec<String>, usize, usize)>) {
        for r in of {
            let k = super::text(&r.name).unwrap_or_default();
            let mut at = at.to_vec();
            at.push(match path {
                [] if !kind.is_empty() => yaml_key(k).to_string(),
                ["services", _] | ["services", _, "macos"] if k == "environment" => "env".to_string(),
                ["users", _] if k == "exclude" => "without".to_string(),
                _ => k.to_string(),
            });
            out.push((at.clone(), r.line, r.end));
            let inner: Vec<&str> = path.iter().copied().chain([k]).collect();
            match r.values.first() {
                Some(Node::Rows(of)) if holds_set(path, k) => {
                    for m in of {
                        let n = super::text(&m.name).unwrap_or_default();
                        let mut at = at.clone();
                        at.push(format!("- {n}"));
                        out.push((at.clone(), m.line, m.end));
                        if let Some(Node::Rows(of)) = m.values.first() {
                            let its: Vec<&str> = inner.iter().copied().chain([n]).collect();
                            rows("", &its, &at, of, out);
                        }
                    }
                }
                // (A person's one key, on its line.)
                Some(v) if holds_set(path, k) && super::text(v).is_some() => {
                    let mut at = at.clone();
                    at.push(format!("- {}", super::text(v).unwrap_or_default()));
                    out.push((at, r.line, r.end));
                }
                Some(Node::Rows(of)) => rows(kind, &inner, &at, of, out),
                Some(Node::List(items)) => {
                    for (i, x) in items.iter().enumerate() {
                        let mut at = at.clone();
                        // (As convert.rs finds the comments of a list at the top.)
                        at.push(match super::text(&x.node).filter(|_| path.is_empty() && holds_list(path, k)) {
                            Some(n) => format!("- {n}"),
                            None => format!("- {i}"),
                        });
                        out.push((at.clone(), x.line, x.end));
                        if let Node::Rows(of) = &x.node {
                            rows("", &["-"], &at, of, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    let (tests, of) = split_tests(of)?;
    for (title, r) in tests {
        let at: Vec<String> = at.iter().cloned().chain(["test".to_string(), title]).collect();
        out.push((at.clone(), r.line, r.end));
        if let Some(Node::Rows(inner)) = r.values.get(1) {
            for l in inner {
                let k = super::text(&l.name).unwrap_or_default();
                out.push((at.iter().cloned().chain([if k == "command" { "run" } else { k }.to_string()]).collect(), l.line, l.end));
            }
        }
    }
    rows(kind, &[], at, &of, &mut out);
    Ok(out)
}

impl Editor<'_> {
    fn indent(&self, line: usize) -> String {
        let l = self.lines[line - 1];
        l[..l.len() - l.trim_start().len()].to_string()
    }

    fn change(&mut self, from: usize, to: usize, with: Vec<String>) {
        self.changes.push(Change { from: from - 1, to, with });
    }

    fn written(mut self) -> String {
        // (From the end, so the lines before stay where they are; what's added at one place in order.)
        self.changes.sort_by_key(|c| (c.from, c.to));
        let mut lines: Vec<String> = self.lines.iter().map(|l| l.to_string()).collect();
        for c in self.changes.into_iter().rev() {
            lines.splice(c.from..c.to, c.with);
        }
        let mut out = lines.join("\n");
        out.push('\n');
        out
    }

    /// `raw`: what each `on` block is to have, by its condition; None: `want` is all of it here.
    fn section(&mut self, s: &Section, want: &Mapping, raw: Option<&Vec<(String, Mapping)>>) -> Result<(), Mistake> {
        let Node::Rows(rows) = &s.body else { return Ok(()) };
        let mut want = want.clone();
        let (tests, rows) = split_tests(rows)?;
        let rows = &rows;
        let want_tests = if s.kind == "package" { want.shift_remove("test") } else { None };
        let want_tests = want_tests.and_then(|t| t.as_mapping().cloned()).unwrap_or_default();
        // (Worked out from what it requires, when it's made ready elsewhere.)
        if is_ready_made(&want) {
            want.shift_remove("runtime-deps");
        }
        let key = titled(&s.kind, |k| want.contains_key(yaml_key(k)));
        if key.is_some_and(|k| !want.contains_key(k)) && !s.title.is_empty() {
            if !NAMELESS.contains(&&*s.kind) {
                return Err(hinted(s.line, format!("a {} always has a name", s.kind), "Give it another instead."));
            }
            let l = self.lines[s.line - 1];
            self.change(s.line, s.line, vec![format!("{}{}", &l[..s.title_at.0], l[s.title_at.1..].trim_start())]);
        }
        if let Some(Value::String(title)) = key.and_then(|k| want.shift_remove(k)).filter(|t| *t != s.title) {
            let l = self.lines[s.line - 1];
            // (Without one, that's where its `{` is.)
            let l = if s.title.is_empty() { format!("{}{} {}", &l[..s.title_at.0], name(&title), &l[s.title_at.0..]) } else { format!("{}{}{}", &l[..s.title_at.0], name(&title), &l[s.title_at.1..]) };
            if s.line == s.end {
                return self.one_line(s, rows, &want, &l);
            }
            self.change(s.line, s.line, vec![l]);
        }
        let mut want = in_words(want);
        // What each `on` block is to have: lines, and a package's tests.
        let mut theirs: Vec<(&on::Branch, Option<Mapping>)> = Vec::new();
        let mut elsewhere: Vec<String> = Vec::new();
        if let Some(raw) = raw {
            theirs = s.on.iter().map(|b| (b, raw.iter().find(|(k, _)| *k == b.on.to_string()).map(|(_, m)| in_words(m.clone())))).collect();
        } else if !s.on.is_empty() {
            let here = s.facts();
            let value = |rows: &[Row]| settings(&split_tests(rows)?.1, &|name, n, line| word(&s.kind, name, n, line));
            let on: Vec<&on::Branch> = s.on.iter().filter(|b| b.on.holds(&here)).collect();
            let mut held = vec![value(rows)?];
            for b in &on {
                held.push(value(&b.rows)?);
                elsewhere.extend(split_tests(&b.rows)?.0.into_iter().map(|(t, _)| t));
            }
            let was = value(&s.rows_on(&here)?)?;
            let mut parts = share(&[], Some(&Value::Mapping(want)), Some(&was), &held.iter().map(Some).collect::<Vec<_>>(), 0).into_iter().map(|v| match v {
                Some(Value::Mapping(m)) => m,
                _ => Mapping::new(),
            });
            want = parts.next().unwrap_or_default();
            theirs = on.into_iter().zip(parts).map(|(b, m)| (b, Some(m))).collect();
            for (b, m) in &mut theirs {
                let tests: Mapping = split_tests(&b.rows)?.0.iter().filter_map(|(t, _)| Some((t.as_str().into(), want_tests.get(t.as_str())?.clone()))).collect();
                if let Some(m) = m.as_mut().filter(|_| !tests.is_empty()) {
                    m.insert("test".into(), tests.into());
                }
            }
        }
        if s.line == s.end && s.on.is_empty() && raw.is_none_or(|r| r.is_empty()) {
            let l = self.lines[s.line - 1].to_string();
            return self.one_line(s, rows, &want, &l);
        }
        if s.line == s.end {
            return Err(hinted(s.line, "this block is on one line, with an on in it", "Write each thing on a line of its own."));
        }
        // (New lines go above the `on` blocks that end the block, and what's said of the first.)
        let mut closed = s.end;
        let last = rows.iter().map(|r| r.end).chain(tests.iter().map(|(_, r)| r.end)).max().unwrap_or(s.line);
        if let Some(first) = s.on.iter().map(|b| b.line).filter(|l| *l > last).min() {
            closed = first;
            while closed - 1 > last && (self.lines[closed - 2].trim().is_empty() || self.lines[closed - 2].trim_start().starts_with("//")) {
                closed -= 1;
            }
        }
        self.rows(&s.kind, &[], rows, &want, s.line, closed)?;
        for (b, want) in &theirs {
            self.branch(s, b, want.as_ref())?;
        }
        let new: Vec<&(String, Mapping)> = raw.into_iter().flatten().filter(|(k, _)| !s.on.iter().any(|b| b.on.to_string() == *k)).collect();
        for (k, m) in new {
            let pad = self.step.clone();
            let mut with = vec![format!("{pad}{k} {{")];
            with.extend(self.lines_of(&s.kind, &in_words(m.clone()), &format!("{pad}{pad}"))?);
            with.push(format!("{pad}}}"));
            self.changes.push(Change { from: s.end - 1, to: s.end - 1, with });
        }
        for (title, r) in &tests {
            match want_tests.get(title.as_str()) {
                None => self.change(r.line, r.end, Vec::new()),
                Some(v) if *v == super::a_test(title, &r.values[1], r.line)? => {}
                Some(v) => {
                    let with = self.a_test(title, v, &self.indent(r.line))?;
                    self.change(r.line, r.end, with);
                }
            }
        }
        let mut with = Vec::new();
        for (k, v) in want_tests.iter().filter(|(k, _)| !tests.iter().map(|(t, _)| t).chain(&elsewhere).any(|t| *k == &Value::from(t.as_str()))) {
            with.extend(self.a_test(k.as_str().unwrap_or_default(), v, &self.step.clone())?);
        }
        if !with.is_empty() {
            self.changes.push(Change { from: closed - 1, to: closed - 1, with });
        }
        Ok(())
    }

    /// The lines of a block's settings, and a package's tests, written out from `pad` in.
    fn lines_of(&self, kind: &str, want: &Mapping, pad: &str) -> Result<Vec<String>, Mistake> {
        if kind != "package" {
            return self.new_settings(kind, want, pad);
        }
        let mut out = Vec::new();
        for (k, v) in want {
            match (k.as_str().unwrap_or_default(), v) {
                ("test", Value::Mapping(tests)) if kind == "package" => {
                    for (t, v) in tests {
                        out.extend(self.a_test(t.as_str().unwrap_or_default(), v, pad)?);
                    }
                }
                (k, v) => out.extend(self.setting(kind, &[], k, v, pad, None)?),
            }
        }
        Ok(out)
    }

    /// An `on` block as `want`; None: it goes.
    fn branch(&mut self, s: &Section, b: &on::Branch, want: Option<&Mapping>) -> Result<(), Mistake> {
        let Some(want) = want else {
            self.change(b.line, b.end, Vec::new());
            return Ok(());
        };
        let (tests, rows) = split_tests(&b.rows)?;
        let mut had = settings(&rows, &|name, n, line| word(&s.kind, name, n, line))?;
        if let (Value::Mapping(m), false) = (&mut had, tests.is_empty()) {
            let tests = tests.iter().map(|(t, r)| Ok((t.as_str().into(), super::a_test(t, &r.values[1], r.line)?))).collect::<Result<Mapping, Mistake>>()?;
            m.insert("test".into(), tests.into());
        }
        if had.as_mapping() == Some(want) {
            return Ok(());
        }
        let pad = self.indent(b.line);
        // One on a line, or with other tests: written out.
        if b.line == b.end || had.get("test") != want.get("test") {
            let mut with = vec![format!("{pad}{} {{", b.on)];
            with.extend(self.lines_of(&s.kind, want, &format!("{pad}{}", self.step))?);
            with.push(format!("{pad}}}{}", self.comments[b.end - 1]));
            self.change(b.line, b.end, with);
            return Ok(());
        }
        let want: Mapping = want.iter().filter(|(k, _)| tests.is_empty() || *k != "test").map(|(k, v)| (k.clone(), v.clone())).collect();
        self.rows(&s.kind, &[], &rows, &want, b.line, b.end)
    }

    /// `user ada { }`: written out when it gets something.
    fn one_line(&mut self, s: &Section, rows: &[Row], want: &Mapping, line: &str) -> Result<(), Mistake> {
        let had = settings(rows, &|name, n, line| word(&s.kind, name, n, line))?;
        if had == Value::Mapping(want.clone()) {
            self.change(s.line, s.line, vec![line.to_string()]);
            return Ok(());
        }
        let mut with = vec![format!("{} {{", line[..line.find('{').unwrap_or(line.len())].trim_end())];
        with.extend(self.new_settings(&s.kind, want, &self.step)?);
        with.push("}".into());
        self.change(s.line, s.line, with);
        Ok(())
    }

    /// A computer's desktop and the roles it has other packages for, where they're written as one
    /// block or are to be: what's left of `rows` and `want` for the lines beside it.
    fn desktop(&mut self, rows: &[Row], want: &Mapping) -> Result<(Vec<Row>, Mapping), Mistake> {
        let is_role = |r: &Row| text(&r.name).is_some_and(|k| ROLES.contains(&k));
        let as_it_was = || (rows.to_vec(), want.clone());
        let Some(d) = rows.iter().find(|r| text(&r.name) == Some("desktop")) else { return Ok(as_it_was()) };
        let roles: Vec<(&str, &Value)> = ROLES.iter().filter_map(|k| Some((*k, want.get(*k)?))).collect();
        let one = match want.get("desktop") {
            Some(Value::String(s)) => Some(s.as_str()),
            Some(Value::Sequence(l)) => match l.as_slice() {
                [Value::String(s)] => Some(s.as_str()),
                _ => None,
            },
            _ => None,
        };
        let pad = self.indent(d.line);
        let Some((from, to)) = d.of_desktop else {
            // (With a role on a line of its own, from before 0.53, one more is another such line.)
            let (Some(desktop), [_, ..], false, true) = (one, roles.as_slice(), rows.iter().any(is_role), matches!(d.values.as_slice(), [Node::Word(_) | Node::Text(_)])) else { return Ok(as_it_was()) };
            let mut with = self.desktop_block(desktop, &roles, &pad)?;
            with[0].push_str(self.comments[d.line - 1]);
            self.change(d.line, d.end, with);
            return Ok(without_desktop(rows, want));
        };
        let its: Vec<&Row> = rows.iter().filter(|r| is_role(r) && r.of_desktop.is_some()).collect();
        let said = |r: &Row| r.values.first().and_then(text).map(String::from);
        if one.map(String::from) == said(d) && roles.len() == its.len() && its.iter().all(|r| roles.iter().any(|(k, v)| text(&r.name) == Some(*k) && v.as_str().map(String::from) == said(r))) {
            return Ok(without_desktop(rows, want));
        }
        let (Some(desktop), [_, ..], true) = (one, roles.as_slice(), to > from) else {
            let comment = self.comments[from - 1];
            let mut with = match (one, roles.as_slice()) {
                (Some(desktop), [_, ..]) => self.desktop_block(desktop, &roles, &pad)?,
                _ => {
                    let mut with = match want.get("desktop") {
                        Some(v) => self.setting("system", &[], "desktop", v, &pad, None)?,
                        None => Vec::new(),
                    };
                    for (k, v) in &roles {
                        with.extend(self.setting("system", &[], k, v, &pad, None)?);
                    }
                    with
                }
            };
            if let Some(l) = with.first_mut().filter(|_| want.contains_key("desktop")) {
                l.push_str(comment);
            }
            self.change(from, to, with);
            return Ok(without_desktop(rows, want));
        };
        if d.values.first().and_then(text) != Some(desktop) {
            let l = format!("{pad}desktop {} {{{}", name(&self.here("desktop", desktop)), self.comments[from - 1]);
            self.change(from, from, vec![l]);
        }
        for r in &its {
            let v = roles.iter().find(|(k, _)| text(&r.name) == Some(*k)).map(|(_, v)| *v);
            match v {
                None => self.change(r.line, r.end, Vec::new()),
                Some(v) if v.as_str() == r.values.first().and_then(text) => {}
                Some(v) => {
                    let mut with = self.setting("system", &[], text(&r.name).unwrap_or_default(), v, &self.indent(r.line), Some(r))?;
                    with[0].push_str(self.comments[r.end - 1]);
                    self.change(r.line, r.end, with);
                }
            }
        }
        let inner = its.last().map_or_else(|| format!("{pad}{}", self.step), |r| self.indent(r.line));
        let mut with = Vec::new();
        for (k, v) in roles.iter().filter(|(k, _)| !its.iter().any(|r| text(&r.name) == Some(*k))) {
            with.extend(self.setting("system", &[], k, v, &inner, None)?);
        }
        if !with.is_empty() {
            self.changes.push(Change { from: to - 1, to: to - 1, with });
        }
        Ok(without_desktop(rows, want))
    }

    /// `desktop namios-desktop { shell dux }`, from `pad` in.
    fn desktop_block(&self, desktop: &str, roles: &[(&str, &Value)], pad: &str) -> Result<Vec<String>, Mistake> {
        let mut out = vec![format!("{pad}desktop {} {{", name(&self.here("desktop", desktop)))];
        for (k, v) in roles {
            out.extend(self.setting("system", &[], k, v, &format!("{pad}{}", self.step), None)?);
        }
        out.push(format!("{pad}}}"));
        Ok(out)
    }

    /// The settings of a `kind` block, each new, from `pad` in.
    fn new_settings(&self, kind: &str, want: &Mapping, pad: &str) -> Result<Vec<String>, Mistake> {
        let roles: Vec<(&str, &Value)> = ROLES.iter().filter_map(|k| Some((*k, want.get(*k)?))).filter(|_| kind == "system").collect();
        let one = want.get("desktop").and_then(|d| match d {
            Value::Sequence(l) if l.len() == 1 => l[0].as_str(),
            d => d.as_str(),
        });
        let mut out = Vec::new();
        for (k, v) in want {
            let k = k.as_str().unwrap_or_default();
            match one.filter(|_| !roles.is_empty()) {
                Some(d) if k == "desktop" => out.extend(self.desktop_block(d, &roles, pad)?),
                Some(_) if ROLES.contains(&k) => {}
                _ => out.extend(self.setting(kind, &[], k, v, pad, None)?),
            }
        }
        Ok(out)
    }

    /// The settings of the block on lines `opened..=closed`, at `path` in its section.
    fn rows(&mut self, kind: &str, path: &[&str], rows: &[Row], want: &Mapping, opened: usize, closed: usize) -> Result<(), Mistake> {
        let (rest, want) = if kind == "system" && path.is_empty() { self.desktop(rows, want)? } else { (rows.to_vec(), want.clone()) };
        let (rows, want) = (&rest, &want);
        let mut had = std::collections::HashSet::new();
        for r in rows {
            let k = text(&r.name).unwrap_or_default();
            had.insert(k.to_string());
            let Some(want) = want.get(k) else {
                self.change(r.line, r.end, Vec::new());
                continue;
            };
            let Some(node) = r.values.first() else { continue };
            let is = if path.is_empty() { word(kind, k, node, r.line)? } else { under(path, k, node, r.line)? };
            if is == *want {
                continue;
            }
            let inner: Vec<&str> = path.iter().copied().chain([k]).collect();
            // `provides kernel {` has its role on the same line: another, or one more, is written anew.
            let short = |rows: &[Row]| kind == "package" && inner == ["provides"] && rows.iter().any(|x| x.line == r.line) && !one(want).is_some_and(|(k, _)| rows.iter().any(|x| text(&x.name) == Some(k)));
            let many = r.end > r.line && !matches!(node, Node::Rows(rows) if short(rows));
            match (node, want) {
                (Node::Rows(rows), Value::Sequence(want)) if many && holds_set(path, k) && !super::was_controls(path, k, node) => self.set(&inner, rows, want, r)?,
                (Node::Rows(rows), Value::Mapping(want)) if many && !want.is_empty() && !holds_set(path, k) => self.rows(kind, &inner, rows, want, r.line, r.end)?,
                (Node::List(items), Value::Sequence(want)) if many && !want.is_empty() => self.list(kind, path, items, want, r)?,
                _ => {
                    let mut with = self.setting(kind, path, k, want, &self.indent(r.line), Some(r))?;
                    let comment = self.comments[r.end - 1];
                    if !comment.is_empty() {
                        // (After the `{` or the backtick it opens with it would be the text's or lost at the end.)
                        let at = if with.len() == 1 || with[0].ends_with('{') { 0 } else { with.len() - 1 };
                        with[at].push_str(comment);
                    }
                    self.change(r.line, r.end, with);
                }
            }
        }
        let pad = rows.last().map(|r| self.indent(r.line)).unwrap_or_else(|| self.indent(opened) + &self.step);
        let mut with = Vec::new();
        let new: Mapping = want.iter().filter(|(k, _)| k.as_str().is_some_and(|k| !had.contains(k))).map(|(k, v)| (k.clone(), v.clone())).collect();
        if path.is_empty() {
            with = self.new_settings(kind, &new, &pad)?;
        } else {
            for (k, v) in &new {
                with.extend(self.setting(kind, path, k.as_str().unwrap_or_default(), v, &pad, None)?);
            }
        }
        // A new line's value starts where the line's before it does, when it can.
        if let (Some(last), [one]) = (rows.last().filter(|r| r.line == r.end && r.values.len() == 1 && r.end + 1 == closed), with.as_mut_slice()) {
            if let Some((name, value)) = one[pad.len()..].split_once(' ').filter(|_| last.value_from > last.name_to + 1 || last.name_to >= pad.len()) {
                let wide = last.value_from.saturating_sub(pad.len() + 1).max(name.len());
                *one = format!("{pad}{name:<wide$} {value}");
            }
        }
        if !with.is_empty() {
            self.changes.push(Change { from: closed - 1, to: closed - 1, with });
        }
        Ok(())
    }

    /// A set's lines: what's in it stays where it is, what's new goes last.
    fn set(&mut self, path: &[&str], rows: &[Row], want: &[Value], of: &Row) -> Result<(), Mistake> {
        let had: Vec<Value> = rows.iter().map(|r| member(path, r)).collect::<Result<_, _>>()?;
        let word = in_list(path);
        let (pairs, new) = matched(&had, want);
        let pad = rows.first().map(|r| self.indent(r.line)).unwrap_or_else(|| self.indent(of.line) + &self.step);
        // Control Center's tiles stand in the order they're written: in another, each goes with its
        // comments to where it stands now.
        if path == ["namios", "controls"] && !pairs.iter().flatten().copied().chain(new.iter().copied()).eq(want) {
            let called = |v: &Value| one(v).map(|(k, _)| k.to_string()).or_else(|| v.as_str().map(String::from));
            let mut with = Vec::new();
            for v in want {
                match had.iter().position(|h| called(h) == called(v)) {
                    Some(i) => {
                        let (above, r) = (if i == 0 { of.line } else { rows[i - 1].end }, &rows[i]);
                        with.extend(self.lines[above..r.line - 1].iter().map(|l| l.to_string()));
                        if had[i] == *v {
                            with.extend(self.lines[r.line - 1..r.end].iter().map(|l| l.to_string()));
                        } else {
                            let mut lines = self.member(path, v, &pad)?;
                            lines[0].push_str(self.comments[r.end - 1]);
                            with.extend(lines);
                        }
                    }
                    None => with.extend(self.member(path, v, &pad)?),
                }
            }
            let last = rows.last().map_or(of.line, |r| r.end);
            self.change(of.line + 1, last, with);
            return Ok(());
        }
        for (r, to) in rows.iter().zip(pairs) {
            let Some(to) = to else {
                self.change(r.line, r.end, Vec::new());
                continue;
            };
            if had[rows.iter().position(|o| o.line == r.line).unwrap_or_default()] == *to {
                continue;
            }
            // Its own settings, line by line, when that's what changed; its name alone, when it's that.
            if let (Some(Node::Rows(inner)), Some((k, Value::Mapping(m)))) = (r.values.first(), one(to)) {
                let alone = |n: &str| alone(&self.kind, &self.title, word, n).is_some();
                if r.end > r.line && !m.is_empty() && alone(k) == alone(text(&r.name).unwrap_or_default()) {
                    if k != text(&r.name).unwrap_or_default() {
                        let l = self.lines[r.line - 1];
                        self.change(r.line, r.line, vec![format!("{pad}{}{}", name(&self.here(word, k)), &l[r.name_to..])]);
                    }
                    let its: Vec<&str> = path.iter().copied().chain([k]).collect();
                    self.rows("", &its, inner, m, r.line, r.end)?;
                    continue;
                }
            }
            let mut with = self.member(path, to, &pad)?;
            with[0].push_str(self.comments[r.end - 1]);
            self.change(r.line, r.end, with);
        }
        let mut with = Vec::new();
        for v in new {
            with.extend(self.member(path, v, &pad)?);
        }
        if !with.is_empty() {
            self.changes.push(Change { from: of.end - 1, to: of.end - 1, with });
        }
        Ok(())
    }

    /// One place of a list: nami's own has names as they are, another program's its values.
    fn item(&self, ours: bool, v: &Value, pad: &str) -> Result<Vec<String>, Mistake> {
        match v.as_str().filter(|_| ours) {
            Some(s) => Ok(vec![name(s)]),
            None => self.value(v, pad),
        }
    }

    /// A list, one to a line. (Two on a line are written out anew.)
    fn list(&mut self, kind: &str, path: &[&str], items: &[Item], want: &[Value], of: &Row) -> Result<(), Mistake> {
        let ours = holds_list(path, text(&of.name).unwrap_or_default());
        let had: Vec<Value> = items.iter().map(|i| if ours { Ok(text(&i.node).unwrap_or_default().into()) } else { data(&i.node) }).collect::<Result<_, _>>()?;
        let apart = items.windows(2).all(|w| w[0].end < w[1].line) && items.iter().all(|i| i.line > of.line && i.end < of.end);
        let (pairs, new) = matched(&had, want);
        let pad = items.first().map(|r| self.indent(r.line)).unwrap_or_else(|| self.indent(of.line) + &self.step);
        if !apart {
            let k = text(&of.name).unwrap_or_default();
            let with = self.setting(kind, path, k, &Value::Sequence(want.to_vec()), &self.indent(of.line), Some(of))?;
            self.change(of.line, of.end, with);
            return Ok(());
        }
        // Another order: each place's own lines go where it goes now.
        if !pairs.iter().flatten().copied().chain(new.iter().copied()).eq(want) {
            let mut left: Vec<Option<&Value>> = had.iter().map(Some).collect();
            let mut with = Vec::new();
            for v in want {
                match left.iter().position(|h| *h == Some(v)) {
                    Some(i) => {
                        left[i] = None;
                        // (With the comments above it.)
                        let from = if i == 0 { items[0].line - 1 } else { items[i - 1].end };
                        with.extend(self.lines[from..items[i].end].iter().map(|l| l.to_string()));
                    }
                    None => {
                        let mut lines = self.item(ours, v, &pad)?;
                        lines[0].insert_str(0, &pad);
                        with.extend(lines);
                    }
                }
            }
            let (first, last) = (items[0].line, items[items.len() - 1].end);
            self.change(first, last, with);
            return Ok(());
        }
        for ((i, to), had) in items.iter().zip(pairs).zip(&had) {
            match to {
                None => self.change(i.line, i.end, Vec::new()),
                Some(to) if to == had => {}
                Some(to) => {
                    let mut with = self.item(ours, to, &pad)?;
                    with[0].insert_str(0, &pad);
                    let last = with.len() - 1;
                    with[last].push_str(self.comments[i.end - 1]);
                    self.change(i.line, i.end, with);
                }
            }
        }
        let mut with = Vec::new();
        for v in new {
            let mut lines = self.item(ours, v, &pad)?;
            lines[0].insert_str(0, &pad);
            with.extend(lines);
        }
        if !with.is_empty() {
            self.changes.push(Change { from: of.end - 1, to: of.end - 1, with });
        }
        Ok(())
    }

    fn tests(&mut self, sections: &[Section], want: &Mapping) -> Result<(), Mistake> {
        for s in sections {
            match want.get(s.title.as_str()) {
                None => self.change(s.line, s.end, Vec::new()),
                Some(v) if *v == super::a_test(&s.title, &s.body, s.line)? => {}
                Some(v) => {
                    let with = self.a_test(&s.title, v, "")?;
                    self.change(s.line, s.end, with);
                }
            }
        }
        let end = self.lines.len();
        let mut with = Vec::new();
        for (k, v) in want.iter().filter(|(k, _)| !sections.iter().any(|s| *k == &Value::from(s.title.as_str()))) {
            with.push(String::new());
            with.extend(self.a_test(k.as_str().unwrap_or_default(), v, "")?);
        }
        if !with.is_empty() {
            self.changes.push(Change { from: end, to: end, with });
        }
        Ok(())
    }

    fn a_test(&self, title: &str, v: &Value, pad: &str) -> Result<Vec<String>, Mistake> {
        let m = v.as_mapping().ok_or_else(|| mistake(1, format!("{title}: a test is a command and what it has to say")))?;
        let mut out = vec![format!("{pad}test {} {{", quote(title))];
        for (k, v) in m {
            let k = if k == "run" { "command" } else { k.as_str().unwrap_or_default() };
            out.extend(self.setting("", &["-"], k, v, &format!("{pad}{}", self.step), None)?);
        }
        out.push(format!("{pad}}}"));
        Ok(out)
    }

    /// Every package the file is to name: its address, what YAML has there, and under which word.
    fn named(&self, wants: &[&Mapping]) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = Vec::new();
        for n in wants.iter().flat_map(|w| self.named_in(w)) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    fn named_in(&self, want: &Mapping) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = Vec::new();
        let mut add = |word: &str, v: &Value| {
            let l: Vec<&Value> = v.as_sequence().map_or_else(|| vec![v], |l| l.iter().collect());
            for v in l {
                let group = one(v).is_some_and(|(k, v)| v.is_sequence() && SOURCES.contains(&k));
                if let Some(n) = v.as_str().or_else(|| one(v).map(|(k, _)| k)).filter(|_| !group) {
                    let n = if word == "extends" { versioned(n).map_or(n, |(n, _)| n) } else { n };
                    let address = address_of(&self.kind, word, n);
                    if !out.iter().any(|o| o.0 == address && o.2 == word) {
                        out.push((address, n.to_string(), word.to_string()));
                    }
                }
            }
        };
        for word in PACKAGES.iter().filter(|w| **w != "tools").chain((self.kind == "system").then_some(&"shell")) {
            if let Some(v) = want.get(yaml_key(word)) {
                add(word, v);
            }
        }
        if self.kind == "project" {
            // (Its own, said there, come from nowhere else.)
            let files: Vec<Value> = want.get("services").and_then(Value::as_sequence).into_iter().flatten().filter(|v| v.as_str().or_else(|| one(v).map(|(k, _)| k)).is_some_and(|n| n.contains('/') && n.ends_with(".nami") || n.starts_with("nami:"))).cloned().collect();
            add("services", &files.into());
            for m in want.get("services").and_then(Value::as_sequence).into_iter().flatten().filter_map(|v| one(v)?.1.as_mapping()) {
                m.get("packages").into_iter().for_each(|v| add("packages", v));
            }
        }
        for f in want.get("files").and_then(Value::as_mapping).into_iter().flatten().filter_map(|(_, f)| f.as_mapping()) {
            FILE_SETS.iter().filter_map(|k| f.get(*k)).filter(|v| v.is_sequence()).for_each(|v| add("tools", v));
        }
        out
    }

    /// The imports for what's new in the lists: from a source, a repository or a folder, by a name
    /// that's free. (What the file writes with its source in front already stays so.)
    fn needed(&mut self, direct: &std::collections::HashSet<String>, wants: &[&Mapping]) {
        let named = self.named(wants);
        let (kind, title) = (self.kind.clone(), self.title.clone());
        let is = |i: &Import, n: &(String, String, String)| i.address == n.0 || in_yaml(&kind, &title, &n.2, &i.address) == n.1;
        let mut taken: std::collections::HashSet<String> = self.imports.iter().filter(|i| self.kept.contains(&i.here) || named.iter().any(|n| is(i, n))).map(|i| i.here.clone()).collect();
        let mut new: Vec<(String, Vec<String>)> = Vec::new();
        for n in named {
            if direct.contains(&n.1) || self.imports.iter().any(|i| is(i, &n)) {
                continue;
            }
            let address = n.0;
            let Some((from, there, short)) = import_of(&address) else { continue };
            let source = from.trim_start_matches(['.', '/']).rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("other").to_string();
            let Some(here) = [short.clone(), format!("{short}-{source}"), there.clone()].into_iter().find(|h| bare(h) && !taken.contains(h)) else { continue };
            taken.insert(here.clone());
            let line = if here == own_name(&from, &there) { there } else { format!("{there} as {here}") };
            match new.iter_mut().find(|(f, _)| *f == from) {
                Some((_, l)) => l.push(line),
                None => new.push((from, vec![line])),
            }
            self.imports.push(Import { here, address, line: 0, all: (0, 0) });
        }
        // Where each goes: with the others from there, else a line of its own after the last.
        let old: Vec<Import> = self.imports.iter().filter(|i| i.line > 0).cloned().collect();
        let mut lines = Vec::new();
        for (from, names) in new {
            let same = old.iter().find(|i| self.lines[i.all.0 - 1].trim_start().strip_prefix("from ").and_then(|r| r.split_whitespace().next()) == Some(from.as_str()));
            match same {
                Some(i) if i.all.1 > i.all.0 => {
                    let with = names.iter().map(|n| format!("{}{n}", self.step)).collect();
                    self.changes.push(Change { from: i.all.1 - 1, to: i.all.1 - 1, with });
                }
                Some(i) if !self.changes.iter().any(|c| c.from == i.all.0 - 1) => {
                    let l = self.lines[i.all.0 - 1];
                    let (head, first) = l.split_once(" import ").unwrap_or((l, ""));
                    let mut with = vec![format!("{head} import {{"), format!("{}{}", self.step, first.trim())];
                    with.extend(names.iter().map(|n| format!("{}{n}", self.step)));
                    with.push("}".into());
                    self.change(i.all.0, i.all.0, with);
                }
                _ => match names.as_slice() {
                    [one] => lines.push(format!("from {from} import {one}")),
                    l => {
                        lines.push(format!("from {from} import {{"));
                        lines.extend(l.iter().map(|n| format!("{}{n}", self.step)));
                        lines.push("}".into());
                    }
                },
            }
        }
        if lines.is_empty() {
            return;
        }
        // (Below what the file says of itself at its top.)
        let said = self.lines.iter().take_while(|l| l.trim_start().starts_with("//")).count();
        let at = old.iter().map(|i| i.all.1).max().unwrap_or(said);
        if old.is_empty() && self.lines.get(at).is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        self.changes.push(Change { from: at, to: at, with: lines });
    }

    /// Imports nothing uses any more go, as an unused one is a mistake.
    fn unused(&mut self, wants: &[&Mapping]) {
        let named = self.named(wants);
        let listed = |i: &Import| self.kept.contains(&i.here) || named.iter().any(|n| i.address == n.0 || in_yaml(&self.kind, &self.title, &n.2, &i.address) == n.1);
        let gone: Vec<Import> = self.imports.iter().filter(|i| i.line > 0 && !listed(i)).cloned().collect();
        let mut whole = std::collections::BTreeSet::new();
        for i in &gone {
            let all = self.imports.iter().filter(|o| o.all == i.all).count();
            if gone.iter().filter(|o| o.all == i.all).count() == all {
                if whole.insert(i.all) {
                    self.change(i.all.0, i.all.1, Vec::new());
                }
            } else {
                self.change(i.line, i.line, Vec::new());
            }
        }
    }

    /// What `value` under `word` is called here: the name it's imported by, else as it is.
    fn here(&self, word: &str, value: &str) -> String {
        if !is_imported(&self.kind, word) {
            return value.to_string();
        }
        let address = address_of(&self.kind, word, value);
        self.imports.iter().find(|i| i.address == address || in_yaml(&self.kind, &self.title, word, &i.address) == value).map_or(value, |i| &i.here).to_string()
    }

    // ---------- writing what's new ----------

    /// `k` and its value, from `pad` in. `was`: the line it was, for the space before its value.
    fn setting(&self, kind: &str, path: &[&str], k: &str, v: &Value, pad: &str, was: Option<&Row>) -> Result<Vec<String>, Mistake> {
        let gap = was.filter(|r| r.value_from > r.name_to).map_or(1, |r| r.value_from - r.name_to);
        let head = format!("{pad}{}", name(k));
        if let (true, [], "provides", Value::Mapping(roles)) = (kind == "package", path, k, v) {
            // (Several, each on its line: one that needs nothing said is its name.)
            if roles.len() > 1 {
                let inner = format!("{pad}{}", self.step);
                let mut lines = vec![format!("{head} {{")];
                for (k, v) in roles {
                    let k = k.as_str().ok_or_else(|| mistake(1, "a role's name is text"))?;
                    match v {
                        Value::Mapping(m) if !m.is_empty() => {
                            let block = self.block(m, &["-"], &inner)?;
                            lines.push(format!("{inner}{} {}", name(k), block[0]));
                            lines.extend(block.into_iter().skip(1));
                        }
                        _ => lines.push(format!("{inner}{}", name(k))),
                    }
                }
                lines.push(format!("{pad}}}"));
                return Ok(lines);
            }
        }
        if let (true, [], "provides", Some((what, Value::Mapping(m)))) = (kind == "package", path, k, one(v)) {
            if m.is_empty() {
                return Ok(vec![format!("{head} {}", name(what))]);
            }
            let mut lines = self.block(m, &["-"], pad)?;
            lines[0] = format!("{head} {} {}", name(what), lines[0]);
            return Ok(lines);
        }
        if self.kind == "package" && matches!(path, ["provides"]) && v.as_mapping().is_some_and(Mapping::is_empty) {
            return Ok(vec![head]);
        }
        let inside: Vec<&str> = path.iter().copied().chain([k]).collect();
        let lines = match v {
            Value::Sequence(l) if holds_set(path, k) || path.is_empty() && !kind.is_empty() && k == "desktop" => match l.as_slice() {
                [Value::String(x)] if path.is_empty() && k == "desktop" && was.is_none_or(|r| !matches!(r.values.first(), Some(Node::Rows(_)))) => vec![name(&self.here(in_list(&inside), x))],
                l => {
                    let inner = format!("{pad}{}", self.step);
                    let mut out = vec!["{".to_string()];
                    for x in l {
                        out.extend(self.member(&inside, x, &inner)?);
                    }
                    out.push(format!("{pad}}}"));
                    out
                }
            },
            Value::Sequence(l) if holds_list(path, k) => self.in_order(true, l, pad)?,
            // Text, whatever it looks like.
            Value::Number(_) | Value::Bool(_) if matches!(path, ["environment" | "aliases" | "exports"] | ["services", _, "environment"]) => vec![quote(&crate::yaml_text::scalar_text(v).unwrap_or_default())],
            Value::Mapping(m) if kind == "package" && path.is_empty() && k == "source" && one(v).is_some_and(|(k, _)| k == "url" || k == "path") => {
                let s = m.values().next().and_then(Value::as_str).unwrap_or_default();
                let again = if s.starts_with("./") || s.starts_with("../") { "path" } else { "url" };
                if one(v).is_some_and(|(k, _)| k == again) && bare(s) { vec![s.to_string()] } else { self.value(v, pad)? }
            }
            Value::String(s) if path.is_empty() && !kind.is_empty() && k == "extends" && versioned(s).is_some() => {
                let (n, v) = versioned(s).unwrap_or_default();
                vec![format!("{} {v}", name(&self.here(k, n)))]
            }
            Value::String(s) if path.is_empty() && !kind.is_empty() && (PICKS.contains(&k) && (k != "shell" || kind == "system") || k == "extends") => vec![name(&self.here(k, s))],
            // nami's own words take plain ones: `timezone Europe/Copenhagen`.
            Value::String(s) if path.is_empty() && !kind.is_empty() && bare(s) && (k == "version" || plain(s).is_string()) => vec![s.clone()],
            Value::String(s) if matches!(path, ["packages", _]) && k == "version" && bare(s) => vec![s.clone()],
            Value::Mapping(m) if !m.is_empty() => self.block(m, &inside, pad)?,
            v => self.value(v, pad)?,
        };
        let mut lines = lines;
        let wide = if lines.len() == 1 { gap } else { 1 };
        lines[0] = format!("{head}{:wide$}{}", "", lines[0]);
        Ok(lines)
    }

    /// One line of a set, or its lines when it has a setup of its own.
    fn member(&self, path: &[&str], v: &Value, pad: &str) -> Result<Vec<String>, Mistake> {
        let word = in_list(path);
        // (Without the setup nami has for it, which is said in its block.)
        let alone = |n: &str| alone(&self.kind, &self.title, word, n).is_some();
        if let Some(n) = v.as_str().or_else(|| one(v).map(|(k, _)| k)).filter(|n| alone(n)) {
            let inner = format!("{pad}{}", self.step);
            let mut lines = vec![format!("{pad}{} {{", name(&self.here(word, n))), format!("{inner}exclude setup")];
            match one(v).map(|(_, v)| v) {
                Some(Value::Mapping(m)) if !m.is_empty() => {
                    let block = self.block(m, &path.iter().copied().chain([n]).collect::<Vec<_>>(), pad)?;
                    lines.extend(block.into_iter().skip(1));
                    return Ok(lines);
                }
                Some(v) if !v.is_mapping() && !v.is_null() => lines.extend(self.setting("", &["-"], "version", v, &inner, None)?),
                _ => {}
            }
            lines.push(format!("{pad}}}"));
            return Ok(lines);
        }
        if let Some(s) = crate::yaml_text::scalar_text(v) {
            return Ok(vec![format!("{pad}{}", name(&self.here(word, &s)))]);
        }
        let (k, v) = one(v).ok_or_else(|| mistake(1, "a set has names, each with one version or setup"))?;
        let mut lines = match v {
            Value::Mapping(m) if !m.is_empty() => self.block(m, &path.iter().copied().chain([k]).collect::<Vec<_>>(), pad)?,
            Value::Mapping(_) | Value::Sequence(_) | Value::Tagged(_) => self.value(v, pad)?,
            v => {
                let s = crate::yaml_text::scalar_text(v).unwrap_or_default();
                vec![if bare(&s) { s } else { quote(&s) }]
            }
        };
        lines[0] = format!("{pad}{} {}", name(&self.here(word, k)), lines[0]);
        Ok(lines)
    }

    /// A block of settings, at `path` in its section.
    fn block(&self, m: &Mapping, path: &[&str], pad: &str) -> Result<Vec<String>, Mistake> {
        let inner = format!("{pad}{}", self.step);
        let mut out = vec!["{".to_string()];
        for (k, v) in m {
            let k = crate::yaml_text::scalar_text(k).ok_or_else(|| mistake(1, "a setting's name is text"))?;
            out.extend(self.setting("", path, &k, v, &inner, None)?);
        }
        out.push(format!("{pad}}}"));
        Ok(out)
    }

    /// A value in another program's settings: its lines, the first without its indentation.
    fn value(&self, v: &Value, pad: &str) -> Result<Vec<String>, Mistake> {
        let inner = format!("{pad}{}", self.step);
        Ok(match v {
            Value::Null => vec!["none".into()],
            Value::Bool(b) => vec![b.to_string()],
            Value::Number(n) => {
                let s = n.to_string();
                // (1e21 and .inf are no numbers here.)
                if plain(&s) == *v { vec![s] } else { return Err(mistake(1, format!("{s} can't be written here as a number"))) }
            }
            Value::String(s) if s.ends_with('\n') && !s.contains('\r') && !s.lines().any(|l| l.trim() == "`") => {
                let mut out = vec!["`".to_string()];
                out.extend(s[..s.len() - 1].split('\n').map(|l| if l.is_empty() { String::new() } else { format!("{inner}{l}") }));
                out.push(format!("{inner}`"));
                out
            }
            Value::String(s) => vec![quote(s)],
            Value::Tagged(t) => match &t.value {
                Value::String(s) => vec![format!("{} {}", t.tag.to_string().trim_start_matches('!'), quote(s))],
                _ => return Err(mistake(1, "a secret is text")),
            },
            Value::Mapping(m) if m.is_empty() => vec!["{ }".into()],
            Value::Mapping(m) => self.block(m, &["-"], pad)?,
            Value::Sequence(l) => self.in_order(false, l, pad)?,
        })
    }

    /// A list, on one line when it fits.
    fn in_order(&self, ours: bool, l: &[Value], pad: &str) -> Result<Vec<String>, Mistake> {
        let inner = format!("{pad}{}", self.step);
        let items: Vec<Vec<String>> = l.iter().map(|v| self.item(ours, v, &inner)).collect::<Result<_, _>>()?;
        let short = format!("[{}]", items.iter().map(|i| i[0].as_str()).collect::<Vec<_>>().join(" "));
        if items.iter().all(|i| i.len() == 1) && short.len() < 80 {
            return Ok(vec![short]);
        }
        let mut out = vec!["[".to_string()];
        for mut i in items {
            i[0].insert_str(0, &inner);
            out.extend(i);
        }
        out.push(format!("{pad}]"));
        Ok(out)
    }
}

/// `rows` and `want` without the desktop and its roles.
fn without_desktop(rows: &[Row], want: &Mapping) -> (Vec<Row>, Mapping) {
    let ours = |k: &str| k == "desktop" || ROLES.contains(&k);
    (rows.iter().filter(|r| !text(&r.name).is_some_and(ours)).cloned().collect(), want.iter().filter(|(k, _)| !k.as_str().is_some_and(ours)).map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// The word whose imports the set at `path` has.
fn in_list<'a>(path: &[&'a str]) -> &'a str {
    match path {
        [k] => k,
        ["files", _, "tools" | "packages"] => "tools",
        ["services", _, "packages"] => "packages",
        _ => "",
    }
}

fn is_ready_made(package: &Mapping) -> bool {
    package.get("deps").and_then(Value::as_sequence).is_some_and(|d| d.iter().any(|d| d == READY))
}

/// `name: value`, a map with one key.
fn one(v: &Value) -> Option<(&str, &Value)> {
    v.as_mapping().filter(|m| m.len() == 1)?.iter().next().and_then(|(k, v)| Some((k.as_str()?, v)))
}

/// Which of `want` each of `had` is to be, if any, and what's new: the same; else one of the same
/// name; else, when one goes and one comes, that one in its place.
fn matched<'a>(had: &[Value], want: &'a [Value]) -> (Vec<Option<&'a Value>>, Vec<&'a Value>) {
    let mut left: Vec<Option<&Value>> = want.iter().map(Some).collect();
    let mut out: Vec<Option<&Value>> = vec![None; had.len()];
    let named = |v: &Value| v.as_str().map(String::from).or_else(|| one(v).map(|(k, _)| k.to_string()));
    for by_name in [false, true] {
        for (h, o) in had.iter().zip(&mut out).filter(|(_, o)| o.is_none()) {
            let is = |w: &Value| if by_name { named(w).is_some() && named(w) == named(h) } else { w == h };
            if let Some(w) = left.iter_mut().find(|w| w.is_some_and(is)) {
                *o = w.take();
            }
        }
    }
    let gone: Vec<usize> = (0..had.len()).filter(|&i| out[i].is_none()).collect();
    if let ([i], 1) = (gone.as_slice(), left.iter().flatten().count()) {
        out[*i] = left.iter_mut().find_map(Option::take);
    }
    (out, left.into_iter().flatten().collect())
}

/// Whether `s` can be written without quotes.
pub fn bare(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_alphanumeric() || "_~./@+*".contains(c)) && !s.starts_with("//") && !s.contains(|c: char| c.is_whitespace() || c.is_control() || "{}[]\"`".contains(c)) && !["true", "false", "none", "secret", "gvariant"].contains(&s)
}

pub fn name(s: &str) -> String {
    if bare(s) { s.to_string() } else { quote(s) }
}

/// Text on one line: `"..."`, or in backticks when that spares it escapes.
pub fn quote(s: &str) -> String {
    if s.contains(['"', '\\']) && !s.contains('`') && !s.contains(char::is_control) {
        return format!("`{s}`");
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
