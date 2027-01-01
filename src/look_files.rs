//! `nami check` on the desktop's designs and themes (nami/gui/src/designs.rs and themes.rs read them).

use crate::config::{Diagnostic, Severity};
use serde_yaml::Value;

const COLORS: [&str; 8] = ["panel", "ground", "soft", "line", "text", "muted", "fill", "on-text"];
/// Each word of a design that takes one of a few.
const WORDS: [(&str, &[&str]); 10] = [
    ("surface", &["glass", "clear", "solid"]),
    ("line", &["none", "fine", "strong"]),
    ("shadow", &["none", "soft", "deep", "hard"]),
    ("buttons", &["soft", "tonal", "outlined", "plain"]),
    ("switches", &["compact", "wide", "outlined", "square"]),
    ("sliders", &["knob", "thick", "bar", "thin"]),
    ("fields", &["boxed", "filled", "line"]),
    ("lists", &["grouped", "separate", "plain"]),
    ("spacing", &["compact", "normal", "roomy"]),
    ("motion", &["none", "calm", "springy"]),
];

/// Where `key` is, in `section` if one's given.
fn line_of(text: &str, section: Option<&str>, key: &str) -> usize {
    let first = |l: &str| l.split_whitespace().next().unwrap_or_default().to_string();
    let from = section.and_then(|s| text.lines().position(|l| first(l) == s)).unwrap_or(0);
    text.lines().enumerate().skip(from + 1).find(|(_, l)| first(l) == key).map_or(from + 1, |(n, _)| n + 1)
}

fn color(v: &Value) -> Option<u32> {
    let hex = v.as_str()?.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    u32::from_str_radix(hex, 16).ok()
}

/// WCAG 2's contrast ratio.
fn contrast(a: u32, b: u32) -> f64 {
    let light = |c: u32| {
        let part = |shift: u32| {
            let v = f64::from(c >> shift & 0xff) / 255.;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The eight colors of light and of dark, that each is one, and that text can be read on them.
/// `more`: what may be there too.
fn colors(takes: &str, all: &Value, text: &str, more: &[&str], say: &mut impl FnMut(usize, Severity, String)) {
    let keys = |v: &Value| v.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str().map(String::from)).collect::<Vec<_>>();
    for look in ["light", "dark"] {
        let of = &all[look];
        if of.is_null() {
            say(1, Severity::Error, format!("{takes} {look}, with {}", COLORS.join(", ")));
            continue;
        }
        for key in keys(of).iter().filter(|k| !COLORS.contains(&k.as_str()) && !more.contains(&k.as_str())) {
            say(line_of(text, Some(look), key), Severity::Error, format!("{look} has no {key}: it takes {}", COLORS.join(", ")));
        }
        for key in COLORS.iter().filter(|k| color(&of[**k]).is_none()) {
            say(line_of(text, Some(look), key), Severity::Error, if of[*key].is_null() { format!("{look} takes {key} too") } else { format!("{look}'s {key} is a color such as \"#1f2937\"") });
        }
        for (on, under) in [("text", "panel"), ("text", "ground"), ("muted", "panel"), ("on-text", "fill")] {
            if let (Some(a), Some(b)) = (color(&of[on]), color(&of[under])) {
                let ratio = contrast(a, b);
                if ratio < 4.5 {
                    say(line_of(text, Some(look), on), Severity::Warning, format!("{look}'s {on} on {under} has a contrast of {:.1}:1; text reads well from 4.5:1", (ratio * 10.).floor() / 10.));
                }
            }
        }
    }
}

pub fn problems(kind: &str, text: &str) -> Vec<Diagnostic> {
    let top: Value = match crate::yaml_text::from_str(text) {
        Ok(v) => v,
        Err(m) => return vec![Diagnostic { line: m.line, column: m.column, severity: Severity::Error, message: m.message, hint: m.hint }],
    };
    let mut out = Vec::new();
    let mut say = |line: usize, severity: Severity, message: String| out.push(Diagnostic { line, column: 0, severity, message, hint: None });
    let keys = |v: &Value| v.as_mapping().into_iter().flatten().filter_map(|(k, _)| k.as_str().map(String::from)).collect::<Vec<_>>();
    if ["style", "design"].contains(&kind) {
        for key in keys(&top) {
            let (at, v) = (line_of(text, None, &key), &top[key.as_str()]);
            // (`none` reads as null.)
            let word = if v.is_null() { Some("none") } else { v.as_str() };
            if let Some((_, words)) = WORDS.iter().find(|(k, _)| *k == key) {
                if !word.is_some_and(|w| words.contains(&w)) {
                    say(at, Severity::Error, format!("{key} is one of {}", words.join(", ")));
                }
            } else if key == "corners" {
                if !v.as_f64().is_some_and(|c| (0. ..=2.).contains(&c)) {
                    say(at, Severity::Error, "corners is a number from 0 (square) to 2".into());
                }
            } else if ["font", "headings"].contains(&key.as_str()) {
                if v.as_str().is_none_or(str::is_empty) {
                    say(at, Severity::Error, format!("{key} is a font's name in quotes"));
                }
            } else if key == "wallpaper" {
                if v.as_str().is_none_or(str::is_empty) {
                    say(at, Severity::Error, "wallpaper is a picture's path in quotes".into());
                }
            } else if key == "colors" {
                colors("colors take", v, text, &["switch"], &mut say);
            } else if key != "name" {
                say(at, Severity::Error, format!("a style has no {key}: it takes {}, corners, font, headings, colors and wallpaper", WORDS.map(|w| w.0).join(", ")));
            }
        }
        return out;
    }
    for key in keys(&top).iter().filter(|k| !["name", "light", "dark"].contains(&k.as_str())) {
        say(line_of(text, None, key), Severity::Error, format!("a theme has no {key}: it takes light and dark"));
    }
    colors("a theme takes", &top, text, &[], &mut say);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_design_takes_the_words_it_has() {
        assert!(problems("style", "style \"A\" {\n\tsurface solid\n\tline none\n\tshadow none\n\tcorners 0.5\n\tfont \"Inter\"\n}\n").is_empty());
        let wrong: Vec<_> = problems("style", "style \"A\" {\n\tsurface wood\n\tcorners 9\n\tglow 2\n}\n").into_iter().map(|d| (d.line, d.message)).collect();
        assert_eq!(wrong[0], (2, "surface is one of glass, clear, solid".into()));
        assert_eq!((wrong[1].0, wrong[2].0, wrong.len()), (3, 4, 3));
        let wrong = problems("style", "style \"A\" {\n\tswitches round\n\tcolors {\n\t\tlight {\n\t\t\ttext \"grey\"\n\t\t}\n\t}\n}\n");
        assert_eq!((wrong[0].line, wrong[0].message.as_str()), (2, "switches is one of compact, wide, outlined, square"));
        assert!(wrong.iter().any(|d| d.line == 5 && d.message.contains("such as")) && wrong.iter().any(|d| d.message.starts_with("colors take dark")));
    }

    /// Every word the desktop reads, and each design it has.
    #[test]
    fn namios_own_designs_have_nothing_wrong() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/gui/src/designs");
        let mut seen = 0;
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let wrong: Vec<_> = problems("style", &std::fs::read_to_string(f.path()).unwrap()).into_iter().map(|d| (d.line, d.message)).collect();
            assert!(wrong.is_empty(), "{:?}: {wrong:?}", f.path());
            seen += 1;
        }
        assert!(seen >= 4);
    }

    #[test]
    fn a_theme_takes_eight_colors_that_can_be_read() {
        let look = |name: &str, muted: &str| format!("\t{name} {{\n\t\ttext \"#18181b\"\n\t\tmuted \"{muted}\"\n\t\tpanel \"#ffffff\"\n\t\tground \"#fafafa\"\n\t\tsoft \"#f4f4f5\"\n\t\tline \"#e4e4e7\"\n\t\tfill \"#18181b\"\n\t\ton-text \"#ffffff\"\n\t}}\n");
        let of = |a: String| problems("theme", &format!("theme \"A\" {{\n{a}}}\n"));
        assert!(of(look("light", "#71717a") + &look("dark", "#71717a")).is_empty());
        let pale = of(look("light", "#71717a") + &look("dark", "#bbbbbb"));
        assert_eq!((pale.len(), pale[0].line, matches!(pale[0].severity, Severity::Warning)), (1, 14, true), "{}", pale[0].message);
        assert!(of(look("light", "grey") + &look("dark", "#71717a"))[0].message.contains("such as"));
        assert!(of(look("light", "#71717a"))[0].message.contains("takes dark"));
    }
}
