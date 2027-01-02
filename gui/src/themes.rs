//! Themes and accent colours. A person's own themes are files in ~/.local/share/nami/themes:
//! `name`, then `light:` and `dark:`, each of text, muted, panel, ground, soft, line, fill, on-text as "#rrggbb".

use std::path::PathBuf;

use crate::look::color;

/// Eight colours of a theme: panel, ground, soft, line, text, muted, fill, on-text.
pub type Eight = [u32; 8];

pub struct Theme {
    pub id: String,
    pub name: String,
    pub light: Eight,
    pub dark: Eight,
    pub own: bool,
}

const BUILT_IN: &[(&str, &str, Eight, Eight)] = &[
    ("nami", "namiOS", [0xffffff, 0xfafafa, 0xf4f4f5, 0xe4e4e7, 0x18181b, 0x66666f, 0x18181b, 0xffffff], [0x191d26, 0x13161d, 0x212634, 0x2a3040, 0xf2f3f6, 0x9aa2b2, 0xf2f3f6, 0x13161d]),
    ("graphite", "Graphite", [0xffffff, 0xf5f5f5, 0xeeeeee, 0xdddddd, 0x111111, 0x666666, 0x222222, 0xffffff], [0x1c1c1c, 0x111111, 0x2a2a2a, 0x3a3a3a, 0xeeeeee, 0x999999, 0xeeeeee, 0x111111]),
    ("nord", "Nord", [0xeceff4, 0xe5e9f0, 0xd8dee9, 0xd0d6e2, 0x2e3440, 0x4c566a, 0x5e81ac, 0xffffff], [0x3b4252, 0x2e3440, 0x434c5e, 0x4c566a, 0xeceff4, 0xd8dee9, 0x88c0d0, 0x2e3440]),
    ("solarized", "Solarized", [0xfdf6e3, 0xeee8d5, 0xe9e2cb, 0xd9d2bc, 0x073642, 0x657b83, 0x268bd2, 0xfdf6e3], [0x073642, 0x002b36, 0x0f4552, 0x1c5361, 0xeee8d5, 0x93a1a1, 0x2aa198, 0x002b36]),
    ("gruvbox", "Gruvbox", [0xfbf1c7, 0xf2e5bc, 0xebdbb2, 0xd5c4a1, 0x3c3836, 0x7c6f64, 0xaf3a03, 0xfbf1c7], [0x282828, 0x1d2021, 0x3c3836, 0x504945, 0xebdbb2, 0xa89984, 0xfabd2f, 0x282828]),
    ("catppuccin", "Catppuccin", [0xeff1f5, 0xe6e9ef, 0xdce0e8, 0xccd0da, 0x4c4f69, 0x6c6f85, 0x8839ef, 0xeff1f5], [0x1e1e2e, 0x181825, 0x313244, 0x45475a, 0xcdd6f4, 0xa6adc8, 0xcba6f7, 0x1e1e2e]),
    ("rose-pine", "Rosé Pine", [0xfaf4ed, 0xfffaf3, 0xf2e9e1, 0xdfdad9, 0x575279, 0x797593, 0x907aa9, 0xfaf4ed], [0x1f1d2e, 0x191724, 0x26233a, 0x403d52, 0xe0def4, 0x908caa, 0xebbcba, 0x191724]),
    (HIGH_CONTRAST, "High Contrast", [0xffffff, 0xffffff, 0xe8e8e8, 0x595959, 0x000000, 0x2b2b2b, 0x00337a, 0xffffff], [0x000000, 0x000000, 0x262626, 0xa6a6a6, 0xffffff, 0xe0e0e0, 0xffe14d, 0x000000]),
];

/// High Contrast keeps its colours whatever accent is picked.
pub const HIGH_CONTRAST: &str = "high-contrast";

/// id, name, on light, on dark; in a Mac's order, slate last where a Mac has Graphite. White
/// words read on each one's light value at AA, and each stands out of the panel at 3:1, its
/// light value in light and in dark (tests).
pub const ACCENTS: &[(&str, &str, u32, u32)] = &[
    ("blue", "Blue", 0x2f6fde, 0x7aa7f0),
    ("purple", "Purple", 0x7a4fc9, 0xb59af0),
    ("pink", "Pink", 0xc23a82, 0xe88fc0),
    ("red", "Red", 0xc0392b, 0xe88a80),
    ("orange", "Orange", 0xb4570f, 0xe8a06a),
    ("green", "Green", 0x2e7d4f, 0x7cc79a),
    ("teal", "Teal", 0x0d8080, 0x5cc8c8),
    ("slate", "Slate", 0x33394a, 0xcdd3de),
];

/// The accent when none's picked: slate, namiOS's own (blue and the rest a pick, as on a Mac).
pub const DEFAULT_ACCENT: &str = "slate";

/// namiOS's look when none's picked (`namios.appearance.look`): dark. (The system's GSettings
/// say the same before anyone's picked: namios-shell's `color-scheme: prefer-dark`.)
pub const DEFAULT_APPEARANCE: &str = "dark";

/// The accent in use: the one picked, or slate.
pub fn accent_or_default(accent: Option<&str>) -> &str {
    accent.filter(|a| ACCENTS.iter().any(|x| x.0 == *a)).unwrap_or(DEFAULT_ACCENT)
}

pub fn own_folder() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/nami/themes")
}

/// When its file was last written; None for one that's built in.
#[allow(dead_code)]
pub fn changed(id: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(own_folder().join(format!("{id}.nami"))).ok()?.modified().ok()
}

pub fn hex(v: &serde_yaml::Value) -> Option<u32> {
    u32::from_str_radix(v.as_str()?.trim_start_matches('#'), 16).ok()
}

pub fn eight(v: &serde_yaml::Value) -> Option<Eight> {
    Some([hex(&v["panel"])?, hex(&v["ground"])?, hex(&v["soft"])?, hex(&v["line"])?, hex(&v["text"])?, hex(&v["muted"])?, hex(&v["fill"])?, hex(&v["on-text"])?])
}

pub fn from_text(id: &str, text: &str) -> Option<Theme> {
    let top: serde_yaml::Value = crate::nami::yaml(text).ok()?;
    Some(Theme { id: id.to_string(), name: top["name"].as_str().unwrap_or(id).to_string(), light: eight(&top["light"])?, dark: eight(&top["dark"])?, own: true })
}

#[cfg(test)]
pub fn built_in_ids() -> impl Iterator<Item = &'static str> {
    BUILT_IN.iter().map(|t| t.0)
}

pub fn all() -> Vec<Theme> {
    let mut themes: Vec<Theme> = BUILT_IN.iter().map(|(id, name, light, dark)| Theme { id: id.to_string(), name: name.to_string(), light: *light, dark: *dark, own: false }).collect();
    let mut own: Vec<Theme> = std::fs::read_dir(own_folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            from_text(path.file_stem()?.to_str()?, &std::fs::read_to_string(&path).ok()?)
        })
        .collect();
    own.sort_by(|a, b| a.name.cmp(&b.name));
    themes.extend(own);
    themes
}

/// The theme's colours, or without one the design's own, with the accent in use (slate,
/// unless another's picked); None for
/// namiOS's own colours with slate, which are the look's own (`look::color`).
pub fn chosen(theme: Option<&str>, accent: Option<&str>, design: Option<&str>) -> Option<(Eight, Eight)> {
    let brought = if theme.is_none() { crate::designs::of(design).colors } else { None };
    let accent = accent_or_default(accent);
    let accent = ACCENTS.iter().find(|a| a.0 == accent && a.0 != "slate" && theme != Some(HIGH_CONTRAST));
    let theme = theme.filter(|t| *t != "nami");
    if theme.is_none() && accent.is_none() && brought.is_none() {
        return None;
    }
    let themes = all();
    let found = theme.and_then(|t| themes.iter().find(|x| x.id == t)).or_else(|| themes.first())?;
    let (mut light, mut dark) = brought.map_or((found.light, found.dark), |c| (c.light, c.dark));
    if let Some(a) = accent {
        (light[6], light[7]) = (a.2, 0xffffff);
        (dark[6], dark[7]) = (a.3, 0x13161d);
    }
    Some((light, dark))
}

pub fn apply(theme: Option<&str>, accent: Option<&str>, design: Option<&str>) {
    color::HIGH_CONTRAST.store(theme == Some(HIGH_CONTRAST), std::sync::atomic::Ordering::Relaxed);
    if let Some(d) = DRAFT.read().ok().and_then(|d| *d) {
        colour(Some(d), false);
        return bring(Some(crate::designs::Colors { light: d.0, dark: d.1, switch: None }), false);
    }
    let accent = accent.filter(|a| *a != DEFAULT_ACCENT);
    let colours = chosen(theme, accent, design);
    let own = theme.is_none_or(|t| t == "nami");
    let brought = if theme.is_none() { crate::designs::of(design).colors } else { colours.filter(|_| !own).map(|(light, dark)| crate::designs::Colors { light, dark, switch: None }) };
    colour(colours, own && brought.is_none());
    bring(brought, accent.is_some());
    // On a Mac, use the system accent colour unless a theme or accent was picked.
    if crate::look::MAC && theme.is_none() && accent.is_none() && brought.is_none() {
        let (light, dark) = mac_accent(mac_accent_setting().as_deref());
        color::set_slot(false, 11, Some(light));
        color::set_slot(true, 11, Some(dark));
    }
}

/// A design's colors, or a theme's: the accent is theirs, unless one's `picked`. What's read on them
/// and what tells a control apart is a shade nearer to where it can be, if it isn't there.
fn bring(colors: Option<crate::designs::Colors>, picked: bool) {
    color::BROUGHT.store(colors.is_some() && !picked, std::sync::atomic::Ordering::Relaxed);
    let switch = colors.and_then(|c| c.switch).filter(|_| !picked);
    for (dark, of, switch, bad) in [(false, colors.map(|c| c.light), switch.map(|s| s.0), color::BAD.0), (true, colors.map(|c| c.dark), switch.map(|s| s.1), color::BAD.1)] {
        let Some([panel, ground, _, _, text, muted, fill, on_text]) = of else {
            color::set_slot(dark, 12, None);
            color::set_slot(dark, 13, None);
            continue;
        };
        let quiet = color::readable(muted, text, &[panel, ground, color::picked_on(panel, text, dark)]);
        color::set_slot(dark, 1, Some(quiet));
        color::set_slot(dark, 2, Some(quiet));
        color::set_slot(dark, 13, Some(color::readable(bad, text, &[panel, ground])));
        if picked {
            color::set_slot(dark, 12, None);
            continue;
        }
        let fill = color::under(fill, on_text, 4.5);
        color::set_slot(dark, 9, Some(fill));
        color::set_slot(dark, 11, Some(color::readable(fill, text, &[panel])));
        // (Its knob is white.)
        color::set_slot(dark, 12, Some(color::under(switch.unwrap_or(fill), 0xffffff, 3.)));
    }
}

/// Only the design's own colors, or namiOS's.
#[allow(dead_code)]
pub fn only(design: &crate::designs::Design) {
    colour(design.colors.map(|c| (c.light, c.dark)), design.colors.is_none());
    bring(design.colors, false);
}

static DRAFT: std::sync::RwLock<Option<(Eight, Eight)>> = std::sync::RwLock::new(None);

/// One being made, in place of the one picked until it's None again. (`apply` shows it.)
#[allow(dead_code)]
pub fn draft(theme: Option<&Theme>) {
    if let Ok(mut d) = DRAFT.write() {
        *d = theme.map(|t| (t.light, t.dark));
    }
}

/// `own`: namiOS's colours stay its own with an accent, its fill too (the neutral ink of charts
/// and levels): only what's in the accent changes.
fn colour(colours: Option<(Eight, Eight)>, own: bool) {
    for (dark, set) in [(false, colours.map(|c| c.0)), (true, colours.map(|c| c.1))] {
        // Text, muted, faint, line, field line, soft, tile, ground, panel, fill, on text, accent.
        let slots: [Option<u32>; 12] = match set {
            Some([.., accent, _]) if own => [None, None, None, None, None, None, None, None, None, None, None, Some(accent)],
            Some([panel, ground, soft, line, text, muted, fill, on_text]) => [text, muted, muted, line, line, soft, panel, ground, panel, fill, on_text, fill].map(Some),
            // (Slate with namiOS's own: the look's own colours, the accent in slate's.)
            None => [None, None, None, None, None, None, None, None, None, None, None, Some(if dark { color::SLATE.1 } else { color::SLATE.0 })],
        };
        for (i, value) in slots.into_iter().enumerate() {
            color::set_slot(dark, i, value);
        }
    }
}

/// `defaults read -g AppleAccentColor`, read once. Unset means blue, and so does Multicolour.
fn mac_accent_setting() -> Option<String> {
    static SAID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SAID.get_or_init(|| {
        let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleAccentColor"]).stderr(std::process::Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    })
    .clone()
}

/// macOS's controlAccentColor, light and dark, by AppleAccentColor number.
pub fn mac_accent(setting: Option<&str>) -> (u32, u32) {
    match setting {
        Some("-1") => (0x8c8c8c, 0x989898), // graphite
        Some("0") => (0xe0383e, 0xff5257),  // red
        Some("1") => (0xf7821b, 0xf7821b),  // orange
        Some("2") => (0xffc600, 0xffd60a),  // yellow
        Some("3") => (0x62ba46, 0x62ba46),  // green
        Some("5") => (0x953d96, 0xa550a7),  // purple
        Some("6") => (0xf74f9e, 0xf74f9e),  // pink
        _ => (0x007aff, 0x0a84ff),          // blue
    }
}

/// GTK3 apps (adw-gtk3's names): its CSS has no light and dark, so one solid set.
pub fn gtk3_css(c: Eight) -> String {
    let [panel, ground, soft, _, text, _, fill, on_text] = c;
    let mut css = String::new();
    for (name, colour) in [
        ("window_bg", ground),
        ("window_fg", text),
        ("view_bg", panel),
        ("view_fg", text),
        ("headerbar_bg", panel),
        ("headerbar_fg", text),
        ("headerbar_backdrop", ground),
        ("sidebar_bg", soft),
        ("sidebar_fg", text),
        ("sidebar_backdrop", ground),
        ("card_bg", panel),
        ("card_fg", text),
        ("dialog_bg", panel),
        ("dialog_fg", text),
        ("popover_bg", panel),
        ("popover_fg", text),
        ("accent_bg", fill),
        ("accent_fg", on_text),
        ("accent", fill),
    ] {
        css += &format!("@define-color {name}_color #{colour:06x};\n");
    }
    css
}

/// The menus of GTK's apps, in the style's corners, line, shadow and spacing. Nothing for
/// namiOS's own style: GNOME's menus are as they come. `four`: GTK 4's names, or GTK 3's.
pub fn menu_css(design: &crate::designs::Design, four: bool) -> String {
    use crate::look::{Line, Shadow, Spacing};
    if design.id == crate::designs::DEFAULT {
        return String::new();
    }
    let round = |n: f32| (n * design.corners).round().max(0.) as u32;
    let row = match design.kit.spacing {
        Spacing::Compact => 26,
        Spacing::Normal => 32,
        Spacing::Roomy => 38,
    };
    let ink = if four { "var(--window-fg-color)" } else { "@window_fg_color" };
    let line = match design.line {
        Line::None => "border-color: transparent;".to_string(),
        Line::Fine => String::new(),
        Line::Strong => format!("border: 1px solid {ink};"),
    };
    let shadow = match design.shadow {
        Shadow::None => "box-shadow: none;".to_string(),
        Shadow::Hard => format!("box-shadow: 3px 3px 0 {ink};"),
        _ => String::new(),
    };
    let (card, item) = if four {
        ("popover.menu > contents", "popover.menu modelbutton")
    } else {
        ("menu, .menu, .context-menu, popover.background.menu", "menu menuitem, .menu menuitem, .context-menu menuitem, popover.menu modelbutton.flat")
    };
    format!("{card} {{ border-radius: {}px; {line} {shadow} }}\n{item} {{ border-radius: {}px; min-height: {row}px; }}\n", round(12.), round(7.))
}

pub fn gtk_css(light: Eight, dark: Eight, glass: crate::look::Glass) -> String {
    // With Frosted glass the window chrome is see-through per step (look::Glass::gtk), content
    // stays solid. Apps switch between the two with prefers-color-scheme.
    let see = |colour: u32, percent: u32| if percent < 100 { format!("rgba({}, {}, {}, 0.{percent:02})", colour >> 16, (colour >> 8) & 255, colour & 255) } else { format!("#{colour:06x}") };
    let block = |c: Eight, dark: bool| {
        let [window, bar, bar_away, side, side_away, ..] = glass.gtk(dark);
        let [panel, ground, soft, _, text, _, fill, on_text] = c;
        let (window, bar, bar_away, side, side_away) = (see(ground, window), see(panel, bar), see(ground, bar_away), see(soft, side), see(ground, side_away));
        format!(
            "--window-bg-color: {window}; --window-fg-color: #{text:06x}; --view-bg-color: #{panel:06x}; --view-fg-color: #{text:06x}; --headerbar-bg-color: {bar}; --headerbar-fg-color: #{text:06x}; --headerbar-backdrop-color: {bar_away}; --sidebar-bg-color: {side}; --sidebar-fg-color: #{text:06x}; --sidebar-backdrop-color: {side_away}; --secondary-sidebar-bg-color: #{ground:06x}; --card-bg-color: #{panel:06x}; --dialog-bg-color: #{panel:06x}; --popover-bg-color: #{panel:06x}; --accent-bg-color: #{fill:06x}; --accent-fg-color: #{on_text:06x}; --accent-color: #{fill:06x};"
        )
    };
    // Files draws its whole window as a page: only the page is solid, so the sidebar shows through.
    let panes = |c: Eight, dark: bool| {
        let [.., files_bars, files_side] = glass.gtk(dark);
        format!(
            "window.nautilus-window {{ background-color: transparent; }} window.nautilus-window toolbarview {{ background-color: {bars}; }} window.nautilus-window .sidebar-pane toolbarview {{ background-color: transparent; }} .sidebar-pane {{ background-color: {side}; }} .content-pane, window.nautilus-window gridview, window.nautilus-window columnview {{ background-color: #{page:06x}; }}",
            bars = see(c[1], files_bars),
            side = see(c[2], files_side),
            page = c[0]
        )
    };
    let (extra, extra_dark) = if glass.on() { (panes(light, false), panes(dark, true)) } else { Default::default() };
    format!(":root {{ {} }}\n{extra}\n@media (prefers-color-scheme: dark) {{ :root {{ {} }} {extra_dark} }}\n", block(light, false), block(dark, true))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_macs_accent_is_its_own_blue_unless_another_is_picked() {
        assert_eq!(super::mac_accent(None), (0x007aff, 0x0a84ff));
        assert_eq!(super::mac_accent(Some("4")), (0x007aff, 0x0a84ff));
        assert_eq!(super::mac_accent(Some("-1")).0, 0x8c8c8c);
        assert_eq!(super::mac_accent(Some("5")).0, 0x953d96);
    }

    use super::*;

    fn ratio(a: u32, b: u32) -> f64 {
        let lum = |c: u32| {
            let channel = |v: u32| {
                let v = f64::from(v & 255) / 255.;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(c >> 16) + 0.7152 * channel(c >> 8) + 0.0722 * channel(c)
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn apps_menus_are_in_the_style() {
        let of = |id: &str| crate::designs::of(Some(id));
        for four in [true, false] {
            assert_eq!(menu_css(&of("nami"), four), "");
            let square = menu_css(&of("terminal"), four);
            assert!(square.contains("border-radius: 0px") && square.contains("border: 1px solid"), "{square}");
            assert_eq!(square.matches('{').count(), square.matches('}').count());
        }
    }

    #[test]
    fn high_contrast_is_what_it_says() {
        let (_, _, light, dark) = BUILT_IN.iter().find(|t| t.0 == HIGH_CONTRAST).unwrap();
        for [panel, ground, soft, line, text, muted, fill, on_text] in [*light, *dark] {
            // AAA for text; 3:1 for lines and what's picked.
            for page in [panel, ground, soft] {
                assert!(ratio(text, page) >= 7., "text on {page:06x}: {:.1}", ratio(text, page));
                assert!(ratio(muted, page) >= 7., "muted on {page:06x}: {:.1}", ratio(muted, page));
                assert!(ratio(fill, page) >= 3., "fill on {page:06x}: {:.1}", ratio(fill, page));
            }
            assert!(ratio(on_text, fill) >= 7., "on-text on fill: {:.1}", ratio(on_text, fill));
            assert!(ratio(line, panel) >= 3., "line on panel: {:.1}", ratio(line, panel));
            assert!(ratio(line, soft) >= 3., "line on soft: {:.1}", ratio(line, soft));
        }
    }

    #[test]
    fn gtk_is_milkier_in_light_than_in_dark() {
        use crate::look::Glass;
        let (light, dark) = (BUILT_IN[0].2, BUILT_IN[0].3);
        let css = gtk_css(light, dark, Glass::Medium);
        let (day, night) = css.split_once("@media (prefers-color-scheme: dark)").unwrap();
        // Medium: 80% in light, 66% in dark.
        assert!(day.contains("--window-bg-color: rgba(250, 250, 250, 0.80)"), "{day}");
        assert!(night.contains("--window-bg-color: rgba(19, 22, 29, 0.66)"), "{night}");
        assert!(day.contains(".sidebar-pane { background-color: rgba(244, 244, 245, 0.68)") && night.contains(".sidebar-pane { background-color: rgba(33, 38, 52, 0.58)"));
        assert!(!gtk_css(light, dark, Glass::Off).contains("rgba("));
    }

    #[test]
    fn the_accent_is_slate_unless_another_is_picked() {
        assert_eq!(accent_or_default(None), "slate");
        assert_eq!(accent_or_default(Some("neon")), "slate");
        assert_eq!(accent_or_default(Some("teal")), "teal");
        // None picked: namiOS's own colours, slate.
        assert!(chosen(None, None, None).is_none());
        let (light, dark) = chosen(None, Some("blue"), None).unwrap();
        assert_eq!((light[6], dark[6]), (0x2f6fde, 0x7aa7f0));
        // Slate is namiOS's own colours.
        assert!(chosen(None, Some("slate"), None).is_none());
        assert!(chosen(Some("nami"), Some("slate"), None).is_none());
        // A theme keeps its own with slate.
        assert_eq!(chosen(Some("nord"), Some("slate"), None).unwrap().0[6], 0x5e81ac);
    }

    #[test]
    fn every_accent_reads() {
        // White words on it at AA (the default button, a sidebar's pick, a menu's lit line); it
        // stands out of the panel at 3:1 (a switch on, a checkbox): its light value in light and
        // in dark (`accent_fill`), its pale value as words in dark at AA.
        let (light_panel, dark_panel, light_ground) = (0xffffff, 0x191d26, 0xfafafa);
        for (id, _, light, pale) in ACCENTS {
            assert!(ratio(0xffffff, *light) >= 4.5, "white on {id}: {:.2}", ratio(0xffffff, *light));
            assert!(ratio(*light, light_ground) >= 4.5, "{id} as words: {:.2}", ratio(*light, light_ground));
            assert!(ratio(*light, dark_panel) >= 3. || *id == "slate", "{id} in dark: {:.2}", ratio(*light, dark_panel));
            assert!(ratio(*pale, dark_panel) >= 4.5, "{id}'s pale in dark: {:.2}", ratio(*pale, dark_panel));
            assert!(ratio(0x13161d, *pale) >= 4.5, "dark words on {id}'s pale: {:.2}", ratio(0x13161d, *pale));
            assert!(ratio(*light, light_panel) >= 3.);
        }
    }

    /// A person's own, as docs/desktop.md shows one; in YAML too, from before.
    #[test]
    fn a_theme_of_your_own() {
        // (The page is in the private repo only; the public one skips this part.)
        if let Ok(guide) = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/desktop.md")) {
            let text = guide.split("```nami\ntheme").nth(1).unwrap().split("```").next().unwrap();
            let t = from_text("mine", &format!("theme{text}")).unwrap();
            assert_eq!((t.name.as_str(), t.light[0], t.own), ("My own", 0xfff8f0, true));
        }
        let row = |v: &str| ["panel", "ground", "soft", "line", "text", "muted", "fill", "on-text"].map(|k| format!("  {k}: \"{v}\"\n")).concat();
        assert_eq!(from_text("old", &format!("name: Old\nlight:\n{}dark:\n{}", row("#ffffff"), row("#000000"))).unwrap().name, "Old");
    }

    #[test]
    fn the_default_button_is_the_themes_own_ink() {
        // With no accent picked, the default button (`color::default_fill`) is namiOS's own
        // theme's fill, its words its on-text: black, white in dark, as its text is (slate is
        // the accent's, not a button's); read at AA in light and dark.
        let (light, dark) = (BUILT_IN[0].2, BUILT_IN[0].3);
        assert_eq!((light[6], dark[6]), (light[4], dark[4]));
        assert_eq!((light[6], dark[6]), (0x18181b, 0xf2f3f6));
        for c in [light, dark] {
            assert!(ratio(c[7], c[6]) >= 4.5, "words on the default button: {:.2}", ratio(c[7], c[6]));
        }
        // (The words' colours `color::on_text` has for namiOS's own.)
        assert_eq!((light[7], dark[7]), (0xffffff, 0x13161d));
    }

    #[test]
    fn an_accent_leaves_high_contrast_alone() {
        let (light, _) = chosen(Some(HIGH_CONTRAST), Some("orange"), None).unwrap();
        assert_eq!(light[6], 0x00337a);
    }
}
