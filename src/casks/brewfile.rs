//! A tap's file (a cask's or a formula's, Ruby) with only the lines for this computer: the
//! blocks that pick by system or processor (`on_macos do`, `on_linux do`, `on_arm do`,
//! `on_intel do`, `on_system :linux, macos: … do`, `if OS.mac? && Hardware::CPU.arm?` with its
//! `elsif` and `else`, a line ending in `if OS.linux?`) become the lines they pick. Nothing is
//! run: a condition that asks anything else leaves its whole block as it was, for the reader to
//! refuse. Blocks are told by their indent, as every formatted file has them.

use super::Platform;

/// What a condition says here: None when it asks something nami can't tell from the text.
fn holds(cond: &str, here: &Platform) -> Option<bool> {
    let toks = words(cond)?;
    let mut i = 0;
    let v = either(&toks, &mut i, here, 0)?;
    (i == toks.len()).then_some(v)
}

fn words(cond: &str) -> Option<Vec<String>> {
    let (mut out, mut w) = (Vec::new(), String::new());
    let mut chars = cond.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() || "_:.?".contains(c) {
            w.push(c);
            continue;
        }
        if !w.is_empty() {
            out.push(std::mem::take(&mut w));
        }
        match c {
            ' ' | '\t' => {}
            '(' | ')' | '!' => out.push(c.to_string()),
            '&' | '|' if chars.next_if_eq(&c).is_some() => out.push(if c == '&' { "and" } else { "or" }.into()),
            _ => return None,
        }
    }
    if !w.is_empty() {
        out.push(w);
    }
    Some(out)
}

fn either(t: &[String], i: &mut usize, here: &Platform, depth: usize) -> Option<bool> {
    let mut v = both(t, i, here, depth)?;
    while t.get(*i).is_some_and(|w| w == "or") {
        *i += 1;
        v |= both(t, i, here, depth)?;
    }
    Some(v)
}

fn both(t: &[String], i: &mut usize, here: &Platform, depth: usize) -> Option<bool> {
    let mut v = one(t, i, here, depth)?;
    while t.get(*i).is_some_and(|w| w == "and") {
        *i += 1;
        v &= one(t, i, here, depth)?;
    }
    Some(v)
}

fn one(t: &[String], i: &mut usize, here: &Platform, depth: usize) -> Option<bool> {
    if depth > 8 {
        return None;
    }
    let w = t.get(*i)?;
    *i += 1;
    Some(match w.as_str() {
        "!" | "not" => !one(t, i, here, depth + 1)?,
        "(" => {
            let v = either(t, i, here, depth + 1)?;
            if t.get(*i)? != ")" {
                return None;
            }
            *i += 1;
            v
        }
        "OS.mac?" => !here.linux,
        "OS.linux?" => here.linux,
        "Hardware::CPU.arm?" | "Hardware::CPU.arm64?" | "Hardware::CPU.physical_cpu_arm64?" => here.arm,
        "Hardware::CPU.intel?" | "Hardware::CPU.x86_64?" => !here.arm,
        "Hardware::CPU.is_64_bit?" | "true" => true,
        "Hardware::CPU.is_32_bit?" | "Hardware::CPU.in_rosetta2?" | "build.head?" | "false" => false,
        _ => return None,
    })
}

/// What a block's first line picks by: Some(None) when it picks, but by something unknown.
fn picks(t: &str, here: &Platform) -> Option<Option<bool>> {
    match t {
        "on_macos do" => return Some(Some(!here.linux)),
        "on_linux do" => return Some(Some(here.linux)),
        "on_arm do" => return Some(Some(here.arm)),
        "on_intel do" => return Some(Some(!here.arm)),
        _ => {}
    }
    if let Some(args) = t.strip_prefix("on_system ").and_then(|r| r.strip_suffix(" do")) {
        let linux = args.split(',').any(|a| a.trim() == ":linux");
        // (`macos: :sonoma_or_newer` picks a Mac by its macOS.)
        return Some(if here.linux { Some(linux) } else if args.contains("macos:") { None } else { Some(false) });
    }
    if let Some(c) = t.strip_prefix("if ") {
        return Some(holds(c, here));
    }
    t.strip_prefix("unless ").map(|c| holds(c, here).map(|v| !v))
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

/// Where a here-document that starts on `t` ends: the line that is only this word.
fn heredoc(t: &str) -> Option<String> {
    let rest = t.split_once("<<~").or_else(|| t.split_once("<<-"))?.1;
    let word: String = rest.trim_start_matches(['"', '\'']).chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    (!word.is_empty()).then_some(word)
}

fn picked<'a>(lines: &[&'a str], here: &Platform, out: &mut Vec<&'a str>, depth: usize) {
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim();
        if let Some(end) = heredoc(t).filter(|_| !t.starts_with('#')) {
            out.push(l);
            i += 1;
            while i < lines.len() {
                out.push(lines[i]);
                i += 1;
                if lines[i - 1].trim() == end {
                    break;
                }
            }
            continue;
        }
        let Some(first) = picks(t, here).filter(|_| depth < 16) else {
            // One line for one system: `depends_on "x" if OS.linux?`.
            let cut = [" if ", " unless "].iter().find_map(|k| t.rsplit_once(k).map(|(a, c)| (a, c, *k == " unless ")));
            match cut.filter(|(_, c, _)| !t.starts_with('#') && (c.contains("OS.") || c.contains("Hardware::"))).and_then(|(a, c, not)| Some((a, holds(c, here)? != not))) {
                Some((_, false)) => {}
                Some((a, true)) => {
                    let at = indent(l);
                    out.push(&l[..at + a.trim_end().len()]);
                }
                None => out.push(l),
            }
            i += 1;
            continue;
        };
        // Its branches: from each of its own `elsif` and `else` to the next, to its `end`.
        let at = indent(l);
        let mut marks = vec![(i, first)];
        let mut j = i + 1;
        let mut skip_to: Option<String> = None;
        let end = loop {
            let Some(m) = lines.get(j) else { break None };
            let mt = m.trim();
            if let Some(w) = &skip_to {
                if mt == w {
                    skip_to = None;
                }
            } else if indent(m) == at && !mt.is_empty() {
                if mt == "end" {
                    break Some(j);
                }
                if mt == "else" {
                    marks.push((j, Some(true)));
                } else if let Some(c) = mt.strip_prefix("elsif ") {
                    marks.push((j, holds(c, here)));
                }
            } else {
                skip_to = heredoc(mt).filter(|_| !mt.starts_with('#'));
            }
            j += 1;
        };
        let Some(end) = end else {
            out.extend(&lines[i..]);
            return;
        };
        let taken = marks.iter().position(|(_, v)| *v != Some(false));
        match taken.map(|n| (n, marks[n].1)) {
            None => {}
            Some((n, Some(_))) => {
                let to = marks.get(n + 1).map_or(end, |m| m.0);
                picked(&lines[marks[n].0 + 1..to], here, out, depth + 1);
            }
            Some((_, None)) => out.extend(&lines[i..=end]),
        }
        i = end + 1;
    }
}

/// `text` as this computer reads it. The steps of a cask that are only for another system
/// (`postflight do` around `if OS.mac?`) leave nothing, so the empty block goes too.
pub fn for_here(text: &str, here: &Platform) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::with_capacity(lines.len());
    picked(&lines, here, &mut out, 0);
    let mut kept: Vec<&str> = Vec::with_capacity(out.len());
    let mut i = 0;
    while i < out.len() {
        let t = out[i].trim();
        if t.contains("flight") && t.ends_with(" do") {
            let next = out[i + 1..].iter().position(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).map(|n| i + 1 + n);
            if let Some(n) = next.filter(|&n| out[n].trim() == "end" && indent(out[n]) == indent(out[i])) {
                i = n + 1;
                continue;
            }
        }
        kept.push(out[i]);
        i += 1;
    }
    let mut s = kept.join("\n");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: Platform = Platform { arm: false, macos: (0, 0), linux: true };
    const MAC: Platform = Platform { arm: true, macos: (15, 0), linux: false };

    #[test]
    fn conditions() {
        for (c, linux, mac) in [
            ("OS.mac?", Some(false), Some(true)),
            ("OS.linux? && Hardware::CPU.intel?", Some(true), Some(false)),
            ("OS.linux? and Hardware::CPU.arm? and Hardware::CPU.is_64_bit?", Some(false), Some(false)),
            ("!OS.mac? || (Hardware::CPU.arm? && OS.mac?)", Some(true), Some(true)),
            ("MacOS.version >= :sonoma", None, None),
            ("build.with? \"x\"", None, None),
            ("OS.mac? &&", None, None),
            ("OS.mac? OS.linux?", None, None),
        ] {
            assert_eq!(holds(c, &LINUX), linux, "{c}");
            assert_eq!(holds(c, &MAC), mac, "{c}");
        }
        assert_eq!(holds(&"(".repeat(5000), &LINUX), None);
    }

    #[test]
    fn this_computers_lines() {
        let text = "class A < Formula\n  version \"1\"\n\n  on_macos do\n    url \"mac\"\n  end\n\n  on_linux do\n    if Hardware::CPU.intel? && Hardware::CPU.is_64_bit?\n      url \"linux-x86\"\n      def install\n        bin.install \"a\"\n      end\n    end\n    if Hardware::CPU.arm?\n      url \"linux-arm\"\n    end\n  end\n  depends_on \"x\" if OS.linux?\n  depends_on \"y\" unless OS.linux?\n  if OS.mac?\n    z\n  elsif OS.linux?\n    w\n  else\n    v\n  end\nend\n";
        assert_eq!(for_here(text, &LINUX), "class A < Formula\n  version \"1\"\n\n\n      url \"linux-x86\"\n      def install\n        bin.install \"a\"\n      end\n  depends_on \"x\"\n    w\nend\n");
        assert!(for_here(text, &MAC).contains("url \"mac\"") && !for_here(text, &MAC).contains("linux"));
    }

    #[test]
    fn what_it_cant_tell_stays() {
        let text = "  if MacOS.version >= :sonoma\n    a\n  else\n    b\n  end\n  if OS.mac?\n    c\n";
        assert_eq!(for_here(text, &LINUX), text);
        // A here-document's lines aren't the file's.
        let doc = "  def caveats\n    <<~EOS\n      if OS.mac?\n    EOS\n  end\n";
        assert_eq!(for_here(doc, &LINUX), doc);
    }

    #[test]
    fn steps_for_a_mac_leave_nothing() {
        let cask = "cask \"a\" do\n  postflight do\n    if OS.mac?\n      system_command \"/usr/bin/xattr\"\n    end\n  end\n  postflight_steps do\n    on_macos do\n      run \"x\"\n    end\n  end\n  binary \"a\"\nend\n";
        assert_eq!(for_here(cask, &LINUX), "cask \"a\" do\n  binary \"a\"\nend\n");
    }
}
