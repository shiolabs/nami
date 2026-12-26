//! A problem in a nami file as data for agents: what kind it is (its reason), where it is as a
//! JSON Pointer, and the edit that fixes it, as `nami config json` takes it.

use serde_json::{json, Value};

use crate::config::{Diagnostic, Severity};

/// One step from the top of a file to a value: a key, or a list's item (with its name when
/// it's a group, `- cask:`).
#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    Key(String),
    Item(usize, Option<String>),
}

/// Where a line's value is: its steps, and the item's text when it's a plain list item.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Located {
    pub segs: Vec<Seg>,
    pub item: Option<String>,
}

impl Located {
    /// The JSON Pointer of the value (RFC 6901): `/packages/3`.
    pub fn pointer(&self) -> String {
        self.segs
            .iter()
            .map(|s| match s {
                Seg::Key(k) => format!("/{}", k.replace('~', "~0").replace('/', "~1")),
                Seg::Item(i, _) => format!("/{i}"),
            })
            .collect()
    }

    /// The path `nami config json` takes to the list or map holding it: keys, and `- name`
    /// for a group; a plain item is left off (it's the value).
    pub fn edit_path(&self, upto: usize) -> Vec<String> {
        let segs = &self.segs[..upto.min(self.segs.len())];
        segs.iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                // A group's name is its item's step already: `- cask`, not `- cask` and `cask`.
                Seg::Key(k) if i > 0 && matches!(&segs[i - 1], Seg::Item(_, Some(n)) if n == k) => None,
                Seg::Key(k) => Some(k.clone()),
                Seg::Item(_, Some(n)) => Some(format!("- {n}")),
                Seg::Item(_, None) => None,
            })
            .collect()
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner.to_string();
        }
    }
    s.to_string()
}

fn without_comment(s: &str) -> &str {
    match crate::config_edit::comment_start(s) {
        Some(at) => s[..at].trim_end(),
        None => s.trim_end(),
    }
}

/// `key: rest` (or `"key": rest`), the key unquoted.
fn key_of(s: &str) -> Option<(String, &str)> {
    let s = without_comment(s);
    let (k, rest) = if let Some(r) = s.strip_prefix('"') {
        let end = r.find('"')?;
        (&r[..end], r[end + 1..].strip_prefix(':')?)
    } else if let Some(r) = s.strip_prefix('\'') {
        let end = r.find('\'')?;
        (&r[..end], r[end + 1..].strip_prefix(':')?)
    } else {
        let at = s.find(": ").or_else(|| s.strip_suffix(':').map(|t| t.len()))?;
        (&s[..at], &s[at + 1..])
    };
    (!k.is_empty() && !k.starts_with("- ")).then(|| (k.to_string(), rest.trim()))
}

struct Frame {
    indent: isize,
    seg: Option<Seg>,
    items: usize,
    is_item: bool,
}

/// [`locate`] in nami's language: the deepest thing that starts on the line.
fn locate_in_language(text: &str, line: usize) -> Option<Located> {
    let all = crate::lang::places(text).ok()?;
    let (path, _, _) = all.iter().filter(|(_, from, _)| *from == line).max_by_key(|(p, _, _)| p.len())?;
    let mut segs = Vec::new();
    for (i, k) in path.iter().enumerate() {
        segs.push(match k.strip_prefix("- ") {
            Some(name) => {
                let list = &path[..i];
                let mut at = all.iter().filter(|(p, _, _)| p.len() == i + 1 && p.starts_with(list)).map(|(p, _, _)| &p[i]);
                Seg::Item(at.position(|x| x == k)?, Some(name.to_string()))
            }
            None => Seg::Key(k.clone()),
        });
    }
    let item = path.last().and_then(|k| k.strip_prefix("- ")).filter(|_| !all.iter().any(|(p, _, _)| p.len() > path.len() && p.starts_with(path))).map(String::from);
    Some(Located { segs, item })
}

/// The value written on `line` (1-based) of a block-style YAML file, as nami files are.
pub fn locate(text: &str, line: usize) -> Option<Located> {
    if line == 0 {
        return None;
    }
    if crate::lang::is(text) {
        return locate_in_language(text, line);
    }
    let mut stack: Vec<Frame> = vec![Frame { indent: -1, seg: None, items: 0, is_item: false }];
    let mut scalar_above: Option<isize> = None;
    let mut item = None;
    for (n, l) in text.lines().enumerate().take(line) {
        let t = l.trim();
        let ind = (l.len() - l.trim_start().len()) as isize;
        if let Some(s) = scalar_above {
            if t.is_empty() || ind > s {
                continue;
            }
            scalar_above = None;
        }
        if t.is_empty() || t.starts_with('#') || t == "---" {
            continue;
        }
        item = None;
        let mut content = t;
        let mut at = ind;
        if content == "-" || content.starts_with("- ") {
            while stack.len() > 1 && (stack.last().unwrap().indent > at || (stack.last().unwrap().indent == at && stack.last().unwrap().is_item)) {
                stack.pop();
            }
            let parent = stack.last_mut().unwrap();
            let i = parent.items;
            parent.items += 1;
            let rest = content.strip_prefix('-').unwrap().trim_start();
            let named = key_of(rest).map(|(k, _)| k);
            stack.push(Frame { indent: at, seg: Some(Seg::Item(i, named)), items: 0, is_item: true });
            if rest.is_empty() {
                continue;
            }
            at += (content.len() - rest.len()) as isize;
            content = rest;
            if key_of(content).is_none() {
                item = Some(unquote(without_comment(content)));
                if n + 1 == line {
                    break;
                }
                continue;
            }
        }
        if let Some((k, rest)) = key_of(content) {
            while stack.len() > 1 && stack.last().unwrap().indent >= at && !(stack.last().unwrap().is_item && stack.last().unwrap().indent < at) {
                stack.pop();
            }
            stack.push(Frame { indent: at, seg: Some(Seg::Key(k)), items: 0, is_item: false });
            if rest.starts_with('|') || rest.starts_with('>') {
                scalar_above = Some(at);
            }
        }
    }
    let segs: Vec<Seg> = stack.into_iter().filter_map(|f| f.seg).collect();
    (!segs.is_empty()).then_some(Located { segs, item })
}

/// The value at a JSON Pointer of a parsed file.
fn at_pointer<'a>(v: &'a serde_yaml::Value, segs: &[Seg]) -> Option<&'a serde_yaml::Value> {
    let mut cur = v;
    for s in segs {
        cur = match s {
            Seg::Key(k) => cur.get(k.as_str())?,
            Seg::Item(i, _) => cur.as_sequence()?.get(*i)?,
        };
    }
    Some(cur)
}

/// The names a hint suggests: `did you mean `rg` or `ripgrep`?`.
pub fn suggested(hint: &str) -> Vec<String> {
    if !hint.contains("did you mean") {
        return Vec::new();
    }
    let after = hint.split("did you mean").nth(1).unwrap_or_default();
    let ticked: Vec<String> = after.split('`').skip(1).step_by(2).map(String::from).filter(|s| !s.is_empty()).collect();
    if !ticked.is_empty() {
        return ticked;
    }
    after.trim_start_matches(':').trim().trim_end_matches(['?', ')']).split(", ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// How a file is named to `nami config`: --user, --system or --file.
pub fn file_flag(file: &str) -> String {
    let p = std::path::Path::new(file);
    if p == crate::cmd::files::personal_config() {
        "--user".into()
    } else if crate::cmd::files::is_system_config(p) {
        "--system".into()
    } else {
        format!("--file {}", shell_word(file))
    }
}

/// A word as a shell reads it back: quoted when it needs to be.
pub fn shell_word(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@+,%".contains(c)) {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', "'\\''"))
    }
}

/// A fix that edits the file: the edit (one, or a list in order) and the command that makes it.
pub fn edit_fix(file: &str, description: String, ops: Vec<Value>) -> Value {
    let patch = if ops.len() == 1 { ops[0].clone() } else { Value::Array(ops) };
    let command = format!("nami config {} json {}", file_flag(file), shell_word(&patch.to_string()));
    json!({ "description": description, "file": file, "patch": patch, "command": command })
}

/// What kind of problem a diagnostic is, in a word scripts match on (`REASONS`).
pub fn reason_of(d: &Diagnostic) -> &'static str {
    let m = d.message.as_str();
    if m.contains(" isn't in the catalog") || m.contains(crate::casks::NOT_A_CASK) || m.contains(crate::formulae::NOT_A_FORMULA) {
        "unknown_package"
    } else if m.contains("unknown key") || m.contains(" has no key ") {
        "unknown_key"
    } else if m.contains("isn't free software") {
        "unfree_blocked"
    } else {
        match d.severity {
            Severity::Error => "invalid_value",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

/// The diagnostics' reasons, as `nami check --json` says them.
#[cfg_attr(not(test), allow(dead_code))]
pub const REASONS: &[(&str, &str)] = &[
    ("unknown_package", "A package name the catalog doesn't have. The fix replaces it with the closest name."),
    ("unknown_key", "A key nami doesn't know. The fix renames it to the closest key."),
    ("unfree_blocked", "A package that isn't free software, in a file that says `unfree false`. The fix takes it out."),
    ("invalid_value", "Any other error: a wrong value, a wrong kind of value, YAML that doesn't read."),
    ("warning", "It applies, but something is left out or written another way."),
    ("note", "Something to know. Nothing is wrong."),
];

/// A diagnostic as `nami check --json` prints it: its line, column, severity, message and
/// hint, with its reason, file, JSON Pointer and fixes.
pub fn diagnostic(d: &Diagnostic, file: &str, text: &str) -> Value {
    let mut v = serde_json::to_value(d).unwrap_or_default();
    let reason = reason_of(d);
    v["reason"] = json!(reason);
    v["file"] = json!(file);
    let located = locate(text, d.line);
    if let Some(l) = &located {
        v["pointer"] = json!(l.pointer());
    }
    let fixes = located.as_ref().map(|l| fixes_for(reason, d, l, file, text)).unwrap_or_default();
    if let Some(first) = fixes.first() {
        v["fix"] = first.clone();
    }
    if fixes.len() > 1 {
        v["choices"] = Value::Array(fixes);
    }
    v
}

fn fixes_for(reason: &str, d: &Diagnostic, l: &Located, file: &str, text: &str) -> Vec<Value> {
    let hint = d.hint.as_deref().unwrap_or_default();
    match reason {
        "unknown_package" => {
            let (Some(item), Some(Seg::Item(..))) = (&l.item, l.segs.last()) else { return Vec::new() };
            let list = l.edit_path(l.segs.len() - 1);
            let prefix = if item.starts_with("nixpkgs:") { "nixpkgs:" } else { "" };
            suggested(hint)
                .into_iter()
                .map(|c| {
                    let with = format!("{prefix}{c}");
                    edit_fix(file, format!("Replace {item} with {with}"), vec![json!({ "replace": { "path": list, "value": item, "with": with } })])
                })
                .collect()
        }
        "unknown_key" => {
            let Some(Seg::Key(k)) = l.segs.last() else { return Vec::new() };
            let Ok(doc) = crate::yaml_text::from_str(text) else { return Vec::new() };
            let Some(value) = at_pointer(&doc, &l.segs) else { return Vec::new() };
            let value = serde_json::to_value(value).unwrap_or_default();
            let parent = l.edit_path(l.segs.len() - 1);
            suggested(hint)
                .into_iter()
                .map(|c| {
                    let (mut from, mut to) = (parent.clone(), parent.clone());
                    from.push(k.clone());
                    to.push(c.clone());
                    edit_fix(file, format!("Rename {k} to {c}"), vec![json!({ "set": { "path": to, "value": value } }), json!({ "unset": { "path": from } })])
                })
                .collect()
        }
        "unfree_blocked" => {
            let (Some(item), Some(Seg::Item(..))) = (&l.item, l.segs.last()) else { return Vec::new() };
            let list = l.edit_path(l.segs.len() - 1);
            vec![
                edit_fix(file, format!("Take {item} out"), vec![json!({ "remove": { "path": list, "value": item } })]),
                edit_fix(file, "Allow software that isn't free (take out `unfree false`)".into(), vec![json!({ "unset": { "path": ["unfree"] } })]),
            ]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, line: usize) -> (String, Option<String>) {
        let l = locate(text, line).unwrap();
        (l.pointer(), l.item)
    }

    #[test]
    fn a_line_has_its_pointer() {
        let text = "# Ada's laptop\npackages:\n  - jq   # JSON\n  - rigrep\n  - cask:\n      - ghostty\nenv:\n  EDITOR: nvim\nshell:\n  zsh: |\n    a\n    b\nhome:\n  files:\n    ~/.x: y\n";
        assert_eq!(at(text, 3), ("/packages/0".into(), Some("jq".into())));
        assert_eq!(at(text, 4), ("/packages/1".into(), Some("rigrep".into())));
        assert_eq!(at(text, 5).0, "/packages/2/cask");
        assert_eq!(at(text, 6), ("/packages/2/cask/0".into(), Some("ghostty".into())));
        assert_eq!(at(text, 8).0, "/env/EDITOR");
        assert_eq!(at(text, 10).0, "/shell/zsh");
        assert_eq!(at(text, 15).0, "/home/files/~0~1.x");
        // A list written at its key's indent.
        assert_eq!(at("packages:\n- a\n- b\n", 3), ("/packages/1".into(), Some("b".into())));
        assert!(locate(text, 0).is_none());
        let l = locate(text, 6).unwrap();
        assert_eq!(l.edit_path(l.segs.len() - 1), vec!["packages".to_string(), "- cask".into()]);
    }

    #[test]
    fn hints_name_their_suggestions() {
        assert_eq!(suggested("did you mean `ripgrep`?"), vec!["ripgrep"]);
        assert_eq!(suggested("did you mean `rg` or `ripgrep`?"), vec!["rg", "ripgrep"]);
        assert_eq!(suggested("search with `nami search <word> --all`"), Vec::<String>::new());
        assert_eq!(suggested("unknown package \"rigrep\"; did you mean: ripgrep, ripgrep-all"), vec!["ripgrep", "ripgrep-all"]);
    }

    fn fixed(text: &str, fix: &Value) -> String {
        let ops: Vec<Value> = match &fix["patch"] {
            Value::Array(a) => a.clone(),
            one => vec![one.clone()],
        };
        let mut t = text.to_string();
        for op in ops {
            t = crate::config_edit::apply(&t, &crate::config_edit::Op::from_json(&op.to_string()).unwrap()).unwrap();
        }
        t
    }

    #[test]
    fn an_unknown_package_is_fixed_by_its_closest_name() {
        let text = "packages:\n  - jq   # JSON\n  - rigrep  # search\n";
        let d = Diagnostic { line: 3, column: 0, severity: Severity::Error, message: "rigrep isn't in the catalog".into(), hint: Some("did you mean `ripgrep`?".into()) };
        let v = diagnostic(&d, "/tmp/x/user.nami", text);
        assert_eq!(v["reason"], "unknown_package");
        assert_eq!(v["pointer"], "/packages/1");
        assert_eq!(v["fix"]["patch"], json!({ "replace": { "path": ["packages"], "value": "rigrep", "with": "ripgrep" } }));
        assert_eq!(v["fix"]["command"], r#"nami config --file /tmp/x/user.nami json '{"replace":{"path":["packages"],"value":"rigrep","with":"ripgrep"}}'"#);
        assert_eq!(fixed(text, &v["fix"]), "packages:\n  - jq   # JSON\n  - ripgrep  # search\n");
        assert!(v.get("choices").is_none());
        // The fields the app reads stay.
        assert_eq!((v["line"].clone(), v["severity"].clone(), v["message"].clone()), (json!(3), json!("error"), json!("rigrep isn't in the catalog")));
    }

    #[test]
    fn an_unknown_key_is_renamed() {
        let text = "settings:\n  org.gnome.desktop.interface:\n    colour-scheme: prefer-dark\n    clock-format: 12h\n";
        let d = Diagnostic { line: 3, column: 0, severity: Severity::Error, message: "settings: org.gnome.desktop.interface has no key colour-scheme".into(), hint: Some("did you mean `color-scheme`?".into()) };
        let v = diagnostic(&d, "/tmp/x/user.nami", text);
        assert_eq!(v["reason"], "unknown_key");
        assert_eq!(v["pointer"], "/settings/org.gnome.desktop.interface/colour-scheme");
        let after = fixed(text, &v["fix"]);
        let doc: serde_yaml::Value = serde_yaml::from_str(&after).unwrap();
        assert_eq!(doc["settings"]["org.gnome.desktop.interface"]["color-scheme"], serde_yaml::Value::from("prefer-dark"));
        assert!(doc["settings"]["org.gnome.desktop.interface"].get("colour-scheme").is_none());
        assert_eq!(doc["settings"]["org.gnome.desktop.interface"]["clock-format"], serde_yaml::Value::from("12h"));
    }

    #[test]
    fn unfree_has_two_ways_out() {
        let text = "unfree: false\npackages:\n  - steam\n";
        let d = Diagnostic { line: 3, column: 0, severity: Severity::Error, message: "steam isn't free software, and this file says unfree: false".into(), hint: None };
        let v = diagnostic(&d, "/tmp/x/user.nami", text);
        assert_eq!(v["reason"], "unfree_blocked");
        assert_eq!(v["choices"].as_array().unwrap().len(), 2);
        assert_eq!(fixed(text, &v["choices"][0]), "unfree: false\n");
        assert_eq!(fixed(text, &v["choices"][1]), "packages:\n  - steam\n");
    }
}
