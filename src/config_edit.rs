//! Edit nami files as text, keeping comments, order and layout.
//!
//! Each edit touches only the lines involved, then is checked: the new text
//! must parse to exactly what the operation means. A layout too unusual to
//! edit in place (flow maps on the path, anchors) is refused, not guessed at.

use anyhow::{anyhow, bail, ensure, Result};
use serde::Deserialize;
use serde_yaml::{Mapping, Value};

/// A path's step `- name` is the list item `- name:` with its setup under it.
fn item_name(key: &str) -> Option<&str> {
    key.strip_prefix("- ")
}

fn item_mut<'a>(list: &'a mut [Value], name: &str) -> Option<&'a mut Value> {
    list.iter_mut().find_map(|v| v.as_mapping_mut().filter(|m| m.len() == 1)?.get_mut(name))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
    Add { path: Vec<String>, value: Value },
    Remove { path: Vec<String>, value: Value },
    /// The list item `value` becomes `with`, where it is, its comments kept: `- firefox  # mine`
    /// is `- flathub:org.mozilla.firefox  # mine`, and a setup under it stays under it.
    Replace { path: Vec<String>, value: Value, with: Value },
}

impl Op {
    fn as_text(&self) -> Op {
        match self.clone() {
            Op::Set { path, value } => Op::Set { path, value: as_text(value) },
            Op::Add { path, value } => Op::Add { path, value: as_text(value) },
            Op::Remove { path, value } => Op::Remove { path, value: as_text(value) },
            Op::Replace { path, value, with } => Op::Replace { path, value: as_text(value), with: as_text(with) },
            op => op,
        }
    }

    /// `{"!secret": "..."}` is a secret, plain until `nami secret seal`: written as the file
    /// writes its secrets ([`apply`]).
    pub fn from_json(text: &str) -> Result<Op> {
        let mut op: Op = serde_json::from_str(text).map_err(|e| anyhow!("bad edit JSON: {e}"))?;
        let (Op::Set { path, .. } | Op::Unset { path } | Op::Add { path, .. } | Op::Remove { path, .. } | Op::Replace { path, .. }) = &mut op;
        ensure!(!path.is_empty(), "empty path");
        as_read(path);
        Ok(op)
    }
}

/// A secret written plainly: a map whose only key is `!secret` (src/secrets.rs).
fn plain_secret(v: &Value) -> Option<&Value> {
    v.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.get("!secret"))
}

/// The secrets in `op` as the file writes its own: with the `!secret` tag in a file that has
/// only those, else plainly, `{ "!secret": ... }`, which editors read as YAML.
fn secrets_as_written(text: &str, op: &Op) -> Op {
    let plain = ["\"!secret\"", "'!secret'"].iter().map(|k| text.matches(k).count()).sum::<usize>();
    let tags = text.matches("!secret").count() > plain && plain == 0;
    with_tags(op, tags)
}

fn with_tags(op: &Op, tags: bool) -> Op {
    fn go(v: &mut Value, tags: bool) {
        let inner = match &*v {
            Value::Tagged(t) if t.tag == "secret" && !tags => Some(t.value.clone()),
            m if tags => plain_secret(m).cloned(),
            _ => None,
        };
        if let Some(inner) = inner {
            *v = if tags {
                Value::Tagged(Box::new(serde_yaml::value::TaggedValue { tag: serde_yaml::value::Tag::new("secret"), value: inner }))
            } else {
                Value::Mapping([(Value::from("!secret"), inner)].into_iter().collect())
            };
            return;
        }
        match v {
            Value::Mapping(m) => m.values_mut().for_each(|v| go(v, tags)),
            Value::Sequence(s) => s.iter_mut().for_each(|v| go(v, tags)),
            Value::Tagged(t) => go(&mut t.value, tags),
            _ => {}
        }
    }
    let mut op = op.clone();
    if let Op::Set { value, .. } | Op::Add { value, .. } | Op::Remove { value, .. } | Op::Replace { with: value, .. } = &mut op {
        go(value, tags);
    }
    op
}

/// `{ "!secret": "x" }`, on one line.
fn secret_line(inner: &Value) -> String {
    let text = match inner {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    };
    format!("{{ \"!secret\": {} }}", serde_json::to_string(&text).unwrap_or_default())
}

/// An edit's packages, by the names a file in nami's language reads them by: Settings says
/// `nixpkgs:gimp`, which is gimp where its import says nixpkgs.
fn names_as_read(text: &str, op: Op) -> Op {
    let had: Vec<String> = crate::lang::read::<Value>(text).ok().and_then(|v| Some(v.get("packages")?.as_sequence()?.iter().filter_map(|p| p.as_str().or_else(|| p.as_mapping()?.keys().next()?.as_str()).map(String::from)).collect())).unwrap_or_default();
    // (A package of a repository's, `github:ada/tools#lint`, goes in by its import, unless the
    // file has it that way already.)
    let name = |n: &str| match crate::lang::imported(n).filter(|_| !had.iter().any(|h| h == n)) {
        Some(import) => import,
        None => crate::lang::named_in(text, n),
    };
    let one = |v: Value| match v {
        // (`npm:prettier@3` is prettier at 3 there.)
        Value::String(s) => match crate::lang::versioned(&s) {
            Some((n, at)) => Value::Mapping([(name(n).into(), at.into())].into_iter().collect()),
            None => Value::String(name(&s)),
        },
        Value::Mapping(m) if m.len() == 1 => Value::Mapping(m.into_iter().map(|(k, v)| (k.as_str().map(|k| name(k).into()).unwrap_or(k), v)).collect()),
        v => v,
    };
    let list = |path: &[String]| path.len() == 1 && ["packages", "without"].contains(&path[0].as_str());
    // (One in the list, by its name, wherever it's from: vscode where the file has nixpkgs' of it.)
    let listed = |n: &str| had.iter().find(|h| *h == &name(n)).or_else(|| had.iter().find(|h| crate::lang::strip_nixpkgs(h) == crate::lang::strip_nixpkgs(n))).cloned().unwrap_or_else(|| name(n));
    let path = |p: Vec<String>| -> Vec<String> {
        let packages = p.first().is_some_and(|k| k == "packages");
        p.into_iter().enumerate().map(|(i, s)| match s.strip_prefix("- ").filter(|_| packages && i == 1) { Some(n) => format!("- {}", listed(n)), None => s }).collect()
    };
    // (One to add by its name alone is nixpkgs' where nixpkgs has it: `nami:vscode` is nami's.)
    let new = |v: Value| match v {
        Value::String(s) if !s.contains(':') => Value::String(crate::lang::from_nixpkgs(&s)),
        v => v,
    };
    match op {
        Op::Add { path, value } if list(&path) && path[0] == "packages" => Op::Add { value: one(new(value)), path },
        Op::Add { path, value } if list(&path) => Op::Add { value: one(value), path },
        Op::Remove { path, value } if list(&path) => Op::Remove { value: one(value), path },
        Op::Replace { path, value, with } if list(&path) => Op::Replace { value: one(value), with: one(with), path },
        Op::Set { path, value: Value::Sequence(l) } if list(&path) => Op::Set { value: Value::Sequence(l.into_iter().map(one).collect()), path },
        Op::Set { path: p, value } => Op::Set { path: path(p), value },
        Op::Unset { path: p } => Op::Unset { path: path(p) },
        Op::Add { path: p, value } => Op::Add { path: path(p), value },
        Op::Remove { path: p, value } => Op::Remove { path: path(p), value },
        op => op,
    }
}

/// [`apply`] for a file in nami's own language: what it should say, put into its lines.
fn apply_in_language(text: &str, op: &Op) -> Result<String> {
    let op = names_as_read(text, with_tags(op, true));
    let (Op::Set { path, .. } | Op::Unset { path } | Op::Add { path, .. } | Op::Remove { path, .. } | Op::Replace { path, .. }) = &op;
    ensure!(!["build-deps", "runtime-deps"].iter().any(|k| path[0] == *k), "{} isn't written here: `requires` is the one list", path[0]);
    let read = |t: &str| crate::lang::from_str(t).map_err(|m| anyhow!("{m}"));
    let mut want = read(text)?;
    // What's there already, as the file has it: 3.12 the text and 3.12 the number are one here.
    // (And a package by its name, with nami's setup or without.)
    let bare = |v: &Value| v.as_str().map(|s| crate::lang::strip_nixpkgs(s).to_string());
    let there = |v: &Value, path: &[String], root: &mut Value| get_mut(root, path).and_then(|l| l.as_sequence()?.iter().find(|x| same(x, v) || path.len() == 1 && bare(x).is_some() && bare(x) == bare(v)).cloned()).unwrap_or_else(|| v.clone());
    let op = match op {
        Op::Add { path, value } => Op::Add { value: there(&value, &path, &mut want), path },
        Op::Remove { path, value } => Op::Remove { value: there(&value, &path, &mut want), path },
        Op::Replace { path, value, with } => Op::Replace { value: there(&value, &path, &mut want), with: there(&with, &path, &mut want), path },
        Op::Set { path, value } => match get_mut(&mut want, &path) {
            Some(v) if same(v, &value) => return Ok(text.to_string()),
            _ => Op::Set { path, value },
        },
        op => op,
    };
    let before = want.clone();
    // (Worked out again from the one list, below, when it was.)
    if let Value::Mapping(m) = &mut want {
        if m.get("deps").and_then(Value::as_sequence).is_some_and(|d| d.iter().any(|d| d == "autoPatchelfHook")) {
            m.shift_remove("runtime-deps");
        }
    }
    apply_value(&mut want, &op)?;
    if let Value::Mapping(m) = &mut want {
        crate::lang::one_list(m);
    }
    if want == before {
        return Ok(text.to_string());
    }
    crate::lang::normal(&mut want);
    let out = crate::lang::put(text, &want).map_err(|m| anyhow!("{m}"))?;
    // (Its own lines are for every computer: what an `on` block for another gives has to agree.)
    let got = read(&out).map_err(|e| if e.to_string().contains(" has two values on ") { anyhow!("the file can't have both: {e}. Change the on block too") } else { anyhow!("the edit wrote what doesn't read: {e}") })?;
    ensure!(same(&got, &want) || crate::lang::same_sets(&got, &want), "couldn't edit this file's layout in place safely");
    Ok(out)
}

pub fn apply(text: &str, op: &Op) -> Result<String> {
    if crate::lang::is(text) {
        return apply_in_language(text, op);
    }
    let op = secrets_as_written(text, op);
    let (text, op) = new_names(text, &op);
    let (text, op) = (text.as_str(), &op);
    let before = document(text)?;
    let mut expected = before;
    apply_value(&mut expected, &op.as_text())?;
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    edit_lines(&mut lines, op)?;
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    let got = document(&out).map_err(|e| anyhow!("edit produced invalid YAML: {e}"))?;
    ensure!(got == expected, "couldn't edit this file's layout in place safely");
    // What nami writes is a key a line, an item a line: no braces, brackets, anchors or tags
    // that weren't there before (the tests catch one).
    debug_assert!(crate::yaml_text::strays(&out).len() <= crate::yaml_text::strays(text).len(), "the edit wrote YAML nami files leave out:\n{out}");
    Ok(out)
}

/// The file with the edited key renamed in place when it has the old name:
/// nami always writes the new name.
fn new_names(text: &str, op: &Op) -> (String, Op) {
    let mut op = op.clone();
    let (Op::Set { path, .. } | Op::Unset { path } | Op::Add { path, .. } | Op::Remove { path, .. } | Op::Replace { path, .. }) = &mut op;
    let Some(first) = path.first_mut() else { return (text.to_string(), op) };
    if let Some((_, new)) = crate::format::RENAMED_KEYS.iter().find(|(old, _)| first == old) {
        *first = new.to_string();
    }
    let mut text = text.to_string();
    if let Some((old, new)) = crate::format::RENAMED_KEYS.iter().find(|(_, new)| first == new) {
        let lines: Vec<String> = text
            .lines()
            .map(|l| match l.strip_prefix(old).filter(|r| r.starts_with(':')) {
                Some(rest) => format!("{new}{rest}"),
                None => l.to_string(),
            })
            .collect();
        let end = if text.ends_with('\n') { "\n" } else { "" };
        text = lines.join("\n") + end;
    }
    (text, op)
}

/// A file with nothing but comments has no keys, like an empty one. Numbers
/// and yes/no are read as text, so an edit is the same whether its value came
/// from the command line or from the file.
fn document(text: &str) -> Result<Value> {
    Ok(match crate::yaml_text::from_str(text)? {
        Value::Null => Value::Mapping(Mapping::new()),
        v => as_text(v),
    })
}

fn as_text(v: Value) -> Value {
    match v {
        Value::Number(n) => Value::String(n.to_string()),
        Value::Bool(b) => Value::String(b.to_string()),
        Value::Sequence(s) => Value::Sequence(s.into_iter().map(as_text).collect()),
        Value::Mapping(m) => Value::Mapping(m.into_iter().map(|(k, v)| (as_text(k), as_text(v))).collect()),
        Value::Tagged(t) => Value::Tagged(Box::new(serde_yaml::value::TaggedValue { tag: t.tag, value: as_text(t.value) })),
        v => v,
    }
}

pub fn parse_path(s: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '.' => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            '[' => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                let q = chars.next().ok_or_else(|| anyhow!("bad path {s:?}"))?;
                ensure!(q == '"' || q == '\'', "path brackets need quotes: {s:?}");
                let mut key = String::new();
                loop {
                    match chars.next() {
                        Some(c) if c == q => break,
                        Some(c) => key.push(c),
                        None => bail!("unclosed quote in {s:?}"),
                    }
                }
                ensure!(chars.next() == Some(']'), "expected ] in {s:?}");
                out.push(key);
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    ensure!(!out.is_empty(), "empty path");
    as_read(&mut out);
    Ok(out)
}

/// A path by the language's words (environment.EDITOR, users.sam.exclude), as files are read.
fn as_read(out: &mut [String]) {
    out[0] = crate::lang::key_of(&out[0]).to_string();
    match (out[0].as_str(), out.get(2).map(String::as_str)) {
        ("services", Some("environment")) => out[2] = "env".into(),
        ("users", Some("exclude")) => out[2] = "without".into(),
        _ => {}
    }
}

// ---------- the meaning of an edit, on parsed YAML ----------

fn apply_value(root: &mut Value, op: &Op) -> Result<()> {
    match op {
        Op::Set { path, value } => {
            *entry(root, path)? = value.clone();
        }
        Op::Unset { path } => {
            unset_value(root, path);
        }
        Op::Add { path, value } => {
            let slot = entry(root, path)?;
            if slot.is_null() {
                *slot = Value::Sequence(Vec::new());
            }
            let list = slot.as_sequence_mut().ok_or_else(|| anyhow!("{} isn't a list", path.join(".")))?;
            if !list.contains(value) {
                list.push(value.clone());
            }
        }
        Op::Remove { path, value } => {
            let mut empty = false;
            if let Some(Value::Sequence(list)) = get_mut(root, path) {
                list.retain(|v| v != value);
                empty = list.is_empty();
            }
            match path.split_last() {
                // A group left empty goes: `- cask:` with nothing under it would be a package.
                Some((last, parents)) if empty && item_name(last).is_some() => {
                    let name = item_name(last).unwrap();
                    let mut gone = false;
                    if let Some(Value::Sequence(list)) = get_mut(root, parents) {
                        list.retain(|v| !v.as_mapping().is_some_and(|m| m.len() == 1 && m.contains_key(name)));
                        gone = list.is_empty();
                    }
                    if gone {
                        unset_value(root, parents);
                    }
                }
                _ if empty => unset_value(root, path),
                _ => {}
            }
        }
        Op::Replace { path, value, with } => {
            let list = get_mut(root, path).and_then(Value::as_sequence_mut).ok_or_else(|| anyhow!("{} isn't a list", path.join(".")))?;
            let at = list.iter().position(|v| v == value).ok_or_else(|| anyhow!("{} isn't in {}", shown_value(value), path.join(".")))?;
            if list.contains(with) {
                list.remove(at);
            } else {
                list[at] = with.clone();
            }
        }
    }
    Ok(())
}

fn entry<'a>(root: &'a mut Value, path: &[String]) -> Result<&'a mut Value> {
    let mut cur = root;
    for key in path {
        if let Some(name) = item_name(key) {
            let list = cur.as_sequence_mut().ok_or_else(|| anyhow!("{key}: parent isn't a list"))?;
            cur = item_mut(list, name).ok_or_else(|| anyhow!("no `{key}:` in the list"))?;
            continue;
        }
        if cur.is_null() {
            *cur = Value::Mapping(Mapping::new());
        }
        let m = cur.as_mapping_mut().ok_or_else(|| anyhow!("{key}: parent isn't a map"))?;
        if !m.contains_key(key.as_str()) {
            m.insert(Value::String(key.clone()), Value::Null);
        }
        cur = m.get_mut(key.as_str()).unwrap();
    }
    Ok(cur)
}

fn get_mut<'a>(root: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    let mut cur = root;
    for key in path {
        cur = match item_name(key) {
            Some(name) => item_mut(cur.as_sequence_mut()?, name)?,
            None => cur.as_mapping_mut()?.get_mut(key.as_str())?,
        };
    }
    Some(cur)
}

fn unset_value(root: &mut Value, path: &[String]) {
    if path.is_empty() {
        return;
    }
    let (last, parents) = path.split_last().unwrap();
    if let Some(Value::Mapping(m)) = get_mut(root, parents) {
        m.remove(last.as_str());
        if m.is_empty() {
            unset_value(root, parents);
        }
    }
}

// ---------- the same edit, on lines ----------

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_blank(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

fn find_key(lines: &[String], from: usize, to: usize, ind: usize, key: &str) -> Option<usize> {
    let (dash, key) = match item_name(key) {
        Some(name) => ("- ", name),
        None => ("", key),
    };
    let forms = [format!("{dash}{key}:"), format!("{dash}\"{key}\":"), format!("{dash}'{key}':")];
    (from..to).find(|&i| {
        let l = &lines[i];
        !is_blank(l) && indent(l) == ind && forms.iter().any(|f| {
            let rest = &l[ind..];
            rest.starts_with(f.as_str()) && rest[f.len()..].chars().next().is_none_or(|c| c == ' ')
        })
    })
}

/// Lines after `at` belonging to it, and the indentation of its first child.
fn block(lines: &[String], at: usize) -> (usize, Option<usize>) {
    let item = lines[at].trim_start().starts_with("- ");
    let ind = indent(&lines[at]) + if item { 2 } else { 0 };
    let mut end = at + 1;
    let mut child = None;
    while end < lines.len() {
        let l = &lines[end];
        if !is_blank(l) {
            // A `- item` at the same indent as its key also belongs to it (an item's key is
            // where its name starts: `- cask:` with `  - ghostty` under it).
            let seq_item = indent(l) == ind && l.trim_start().starts_with("- ");
            if indent(l) <= ind && !seq_item {
                break;
            }
            child.get_or_insert(indent(l));
        }
        end += 1;
    }
    // Trailing blank lines belong to whatever comes next, and so do comments no
    // deeper than the key (`# The apps.` over `packages:`).
    let next_ones = |l: &str| l.trim().is_empty() || (l.trim_start().starts_with('#') && indent(l) <= ind);
    while end > at + 1 && next_ones(&lines[end - 1]) {
        end -= 1;
    }
    (end, child)
}

/// Where a line's trailing comment starts (the space before its `#`), past quoted keys and
/// values: `wallpaper: '/a #1.png'  # mine` is the value '/a #1.png' and the comment `# mine`.
pub fn comment_start(line: &str) -> Option<usize> {
    let b = line.as_bytes();
    let mut i = 0;
    // Where a quoted key or value may start: the line's start, or after `- `, `: ` or `? `.
    let mut fresh = true;
    while i < b.len() {
        let c = b[i];
        if c == b' ' || c == b'\t' {
            i += 1;
            continue;
        }
        if c == b'#' && (i == 0 || matches!(b[i - 1], b' ' | b'\t')) {
            return Some(line[..i].trim_end().len());
        }
        if fresh && (c == b'\'' || c == b'"') {
            i += 1;
            while i < b.len() {
                match b[i] {
                    b'\'' if c == b'\'' && b.get(i + 1) == Some(&b'\'') => i += 1,
                    b'\\' if c == b'"' => i += 1,
                    q if q == c => break,
                    _ => {}
                }
                i += 1;
            }
            i += 1;
            fresh = false;
            continue;
        }
        fresh = matches!(c, b':' | b'-' | b'?') && b.get(i + 1).is_none_or(|n| matches!(n, b' ' | b'\t'));
        i += 1;
    }
    None
}

/// A line without its trailing comment.
fn code(line: &str) -> &str {
    &line[..comment_start(line).unwrap_or(line.len())]
}

fn inline_value(line: &str) -> &str {
    let t = line.trim_start();
    // A key may have a colon in it (`schema:/path/`): quoted, or not followed by a space.
    let after = match t.chars().next() {
        Some(q @ ('"' | '\'')) => t[1..].find(q).map(|i| &t[i + 2..]).and_then(|r| r.strip_prefix(':')).unwrap_or(""),
        _ => match t.find(": ") {
            Some(i) => &t[i + 1..],
            None => t.strip_suffix(':').map(|_| "").unwrap_or_else(|| t.split_once(':').map(|(_, v)| v).unwrap_or("")),
        },
    };
    after.trim()
}

fn locate(lines: &[String], path: &[String]) -> Result<Option<(usize, usize)>> {
    let (mut from, mut to, mut ind) = (0, lines.len(), 0);
    let mut found = None;
    for (n, key) in path.iter().enumerate() {
        let Some(at) = find_key(lines, from, to, ind, key) else { return Ok(None) };
        let key_ind = if item_name(key).is_some() { ind + 2 } else { ind };
        found = Some((at, key_ind));
        if n + 1 < path.len() {
            let v = inline_value(&lines[at]);
            ensure!(v.is_empty() || v.starts_with('#'), "{key} is written inline");
            let (end, child) = block(lines, at);
            from = at + 1;
            to = end;
            ind = child.unwrap_or(key_ind + 2);
        }
    }
    Ok(found)
}

/// [`render`] for a path's step, which may be a list's item: `- cask:` with its list under it.
fn render_step(step: &str, value: &Value, ind: usize) -> Result<Vec<String>> {
    match item_name(step) {
        Some(name) => item_lines(&Value::Mapping(Mapping::from_iter([(Value::from(name), value.clone())])), ind.saturating_sub(2)),
        None => render(step, value, ind),
    }
}

fn render(key: &str, value: &Value, ind: usize) -> Result<Vec<String>> {
    let pad = " ".repeat(ind);
    // Plain only when it can only be read back as this string.
    let plain = !key.is_empty()
        && !key.starts_with('-')
        && key.chars().all(|c| c.is_alphanumeric() || "-_./".contains(c))
        && matches!(serde_yaml::from_str::<Value>(key), Ok(Value::String(s)) if s == key);
    let key_text = if plain { key.to_string() } else { serde_yaml::to_string(&Value::String(key.into()))?.trim().to_string() };
    if let Some(inner) = plain_secret(value) {
        return Ok(vec![format!("{pad}{key_text}: {}", secret_line(inner))]);
    }
    match value {
        Value::String(s) if s.contains('\n') && !s.contains('\r') => Ok(lines_of(&format!("{pad}{key_text}: "), s, ind)),
        Value::Mapping(m) if !m.is_empty() => {
            let mut out = vec![format!("{pad}{key_text}:")];
            if m.keys().all(Value::is_string) {
                for (k, v) in m {
                    out.extend(render(k.as_str().unwrap_or_default(), v, ind + 2)?);
                }
                return Ok(out);
            }
            for l in serde_yaml::to_string(value)?.lines() {
                out.push(format!("{pad}  {l}"));
            }
            Ok(out)
        }
        Value::Sequence(s) if !s.is_empty() => {
            let mut out = vec![format!("{pad}{key_text}:")];
            for item in s {
                out.extend(item_lines(item, ind + 2)?);
            }
            Ok(out)
        }
        Value::Null => Ok(vec![format!("{pad}{key_text}:")]),
        Value::Tagged(t) if matches!(&t.value, Value::String(s) if s.contains('\n')) => {
            let mut out = render(key, &t.value, ind)?;
            let head = format!("{pad}{key_text}: ");
            out[0] = format!("{head}{} {}", t.tag, &out[0][head.len()..]);
            Ok(out)
        }
        v => Ok(vec![format!("{pad}{key_text}: {}", flow(v)?)]),
    }
}

/// Text of more than one line, `|` after `head` and its lines under it, `ind` + 2 in.
fn lines_of(head: &str, s: &str, ind: usize) -> Vec<String> {
    let chomp = if !s.ends_with('\n') { "-" } else if s.ends_with("\n\n") { "+" } else { "" };
    let indicator = if s.starts_with(' ') { "2" } else { "" };
    let pad = " ".repeat(ind);
    let mut out = vec![format!("{head}|{indicator}{chomp}")];
    for l in s.strip_suffix('\n').unwrap_or(s).split('\n') {
        out.push(if l.is_empty() { String::new() } else { format!("{pad}  {l}") });
    }
    out
}

/// `- name: version` on one line, or `- name:` with its setup under it: a key a line, an
/// item a line, as nami files are written.
fn item_lines(v: &Value, ind: usize) -> Result<Vec<String>> {
    if let Some(inner) = plain_secret(v) {
        return Ok(vec![format!("{}- {}", " ".repeat(ind), secret_line(inner))]);
    }
    let mut out = match v {
        // (Not on one line: serde_yaml would write it `|-` with its lines under the item's.)
        Value::String(s) if s.contains('\n') && !s.contains('\r') => return Ok(lines_of(&format!("{}- ", " ".repeat(ind)), s, ind)),
        Value::Mapping(m) if !m.is_empty() && m.keys().all(Value::is_string) => {
            let mut out = Vec::new();
            for (k, val) in m {
                out.extend(render(k.as_str().unwrap_or_default(), val, ind + 2)?);
            }
            out
        }
        Value::Sequence(s) if !s.is_empty() => {
            let mut out = Vec::new();
            for item in s {
                out.extend(item_lines(item, ind + 2)?);
            }
            out
        }
        _ => return Ok(vec![format!("{}- {}", " ".repeat(ind), flow(v)?)]),
    };
    out[0] = format!("{}- {}", " ".repeat(ind), &out[0][ind + 2..]);
    Ok(out)
}

/// A value on one line: text, a number, true or false, or an empty `[]` or `{}` (there's no
/// other way to write those).
fn flow(v: &Value) -> Result<String> {
    Ok(match v {
        Value::Mapping(m) if m.is_empty() => "{}".into(),
        Value::Sequence(s) if s.is_empty() => "[]".into(),
        Value::Mapping(m) => {
            let parts = m.iter().map(|(k, v)| Ok(format!("{}: {}", flow(k)?, flow(v)?))).collect::<Result<Vec<_>>>()?;
            format!("{{ {} }}", parts.join(", "))
        }
        Value::Sequence(s) => format!("[{}]", s.iter().map(flow).collect::<Result<Vec<_>>>()?.join(", ")),
        other => serde_yaml::to_string(other)?.trim_end().trim_start_matches("--- ").to_string(),
    })
}

fn edit_lines(lines: &mut Vec<String>, op: &Op) -> Result<()> {
    match op {
        Op::Set { path, value } => set_lines(lines, path, value),
        Op::Unset { path } => {
            unset_lines(lines, path)?;
            Ok(())
        }
        Op::Add { path, value } => {
            let Some((at, ind)) = locate(lines, path)? else {
                return set_lines(lines, path, &Value::Sequence(vec![value.clone()]));
            };
            let inline = inline_value(&lines[at]).to_string();
            // A list in brackets is written out an item a line, as nami files are.
            if inline.starts_with('[') {
                let mut list = in_place(path, &inline)?;
                if !list.iter().any(|v| same(v, value)) {
                    list.push(value.clone());
                }
                lines.splice(at..at + 1, render_step(path.last().unwrap(), &Value::Sequence(list), ind)?);
                return Ok(());
            }
            ensure!(inline.is_empty() || inline.starts_with('#'), "{} is written inline", path.join("."));
            let (end, child) = block(lines, at);
            let existing: Vec<String> = (at + 1..end).filter(|&i| !is_blank(&lines[i])).map(|i| lines[i].trim_start().trim_start_matches("- ").trim().to_string()).collect();
            if existing.iter().any(|e| crate::yaml_text::at(path, true, e).is_some_and(|v| same(&v, value))) {
                return Ok(());
            }
            let item_ind = child.unwrap_or(ind + 2);
            for (i, l) in item_lines(value, item_ind)?.into_iter().enumerate() {
                lines.insert(end + i, l);
            }
            Ok(())
        }
        Op::Remove { path, value } => {
            let Some((at, ind)) = locate(lines, path)? else { return Ok(()) };
            let inline = inline_value(&lines[at]).to_string();
            if inline.starts_with('[') {
                let mut list = in_place(path, &inline)?;
                list.retain(|v| !same(v, value));
                if list.is_empty() {
                    return unset_lines(lines, path).map(|_| ());
                }
                lines.splice(at..at + 1, render_step(path.last().unwrap(), &Value::Sequence(list), ind)?);
                return Ok(());
            }
            let (end, _) = block(lines, at);
            if let Some((i, j)) = item_at(lines, path, at, end, value) {
                lines.drain(i..j);
                let (end, child) = block(lines, at);
                if child.is_none() && end == at + 1 {
                    unset_lines(lines, path)?;
                }
            }
            Ok(())
        }
        Op::Replace { path, value, with } => {
            let missing = || anyhow!("{} isn't in {}", shown_value(value), path.join("."));
            let Some((at, ind)) = locate(lines, path)? else { return Err(missing()) };
            let inline = inline_value(&lines[at]).to_string();
            if inline.starts_with('[') {
                let list = in_place(path, &inline)?;
                ensure!(list.iter().any(|v| same(v, value)), missing());
                let there = list.iter().any(|v| same(v, with));
                let list: Vec<Value> = list
                    .into_iter()
                    .filter_map(|v| match same(&v, value) {
                        false => Some(v),
                        true if there => None,
                        true => Some(with.clone()),
                    })
                    .collect();
                lines.splice(at..at + 1, render_step(path.last().unwrap(), &Value::Sequence(list), ind)?);
                return Ok(());
            }
            let (end, _) = block(lines, at);
            let (i, j) = item_at(lines, path, at, end, value).ok_or_else(missing)?;
            // The new one is listed already: the old one just goes.
            if item_at(lines, path, at, end, with).is_some() {
                lines.drain(i..j);
                return Ok(());
            }
            if let Some(line) = renamed_item(&lines[i], value, with) {
                lines[i] = line;
                return Ok(());
            }
            let comment = comment_start(&lines[i]).map(|c| lines[i][c..].to_string());
            let mut new = item_lines(with, indent(&lines[i]))?;
            if let Some(c) = comment {
                new[0].push_str(&c);
            }
            lines.splice(i..j, new);
            Ok(())
        }
    }
}

/// The item of the list at line `at` (its block ending at `end`) that is `value`: its first
/// line, and the line after its last.
fn item_at(lines: &[String], path: &[String], at: usize, end: usize, value: &Value) -> Option<(usize, usize)> {
    let item_end = |i: usize| {
        let ind = indent(&lines[i]);
        (i + 1..end).find(|&j| !is_blank(&lines[j]) && indent(&lines[j]) <= ind).unwrap_or(end)
    };
    (at + 1..end).find_map(|i| {
        let t = lines[i].trim_start();
        if !t.starts_with("- ") {
            return None;
        }
        let one = crate::yaml_text::at(path, true, code(&t[2..]).trim());
        let j = item_end(i);
        let ind = lines[i].len() - t.len() + 2;
        let text: String = std::iter::once(t[2..].to_string()).chain(lines[i + 1..j].iter().map(|l| l.get(ind..).unwrap_or("").to_string())).collect::<Vec<_>>().join("\n");
        let whole = crate::yaml_text::at(path, true, &text);
        (one.is_some_and(|v| same(&v, value)) || whole.is_some_and(|v| same(&v, value))).then_some((i, j))
    })
}

/// An item's first line with only its name changed, when that's all that changes: `- firefox
/// # mine` is `- flathub:org.mozilla.firefox  # mine`, and `- nixpkgs:fish:` (its setup under
/// it) `- aur:fish:`. None otherwise.
fn renamed_item(line: &str, value: &Value, with: &Value) -> Option<String> {
    let (old, new, keyed) = match (value, with) {
        (Value::String(a), Value::String(b)) => (a.clone(), b.clone(), false),
        (Value::Mapping(a), Value::Mapping(b)) if a.len() == 1 && b.len() == 1 => {
            let ((ka, va), (kb, vb)) = (a.iter().next()?, b.iter().next()?);
            if !same(va, vb) {
                return None;
            }
            (ka.as_str()?.to_string(), kb.as_str()?.to_string(), true)
        }
        _ => return None,
    };
    let start = indent(line) + 2;
    let body = code(line);
    let named = |raw: &str| matches!(serde_yaml::from_str::<Value>(raw.trim()), Ok(Value::String(s)) if s == old);
    let end = if keyed {
        let b = body.as_bytes();
        (start..body.len()).find(|&k| b[k] == b':' && b.get(k + 1).is_none_or(|c| *c == b' ') && named(&body[start..k]))?
    } else {
        let raw = body.get(start..)?;
        if !named(raw) {
            return None;
        }
        start + raw.trim_end().len()
    };
    Some(format!("{}{}{}", &line[..start], flow(&Value::String(new)).ok()?, &line[end..]))
}

fn in_place(path: &[String], inline: &str) -> Result<Vec<Value>> {
    match crate::yaml_text::at(path, false, inline) {
        Some(Value::Sequence(list)) => Ok(list),
        _ => Ok(serde_yaml::from_str(inline)?),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    as_text(a.clone()) == as_text(b.clone())
}

/// Written out a key a line, so it can be edited in place.
fn unfold(lines: &mut Vec<String>, path: &[String]) -> Result<()> {
    for d in 1..path.len() {
        let Some((at, ind)) = locate(lines, &path[..d])? else { return Ok(()) };
        let v = inline_value(code(&lines[at])).to_string();
        if !v.starts_with('{') {
            continue;
        }
        let Ok(Value::Mapping(m)) = serde_yaml::from_str::<Value>(&v) else { continue };
        let head = &lines[at][..indent(&lines[at])];
        let mut out = vec![format!("{head}{}:", lines[at].trim_start().split(':').next().unwrap_or(""))];
        for (k, val) in &m {
            out.extend(render(k.as_str().unwrap_or_default(), val, ind + 2)?);
        }
        lines.splice(at..at + 1, out);
    }
    Ok(())
}

fn set_lines(lines: &mut Vec<String>, path: &[String], value: &Value) -> Result<()> {
    unfold(lines, path)?;
    if let Some((at, ind)) = locate(lines, path)? {
        let (end, _) = block(lines, at);
        // The key's comment stays with a value on its line (or text of more lines, `|` there).
        let comment = if !value.is_mapping() && !value.is_sequence() {
            comment_start(&lines[at]).map(|c| lines[at][c..].to_string())
        } else {
            None
        };
        let mut new = render_step(path.last().unwrap(), value, ind)?;
        if let (Some(c), Some(first)) = (comment, new.first_mut()) {
            first.push_str(&c);
        }
        lines.splice(at..end, new);
        return Ok(());
    }
    let mut depth = path.len() - 1;
    let parent = loop {
        if depth == 0 {
            break None;
        }
        if let Some(p) = locate(lines, &path[..depth])? {
            break Some(p);
        }
        depth -= 1;
    };
    let mut nested = value.clone();
    for key in path[depth + 1..].iter().rev() {
        let mut m = Mapping::new();
        m.insert(Value::String(key.clone()), nested);
        nested = Value::Mapping(m);
    }
    match parent {
        None => {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            lines.extend(render(&path[0], &if depth + 1 == path.len() { value.clone() } else { nested_from(&path[1..], value) }, 0)?);
        }
        Some((at, ind)) => {
            let v = inline_value(&lines[at]);
            ensure!(v.is_empty() || v.starts_with('#'), "{} is written inline", path[..depth].join("."));
            let (end, child) = block(lines, at);
            let child_ind = child.unwrap_or(ind + 2);
            lines.splice(end..end, render(&path[depth], &nested, child_ind)?);
        }
    }
    Ok(())
}

fn nested_from(rest: &[String], value: &Value) -> Value {
    let mut v = value.clone();
    for key in rest.iter().rev() {
        let mut m = Mapping::new();
        m.insert(Value::String(key.clone()), v);
        v = Value::Mapping(m);
    }
    v
}

fn unset_lines(lines: &mut Vec<String>, path: &[String]) -> Result<bool> {
    unfold(lines, path)?;
    let Some((at, _)) = locate(lines, path)? else { return Ok(false) };
    let (end, _) = block(lines, at);
    lines.drain(at..end);
    // An item left with nothing under it stays: `- vscode:` is on.
    if path.len() > 1 && !path.last().and_then(|_| path.get(path.len() - 2)).is_some_and(|k| item_name(k).is_some()) {
        let parent = &path[..path.len() - 1];
        if let Some((p, _)) = locate(lines, parent)? {
            let (pend, child) = block(lines, p);
            if child.is_none() && pend == p + 1 && inline_value(&lines[p]).is_empty() {
                unset_lines(lines, parent)?;
            }
        }
    }
    Ok(true)
}

pub fn shown_path(path: &[String]) -> String {
    let mut out = String::new();
    for (i, k) in path.iter().enumerate() {
        let k = if i == 0 { crate::lang::word_of(k) } else { k };
        if k.is_empty() || k.contains(['.', '[', ']', '"', ' ', '/', '~']) {
            out += &format!("[\"{k}\"]");
        } else {
            if !out.is_empty() {
                out.push('.');
            }
            out += k;
        }
    }
    out
}

pub fn shown_value(v: &Value) -> String {
    // (Never its text: it's said where anyone may read it.)
    if plain_secret(v).is_some() || matches!(v, Value::Tagged(t) if t.tag == "secret") {
        return "a secret".into();
    }
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Null => "nothing".into(),
        Value::Bool(_) | Value::Number(_) => serde_yaml::to_string(v).unwrap_or_default().trim().to_string(),
        _ => serde_json::to_string(v).unwrap_or_default(),
    };
    crate::file_diff::say(&text)
}

/// `changed` false: the file said so already.
pub fn said(op: &Op, file: &str, changed: bool) -> String {
    match (op, changed) {
        (Op::Set { path, value }, true) => format!("✓ {} is {} in {file}", shown_path(path), shown_value(value)),
        (Op::Unset { path }, true) => format!("✓ {} is out of {file}", shown_path(path)),
        (Op::Add { path, value }, true) => format!("✓ Added {} to {} in {file}", shown_value(value), shown_path(path)),
        (Op::Remove { path, value }, true) => format!("✓ Removed {} from {} in {file}", shown_value(value), shown_path(path)),
        (Op::Set { path, value }, false) => format!("✓ {} is {} in {file} already", shown_path(path), shown_value(value)),
        (Op::Unset { path }, false) => format!("✓ {file} has no {} already", shown_path(path)),
        (Op::Add { path, value }, false) => format!("✓ {} is in {} in {file} already", shown_value(value), shown_path(path)),
        (Op::Remove { path, value }, false) => format!("✓ {} isn't in {} in {file}", shown_value(value), shown_path(path)),
        (Op::Replace { path, value, with }, true) => format!("✓ Replaced {} with {} in {} in {file}", shown_value(value), shown_value(with), shown_path(path)),
        (Op::Replace { path, with, .. }, false) => format!("✓ {} is in {} in {file} already", shown_value(with), shown_path(path)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_that_an_on_block_disagrees_with() {
        let here = crate::lang::Facts::here();
        let text = "from nixpkgs import nodejs\n\nuser ada {\n\t// The other's.\n\ton OTHER {\n\t\tpackages {\n\t\t\tnodejs 20\n\t\t}\n\t}\n}\n".replace("OTHER", if here.system == "linux" { "macos" } else { "linux" });
        let add = |v: &str| apply(&text, &Op::Add { path: vec!["packages".into()], value: v.into() });
        assert_eq!(add("nodejs").unwrap(), text.replace("\t// The", "\tpackages {\n\t\tnodejs\n\t}\n\t// The"));
        let e = add("nodejs@22").unwrap_err().to_string();
        assert!(e.starts_with("the file can't have both: line ") && e.contains("nodejs has two values on ") && e.ends_with("Change the on block too"), "{e}");
    }

    #[test]
    fn says_what_changed() {
        let p = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(said(&Op::Set { path: p(&["env", "EDITOR"]), value: s("nvim") }, "user.nami", true), "✓ environment.EDITOR is nvim in user.nami");
        assert_eq!(parse_path("environment.EDITOR").unwrap(), ["env", "EDITOR"]);
        assert_eq!(parse_path("exclude").unwrap(), ["without"]);
        assert_eq!(parse_path("services.web.environment.PORT").unwrap(), ["services", "web", "env", "PORT"]);
        assert_eq!(said(&Op::Set { path: p(&["namios", "dock", "on"]), value: Value::Bool(false) }, "system.nami", true), "✓ namios.dock.on is off in system.nami");
        assert_eq!(said(&Op::Add { path: p(&["packages"]), value: s("tree") }, "user.nami", true), "✓ Added tree to packages in user.nami");
        assert_eq!(said(&Op::Unset { path: p(&["files", "~/.gitconfig", "user"]) }, "user.nami", true), "✓ files[\"~/.gitconfig\"].user is out of user.nami");
        assert_eq!(said(&Op::Add { path: p(&["packages"]), value: s("tree") }, "user.nami", false), "✓ tree is in packages in user.nami already");
        let secret = Value::Mapping([(s("!secret"), s("hunter2"))].into_iter().collect());
        assert_eq!(said(&Op::Set { path: p(&["env", "TOKEN"]), value: secret }, "user.nami", true), "✓ environment.TOKEN is a secret in user.nami");
    }

    fn s(v: &str) -> Value {
        Value::String(v.into())
    }
    fn p(path: &str) -> Vec<String> {
        parse_path(path).unwrap()
    }

    #[test]
    fn edits_under_a_list_item() {
        let text = "packages:\n  - git\n  - vscode:\n      ~/.config/Code/User/settings.json:\n        mutable: true\n        content: { editor.fontSize: 14 }  # mine\n  - jq\n";
        let path = vec!["packages".into(), "- vscode".into(), "~/.config/Code/User/settings.json".into(), "content".into(), "editor.fontSize".into()];
        let t = apply(text, &Op::Set { path: path.clone(), value: Value::from(16) }).unwrap();
        assert_eq!(t, "packages:\n  - git\n  - vscode:\n      ~/.config/Code/User/settings.json:\n        mutable: true\n        content:\n          editor.fontSize: 16\n  - jq\n");
        let mut added = path.clone();
        *added.last_mut().unwrap() = "files.autoSave".into();
        let t = apply(&t, &Op::Set { path: added, value: s("afterDelay") }).unwrap();
        assert!(t.contains("          editor.fontSize: 16\n          files.autoSave: afterDelay\n  - jq\n"), "{t}");
        let t = apply(&t, &Op::Unset { path }).unwrap();
        assert!(t.contains("        content:\n          files.autoSave: afterDelay\n  - jq\n"), "{t}");
        assert!(apply(text, &Op::Set { path: vec!["packages".into(), "- nope".into(), "x".into()], value: s("y") }).is_err());
    }

    const CONFIG: &str = "# my laptop\npackages:\n  - firefox   # browser\n  - jq\n\nkeep-generations: 5  # enough\nhome:\n  env:\n    EDITOR: nvim\n  files:\n    .gitconfig:\n      user: { name: Ada }\n";

    /// A new secret is written plainly, `{ "!secret": ... }`, which editors read as YAML; in a
    /// file that writes its secrets with the `!secret` tag, with the tag too.
    #[test]
    fn a_secret_from_json() {
        let op = Op::from_json(r#"{"set": {"path": ["files", "/run/nami/secrets/backup-password"], "value": {"!secret": "hunter2"}}}"#).unwrap();
        let t = apply("packages:\n  - jq\n", &op).unwrap();
        assert!(t.contains("/run/nami/secrets/backup-password: { \"!secret\": \"hunter2\" }\n"), "{t}");
        assert!(crate::yaml_text::strays(&t).is_empty(), "the one way to write it: {:?}", crate::yaml_text::strays(&t));
        let tagged = "env:\n  A: !secret \"YWdl\"\n";
        let t = apply(tagged, &op).unwrap();
        assert!(t.contains("/run/nami/secrets/backup-password: !secret hunter2"), "{t}");
        let plain = "env:\n  A: { \"!secret\": \"YWdl\" }\n";
        let t = apply(plain, &op).unwrap();
        assert!(t.contains("backup-password: { \"!secret\": \"hunter2\" }"), "{t}");
        // Typed with the tag, in a file without one: plainly.
        let tag = Value::Tagged(Box::new(serde_yaml::value::TaggedValue { tag: serde_yaml::value::Tag::new("secret"), value: s("tok") }));
        let t = apply("packages: []\n", &Op::Set { path: p("env.TOKEN"), value: tag.clone() }).unwrap();
        assert!(t.contains("TOKEN: { \"!secret\": \"tok\" }"), "{t}");
        let t = apply("packages: []\n", &Op::Add { path: p("list"), value: Value::Mapping([(s("!secret"), s("x\ny"))].into_iter().collect()) }).unwrap();
        assert!(t.contains("list:\n  - { \"!secret\": \"x\\ny\" }"), "{t}");
        // A map with more than that one key is a map.
        let two: Value = serde_yaml::from_str("{ \"!secret\": a, b: c }").unwrap();
        let t = apply("packages: []\n", &Op::Set { path: p("files.x"), value: two }).unwrap();
        assert!(t.contains("x:\n    '!secret': a\n    b: c"), "{t}");
    }

    #[test]
    fn tagged_text() {
        let secret = Value::Tagged(Box::new(serde_yaml::value::TaggedValue { tag: serde_yaml::value::Tag::new("secret"), value: s("a=1\nb=2\n") }));
        let path = vec!["files".to_string(), "~/.npmrc".to_string()];
        let t = apply("env:\n  A: !secret x\n", &Op::Set { path, value: secret.clone() }).unwrap();
        assert!(t.contains(": !secret |\n    a=1\n    b=2\n"), "{t}");
        assert_eq!(serde_yaml::from_str::<Value>(&t).unwrap()["files"]["~/.npmrc"], secret);
    }

    #[test]
    fn a_list_in_brackets_is_written_out_when_changed() {
        let t = apply("packages: [jq, git]\nhistory: 5\n", &Op::Add { path: p("packages"), value: s("tree") }).unwrap();
        assert_eq!(t, "packages:\n  - jq\n  - git\n  - tree\nhistory: 5\n");
        let t = apply("packages: [jq, git, tree]\n", &Op::Remove { path: p("packages"), value: s("jq") }).unwrap();
        assert_eq!(t, "packages:\n  - git\n  - tree\n");
    }

    #[test]
    fn what_nami_writes_is_a_key_a_line() {
        let v: Value = serde_yaml::from_str("[{ name: ada, groups: [wheel, audio] }, [a, b], { vim: { version: '9.1' } }, {}]").unwrap();
        let t = apply("history: 5\n", &Op::Set { path: p("things"), value: v.clone() }).unwrap();
        assert_eq!(t, "history: 5\nthings:\n  - name: ada\n    groups:\n      - wheel\n      - audio\n  - - a\n    - b\n  - vim:\n      version: '9.1'\n  - {}\n");
        assert!(crate::yaml_text::strays(&t).is_empty(), "{t}");
        let t = apply("packages:\n  - git\n", &Op::Add { path: p("packages"), value: serde_yaml::from_str("{ python3: '3.12', extra: [requests] }").unwrap() }).unwrap();
        assert_eq!(t, "packages:\n  - git\n  - python3: '3.12'\n    extra:\n      - requests\n");
    }

    #[test]
    fn set_scalars_keep_trailing_comment_and_create_parents() {
        let t = apply(CONFIG, &Op::Set { path: p("keep-generations"), value: 7.into() }).unwrap();
        assert!(t.contains("history: 7 # enough") || t.contains("history: 7  # enough"), "the old name is renamed in place: {t}");
        let t = apply(&t, &Op::Set { path: p("home.aliases.ll"), value: s("ls -la") }).unwrap();
        assert!(t.contains("  aliases:\n    ll: ls -la"), "{t}");
        let t = apply("packages: []\n", &Op::Set { path: p("home.env.PAGER"), value: s("less") }).unwrap();
        assert_eq!(t, "packages: []\nhome:\n  env:\n    PAGER: less\n");
    }

    #[test]
    fn the_comment_over_the_next_key_stays() {
        let t = apply("hostname: namios\n# The apps.\npackages:\n  - namios\n", &Op::Set { path: p("hostname"), value: s("laptop") }).unwrap();
        assert_eq!(t, "hostname: laptop\n# The apps.\npackages:\n  - namios\n");
        let t = apply("users:\n  ada:\n    admin: true\n    # hers\n# Theirs.\nkeyboard: us\n", &Op::Set { path: p("users.ada"), value: serde_yaml::from_str("{admin: false}").unwrap() }).unwrap();
        assert!(t.contains("# Theirs.\nkeyboard: us\n"), "{t}");
    }

    #[test]
    fn unset_removes_empty_parents() {
        let t = apply(CONFIG, &Op::Unset { path: p("home.env.EDITOR") }).unwrap();
        assert!(!t.contains("env:") && t.contains("home:\n  files:"), "{t}");
        let t = apply(&t, &Op::Unset { path: p(r#"home.files[".gitconfig"]"#) }).unwrap();
        assert!(!t.contains("home:"), "{t}");
    }

    #[test]
    fn replace_a_nested_block() {
        let mut v = Mapping::new();
        v.insert(s("mutable"), Value::Bool(true));
        v.insert(s("content"), serde_yaml::from_str("{ user: { name: Ada } }").unwrap());
        let t = apply(CONFIG, &Op::Set { path: p(r#"home.files[".gitconfig"]"#), value: Value::Mapping(v) }).unwrap();
        assert!(t.contains("mutable: true") && t.contains("# my laptop"), "{t}");
    }

    #[test]
    fn multi_line_text_and_dotted_keys() {
        let t = apply(CONFIG, &Op::Set { path: vec!["home".into(), "files".into(), ".vimrc".into()], value: s("set number\n\nsyntax on\n") }).unwrap();
        assert!(t.contains("    .vimrc: |\n      set number\n\n      syntax on\n"), "{t}");
        let t = apply(&t, &Op::Set { path: vec!["settings".into(), "org.gnome.desktop.interface".into(), "color-scheme".into()], value: s("prefer-dark") }).unwrap();
        assert!(t.ends_with("settings:\n  org.gnome.desktop.interface:\n    color-scheme: prefer-dark\n"), "{t}");
        let t = apply("a: 1\n", &Op::Set { path: p("b"), value: s("  indented\nno newline") }).unwrap();
        assert_eq!(serde_yaml::from_str::<Value>(&t).unwrap()["b"], s("  indented\nno newline"));
    }

    /// A `#` in quotes is the value's, not a comment: set again, the old value's end was once
    /// kept as a comment (`wallpaper: /b.png #1.png'  # mine`), and grew each time.
    #[test]
    fn a_hash_in_quotes_is_the_value() {
        let file = "namios:\n  appearance:\n    wallpaper: '/a #1.png'  # mine\n";
        let t = apply(file, &Op::Set { path: p("namios.appearance.wallpaper"), value: s("/b.png") }).unwrap();
        assert_eq!(t, "namios:\n  appearance:\n    wallpaper: /b.png  # mine\n");
        let t = apply(file, &Op::Set { path: p("namios.appearance.wallpaper"), value: s("/c #2.png") }).unwrap();
        assert_eq!(apply(&t, &Op::Set { path: p("namios.appearance.wallpaper"), value: s("/c #2.png") }).unwrap(), t);
        for (line, comment) in [("a: 'x #y'  # z", Some("  # z")), ("a: \"x #y\\\" #\" # z", Some(" # z")), ("a: 'it''s #1'", None), ("- 'x #y' # z", Some(" # z")), ("a: it's #1", Some(" #1")), ("a: x#y", None), ("# all", Some("# all"))] {
            assert_eq!(comment_start(line).map(|c| &line[c..]), comment, "{line}");
        }
    }

    /// An app from another source: its line changed where it is, its comment and its setup
    /// kept; a kept version that doesn't carry over is written out a line again.
    #[test]
    fn an_item_is_replaced_in_place() {
        let file = "# mine\npackages:\n  - jq\n  - firefox   # browser\n  - nixpkgs:fish:\n      login-shell: true  # fish\n  - gimp: \"2.10\"  # old\n\nenv:\n  A: b\n";
        let r = |value: Value, with: Value| apply(file, &Op::Replace { path: p("packages"), value, with }).unwrap();
        assert_eq!(r(s("firefox"), s("flathub:org.mozilla.firefox")), file.replace("  - firefox   # browser", "  - flathub:org.mozilla.firefox   # browser"));
        let fish = |k: &str| Value::Mapping([(s(k), Value::Mapping([(s("login-shell"), Value::Bool(true))].into_iter().collect()))].into_iter().collect());
        assert_eq!(r(fish("nixpkgs:fish"), fish("aur:fish")), file.replace("  - nixpkgs:fish:\n", "  - aur:fish:\n"));
        let pinned = Value::Mapping([(s("gimp"), s("2.10"))].into_iter().collect());
        assert_eq!(r(pinned, s("flathub:org.gimp.GIMP")), file.replace("  - gimp: \"2.10\"  # old", "  - flathub:org.gimp.GIMP  # old"));
        // Listed already: the old one just goes.
        assert_eq!(r(s("firefox"), s("jq")), file.replace("  - firefox   # browser\n", ""));
        assert!(apply(file, &Op::Replace { path: p("packages"), value: s("vlc"), with: s("flathub:org.videolan.VLC") }).is_err());
        let t = apply("packages: [jq, firefox]\n", &Op::Replace { path: p("packages"), value: s("firefox"), with: s("cask:firefox") }).unwrap();
        assert_eq!(t, "packages:\n  - jq\n  - cask:firefox\n");
        let op = Op::from_json(r#"{"replace": {"path": ["packages"], "value": "firefox", "with": "flathub:org.mozilla.firefox"}}"#).unwrap();
        assert!(apply(file, &op).unwrap().contains("- flathub:org.mozilla.firefox   # browser"));
    }

    /// Text of more than one line in a list: `- |`, its lines under it (it was refused).
    #[test]
    fn text_of_lines_in_a_list() {
        let list = Value::Sequence(vec![s("two\nlines"), s(" lead\nmore\n"), s("one")]);
        let t = apply("history: 5\n", &Op::Set { path: p("things"), value: list.clone() }).unwrap();
        assert_eq!(t, "history: 5\nthings:\n  - |-\n    two\n    lines\n  - |2\n     lead\n    more\n  - one\n");
        assert_eq!(crate::yaml_text::from_str(&t).unwrap()["things"], list);
        let t = apply("namios:\n  components:\n    - a\n", &Op::Add { path: p("namios.components"), value: s("b\nc") }).unwrap();
        assert_eq!(t, "namios:\n  components:\n    - a\n    - |-\n      b\n      c\n");
    }

    const LAPTOP: &str = "// Ada's.\nfrom ./desktops import hyprland\nfrom github.com/ada/tools import {\n\tlint\n\tvpn as work-vpn\n}\nfrom nixpkgs import {\n\tfirefox\n\tvim\n\tpython3\n\tgit\n\tprinting\n}\n\nsystem laptop {\n\ttimezone Europe/Copenhagen  // home\n\tpackages {\n\t\tfirefox   // browser\n\t\t// Editors.\n\t\tvim\n\t\tpython3 3.12\n\t\thyprland\n\t\tlint\n\t\twork-vpn\n\t\tgit {\n\t\t\t~/.gitconfig {\n\t\t\t\tuser { name \"Ada\" }\n\t\t\t\tpull {\n\t\t\t\t\trebase true  // always\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n\texclude {\n\t\tprinting\n\t}\n\tenvironment {\n\t\tEDITOR \"vim\"\n\t\tPAGER  \"less\"\n\t}\n}\n";

    /// In nami's own language an edit changes its own lines and no others.
    #[test]
    fn edits_in_the_language() {
        let set = |path: &[&str], value: Value| apply(LAPTOP, &Op::Set { path: path.iter().map(|s| s.to_string()).collect(), value }).unwrap();
        let of = |from: &str, to: &str| {
            assert!(LAPTOP.contains(from), "{from}");
            LAPTOP.replacen(from, to, 1)
        };
        let list = |op: Op| apply(LAPTOP, &op).unwrap();
        assert_eq!(list(Op::Add { path: p("packages"), value: s("gimp") }), of("\t\t}\n\t}\n\texclude", "\t\t}\n\t\tgimp\n\t}\n\texclude").replacen("\tprinting\n}", "\tprinting\n\tgimp\n}", 1), "in both places");
        assert_eq!(list(Op::Add { path: p("packages"), value: s("vim") }), LAPTOP, "there already");
        assert_eq!(list(Op::Remove { path: p("packages"), value: s("vim") }), of("\t\tvim\n", "").replacen("\tvim\n", "", 1));
        assert_eq!(list(Op::Replace { path: p("packages"), value: s("firefox"), with: s("flathub:org.mozilla.firefox") }), of("}\n\nsystem", "}\nfrom flathub import org.mozilla.firefox as firefox\n\nsystem").replacen("\tfirefox\n", "", 1), "its line, comment and all, is another's firefox now");
        assert_eq!(list(Op::Add { path: p("without"), value: s("cups") }), of("\t\tprinting\n", "\t\tprinting\n\t\tcups\n").replacen("\tprinting\n}", "\tprinting\n\tcups\n}", 1));
        assert_eq!(list(Op::Remove { path: p("without"), value: s("printing") }), of("\texclude {\n\t\tprinting\n\t}\n", "").replacen("\tprinting\n}", "}", 1));
        // An import goes with the last use of it, and only that one.
        assert_eq!(list(Op::Remove { path: p("packages"), value: s("./desktops/hyprland") }), of("from ./desktops import hyprland\n", "").replacen("\t\thyprland\n", "", 1));
        assert_eq!(list(Op::Remove { path: p("packages"), value: s("github:ada/tools/packages/vpn") }), of("\tvpn as work-vpn\n", "").replacen("\t\twork-vpn\n", "", 1));
        assert_eq!(set(&["timezone"], s("UTC")), of("Europe/Copenhagen", "UTC"));
        assert_eq!(set(&["hostname"], s("desk")), of("system laptop", "system desk"));
        assert_eq!(set(&["env", "PAGER"], s("bat")), of("PAGER  \"less\"", "PAGER  \"bat\""));
        assert_eq!(set(&["env", "N"], Value::from(5)), of("\"less\"\n", "\"less\"\n\t\tN      \"5\"\n"));
        assert_eq!(set(&["packages", "- git", "~/.gitconfig", "pull", "rebase"], Value::Bool(false)), of("rebase true  // always", "rebase false  // always"));
        assert_eq!(set(&["packages", "- git", "~/.gitconfig", "user", "email"], s("ada@example.org")), of("user { name \"Ada\" }", "user {\n\t\t\t\t\tname \"Ada\"\n\t\t\t\t\temail \"ada@example.org\"\n\t\t\t\t}"));
        assert_eq!(set(&["namios", "dock", "on"], Value::Bool(false)), of("\t}\n}\n", "\t}\n\tnamios {\n\t\tdock {\n\t\t\ton false\n\t\t}\n\t}\n}\n"));
        assert_eq!(set(&["env", "TOKEN"], Value::Mapping([(s("!secret"), s("x"))].into_iter().collect())), of("\"less\"\n", "\"less\"\n\t\tTOKEN  secret \"x\"\n"));
        assert_eq!(apply("user ada { }\n", &Op::Add { path: p("packages"), value: s("jq") }).unwrap(), "from nixpkgs import jq\n\nuser ada {\n\tpackages {\n\t\tjq\n\t}\n}\n");
        let t = apply("from nixpkgs import jq\nuser ada {\n\tpackages {\n\t\tjq\n\t}\n}\n", &Op::Set { path: vec!["files".into(), "~/x".into()], value: s("a\n\n b\n") }).unwrap();
        assert_eq!(t, "from nixpkgs import jq\nuser ada {\n\tpackages {\n\t\tjq\n\t}\n\tfiles {\n\t\t~/x `\n\t\t\ta\n\n\t\t\t b\n\t\t\t`\n\t}\n}\n");
    }

    /// The laws, on every real file (NAMI_LANG_PAIRS, as src/lang.rs's): put back what was read and
    /// nothing changes; change, add or take out anything at all, and what's read is that, with
    /// every line it isn't about still there.
    #[test]
    #[ignore]
    fn every_real_file_edits() {
        fn paths(v: &Value, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
            if let Value::Mapping(m) = v {
                for (k, v) in m {
                    let Some(k) = k.as_str() else { continue };
                    at.push(k.into());
                    out.push(at.clone());
                    paths(v, at, out);
                    if let Value::Sequence(l) = v {
                        for x in l {
                            if let Some((k, v)) = x.as_mapping().filter(|m| m.len() == 1).and_then(|m| m.iter().next()) {
                                at.push(format!("- {}", k.as_str().unwrap_or_default()));
                                paths(v, at, out);
                                at.pop();
                            }
                        }
                    }
                    at.pop();
                }
            }
        }
        let (mut edits, mut bad) = (0, Vec::new());
        for f in std::fs::read_dir(std::env::var("NAMI_LANG_PAIRS").unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "nami")) {
            let text = std::fs::read_to_string(&f).unwrap();
            let v = crate::lang::from_str(&text).unwrap();
            assert_eq!(crate::lang::put(&text, &v).unwrap(), text, "{}", f.display());
            let mut all = Vec::new();
            paths(&v, &mut Vec::new(), &mut all);
            for path in all {
                let is = get_mut(&mut v.clone(), &path).cloned().unwrap_or_default();
                let mut ops = vec![Op::Unset { path: path.clone() }, Op::Set { path: path.clone(), value: s("new \"text\"") }];
                if let Value::Mapping(_) = is {
                    ops.push(Op::Set { path: path.iter().cloned().chain(["new-one".into()]).collect(), value: s("a\nb\n") });
                }
                if let Value::Sequence(l) = &is {
                    ops.pop();
                    ops.push(Op::Add { path: path.clone(), value: s("new-one") });
                    for x in l.iter().take(4) {
                        ops.push(Op::Remove { path: path.clone(), value: x.clone() });
                        ops.push(Op::Replace { path: path.clone(), value: x.clone(), with: s("new-one") });
                    }
                }
                for op in ops {
                    // (What the file's words don't allow, such as text for a set of names, may be refused.)
                    edits += 1;
                    let comments = |t: &str| t.lines().filter(|l| l.trim_start().starts_with("//")).count();
                    // A test is a command and its answer, and a computer has a name: anything else is refused.
                    let test = crate::lang::is(&text) && text.lines().any(|l| l.starts_with("test "));
                    let must_not = match &op {
                        Op::Set { path, value } => test && (path.len() == 1 || path.len() == 2 && path[1] == "new-one") && value.is_string(),
                        op if format!("{op:?}").contains("path: [\"runtime-deps\"") => true,
                        Op::Unset { path } => path.len() == 1 && ["hostname", "name"].contains(&path[0].as_str()),
                        _ => false,
                    };
                    if must_not {
                        if apply(&text, &op).is_ok() && !(test && path.len() == 1 && matches!(&op, Op::Set { path, .. } if path.len() == 2)) {
                            bad.push(format!("{}: {op:?}: took it", f.display()));
                        }
                        continue;
                    }
                    // (A comment inside what's replaced goes with it.)
                    let plain = !matches!(&op, Op::Replace { value, .. } if !value.is_string());
                    match apply(&text, &op) {
                        Ok(t) if plain && matches!(op, Op::Add { .. } | Op::Replace { .. }) && comments(&t) < comments(&text) => bad.push(format!("{}: {op:?}: lost a comment", f.display())),
                        Ok(_) => {}
                        Err(e) => bad.push(format!("{}: {op:?}: {e}", f.file_name().unwrap().to_string_lossy())),
                    }
                }
            }
        }
        println!("{edits} edits, {} refused or wrong", bad.len());
        assert!(bad.is_empty(), "{} of {edits}:\n{}", bad.len(), bad.iter().take(40).map(|b| b.chars().take(330).collect::<String>()).collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn a_repositorys_package_goes_in_by_its_import() {
        let add = |text: &str, v: &str| apply(text, &Op::Add { path: vec!["packages".into()], value: v.into() }).unwrap();
        let t = add("from nixpkgs import git\n\nuser ada {\n\tpackages {\n\t\tgit\n\t}\n}\n", "github:numtide/llm-agents.nix#orca");
        assert_eq!(t, "from nixpkgs import git\nfrom github.com/numtide/llm-agents.nix import orca\n\nuser ada {\n\tpackages {\n\t\tgit\n\t\torca\n\t}\n}\n");
        let gone = apply(&t, &Op::Remove { path: vec!["packages".into()], value: "github:numtide/llm-agents.nix#orca".into() }).unwrap();
        assert!(!gone.contains("orca"), "{gone}");
        // One at a branch has no import: by its address.
        assert!(add("user ada {\n\tpackages {\n\t}\n}\n", "github:ada/tools@v2#greet").contains("\t\tgithub:ada/tools@v2#greet\n"));
    }
}
