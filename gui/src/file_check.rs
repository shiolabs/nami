//! A settings file's text, checked before Your Setup saves it: JSON (with comments, as VS Code
//! writes it), TOML, YAML, INI and git's config. A mistake is said with its line, and nothing is
//! saved. Settings nami writes from your file are read back into their values (as nami's
//! src/drift.rs reads them), so the text can go back into your file.

use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Toml,
    Yaml,
    /// INI: `[section]`, `key = value`.
    Ini,
    /// git's: `[section "sub"]`, `key = value`.
    Git,
    /// `KEY=value` lines.
    Env,
    /// Anything else: its text as it is, unchecked.
    Text,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Json => "JSON",
            Format::Toml => "TOML",
            Format::Yaml => "YAML",
            Format::Ini => "INI",
            Format::Git => "git config",
            Format::Env => "environment",
            Format::Text => "text",
        }
    }
}

/// The format of a file by its name, as nami writes settings (src/home.rs `render`). `written`:
/// nami writes it from settings in your file, so .conf and .cfg are INI; a file of yours
/// with that ending may be anything (kitty.conf, tmux.conf), so it's text.
pub fn format_of(path: &str, written: bool) -> Format {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if name == ".gitconfig" || name == "gitconfig" || path.ends_with("git/config") {
        return Format::Git;
    }
    match ext.as_str() {
        "json" => Format::Json,
        "toml" => Format::Toml,
        "yaml" | "yml" => Format::Yaml,
        "ini" => Format::Ini,
        "conf" | "cfg" | "nmconnection" if written => Format::Ini,
        "env" if written => Format::Env,
        _ => Format::Text,
    }
}

/// What's wrong, and on which line (from 1).
#[derive(Clone, Debug, PartialEq)]
pub struct Mistake {
    pub line: usize,
    pub message: String,
}

fn at(line: usize, message: impl Into<String>) -> Mistake {
    Mistake { line: line.max(1), message: message.into() }
}

/// serde's messages end with " at line 3 column 5": the line is said apart.
fn without_place(s: &str) -> String {
    match s.find(" at line ") {
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

/// Checks `text` as `format`; its settings as values, None for plain text.
pub fn check(format: Format, text: &str) -> Result<Option<Value>, Mistake> {
    match format {
        Format::Text => Ok(None),
        Format::Json => {
            if text.trim().is_empty() {
                return Ok(Some(Value::Object(Map::new())));
            }
            serde_json::from_str::<Value>(&strip_json_comments(text)).map(Some).map_err(|e| at(e.line(), format!("This isn't valid JSON: {}.", without_place(&e.to_string()))))
        }
        Format::Toml => toml::from_str::<toml::Table>(text)
            .map(|t| Some(serde_json::to_value(t).unwrap_or(Value::Null)))
            .map_err(|e| {
                let line = e.span().map_or(1, |s| text[..s.start.min(text.len())].matches('\n').count() + 1);
                at(line, format!("This isn't valid TOML: {}.", e.message().trim_end_matches('.').trim()))
            }),
        Format::Yaml => {
            let v: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| at(e.location().map_or(1, |l| l.line()), format!("This isn't valid YAML: {}.", without_place(&e.to_string()))))?;
            Ok(Some(serde_json::to_value(v).map_err(|e| at(1, format!("This YAML can't be kept as settings: {e}.")))?))
        }
        Format::Ini | Format::Git => ini(text, format == Format::Git).map(Some),
        Format::Env => Ok(Some(env(text))),
    }
}

/// JSON with comments and trailing commas (JSONC) as JSON, every character on the line it was.
pub fn strip_json_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut in_str) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match (c, chars.get(i + 1)) {
            ('"', _) => {
                in_str = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' {
                    out.push(' ');
                    i += 1;
                }
                continue;
            }
            ('/', Some('*')) => {
                out.push_str("  ");
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    out.push(if chars[i] == '\n' { '\n' } else { ' ' });
                    i += 1;
                }
                if i < chars.len() {
                    out.push_str("  ");
                    i += 2;
                }
                continue;
            }
            (',', _) => {
                // A trailing comma before } or ] (comments between count as space).
                out.push(if matches!(next_token(&chars[i + 1..]), Some('}' | ']')) { ' ' } else { ',' });
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

/// The first character past spaces and comments.
fn next_token(chars: &[char]) -> Option<char> {
    let mut i = 0;
    while i < chars.len() {
        match (chars[i], chars.get(i + 1)) {
            (c, _) if c.is_whitespace() => i += 1,
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            (c, _) => return Some(c),
        }
    }
    None
}

fn unquote(v: &str) -> String {
    match v.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => v.to_string(),
    }
}

fn child<'a>(m: &'a mut Map<String, Value>, k: &str) -> &'a mut Map<String, Value> {
    if !m.get(k).is_some_and(Value::is_object) {
        m.insert(k.to_string(), Value::Object(Map::new()));
    }
    m.get_mut(k).and_then(Value::as_object_mut).unwrap()
}

fn ini(text: &str, git: bool) -> Result<Value, Mistake> {
    let mut root = Map::new();
    let mut section: Option<(String, Option<String>)> = None;
    for (n, line) in text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if line.starts_with('[') {
            let Some(h) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).map(str::trim).filter(|h| !h.is_empty()) else {
                return Err(at(n, "A section's name goes between [ and ], like [user]."));
            };
            section = Some(match h.split_once(char::is_whitespace) {
                Some((s, sub)) if git => {
                    let sub = sub.trim();
                    if !(sub.len() >= 2 && sub.starts_with('"') && sub.ends_with('"')) {
                        return Err(at(n, format!("A subsection's name is in quotes, like [{s} \"{}\"].", sub.trim_matches('"'))));
                    }
                    (s.to_string(), Some(sub.trim_matches('"').to_string()))
                }
                _ => match h.split_once('.').filter(|_| !git) {
                    Some((s, sub)) => (s.to_string(), Some(sub.to_string())),
                    None => (h.to_string(), None),
                },
            });
            continue;
        }
        let (k, v) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim())).unwrap_or((line, "true"));
        if k.is_empty() {
            return Err(at(n, "A setting needs a name before the =."));
        }
        if git {
            if section.is_none() {
                return Err(at(n, format!("{k} needs a section above it, like [core].")));
            }
            if !k.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(at(n, format!("“{k}” can't be a setting's name: letters, digits and - only.")));
            }
            if (v.matches('"').count() - v.matches("\\\"").count()) % 2 == 1 {
                return Err(at(n, "A quote isn't closed."));
            }
        }
        let v = Value::String(unquote(v));
        let target = match &section {
            None => &mut root,
            Some((s, sub)) => {
                let s = child(&mut root, s);
                match sub {
                    Some(sub) => child(s, sub),
                    None => s,
                }
            }
        };
        match target.get_mut(k) {
            Some(Value::Array(list)) => list.push(v),
            Some(old) => *old = Value::Array(vec![old.clone(), v]),
            None => {
                target.insert(k.to_string(), v);
            }
        }
    }
    Ok(Value::Object(root))
}

fn env(text: &str) -> Value {
    let mut m = Map::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some((k, v)) = line.trim_start_matches("export ").split_once('=') {
            m.insert(k.trim().into(), Value::String(unquote(v.trim())));
        }
    }
    Value::Object(m)
}

/// INI's values are all text: each takes the kind the setting had (`size = 14` stays 14).
pub fn typed_like(new: Value, old: Option<&Value>) -> Value {
    match (new, old) {
        (Value::Object(m), Some(Value::Object(o))) => Value::Object(m.into_iter().map(|(k, v)| {
            let was = o.get(&k);
            (k, typed_like(v, was))
        }).collect()),
        (Value::Object(m), _) => Value::Object(m),
        (Value::Array(a), Some(Value::Array(o))) => Value::Array(a.into_iter().enumerate().map(|(i, v)| typed_like(v, o.get(i))).collect()),
        (Value::String(s), Some(Value::Number(_))) => s.trim().parse::<i64>().map(Value::from).or_else(|_| s.trim().parse::<f64>().map(Value::from)).unwrap_or(Value::String(s)),
        (Value::String(s), Some(Value::Bool(_))) if s == "true" || s == "false" => Value::Bool(s == "true"),
        (v, _) => v,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_go_by_the_name() {
        assert_eq!(format_of("~/.config/Code/User/settings.json", false), Format::Json);
        assert_eq!(format_of("~/.config/starship.toml", false), Format::Toml);
        assert_eq!(format_of("~/.gitconfig", false), Format::Git);
        assert_eq!(format_of("~/.config/git/config", false), Format::Git);
        assert_eq!(format_of("~/.ssh/config", false), Format::Text);
        assert_eq!(format_of("~/.config/kitty/kitty.conf", false), Format::Text);
        assert_eq!(format_of("~/.config/app/app.conf", true), Format::Ini);
        assert_eq!(format_of("~/.config/app/a.yml", false), Format::Yaml);
    }

    #[test]
    fn a_mistake_is_said_at_its_line() {
        let e = check(Format::Json, "{\n  \"a\": 1\n  \"b\": 2\n}\n").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(e.message.starts_with("This isn't valid JSON: expected `,` or `}`"), "{}", e.message);
        let e = check(Format::Toml, "a = 1\n[b]\nc = \n").unwrap_err();
        assert_eq!(e.line, 3, "{}", e.message);
        assert!(e.message.starts_with("This isn't valid TOML"));
        let e = check(Format::Yaml, "a: 1\nb: [1, 2\nc: 3\n").unwrap_err();
        assert!(e.line >= 2, "{e:?}");
        let e = check(Format::Git, "[user]\n\tname = Ada\n[core\n").unwrap_err();
        assert_eq!((e.line, e.message.as_str()), (3, "A section's name goes between [ and ], like [user]."));
        let e = check(Format::Git, "name = Ada\n").unwrap_err();
        assert_eq!(e.line, 1);
        let e = check(Format::Git, "[url \"git@github.com:\"]\n\tinsteadOf = \"https://github.com/\n").unwrap_err();
        assert_eq!((e.line, e.message.as_str()), (2, "A quote isn't closed."));
        assert_eq!(check(Format::Text, "Host *\n  {{ not json").unwrap(), None);
    }

    #[test]
    fn comments_and_trailing_commas_are_fine_in_json() {
        let text = "{\n  // the size\n  \"editor.fontSize\": 14, /* big\n enough */\n  \"a\": [1, 2,],\n}\n";
        assert_eq!(check(Format::Json, text).unwrap(), Some(json!({ "editor.fontSize": 14, "a": [1, 2] })));
        let bad = "{\n  /* one\n two */\n  \"a\": 1,\n  \"b\" 2\n}";
        assert_eq!(check(Format::Json, bad).unwrap_err().line, 5);
    }

    #[test]
    fn settings_come_back_as_values() {
        let git = "[user]\n\tname = Ada\n\temail = ada@example.org\n[url \"git@github.com:\"]\n\tinsteadOf = https://github.com/\n";
        assert_eq!(check(Format::Git, git).unwrap(), Some(json!({ "user": { "name": "Ada", "email": "ada@example.org" }, "url": { "git@github.com:": { "insteadOf": "https://github.com/" } } })));
        let toml = "add_newline = false\n[directory]\ntruncation_length = 3\n";
        assert_eq!(check(Format::Toml, toml).unwrap(), Some(json!({ "add_newline": false, "directory": { "truncation_length": 3 } })));
        let ini = check(Format::Ini, "[font]\nsize = 16\nbold = true\nname = Geist\n").unwrap().unwrap();
        assert_eq!(typed_like(ini, Some(&json!({ "font": { "size": 14, "bold": false, "name": "Inter" } }))), json!({ "font": { "size": 16, "bold": true, "name": "Geist" } }));
    }
}
