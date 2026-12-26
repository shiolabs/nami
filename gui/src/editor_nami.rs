//! What the editor knows of a file in nami's own language, apart from drawing it: its colours
//! (site/src/data/hl.js `nami()`), where the cursor is among its blocks, Enter, and the import
//! a package needs. `editor_lang.rs` asks here when the file is in it; what the words mean is
//! the same knowledge for both.

use std::ops::Range;

use super::{NewLine, Place, Seg, Target, Tone, What};
use crate::lang as language;

/// Whether to read `text` as the language: it is, or there's nothing in it yet.
pub fn is(text: &str) -> bool {
    language::is(text) || text.lines().map(str::trim).all(|l| l.is_empty() || l.starts_with("//")) || starts_a_block(text)
}

/// Half-typed: `system` or `from nixpkgs` alone on its line isn't YAML either.
fn starts_a_block(text: &str) -> bool {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("//")).unwrap_or_default();
    let word = first.split_whitespace().next().unwrap_or_default();
    !first.contains(':') && (word == "from" || language::kinds().contains(&word))
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Word,
    Text,
    Raw,
    Open,
    Close,
    ListOpen,
    ListClose,
    Comment,
}

/// A line's parts. `raw`: it starts inside text in backticks, and whether it ends in one.
fn parts(line: &str, raw: &mut bool) -> Vec<(Range<usize>, Kind)> {
    let mut out = Vec::new();
    let mut i = 0;
    if *raw {
        // (Text over several lines ends at a backtick on a line of its own.)
        if line.trim() != "`" {
            return vec![(0..line.len(), Kind::Raw)];
        }
        *raw = false;
        return vec![(0..line.len(), Kind::Raw)];
    }
    while let Some(c) = line[i..].chars().next() {
        let rest = &line[i..];
        let len = match c {
            c if c.is_whitespace() => {
                i += c.len_utf8();
                continue;
            }
            '/' if rest.starts_with("//") => {
                out.push((i..line.len(), Kind::Comment));
                break;
            }
            '{' | '}' | '[' | ']' => {
                out.push((i..i + 1, match c { '{' => Kind::Open, '}' => Kind::Close, '[' => Kind::ListOpen, _ => Kind::ListClose }));
                i += 1;
                continue;
            }
            '"' => {
                let mut escaped = false;
                let end = rest[1..].char_indices().find(|(_, c)| {
                    let ends = *c == '"' && !escaped;
                    escaped = *c == '\\' && !escaped;
                    ends
                });
                let n = end.map_or(rest.len(), |(j, _)| j + 2);
                out.push((i..i + n, Kind::Text));
                n
            }
            '`' => {
                let n = rest[1..].find('`').map(|j| j + 2);
                *raw = n.is_none();
                let n = n.unwrap_or(rest.len());
                out.push((i..i + n, Kind::Raw));
                n
            }
            _ => {
                let n = rest.find(|c: char| c.is_whitespace() || "{}[]\"`".contains(c)).unwrap_or(rest.len());
                out.push((i..i + n, Kind::Word));
                n
            }
        };
        i += len;
    }
    out
}

/// A file's lines in colour, one after another: text over several lines is text on each.
#[derive(Default)]
pub struct Colours {
    raw: bool,
}

impl Colours {
    pub fn line(&mut self, line: &str) -> Vec<(Range<usize>, Tone)> {
        let mut out: Vec<(Range<usize>, Tone)> = Vec::new();
        let mut at = 0;
        // The next word is a name: at a line's start, and after `{`.
        let mut name = true;
        let mut first = "";
        let mut lists = 0;
        for (r, kind) in parts(line, &mut self.raw) {
            out.push((at..r.start, Tone::Plain));
            at = r.end;
            let s = &line[r.clone()];
            let tone = match kind {
                Kind::Comment => Tone::Quiet,
                Kind::Text | Kind::Raw => Tone::Quoted,
                Kind::Open | Kind::Close | Kind::ListOpen | Kind::ListClose => {
                    lists += match kind { Kind::ListOpen => 1, Kind::ListClose => -1, _ => 0 };
                    name = kind == Kind::Open;
                    out.push((r, Tone::Quiet));
                    continue;
                }
                Kind::Word if s == "secret" && !name => Tone::Secret,
                Kind::Word if first == "from" && (s == "import" || s == "as") => Tone::InnerKey,
                Kind::Word if s.starts_with(['/', '~', '.']) => Tone::Path,
                Kind::Word if name && lists == 0 => Tone::Key,
                Kind::Word if matches!(s, "true" | "false") || is_number(s) => Tone::Number,
                Kind::Word => Tone::Plain,
            };
            if name && lists == 0 {
                first = s;
            }
            name = false;
            out.push((r, tone));
        }
        out.push((at..line.len(), Tone::Plain));
        out.retain(|(r, _)| !r.is_empty());
        out
    }
}

fn is_number(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_digit() || c == '.') && !s.ends_with('.')
}

/// The blocks a place in the text is in, outermost first, each by its own words before `{`,
/// with the line it opens on.
struct At<'a> {
    blocks: Vec<(Vec<&'a str>, usize)>,
    /// The words before it in its own row.
    row: Vec<&'a str>,
    /// In a comment, text, or another program's list: nothing to know.
    inside: bool,
}

fn at(text: &str, at: usize) -> At<'_> {
    let mut out = At { blocks: Vec::new(), row: Vec::new(), inside: false };
    let (mut raw, mut lists, mut start) = (false, 0usize, 0);
    for (n, line) in text.split('\n').enumerate() {
        let end = start + line.len();
        let here = at <= end;
        if raw && here {
            out.inside = true;
            return out;
        }
        out.row.clear();
        for (r, kind) in parts(line, &mut raw) {
            let (from, to) = (start + r.start, start + r.end);
            if here && at <= from {
                break;
            }
            // Up to its end it's being typed; a mark is passed once it's there.
            if here && at <= to && matches!(kind, Kind::Word) {
                break;
            }
            if here && (at < to || kind == Kind::Comment || kind == Kind::Raw && raw) {
                out.inside = true;
                return out;
            }
            match kind {
                Kind::Open => {
                    let row = std::mem::take(&mut out.row);
                    out.blocks.push((row, n));
                }
                Kind::Close => {
                    out.blocks.pop();
                    out.row.clear();
                }
                Kind::ListOpen => lists += 1,
                Kind::ListClose => lists = lists.saturating_sub(1),
                Kind::Word | Kind::Text | Kind::Raw => out.row.push(line[r].trim_matches(['"', '`'])),
                Kind::Comment => {}
            }
        }
        if here {
            out.inside = lists > 0;
            return out;
        }
        start = end + 1;
    }
    out
}

/// The keys and items the blocks are, in nami's keys. None: not in a block that has any (a
/// test's, an import's).
fn path(blocks: &[(Vec<&str>, usize)]) -> Option<Vec<Seg>> {
    let (top, inner) = blocks.split_first()?;
    if !top.0.first().is_some_and(|k| language::kinds().contains(k) && *k != "test") {
        return None;
    }
    let mut out = Vec::new();
    let mut set = false;
    for (i, (words, _)) in inner.iter().enumerate() {
        let name = *words.first()?;
        if set {
            out.push(Seg::Item);
        }
        out.push(Seg::Key(if i == 0 { language::key_of(name).to_string() } else { name.to_string() }));
        // `provides desktop {`: what it provides is a key of it.
        out.extend(words.get(1).filter(|_| name == "provides").map(|w| Seg::Key(w.to_string())));
        set = i == 0 && language::is_set_word(name);
    }
    Some(out)
}

fn in_a_set(blocks: &[(Vec<&str>, usize)]) -> Option<String> {
    match blocks {
        [_, (words, _)] if language::is_set_word(words.first()?) => Some(words[0].to_string()),
        _ => None,
    }
}

/// From where the block of an import is, or the import on its own line.
fn imports_from<'a>(p: &At<'a>) -> Option<&'a str> {
    match (p.blocks.as_slice(), p.row.as_slice()) {
        ([(words, _)], []) if words.first() == Some(&"from") => words.get(1).copied(),
        ([], ["from", from, "import"]) => Some(from),
        _ => None,
    }
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '@')
}

/// None in a comment, in text, or where there's nothing to say.
pub fn place(text: &str, cursor: usize) -> Option<Place> {
    let p = at(text, cursor);
    if p.inside {
        return None;
    }
    let from = text[..cursor].rfind(|c: char| c.is_whitespace() || "{}[]\"`".contains(c)).map_or(0, |i| i + 1);
    if !text[from..cursor].chars().all(name_char) {
        return None;
    }
    let word = from..cursor + text[cursor..].chars().take_while(|c| name_char(*c)).map(char::len_utf8).sum::<usize>();
    let place = |path: Vec<Seg>, what: What| Some(Place { path, what, word: word.clone() });
    if let Some(source) = imports_from(&p) {
        return (source == "nixpkgs").then(|| place(Vec::new(), What::Package)).flatten();
    }
    let path = path(&p.blocks)?;
    if let Some(set) = in_a_set(&p.blocks) {
        let packages = language::has_packages(&set);
        return match p.row.as_slice() {
            [] if packages => place(path, What::Package),
            [name] if packages => place(path, What::Version(name.to_string())),
            _ => None,
        };
    }
    match p.row.as_slice() {
        [] => place(path, What::Key),
        // `packages firefox`: a set of one.
        [k] if p.blocks.len() == 1 && language::has_packages(k) => place(vec![Seg::Key(language::key_of(k).into())], What::Package),
        [k] => {
            if *k == "version" && let [Seg::Key(list), Seg::Item, Seg::Key(package)] = path.as_slice() && list == "packages" {
                let package = package.clone();
                return place(path, What::Version(package));
            }
            let key = if p.blocks.len() == 1 { language::key_of(k) } else { k };
            place(path, What::Value(key.to_string()))
        }
        _ => None,
    }
}

pub fn target(text: &str, cursor: usize) -> Option<(Range<usize>, Target)> {
    let cursor = cursor.min(text.len());
    let start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    // Its word, as if the cursor were at the word's start.
    let mut raw = false;
    for line in text[..start].split('\n').take(text[..start].matches('\n').count()) {
        parts(line, &mut raw);
    }
    let (r, _) = parts(&text[start..end], &mut raw).into_iter().find(|(r, k)| *k == Kind::Word && r.contains(&(cursor - start)))?;
    let word = start + r.start..start + r.end;
    let name = text[word.clone()].to_string();
    let p = at(text, word.start);
    if p.inside {
        return None;
    }
    let package = |n: String| (!n.starts_with(['.', '/', '~'])).then(|| (word.clone(), Target::Package(n)));
    if let Some(source) = imports_from(&p) {
        return (source == "nixpkgs").then(|| package(name)).flatten();
    }
    let path = path(&p.blocks)?;
    match (p.row.as_slice(), in_a_set(&p.blocks)) {
        ([], Some(set)) => language::has_packages(&set).then(|| package(name)).flatten(),
        ([], None) => {
            let key = if p.blocks.len() == 1 { language::key_of(&name).to_string() } else { name };
            Some((word, Target::Key { path, key }))
        }
        ([k], None) if p.blocks.len() == 1 && language::has_packages(k) => package(name),
        _ => None,
    }
}

/// Enter. `before`: the line up to the cursor. After `{` a step further in.
pub fn new_line(before: &str) -> NewLine {
    let pad: String = before.chars().take_while(|c| *c == '\t' || *c == ' ').collect();
    let code = parts(before, &mut false);
    let opens = code.iter().rev().find(|(_, k)| *k != Kind::Comment).is_some_and(|(r, k)| matches!(k, Kind::Open | Kind::ListOpen) || *k == Kind::Raw && before[r.clone()].trim_end() == "`");
    NewLine::Type(if opens { format!("{pad}\t") } else { pad })
}

/// The line the block the cursor's in opens on, the guide's column, and the block's last line.
pub fn block(text: &str, n: usize) -> Option<(usize, usize, usize)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let line = *lines.get(n)?;
    let start: usize = lines[..n].iter().map(|l| l.len() + 1).sum();
    let pad = |l: &str| l.len() - l.trim_start().len();
    // (A closing `}` is still its block's.)
    let top = at(text, start + pad(line)).blocks.last()?.1;
    let mut depth = 0i32;
    let mut raw = false;
    for (j, l) in lines.iter().enumerate() {
        for (_, k) in parts(l, &mut raw) {
            match k {
                Kind::Open if j >= top => depth += 1,
                Kind::Close if j >= top => depth -= 1,
                _ => {}
            }
        }
        if j > top && depth <= 0 {
            return (j > top + 1).then_some((top, pad(lines[top]), j - 1));
        }
    }
    None
}

/// What to put where so `name` is imported from `source`. None: it is already, or it isn't a
/// name to import.
pub fn import(text: &str, source: &str, name: &str) -> Option<(Range<usize>, String)> {
    if name.is_empty() || !name.chars().all(name_char) {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let starts: Vec<usize> = lines.iter().scan(0, |at, l| { let s = *at; *at += l.len() + 1; Some(s) }).collect();
    let (mut raw, mut after, mut open) = (false, None, None);
    let mut found = None;
    for (n, line) in lines.iter().enumerate() {
        let of = parts(line, &mut raw);
        let words: Vec<&str> = of.iter().filter(|(_, k)| *k == Kind::Word).map(|(r, _)| &line[r.clone()]).collect();
        let last = of.iter().rev().find(|(_, k)| *k != Kind::Comment).map(|(_, k)| k.clone());
        if let Some(from) = open {
            // `x` or `there as x`: what it's called here.
            if words.last() == Some(&name) {
                return None;
            }
            if last == Some(Kind::Close) {
                after = Some(n + 1);
                if from == source {
                    found = Some((starts[n]..starts[n], format!("\t{name}\n")));
                }
                open = None;
            }
            continue;
        }
        match words.as_slice() {
            ["from", from, "import", rest @ ..] => {
                if rest.last() == Some(&name) {
                    return None;
                }
                if last == Some(Kind::Open) {
                    open = Some(*from);
                } else {
                    after = Some(n + 1);
                    if *from == source && !rest.is_empty() {
                        found = Some((starts[n]..starts[n] + line.len(), format!("from {source} import {{\n\t{}\n\t{name}\n}}", rest.join(" "))));
                    }
                }
            }
            [] => {}
            _ => break,
        }
    }
    found.or_else(|| {
        // A line of its own: after the other imports, else before the first block.
        let n = after.unwrap_or_else(|| lines.iter().position(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//")).unwrap_or(lines.len() - 1));
        let at = starts.get(n).copied().unwrap_or(text.len());
        let gap = if after.is_none() { "\n" } else { "" };
        Some((at..at, format!("from {source} import {name}\n{gap}")))
    })
}

/// The import a "where is it from?" asks for: its source and name, from nami's own hint.
pub fn wanted_import(hint: &str) -> Option<(String, String)> {
    let mut w = hint.split("from ").nth(1)?.split_whitespace();
    let source = w.next()?;
    (w.next()? == "import").then_some(())?;
    Some((source.to_string(), w.next()?.trim_end_matches([')', '.', '`']).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "// Ada's.\nfrom nixpkgs import {\n\tfirefox\n\tgit\n}\n\nsystem laptop {\n\tpackages {\n\t\tfirefox 150\n\t\tgit {\n\t\t\t~/.gitconfig {\n\t\t\t\tuser {\n\t\t\t\t\tname \"Ada\"\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n\texclude {\n\t\tcups\n\t}\n\ttimezone UTC\n\tfiles {\n\t\t/etc/x `\n\t\t\tpackages {\n\t\t\t`\n\t}\n}\n";

    fn on(text: &str) -> (String, usize) {
        let at = text.find('|').unwrap();
        (text.replacen('|', "", 1), at)
    }

    fn placed(s: &str) -> Option<(Vec<Seg>, What, String)> {
        let (t, at) = on(s);
        place(&t, at).map(|p| (p.path, p.what, t[p.word].to_string()))
    }

    fn key(k: &str) -> Seg {
        Seg::Key(k.into())
    }

    #[test]
    fn colours() {
        let mut c = Colours::default();
        let mut parts = |l: &str| c.line(l).into_iter().filter(|(_, t)| *t != Tone::Plain).map(|(r, t)| (l[r].to_string(), t)).collect::<Vec<_>>();
        let s = |a: &str, t: Tone| (a.to_string(), t);
        assert_eq!(parts("from nixpkgs import firefox  // hi"), [s("from", Tone::Key), s("import", Tone::InnerKey), s("// hi", Tone::Quiet)]);
        assert_eq!(parts("\t\tpython3 3.12"), [s("python3", Tone::Key), s("3.12", Tone::Number)]);
        assert_eq!(parts("\tTOKEN secret \"a // b\""), [s("TOKEN", Tone::Key), s("secret", Tone::Secret), s("\"a // b\"", Tone::Quoted)]);
        assert_eq!(parts("\tada { admin true }"), [s("ada", Tone::Key), s("{", Tone::Quiet), s("admin", Tone::Key), s("true", Tone::Number), s("}", Tone::Quiet)]);
        assert_eq!(parts("\t\t~/.x `"), [s("~/.x", Tone::Path), s("`", Tone::Quoted)]);
        assert_eq!(parts("\t\t\tpackages { 12 }"), [s("\t\t\tpackages { 12 }", Tone::Quoted)], "text, whatever it says");
        assert_eq!(parts("\t\t\t`"), [s("\t\t\t`", Tone::Quoted)]);
        assert_eq!(parts("\tsource https://x.org/a"), [s("source", Tone::Key)]);
        // Every byte of a line is in one piece, in order.
        for l in TEXT.lines() {
            let s = Colours::default().line(l);
            assert_eq!(s.iter().map(|(r, _)| &l[r.clone()]).collect::<String>(), l);
        }
    }

    #[test]
    fn where_the_cursor_is() {
        assert_eq!(placed("system x {\n\ttime|\n}\n"), Some((vec![], What::Key, "time".into())));
        assert_eq!(placed("system x {\n\tupdates au|\n}\n"), Some((vec![], What::Value("updates".into()), "au".into())));
        assert_eq!(placed("system x {\n\tpackages {\n\t\tfire|\n"), Some((vec![key("packages")], What::Package, "fire".into())));
        assert_eq!(placed("system x {\n\tpackages {\n\t\tfirefox 15|\n"), Some((vec![key("packages")], What::Version("firefox".into()), "15".into())));
        assert_eq!(placed("user x {\n\tpackages {\n\t\tfish {\n\t\t\tlog|\n"), Some((vec![key("packages"), Seg::Item, key("fish")], What::Key, "log".into())));
        assert_eq!(placed("user x {\n\tpackages {\n\t\tfirefox {\n\t\t\tversion 1|\n"), Some((vec![key("packages"), Seg::Item, key("firefox")], What::Version("firefox".into()), "1".into())));
        assert_eq!(placed("user x {\n\tpackages {\n\t\tfire|\n\t}\n}\n"), Some((vec![key("packages")], What::Package, "fire".into())));
        assert_eq!(placed("system x {\n\texclude {\n\t\tcu|\n"), Some((vec![key("without")], What::Package, "cu".into())), "nami's keys");
        assert_eq!(placed("from nixpkgs import fire|\n"), Some((vec![], What::Package, "fire".into())));
        assert_eq!(placed("from nixpkgs import {\n\tfire|\n}\n"), Some((vec![], What::Package, "fire".into())));
        assert_eq!(placed("system x {\n\tusers {\n\t\tada {\n\t\t\tadm|\n"), Some((vec![key("users"), key("ada")], What::Key, "adm".into())));
        for none in ["system x {\n\t// time|\n", "system x {\n\tkeyboard \"d|\n", "system x {\n\tfiles {\n\t\t/etc/x `\n\t\t\tpack|\n", "from flathub import org|\n", "sys|\n"] {
            assert_eq!(placed(none), None, "{none:?}");
        }
    }

    #[test]
    fn what_is_pointed_at() {
        let at = |s: &str| { let (t, at) = on(s); target(&t, at).map(|(r, x)| (t[r].to_string(), x)) };
        assert_eq!(at("system x {\n\tpack|ages {\n"), Some(("packages".into(), Target::Key { path: vec![], key: "packages".into() })));
        assert_eq!(at("system x {\n\texc|lude cups\n"), Some(("exclude".into(), Target::Key { path: vec![], key: "without".into() })));
        assert_eq!(at("system x {\n\texclude cu|ps\n"), Some(("cups".into(), Target::Package("cups".into()))));
        assert_eq!(at("system x {\n\tpackages {\n\t\tfire|fox 150\n"), Some(("firefox".into(), Target::Package("firefox".into()))));
        assert_eq!(at("system x {\n\tpackages {\n\t\t./wo|rk.nami\n"), None);
    }

    #[test]
    fn enter_and_the_block_it_is_in() {
        assert_eq!(new_line("\tpackages {"), NewLine::Type("\t\t".into()));
        assert_eq!(new_line("\tpackages {  // apps"), NewLine::Type("\t\t".into()));
        assert_eq!(new_line("\t\tfirefox"), NewLine::Type("\t\t".into()));
        assert_eq!(new_line("\t\t/etc/x `"), NewLine::Type("\t\t\t".into()));
        assert_eq!(new_line("\t\trun `a b`"), NewLine::Type("\t\t".into()));
        let line = |s: &str| TEXT.lines().position(|l| l == s).unwrap();
        assert_eq!(block(TEXT, line("\t\tfirefox 150")), Some((line("\tpackages {"), 1, line("\t\t}"))));
        assert_eq!(block(TEXT, line("\t\t\t\t\tname \"Ada\"")), Some((line("\t\t\t\tuser {"), 4, line("\t\t\t\t\tname \"Ada\""))));
        assert_eq!(block(TEXT, 0), None);
    }

    #[test]
    fn a_package_brings_its_import() {
        let with = |text: &str, source: &str, name: &str| import(text, source, name).map(|(r, w)| format!("{}{w}{}", &text[..r.start], &text[r.end..]));
        assert_eq!(with(TEXT, "nixpkgs", "vim").unwrap(), TEXT.replacen("\tgit\n}", "\tgit\n\tvim\n}", 1));
        assert_eq!(with(TEXT, "nixpkgs", "git"), None, "there already");
        assert_eq!(with(TEXT, "nami", "base").unwrap(), TEXT.replacen("\tgit\n}\n", "\tgit\n}\nfrom nami import base\n", 1));
        assert_eq!(with("from nixpkgs import jq\n\nuser a {\n}\n", "nixpkgs", "vim").unwrap(), "from nixpkgs import {\n\tjq\n\tvim\n}\n\nuser a {\n}\n");
        assert_eq!(with("// Mine.\nuser a {\n}\n", "nixpkgs", "vim").unwrap(), "// Mine.\nfrom nixpkgs import vim\n\nuser a {\n}\n");
        assert_eq!(with("from flathub import org.gimp.GIMP as gimp\nuser a {\n}\n", "nixpkgs", "gimp"), None, "another's by that name");
        // nami itself reads what it makes.
        let mistake = crate::lang::from_str("user a {\n\tpackages {\n\t\tfirefox\n\t}\n}\n").unwrap_err();
        let (source, name) = wanted_import(&mistake.hint.unwrap()).unwrap();
        let fixed = with("user a {\n\tpackages {\n\t\tfirefox\n\t}\n}\n", &source, &name).unwrap();
        assert_eq!(crate::lang::from_str(&fixed).unwrap()["packages"][0], "firefox", "{fixed}");
    }

    #[test]
    fn which_files_are_in_it() {
        for yes in ["", "// hi\n", "system x {\n}\n", "system", "from nixpkgs", "from nixpkgs import {\n"] {
            assert!(is(yes), "{yes:?}");
        }
        for no in ["packages:\n  - jq\n", "# hi\npackages: []\n", "system:\n"] {
            assert!(!is(no), "{no:?}");
        }
    }
}
