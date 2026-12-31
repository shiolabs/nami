//! Designs: what surfaces are made of, their line and shadow, how round corners are, and the
//! letters. A theme has the colors, and either goes with any of the other. A component says which
//! part is which (`fill surface`), never this, so each goes with every design. A person's own are
//! files in ~/.local/share/nami/designs.

use std::path::PathBuf;
use std::sync::RwLock;

use crate::look::{Buttons, Fields, Kit, Lists, Motion, Sliders, Spacing, Switches};
pub use crate::look::{Line, Shadow};
use crate::themes::{Eight, eight, hex};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Surface {
    /// Frosted, as much as Frosted glass in Appearance says.
    Glass,
    /// Clear glass that bends what's behind it (Glass in Appearance).
    Clear,
    Solid,
}

/// A design's own colors, in light and in dark; a theme or an accent that's picked goes first.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Colors {
    pub light: Eight,
    pub dark: Eight,
    /// A switch that's on, where it isn't the accent.
    pub switch: Option<(u32, u32)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Design {
    pub id: String,
    pub name: String,
    pub surface: Surface,
    pub line: Line,
    pub shadow: Shadow,
    /// Of the rounding a part has: 1 is namiOS's own, 0 square.
    pub corners: f32,
    pub font: String,
    pub headings: String,
    pub kit: Kit,
    pub colors: Option<Colors>,
    /// A picture's path, where the person hasn't picked one.
    pub wallpaper: Option<String>,
}

pub const DEFAULT: &str = "nami";
const FONT: &str = "Geist";

/// Its fonts are in fonts/ (`FONTS`).
fn built_in() -> Vec<Design> {
    BUILT_IN.iter().filter_map(|(id, text)| from_text(id, text)).collect()
}

const BUILT_IN: &[(&str, &str)] = &[
    (DEFAULT, "design \"nami\" {\n\tsurface glass\n}\n"),
    ("cupertino", include_str!("designs/cupertino.nami")),
    ("material", include_str!("designs/material.nami")),
    ("scandi", include_str!("designs/scandi.nami")),
    ("minimal", include_str!("designs/minimal.nami")),
    ("paper", include_str!("designs/paper.nami")),
    ("terminal", include_str!("designs/terminal.nami")),
    ("bauhaus", include_str!("designs/bauhaus.nami")),
    ("instrument", include_str!("designs/instrument.nami")),
    ("indigo", include_str!("designs/indigo.nami")),
    ("poster", include_str!("designs/poster.nami")),
    ("workstation", include_str!("designs/workstation.nami")),
    ("clay", include_str!("designs/clay.nami")),
    ("blueprint", include_str!("designs/blueprint.nami")),
    ("crystal", include_str!("designs/crystal.nami")),
];

/// The fonts of those above, beside Geist.
#[allow(dead_code)]
pub const FONTS: [&[u8]; 30] = [
    include_bytes!("../fonts/GeistMono-Regular.otf"),
    include_bytes!("../fonts/GeistMono-Medium.ttf"),
    include_bytes!("../fonts/GeistMono-SemiBold.ttf"),
    include_bytes!("../fonts/Figtree-Regular.ttf"),
    include_bytes!("../fonts/Figtree-Medium.ttf"),
    include_bytes!("../fonts/Figtree-SemiBold.ttf"),
    include_bytes!("../fonts/HankenGrotesk-Regular.ttf"),
    include_bytes!("../fonts/HankenGrotesk-Medium.ttf"),
    include_bytes!("../fonts/HankenGrotesk-SemiBold.ttf"),
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../fonts/Roboto-Regular.ttf"),
    include_bytes!("../fonts/Roboto-Medium.ttf"),
    include_bytes!("../fonts/Roboto-Bold.ttf"),
    include_bytes!("../fonts/Jost-Regular.ttf"),
    include_bytes!("../fonts/Jost-Medium.ttf"),
    include_bytes!("../fonts/Jost-SemiBold.ttf"),
    include_bytes!("../fonts/Barlow-Regular.ttf"),
    include_bytes!("../fonts/Barlow-Medium.ttf"),
    include_bytes!("../fonts/Barlow-SemiBold.ttf"),
    include_bytes!("../fonts/BricolageGrotesque-Regular.ttf"),
    include_bytes!("../fonts/BricolageGrotesque-Medium.ttf"),
    include_bytes!("../fonts/BricolageGrotesque-Bold.ttf"),
    include_bytes!("../fonts/Nunito-Regular.ttf"),
    include_bytes!("../fonts/Nunito-SemiBold.ttf"),
    include_bytes!("../fonts/Nunito-Bold.ttf"),
    include_bytes!("../fonts/WorkSans-Regular.ttf"),
    include_bytes!("../fonts/WorkSans-Medium.ttf"),
    include_bytes!("../fonts/WorkSans-SemiBold.ttf"),
];

/// Titles only, so one weight.
#[allow(dead_code)]
pub const SERIF: &[u8] = include_bytes!("../fonts/SourceSerif4-Semibold.ttf");

#[allow(dead_code)]
pub fn fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    FONTS.into_iter().chain([SERIF]).map(std::borrow::Cow::Borrowed).collect()
}

pub fn own_folder() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/nami/designs")
}

/// When its file was last written; None for one that's built in.
#[allow(dead_code)]
pub fn changed(id: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(own_folder().join(format!("{id}.nami"))).ok()?.modified().ok()
}

/// What a design's file has, beside its name.
const KEYS: [&str; 15] = ["surface", "line", "shadow", "corners", "font", "headings", "buttons", "switches", "sliders", "fields", "lists", "spacing", "motion", "colors", "wallpaper"];

/// None if it isn't one. What a file leaves out is namiOS's own.
pub fn from_text(id: &str, text: &str) -> Option<Design> {
    let top: serde_yaml::Value = crate::nami::yaml(text).ok()?;
    if KEYS.iter().all(|k| top.get(*k).is_none()) {
        return None;
    }
    // (`none` reads as null, which isn't the same as nothing said.)
    let word = |k: &str| match top.get(k) {
        Some(serde_yaml::Value::Null) => Some("none"),
        v => v.and_then(|v| v.as_str()),
    };
    let surface = match top["surface"].as_str() {
        Some("glass") | None => Surface::Glass,
        Some("clear") => Surface::Clear,
        Some("solid") => Surface::Solid,
        _ => return None,
    };
    let line = match word("line") {
        Some("fine") | None => Line::Fine,
        Some("none") => Line::None,
        Some("strong") => Line::Strong,
        _ => return None,
    };
    let shadow = match word("shadow") {
        Some("soft") | None => Shadow::Soft,
        Some("none") => Shadow::None,
        Some("deep") => Shadow::Deep,
        Some("hard") => Shadow::Hard,
        _ => return None,
    };
    let corners = match &top["corners"] {
        serde_yaml::Value::Null => 1.,
        v => v.as_f64().filter(|c| (0. ..=2.).contains(c))? as f32,
    };
    let font = top["font"].as_str().unwrap_or(FONT);
    macro_rules! of {
        ($kind:ident, $key:literal) => { word($key).map_or(Some($kind::default()), $kind::of)? };
    }
    let kit = Kit {
        buttons: of!(Buttons, "buttons"),
        switches: of!(Switches, "switches"),
        sliders: of!(Sliders, "sliders"),
        fields: of!(Fields, "fields"),
        lists: of!(Lists, "lists"),
        spacing: of!(Spacing, "spacing"),
        motion: of!(Motion, "motion"),
    };
    let colors = match &top["colors"] {
        serde_yaml::Value::Null => None,
        c => Some(Colors { light: eight(&c["light"])?, dark: eight(&c["dark"])?, switch: hex(&c["light"]["switch"]).zip(hex(&c["dark"]["switch"])) }),
    };
    let wallpaper = top["wallpaper"].as_str().map(String::from);
    Some(Design { kit, colors, wallpaper, id: id.into(), name: top["name"].as_str().unwrap_or(id).into(), surface, line, shadow, corners, font: font.into(), headings: top["headings"].as_str().unwrap_or(font).into() })
}

pub fn all() -> Vec<Design> {
    let mut own: Vec<Design> = std::fs::read_dir(own_folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| from_text(f.path().file_stem()?.to_str()?, &std::fs::read_to_string(f.path()).ok()?))
        .collect();
    own.sort_by(|a, b| a.name.cmp(&b.name));
    built_in().into_iter().chain(own).collect()
}

static NOW: RwLock<Option<Design>> = RwLock::new(None);

/// The one in use: the one picked, or namiOS's own.
pub fn now() -> Design {
    NOW.read().ok().and_then(|d| d.clone()).unwrap_or_else(|| built_in()[0].clone())
}

pub fn set(design: Option<Design>) {
    let d = design.as_ref().unwrap_or(&built_in()[0]).clone();
    crate::look::set_design(d.corners, d.line, d.shadow, &d.font, &d.headings);
    crate::look::set_kit(d.kit);
    if let Ok(mut now) = NOW.write() {
        *now = design;
    }
}

pub fn apply(picked: Option<&str>) {
    set(Some(of(picked)));
}

fn by_id(id: &str) -> Option<Design> {
    built_in().into_iter().find(|d| d.id == id).or_else(|| all().into_iter().find(|d| d.id == id))
}

static DRAFT: RwLock<Option<Design>> = RwLock::new(None);

/// One being made, in place of the one picked until it's None again. (`apply` shows it.)
#[allow(dead_code)]
pub fn draft(design: Option<Design>) {
    if let Ok(mut d) = DRAFT.write() {
        *d = design;
    }
}

/// The one picked, or namiOS's own.
pub fn of(picked: Option<&str>) -> Design {
    DRAFT.read().ok().and_then(|d| d.clone()).or_else(|| picked.and_then(by_id)).unwrap_or_else(|| built_in()[0].clone())
}

/// Everything as in another design while it's held, its colors too: for what's built meanwhile,
/// such as a picture of one beside the others.
#[allow(dead_code)]
pub struct AsIf(crate::look::color::Kept, Option<Design>);

#[allow(dead_code)]
pub fn as_if(design: &Design) -> AsIf {
    let had = AsIf(crate::look::color::keep(), NOW.read().ok().and_then(|d| d.clone()));
    set(Some(design.clone()));
    crate::themes::only(design);
    had
}

impl Drop for AsIf {
    fn drop(&mut self) {
        set(self.1.take());
        crate::look::color::put_back(&self.0);
    }
}

/// Whether nothing moves: by the setting, or by a design without motion.
pub fn still(picked: Option<&str>, setting: bool) -> bool {
    setting || of(picked).kit.motion == Motion::None
}

/// Whether surfaces are solid: by Reduce transparency, or by a design that isn't glass.
pub fn solid(picked: Option<&str>, reduce: Option<bool>) -> bool {
    reduce == Some(true) || of(picked).surface == Surface::Solid
}

#[allow(dead_code)]
impl Design {
    pub fn built_in(&self) -> bool {
        built_in().iter().any(|d| d.id == self.id)
    }

    /// Its file.
    pub fn text(&self) -> String {
        let surface = match self.surface { Surface::Glass => "glass", Surface::Clear => "clear", Surface::Solid => "solid" };
        let line = match self.line { Line::None => "none", Line::Fine => "fine", Line::Strong => "strong" };
        let shadow = match self.shadow { Shadow::None => "none", Shadow::Soft => "soft", Shadow::Deep => "deep", Shadow::Hard => "hard" };
        let quoted = |s: &str| s.replace(['"', '\\', '{', '}'], "");
        let k = self.kit;
        let words = [("buttons", k.buttons.word()), ("switches", k.switches.word()), ("sliders", k.sliders.word()), ("fields", k.fields.word()), ("lists", k.lists.word()), ("spacing", k.spacing.word()), ("motion", k.motion.word())];
        let words: String = words.iter().map(|(key, word)| format!("\t{key} {word}\n")).collect();
        let wallpaper = self.wallpaper.as_deref().map(|w| format!("\twallpaper \"{}\"\n", quoted(w))).unwrap_or_default();
        let colors = self.colors.map(|c| {
            let look = |name: &str, [panel, ground, soft, line, text, muted, fill, on_text]: Eight, switch: Option<u32>| {
                let all = [("panel", panel), ("ground", ground), ("soft", soft), ("line", line), ("text", text), ("muted", muted), ("fill", fill), ("on-text", on_text)];
                let lines: String = all.into_iter().chain(switch.map(|s| ("switch", s))).map(|(key, c)| format!("\t\t\t{key} \"#{c:06x}\"\n")).collect();
                format!("\t\t{name} {{\n{lines}\t\t}}\n")
            };
            format!("\tcolors {{\n{}{}\t}}\n", look("light", c.light, c.switch.map(|s| s.0)), look("dark", c.dark, c.switch.map(|s| s.1)))
        }).unwrap_or_default();
        format!("design \"{}\" {{\n\tsurface {surface}\n\tline {line}\n\tshadow {shadow}\n\tcorners {}\n\tfont \"{}\"\n\theadings \"{}\"\n{words}{wallpaper}{colors}}}\n", quoted(&self.name), self.corners, quoted(&self.font), quoted(&self.headings))
    }

    pub fn fill(&self) -> gpui::Rgba {
        use crate::look::{Pane, color, frosted};
        if self.surface == Surface::Solid { gpui::rgb(color::panel()) } else { frosted(color::panel(), Pane::Panel) }
    }

    pub fn edge(&self) -> gpui::Rgba {
        crate::look::line_as(self.line, crate::look::glass_rim())
    }

    /// Under a small surface.
    #[allow(dead_code)]
    pub fn shadow(&self) -> Vec<gpui::BoxShadow> {
        let one = |c: u32, down: f32, blur: f32| gpui::BoxShadow { color: gpui::rgba(c).into(), offset: gpui::point(gpui::px(0.), gpui::px(down)), blur_radius: gpui::px(blur), spread_radius: gpui::px(0.), inset: false };
        crate::look::shadow_as(self.shadow, vec![one(0x0f172a1c, 1., 2.), one(0x0f172a24, 3., 8.)])
    }

    /// A box's corners. A circle is a form, not a corner: it stays one in each design.
    pub fn round(&self, radius: f32, size: Option<(f32, f32)>) -> f32 {
        if size.is_some_and(|(w, h)| w == h && radius >= w / 2.) { radius } else { radius * self.corners }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_stays_one_in_each_design() {
        for d in built_in() {
            assert_eq!(d.round(40., Some((80., 80.))), 40.);
        }
        let of = |id: &str| by_id(id).unwrap().round(18., Some((120., 36.)));
        assert_eq!((of("nami"), of("terminal")), (18., 0.));
    }

    /// (The look is one for the whole program, and the other tests have it: this has a program of its own.)
    #[test]
    fn a_look_is_put_back() {
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["another_design_is_put_back", "--ignored", "--nocapture"]).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    #[ignore = "a_look_is_put_back runs it"]
    fn another_design_is_put_back() {
        let had = (crate::look::kit(), crate::look::color::accent_fill());
        {
            let _as = as_if(&by_id("material").unwrap());
            assert_eq!((crate::look::kit().switches, crate::look::color::accent_fill()), (Switches::Outlined, 0x6750a4));
        }
        assert_eq!((crate::look::kit(), crate::look::color::accent_fill()), had);
    }

    #[test]
    fn what_is_written_reads_the_same() {
        for d in built_in() {
            assert_eq!(from_text(&d.id, &d.text()), Some(d));
        }
    }

    #[test]
    fn a_file_says_what_differs() {
        let d = from_text("x", "design \"X\" {\n\tline none\n\tshadow none\n}\n").unwrap();
        assert_eq!((d.line, d.shadow), (Line::None, Shadow::None));
        let d = from_text("mine", "design \"Mine\" {\n\tsurface solid\n\tline strong\n\tcorners 0.5\n\tfont \"Inter\"\n}\n").unwrap();
        assert_eq!((d.name.as_str(), d.surface, d.line, d.shadow, d.corners, d.headings.as_str()), ("Mine", Surface::Solid, Line::Strong, Shadow::Soft, 0.5, "Inter"));
        assert!(from_text("x", "design \"X\" {\n\tcorners 9\n}\n").is_none());
        assert!(from_text("x", "design \"X\" {\n\tsurface wood\n}\n").is_none());
        assert!(from_text("x", "theme \"X\" {\n\tlight {\n\t\tpanel \"#ffffff\"\n\t}\n}\n").is_none());
    }

    #[test]
    fn each_is_a_design_and_its_words_can_be_read() {
        let all = built_in();
        assert_eq!(all.len(), BUILT_IN.len());
        let light = |c: u32| [16, 8, 0].iter().zip([0.2126, 0.7152, 0.0722]).map(|(s, w)| { let v = f64::from(c >> s & 0xff) / 255.; w * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }).sum::<f64>() + 0.05;
        let apart = |a: u32, b: u32| (light(a) / light(b)).max(light(b) / light(a));
        for d in &all {
            let Some(c) = d.colors else { continue };
            for [panel, ground, _, _, text, muted, fill, on_text] in [c.light, c.dark] {
                // (What `accent_fill` is, and what's on it.)
                for (what, a, b) in [("text", text, panel), ("text on ground", text, ground), ("muted", muted, panel), ("muted on ground", muted, ground), ("on-text", on_text, fill), ("the accent on ground", fill, ground)] {
                    assert!(apart(a, b) >= 4.5, "{}: {what} {:.2}", d.name, apart(a, b));
                }
            }
        }
    }

    /// (With the text system namiOS has: a Mac's is its own.)
    #[cfg(target_os = "linux")]
    #[test]
    fn each_ones_fonts_are_here() {
        let all = built_in();
        let system = gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Geist");
        use gpui::PlatformTextSystem;
        system.add_fonts([std::borrow::Cow::Borrowed(&include_bytes!("../fonts/Geist-Regular.ttf")[..])].into_iter().chain(fonts()).collect()).unwrap();
        for f in all.iter().flat_map(|d| [&d.font, &d.headings]) {
            assert!(system.font_id(&gpui::font(f.clone())).is_ok(), "{f}");
        }
    }
}
