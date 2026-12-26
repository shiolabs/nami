//! Every mistake in a file at once. The checks stop at the first that keeps a file from being
//! read; here what's wrong is set aside, a statement at a time (its block with it), and the rest is
//! checked again. What only follows from that isn't said: an import whose use was set aside, or a
//! block left with nothing in it.
use std::collections::BTreeSet;

use super::{tokens, Token};

/// How often a file is checked at most: one with more mistakes says the rest once these are gone.
const ROUNDS: usize = 20;

/// A mistake as a check says it.
pub trait Said {
    /// 1-based; 0 when it isn't about one line.
    fn line(&self) -> usize;
    fn message(&self) -> &str;
    fn is_error(&self) -> bool;
}

/// A line of a file: how deep in blocks it starts and ends, and whether it goes on with a text the
/// line `text` starts.
struct Line {
    before: usize,
    after: usize,
    closes: bool,
    text: Option<usize>,
}

/// None when the blocks don't pair up.
fn lines(src: &str) -> Option<Vec<Line>> {
    let rows: Vec<&str> = src.split('\n').collect();
    let (mut out, mut depth, mut at) = (Vec::new(), 0usize, 0);
    while at < rows.len() {
        let row = rows[at].trim_end_matches('\r');
        let long = row.trim_end().ends_with('`') && row.matches('`').count() % 2 == 1 && !row.trim_start().starts_with("//");
        // (The part of a line before a text that's never closed still counts.)
        let head = if long { &row[..row.rfind('`')?] } else { row };
        let marks = tokens(head).or_else(|_| tokens(&head[..head.find(['"', '`']).unwrap_or(0)])).ok()?;
        let (before, mut closes) = (depth, false);
        for t in &marks {
            match t.token {
                Token::Mark('{' | '[') => depth += 1,
                Token::Mark('}' | ']') if depth > 0 => {
                    depth -= 1;
                    closes |= depth < before;
                }
                Token::Mark(_) => return None,
                _ => {}
            }
        }
        out.push(Line { before, after: depth, closes, text: None });
        at += 1;
        if long {
            let end = (at..rows.len()).find(|&i| rows[i].trim() == "`")?;
            let start = at;
            out.extend((at..=end).map(|_| Line { before: depth, after: depth, closes: false, text: Some(start) }));
            at = end + 1;
        }
    }
    (depth == 0).then_some(out)
}

/// The lines (1-based, both ends in) of the statement that starts or goes on at `line`; None for
/// a file's own block, and for a line that ends one.
fn statement(all: &[Line], line: usize) -> Option<(usize, usize)> {
    let start = all.get(line.checked_sub(1)?)?.text.unwrap_or(line);
    let first = &all[start - 1];
    if first.closes || first.before == 0 && first.after > 0 && all.get(start).is_some_and(|l| l.after > 1) {
        return None;
    }
    let mut end = (start..=all.len()).find(|&l| all[l - 1].after <= first.before)?;
    while all.get(end).is_some_and(|l| l.text == Some(start)) {
        end += 1;
    }
    Some((start, end))
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| c.is_whitespace() || "{}[]\"`:,()".contains(c)).filter(|w| !w.is_empty())
}

/// All `check` says of `src`, and of what's left as each mistake is set aside. The notes and
/// warnings are those of the first check that reads the file, else of the last.
pub fn mistakes<D: Said>(src: &str, check: impl Fn(&str) -> Vec<D>) -> Vec<D> {
    let mut found = check(src);
    let mut rows: Vec<String> = src.split('\n').map(String::from).collect();
    let mut gone: BTreeSet<String> = BTreeSet::new();
    let mut around: BTreeSet<usize> = BTreeSet::new();
    let mut wrong: Vec<usize> = found.iter().filter(|d| d.is_error()).map(Said::line).collect();
    for _ in 1..ROUNDS {
        if wrong.is_empty() || wrong.contains(&0) {
            break;
        }
        let was = rows.join("\n");
        let Some(all) = lines(&was) else { break };
        for line in std::mem::take(&mut wrong) {
            // (Set aside with another already.)
            if rows.get(line - 1).is_none_or(String::is_empty) {
                continue;
            }
            let Some((from, to)) = statement(&all, line) else { continue };
            // The blocks it's in.
            let mut depth = all[from - 1].before;
            for l in (1..from).rev() {
                if depth == 0 {
                    break;
                }
                if all[l - 1].before < depth && all[l - 1].after >= depth {
                    around.insert(l);
                    depth = all[l - 1].before;
                }
            }
            for row in &mut rows[from - 1..to] {
                gone.extend(words(row).map(String::from));
                row.clear();
            }
        }
        let left = rows.join("\n");
        if left == was {
            break;
        }
        let next = check(&left);
        let read = !next.iter().any(D::is_error);
        for d in next {
            let known = found.iter().any(|f| f.line() == d.line() && f.message() == d.message());
            // What only follows from what was set aside: about it, or about the block it was in.
            // (A key that isn't one never follows.)
            let follows = !d.message().starts_with("unknown key") && (d.line() == 0 || around.contains(&d.line()) || words(d.message()).next().is_some_and(|w| gone.contains(w)));
            if d.is_error() {
                // (Set aside as well, to get on.)
                wrong.push(d.line());
                if !known && !follows {
                    found.push(d);
                }
            } else if read && !known && !follows {
                found.push(d);
            }
        }
    }
    found
}

/// The column (1-based) in `row` of what `message` is about: the first word of it there, else
/// where the line starts.
pub fn column(row: &str, message: &str) -> usize {
    let start = row.len() - row.trim_start().len();
    let named = message.split('`').nth(1).into_iter().chain(words(message).next());
    let at = named.filter_map(|w| {
        row.match_indices(w).map(|(i, _)| i).find(|&i| {
            let edge = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || "{}[]\"`".contains(c));
            edge(row[..i].chars().next_back()) && edge(row[i + w.len()..].chars().next())
        })
    });
    let at = at.min().unwrap_or(start);
    row[..at].chars().count() + 1
}

impl Said for super::Mistake {
    fn line(&self) -> usize {
        self.line
    }
    fn message(&self) -> &str {
        &self.message
    }
    fn is_error(&self) -> bool {
        true
    }
}

/// Every mistake the language itself finds in `src`, in order, each at its line and column.
pub fn in_text(src: &str) -> Vec<super::Mistake> {
    let mut all = mistakes(src, |t| super::from_str(t).err().into_iter().collect());
    for m in &mut all {
        m.column = m.line.checked_sub(1).and_then(|l| src.lines().nth(l)).map_or(1, |row| column(row, &m.message));
    }
    all.sort_by_key(|m| m.line);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(src: &str) -> Vec<(usize, String)> {
        in_text(src).into_iter().map(|m| (m.line, m.message)).collect()
    }

    #[test]
    fn every_mistake_is_said_at_once() {
        let src = "from nixpkgs import {\n\tgit\n\tfd\n}\nfrom nowhere import x\n\nuser ada {\n\tpackages {\n\t\tfd\n\t\tripgrep\n\t}\n\tenvironment {\n\t\tA \"1\"\n\t\tA \"2\"\n\t\tB \"open\n\t}\n}\n";
        let found = all(src);
        let at: Vec<usize> = found.iter().map(|(l, _)| *l).collect();
        assert_eq!(at, [2, 5, 10, 14, 15], "{found:?}");
    }

    #[test]
    fn what_only_follows_is_not_said() {
        // hello's block is wrong: its import isn't unused because of that.
        let found = all("from nixpkgs import {\n\thello\n\tfd\n}\n\nuser ada {\n\tpackages {\n\t\thello {\n\t\t\tversion 1 2 3\n\t\t}\n\t\tfd\n\t\tfd\n\t}\n}\n");
        assert!(!found.iter().any(|(_, m)| m.contains("never used")), "{found:?}");
        // A block that isn't closed: nothing after it can be told.
        assert_eq!(all("user ada {\n\tpackages {\n\t\tfd\n}\n").len(), 1);
        assert!(all("user ada {\n\taliases {\n\t\tll \"ls -l\"\n\t}\n}\n").is_empty());
    }

    #[test]
    fn a_mistake_has_its_column() {
        assert_eq!(column("\t\tnodejs 22", "nodejs: where is it from?"), 3);
        assert_eq!(column("\tpakages {", "unknown key `pakages`"), 2);
        assert_eq!(column("from nixpkgs import git", "git is imported and never used"), 21);
        assert_eq!(column("    a b", "one thing to a line"), 5);
    }
}
