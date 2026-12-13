//! Casks from a Homebrew tap: `cask:owner/tap/token` is `Casks/token.rb` in GitHub's
//! `owner/homebrew-tap`, at a commit nami pins in nami.lock.
//!
//! A tap's cask is Ruby, and nami never runs it. It reads a plain subset, as data: `version`,
//! `sha256`, `url` (with `#{version}` and nothing else in it), `name`, `desc`, `homepage`, `app`,
//! `binary`, `font` and `depends_on macos:`. A `livecheck` block is skipped unread, and `zap`,
//! `uninstall` (without a script), `caveats`, `auto_updates` and `conflicts_with` are read and
//! left aside. Anything else, logic above all (`on_arm`, `if`, `preflight`, backticks, `system`,
//! any other interpolation), is refused, naming what nami can't read. What's read becomes the
//! same JSON Homebrew's API has, so it's planned and checked as any cask is.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Map, Value};

/// A cask in someone's tap.
#[derive(Debug, Clone, PartialEq)]
pub struct Tap {
    pub owner: String,
    /// The tap's name as written (`tools`), and its repo (`homebrew-tools`).
    pub tap: String,
    pub repo: String,
    pub token: String,
}

impl Tap {
    /// `owner/tap/token`, as the entry has it after `cask:`.
    pub fn address(&self) -> String {
        format!("{}/{}/{}", self.owner, self.tap, self.token)
    }

    /// `owner/tap`: who's trusted.
    pub fn name(&self) -> String {
        format!("{}/{}", self.owner, self.tap)
    }
}

/// `owner/tap/token` (what follows `cask:`), or None when it isn't one.
pub fn parse(t: &str) -> Option<Tap> {
    let mut parts = t.split('/');
    let (owner, tap, token) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let owner_ok = !owner.is_empty() && owner.len() <= 39 && !owner.starts_with('-') && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let tap_ok = !tap.is_empty() && tap.len() <= 90 && !tap.starts_with(['.', '-']) && tap.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !owner_ok || !tap_ok || !super::valid_token(token) {
        return None;
    }
    let repo = if tap.starts_with("homebrew-") { tap.to_string() } else { format!("homebrew-{tap}") };
    let tap = tap.strip_prefix("homebrew-").unwrap_or(tap).to_string();
    if tap.is_empty() {
        return None;
    }
    Some(Tap { owner: owner.to_string(), tap, repo, token: token.to_string() })
}

pub fn is_tap(t: &str) -> bool {
    parse(t).is_some()
}

pub fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---------- Fetching ----------

const MAX_RB: u64 = 256 << 10;

fn api() -> String {
    std::env::var("NAMI_GITHUB_API").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| "https://api.github.com".into())
}

fn raw() -> String {
    std::env::var("NAMI_GITHUB_RAW").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| "https://raw.githubusercontent.com".into())
}

/// The tap's newest commit.
pub fn newest_commit(tap: &Tap) -> Result<String> {
    let url = format!("{}/repos/{}/{}/commits/HEAD", api(), tap.owner, tap.repo);
    let answer = super::http().get(&url).set("Accept", "application/vnd.github.sha").call().map_err(|e| match e {
        crate::net::Error::Status(404 | 422, _) => anyhow::anyhow!("GitHub has no repo {}/{} (the tap {})", tap.owner, tap.repo, tap.name()),
        crate::net::Error::Status(code, _) => anyhow::anyhow!("GitHub answered {code} for {}/{}", tap.owner, tap.repo),
        crate::net::Error::Transport(t) => anyhow::anyhow!("couldn't reach GitHub ({t})"),
    })?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(answer.into_reader(), 4096), &mut text)?;
    let sha = text.trim().to_ascii_lowercase();
    ensure!(is_commit(&sha), "GitHub didn't say which commit {}/{} is at", tap.owner, tap.repo);
    Ok(sha)
}

/// The cask's file at `commit`: `Casks/<token>.rb`, or `Casks/<first letter>/<token>.rb` in a
/// tap that sorts them so.
pub fn fetch(tap: &Tap, commit: &str) -> Result<String> {
    let first = &tap.token[..1];
    fetch_one_of(tap, commit, &[format!("Casks/{}.rb", tap.token), format!("Casks/{first}/{}.rb", tap.token)], "cask")
}

/// The first of `paths` the tap has at `commit` (a formula's or a cask's file): `what` it is.
pub fn fetch_one_of(tap: &Tap, commit: &str, paths: &[String], what: &str) -> Result<String> {
    ensure!(is_commit(commit), "{commit:?} isn't a commit");
    for path in paths {
        let url = format!("{}/{}/{}/{commit}/{path}", raw(), tap.owner, tap.repo);
        match super::http().get(&url).call() {
            Ok(answer) => {
                let mut data = Vec::new();
                std::io::Read::read_to_end(&mut std::io::Read::take(answer.into_reader(), MAX_RB + 1), &mut data)?;
                ensure!(data.len() as u64 <= MAX_RB, "{}'s {what} file is bigger than a {what} is", tap.address());
                return String::from_utf8(data).with_context(|| format!("{}'s {what} file isn't text", tap.address()));
            }
            Err(crate::net::Error::Status(404, _)) => continue,
            Err(crate::net::Error::Status(code, _)) => bail!("GitHub answered {code} for {url}"),
            Err(crate::net::Error::Transport(t)) => bail!("couldn't reach GitHub ({t})"),
        }
    }
    bail!("the tap {} has no {what} {} (no {} at {})", tap.name(), tap.token, paths.first().map_or("file", String::as_str), &commit[..12])
}

// ---------- Reading the Ruby subset ----------

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Lit(String),
    Version,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(Vec<Part>),
    Sym(String),
    Key(String),
    Comma,
    Open,
    Close,
    Newline,
    Do,
    End,
}

/// What nami can't read, said plainly: the error of every refusal.
fn cant(what: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("nami reads only a plain cask, and this one has {what}")
}

/// A `livecheck do … end` block is skipped, line by line, to the `end` at its own indent. Nothing
/// in it is read.
fn without_livecheck(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut skipping: Option<usize> = None;
    for line in text.split_inclusive('\n') {
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let t = line.trim();
        match skipping {
            Some(at) => {
                if indent == at && t == "end" {
                    skipping = None;
                }
                out.push('\n');
            }
            None if t == "livecheck do" => {
                skipping = Some(indent);
                out.push('\n');
            }
            None => out.push_str(line),
        }
    }
    out
}

fn lex(text: &str) -> Result<Vec<Tok>> {
    let mut toks = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut depth = 0usize;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' | '\r' => i += 1,
            '\n' => {
                // A list may go over lines.
                if depth == 0 && toks.last() != Some(&Tok::Newline) {
                    toks.push(Tok::Newline);
                }
                i += 1;
            }
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ',' => {
                toks.push(Tok::Comma);
                i += 1;
            }
            '[' => {
                depth += 1;
                ensure!(depth <= 4, cant("lists inside lists"));
                toks.push(Tok::Open);
                i += 1;
            }
            ']' => {
                ensure!(depth > 0, cant("a `]` without its `[`"));
                depth -= 1;
                toks.push(Tok::Close);
                i += 1;
            }
            '"' => {
                let (parts, next) = double_quoted(&chars, i + 1)?;
                toks.push(Tok::Str(parts));
                i = next;
            }
            '\'' => {
                let (s, next) = single_quoted(&chars, i + 1)?;
                toks.push(Tok::Str(vec![Part::Lit(s)]));
                i = next;
            }
            ':' if chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase() || *c == '_') => {
                let start = i + 1;
                i = start;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                toks.push(Tok::Sym(chars[start..i].iter().collect()));
            }
            c if c.is_ascii_lowercase() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                if matches!(chars.get(i), Some('?' | '!')) {
                    bail!(cant(format_args!("`{word}{}`", chars[i])));
                }
                if chars.get(i) == Some(&':') && chars.get(i + 1) != Some(&':') {
                    i += 1;
                    toks.push(Tok::Key(word));
                } else {
                    toks.push(match word.as_str() {
                        "do" => Tok::Do,
                        "end" => Tok::End,
                        _ => Tok::Ident(word),
                    });
                }
            }
            c if c.is_ascii_uppercase() => {
                let word: String = chars[i..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect();
                bail!(cant(format_args!("Ruby's `{word}`")));
            }
            '`' => bail!(cant("a command in backticks")),
            '(' | ')' => bail!(cant("a call in parentheses")),
            '{' | '}' => bail!(cant("a block in braces")),
            '|' => bail!(cant("a block's arguments")),
            '%' => bail!(cant("a `%` literal")),
            '<' if chars.get(i + 1) == Some(&'<') => bail!(cant("a heredoc")),
            '$' | '@' => bail!(cant("Ruby's variables")),
            ';' => bail!(cant("two things on one line (a `;`)")),
            '\\' => bail!(cant("a line that goes on (a `\\`)")),
            c if c.is_ascii_digit() => bail!(cant("a number where nami reads strings")),
            c => bail!(cant(format_args!("a `{c}`"))),
        }
    }
    ensure!(depth == 0, cant("a `[` without its `]`"));
    if toks.last() != Some(&Tok::Newline) {
        toks.push(Tok::Newline);
    }
    Ok(toks)
}

fn double_quoted(chars: &[char], mut i: usize) -> Result<(Vec<Part>, usize)> {
    let mut parts = Vec::new();
    let mut lit = String::new();
    loop {
        let Some(&c) = chars.get(i) else { bail!(cant("a string that doesn't end")) };
        match c {
            '"' => {
                if !lit.is_empty() || parts.is_empty() {
                    parts.push(Part::Lit(lit));
                }
                return Ok((parts, i + 1));
            }
            '\n' => bail!(cant("a string over more than one line")),
            '\\' => {
                let e = chars.get(i + 1).copied().unwrap_or(' ');
                lit.push(match e {
                    '\\' => '\\',
                    '"' => '"',
                    '#' => '#',
                    '/' => '/',
                    '\'' => '\'',
                    _ => bail!(cant(format_args!("the escape `\\{e}` in a string"))),
                });
                i += 2;
            }
            '#' if matches!(chars.get(i + 1), Some('{' | '@' | '$')) => {
                if chars[i + 1] != '{' {
                    bail!(cant("Ruby's variables in a string"));
                }
                let mut j = i + 2;
                while j < chars.len() && chars[j] != '}' && chars[j] != '"' && chars[j] != '\n' {
                    j += 1;
                }
                let inner: String = chars[i + 2..j.min(chars.len())].iter().collect();
                if inner.contains('`') {
                    bail!(cant("a command in backticks"));
                }
                if chars.get(j) != Some(&'}') || inner.trim() != "version" {
                    let shown: String = inner.chars().take(40).collect();
                    bail!(cant(format_args!("`#{{{shown}}}` in a string, where nami reads only `#{{version}}`")));
                }
                if !lit.is_empty() {
                    parts.push(Part::Lit(std::mem::take(&mut lit)));
                }
                parts.push(Part::Version);
                i = j + 1;
            }
            c => {
                lit.push(c);
                i += 1;
            }
        }
    }
}

fn single_quoted(chars: &[char], mut i: usize) -> Result<(String, usize)> {
    let mut s = String::new();
    loop {
        let Some(&c) = chars.get(i) else { bail!(cant("a string that doesn't end")) };
        match c {
            '\'' => return Ok((s, i + 1)),
            '\n' => bail!(cant("a string over more than one line")),
            '\\' if matches!(chars.get(i + 1), Some('\\' | '\'')) => {
                s.push(chars[i + 1]);
                i += 2;
            }
            c => {
                s.push(c);
                i += 1;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Arg {
    Str(Vec<Part>),
    Sym(String),
    Bool(bool),
    List(Vec<Arg>),
}

/// One line of the cask: a word and what follows it.
#[derive(Debug)]
struct Stanza {
    word: String,
    args: Vec<Arg>,
    keys: Vec<(String, Arg)>,
}

fn value(toks: &[Tok], i: &mut usize) -> Result<Arg> {
    let t = toks.get(*i).cloned();
    *i += 1;
    Ok(match t {
        Some(Tok::Str(p)) => Arg::Str(p),
        Some(Tok::Sym(s)) => Arg::Sym(s),
        Some(Tok::Ident(w)) if w == "true" => Arg::Bool(true),
        Some(Tok::Ident(w)) if w == "false" => Arg::Bool(false),
        Some(Tok::Open) => {
            let mut list = Vec::new();
            loop {
                if toks.get(*i) == Some(&Tok::Close) {
                    *i += 1;
                    break;
                }
                list.push(value(toks, i)?);
                match toks.get(*i) {
                    Some(Tok::Comma) => *i += 1,
                    Some(Tok::Close) => {}
                    _ => bail!(cant("a list nami can't read")),
                }
            }
            Arg::List(list)
        }
        Some(Tok::Ident(w)) => bail!(cant(format_args!("`{w}` where a value goes"))),
        Some(Tok::Do) => bail!(cant("a `do` block")),
        _ => bail!(cant("a line nami can't read")),
    })
}

const RUBY: &[&str] = &[
    "if", "unless", "case", "when", "else", "elsif", "while", "until", "for", "def", "class", "module", "begin", "rescue", "ensure", "eval", "send", "system", "exec", "spawn", "require",
    "require_relative", "load", "open", "puts", "print", "fork", "exit", "abort", "instance_eval", "define_method", "lambda", "proc",
];

/// A `<word> do` block: logic nami doesn't read, said by what it's for.
fn do_block(word: &str) -> anyhow::Error {
    if word.starts_with("on_") {
        return cant(format_args!("`{word}`, which picks what to read by the Mac it's on"));
    }
    if word.ends_with("flight") {
        return cant(format_args!("a `{word} do` block, steps run as it's installed"));
    }
    cant(format_args!("a `{word} do` block"))
}

fn stanzas(toks: &[Tok]) -> Result<(String, Vec<Stanza>)> {
    let mut i = 0;
    while toks.get(i) == Some(&Tok::Newline) {
        i += 1;
    }
    let token = match (toks.get(i), toks.get(i + 1), toks.get(i + 2), toks.get(i + 3)) {
        (Some(Tok::Ident(c)), Some(Tok::Str(p)), Some(Tok::Do), Some(Tok::Newline)) if c == "cask" => match p.as_slice() {
            [Part::Lit(t)] => t.clone(),
            _ => bail!(cant("a cask's name with `#{version}` in it")),
        },
        _ => bail!("a cask file starts `cask \"<token>\" do`"),
    };
    i += 4;
    let mut out = Vec::new();
    loop {
        match toks.get(i) {
            None => bail!(cant("no `end` to its `cask … do`")),
            Some(Tok::Newline) => i += 1,
            Some(Tok::End) => {
                i += 1;
                break;
            }
            Some(Tok::Ident(word)) => {
                let word = word.clone();
                // Ruby's logic ends at an `end` of its own: refused before it's taken for the cask's.
                if RUBY.contains(&word.as_str()) {
                    bail!(cant(format_args!("Ruby's `{word}`")));
                }
                i += 1;
                let (mut args, mut keys) = (Vec::new(), Vec::new());
                loop {
                    match toks.get(i) {
                        Some(Tok::Newline) | None => break,
                        Some(Tok::Do) => bail!(do_block(&word)),
                        Some(Tok::Key(k)) => {
                            let k = k.clone();
                            i += 1;
                            keys.push((k, value(toks, &mut i)?));
                        }
                        _ if !keys.is_empty() => bail!(cant(format_args!("a `{word}` line nami can't read"))),
                        _ => args.push(value(toks, &mut i)?),
                    }
                    match toks.get(i) {
                        Some(Tok::Comma) => {
                            i += 1;
                            while toks.get(i) == Some(&Tok::Newline) {
                                i += 1;
                            }
                        }
                        Some(Tok::Newline) | None => break,
                        Some(Tok::Do) => bail!(do_block(&word)),
                        _ => bail!(cant(format_args!("a `{word}` line nami can't read"))),
                    }
                }
                out.push(Stanza { word, args, keys });
            }
            Some(Tok::Key(k)) => bail!(cant(format_args!("`{k}:` where a line starts"))),
            Some(Tok::Do) => bail!(cant("a `do` block")),
            Some(_) => bail!(cant("a line nami can't read")),
        }
    }
    if toks[i..].iter().any(|t| *t != Tok::Newline) {
        bail!(cant("more after its `cask … do … end`"));
    }
    Ok((token, out))
}

/// Read only as data; nothing in it runs.
const LEFT_ASIDE: &[&str] = &["zap", "caveats", "auto_updates", "conflicts_with", "uninstall"];

/// A tap's `.rb`, read into the JSON Homebrew's API would have of it.
pub fn read(text: &str, token: &str) -> Result<Value> {
    ensure!(!text.contains('\0'), cant("a NUL byte"));
    ensure!(text.len() as u64 <= MAX_RB, "the cask file is bigger than a cask is");
    let toks = lex(&without_livecheck(text))?;
    let (name, list) = stanzas(&toks)?;
    ensure!(name == token, "the file is the cask {name:?}, not {token:?}");
    // `#{version}` is the version said; it must come first, as Ruby reads it.
    let mut version: Option<String> = None;
    let lit = |a: &Arg, version: &Option<String>, what: &str| -> Result<String> {
        let Arg::Str(parts) = a else { bail!(cant(format_args!("a `{what}` that isn't a string"))) };
        let mut s = String::new();
        for p in parts {
            match p {
                Part::Lit(l) => s.push_str(l),
                Part::Version => s.push_str(version.as_deref().ok_or_else(|| cant(format_args!("`#{{version}}` in `{what}` before its `version`")))?),
            }
        }
        Ok(s)
    };
    fn one(st: &Stanza) -> Result<&Arg> {
        match st.args.as_slice() {
            [a] => Ok(a),
            _ => bail!(cant(format_args!("a `{}` line nami can't read", st.word))),
        }
    }
    let mut o = Map::new();
    o.insert("token".into(), json!(token));
    let (mut names, mut artifacts) = (Vec::new(), Vec::new());
    let mut seen = std::collections::BTreeSet::new();
    for st in &list {
        let w = st.word.as_str();
        if ["version", "sha256", "url", "desc", "homepage"].contains(&w) && !seen.insert(w.to_string()) {
            bail!(cant(format_args!("two `{w}` lines")));
        }
        let no_keys = || -> Result<()> {
            ensure!(st.keys.is_empty(), cant(format_args!("`{w}` with {}", st.keys.iter().map(|(k, _)| format!("{k}:")).collect::<Vec<_>>().join(", "))));
            Ok(())
        };
        match w {
            "version" => {
                no_keys()?;
                let v = match one(st)? {
                    Arg::Sym(s) if s == "latest" => "latest".to_string(),
                    Arg::Str(p) if p.iter().all(|p| matches!(p, Part::Lit(_))) => lit(one(st)?, &None, w)?,
                    _ => bail!(cant("a `version` nami can't read")),
                };
                ensure!(!v.is_empty() && v.len() <= 128 && !v.contains(['/', '\n']), "the cask's version {v:?} isn't one nami uses");
                version = Some(v.clone());
                o.insert("version".into(), json!(v));
            }
            "sha256" => {
                no_keys()?;
                let s = match one(st)? {
                    Arg::Sym(s) if s == "no_check" => "no_check".to_string(),
                    a @ Arg::Str(_) => lit(a, &version, w)?,
                    _ => bail!(cant("a `sha256` nami can't read")),
                };
                o.insert("sha256".into(), json!(s));
            }
            "url" => {
                o.insert("url".into(), json!(lit(one(st)?, &version, w)?));
                let mut specs = Map::new();
                for (k, v) in &st.keys {
                    match k.as_str() {
                        "verified" => {
                            specs.insert("verified".into(), json!(lit(v, &version, "verified")?));
                        }
                        k => bail!(cant(format_args!("`url` with `{k}:`"))),
                    }
                }
                if !specs.is_empty() {
                    o.insert("url_specs".into(), Value::Object(specs));
                }
            }
            "name" => {
                no_keys()?;
                for a in &st.args {
                    names.push(lit(a, &version, w)?);
                }
            }
            "desc" | "homepage" => {
                no_keys()?;
                o.insert(w.into(), json!(lit(one(st)?, &version, w)?));
            }
            "app" | "binary" | "font" => {
                let source = lit(one(st)?, &version, w)?;
                let mut args = vec![json!(source)];
                for (k, v) in &st.keys {
                    match k.as_str() {
                        "target" => args.push(json!({ "target": lit(v, &version, "target")? })),
                        k => bail!(cant(format_args!("`{w}` with `{k}:`"))),
                    }
                }
                artifacts.push(json!({ w: args }));
            }
            "depends_on" => {
                ensure!(st.args.is_empty(), cant("a `depends_on` nami can't read"));
                for (k, v) in &st.keys {
                    ensure!(k == "macos", cant(format_args!("`depends_on {k}:`, which nami doesn't install")));
                    let m = match v {
                        Arg::Sym(s) => json!({ "==": [s] }),
                        Arg::Str(_) => {
                            let s = lit(v, &None, "depends_on")?;
                            let (op, rest) = s.trim().split_once(' ').ok_or_else(|| cant("a `depends_on macos:` nami can't read"))?;
                            ensure!([">=", ">", "<=", "<", "=="].contains(&op), cant("a `depends_on macos:` nami can't read"));
                            let rest = rest.trim().trim_start_matches(':');
                            ensure!(super::parse_macos(rest).is_some(), cant(format_args!("a macOS nami doesn't know ({rest})")));
                            json!({ op: [rest] })
                        }
                        _ => bail!(cant("a `depends_on macos:` nami can't read")),
                    };
                    o.insert("depends_on".into(), json!({ "macos": m }));
                }
            }
            "uninstall" => {
                if let Some((k, _)) = st.keys.iter().find(|(k, _)| k == "script" || k == "early_script") {
                    bail!(cant(format_args!("an uninstall `{k}:`, a program it runs")));
                }
            }
            w if LEFT_ASIDE.contains(&w) => {}
            w if w.starts_with("on_") => bail!(cant(format_args!("`{w}`, which picks what to read by the Mac it's on"))),
            "preflight" | "postflight" | "uninstall_preflight" | "uninstall_postflight" => bail!(cant(format_args!("a `{w}` block, steps run as it's installed"))),
            w => bail!(cant(format_args!("`{w}`"))),
        }
    }
    ensure!(version.is_some(), "the cask has no `version`");
    if !names.is_empty() {
        o.insert("name".into(), json!(names));
    }
    o.insert("artifacts".into(), Value::Array(artifacts));
    Ok(Value::Object(o))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = r#"# A tool of ours.
cask "antigravity-cli" do
  version "1.4.2"
  sha256 "4dec773a2f550d64147d88e07d987ce8119bdff045f1c6993a9a5eeb9f68496c"

  url "https://example.org/releases/v#{version}/agy-#{version}-darwin.tar.gz",
      verified: "example.org/releases/"
  name "Antigravity CLI"
  name 'Antigravity'
  desc "A command line for it"
  homepage "https://example.org/"

  livecheck do
    url :url
    strategy :github_latest do |json|
      json["tag_name"]&.delete_prefix("v")
    end
    regex(/v?(\d+(?:\.\d+)+)/i)
  end

  depends_on macos: ">= :big_sur"

  binary "agy", target: "antigravity"
  font "fonts/Agy Mono.ttf"
  app "Agy.app"

  zap trash: [
    "~/.agy",
    "~/Library/Caches/agy",
  ]
end
"#;

    #[test]
    fn taps_by_their_address() {
        let t = parse("ada/tools/agy").unwrap();
        assert_eq!((t.owner.as_str(), t.tap.as_str(), t.repo.as_str(), t.token.as_str()), ("ada", "tools", "homebrew-tools", "agy"));
        assert_eq!(parse("ada/homebrew-tools/agy").unwrap().repo, "homebrew-tools");
        assert_eq!(parse("ada/homebrew-tools/agy").unwrap().address(), "ada/tools/agy");
        for bad in ["agy", "ada/agy", "ada/tools/agy/x", "../tools/agy", "ada/../agy", "ada/tools/../x", "ada/tools/Agy", "-ada/tools/agy", "ada/.x/agy", "ada/tools/", "a da/tools/agy", "ada/homebrew-/agy"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_plain_cask_read_as_homebrews_json() {
        let v = read(PLAIN, "antigravity-cli").unwrap();
        assert_eq!(v["version"], "1.4.2");
        assert_eq!(v["url"], "https://example.org/releases/v1.4.2/agy-1.4.2-darwin.tar.gz");
        assert_eq!(v["url_specs"], json!({ "verified": "example.org/releases/" }));
        assert_eq!(v["name"], json!(["Antigravity CLI", "Antigravity"]));
        assert_eq!(v["depends_on"], json!({ "macos": { ">=": ["big_sur"] } }));
        assert_eq!(v["artifacts"], json!([{ "binary": ["agy", { "target": "antigravity" }] }, { "font": ["fonts/Agy Mono.ttf"] }, { "app": ["Agy.app"] }]));
        // And planned as any cask is.
        let here = super::super::Platform { arm: true, macos: (15, 1) };
        let plan = super::super::plan(&super::super::Cask::read(&v, &here).unwrap(), &here).unwrap();
        assert_eq!(plan.programs, vec![super::super::Program { name: "antigravity".into(), source: "agy".into() }]);
        let old = super::super::Platform { arm: true, macos: (10, 15) };
        assert!(super::super::plan(&super::super::Cask::read(&v, &old).unwrap(), &old).unwrap_err().contains("needs macOS 11 or newer"));
        // :no_check, :latest, a macOS by its name.
        let v = read("cask \"x\" do\n  version :latest\n  sha256 :no_check\n  url \"https://e.org/x.zip\"\n  depends_on macos: :sonoma\n  app \"X.app\"\nend\n", "x").unwrap();
        assert_eq!((v["version"].as_str(), v["sha256"].as_str()), (Some("latest"), Some("no_check")));
        assert_eq!(v["depends_on"], json!({ "macos": { "==": ["sonoma"] } }));
    }

    fn refused(body: &str) -> String {
        let text = format!("cask \"x\" do\n  version \"1.0\"\n  sha256 :no_check\n  url \"https://e.org/x.zip\"\n{body}\nend\n");
        read(&text, "x").unwrap_err().to_string()
    }

    #[test]
    fn logic_and_anything_else_is_refused_by_name() {
        let cases: &[(&str, &str)] = &[
            ("  app `id`", "a command in backticks"),
            ("  url \"https://example.org/#{`id`}\"", "a command in backticks"),
            ("  system \"touch /tmp/x\"", "Ruby's `system`"),
            ("  system(\"touch /tmp/x\")", "a call in parentheses"),
            ("  app \"#{`id`}.app\"", "a command in backticks"),
            ("  app \"#{system('id')}.app\"", "`#{system('id')}` in a string"),
            ("  app \"#{ENV[\"HOME\"]}\"", "in a string"),
            ("  app \"#{version.major}.app\"", "`#{version.major}` in a string"),
            ("  app \"#@x.app\"", "Ruby's variables in a string"),
            ("  url %x(id)", "a `%` literal"),
            ("  on_arm do\n    app \"X.app\"\n  end", "`on_arm`"),
            ("  if true\n  app \"X.app\"\n  end", "Ruby's `if`"),
            ("  app MacOS.version", "Ruby's `MacOS`"),
            ("  preflight do\n    x\n  end", "a `preflight do` block"),
            ("  postflight do\n  end", "a `postflight do` block"),
            ("  uninstall script: { executable: \"x\" }", "a block in braces"),
            ("  uninstall early_script: \"x.sh\"", "an uninstall `early_script:`"),
            ("  uninstall quit: \"com.x\", script: \"x.sh\"", "an uninstall `script:`"),
            ("  pkg \"X.pkg\"", "`pkg`"),
            ("  installer script: \"x\"", "`installer`"),
            ("  caveats <<~EOS\n    hi\n  EOS", "a heredoc"),
            ("  app \"X.app\"; system \"id\"", "a `;`"),
            ("  app \"X\" + \"Y.app\"", "a `+`"),
            ("  depends_on formula: \"wget\"", "`depends_on formula:`"),
            ("  depends_on arch: :arm64", "`depends_on arch:`"),
            ("  url \"https://e.org/y.zip\"", "two `url` lines"),
            ("  app \"X.app\", target: \"Y.app\", force: true", "`app` with `force:`"),
            ("  app $HOME", "Ruby's variables"),
            ("  eval \"x\"", "Ruby's `eval`"),
            ("  app \"a\\x41.app\"", "the escape `\\x`"),
            ("  binary \"x\" do\n  end", "a `binary do` block"),
            ("  version2 \"x\"", "`version2`"),
            ("  app \"X.app\" if true", "a `app` line nami can't read"),
            ("  exit!", "`exit!`"),
            ("  app 42", "a number"),
        ];
        for (body, want) in cases {
            let got = refused(body);
            assert!(got.contains(want), "{body:?}: {got}");
        }
        let start = |t: &str| read(t, "x").unwrap_err().to_string();
        assert!(start("system \"id\"\ncask \"x\" do\nend\n").contains("starts `cask"));
        assert!(start("cask \"x\" do\n  version \"1\"\nend\nsystem \"id\"\n").contains("more after"));
        assert!(start("cask \"x\" do\n  version \"1\"\n").contains("no `end`"));
        assert!(start("cask \"y\" do\n  version \"1\"\nend\n").contains("not \"x\""));
        assert!(start("cask \"x\" do\n  url \"https://e/#{version}\"\n  version \"1\"\nend\n").contains("before its `version`"));
        assert!(start("cask \"x\" do\n  version \"1\0\"\nend\n").contains("NUL"));
        assert!(start("cask \"x\" do\n  name \"x\nend\n").contains("more than one line"));
        assert!(start("cask \"#{version}\" do\nend\n").contains("cask's name"));
        // A `livecheck` block is skipped to its own `end`; a line after it is read again.
        let after = "  livecheck do\n    url :url\n  end\n  system \"id\"";
        assert!(refused(after).contains("Ruby's `system`"));
    }

    #[test]
    fn deep_or_odd_inputs_end_quickly() {
        let deep = format!("cask \"x\" do\n  version \"1\"\n  zap trash: {}\"a\"{}\nend\n", "[".repeat(100), "]".repeat(100));
        assert!(read(&deep, "x").unwrap_err().to_string().contains("lists inside lists"));
        let long = format!("cask \"x\" do\n  version \"1\"\n  desc \"{}\"\nend\n", "a".repeat(300 << 10));
        assert!(read(&long, "x").is_err());
        assert!(read("", "x").is_err());
        assert!(read("cask", "x").is_err());
        assert!(read("cask \"x\" do", "x").is_err());
        assert!(read("cask \"x\" do\n  version \"1\"\n  name [\"a\", [\"b\"\nend\n", "x").is_err());
        assert!(read("cask \"x\" do\n  version \"", "x").is_err());
        assert!(read("cask \"x\" do\n  version '1\\'", "x").is_err());
    }
}
