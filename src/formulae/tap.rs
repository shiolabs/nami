//! Formulae from a Homebrew tap: `formula:owner/tap/name` is `Formula/name.rb` (or
//! `Formula/<letter>/name.rb`, `HomebrewFormula/name.rb`, `name.rb`) in GitHub's
//! `owner/homebrew-tap`, at a commit nami pins in nami.lock.
//!
//! A formula is Ruby, and nami never runs it. It reads the lines that say what to pour, as data:
//! `desc`, `homepage`, `url` and `version`, `revision`, `license`, `keg_only`, `depends_on`, and
//! the `bottle do … end` block (`root_url`, `rebuild`, each `sha256`). `def … end`, `test do`,
//! `livecheck do`, `head do` and `service do` blocks are skipped unread; of `on_macos do`,
//! `if OS.linux?` and the like, the lines for this computer are read as the rest
//! (casks/brewfile.rs). One without a bottle for this computer is made from its download when
//! its `install` only puts files in place (made.rs), else refused (nami doesn't compile
//! formulae), as is one with a `post_install`. What's read becomes the JSON Homebrew's API has, so it's checked
//! and poured as any formula is.

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Map, Value};

use crate::casks::tap::Tap;

/// The tap's file of a formula, at a commit.
pub fn fetch(tap: &Tap, commit: &str) -> Result<String> {
    let n = &tap.token;
    let first = &n[..1];
    crate::casks::tap::fetch_one_of(tap, commit, &[format!("Formula/{n}.rb"), format!("Formula/{first}/{n}.rb"), format!("HomebrewFormula/{n}.rb"), format!("{n}.rb")], "formula")
}

fn cant(what: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("nami reads only a formula's plain lines, and this one has {what}")
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Str(String),
    Sym(String),
    Key(String),
    Num(u64),
    Word(String),
    Arrow,
    Comma,
    Open,
    Close,
}

/// One line's words after its first: strings (with `#{version}` filled in), symbols, `key:`,
/// numbers, `=>`, lists.
fn lex(line: &str, version: Option<&str>) -> Result<Vec<Tok>> {
    let c: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < c.len() {
        match c[i] {
            ' ' | '\t' => i += 1,
            '#' => break,
            ',' => {
                out.push(Tok::Comma);
                i += 1;
            }
            '[' => {
                out.push(Tok::Open);
                i += 1;
            }
            ']' => {
                out.push(Tok::Close);
                i += 1;
            }
            '=' if c.get(i + 1) == Some(&'>') => {
                out.push(Tok::Arrow);
                i += 2;
            }
            q @ ('"' | '\'') => {
                let mut s = String::new();
                i += 1;
                loop {
                    let Some(&ch) = c.get(i) else { bail!(cant("a string that doesn't end on its line")) };
                    match ch {
                        ch if ch == q => {
                            i += 1;
                            break;
                        }
                        '\\' => {
                            s.push(*c.get(i + 1).unwrap_or(&'\\'));
                            i += 2;
                        }
                        '#' if q == '"' && c.get(i + 1) == Some(&'{') => {
                            let end = c[i..].iter().position(|&x| x == '}').map(|p| p + i).ok_or_else(|| cant("a `#{` without its `}`"))?;
                            let inner: String = c[i + 2..end].iter().collect();
                            match (inner.trim(), version) {
                                ("version", Some(v)) => s.push_str(v),
                                ("version", None) => bail!(cant("`#{version}` before its version is known")),
                                (other, _) => bail!(cant(format_args!("`#{{{other}}}` in a string, where nami reads only `#{{version}}`"))),
                            }
                            i = end + 1;
                        }
                        ch => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                out.push(Tok::Str(s));
            }
            ':' if c.get(i + 1).is_some_and(|x| x.is_ascii_alphabetic() || *x == '_') => {
                let w: String = c[i + 1..].iter().take_while(|x| x.is_ascii_alphanumeric() || **x == '_').collect();
                i += 1 + w.len();
                out.push(Tok::Sym(w));
            }
            d if d.is_ascii_digit() => {
                let w: String = c[i..].iter().take_while(|x| x.is_ascii_digit()).collect();
                i += w.len();
                out.push(Tok::Num(w.parse().map_err(|_| cant("a number nami can't read"))?));
            }
            a if a.is_ascii_alphabetic() || a == '_' => {
                let w: String = c[i..].iter().take_while(|x| x.is_ascii_alphanumeric() || **x == '_').collect();
                i += w.len();
                if c.get(i) == Some(&':') && c.get(i + 1) != Some(&':') {
                    i += 1;
                    out.push(Tok::Key(w));
                } else {
                    out.push(Tok::Word(w));
                }
            }
            other => bail!(cant(format_args!("a `{other}`"))),
        }
    }
    Ok(out)
}

fn one_str(toks: &[Tok], word: &str) -> Result<String> {
    match toks.first() {
        Some(Tok::Str(s)) => Ok(s.clone()),
        _ => bail!(cant(format_args!("a `{word}` that isn't a string"))),
    }
}

/// Blocks skipped to their `end` at their own indent: nothing in them is read.
fn skipped(t: &str) -> bool {
    t.starts_with("def ")
        || matches!(t, "test do" | "livecheck do" | "head do" | "service do" | "stable do" | "resource do" | "define_method(:install) do")
        || t.starts_with("resource ") && t.ends_with(" do")
        || (t.starts_with("patch") || t.starts_with("fails_with")) && t.ends_with(" do")
}

/// The lines read outside the bottle block; the rest are left aside unread, or refused.
const READ: &[&str] = &["desc", "homepage", "license", "url", "sha256", "version", "revision", "keg_only", "depends_on", "disable!"];
const LEFT_ASIDE: &[&str] = &["uses_from_macos", "conflicts_with", "deprecate!", "link_overwrite", "pour_bottle?", "mirror", "head", "option", "skip_clean", "fails_with", "compatibility_version", "no_autobump!", "deny_network_access!", "allow_network_access!", "version_scheme", "deprecated_option", "plist_options", "needs", "pypi_packages", "include"];

/// The version in a source's address, as Homebrew reads one: `foo-1.2.3.tar.gz`, `v1.2.3.zip`,
/// `/tags/v1.2.3.tar.gz`. None when there isn't one plainly there.
pub fn version_from_url(url: &str) -> Option<String> {
    let last = url.split(['?', '#']).next()?.trim_end_matches('/').rsplit('/').next()?;
    let mut stem = last;
    for ext in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz", ".txz", ".zip", ".tar", ".gz", ".xz", ".bz2", ".dmg", ".pkg"] {
        if let Some(s) = stem.strip_suffix(ext) {
            stem = s;
            break;
        }
    }
    // The last run of digits and dots with a dot in it (and a letter or two after, as 1.2.3a).
    let b = stem.as_bytes();
    let mut best: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'v') {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || (b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit))) {
                i += 1;
            }
            let mut end = i;
            while end < b.len() && end - i < 2 && b[end].is_ascii_lowercase() && b.get(end + 1).is_none_or(|c| !c.is_ascii_alphanumeric()) {
                end += 1;
            }
            if stem[start..i].contains('.') {
                best = Some((start, end));
            }
            i = end.max(start + 1);
        } else {
            i += 1;
        }
    }
    best.map(|(s, e)| stem[s..e].to_string())
}

/// A `url`, `license` or `depends_on` that goes on over lines (each but its last ends in a
/// comma) as one.
fn whole_lines(text: &str) -> String {
    let (mut out, mut open) = (String::with_capacity(text.len()), false);
    for l in text.lines() {
        if open {
            out.push(' ');
            out.push_str(l.trim());
        } else {
            out.push('\n');
            out.push_str(l);
        }
        let first = l.trim_start().split([' ', '(']).next().unwrap_or_default();
        open = l.trim_end().ends_with(',') && (open || READ.contains(&first) || LEFT_ASIDE.contains(&first));
    }
    out.push('\n');
    out
}

/// A tap's formula file, read into the JSON Homebrew's API would have of it (its bottles' URLs
/// made as Homebrew makes them from `root_url`).
pub fn read(text: &str, tap: &Tap, here: &crate::casks::Platform) -> Result<Value> {
    ensure!(!text.contains('\0') && text.len() <= 256 << 10, cant("more than a formula file has"));
    // The lines for this computer alone, whatever `on_linux do` or `if OS.mac?` they were in.
    let mine = whole_lines(&crate::casks::brewfile::for_here(text, here));
    let text = mine.as_str();
    let name = &tap.token;
    let mut o = Map::new();
    // For one without a bottle: its download's sha256, what its `install` says, and whether
    // it's one nami can make of the download alone (made.rs).
    let (mut sha256, mut install, mut in_install, mut plain) = (None::<String>, Vec::<&str>::new(), false, true);
    let (mut url, mut version, mut root_url, mut rebuild, mut revision) = (None::<String>, None::<String>, None::<String>, 0u64, 0u64);
    let mut shas: Vec<(String, String, String)> = Vec::new();
    let (mut deps, mut reqs) = (Vec::<String>::new(), Vec::<Value>::new());
    let mut class_seen = false;
    let mut skip_to: Option<usize> = None;
    let mut in_bottle: Option<usize> = None;
    let mut heredoc: Option<String> = None;
    let mut keg_only = false;
    for raw in text.lines() {
        let indent = raw.len() - raw.trim_start().len();
        let t = raw.trim();
        if let Some(end) = &heredoc {
            if t == end {
                heredoc = None;
            }
            continue;
        }
        if let Some(at) = skip_to {
            if indent == at && t == "end" {
                (skip_to, in_install) = (None, false);
            } else if in_install {
                install.push(raw);
            }
            continue;
        }
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(h) = t.split("<<~").nth(1).or_else(|| t.split("<<-").nth(1)) {
            heredoc = Some(h.trim().trim_matches(|c| c == '"' || c == '\'').split_whitespace().next().unwrap_or_default().to_string());
        }
        if !class_seen && t.starts_with("require ") {
            continue; // Homebrew's own code, for formulae from before it loaded all of it
        }
        if !class_seen {
            ensure!(t.starts_with("class ") && t.split('#').next().unwrap_or_default().trim_end().ends_with("< Formula"), "a formula file starts `class <Name> < Formula` (after its comments)");
            class_seen = true;
            continue;
        }
        if t == "end" && indent == 0 {
            break;
        }
        if t.starts_with("def post_install") {
            o.insert("post_install_defined".into(), json!(true));
        }
        if skipped(t) {
            in_install = t == "def install" || t == "define_method(:install) do";
            plain &= !(t.starts_with("resource") || t.starts_with("patch"));
            if in_install {
                install.clear();
            }
            skip_to = Some(indent);
            continue;
        }
        if t == "bottle do" {
            in_bottle = Some(indent);
            continue;
        }
        if t == "end" {
            if in_bottle == Some(indent) {
                in_bottle = None;
            }
            continue;
        }
        let (word, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
        if word == "patch" {
            plain = false; // (`patch :DATA`, at the end of the file)
            continue;
        }
        if t.ends_with(" do") || t.ends_with('{') {
            if word.starts_with("on_") {
                bail!(cant(format_args!("`{word}`, which picks what to read by the Mac it's on")));
            }
            bail!(cant(format_args!("a `{word} … do` block")));
        }
        if in_bottle.is_none() && LEFT_ASIDE.contains(&word) {
            continue;
        }
        if in_bottle.is_none() && !READ.contains(&word) {
            bail!(cant(format_args!("`{word}`")));
        }
        let toks = lex(rest, version.as_deref())?;
        if in_bottle.is_some() {
            match word {
                "root_url" => root_url = Some(one_str(&toks, word)?),
                "rebuild" => rebuild = match toks.first() { Some(Tok::Num(n)) => *n, _ => bail!(cant("a `rebuild` that isn't a number")) },
                "sha256" => {
                    let mut cellar = None;
                    let mut i = 0;
                    while i < toks.len() {
                        match (&toks[i], toks.get(i + 1)) {
                            (Tok::Key(k), Some(Tok::Sym(s))) if k == "cellar" => cellar = Some(format!(":{s}")),
                            (Tok::Key(k), Some(Tok::Str(s))) if k == "cellar" => cellar = Some(s.clone()),
                            // (As it was written before: `sha256 "…" => :catalina`.)
                            (Tok::Str(sha), Some(Tok::Arrow)) if matches!(toks.get(i + 2), Some(Tok::Sym(_))) => {
                                let Some(Tok::Sym(tag)) = toks.get(i + 2) else { unreachable!() };
                                shas.push((tag.clone(), sha.clone(), String::new()));
                                i += 1;
                            }
                            (Tok::Key(tag), Some(Tok::Str(sha))) => shas.push((tag.clone(), sha.clone(), String::new())),
                            _ => bail!(cant("a bottle's `sha256` line nami can't read")),
                        }
                        i += 2;
                        if toks.get(i) == Some(&Tok::Comma) {
                            i += 1;
                        }
                    }
                    // Without `cellar:`, the bottle is for this processor's own Cellar.
                    let cellar = cellar.unwrap_or_else(|| format!("{}/Cellar", super::bottle::default_prefix(here)));
                    for s in shas.iter_mut().filter(|s| s.2.is_empty()) {
                        s.2 = cellar.clone();
                    }
                }
                "cellar" | "prefix" | "manifest_sha256" => {}
                w => bail!(cant(format_args!("`{w}` in its bottle block"))),
            }
            continue;
        }
        match word {
            "desc" | "homepage" => drop(o.insert(word.into(), json!(one_str(&toks, word)?))),
            "license" => {
                if let Some(Tok::Str(s)) = toks.first() {
                    o.insert("license".into(), json!(s));
                }
            }
            "url" => {
                // (`using:`, `tag:`: fetched some other way, as with git.)
                plain &= matches!(toks.as_slice(), [_] | [_, Tok::Comma, Tok::Key(_), Tok::Str(_)]) && !toks.iter().any(|t| matches!(t, Tok::Key(k) if k != "verified"));
                url = Some(one_str(&toks, word)?);
            }
            "sha256" => sha256 = Some(one_str(&toks, word)?),
            "version" => version = Some(one_str(&toks, word)?),
            "revision" => revision = match toks.first() { Some(Tok::Num(n)) => *n, _ => bail!(cant("a `revision` that isn't a number")) },
            "keg_only" => keg_only = true,
            "depends_on" => match toks.as_slice() {
                [Tok::Str(d)] => deps.push(d.clone()),
                [Tok::Str(d), Tok::Arrow, Tok::Sym(s)] if s == "recommended" || s == "no_linkage" => deps.push(d.clone()),
                [Tok::Str(_), Tok::Arrow, Tok::Sym(s)] if ["build", "test", "optional"].contains(&s.as_str()) => {}
                [Tok::Str(_), Tok::Arrow, Tok::Open, ..] => {}
                [Tok::Sym(s)] if s == "macos" => reqs.push(json!({"name": "macos", "version": null, "contexts": []})),
                [Tok::Sym(s)] | [Tok::Sym(s), Tok::Arrow, Tok::Sym(_)] | [Tok::Key(s), Tok::Sym(_)] if s == "linux" => reqs.push(json!({"name": "linux", "version": null, "contexts": []})),
                [Tok::Sym(s), Tok::Arrow, Tok::Sym(v)] if s == "macos" => reqs.push(json!({"name": "macos", "version": v, "contexts": []})),
                // What it's built with on a Mac.
                [Tok::Key(k), Tok::Open, rest @ ..] if k == "xcode" && rest.iter().any(|t| *t == Tok::Sym("build".into())) => {}
                [Tok::Key(k), ..] | [Tok::Sym(k), Tok::Arrow, ..] if k == "xcode" && here.linux => {}
                [Tok::Sym(s)] if s == "xcode" => reqs.push(json!({"name": "xcode", "version": null, "contexts": []})),
                [Tok::Sym(s), Tok::Arrow, Tok::Sym(c)] if s == "xcode" && c == "build" => {}
                [Tok::Key(k), Tok::Sym(v), ..] if k == "macos" => reqs.push(json!({"name": "macos", "version": v, "contexts": []})),
                [Tok::Key(k), Tok::Sym(v)] if k == "arch" => reqs.push(json!({"name": "arch", "version": if v == "x86_64" { "x86_64" } else { "arm64" }, "contexts": []})),
                _ => bail!(cant("a `depends_on` nami can't read")),
            },
            "disable!" => drop(o.insert("disabled".into(), json!(true))),
            w => bail!(cant(format_args!("`{w}`"))),
        }
    }
    ensure!(class_seen, "a formula file starts `class <Name> < Formula`");
    let version = match (version, &url) {
        (Some(v), _) => v,
        (None, Some(u)) => version_from_url(u).with_context(|| format!("nami can't tell {name}'s version from its url ({u}), and it has no `version` line"))?,
        (None, None) => bail!("{name} has no `url` or `version`"),
    };
    ensure!(!version.is_empty() && version.len() <= 128 && !version.contains(['/', ' ']), "{name}'s version {version:?} isn't one nami uses");
    let pkg_version = if revision > 0 { format!("{version}_{revision}") } else { version.clone() };
    let mut files = Map::new();
    if let Some(root) = &root_url {
        ensure!(root.starts_with("https://"), "{name}'s bottles aren't served over https ({root})");
        for (tag, sha, cellar) in &shas {
            ensure!(crate::keep::is_sha256(sha), "{name}'s bottle for {tag} has a sha256 that isn't one");
            let url = if root.starts_with("https://ghcr.io/v2/") {
                format!("{}/{}/blobs/sha256:{sha}", root.trim_end_matches('/'), name.replace('@', "/").replace('+', "x"))
            } else {
                let rb = if rebuild > 0 { format!(".{rebuild}") } else { String::new() };
                format!("{}/{}-{pkg_version}.{tag}.bottle{rb}.tar.gz", root.trim_end_matches('/'), name.replace('@', "%40").replace('+', "%2B"))
            };
            files.insert(tag.clone(), json!({"cellar": cellar, "url": url, "sha256": sha}));
        }
    }
    if let (Some(u), Some(sha), true) = (&url, sha256.filter(|s| crate::keep::is_sha256(s)), plain && !shas.iter().any(|(t, ..)| t == "all" || here.tags_down().contains(t)))
        && u.starts_with("https://")
        && let Some(puts) = super::made::read(&install, name, &version)
    {
        o.insert(super::made::KEY.into(), json!(super::made::Source { url: u.clone(), sha256: sha, puts }));
    }
    o.insert("name".into(), json!(name));
    o.insert("full_name".into(), json!(tap.address()));
    o.insert("tap".into(), json!(tap.name()));
    o.insert("versions".into(), json!({"stable": version}));
    o.insert("revision".into(), json!(revision));
    o.insert("bottle".into(), json!({"stable": {"rebuild": rebuild, "root_url": root_url, "files": files}}));
    // A tap's formula depends on core's formulae by their plain names, or on a tap's by its whole address.
    o.insert("dependencies".into(), json!(deps));
    o.insert("requirements".into(), json!(reqs));
    o.insert("keg_only".into(), json!(keg_only));
    Ok(Value::Object(o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::casks::Platform;

    const ARM: Platform = Platform { arm: true, macos: (15, 0), linux: false };

    fn tap() -> Tap {
        crate::casks::tap::parse("ada/tools/hello-cli").unwrap()
    }

    const PLAIN: &str = r##"# typed: false
# frozen_string_literal: true

class HelloCli < Formula
  desc "Says hello, in a Mac's menu bar"
  homepage "https://example.org/hello"
  url "https://example.org/hello/archive/refs/tags/v2.4.1.tar.gz"
  sha256 "802c689799ecec741f5bff1926c37f247fd6ad23524edfbccc9a0f817fd7238a"
  license "MIT"
  revision 1

  livecheck do
    url :stable
    strategy :github_latest
  end

  bottle do
    root_url "https://github.com/ada/homebrew-tools/releases/download/hello-cli-2.4.1_1"
    rebuild 2
    sha256 cellar: :any_skip_relocation, arm64_sequoia: "c3e16d16825d3530b20a6609a20ba191c9c8abc65e52b7559addddbf76c63885"
    sha256 cellar: :any,                 arm64_sonoma:  "b43fdbbf7e85765fc4413660e2293a44272415a3a0a1db182b659ce0a59e63de"
  end

  depends_on "pkgconf" => :build
  depends_on "oniguruma"
  depends_on macos: :ventura
  uses_from_macos "zlib"

  on_linux do
    depends_on "glibc"
  end

  def install
    system "make", "install", "PREFIX=#{prefix}"
    if OS.mac?
      bin.install "hello"
    end
  end

  def caveats
    <<~EOS
      end
    EOS
  end

  test do
    assert_match "hello", shell_output("#{bin}/hello")
  end
end
"##;

    #[test]
    fn a_taps_formula_is_read_as_homebrews_json() {
        let v = read(PLAIN, &tap(), &ARM).unwrap();
        let f = super::super::bottle::Formula::read(&v, &ARM).unwrap();
        assert_eq!((f.name.as_str(), f.full_name.as_str(), f.tap.as_str()), ("hello-cli", "ada/tools/hello-cli", "ada/tools"));
        assert_eq!((f.version.as_str(), f.pkg_version().as_str(), f.rebuild), ("2.4.1", "2.4.1_1", 2));
        assert_eq!(f.dependencies, ["oniguruma"]);
        assert_eq!(f.requirements.len(), 1);
        assert!(!f.post_install_ruby);
        let b = &f.bottles["arm64_sequoia"];
        assert_eq!(b.cellar, ":any_skip_relocation");
        assert_eq!(b.url, "https://github.com/ada/homebrew-tools/releases/download/hello-cli-2.4.1_1/hello-cli-2.4.1_1.arm64_sequoia.bottle.2.tar.gz");
        assert_eq!(f.bottles["arm64_sonoma"].cellar, ":any");
        assert_eq!(f.desc.as_deref(), Some("Says hello, in a Mac's menu bar"));
    }

    #[test]
    fn what_nami_cant_read_is_refused() {
        let with = |from: &str, to: &str| PLAIN.replace(from, to);
        assert!(read(&with("  revision 1\n", "  revision 1\n  def post_install\n    system \"x\"\n  end\n"), &tap(), &ARM).unwrap().get("post_install_defined").is_some());
        assert!(read(&with("  license \"MIT\"\n", "  license \"MIT\"\n  if MacOS.version >= :sonoma\n    revision 2\n  end\n"), &tap(), &ARM).unwrap_err().to_string().contains("`if`"));
        assert!(read(&with("v2.4.1.tar.gz", "v#{version.major}.tar.gz"), &tap(), &ARM).is_err());
        assert!(read("cask \"x\" do\nend\n", &tap(), &ARM).is_err());
        // A ghcr.io bottle is its blob, by its sha256.
        let ghcr = with("https://github.com/ada/homebrew-tools/releases/download/hello-cli-2.4.1_1", "https://ghcr.io/v2/ada/tools");
        let v = read(&ghcr, &tap(), &ARM).unwrap();
        assert_eq!(v["bottle"]["stable"]["files"]["arm64_sequoia"]["url"], "https://ghcr.io/v2/ada/tools/hello-cli/blobs/sha256:c3e16d16825d3530b20a6609a20ba191c9c8abc65e52b7559addddbf76c63885");
        // No bottles: read, then refused where it's planned (nami doesn't compile formulae).
        let none = PLAIN.split("  bottle do").next().unwrap().to_string() + "end\n";
        let v = read(&none, &tap(), &ARM).unwrap();
        let f = super::super::bottle::Formula::read(&v, &ARM).unwrap();
        assert!(super::super::bottle::bottle_for(&f, &ARM, "/opt/homebrew", false).unwrap_err().contains("doesn't compile formulae"));
    }

    /// Without a bottle: made from its download when its `install` only puts files in place,
    /// on the computer its lines are for.
    #[test]
    fn a_release_tools_formula_is_made_from_its_download() {
        let sha = "a".repeat(64);
        let text = format!("# typed: false\nclass Tool < Formula\n  desc \"A tool\"\n  version \"1.2.0\"\n\n  on_macos do\n    url \"https://e.org/mac.tar.gz\"\n    sha256 \"{sha}\"\n  end\n  on_linux do\n    if Hardware::CPU.intel? && Hardware::CPU.is_64_bit?\n      url \"https://e.org/#{{version}}/linux.tar.gz\",\n          verified: \"e.org\"\n      sha256 \"{sha}\"\n      define_method(:install) do\n        bin.install \"tool\"\n      end\n    end\n  end\n  test do\n    system \"x\"\n  end\nend\n");
        let linux = Platform { arm: false, macos: (0, 0), linux: true };
        let plain = text.replace(",\n          verified: \"e.org\"", "");
        let f = |t: &str, here: &Platform| super::super::bottle::Formula::read(&read(t, &tap(), here).unwrap(), here).unwrap();
        let s = f(&plain, &linux).source.unwrap();
        assert_eq!((s.url.as_str(), s.puts.len()), ("https://e.org/1.2.0/linux.tar.gz", 1));
        assert!(f(&plain, &ARM).source.is_none(), "the Mac's lines have no install");
        assert!(f(&text, &linux).source.is_some(), "`verified:` says nothing of how");
        // Fetched some other way, or more than files put in place: not made so.
        assert!(f(&plain.replace("bin.install \"tool\"", "system \"make\""), &linux).source.is_none());
        assert!(f(&text.replace("verified: \"e.org\"", "using: :git"), &linux).source.is_none());
    }

    #[test]
    fn versions_from_addresses() {
        for (u, v) in [
            ("https://example.org/archive/refs/tags/v2.4.1.tar.gz", Some("2.4.1")),
            ("https://example.org/dl/foo-1.2.3.tar.xz", Some("1.2.3")),
            ("https://example.org/dl/foo_0.9.zip", Some("0.9")),
            ("https://example.org/dl/openssl-3.5.10.tar.gz", Some("3.5.10")),
            ("https://example.org/dl/tool-1.2.3a.tgz", Some("1.2.3a")),
            ("https://example.org/dl/foo.tar.gz", None),
            ("https://example.org/dl/x264-snapshot.tar.bz2", None),
        ] {
            assert_eq!(version_from_url(u).as_deref(), v, "{u}");
        }
    }
}
