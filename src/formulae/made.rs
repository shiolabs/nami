//! A tap's formula with no bottle, whose `install` only puts files of its download in place:
//! most release tools write theirs so (`bin.install "tool"`). nami reads those lines as data and
//! makes the keg itself from the download the formula names, held to its sha256; nothing of the
//! formula runs, and nothing is compiled.
//!
//! What's read: `<place>.install` of files, globs (`Dir["*"]`) and renames (`"a" => "b"`), and
//! `<place>.install_symlink` to files of the keg. `prefix.install_metafiles`, `chmod` and
//! `generate_completions_from_executable` are passed over: nami makes programs executable
//! itself, and the last runs the program. Any other line, and the formula isn't one of these.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// One line of an `install`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Put {
    /// Files of the download (`*` in a name matches several) into `to`, a folder of the keg.
    Install { to: String, files: Vec<(String, Option<String>)> },
    /// Links in `to`, each to a path in the keg.
    Link { to: String, targets: Vec<(String, Option<String>)> },
}

/// Where it is in the JSON nami makes of a tap's formula.
pub const KEY: &str = "nami_source";

/// Where a formula with no bottle comes from, and what goes where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub url: String,
    pub sha256: String,
    pub puts: Vec<Put>,
}

/// A place of Homebrew's in the keg. (`etc` is the prefix's: the keg carries it as a bottle
/// does, and it's copied where nothing is yet.)
fn place(word: &str, name: &str) -> Option<String> {
    Some(match word {
        "prefix" => String::new(),
        "bin" | "sbin" | "lib" | "libexec" | "include" | "share" => word.to_string(),
        "etc" => ".bottle/etc".into(),
        "pkgetc" => format!(".bottle/etc/{name}"),
        "pkgshare" => format!("share/{name}"),
        "doc" => format!("share/doc/{name}"),
        "man" => "share/man".into(),
        "bash_completion" => "etc/bash_completion.d".into(),
        "zsh_completion" => "share/zsh/site-functions".into(),
        "fish_completion" => "share/fish/vendor_completions.d".into(),
        w => {
            let n = w.strip_prefix("man").filter(|n| n.len() == 1 && ("1"..="8").contains(n))?;
            format!("share/man/man{n}")
        }
    })
}

fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

struct Reader<'a> {
    rest: &'a str,
    name: &'a str,
    version: &'a str,
}

/// A value: text of the download, or a place in the keg (`libexec/"x"`).
#[derive(Debug, PartialEq)]
enum Val {
    Text(String),
    Keg(String),
}

impl Reader<'_> {
    fn eat(&mut self, s: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(s) {
            Some(r) => {
                self.rest = r;
                true
            }
            None => false,
        }
    }

    fn word(&mut self) -> Option<&str> {
        self.rest = self.rest.trim_start();
        let n = self.rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(self.rest.len());
        let (w, r) = self.rest.split_at(n);
        self.rest = r;
        (!w.is_empty()).then_some(w)
    }

    /// A string: `"…"` with `#{version}`, `#{name}` or, at its start, a place (`#{libexec}/x`).
    fn string(&mut self) -> Option<Val> {
        let double = self.eat("\"");
        if !double && !self.eat("'") {
            return None;
        }
        let end = self.rest.find(if double { '"' } else { '\'' })?;
        let (text, after) = (&self.rest[..end], &self.rest[end + 1..]);
        self.rest = after;
        if text.contains(['\\', '\n']) {
            return None;
        }
        if !double {
            return Some(Val::Text(text.to_string()));
        }
        let (mut out, mut keg, mut rest) = (String::new(), false, text);
        while let Some(at) = rest.find("#{") {
            out.push_str(&rest[..at]);
            let close = rest[at..].find('}')? + at;
            match &rest[at + 2..close] {
                "version" => out.push_str(self.version),
                "name" => out.push_str(self.name),
                w if out.is_empty() && !keg => {
                    out = place(w, self.name)?;
                    keg = true;
                }
                _ => return None,
            }
            rest = &rest[close + 1..];
        }
        out.push_str(rest);
        Some(if keg { Val::Keg(out.trim_start_matches('/').to_string()) } else { Val::Text(out) })
    }

    /// A place and what's joined to it: `libexec/"bin"/"x"`, in parentheses or not.
    fn keg_path(&mut self) -> Option<String> {
        let open = self.eat("(");
        let (w, name) = (self.word()?.to_string(), self.name);
        let mut at = place(&w, name)?;
        while self.eat("/") {
            let Val::Text(t) = self.string()? else { return None };
            at = join(&at, &t);
        }
        (!open || self.eat(")")).then_some(at)
    }

    fn value(&mut self) -> Option<Val> {
        self.rest = self.rest.trim_start();
        if self.rest.starts_with(['"', '\'']) {
            return self.string();
        }
        for (open, close) in [("Dir[", "]"), ("Dir.glob(", ")")] {
            if self.eat(open) {
                let v = self.string()?;
                return self.eat(close).then_some(v);
            }
        }
        self.keg_path().map(Val::Keg)
    }
}

/// A path of the download or keg nami goes to: inside it, whatever `.` it starts with.
fn tidy(p: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c => out.push(c),
        }
    }
    (!p.starts_with('/')).then(|| out.join("/"))
}

/// The lines of `def install`, read; None when one isn't only about putting files in place.
pub fn read(lines: &[&str], name: &str, version: &str) -> Option<Vec<Put>> {
    // A line ending in a comma goes on in the next.
    let mut whole: Vec<String> = Vec::new();
    let mut going_on = false;
    for l in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match whole.last_mut().filter(|_| going_on) {
            Some(w) => {
                w.push(' ');
                w.push_str(l);
            }
            None => whole.push(l.to_string()),
        }
        going_on = l.ends_with(',');
    }
    let mut out = Vec::new();
    for l in &whole {
        if l == "prefix.install_metafiles" || l.starts_with("generate_completions_from_executable") || (l.starts_with("chmod ") && !l.contains('`')) {
            continue;
        }
        let mut r = Reader { rest: l, name, version };
        let to = r.keg_path()?;
        ensure_dot(&mut r)?;
        let verb = r.word()?.to_string();
        if verb != "install" && verb != "install_symlink" {
            return None;
        }
        let paren = r.eat("(");
        let mut items = Vec::new();
        loop {
            let from = r.value()?;
            let rename = if r.eat("=>") {
                match r.value()? {
                    Val::Text(t) if !t.contains('/') && !t.is_empty() && !t.starts_with('.') => Some(t),
                    _ => return None,
                }
            } else {
                None
            };
            items.push(match (verb.as_str(), from) {
                ("install", Val::Text(t)) => (tidy(&t)?, rename),
                ("install_symlink", Val::Keg(t)) if !t.starts_with(".bottle") => (tidy(&t)?, rename),
                _ => return None,
            });
            if !r.eat(",") {
                break;
            }
        }
        if (paren && !r.eat(")")) || !r.rest.trim().is_empty() || to.contains("..") {
            return None;
        }
        out.push(if verb == "install" { Put::Install { to, files: items } } else { Put::Link { to, targets: items } });
    }
    (!out.is_empty()).then_some(out)
}

fn ensure_dot(r: &mut Reader) -> Option<()> {
    r.eat(".").then_some(())
}

/// Whether `name` is what `pattern` (with `*`, and `{a,b}`) means. A `*` leaves dot files out.
fn matches(pattern: &str, name: &str) -> bool {
    if let (Some(a), Some(b)) = (pattern.find('{'), pattern.find('}'))
        && a < b
    {
        return pattern[a + 1..b].split(',').any(|w| matches(&format!("{}{w}{}", &pattern[..a], &pattern[b + 1..]), name));
    }
    if pattern.starts_with('*') && name.starts_with('.') {
        return false;
    }
    fn go(p: &[u8], n: &[u8]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some(b'?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    pattern.len() <= 256 && pattern.matches('*').count() <= 4 && go(pattern.as_bytes(), name.as_bytes())
}

/// The files `pattern` names in `root`, sorted; each folder of it real, so none leads out.
fn found(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut at = vec![root.to_path_buf()];
    for part in pattern.split('/') {
        let mut next = Vec::new();
        for d in at.iter().filter(|d| d.symlink_metadata().is_ok_and(|m| m.is_dir())) {
            if !part.contains(['*', '?', '{']) {
                next.extend(Some(d.join(part)).filter(|p| p.symlink_metadata().is_ok()));
                continue;
            }
            let mut names: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name()).filter(|n| matches(part, &n.to_string_lossy())).collect();
            names.sort();
            next.extend(names.into_iter().map(|n| d.join(n)));
        }
        at = next;
    }
    at
}

/// Where the formula's `install` starts: the download's one folder, when that's all it has.
fn inner(root: PathBuf) -> PathBuf {
    let all: Vec<_> = std::fs::read_dir(&root).into_iter().flatten().flatten().collect();
    match all.as_slice() {
        [one] if one.file_type().is_ok_and(|t| t.is_dir()) => one.path(),
        _ => root,
    }
}

/// The keg at `keg` (an empty folder) from the download `file`, unpacked in `work`.
pub fn make(name: &str, url: &str, puts: &[Put], file: &Path, work: &Path, keg: &Path) -> Result<()> {
    let root = work.join("source");
    std::fs::create_dir_all(&root)?;
    let mut head = [0u8; 512];
    let n = std::fs::File::open(file).and_then(|mut f| std::io::Read::read(&mut f, &mut head))?;
    let head = &head[..n];
    let archive = [&b"PK\x03\x04"[..], &[0x1f, 0x8b], b"BZh", &[0xfd, b'7', b'z', b'X', b'Z'], &[0x28, 0xb5, 0x2f, 0xfd]].iter().any(|m| head.starts_with(m)) || head.get(257..262) == Some(b"ustar");
    let last = url.split(['?', '#']).next().unwrap_or(url).rsplit('/').next().unwrap_or(name).to_string();
    // (A .jar is a zip, and a file to put in place as it is.)
    if archive && ![".jar", ".whl", ".war"].iter().any(|e| last.ends_with(e)) {
        crate::archive::unpack_bytes(&std::fs::read(file)?, &root, false).with_context(|| format!("unpacking {name}'s download"))?;
    } else {
        ensure!(tidy(&last).is_some_and(|l| l == last && !l.is_empty()), "{name}'s download has a name nami doesn't use ({last:?})");
        std::fs::copy(file, root.join(&last))?;
    }
    let root = inner(root);
    for p in puts {
        match p {
            Put::Install { to, files } => {
                let dir = keg.join(to);
                std::fs::create_dir_all(&dir)?;
                for (pattern, rename) in files {
                    let from = found(&root, pattern);
                    ensure!(!from.is_empty(), "{name}'s download has no {pattern}");
                    ensure!(rename.is_none() || from.len() == 1, "{name} names several files {}", rename.as_deref().unwrap_or_default());
                    for f in from {
                        let leaf = rename.clone().or_else(|| f.file_name().map(|n| n.to_string_lossy().into_owned())).context("a file without a name")?;
                        let at = dir.join(&leaf);
                        ensure!(at.symlink_metadata().is_err(), "{name} puts two files at {}", join(to, &leaf));
                        std::fs::rename(&f, &at).with_context(|| format!("putting {leaf} in {to}"))?;
                        let meta = at.symlink_metadata()?;
                        if (to == "bin" || to == "sbin") && meta.is_file() {
                            std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755))?;
                        }
                    }
                }
            }
            Put::Link { to, targets } => {
                let dir = keg.join(to);
                std::fs::create_dir_all(&dir)?;
                for (pattern, rename) in targets {
                    let from = found(keg, pattern);
                    ensure!(!from.is_empty(), "{name} links to {pattern}, which it hasn't got");
                    ensure!(rename.is_none() || from.len() == 1, "{name} names several files {}", rename.as_deref().unwrap_or_default());
                    for f in from {
                        let rel = f.strip_prefix(keg)?;
                        let leaf = rename.clone().or_else(|| f.file_name().map(|n| n.to_string_lossy().into_owned())).context("a file without a name")?;
                        let up = "../".repeat(to.split('/').filter(|s| !s.is_empty()).count());
                        std::os::unix::fs::symlink(format!("{up}{}", rel.display()), dir.join(&leaf)).with_context(|| format!("linking {leaf} in {to}"))?;
                        if (to == "bin" || to == "sbin") && f.symlink_metadata().is_ok_and(|m| m.is_file()) {
                            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755))?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn puts(text: &str) -> Option<Vec<Put>> {
        read(&text.lines().collect::<Vec<_>>(), "tool", "1.2")
    }

    #[test]
    fn what_an_install_puts_where() {
        let s = |t: &str| t.to_string();
        assert_eq!(puts("bin.install \"tool\"").unwrap(), [Put::Install { to: s("bin"), files: vec![(s("tool"), None)] }]);
        assert_eq!(puts("bin.install \"tool-#{version}\" => \"tool\", 'b'").unwrap(), [Put::Install { to: s("bin"), files: vec![(s("tool-1.2"), Some(s("tool"))), (s("b"), None)] }]);
        assert_eq!(
            puts("libexec.install Dir[\"*\"]\nbin.install_symlink libexec/\"bin\"/\"tool\"\nbin.install_symlink(\"#{libexec}/x\" => \"y\")\nman1.install \"doc/tool.1\"\nbash_completion.install \"c.bash\" => \"tool\"\nprefix.install_metafiles").unwrap(),
            [
                Put::Install { to: s("libexec"), files: vec![(s("*"), None)] },
                Put::Link { to: s("bin"), targets: vec![(s("libexec/bin/tool"), None)] },
                Put::Link { to: s("bin"), targets: vec![(s("libexec/x"), Some(s("y")))] },
                Put::Install { to: s("share/man/man1"), files: vec![(s("doc/tool.1"), None)] },
                Put::Install { to: s("etc/bash_completion.d"), files: vec![(s("c.bash"), Some(s("tool")))] },
            ]
        );
    }

    #[test]
    fn anything_else_isnt_read() {
        for t in ["system \"make\"", "bin.install \"a\" if x", "bin.install \"../a\"", "bin.install `ls`", "bin.install \"/etc/passwd\"", "(bin/\"x\").write \"y\"", "bin.install buildpath/\"x\"", "bin.install \"#{ENV[\"HOME\"]}\"", "", "bin.install_symlink \"/bin/sh\""] {
            assert!(puts(t).is_none(), "{t}");
        }
    }

    #[test]
    fn a_keg_made_from_a_download() {
        let dir = std::env::temp_dir().join(format!("nami-made-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("keg")).unwrap();
        std::fs::write(dir.join("d"), crate::archive::tests::zip(&[("tool-1.2/bin/tool", b"#!/bin/sh\n"), ("tool-1.2/tool.1", b"m"), ("tool-1.2/.hid", b"h")])).unwrap();
        let p = puts("libexec.install Dir[\"*\"]\nbin.install_symlink Dir[\"#{libexec}/bin/*\"]").unwrap();
        make("tool", "https://e.org/tool.zip", &p, &dir.join("d"), &dir, &dir.join("keg")).unwrap();
        assert_eq!(std::fs::read_link(dir.join("keg/bin/tool")).unwrap(), Path::new("../libexec/bin/tool"));
        assert_eq!(std::fs::metadata(dir.join("keg/bin/tool")).unwrap().permissions().mode() & 0o111, 0o111);
        assert!(!dir.join("keg/libexec/.hid").exists());
        // One file downloaded as it is.
        std::fs::create_dir_all(dir.join("k2")).unwrap();
        std::fs::write(dir.join("raw"), b"\x7fELFx").unwrap();
        make("tool", "https://e.org/tool-linux?x=1", &puts("bin.install \"tool-linux\" => \"tool\"").unwrap(), &dir.join("raw"), &dir.join("w2"), &dir.join("k2")).unwrap();
        assert!(dir.join("k2/bin/tool").is_file());
        assert!(make("tool", "https://e.org/t", &puts("bin.install \"no\"").unwrap(), &dir.join("raw"), &dir.join("w3"), &dir.join("k2")).unwrap_err().to_string().contains("has no no"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
