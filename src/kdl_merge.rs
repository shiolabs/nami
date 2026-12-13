//! KDL files (niri's and zellij's config.kdl) merged setting by setting: a three-way merge of
//! `base` (what both last agreed on), `ours` (the side that wins a setting both changed) and
//! `theirs`. The rules are drift::merge's: one side's change is taken, both sides' changes to
//! different settings are both taken, and where both changed the same setting differently,
//! ours stays and its path is returned as a conflict.
//!
//! A setting is a node: its arguments and properties are one value, its children are
//! settings of their own. Siblings are matched across the three files by:
//!
//! 1. their name, where no file has that name twice among them (`layout`, `gaps`, niri's
//!    binds `Mod+T`, zellij's modes `normal`);
//! 2. else their name and first argument, where that pair is unique in each file
//!    (`spawn-at-startup "waybar"`, `output "eDP-1"`, zellij's `bind "Ctrl g"`);
//! 3. else the whole node, as one setting: added or taken out whole, never merged inside
//!    (niri's `window-rule { ... }` blocks, which have no argument).
//!
//! The result is ours's text with theirs's changes edited into it: ours's comments and layout
//! stay, and a node taken from theirs comes with its own comments. It's read again and
//! checked against the merge; None when it doesn't come out the same, or a file isn't KDL.

use std::collections::HashMap;

use kdl::{KdlDocument, KdlEntry, KdlNode, KdlValue};

pub fn is_kdl(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("kdl"))
}

pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<(String, Vec<Vec<String>>)> {
    let (b, o, t) = (KdlDocument::parse(base).ok()?, KdlDocument::parse(ours).ok()?, KdlDocument::parse(theirs).ok()?);
    let mut m = Merger { ours, theirs, edits: Vec::new(), conflicts: Vec::new() };
    let want = m.list(&mut Vec::new(), Some(b.nodes()), o.nodes(), t.nodes(), None)?;
    let text = m.apply()?;
    let got = KdlDocument::parse(&text).ok()?;
    (got.nodes().iter().map(canon).collect::<Vec<_>>() == want).then_some((text, m.conflicts))
}

// ---------- what a node says, without its layout ----------

/// Its type, arguments and properties.
fn head(n: &KdlNode) -> String {
    let mut s = n.ty().map(|t| format!("({:?})", t.value())).unwrap_or_default();
    for e in n.entries() {
        s.push(' ');
        if let Some(k) = e.name() {
            s += &format!("{:?}=", k.value());
        }
        s += &value(e);
    }
    s
}

fn value(e: &KdlEntry) -> String {
    format!("{}{:?}", e.ty().map(|t| format!("({:?})", t.value())).unwrap_or_default(), e.value())
}

fn canon(n: &KdlNode) -> String {
    let mut s = format!("{:?}{}", n.name().value(), head(n));
    if let Some(c) = n.children() {
        s.push('{');
        for c in c.nodes() {
            s += &canon(c);
            s.push(';');
        }
        s.push('}');
    }
    s
}

/// As a conflict's path says it: `bind "Ctrl g"`.
fn said_value(e: &KdlEntry) -> String {
    match e.value() {
        KdlValue::String(s) => format!("{s:?}"),
        v => v.to_string(),
    }
}

fn first_arg(n: &KdlNode) -> Option<&KdlEntry> {
    n.entries().iter().find(|e| e.name().is_none())
}

// ---------- matching siblings ----------

#[derive(Clone, Copy, PartialEq)]
enum By {
    Name,
    NameArg,
    Whole,
}

fn named<'a>(list: &'a [KdlNode], name: &str) -> Vec<&'a KdlNode> {
    list.iter().filter(|m| m.name().value() == name).collect()
}

fn modes(lists: &[&[KdlNode]]) -> HashMap<String, By> {
    let mut out = HashMap::new();
    for n in lists.iter().flat_map(|l| l.iter()) {
        let name = n.name().value();
        if out.contains_key(name) {
            continue;
        }
        let by = if lists.iter().all(|l| named(l, name).len() <= 1) {
            By::Name
        } else if lists.iter().all(|l| {
            let args: Vec<Option<String>> = named(l, name).iter().map(|m| first_arg(m).map(value)).collect();
            args.iter().enumerate().all(|(i, a)| !args[..i].contains(a))
        }) {
            By::NameArg
        } else {
            By::Whole
        };
        out.insert(name.to_string(), by);
    }
    out
}

/// Each node with its key, and its name as a conflict's path says it.
fn keyed<'a>(list: &'a [KdlNode], modes: &HashMap<String, By>) -> Vec<(String, String, &'a KdlNode)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for n in list {
        let name = n.name().value();
        let (key, said) = match modes.get(name).copied().unwrap_or(By::Whole) {
            By::Name => (name.to_string(), name.to_string()),
            By::NameArg => {
                let arg = first_arg(n);
                (format!("{name}\u{1}{}", arg.map(value).unwrap_or_default()), arg.map_or(name.to_string(), |a| format!("{name} {}", said_value(a))))
            }
            By::Whole => (format!("{name}\u{2}{}", canon(n)), name.to_string()),
        };
        // The same node twice, matched as the first, the second...
        let count = seen.entry(key.clone()).or_insert(0);
        out.push((format!("{key}\u{3}{count}"), said, n));
        *count += 1;
    }
    out
}

fn find<'a>(list: &[(String, String, &'a KdlNode)], key: &str) -> Option<&'a KdlNode> {
    list.iter().find(|(k, _, _)| k == key).map(|(_, _, n)| *n)
}

// ---------- where things are in the text ----------

/// A span without the whitespace KDL counts in it.
fn trimmed(text: &str, at: usize, len: usize) -> (usize, usize) {
    let end = (at + len).min(text.len());
    (at, at + text.get(at..end).map_or(0, |s| s.trim_end().len()))
}

fn span(text: &str, n: &KdlNode) -> (usize, usize) {
    trimmed(text, n.span().offset(), n.span().len())
}

fn entry_span(text: &str, e: &KdlEntry) -> (usize, usize) {
    trimmed(text, e.span().offset(), e.span().len())
}

fn line_start(text: &str, i: usize) -> usize {
    text[..i].rfind('\n').map_or(0, |p| p + 1)
}

fn line_end(text: &str, i: usize) -> usize {
    text[i..].find('\n').map_or(text.len(), |p| i + p)
}

/// The whitespace before `at` on its line, when nothing else is before it there.
fn indent_of(text: &str, at: usize) -> Option<&str> {
    let before = &text[line_start(text, at)..at];
    before.chars().all(char::is_whitespace).then_some(before)
}

/// Whether only a `;` or a comment follows `end` on its line.
fn alone_after(text: &str, end: usize) -> bool {
    let rest = text[end..line_end(text, end)].trim_start();
    let rest = rest.strip_prefix(';').unwrap_or(rest).trim_start();
    rest.is_empty() || rest.starts_with("//")
}

/// A node's text indented from `from` to `to`, line by line after its first.
fn reindent(text: &str, from: &str, to: &str) -> String {
    let mut lines = text.split('\n');
    let mut out = lines.next().unwrap_or_default().to_string();
    for l in lines {
        out.push('\n');
        match l.strip_prefix(from) {
            Some(rest) if !from.is_empty() || !to.is_empty() => {
                out += to;
                out += rest;
            }
            _ => out += l,
        }
    }
    out
}

// ---------- the merge ----------

struct Merger<'a> {
    ours: &'a str,
    theirs: &'a str,
    /// Changes to ours's text: from, to, the new text.
    edits: Vec<(usize, usize, String)>,
    conflicts: Vec<Vec<String>>,
}

impl Merger<'_> {
    /// theirs's node, indented for where it goes in ours.
    fn theirs_text(&self, t: &KdlNode, indent: &str) -> String {
        let (a, b) = span(self.theirs, t);
        reindent(&self.theirs[a..b], indent_of(self.theirs, a).unwrap_or(""), indent)
    }

    fn replace(&mut self, o: &KdlNode, t: &KdlNode) {
        let (a, b) = span(self.ours, o);
        let text = self.theirs_text(t, indent_of(self.ours, a).unwrap_or(""));
        self.edits.push((a, b, text));
    }

    fn delete(&mut self, o: &KdlNode) {
        let (a, b) = span(self.ours, o);
        if indent_of(self.ours, a).is_some() && alone_after(self.ours, b) {
            let end = line_end(self.ours, b);
            self.edits.push((line_start(self.ours, a), (end + 1).min(self.ours.len()), String::new()));
        } else {
            let rest = &self.ours[b..];
            let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            let semi = rest[gap..].starts_with(';') as usize;
            let after = rest[gap + semi..].len() - rest[gap + semi..].trim_start_matches([' ', '\t']).len();
            self.edits.push((a, b + gap + semi + after, String::new()));
        }
    }

    fn insert_after(&mut self, p: &KdlNode, t: &KdlNode) {
        let (a, b) = span(self.ours, p);
        match indent_of(self.ours, a).filter(|_| alone_after(self.ours, b)) {
            Some(indent) => {
                let text = format!("\n{indent}{}", self.theirs_text(t, indent));
                self.edits.push((line_end(self.ours, b), line_end(self.ours, b), text));
            }
            None => {
                let text = format!("; {}", self.theirs_text(t, ""));
                self.edits.push((b, b, text));
            }
        }
    }

    fn insert_before(&mut self, f: &KdlNode, t: &KdlNode) {
        let (a, _) = span(self.ours, f);
        match indent_of(self.ours, a) {
            Some(indent) => {
                let text = format!("{indent}{}\n", self.theirs_text(t, indent));
                self.edits.push((line_start(self.ours, a), line_start(self.ours, a), text));
            }
            None => {
                let text = format!("{}; ", self.theirs_text(t, ""));
                self.edits.push((a, a, text));
            }
        }
    }

    /// Into a list ours has nothing left of: the end of the file, or the block of `parent`.
    fn insert_into(&mut self, parent: Option<&KdlNode>, t: &KdlNode) -> Option<()> {
        let Some(p) = parent else {
            let at = self.ours.len();
            let gap = if self.ours.is_empty() || self.ours.ends_with('\n') { "" } else { "\n" };
            let text = format!("{gap}{}\n", self.theirs_text(t, ""));
            self.edits.push((at, at, text));
            return Some(());
        };
        let (_, b) = span(self.ours, p);
        let close = b.checked_sub(1).filter(|&c| self.ours[c..].starts_with('}'))?;
        match indent_of(self.ours, close) {
            Some(outer) => {
                let indent = format!("{outer}    ");
                let text = format!("{indent}{}\n", self.theirs_text(t, &indent));
                self.edits.push((line_start(self.ours, close), line_start(self.ours, close), text));
            }
            None => {
                let before = self.ours[..close].trim_end();
                let text = if before.ends_with(['{', ';']) { format!(" {} ", self.theirs_text(t, "")) } else { format!("; {} ", self.theirs_text(t, "")) };
                self.edits.push((close, close, text));
            }
        }
        Some(())
    }

    /// ours's entries (arguments and properties) replaced by theirs's.
    fn replace_head(&mut self, o: &KdlNode, t: &KdlNode) -> Option<()> {
        if o.ty().map(|x| x.value()) != t.ty().map(|x| x.value()) {
            return None;
        }
        let name_end = o.name().span().offset() + o.name().span().len();
        let range = |text: &str, n: &KdlNode| match (n.entries().first(), n.entries().last()) {
            (Some(f), Some(l)) => Some((entry_span(text, f).0, entry_span(text, l).1)),
            _ => None,
        };
        match (range(self.ours, o), range(self.theirs, t)) {
            (None, None) => {}
            (None, Some((a, b))) => self.edits.push((name_end, name_end, format!(" {}", &self.theirs[a..b]))),
            (Some((_, b)), None) => self.edits.push((name_end, b, String::new())),
            (Some((oa, ob)), Some((ta, tb))) => self.edits.push((oa, ob, self.theirs[ta..tb].to_string())),
        }
        Some(())
    }

    /// One node both have. Returns what the merged node says.
    fn node(&mut self, path: &mut Vec<String>, b: Option<&KdlNode>, o: &KdlNode, t: &KdlNode) -> Option<String> {
        let (oc, tc) = (canon(o), canon(t));
        if oc == tc {
            return Some(oc);
        }
        let bc = b.map(canon);
        // A block on one side only: the node is one setting.
        if o.children().is_some() != t.children().is_some() {
            return Some(if bc.as_deref() == Some(&oc) {
                self.replace(o, t);
                tc
            } else {
                if bc.as_deref() != Some(&tc) {
                    self.conflicts.push(path.clone());
                }
                oc
            });
        }
        let (oh, th, bh) = (head(o), head(t), b.map(head));
        let h = if oh == th {
            oh
        } else if bh.as_deref() == Some(&oh) {
            self.replace_head(o, t)?;
            th
        } else {
            if bh.as_deref() != Some(&th) {
                self.conflicts.push(path.clone());
            }
            oh
        };
        let mut s = format!("{:?}{h}", o.name().value());
        if let (Some(ok), Some(tk)) = (o.children(), t.children()) {
            let base = b.map(|b| b.children().map_or(&[][..], |c| c.nodes()));
            let items = self.list(path, base, ok.nodes(), tk.nodes(), Some(o))?;
            s.push('{');
            for i in items {
                s += &i;
                s.push(';');
            }
            s.push('}');
        }
        Some(s)
    }

    /// Siblings, merged. Returns what each merged node says, in order.
    fn list(&mut self, path: &mut Vec<String>, base: Option<&[KdlNode]>, ours: &[KdlNode], theirs: &[KdlNode], parent: Option<&KdlNode>) -> Option<Vec<String>> {
        let mut lists = vec![ours, theirs];
        lists.extend(base);
        let modes = modes(&lists);
        let (ok, tk) = (keyed(ours, &modes), keyed(theirs, &modes));
        let bk = base.map(|b| keyed(b, &modes)).unwrap_or_default();
        let mut kept: Vec<Option<String>> = Vec::with_capacity(ok.len());
        for (k, said, o) in &ok {
            path.push(said.clone());
            let b = find(&bk, k);
            let r = match find(&tk, k) {
                Some(t) => Some(self.node(path, b, o, t)?),
                // Only ours has it: added here, or taken out there.
                None => match b {
                    None => Some(canon(o)),
                    Some(b) if canon(b) == canon(o) => {
                        self.delete(o);
                        None
                    }
                    Some(_) => {
                        self.conflicts.push(path.clone());
                        Some(canon(o))
                    }
                },
            };
            path.pop();
            kept.push(r);
        }
        let mut front = Vec::new();
        let mut after: Vec<Vec<String>> = vec![Vec::new(); ok.len()];
        let mut end = Vec::new();
        for (i, (k, said, t)) in tk.iter().enumerate() {
            if find(&ok, k).is_some() {
                continue;
            }
            // Only theirs has it: added there, or taken out here.
            match find(&bk, k) {
                Some(b) if canon(b) == canon(t) => continue,
                Some(_) => {
                    path.push(said.clone());
                    self.conflicts.push(path.clone());
                    path.pop();
                    continue;
                }
                None => {}
            }
            // After the node it follows there, of those ours keeps.
            let anchor = tk[..i].iter().rev().find_map(|(pk, _, _)| ok.iter().position(|(k, _, _)| k == pk).filter(|&j| kept[j].is_some()));
            match (anchor, kept.iter().position(Option::is_some)) {
                (Some(j), _) => {
                    self.insert_after(ok[j].2, t);
                    after[j].push(canon(t));
                }
                (None, Some(f)) => {
                    self.insert_before(ok[f].2, t);
                    front.push(canon(t));
                }
                (None, None) => {
                    self.insert_into(parent, t)?;
                    end.push(canon(t));
                }
            }
        }
        let mut out = front;
        for (k, a) in kept.into_iter().zip(after) {
            out.extend(k);
            out.extend(a);
        }
        out.extend(end);
        Some(out)
    }

    /// ours's text with the edits made; None when two of them overlap.
    fn apply(&mut self) -> Option<String> {
        self.edits.sort_by_key(|(a, b, _)| (*a, *b));
        for w in self.edits.windows(2) {
            if w[0].1 > w[1].0 {
                return None;
            }
        }
        let mut out = self.ours.to_string();
        for (a, b, text) in self.edits.iter().rev() {
            out.replace_range(*a..*b, text);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(c: &[Vec<String>]) -> Vec<String> {
        c.iter().map(|p| p.join(".")).collect()
    }

    const NIRI: &str = r##"// Ada's niri
input {
    keyboard {
        xkb {
            layout "us"
        }
    }
    touchpad {
        tap
        natural-scroll
    }
}

layout {
    gaps 16
    focus-ring {
        width 4
        active-color "#7fc8ff"
    }
}

spawn-at-startup "waybar"
spawn-at-startup "mako"

window-rule {
    match app-id=r#"^firefox$"#
    open-maximized true
}
window-rule {
    match app-id="mpv"
    open-floating true
}

binds {
    // Terminal
    Mod+T { spawn "alacritty"; }
    Mod+Q { close-window; }
    Mod+Shift+Slash { show-hotkey-overlay; }
}
"##;

    #[test]
    fn niri_changes_on_both_sides_are_both_kept() {
        // Here: a wider gap, a new bind. There: a dk layout, mako out, a new window rule,
        // Mod+T to another terminal.
        let ours = NIRI.replace("gaps 16", "gaps 24").replace("    Mod+Q { close-window; }\n", "    Mod+Q { close-window; }\n    Mod+F { maximize-column; }\n");
        let theirs = NIRI
            .replace("layout \"us\"", "layout \"us,dk\"")
            .replace("spawn-at-startup \"mako\"\n", "")
            .replace("    open-floating true\n}\n", "    open-floating true\n}\nwindow-rule {\n    match app-id=\"steam\"\n    open-on-workspace \"games\"\n}\n")
            .replace("spawn \"alacritty\"", "spawn \"ghostty\"");
        let (text, conflicts) = merge(NIRI, &ours, &theirs).unwrap();
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let want = NIRI
            .replace("gaps 16", "gaps 24")
            .replace("    Mod+Q { close-window; }\n", "    Mod+Q { close-window; }\n    Mod+F { maximize-column; }\n")
            .replace("layout \"us\"", "layout \"us,dk\"")
            .replace("spawn-at-startup \"mako\"\n", "")
            .replace("    open-floating true\n}\n", "    open-floating true\n}\nwindow-rule {\n    match app-id=\"steam\"\n    open-on-workspace \"games\"\n}\n")
            .replace("spawn \"alacritty\"", "spawn \"ghostty\"");
        assert_eq!(text, want);
        // Its comments stay.
        assert!(text.starts_with("// Ada's niri\n") && text.contains("    // Terminal\n"));
    }

    #[test]
    fn the_same_setting_changed_on_both_ours_wins_and_its_said() {
        let ours = NIRI.replace("gaps 16", "gaps 24").replace("spawn \"alacritty\"", "spawn \"kitty\"");
        let theirs = NIRI.replace("gaps 16", "gaps 8").replace("spawn \"alacritty\"", "spawn \"ghostty\"").replace("width 4", "width 2");
        let (text, conflicts) = merge(NIRI, &ours, &theirs).unwrap();
        assert_eq!(paths(&conflicts), ["layout.gaps", "binds.Mod+T.spawn"]);
        assert_eq!(text, ours.replace("width 4", "width 2"));
    }

    #[test]
    fn repeated_nodes_by_their_first_argument() {
        let base = "spawn-at-startup \"waybar\"\nspawn-at-startup \"mako\"\n";
        // Here: mako's got an argument; there: a third one.
        let ours = "spawn-at-startup \"waybar\"\nspawn-at-startup \"mako\" \"--verbose\"\n";
        let theirs = "spawn-at-startup \"waybar\"\nspawn-at-startup \"mako\"\nspawn-at-startup \"swayidle\"\n";
        let (text, conflicts) = merge(base, ours, theirs).unwrap();
        assert!(conflicts.is_empty());
        assert_eq!(text, "spawn-at-startup \"waybar\"\nspawn-at-startup \"mako\" \"--verbose\"\nspawn-at-startup \"swayidle\"\n");
        // Both change one: it's named by its argument.
        let theirs = "spawn-at-startup \"waybar\"\nspawn-at-startup \"mako\" \"--quiet\"\n";
        let (_, conflicts) = merge(base, ours, theirs).unwrap();
        assert_eq!(paths(&conflicts), ["spawn-at-startup \"mako\""]);
    }

    #[test]
    fn nodes_without_a_telling_argument_are_matched_whole() {
        // Two window rules: one changed here, another added there.
        let ours = NIRI.replace("open-maximized true", "open-maximized false");
        let theirs = NIRI.replace("    open-floating true\n}\n", "    open-floating true\n}\nwindow-rule {\n    match app-id=\"steam\"\n}\n");
        let (text, conflicts) = merge(NIRI, &ours, &theirs).unwrap();
        assert!(conflicts.is_empty());
        assert_eq!(text, ours.replace("    open-floating true\n}\n", "    open-floating true\n}\nwindow-rule {\n    match app-id=\"steam\"\n}\n"));
        // Taken out there, unchanged here: it goes.
        let theirs = NIRI.replace("window-rule {\n    match app-id=\"mpv\"\n    open-floating true\n}\n", "");
        let (text, _) = merge(NIRI, NIRI, &theirs).unwrap();
        assert_eq!(text, theirs);
    }

    const ZELLIJ: &str = r#"// zellij
theme "dracula"
default_layout "compact"
keybinds {
    normal {
        bind "Ctrl g" { SwitchToMode "locked"; }
    }
    locked {
        bind "Ctrl g" { SwitchToMode "normal"; }
    }
}
plugins {
    tab-bar location="zellij:tab-bar"
}
"#;

    #[test]
    fn zellij_binds_by_their_keys() {
        let ours = ZELLIJ.replace("theme \"dracula\"", "theme \"nord\"");
        let theirs = ZELLIJ.replace("        bind \"Ctrl g\" { SwitchToMode \"locked\"; }\n", "        bind \"Ctrl g\" { SwitchToMode \"locked\"; }\n        bind \"Alt n\" { NewPane; }\n").replace("location=\"zellij:tab-bar\"", "location=\"file:/tab-bar.wasm\"");
        let (text, conflicts) = merge(ZELLIJ, &ours, &theirs).unwrap();
        assert!(conflicts.is_empty());
        assert_eq!(text, theirs.replace("theme \"dracula\"", "theme \"nord\""));
        // A block both had nothing in: what's added there comes in.
        let base = "keybinds {\n}\n";
        let (text, _) = merge(base, "theme \"nord\"\nkeybinds {\n}\n", "keybinds {\n    unbind \"Ctrl q\"\n}\n").unwrap();
        assert_eq!(text, "theme \"nord\"\nkeybinds {\n    unbind \"Ctrl q\"\n}\n");
    }

    #[test]
    fn a_setting_taken_out_on_one_side_and_changed_on_the_other() {
        let ours = ZELLIJ.replace("default_layout \"compact\"\n", "");
        let theirs = ZELLIJ.replace("\"compact\"", "\"default\"");
        let (text, conflicts) = merge(ZELLIJ, &ours, &theirs).unwrap();
        assert_eq!(paths(&conflicts), ["default_layout"]);
        assert_eq!(text, ours);
    }

    #[test]
    fn kdl_2_and_one_line_blocks() {
        let base = "input { touchpad { tap; natural-scroll; }; }\nprefer-no-csd #true\n";
        let ours = "input { touchpad { tap; }; }\nprefer-no-csd #true\n";
        let theirs = "input { touchpad { tap; natural-scroll; dwt; }; }\nprefer-no-csd #false\n";
        let (text, conflicts) = merge(base, ours, theirs).unwrap();
        assert!(conflicts.is_empty());
        assert_eq!(KdlDocument::parse(&text).unwrap().nodes().iter().map(canon).collect::<Vec<_>>(), KdlDocument::parse("input { touchpad { tap; dwt; }; }\nprefer-no-csd #false\n").unwrap().nodes().iter().map(canon).collect::<Vec<_>>());
    }

    #[test]
    fn what_isnt_kdl_isnt_merged() {
        assert!(merge("a 1\n", "a {", "a 2\n").is_none());
        assert!(is_kdl(".config/niri/config.kdl") && is_kdl(".config/zellij/config.KDL") && !is_kdl(".config/kdl"));
    }
}
