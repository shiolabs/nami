//! Secrets in your dotfiles (home/ and etc/): passwords, tokens and keys a program keeps in
//! its settings. The file in your home keeps them, so the program works; git never gets
//! them. Before a file goes into git (a commit in your config repo, `nami sync`), each
//! secret in it is sealed for the repo's people (`.nami-recipients`, as `!secret` values are)
//! and written as `nami-sealed:<...>`; where the file comes out again, each is opened.
//!
//! A secret is found three ways: a setting whose name says so (`password`, `token`,
//! `api_key`, `client_secret`...), a value in a well-known token's shape (`ghp_...`, `sk-...`,
//! `xoxb-...`, `AKIA...`, a private key's block) or a password in an address
//! (`https://ada:hunter2@host`), and a long value that looks random. What's found is sealed
//! even when it's not a secret: a value sealed for nothing costs nothing, one sent plainly
//! can't be taken back.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};

/// How a sealed value starts in a file in git.
pub const SEALED: &str = "nami-sealed:";

/// A secret in a file: its bytes, the line it's on, and the setting's name when it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub name: Option<String>,
}

impl Spot {
    /// `oauth_token, line 3`.
    pub fn said(&self) -> String {
        match &self.name {
            Some(n) => format!("{n}, line {}", self.line),
            None => format!("line {}", self.line),
        }
    }
}

/// The words of a key: `apiKey` is api and key, `client-secret` is client and secret.
fn words(key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Words that make a setting's value a secret.
const SECRET_WORDS: &[&str] = &["password", "passwd", "passphrase", "pass", "pwd", "secret", "token", "apikey", "credential", "credentials", "bearer", "privatekey", "auth", "authorization", "cookie", "signingkey"];
/// Two words that together do: `api key`, `access key`.
const SECRET_PAIRS: &[(&str, &str)] = &[("api", "key"), ("access", "key"), ("private", "key"), ("secret", "key"), ("client", "secret"), ("app", "key"), ("master", "key"), ("encryption", "key"), ("session", "key"), ("license", "key")];
/// A last word that makes it a setting about the secret, not the secret: `password-store`,
/// `token_file`, `credential.helper`.
const ABOUT_WORDS: &[&str] = &[
    "helper", "file", "path", "dir", "command", "cmd", "store", "manager", "backend", "type", "mode", "prompt", "env", "length", "len", "size", "max", "min",
    "limit", "limits", "count", "enabled", "enable", "disabled", "required", "timeout", "expiry", "expires", "ttl", "name", "names", "user", "username",
    "provider", "method", "source", "program", "script", "url", "uri", "endpoint", "server", "host", "header", "policy", "style", "format", "level", "id",
];

/// Whether a setting of this name holds a secret.
pub fn secret_name(key: &str) -> bool {
    let w = words(key);
    let Some(last) = w.last() else { return false };
    if ABOUT_WORDS.contains(&last.as_str()) || last.ends_with("tokens") {
        return false;
    }
    w.iter().any(|x| SECRET_WORDS.contains(&x.as_str())) || w.windows(2).any(|p| SECRET_PAIRS.contains(&(p[0].as_str(), p[1].as_str())))
}

/// Well-known tokens' beginnings, and how many characters at least follow.
const PREFIXES: &[(&str, usize)] = &[
    ("ghp_", 30), ("gho_", 30), ("ghu_", 30), ("ghs_", 30), ("ghr_", 30), ("github_pat_", 30), ("glpat-", 16), ("glptt-", 16), ("glrt-", 16),
    ("xoxb-", 10), ("xoxp-", 10), ("xoxa-", 10), ("xoxr-", 10), ("xoxs-", 10), ("xapp-", 10), ("sk-", 20), ("sk_live_", 16), ("sk_test_", 16),
    ("rk_live_", 16), ("whsec_", 16), ("AKIA", 16), ("ASIA", 16), ("AIza", 30), ("npm_", 30), ("pypi-", 30), ("hf_", 30), ("dop_v1_", 30),
    ("shpat_", 20), ("shpss_", 20), ("glc_", 20), ("nfp_", 20), ("sq0atp-", 20), ("sq0csp-", 20), ("SG.", 30), ("lin_api_", 20), ("figd_", 20),
    ("pat_", 30), ("ntn_", 30), ("secret_", 30), ("op_", 40), ("tskey-", 20), ("vault:v1:", 20), ("hvs.", 20), ("doo_v1_", 30), ("cfut_", 30),
];

fn token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'=' | b'+' | b'/')
}

/// How random a value looks: bits per character.
fn entropy(s: &str) -> f64 {
    let mut counts = BTreeMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    let n = s.chars().count() as f64;
    counts.values().map(|&c| { let p = c as f64 / n; -p * p.log2() }).sum()
}

/// Whether `text` has a secret in it that isn't sealed: a nami file's own, or one known by its name
/// or a token's shape. (Not by looking random: nami files and locks are full of hashes.)
pub fn plain_in(rel: &str, text: &str) -> bool {
    // (A nami file that can't be read isn't known to have none.)
    let own = match rel.ends_with(".nami") || rel.ends_with(".nami.yaml") {
        true => crate::secrets::find(text),
        false => Ok(Vec::new()),
    };
    let Ok(own) = own else { return true };
    own.iter().any(|f| !f.sealed)
        || find(rel, text).iter().any(|s| {
            let sealed = own.iter().any(|f| f.start < s.end && s.start < f.end);
            !sealed && (s.name.is_some() || PREFIXES.iter().any(|(p, _)| text[s.start..s.end].starts_with(p)))
        })
}

/// A long value that looks random: 24 characters or more of a key's alphabet, upper and
/// lower case and digits, and more random than a hex hash.
pub fn looks_random(s: &str) -> bool {
    let has = |f: fn(&char) -> bool| s.chars().any(|c| f(&c));
    s.len() >= 24
        && s.bytes().all(token_char)
        && has(char::is_ascii_uppercase)
        && has(char::is_ascii_lowercase)
        && has(char::is_ascii_digit)
        && !s.contains("://")
        && !s.starts_with('/')
        && entropy(s) >= 4.2
}

/// Whether a setting's value is a secret's: not empty, not a reference to one elsewhere
/// (`$TOKEN`, `${env:X}`, a path, a sealed value), not true/false or a number.
fn value_is_secret(v: &str) -> bool {
    let v = v.trim();
    if v.len() < 4 || v.starts_with(SEALED) || v.starts_with('$') || v.starts_with("%(") || v.starts_with("{{") || v.starts_with('<') || v.starts_with("!secret") {
        return false;
    }
    if v.starts_with('/') || v.starts_with("~/") || v.starts_with("./") || v.starts_with("env:") || v.starts_with("cmd:") || v.starts_with("op://") || v.starts_with("pass:") || v.starts_with("keyring") {
        return false;
    }
    if matches!(v.to_ascii_lowercase().as_str(), "true" | "false" | "null" | "none" | "yes" | "no" | "on" | "off" | "required" | "optional" | "prompt" | "changeme" | "xxxx" | "****" | "********") {
        return false;
    }
    if v.parse::<f64>().is_ok() || v.chars().all(|c| c == '*' || c == 'x' || c == 'X') {
        return false;
    }
    true
}

/// The key and value of a `key = value`, `key: value`, `"key": "value"`, `export KEY=value`
/// or `KEY value` line, as byte ranges in it.
fn key_value(line: &str) -> Option<(&str, usize, usize)> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t' || b[i] == b'-' || b[i] == b'{' || b[i] == b',') {
        i += 1;
    }
    if line[i..].starts_with("export ") {
        i += 7;
    } else if line[i..].starts_with("set -gx ") || line[i..].starts_with("set -x ") {
        // fish: `set -gx KEY value`.
        i += if line[i..].starts_with("set -gx ") { 8 } else { 7 };
        let rest = &line[i..];
        let (k, after) = rest.split_once(' ')?;
        let vs = i + k.len() + 1 + (after.len() - after.trim_start().len());
        return Some((k, vs, line.len()));
    }
    // The key: quoted, or up to `=`, `:` or a space.
    let (key, mut j) = if b.get(i) == Some(&b'"') || b.get(i) == Some(&b'\'') {
        let q = b[i];
        let end = i + 1 + line[i + 1..].find(q as char)?;
        (&line[i + 1..end], end + 1)
    } else {
        let end = i + line[i..].find(|c: char| c == '=' || c == ':' || c == ' ' || c == '\t').unwrap_or(line.len() - i);
        (&line[i..end], end)
    };
    if key.is_empty() || key.contains(|c: char| c.is_whitespace()) {
        return None;
    }
    while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
        j += 1;
    }
    match b.get(j) {
        Some(b'=') | Some(b':') => {
            // `key: ` with nothing after is a map's head; `::` and `:=` read the same.
            j += 1;
            if b.get(j) == Some(&b'=') {
                j += 1;
            }
        }
        // `KEY value` (ssh's config, netrc's lines) only for a secret's name.
        Some(_) if secret_name(key) => {}
        _ => return None,
    }
    while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
        j += 1;
    }
    Some((key, j, line.len()))
}

/// The value at `line[from..]`: inside its quotes, or up to a comment or a `,`.
fn value_span(line: &str, from: usize) -> Option<(usize, usize)> {
    let b = line.as_bytes();
    let q = *b.get(from)?;
    if q == b'"' || q == b'\'' {
        let mut k = from + 1;
        while k < b.len() {
            if b[k] == b'\\' {
                k += 2;
                continue;
            }
            if b[k] == q {
                return Some((from + 1, k));
            }
            k += 1;
        }
        return None;
    }
    let mut end = line.len();
    for pat in [" #", " ;", " //", "\t#"] {
        if let Some(p) = line[from..].find(pat) {
            end = end.min(from + p);
        }
    }
    let mut v = line[from..end].trim_end();
    v = v.trim_end_matches([',', ';']);
    if v.starts_with(['{', '[']) || v.is_empty() {
        return None;
    }
    // A value that's several words (a sentence, a command) isn't a key, unless it's netrc's.
    Some((from, from + v.len()))
}

/// Where the secrets are in a file's text, in order, none inside another.
pub fn find(rel: &str, text: &str) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::new();
    let netrc = rel.ends_with(".netrc") || rel.ends_with(".authinfo") || rel.ends_with("netrc");
    let mut offset = 0;
    let mut in_key: Option<(usize, usize)> = None;
    for (n, raw) in text.split_inclusive('\n').enumerate() {
        let line = raw.trim_end_matches(['\n', '\r']);
        let at = offset;
        offset += raw.len();
        // A private key's block, its lines between the two marks.
        if line.starts_with("-----BEGIN ") && line.contains("PRIVATE KEY") {
            in_key = Some((at + raw.len(), n + 2));
            continue;
        }
        if let Some((start, first)) = in_key {
            if line.starts_with("-----END ") {
                // Its lines, without the last line's end: the end mark stays on a line of its own.
                let end = if text[..at].ends_with("\r\n") { at - 2 } else if text[..at].ends_with('\n') { at - 1 } else { at };
                if end > start && !text[start..end].trim_start().starts_with(SEALED) {
                    out.push(Spot { start, end, line: first, name: Some("private key".into()) });
                }
                in_key = None;
            }
            continue;
        }
        let mut found: Vec<Spot> = Vec::new();
        let mut add = |s: usize, e: usize, name: Option<String>| {
            if e > s && !found.iter().any(|f| s < f.end && f.start < e) && !line[s..e].starts_with(SEALED) {
                found.push(Spot { start: at + s, end: at + e, line: n + 1, name });
            }
        };
        let trimmed = line.trim_start();
        let comment = trimmed.starts_with('#') || trimmed.starts_with("//") || trimmed.starts_with(';');
        // netrc: the word after password, passwd or account.
        if netrc {
            let toks: Vec<(usize, &str)> = {
                let mut v = Vec::new();
                let mut s = None;
                for (i, c) in line.char_indices() {
                    match (c.is_whitespace(), s) {
                        (false, None) => s = Some(i),
                        (true, Some(st)) => {
                            v.push((st, &line[st..i]));
                            s = None;
                        }
                        _ => {}
                    }
                }
                if let Some(st) = s {
                    v.push((st, &line[st..]));
                }
                v
            };
            for w in toks.windows(2) {
                if matches!(w[0].1, "password" | "passwd") {
                    add(w[1].0, w[1].0 + w[1].1.len(), Some(w[0].1.to_string()));
                }
            }
        }
        // A setting named as a secret.
        if !comment
            && let Some((key, vs, _)) = key_value(line)
            && let Some((s, e)) = value_span(line, vs)
        {
            let v = &line[s..e];
            let plain_key = key.trim_start_matches("export ").rsplit('.').next().unwrap_or(key);
            if (secret_name(plain_key) || secret_name(key)) && value_is_secret(v) {
                add(s, e, Some(key.to_string()));
            } else if looks_random(v) {
                add(s, e, Some(key.to_string()));
            }
        }
        // Tokens of a well-known shape, anywhere: in comments and scripts too.
        let b = line.as_bytes();
        for (p, min) in PREFIXES {
            let mut from = 0;
            while let Some(i) = line[from..].find(p).map(|i| i + from) {
                from = i + p.len();
                if i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_') {
                    continue;
                }
                let mut e = i + p.len();
                while e < b.len() && token_char(b[e]) {
                    e += 1;
                }
                // (Without the dots and slashes it may end with: a sentence's full stop.)
                while e > i && matches!(b[e - 1], b'.' | b'/' | b'=') && !line[i..e].ends_with("==") {
                    e -= 1;
                }
                let rest = &line[i + p.len()..e];
                if rest.len() >= *min && rest.bytes().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase()) {
                    add(i, e, None);
                }
            }
        }
        // A password in an address: scheme://user:password@host.
        let mut from = 0;
        while let Some(i) = line[from..].find("://").map(|i| i + from) {
            from = i + 3;
            let rest = &line[from..];
            let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '>' | ')')).unwrap_or(rest.len());
            let auth = &rest[..end];
            if let Some(at_sign) = auth.rfind('@')
                && let Some(colon) = auth[..at_sign].find(':')
                && at_sign > colon + 1
                && !auth[colon + 1..at_sign].starts_with('$')
            {
                add(from + colon + 1, from + at_sign, Some("password in an address".into()));
            }
        }
        // Quoted values that look random, wherever they are.
        if !comment {
            let mut k = 0;
            while k < b.len() {
                if b[k] == b'"' || b[k] == b'\'' {
                    let q = b[k];
                    if let Some(len) = line[k + 1..].find(q as char) {
                        let v = &line[k + 1..k + 1 + len];
                        if looks_random(v) {
                            add(k + 1, k + 1 + len, None);
                        }
                        k += len + 2;
                        continue;
                    }
                }
                k += 1;
            }
        }
        found.sort_by_key(|f| f.start);
        out.extend(found);
    }
    // A block that never ended: to the end of the file.
    if let Some((start, first)) = in_key
        && text.len() > start
    {
        out.push(Spot { start, end: text.len(), line: first, name: Some("private key".into()) });
    }
    out
}

/// Each sealed value in `text`: its span and the sealed text.
fn sealed_spans(text: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find(SEALED).map(|i| i + from) {
        let s = i + SEALED.len();
        let e = s + text[s..].find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))).unwrap_or(text.len() - s);
        out.push((i, e, &text[s..e]));
        from = e.max(i + 1);
    }
    out
}

/// What each secret in an earlier sealed copy opens to, so a file whose secrets didn't
/// change seals the same (git sees no change).
pub fn reuse_from(sealed: &str, keys: &crate::secrets::Keys) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (_, _, s) in sealed_spans(sealed) {
        if let Ok(plain) = keys.decrypt_text(s) {
            out.insert(plain, s.to_string());
        }
    }
    out
}

/// The file's text for git: each secret sealed for `recipients`. Checked after: anything
/// still found refuses the whole file. Returns where its secrets were.
pub fn seal(rel: &str, text: &str, recipients: &[(String, String)], reuse: &BTreeMap<String, String>) -> Result<(String, Vec<Spot>)> {
    let spots = find(rel, text);
    if spots.is_empty() {
        return Ok((text.to_string(), spots));
    }
    ensure!(!recipients.is_empty(), "nobody to seal its secrets for");
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for s in &spots {
        out.push_str(&text[last..s.start]);
        let plain = &text[s.start..s.end];
        let sealed = match reuse.get(plain) {
            Some(c) => c.clone(),
            None => crate::secrets::seal_bytes(plain.as_bytes(), recipients)?,
        };
        out.push_str(SEALED);
        out.push_str(&sealed);
        last = s.end;
    }
    out.push_str(&text[last..]);
    let left = find(rel, &out);
    if !left.is_empty() {
        bail!("{rel}: a secret is still in it after sealing ({}); it isn't sent", left.iter().map(Spot::said).collect::<Vec<_>>().join("; "));
    }
    Ok((out, spots))
}

/// The file's text as it was: each sealed value opened. Err names the first that can't be.
pub fn open(rel: &str, text: &str, keys: &crate::secrets::Keys) -> Result<String> {
    let spans = sealed_spans(text);
    if spans.is_empty() {
        return Ok(text.to_string());
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (s, e, sealed) in spans {
        out.push_str(&text[last..s]);
        let line = text[..s].matches('\n').count() + 1;
        out.push_str(&keys.decrypt_text(sealed).with_context(|| format!("{rel}, line {line}: can't open its secret"))?);
        last = e;
    }
    out.push_str(&text[last..]);
    Ok(out)
}

/// Whether `text` has sealed values in it.
pub fn has_sealed(text: &str) -> bool {
    text.contains(SEALED)
}

/// A file's bytes for git: text sealed; anything else refused when a secret's shape is in it.
pub fn seal_bytes(rel: &str, bytes: &[u8], recipients: &[(String, String)], reuse: &BTreeMap<String, String>) -> Result<(Vec<u8>, Vec<Spot>)> {
    match std::str::from_utf8(bytes) {
        Ok(text) => seal(rel, text, recipients, reuse).map(|(t, s)| (t.into_bytes(), s)),
        Err(_) => {
            let lossy = String::from_utf8_lossy(bytes);
            ensure!(!lossy.contains("PRIVATE KEY-----") && find(rel, &lossy).is_empty(), "{rel} isn't text and has what looks like a secret in it, so it isn't sent");
            Ok((bytes.to_vec(), Vec::new()))
        }
    }
}

// ---------- git: sealed going in, opened coming out ----------

/// The filter's name in a repo's git config and attributes.
const FILTER: &str = "nami-secrets";

/// Whether `rel` (a path in a repo) is in a home/ or etc/ folder, whose files the filter seals.
pub fn in_dotfiles(rel: &str) -> bool {
    rel.split('/').rev().skip(1).any(|p| p == crate::dotfiles::HOME || p == crate::dotfiles::ETC)
}

/// `nami secret clean <path>`, as git runs it on each home/ file it takes in: the file from
/// stdin, sealed, to stdout. Fails (and git takes nothing) when it can't seal.
pub fn git_clean(path: &str, input: &[u8]) -> Result<Vec<u8>> {
    if !in_dotfiles(path) {
        return Ok(input.to_vec());
    }
    let here = std::env::current_dir()?;
    let (keys, _) = crate::secrets::Keys::without_asking();
    // What git has of it now: secrets that didn't change seal the same.
    let before = std::process::Command::new("git").args(["cat-file", "blob", &format!(":{path}")]).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let reuse = reuse_from(&before, &keys);
    let text = String::from_utf8_lossy(input);
    if find(path, &text).is_empty() && std::str::from_utf8(input).is_ok() {
        return Ok(input.to_vec());
    }
    let recipients = crate::secrets::recipients_for_sealing(&here.join(path))?;
    let (out, spots) = seal_bytes(path, input, &recipients, &reuse)?;
    if !spots.is_empty() && reuse.len() < spots.len() {
        eprintln!("nami: {path}: {} sealed before git takes it ({}); your file keeps it", if spots.len() == 1 { "a secret is" } else { "secrets are" }, spots.iter().map(Spot::said).collect::<Vec<_>>().join("; "));
    }
    Ok(out)
}

/// `nami secret smudge <path>`: a file git writes out, its sealed values opened. One that
/// can't be opened stays sealed, said once.
pub fn git_smudge(path: &str, input: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(input) else { return input.to_vec() };
    if !has_sealed(text) {
        return input.to_vec();
    }
    let (keys, _) = crate::secrets::Keys::without_asking();
    match open(path, text, &keys) {
        Ok(t) => t.into_bytes(),
        Err(e) => {
            eprintln!("nami: {e:#}; it stays sealed ({})", crate::secrets::access_hint());
            input.to_vec()
        }
    }
}

/// The repo `dir` is in: its top folder and its .git folder.
fn git_dirs(dir: &Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut d = dir.canonicalize().ok()?;
    // A repo of your whole home is yours: only a folder in it is nami's to set up.
    let home = std::env::var_os("HOME").and_then(|h| std::path::PathBuf::from(h).canonicalize().ok());
    loop {
        if home.as_deref() == Some(d.as_path()) {
            return None;
        }
        let g = d.join(".git");
        if g.is_dir() {
            return Some((d.clone(), g));
        }
        if !d.pop() {
            return None;
        }
    }
}

/// Who the secrets of a git repo's dotfiles are sealed for, made before git first needs it
/// (your key, in the repo's .nami-recipients), so it's committed with them.
pub fn recipients_ready(dir: &Path) -> Result<()> {
    if let Some((top, _)) = git_dirs(dir) {
        crate::secrets::recipients_for(&top)?;
    }
    Ok(())
}

/// In the git repo `dir` is in (if any), git seals home/ and etc/ files' secrets as it takes
/// them in and opens them as it writes them out: the filter in .git/config, the folders it's
/// for in .git/info/attributes (nothing committed), and a pre-commit check that refuses a
/// secret that got past it. Said once, when it's set up.
pub fn guard_repo(dir: &Path) -> Result<bool> {
    let Some((top, git)) = git_dirs(dir) else { return Ok(false) };
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "nami".into());
    let nami = format!("\"$(command -v nami || echo '{}')\"", exe.replace('\'', ""));
    let config = std::fs::read_to_string(git.join("config")).unwrap_or_default();
    let mut changed = false;
    if !config.contains(&format!("[filter \"{FILTER}\"]")) {
        let run = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&top).args(args).output();
        for (k, v) in [("clean", format!("{nami} secret clean -- %f")), ("smudge", format!("{nami} secret smudge -- %f")), ("required", "true".to_string())] {
            let o = run(&["config", &format!("filter.{FILTER}.{k}"), &v]).context("running git")?;
            ensure!(o.status.success(), "git config: {}", String::from_utf8_lossy(&o.stderr).trim());
        }
        changed = true;
    }
    let attrs = git.join("info/attributes");
    let have = std::fs::read_to_string(&attrs).unwrap_or_default();
    let lines = [format!("**/{}/** filter={FILTER}", crate::dotfiles::HOME), format!("**/{}/** filter={FILTER}", crate::dotfiles::ETC)];
    let missing: Vec<&String> = lines.iter().filter(|l| !have.lines().any(|h| h == l.as_str())).collect();
    if !missing.is_empty() {
        std::fs::create_dir_all(attrs.parent().unwrap())?;
        let mut text = have.clone();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        if !text.contains("# nami:") {
            text.push_str("# nami: secrets in home/ and etc/ files are sealed before git takes them in\n");
        }
        for l in missing {
            text.push_str(l);
            text.push('\n');
        }
        std::fs::write(&attrs, text)?;
        changed = true;
    }
    // The check before each commit, when the repo has no hook of its own.
    let hook = git.join("hooks/pre-commit");
    if !hook.exists() {
        std::fs::create_dir_all(hook.parent().unwrap())?;
        std::fs::write(&hook, format!("#!/bin/sh\n# Refuses commits with secrets that aren't sealed (`nami secret hook`).\nnami={}\nexec \"$nami\" secret check --staged\n", nami.trim_matches('"').replace("\"$(", "$(").replace(")\"", ")")))?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))?;
        changed = true;
    }
    Ok(changed)
}

#[cfg(test)]
#[allow(deprecated)] // age's x25519 keys
mod tests {
    use super::*;

    fn spots(rel: &str, text: &str) -> Vec<String> {
        find(rel, text).iter().map(|s| text[s.start..s.end].to_string()).collect()
    }

    #[test]
    fn names_that_say_secret() {
        for k in ["password", "api_key", "apiKey", "client-secret", "oauth_token", "GITHUB_TOKEN", "github.token", "_authToken", "auth", "secret", "aws_secret_access_key", "signingkey", "PASSWORD"] {
            assert!(secret_name(k), "{k}");
        }
        for k in ["password-store", "token_file", "credential.helper", "max_tokens", "username", "user", "theme", "tokenizer", "font_size", "passwordFile", "secret_name", "auth_method", "tokens", "editor.tabSize", "keyboard"] {
            assert!(!secret_name(k), "{k}");
        }
    }

    #[test]
    fn secrets_in_each_format() {
        assert_eq!(spots(".config/gh/hosts.yml", "github.com:\n    oauth_token: gh\x6f_16C7e42F292c6912E7710c838347Ae178B4a\n    user: ada\n"), ["gh\x6f_16C7e42F292c6912E7710c838347Ae178B4a"]);
        assert_eq!(spots("x.json", "{\n  \"api_key\": \"abc123secret\",\n  \"theme\": \"dark\",\n  \"max_tokens\": 4096\n}\n"), ["abc123secret"]);
        assert_eq!(spots("x.toml", "[server]\npassword = \"hunter2!\"\nport = 22\n"), ["hunter2!"]);
        assert_eq!(spots(".npmrc", "//registry.npmjs.org/:_authToken=npm_abcdefghijklmnopqrstuvwxyz0123456789AB\n"), ["npm_abcdefghijklmnopqrstuvwxyz0123456789AB"]);
        assert_eq!(spots(".zshrc", "export OPENAI_API_KEY=\"sk-proj-abcDEF123456789012345678901234\"\nalias ll='ls -l'\n"), ["sk-proj-abcDEF123456789012345678901234"]);
        assert_eq!(spots(".config/fish/config.fish", "set -gx ANTHROPIC_API_KEY s\x6b-ant-api03-abcdefghijklmnopqrstuvwxyz012345\n"), ["s\x6b-ant-api03-abcdefghijklmnopqrstuvwxyz012345"]);
        assert_eq!(spots(".netrc", "machine example.com login ada password s3cr3t-pw\n"), ["s3cr3t-pw"]);
        assert_eq!(spots(".gitconfig", "[url \"https://ada:hunter22@git.example.com/\"]\n\tinsteadOf = https://git.example.com/\n"), ["hunter22"]);
        assert_eq!(spots(".config/slack", "token = xox\x62-123456789012-abcdefABCDEF\n"), ["xox\x62-123456789012-abcdefABCDEF"]);
        assert_eq!(spots(".aws/credentials", "[default]\naws_access_key_id = AK\x49AIOSFODNN7EXAMPLE\naws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\n"), ["AK\x49AIOSFODNN7EXAMPLE", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"]);
        // A random-looking value under a name that says nothing.
        assert_eq!(spots("x.yaml", "webhook: \"Zx8Kq2LmN4pR7tV9wY3aB6cD1eF5gH0j\"\n"), ["Zx8Kq2LmN4pR7tV9wY3aB6cD1eF5gH0j"]);
        // A private key's block.
        let pem = "-----BEGIN\x20OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\nQyNTUxOQAAACD\n-----END OPENSSH PRIVATE KEY-----\n";
        assert_eq!(spots(".ssh/id", pem), ["b3BlbnNzaC1rZXktdjEAAAAA\nQyNTUxOQAAACD"]);
    }

    #[test]
    fn what_isnt_a_secret() {
        for (rel, text) in [
            (".gitconfig", "[user]\n\tname = Ada Lovelace\n\temail = ada@example.org\n[credential]\n\thelper = store\n[core]\n\teditor = nvim\n"),
            ("settings.json", "{\n  \"editor.fontSize\": 14,\n  \"password-store\": \"gnome-libsecret\",\n  \"max_tokens\": 4096,\n  \"commit\": \"3f786850e387550fdab836ed7e6dc881de23001b\"\n}\n"),
            (".zshrc", "export GITHUB_TOKEN=$(gh auth token)\nexport PATH=\"$HOME/bin:$PATH\"\n# sk-learn is a library\nexport NPM_TOKEN=\"${NPM_TOKEN}\"\n"),
            ("x.toml", "password = \"\"\ntoken = true\nauth_method = \"oauth\"\nsecret = \"~/.config/x/secret\"\n"),
            ("x.yaml", "uuid: 123e4567-e89b-12d3-a456-426614174000\nstore: /nix/store/0c7cf0cjfzz8sbpbm7gv5z8wd4d1rkrh-hello-2.12\n"),
            ("x.env", "TOKEN=nami-sealed:YWdlLWVuY3J5cHRpb24ub3JnL3Yx\n"),
            (".bashrc", "alias gs='git status'\nPS1='\\u@\\h \\w$ '\n"),
        ] {
            assert!(find(rel, text).is_empty(), "{rel}: {:?}", spots(rel, text));
        }
    }

    #[test]
    fn sealed_and_opened_again() {
        let id = age::x25519::Identity::generate();
        let recipients = vec![("me".to_string(), id.to_public().to_string())];
        let keys = crate::secrets::Keys::of(id);
        let text = "github.com:\n    oauth_token: gh\x6f_16C7e42F292c6912E7710c838347Ae178B4a\n    user: ada\nother:\n    password: \"hunter2!\"\n";
        let (sealed, found) = seal(".config/gh/hosts.yml", text, &recipients, &BTreeMap::new()).unwrap();
        assert_eq!(found.len(), 2);
        assert!(!sealed.contains("gho_16C7") && !sealed.contains("hunter2"), "{sealed}");
        assert!(sealed.contains("    oauth_token: nami-sealed:YWdl") && sealed.contains("    user: ada\n") && sealed.contains("password: \"nami-sealed:"), "{sealed}");
        assert!(find(".config/gh/hosts.yml", &sealed).is_empty());
        assert_eq!(open(".config/gh/hosts.yml", &sealed, &keys).unwrap(), text);
        // The same secrets seal the same, from the copy git has.
        let reuse = reuse_from(&sealed, &keys);
        assert_eq!(seal(".config/gh/hosts.yml", text, &recipients, &reuse).unwrap().0, sealed);
        // Without the key: it says so, nothing opened.
        let other = crate::secrets::Keys::of(age::x25519::Identity::generate());
        assert!(open(".config/gh/hosts.yml", &sealed, &other).unwrap_err().to_string().contains("line 2"));
        // A private key, whole.
        let pem = "-----BEGIN\x20PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\nBKcwggSjAgEAAoIBAQC7\n-----END PRIVATE KEY-----\n";
        let (s, _) = seal("key.pem", pem, &recipients, &BTreeMap::new()).unwrap();
        assert!(!s.contains("MIIEvQ") && s.starts_with("-----BEGIN\x20PRIVATE KEY-----\nnami-sealed:") && s.ends_with("-----END PRIVATE KEY-----\n"), "{s}");
        assert_eq!(open("key.pem", &s, &keys).unwrap(), pem);
        // A file that isn't text, with a token's shape in it: refused.
        let mut bin = vec![0u8, 159, 146, 150];
        bin.extend_from_slice(b"gh\x70_abcdefghijklmnopqrstuvwxyz0123456789");
        assert!(seal_bytes("x.bin", &bin, &recipients, &BTreeMap::new()).is_err());
        assert!(seal_bytes("x.bin", &[0u8, 159, 146, 150], &recipients, &BTreeMap::new()).is_ok());
    }

    #[test]
    fn only_dotfiles_folders() {
        assert!(in_dotfiles("home/.gitconfig") && in_dotfiles("shared/home/.config/gh/hosts.yml") && in_dotfiles("laptop/etc/ssh/x"));
        assert!(!in_dotfiles("home") && !in_dotfiles("laptop/user.nami") && !in_dotfiles("homework/x"));
    }
}
