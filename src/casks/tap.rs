//! Casks from a Homebrew tap: `cask:owner/tap/token` is `Casks/token.rb` in GitHub's
//! `owner/homebrew-tap`, at a commit nami pins in nami.lock.
//!
//! A tap's cask is Ruby. nami reads a plain subset as data, running nothing: `version`,
//! `arch`, `sha256` (one, or `arm:` and `intel:`), `url`, `name`, `desc`, `homepage`, `app`,
//! `suite`, `binary`, `command_wrapper` (`executable:` and `args:`), `font` and `depends_on
//! macos:` and `arch:`. Strings may have `#{version}` and `#{arch}` in them; a program's source
//! and name may also have `#{appdir}`, `#{staged_path}` and `#{HOMEBREW_PREFIX}`. `on_macos`,
//! `on_linux`, `on_arm` and `on_intel` blocks are read as data too: a Mac reads `on_macos` and
//! its processor's. A `livecheck` block is skipped unread. `zap`, `uninstall` (without a
//! script), `caveats`, `auto_updates`, `conflicts_with`, `manpage` and the shells' completions
//! are read and left aside. Anything else, logic above all (`on_sonoma`, `if`, `preflight`,
//! `postflight_steps`, backticks, `system`, `Dir`, any other interpolation), isn't read, naming
//! what nami can't read (`Unread`): such a cask is installed by running its file once that's
//! said yes to (ruby.rs). What's read becomes the same JSON Homebrew's API has (an Intel Mac's
//! differences as its `variations`), so it's planned and checked as any cask is.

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

/// The tap's newest commit: GitHub's API says it. When the API's limit for asking without
/// signing in (60 an hour) is used up, the repo's own refs say it.
pub fn newest_commit(tap: &Tap) -> Result<String> {
    let url = format!("{}/repos/{}/{}/commits/HEAD", api(), tap.owner, tap.repo);
    let answer = match super::http().get(&url).set("Accept", "application/vnd.github.sha").call() {
        Ok(a) => a,
        Err(crate::net::Error::Status(404 | 422, _)) => bail!("GitHub has no repo {}/{} (the tap {})", tap.owner, tap.repo, tap.name()),
        Err(crate::net::Error::Status(code @ (403 | 429), _)) if std::env::var_os("NAMI_GITHUB_API").is_none() => {
            return head_from_refs(tap).with_context(|| format!("GitHub answered {code} for {}/{}: its limit for asking without signing in is used up for now", tap.owner, tap.repo));
        }
        Err(crate::net::Error::Status(code, _)) => bail!("GitHub answered {code} for {}/{}", tap.owner, tap.repo),
        Err(crate::net::Error::Transport(t)) => bail!("couldn't reach GitHub ({t})"),
    };
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(answer.into_reader(), 4096), &mut text)?;
    let sha = text.trim().to_ascii_lowercase();
    ensure!(is_commit(&sha), "GitHub didn't say which commit {}/{} is at", tap.owner, tap.repo);
    Ok(sha)
}

/// The commit the repo's HEAD is at, from its refs as Git's smart HTTP serves them.
fn head_from_refs(tap: &Tap) -> Result<String> {
    let url = format!("https://github.com/{}/{}.git/info/refs?service=git-upload-pack", tap.owner, tap.repo);
    let answer = super::http().get(&url).call().map_err(|e| anyhow::anyhow!("asking github.com for {}/{}'s refs: {e}", tap.owner, tap.repo))?;
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(answer.into_reader(), 64 << 10), &mut data)?;
    head_in_refs(&data).with_context(|| format!("github.com didn't say which commit {}/{} is at", tap.owner, tap.repo))
}

/// HEAD's commit in an upload-pack refs answer: its first ref line, `<sha> HEAD\0<capabilities>`.
fn head_in_refs(data: &[u8]) -> Option<String> {
    let mut rest = data;
    while rest.len() >= 4 {
        let len = usize::from_str_radix(std::str::from_utf8(&rest[..4]).ok()?, 16).ok()?;
        if len == 0 {
            rest = &rest[4..];
            continue;
        }
        let line = rest.get(4..len)?;
        rest = &rest[len..];
        let line = line.split(|&b| b == 0).next()?;
        let text = std::str::from_utf8(line).ok()?.trim_end();
        if let Some(sha) = text.strip_suffix(" HEAD") {
            return is_commit(sha).then(|| sha.to_ascii_lowercase());
        }
    }
    None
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
    /// `#{version.csv.first}` and the like: a part of the version, by [`version_part`].
    VersionPart(String),
    /// `#{arch}`: what the cask's `arch` line says for this Mac's processor.
    Arch,
    /// `#{os}`: what its `os` line says for this system.
    Os,
    /// `#{appdir}`, `#{HOMEBREW_PREFIX}`, `#{staged_path}`: Homebrew's places, as its JSON
    /// writes them (`$APPDIR`, …). Only where a program or its name goes.
    Place(&'static str),
}

/// What nami reads in `#{…}`.
fn interpolated(inner: &str) -> Option<Part> {
    Some(match inner {
        "version" => Part::Version,
        "arch" => Part::Arch,
        "os" => Part::Os,
        "appdir" => Part::Place("appdir"),
        "HOMEBREW_PREFIX" => Part::Place("prefix"),
        "staged_path" => Part::Place("staged"),
        v if v.strip_prefix("version.").is_some_and(|how| version_part("1.2.3,4", how).is_some()) => Part::VersionPart(v["version.".len()..].to_string()),
        _ => return None,
    })
}

/// `version.<how>`, as Homebrew's cask versions have it: `csv.first`, `major_minor`,
/// `dots_to_underscores`, one after another. None for a word that isn't one of these.
fn version_part(version: &str, how: &str) -> Option<String> {
    let mut v = version.to_string();
    let mut words = how.split('.');
    while let Some(w) = words.next() {
        let numbers = |n: usize| v.split(['.', '-', '_', ',']).take(n).collect::<Vec<_>>().join(".");
        v = match w {
            "csv" => {
                let n = match words.next()? { "first" => 0, "second" => 1, "third" => 2, "fourth" => 3, _ => return None };
                v.split(',').nth(n).unwrap_or_default().to_string()
            }
            "major" => numbers(1),
            "major_minor" => numbers(2),
            "major_minor_patch" => numbers(3),
            "minor" => v.split(['.', '-', '_', ',']).nth(1).unwrap_or_default().to_string(),
            "patch" => v.split(['.', '-', '_', ',']).nth(2).unwrap_or_default().to_string(),
            "before_comma" => v.split(',').next().unwrap_or_default().to_string(),
            "after_comma" => v.split_once(',').map(|(_, b)| b.to_string()).unwrap_or_default(),
            "no_dots" => v.replace('.', ""),
            "dots_to_underscores" => v.replace('.', "_"),
            "dots_to_hyphens" => v.replace('.', "-"),
            "hyphens_to_dots" => v.replace('-', "."),
            "to_s" => v,
            _ => return None,
        };
    }
    Some(v)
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
    anyhow::Error::new(Unread(format!("nami reads only a plain cask, and this one has {what}")))
}

/// A refusal to read a cask as data: Ruby (or a stanza) beyond the plain subset. Such a cask is
/// installed by running its file (ruby.rs), once someone says yes to that file.
#[derive(Debug)]
pub struct Unread(String);

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unread {}

/// Whether `read` refused the file for what nami doesn't read as data (not for being some other
/// cask, or no cask at all).
pub fn is_unread(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<Unread>().is_some())
}

/// A `livecheck do … end` block (how Homebrew finds a newer version) and a `caveats do … end` one
/// (what it tells the person) are skipped, line by line, to the `end` at their own indent. Nothing
/// in them is read.
fn without_unread_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut skipping: Option<usize> = None;
    let mut caveats_to: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let t = line.trim();
        // (`caveats <<~EOS`: what a cask says once it's installed, to the line that's its word.)
        if let Some(end) = &caveats_to {
            if t == end {
                caveats_to = None;
            }
            out.push('\n');
            continue;
        }
        if let Some(w) = t.strip_prefix("caveats <<~").filter(|w| skipping.is_none() && !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            caveats_to = Some(w.to_string());
            out.push('\n');
            continue;
        }
        match skipping {
            Some(at) => {
                if indent == at && t == "end" {
                    skipping = None;
                }
                out.push('\n');
            }
            None if t == "livecheck do" || t == "caveats do" => {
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
                let Some(part) = interpolated(inner.trim()).filter(|_| chars.get(j) == Some(&'}')) else {
                    let shown: String = inner.chars().take(40).collect();
                    bail!(cant(format_args!("`#{{{shown}}}` in a string, where nami reads only `#{{version}}`, `#{{arch}}`, `#{{appdir}}`, `#{{staged_path}}` and `#{{HOMEBREW_PREFIX}}`")));
                };
                if !lit.is_empty() {
                    parts.push(Part::Lit(std::mem::take(&mut lit)));
                }
                parts.push(part);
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

/// One line of the cask: a word and what follows it; or an `on_arm do … end` block of them.
#[derive(Debug)]
struct Stanza {
    word: String,
    args: Vec<Arg>,
    keys: Vec<(String, Arg)>,
    block: Option<Vec<Stanza>>,
}

/// The blocks that pick what to read by the computer: read as data, the one for this Mac.
const BLOCKS: &[&str] = &["on_macos", "on_linux", "on_arm", "on_intel"];

/// The cask's lines for a Mac with this processor: `on_macos` and this processor's block read
/// as if they weren't blocks, `on_linux` and the other processor's left out.
fn for_mac(list: &[Stanza], arm: bool) -> Vec<&Stanza> {
    let mut out = Vec::new();
    for st in list {
        match (&st.block, st.word.as_str()) {
            (Some(b), "on_macos") => out.extend(for_mac(b, arm)),
            (Some(b), "on_arm") if arm => out.extend(for_mac(b, arm)),
            (Some(b), "on_intel") if !arm => out.extend(for_mac(b, arm)),
            (Some(_), _) => {}
            (None, _) => out.push(st),
        }
    }
    out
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
    if word.contains("flight") {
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
    let out = body(toks, &mut i, 0)?;
    if toks[i..].iter().any(|t| *t != Tok::Newline) {
        bail!(cant("more after its `cask … do … end`"));
    }
    Ok((token, out))
}

/// The lines to the `end` of a `do`: the cask's, or an `on_arm` block's in it.
fn body(toks: &[Tok], i: &mut usize, depth: usize) -> Result<Vec<Stanza>> {
    let mut out = Vec::new();
    loop {
        match toks.get(*i) {
            None if depth == 0 => bail!(cant("no `end` to its `cask … do`")),
            None => bail!(cant("an `on_… do` block without its `end`")),
            Some(Tok::Newline) => *i += 1,
            Some(Tok::End) => {
                *i += 1;
                break;
            }
            Some(Tok::Ident(word)) if BLOCKS.contains(&word.as_str()) && toks.get(*i + 1) == Some(&Tok::Do) && toks.get(*i + 2) == Some(&Tok::Newline) => {
                ensure!(depth < 2, cant("`on_… do` blocks inside more of them"));
                let word = word.clone();
                *i += 3;
                let block = body(toks, i, depth + 1)?;
                out.push(Stanza { word, args: Vec::new(), keys: Vec::new(), block: Some(block) });
            }
            Some(Tok::Ident(word)) => {
                let word = word.clone();
                // Ruby's logic ends at an `end` of its own: refused before it's taken for the cask's.
                if RUBY.contains(&word.as_str()) {
                    bail!(cant(format_args!("Ruby's `{word}`")));
                }
                *i += 1;
                let (mut args, mut keys) = (Vec::new(), Vec::new());
                loop {
                    match toks.get(*i) {
                        Some(Tok::Newline) | None => break,
                        Some(Tok::Do) => bail!(do_block(&word)),
                        Some(Tok::Key(k)) => {
                            let k = k.clone();
                            *i += 1;
                            keys.push((k, value(toks, i)?));
                        }
                        _ if !keys.is_empty() => bail!(cant(format_args!("a `{word}` line nami can't read"))),
                        _ => args.push(value(toks, i)?),
                    }
                    match toks.get(*i) {
                        Some(Tok::Comma) => {
                            *i += 1;
                            while toks.get(*i) == Some(&Tok::Newline) {
                                *i += 1;
                            }
                        }
                        Some(Tok::Newline) | None => break,
                        Some(Tok::Do) => bail!(do_block(&word)),
                        _ => bail!(cant(format_args!("a `{word}` line nami can't read"))),
                    }
                }
                out.push(Stanza { word, args, keys, block: None });
            }
            Some(Tok::Key(k)) => bail!(cant(format_args!("`{k}:` where a line starts"))),
            Some(Tok::Do) => bail!(cant("a `do` block")),
            Some(_) => bail!(cant("a line nami can't read")),
        }
    }
    Ok(out)
}

/// Read only as data; nothing in it runs. (A program's manual page and its shells' completions
/// aren't put in place.)
const LEFT_ASIDE: &[&str] = &["zap", "caveats", "auto_updates", "conflicts_with", "uninstall", "manpage", "bash_completion", "zsh_completion", "fish_completion"];

/// A tap's `.rb`, read into the JSON Homebrew's API would have of it. On Linux: its lines for
/// `here` alone; a cask with nothing for Linux says so in its `supported_platforms`, as
/// Homebrew's JSON does.
pub fn read(text: &str, token: &str, here: &super::Platform) -> Result<Value> {
    if here.linux {
        ensure!(!text.contains('\0'), cant("a NUL byte"));
        ensure!(text.len() as u64 <= MAX_RB, "the cask file is bigger than a cask is");
        let mine = super::brewfile::for_here(text, here);
        let for_linux = mentions_linux(text);
        let v = match stanzas_of(&mine, token).and_then(|list| read_for(&list.iter().collect::<Vec<_>>(), token, here)) {
            Ok(v) => Ok(v),
            // (A Mac's alone: said so, whatever else nami can't read in it.)
            Err(e) if for_linux => Err(e),
            Err(_) => stanzas_of(text, token).or_else(|e| if is_unread(&e) { Ok(Vec::new()) } else { Err(e) }).map(|_| json!({ "token": token, "artifacts": [] })),
        };
        let mut v = v?;
        let tags = if for_linux { json!([here.tag()]) } else { json!([]) };
        v["supported_platforms"] = tags;
        return Ok(v);
    }
    read_mac(text, token)
}

/// Whether a cask file has anything for Linux at all: a block, a key or a download of its own.
fn mentions_linux(text: &str) -> bool {
    text.lines().map(str::trim).filter(|l| !l.starts_with('#') && !l.starts_with("desc ")).any(|l| l.to_ascii_lowercase().contains("linux"))
}

fn stanzas_of(text: &str, token: &str) -> Result<Vec<Stanza>> {
    let (name, list) = stanzas(&lex(&without_unread_blocks(text))?)?;
    ensure!(name == token, "the file is the cask {name:?}, not {token:?}");
    Ok(list)
}

/// What an Apple silicon Mac reads, and what an Intel Mac reads differently as its `variations`
/// (one for each macOS), as Homebrew's own JSON has them.
fn read_mac(text: &str, token: &str) -> Result<Value> {
    ensure!(!text.contains('\0'), cant("a NUL byte"));
    ensure!(text.len() as u64 <= MAX_RB, "the cask file is bigger than a cask is");
    let toks = lex(&without_unread_blocks(text))?;
    let (name, list) = stanzas(&toks)?;
    ensure!(name == token, "the file is the cask {name:?}, not {token:?}");
    let mac = |arm| super::Platform { arm, macos: (0, 0), linux: false };
    let mut arm = read_for(&for_mac(&list, true), token, &mac(true))?;
    let intel = read_for(&for_mac(&list, false), token, &mac(false))?;
    let (Value::Object(a), Value::Object(i)) = (&mut arm, &intel) else { unreachable!() };
    let mut differs = Map::new();
    for k in a.keys().chain(i.keys()) {
        if a.get(k) != i.get(k) {
            // (What an Intel Mac hasn't: none, as a list where a list goes.)
            let none = if k == "name" { json!([]) } else { Value::Null };
            differs.insert(k.clone(), i.get(k).cloned().unwrap_or(none));
        }
    }
    if !differs.is_empty() {
        let vars: Map<String, Value> = super::CODENAMES.iter().map(|(_, c)| (c.to_string(), Value::Object(differs.clone()))).collect();
        a.insert("variations".into(), Value::Object(vars));
    }
    Ok(arm)
}

/// The cask's lines for one processor, read.
fn read_for(list: &[&Stanza], token: &str, here: &super::Platform) -> Result<Value> {
    // `#{version}` is the version said; it must come first, as Ruby reads it. `#{arch}` too.
    let mut version: Option<String> = None;
    let mut arch: Option<String> = None;
    let os = std::cell::RefCell::new(None::<String>);
    // `paths`: where Homebrew's places may be said (a program's source, its name).
    let lit = |a: &Arg, version: &Option<String>, arch: &Option<String>, what: &str, paths: bool| -> Result<String> {
        let Arg::Str(parts) = a else { bail!(cant(format_args!("a `{what}` that isn't a string"))) };
        let mut s = String::new();
        for p in parts {
            match p {
                Part::Lit(l) => s.push_str(l),
                Part::Version => s.push_str(version.as_deref().ok_or_else(|| cant(format_args!("`#{{version}}` in `{what}` before its `version`")))?),
                Part::VersionPart(how) => {
                    let v = version.as_deref().ok_or_else(|| cant(format_args!("`#{{version}}` in `{what}` before its `version`")))?;
                    s.push_str(&version_part(v, how).unwrap_or_default());
                }
                Part::Arch => s.push_str(arch.as_deref().ok_or_else(|| cant(format_args!("`#{{arch}}` in `{what}` without an `arch` line before it")))?),
                Part::Os => s.push_str(os.borrow().as_deref().ok_or_else(|| cant(format_args!("`#{{os}}` in `{what}` without an `os` line before it")))?),
                Part::Place(p) if paths => match *p {
                    "appdir" => s.push_str("$APPDIR"),
                    "prefix" => s.push_str("$HOMEBREW_PREFIX"),
                    _ => {
                        let v = version.as_deref().ok_or_else(|| cant(format_args!("`#{{staged_path}}` in `{what}` before its `version`")))?;
                        s.push_str(&format!("$HOMEBREW_PREFIX/Caskroom/{token}/{v}"));
                    }
                },
                Part::Place(p) => bail!(cant(format_args!("Homebrew's {} in `{what}`", match *p { "appdir" => "`#{appdir}`", "prefix" => "`#{HOMEBREW_PREFIX}`", _ => "`#{staged_path}`" }))),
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
    // `arm: "…", intel: "…"`: this processor's. Linux's own (`x86_64_linux: "…"`) come first there.
    fn by_arch<'a>(st: &'a Stanza, here: &super::Platform) -> Result<&'a Arg> {
        const KEYS: &[&str] = &["arm", "intel", "arm64_linux", "x86_64_linux"];
        let mut have: Vec<&str> = st.keys.iter().map(|(k, _)| k.as_str()).collect();
        have.sort_unstable();
        have.dedup();
        ensure!(st.args.is_empty() && have.len() == st.keys.len() && have.len() >= 2 && have.iter().all(|k| KEYS.contains(k)), cant(format_args!("a `{}` line nami can't read", st.word)));
        let any = if here.arm { "arm" } else { "intel" };
        let own = here.tag().filter(|_| here.linux);
        let own = own.as_deref().filter(|t| have.contains(t));
        ensure!(own.is_some() || have.contains(&any), cant(format_args!("a `{}` line without one for this computer", st.word)));
        let k = own.unwrap_or(any);
        Ok(&st.keys.iter().find(|(x, _)| x == k).expect("found above").1)
    }
    let mut o = Map::new();
    o.insert("token".into(), json!(token));
    let (mut names, mut artifacts, mut depends) = (Vec::new(), Vec::new(), Map::new());
    let mut seen = std::collections::BTreeSet::new();
    for st in list {
        let w = st.word.as_str();
        if ["version", "sha256", "url", "desc", "homepage", "arch", "os"].contains(&w) && !seen.insert(w.to_string()) {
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
                    Arg::Str(p) if p.iter().all(|p| matches!(p, Part::Lit(_))) => lit(one(st)?, &None, &None, w, false)?,
                    _ => bail!(cant("a `version` nami can't read")),
                };
                ensure!(!v.is_empty() && v.len() <= 128 && !v.contains(['/', '\n']), "the cask's version {v:?} isn't one nami uses");
                version = Some(v.clone());
                o.insert("version".into(), json!(v));
            }
            "arch" => {
                let a = by_arch(st, here)?;
                ensure!(matches!(a, Arg::Str(p) if p.iter().all(|p| matches!(p, Part::Lit(_)))), cant("an `arch` nami can't read"));
                arch = Some(lit(a, &None, &None, w, false)?);
            }
            // `os macos: "darwin", linux: "linux"`: this system's, for `#{os}`.
            "os" => {
                let of = if here.linux { "linux" } else { "macos" };
                ensure!(st.args.is_empty() && st.keys.iter().all(|(k, _)| k == "macos" || k == "linux"), cant("an `os` line nami can't read"));
                let (_, a) = st.keys.iter().find(|(k, _)| k == of).ok_or_else(|| cant("an `os` line without this system"))?;
                let said = lit(a, &None, &None, w, false)?;
                *os.borrow_mut() = Some(said);
            }
            "sha256" => {
                let a = if st.keys.is_empty() { one(st)? } else { by_arch(st, here)? };
                let s = match a {
                    Arg::Sym(s) if s == "no_check" => "no_check".to_string(),
                    a @ Arg::Str(_) => lit(a, &version, &arch, w, false)?,
                    _ => bail!(cant("a `sha256` nami can't read")),
                };
                o.insert("sha256".into(), json!(s));
            }
            "url" => {
                o.insert("url".into(), json!(lit(one(st)?, &version, &arch, w, false)?));
                let mut specs = Map::new();
                for (k, v) in &st.keys {
                    match k.as_str() {
                        "verified" => {
                            specs.insert("verified".into(), json!(lit(v, &version, &arch, "verified", false)?));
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
                    names.push(lit(a, &version, &arch, w, false)?);
                }
            }
            "desc" | "homepage" => {
                no_keys()?;
                o.insert(w.into(), json!(lit(one(st)?, &version, &arch, w, false)?));
            }
            "app" | "binary" | "font" | "suite" | "app_image" => {
                let source = lit(one(st)?, &version, &arch, w, w == "binary")?;
                let mut args = vec![json!(source)];
                for (k, v) in &st.keys {
                    match k.as_str() {
                        "target" => args.push(json!({ "target": lit(v, &version, &arch, "target", w == "binary")? })),
                        k => bail!(cant(format_args!("`{w}` with `{k}:`"))),
                    }
                }
                artifacts.push(json!({ w: args }));
            }
            // An installer package: asked about before it runs, as Homebrew's own are
            // (`allow_untrusted:` is passed on, for nami to refuse by name).
            "pkg" => {
                let source = lit(one(st)?, &version, &arch, w, false)?;
                let mut args = vec![json!(source)];
                for (k, v) in &st.keys {
                    match (k.as_str(), v) {
                        ("allow_untrusted", Arg::Bool(b)) => args.push(json!({ "allow_untrusted": b })),
                        (k, _) => bail!(cant(format_args!("`pkg` with `{k}:`"))),
                    }
                }
                artifacts.push(json!({ w: args }));
            }
            // A script Homebrew writes that runs a program: `executable:`, with `args:`. (`env:`
            // is a hash, in braces, which nami doesn't read.)
            "command_wrapper" => {
                let command = lit(one(st)?, &version, &arch, w, false)?;
                let mut opts = Map::new();
                for (k, v) in &st.keys {
                    match (k.as_str(), v) {
                        ("executable", v) => {
                            opts.insert(k.clone(), json!(lit(v, &version, &arch, "executable", true)?));
                        }
                        ("args", Arg::List(l)) => {
                            let args: Result<Vec<String>> = l.iter().map(|a| lit(a, &version, &arch, "args", true)).collect();
                            opts.insert(k.clone(), json!(args?));
                        }
                        (k, _) => bail!(cant(format_args!("`command_wrapper` with `{k}:`"))),
                    }
                }
                ensure!(opts.contains_key("executable"), cant("a `command_wrapper` without its `executable:`"));
                artifacts.push(json!({ w: [command, opts] }));
            }
            "depends_on" => {
                // (`depends_on :macos`: this is one.)
                ensure!(st.args.iter().all(|a| *a == Arg::Sym("macos".into())), cant("a `depends_on` nami can't read"));
                for (k, v) in &st.keys {
                    match k.as_str() {
                        "macos" => {
                            let m = match v {
                                // (A macOS by its name alone is that one or newer, as Homebrew reads it.)
                                Arg::Sym(s) => json!({ ">=": [s] }),
                                Arg::Str(_) => {
                                    let s = lit(v, &None, &None, "depends_on", false)?;
                                    let (op, rest) = s.trim().split_once(' ').ok_or_else(|| cant("a `depends_on macos:` nami can't read"))?;
                                    ensure!([">=", ">", "<=", "<", "=="].contains(&op), cant("a `depends_on macos:` nami can't read"));
                                    let rest = rest.trim().trim_start_matches(':');
                                    ensure!(super::parse_macos(rest).is_some(), cant(format_args!("a macOS nami doesn't know ({rest})")));
                                    json!({ op: [rest] })
                                }
                                _ => bail!(cant("a `depends_on macos:` nami can't read")),
                            };
                            depends.insert("macos".into(), m);
                        }
                        // As Homebrew's JSON says it: `[{"type": "arm", "bits": 64}]`.
                        "arch" => {
                            let list = match v {
                                Arg::List(l) => l.iter().collect::<Vec<_>>(),
                                one => vec![one],
                            };
                            let mut types = Vec::new();
                            for a in list {
                                let t = match a {
                                    Arg::Sym(s) if s == "arm64" || s == "arm" => "arm",
                                    Arg::Sym(s) if s == "x86_64" || s == "intel" => "intel",
                                    _ => bail!(cant("a `depends_on arch:` nami can't read")),
                                };
                                types.push(json!({ "type": t, "bits": 64 }));
                            }
                            depends.insert("arch".into(), Value::Array(types));
                        }
                        k => bail!(cant(format_args!("`depends_on {k}:`, which nami doesn't install"))),
                    }
                }
            }
            "uninstall" => {
                if let Some((k, _)) = st.keys.iter().find(|(k, _)| k == "script" || k == "early_script") {
                    bail!(cant(format_args!("an uninstall `{k}:`, a program it runs")));
                }
            }
            // On Linux these come along, beside the program they're for.
            "manpage" | "bash_completion" | "zsh_completion" | "fish_completion" if here.linux && st.keys.is_empty() => {
                artifacts.push(json!({ w: [lit(one(st)?, &version, &arch, w, false)?] }));
            }
            w if LEFT_ASIDE.contains(&w) => {}
            w if w.starts_with("on_") => bail!(cant(format_args!("`{w}`, which picks what to read by the Mac it's on"))),
            w if w.contains("flight") => bail!(cant(format_args!("a `{w}` block, steps run as it's installed"))),
            w => bail!(cant(format_args!("`{w}`"))),
        }
    }
    ensure!(version.is_some(), "the cask has no `version`");
    if !names.is_empty() {
        o.insert("name".into(), json!(names));
    }
    if !depends.is_empty() {
        o.insert("depends_on".into(), Value::Object(depends));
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
    fn parts_of_a_version() {
        for (how, v) in [("csv.first", "1.20.3"), ("csv.second", "b7"), ("csv.first.major_minor", "1.20"), ("major", "1"), ("patch", "3"), ("before_comma.dots_to_underscores", "1_20_3"), ("no_dots", "1203,b7")] {
            assert_eq!(version_part("1.20.3,b7", how).as_deref(), Some(v), "{how}");
        }
        assert_eq!(version_part("1.2", "split(\",\")"), None);
        assert_eq!(version_part("1.2", "csv"), None);
    }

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
        let v = read_mac(PLAIN, "antigravity-cli").unwrap();
        assert_eq!(v["version"], "1.4.2");
        assert_eq!(v["url"], "https://example.org/releases/v1.4.2/agy-1.4.2-darwin.tar.gz");
        assert_eq!(v["url_specs"], json!({ "verified": "example.org/releases/" }));
        assert_eq!(v["name"], json!(["Antigravity CLI", "Antigravity"]));
        assert_eq!(v["depends_on"], json!({ "macos": { ">=": ["big_sur"] } }));
        assert_eq!(v["artifacts"], json!([{ "binary": ["agy", { "target": "antigravity" }] }, { "font": ["fonts/Agy Mono.ttf"] }, { "app": ["Agy.app"] }]));
        // And planned as any cask is.
        let here = super::super::Platform { arm: true, macos: (15, 1), linux: false };
        let plan = super::super::plan(&super::super::Cask::read(&v, &here).unwrap(), &here).unwrap();
        assert_eq!(plan.programs, vec![super::super::Program { name: "antigravity".into(), source: "agy".into(), ..Default::default() }]);
        let old = super::super::Platform { arm: true, macos: (10, 15), linux: false };
        assert!(super::super::plan(&super::super::Cask::read(&v, &old).unwrap(), &old).unwrap_err().contains("needs macOS 11 or newer"));
        // :no_check, :latest, a macOS by its name.
        let v = read_mac("cask \"x\" do\n  version :latest\n  sha256 :no_check\n  url \"https://e.org/x.zip\"\n  depends_on macos: :sonoma\n  app \"X.app\"\nend\n", "x").unwrap();
        assert_eq!((v["version"].as_str(), v["sha256"].as_str()), (Some("latest"), Some("no_check")));
        assert_eq!(v["depends_on"], json!({ "macos": { ">=": ["sonoma"] } }));
    }

    fn refused(body: &str) -> String {
        let text = format!("cask \"x\" do\n  version \"1.0\"\n  sha256 :no_check\n  url \"https://e.org/x.zip\"\n{body}\nend\n");
        read_mac(&text, "x").unwrap_err().to_string()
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
            ("  app \"#{version.split(\",\")}.app\"", "in a string"),
            ("  app \"#@x.app\"", "Ruby's variables in a string"),
            ("  url %x(id)", "a `%` literal"),
            ("  on_sonoma :or_newer do\n    app \"X.app\"\n  end", "`on_sonoma`, which picks what to read by the Mac it's on"),
            ("  on_arm do\n    on_intel do\n      on_arm do\n      end\n    end\n  end", "inside more of them"),
            ("  on_arm do\n    app \"X.app\"", "no `end`"),
            ("  postflight_steps do\n    run \"/usr/bin/xattr\"\n  end", "a `postflight_steps do` block, steps run as it's installed"),
            ("  homepage \"https://e.org/#{appdir}\"", "Homebrew's `#{appdir}` in `homepage`"),
            ("  app \"#{arch}.app\"", "without an `arch` line before it"),
            ("  arch arm: \"arm64\"", "a `arch` line nami can't read"),
            ("  command_wrapper \"x\", content: \"#!/bin/sh\"", "`command_wrapper` with `content:`"),
            ("  depends_on arch: :ppc", "a `depends_on arch:` nami can't read"),
            ("  if true\n  app \"X.app\"\n  end", "Ruby's `if`"),
            ("  app MacOS.version", "Ruby's `MacOS`"),
            ("  preflight do\n    x\n  end", "a `preflight do` block"),
            ("  postflight do\n  end", "a `postflight do` block"),
            ("  uninstall script: { executable: \"x\" }", "a block in braces"),
            ("  uninstall early_script: \"x.sh\"", "an uninstall `early_script:`"),
            ("  uninstall quit: \"com.x\", script: \"x.sh\"", "an uninstall `script:`"),
            ("  pkg \"X.pkg\", choices: \"x\"", "`pkg` with `choices:`"),
            ("  installer script: \"x\"", "`installer`"),
            ("  desc <<~EOS\n    hi\n  EOS", "a heredoc"),
            ("  app \"X.app\"; system \"id\"", "a `;`"),
            ("  app \"X\" + \"Y.app\"", "a `+`"),
            ("  depends_on formula: \"wget\"", "`depends_on formula:`"),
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
        let start = |t: &str| read_mac(t, "x").unwrap_err().to_string();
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
        assert!(read_mac(&deep, "x").unwrap_err().to_string().contains("lists inside lists"));
        let long = format!("cask \"x\" do\n  version \"1\"\n  desc \"{}\"\nend\n", "a".repeat(300 << 10));
        assert!(read_mac(&long, "x").is_err());
        assert!(read_mac("", "x").is_err());
        assert!(read_mac("cask", "x").is_err());
        assert!(read_mac("cask \"x\" do", "x").is_err());
        assert!(read_mac("cask \"x\" do\n  version \"1\"\n  name [\"a\", [\"b\"\nend\n", "x").is_err());
        assert!(read_mac("cask \"x\" do\n  version \"", "x").is_err());
        assert!(read_mac("cask \"x\" do\n  version '1\\'", "x").is_err());
    }

    fn tap_file(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taps").join(name)).unwrap()
    }

    const ARM: super::super::Platform = super::super::Platform { arm: true, macos: (15, 1), linux: false };
    const INTEL: super::super::Platform = super::super::Platform { arm: false, macos: (14, 6), linux: false };

    fn planned(v: &Value, here: &super::super::Platform) -> std::result::Result<super::super::Plan, String> {
        super::super::plan(&super::super::Cask::read(v, here).unwrap(), here)
    }

    /// Real taps' casks, as their repos have them (tests/fixtures/taps): GoReleaser's own tap,
    /// made by GoReleaser (on_macos, on_arm and on_intel, a manual page, completions).
    #[test]
    fn a_goreleaser_cask_read_for_each_processor() {
        let v = read_mac(&tap_file("goreleaser-goreleaser.rb"), "goreleaser").unwrap();
        let arm = planned(&v, &ARM).unwrap();
        assert_eq!(arm.url, "https://github.com/goreleaser/goreleaser/releases/download/v2.20.6/goreleaser_Darwin_arm64.tar.gz");
        assert_eq!(arm.sha256.as_deref(), Some("461c96edf8f158459abb0bdcbdbb1ee68e63fd1fc211081c6a30cd9005bb3fe7"));
        assert_eq!(arm.programs, vec![super::super::Program { name: "goreleaser".into(), source: "goreleaser".into(), ..Default::default() }]);
        // An Intel Mac reads its own block: as Homebrew's JSON has it, a variation for each macOS.
        assert!(v["variations"]["sonoma"]["url"].as_str().unwrap().ends_with("goreleaser_Darwin_x86_64.tar.gz"));
        let intel = planned(&v, &INTEL).unwrap();
        assert!(intel.url.ends_with("goreleaser_Darwin_x86_64.tar.gz"), "{}", intel.url);
        assert_eq!(intel.sha256.as_deref(), Some("64c2561f29dd66931444e6ffbf83db00b64c7993ea03b9080c7840f94957a3e8"));
        // on_linux's lines aren't read for a Mac.
        assert!(!v.to_string().contains("Linux"));
    }

    /// steipete/tap's CodexBar: an app, and a program in it named with `#{appdir}`.
    #[test]
    fn a_program_in_its_app_by_appdir() {
        let v = read_mac(&tap_file("steipete-codexbar.rb"), "codexbar").unwrap();
        assert!(v.get("variations").is_none(), "the same for both processors");
        let p = planned(&v, &ARM).unwrap();
        assert_eq!(p.apps[0].target, "CodexBar.app");
        assert_eq!(p.links, vec![super::super::Link { name: "codexbar".into(), app: "CodexBar.app".into(), rest: "Contents/Helpers/CodexBarCLI".into(), wrapper: None }]);
        assert_eq!(super::super::effects(&p, false), ["puts CodexBar.app in Applications (nami Apps)", "links the program codexbar into your PATH, from CodexBar.app"]);
    }

    /// macos-fuse-t/cask's fuse-t: an installer package, a `caveats do` block left unread.
    #[test]
    fn an_installer_package_from_a_tap() {
        let v = read_mac(&tap_file("macos-fuse-t-fuse-t.rb"), "fuse-t").unwrap();
        assert_eq!(planned(&v, &ARM).unwrap().pkgs, ["fuse-t-macos-installer-1.2.9.pkg"]);
    }

    /// hashicorp/tap's Vagrant: `arch` and `sha256 arm:, intel:` in `on_macos` are read; its
    /// uninstaller runs a program of its own, which nami refuses by name.
    #[test]
    fn arch_in_a_url_and_a_refusal_by_name() {
        let text = tap_file("hashicorp-hashicorp-vagrant.rb");
        let e = format!("{:#}", read_mac(&text, "hashicorp-vagrant").unwrap_err());
        assert!(e.contains("a block in braces"), "{e}");
        // Without its uninstall line, the rest reads.
        let start = text.find("    uninstall script:").unwrap();
        let tail = "pkgutil: \"com.vagrant.vagrant\"\n";
        let end = text[start..].find(tail).unwrap() + start + tail.len();
        let v = read_mac(&format!("{}{}", &text[..start], &text[end..]), "hashicorp-vagrant").unwrap();
        assert_eq!(planned(&v, &ARM).unwrap().url, "https://releases.hashicorp.com/vagrant/2.4.9/vagrant_2.4.9_darwin_arm64.dmg");
        assert_eq!(planned(&v, &INTEL).unwrap().url, "https://releases.hashicorp.com/vagrant/2.4.9/vagrant_2.4.9_darwin_amd64.dmg");
    }

    /// nikitabobko/tap's AeroSpace: Ruby that lists files (`Dir[…].each { … }`), not read as data,
    /// by name: it's installed by running its file (ruby.rs), once that's said yes to.
    #[test]
    fn aerospace_refused_by_name() {
        let refused = read_mac(&tap_file("nikitabobko-aerospace.rb"), "aerospace").unwrap_err();
        assert!(is_unread(&refused), "a file that runs, not another kind of error");
        let e = format!("{refused:#}");
        assert!(e.contains("Ruby's `Dir`"), "{e}");
        // Another cask, or no cask: not a file to run.
        assert!(!is_unread(&read_mac("cask \"x\" do\n  version \"1\"\nend\n", "aerospace").unwrap_err()));
        assert!(!is_unread(&read_mac("system \"id\"\n", "aerospace").unwrap_err()));
        // Without it, the steps it runs after it's installed are refused, by their name.
        let text = tap_file("nikitabobko-aerospace.rb").replace("  Dir[\"#{staged_path}/AeroSpace-v#{version}/manpage/*\"].each { |man| manpage man }\n", "");
        let e = format!("{:#}", read_mac(&text, "aerospace").unwrap_err());
        assert!(e.contains("a `postflight_steps do` block, steps run as it's installed"), "{e}");
        // Without those, an app and its program; completions put in Homebrew's prefix aren't programs.
        let start = text.find("  postflight_steps do").unwrap();
        let end = text[start..].find("  end\n").unwrap() + start + "  end\n".len();
        let v = read_mac(&format!("{}{}", &text[..start], &text[end..]), "aerospace").unwrap();
        assert_eq!(v["version"], "0.22.1-Beta");
        let p = planned(&v, &ARM).unwrap();
        assert_eq!(p.apps[0].source, "AeroSpace-v0.22.1-Beta/AeroSpace.app");
        assert_eq!(p.programs, vec![super::super::Program { name: "aerospace".into(), source: "AeroSpace-v0.22.1-Beta/bin/aerospace".into(), ..Default::default() }]);
    }

    /// A tap's `command_wrapper`, `depends_on :macos` and `depends_on arch:`, as Homebrew's JSON
    /// has them.
    #[test]
    fn a_command_wrapper_and_what_it_depends_on() {
        let text = "cask \"agy\" do\n  version \"1.0\"\n  sha256 :no_check\n  url \"https://e.org/agy.tar.gz\"\n  depends_on :macos\n  depends_on arch: :arm64\n  command_wrapper \"agy\", executable: \"#{staged_path}/antigravity\", args: [\"--quiet\"]\nend\n";
        let v = read_mac(text, "agy").unwrap();
        assert_eq!(v["artifacts"], json!([{ "command_wrapper": ["agy", { "executable": "$HOMEBREW_PREFIX/Caskroom/agy/1.0/antigravity", "args": ["--quiet"] }] }]));
        assert_eq!(v["depends_on"], json!({ "arch": [{ "type": "arm", "bits": 64 }] }));
        assert!(planned(&v, &INTEL).unwrap_err().contains("is for Macs with Apple silicon"));
    }

    /// When GitHub's API won't say (its limit for asking without signing in), the repo's refs say
    /// which commit HEAD is (a real answer of github.com's, cut short).
    #[test]
    fn head_from_a_repos_refs() {
        let data = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/taps/steipete-homebrew-tap.refs")).unwrap();
        assert_eq!(head_in_refs(&data).as_deref(), Some("dc1e29347c9c9a155f6a8dbc59dc86bcd862be7e"));
        assert_eq!(head_in_refs(b"001e# service=git-upload-pack\n0000"), None);
        assert_eq!(head_in_refs(b"zzzz"), None);
        assert_eq!(head_in_refs(b"0032nothex0123456789abcdef0123456789abcdef HEAD\n"), None);
    }
}
