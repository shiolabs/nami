//! Three-way merge of a package copy's files: the original when it was copied (the base), the
//! original now (upstream) and the copy (yours). A line only one side changed takes that
//! side's change; lines both changed differently are a conflict, written between markers.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub const OURS: &str = "<<<<<<< your copy";
pub const SEP: &str = "=======";
pub const THEIRS: &str = ">>>>>>>";

/// A file merged: its text, and how many places both sides changed differently.
#[derive(Debug, PartialEq)]
pub struct Merged {
    pub text: String,
    pub conflicts: usize,
}

/// Pairs (i, j) of lines that are the same in `a` and `b`, in order: a longest common
/// subsequence. Package files are short; past a size the files are taken as all different.
fn matches(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    let (n, m) = (am.len(), bm.len());
    if n * m <= 4_000_000 {
        // lcs[i][j]: the longest common subsequence of am[i..] and bm[j..].
        let mut lcs = vec![0u32; (n + 1) * (m + 1)];
        let at = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[at(i, j)] = if am[i] == bm[j] { lcs[at(i + 1, j + 1)] + 1 } else { lcs[at(i + 1, j)].max(lcs[at(i, j + 1)]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if am[i] == bm[j] {
                out.push((head + i, head + j));
                i += 1;
                j += 1;
            } else if lcs[at(i + 1, j)] >= lcs[at(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..tail).map(|k| (a.len() - tail + k, b.len() - tail + k)));
    out
}

fn lines(s: &str) -> Vec<&str> {
    s.split_inclusive('\n').collect()
}

fn push_all(out: &mut String, ls: &[&str]) {
    for l in ls {
        out.push_str(l);
    }
}

/// Lines ending in a newline, for between markers.
fn push_block(out: &mut String, ls: &[&str]) {
    push_all(out, ls);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// One side's change to the base: base lines `from..to` replaced by `with`.
#[derive(Clone, PartialEq)]
struct Hunk<'a> {
    from: usize,
    to: usize,
    with: Vec<&'a str>,
}

/// What changed from `base` to `other`, a hunk each.
fn hunks<'a>(base: &[&'a str], other: &[&'a str]) -> Vec<Hunk<'a>> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut m = matches(base, other);
    m.push((base.len(), other.len()));
    for (mi, mj) in m {
        if mi > i || mj > j {
            out.push(Hunk { from: i, to: mi, with: other[j..mj].to_vec() });
        }
        (i, j) = (mi + 1, mj + 1);
    }
    out
}

/// Base lines `from..to` with `side`'s hunks inside them applied.
fn applied<'a>(base: &[&'a str], from: usize, to: usize, side: &[&Hunk<'a>]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut at = from;
    for h in side {
        out.extend_from_slice(&base[at..h.from]);
        out.extend_from_slice(&h.with);
        at = h.to;
    }
    out.extend_from_slice(&base[at..to]);
    out
}

/// `yours` with what changed from `base` to `upstream`; `label` names upstream at its markers.
/// Changes to different lines both go in, next to each other too; changes to the same lines
/// (or lines added at the same place) differently are a conflict.
pub fn merge3(base: &str, yours: &str, upstream: &str, label: &str) -> Merged {
    let b = lines(base);
    let (o, t) = (lines(yours), lines(upstream));
    let mut all: Vec<(bool, Hunk)> = hunks(&b, &o).into_iter().map(|h| (true, h)).chain(hunks(&b, &t).into_iter().map(|h| (false, h))).collect();
    all.sort_by_key(|(_, h)| (h.from, h.to));
    let mut out = String::new();
    let mut conflicts = 0;
    let mut at = 0;
    let mut k = 0;
    while k < all.len() {
        // A run of hunks that touch each other's lines (or add at the same place).
        let (start, mut end) = (all[k].1.from, all[k].1.to);
        let mut n = k + 1;
        while n < all.len() {
            let h = &all[n].1;
            let touches = h.from < end || (h.from == end && h.from == h.to && start == end);
            if !touches {
                break;
            }
            end = end.max(h.to);
            n += 1;
        }
        push_all(&mut out, &b[at..start]);
        let run = &all[k..n];
        let mine: Vec<&Hunk> = run.iter().filter(|(s, _)| *s).map(|(_, h)| h).collect();
        let theirs: Vec<&Hunk> = run.iter().filter(|(s, _)| !*s).map(|(_, h)| h).collect();
        let (ours_text, theirs_text) = (applied(&b, start, end, &mine), applied(&b, start, end, &theirs));
        if mine.is_empty() || theirs.is_empty() || ours_text == theirs_text {
            push_all(&mut out, if mine.is_empty() { &theirs_text } else { &ours_text });
        } else {
            conflicts += 1;
            push_block(&mut out, &[]);
            out.push_str(OURS);
            out.push('\n');
            push_block(&mut out, &ours_text);
            out.push_str(SEP);
            out.push('\n');
            push_block(&mut out, &theirs_text);
            out.push_str(&format!("{THEIRS} {label}\n"));
        }
        at = end;
        k = n;
    }
    push_all(&mut out, &b[at..]);
    Merged { text: out, conflicts }
}

/// What the merge did to one file of a folder.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Took {
    /// Upstream's change, taken.
    Changed,
    Added,
    Removed,
    /// Both changed it differently: between markers in the file (or, for a file one side
    /// removed, left as yours).
    Conflict,
}

/// Every file under `dir`, by its path inside it.
fn files_in(dir: &Path) -> BTreeSet<PathBuf> {
    fn walk(dir: &Path, rel: &Path, out: &mut BTreeSet<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (p, r) = (e.path(), rel.join(e.file_name()));
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&p, &r, out),
                Ok(t) if t.is_file() => {
                    out.insert(r);
                }
                _ => {}
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(dir, Path::new(""), &mut out);
    out
}

/// Merges `base` → `upstream` into the folder `yours`, file by file; `normal` gives a file's
/// text as it's compared (the forked-from line left out); a file merged line by line is written
/// so, and the caller puts that line back. Returns what changed, a file each.
pub fn merge_folder(base: &Path, yours: &Path, upstream: &Path, label: &str, normal: impl Fn(&Path, &str) -> String) -> Result<Vec<(PathBuf, Took)>> {
    let mut names = files_in(base);
    names.extend(files_in(yours));
    names.extend(files_in(upstream));
    let read = |d: &Path, n: &Path| -> Option<Vec<u8>> { std::fs::read(d.join(n)).ok() };
    let mut out = Vec::new();
    for n in names {
        let (b, o, t) = (read(base, &n), read(yours, &n), read(upstream, &n));
        let text = |v: &Option<Vec<u8>>| v.as_ref().and_then(|v| std::str::from_utf8(v).ok()).map(|s| normal(&n, s));
        let (bt, ot, tt) = (text(&b), text(&o), text(&t));
        // As compared: text with the forked-from line left out, else the bytes.
        let same = |x: &Option<Vec<u8>>, xt: &Option<String>, y: &Option<Vec<u8>>, yt: &Option<String>| match (xt, yt) {
            (Some(a), Some(b)) => a == b,
            _ => x == y,
        };
        let path = yours.join(&n);
        if same(&b, &bt, &t, &tt) || same(&o, &ot, &t, &tt) {
            continue; // Nothing changed upstream, or yours has it already.
        }
        if same(&b, &bt, &o, &ot) {
            // Only upstream changed it: theirs, whole.
            match &t {
                Some(bytes) => {
                    if let Some(d) = path.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
                    out.push((n, if o.is_some() { Took::Changed } else { Took::Added }));
                }
                None => {
                    std::fs::remove_file(&path)?;
                    out.push((n, Took::Removed));
                }
            }
            continue;
        }
        // Both changed it.
        match (&ot, &tt) {
            (Some(ours), Some(theirs)) if o.is_some() && t.is_some() => {
                let m = merge3(bt.as_deref().unwrap_or(""), ours, theirs, label);
                if m.text == *ours {
                    continue;
                }
                // As compared: a forked-from line is the caller's to put back.
                std::fs::write(&path, &m.text).with_context(|| format!("writing {}", path.display()))?;
                out.push((n, if m.conflicts > 0 { Took::Conflict } else { Took::Changed }));
            }
            // Removed on one side, changed on the other; or not text: yours stays.
            _ => out.push((n, Took::Conflict)),
        }
    }
    Ok(out)
}

/// Does a file still have a conflict's markers?
pub fn has_markers(text: &str) -> bool {
    text.lines().any(|l| l == OURS || l.starts_with(&format!("{THEIRS} ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_s_own_change_is_kept() {
        let base = "name: fzf\nversion: 0.75.0\nsummary: a finder\nlicense: MIT\n";
        let yours = "name: fzf\nversion: 0.75.0\nsummary: my finder\nlicense: MIT\n";
        let up = "name: fzf\nversion: 0.76.0\nsummary: a finder\nlicense: MIT\n";
        let m = merge3(base, yours, up, "github:bob/x/packages/fzf@1234567");
        assert_eq!(m, Merged { text: "name: fzf\nversion: 0.76.0\nsummary: my finder\nlicense: MIT\n".into(), conflicts: 0 });
    }

    #[test]
    fn lines_added_on_both_sides() {
        let base = "a\nb\nc\n";
        let yours = "a\nb\nmine\nc\n";
        let up = "first\na\nb\nc\nlast\n";
        assert_eq!(merge3(base, yours, up, "up").text, "first\na\nb\nmine\nc\nlast\n");
        // The same change on both sides is no conflict.
        assert_eq!(merge3(base, "a\nB\nc\n", "a\nB\nc\n", "up"), Merged { text: "a\nB\nc\n".into(), conflicts: 0 });
        // A line changed on one side, a line added after it on the other: both.
        assert_eq!(merge3("a\nb\n", "a\nB\n", "a\nb\nc\n", "up").text, "a\nB\nc\n");
        // Different lines added at the same place: a conflict.
        assert_eq!(merge3("a\nb\n", "a\nX\nb\n", "a\nY\nb\n", "up").conflicts, 1);
        // Nothing changed upstream: yours, whole.
        assert_eq!(merge3(base, yours, base, "up").text, yours);
    }

    #[test]
    fn a_line_both_changed_is_marked() {
        let base = "name: fzf\nversion: 0.75.0\n";
        let m = merge3(base, "name: fzf\nversion: 0.75.1\n", "name: fzf\nversion: 0.76.0\n", "github:bob/x/packages/fzf@1234567");
        assert_eq!(m.conflicts, 1);
        assert_eq!(m.text, "name: fzf\n<<<<<<< your copy\nversion: 0.75.1\n=======\nversion: 0.76.0\n>>>>>>> github:bob/x/packages/fzf@1234567\n");
        assert!(has_markers(&m.text));
        // A last line without a newline still ends before its marker.
        let m = merge3("x", "y", "z", "up");
        assert_eq!(m.text, "<<<<<<< your copy\ny\n=======\nz\n>>>>>>> up\n");
    }

    #[test]
    fn a_folder_merged_file_by_file() {
        let d = std::env::temp_dir().join(format!("nami-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (b, o, t) = (d.join("base"), d.join("yours"), d.join("up"));
        for (dir, pkg, checks, extra) in [
            (&b, "name: fzf\nversion: 1\n", Some("- fzf --version\n"), Some("old patch\n")),
            (&o, "forked-from: github:bob/x/packages/fzf@aaa\nname: fzf\nversion: 1\nflags: [--mine]\n", Some("- fzf --version\n"), Some("old patch\n")),
            (&t, "name: fzf\nversion: 2\n", Some("- fzf --version\n- fzf --help\n"), None),
        ] {
            std::fs::create_dir_all(dir.join("patches")).unwrap();
            std::fs::write(dir.join("package.nami.yaml"), pkg).unwrap();
            if let Some(c) = checks {
                std::fs::write(dir.join("checks.nami.yaml"), c).unwrap();
            }
            if let Some(e) = extra {
                std::fs::write(dir.join("patches/a.patch"), e).unwrap();
            }
        }
        std::fs::write(t.join("patches/b.patch"), "new\n").unwrap();
        let normal = |_: &Path, s: &str| s.lines().filter(|l| !l.starts_with("forked-from:")).map(|l| format!("{l}\n")).collect::<String>();
        let took = merge_folder(&b, &o, &t, "up", normal).unwrap();
        assert_eq!(
            took,
            vec![
                (PathBuf::from("checks.nami.yaml"), Took::Changed),
                (PathBuf::from("package.nami.yaml"), Took::Changed),
                (PathBuf::from("patches/a.patch"), Took::Removed),
                (PathBuf::from("patches/b.patch"), Took::Added),
            ]
        );
        // The version is upstream's, the flag yours (the forked-from line is the caller's).
        assert_eq!(std::fs::read_to_string(o.join("package.nami.yaml")).unwrap(), "name: fzf\nversion: 2\nflags: [--mine]\n");
        assert!(!o.join("patches/a.patch").exists() && o.join("patches/b.patch").is_file());
        // Again, from where forked-from points now: nothing left to take.
        assert!(merge_folder(&t, &o, &t, "up", normal).unwrap().is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
