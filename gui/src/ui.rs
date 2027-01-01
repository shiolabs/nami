//! The window's pieces: the shared look (look.rs), and nami-gui's own.

use gpui::prelude::*;
use crate::look::Press;
use gpui::{Div, ElementId, FontWeight, InteractiveElement, ParentElement, Stateful, Styled, div, rgb};
use crate::look::px;
use crate::look::text;

pub use crate::look::*;

/// Settings' buttons are the desktop panels' push buttons, not the installer's bordered one.
pub fn button(id: &'static str, label: impl Into<gpui::SharedString>, primary: bool, enabled: bool) -> Stateful<Div> {
    push_button(id, label, primary, enabled)
}

/// A checkbox: ticked, the accent with a white tick, as a Mac's.
pub fn tick(id: ElementId, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(18.))
        .flex_none()
        .rounded(crate::look::round(shape::SMALL))
        .border_1()
        .border_color(if on { rgb(color::accent_fill()) } else { color::switch_off() })
        .when(on, |d| d.bg(rgb(color::accent_fill())))
        .when(!on, |d| d.bg(rgb(color::panel())))
        .text_color(rgb(color::on_accent()))
        .text_size(px(text::META))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .press()
        .child(if on { "✓" } else { "" })
}

/// One of a few options, each its own module: a title, a line about it, and whether it's picked.
pub fn choice(id: impl Into<ElementId>, title: impl Into<gpui::SharedString>, about: impl Into<gpui::SharedString>, picked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .gap(px(12.))
        .items_start()
        .p(px(shape::MODULE_INSET))
        .rounded(crate::look::round(shape::MODULE))
        .border_1()
        .border_color(if picked { rgb(color::accent_fill()) } else { color::module_line() })
        .bg(color::module())
        .shadow(module_edge())
        .cursor_pointer()
        .when(!picked, |d| d.hover(|s| s.border_color(color::switch_off())))
        .press_row()
        .child(
            div()
                .mt(px(2.))
                .size(px(16.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(if picked { rgb(color::accent_fill()) } else { color::switch_off() })
                .when(picked, |d| d.bg(rgb(color::accent_fill())))
                .flex()
                .items_center()
                .justify_center()
                .when(picked, |d| d.child(div().size(px(6.)).rounded_full().bg(rgb(color::on_accent())))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(about.into())),
        )
}

/// A small grey button in a group's line ("Connect", "Forget"), a step darker while `on`.
/// Never the accent: that's for the screen's default `main_button`.
pub fn pill(id: ElementId, label: impl Into<gpui::SharedString>, on: bool) -> Stateful<Div> {
    let b = push_button(id, label, false, true);
    if on { b.bg(color::round_off()).font_weight(FontWeight::SEMIBOLD) } else { b }
}

/// A switch's look (the caller handles the press); on, the accent fades in as the knob slides.
pub fn switch_look(id: impl Into<gpui::SharedString>, on: bool) -> Div {
    crate::look::switch_drawn(id.into(), on, color::switch_off())
}

thread_local! {
    /// Where each pop-up was last drawn, by its id: what its menu opens under.
    static POPUPS: std::cell::RefCell<std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// A pop-up button for picking one of many; a press opens its menu under it (`popup_at`).
pub fn popup(id: impl Into<gpui::SharedString>, label: impl Into<gpui::SharedString>) -> Stateful<Div> {
    let id = id.into();
    let key = id.to_string();
    div()
        .id(ElementId::Name(id))
        .relative()
        .flex_none()
        .h(px(shape::PUSH))
        .pl(px(10.))
        .pr(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(crate::look::round(shape::ROW))
        .bg(color::push())
        .text_size(px(text::CALLOUT))
        .cursor_pointer()
        .hover(|s| s.bg(color::round_off()))
        .press_row()
        .child(label.into())
        .child(crate::icons::glyph("chevrons-up-down", 12., color::muted()))
        .child(gpui::canvas(move |bounds, _, _| POPUPS.with(|p| p.borrow_mut().insert(key.clone(), bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
}

/// Where the pop-up by `id` is, for its menu; where it was pressed, if it's not been drawn.
pub fn popup_at(id: &str, pressed: gpui::Point<gpui::Pixels>) -> gpui::Bounds<gpui::Pixels> {
    POPUPS.with(|p| p.borrow().get(id).copied()).unwrap_or_else(|| gpui::Bounds::new(pressed, gpui::size(gpui::px(1.), gpui::px(1.))))
}

/// A group line that goes somewhere: a hover wash and, after its value, a chevron.
pub fn link_row(id: impl Into<ElementId>, last: bool) -> Stateful<Div> {
    group_row(last).id(id).cursor_pointer().hover(|s| s.bg(color::hover_pill())).press_row()
}

pub fn chevron(said: impl Into<gpui::SharedString>) -> Div {
    let said = said.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .text_size(px(text::CALLOUT))
        .text_color(rgb(color::muted()))
        .when(!said.is_empty(), |d| d.child(said))
        .child(crate::icons::glyph("chevron", 14., color::muted()))
}

pub fn intro(said: impl Into<gpui::SharedString>) -> Div {
    div().px(px(shape::MODULE_INSET)).text_size(px(text::CALLOUT)).line_height(gpui::relative(text::leading(text::CALLOUT))).text_color(rgb(color::grouped_muted())).child(said.into())
}

/// The kernels to pick from, by their package folders (none: the usual one).
pub const KERNELS: [(&str, &str, &str); 4] = [
    ("", "Linux", "The standard long-term kernel, version 6.18"),
    ("kernel-zen", "Zen", "More responsive under load, for desktops and games. Version 7.2"),
    ("kernel-xanmod", "XanMod", "Tuned for desktops and games. Long-term version 6.18"),
    ("kernel-xanmod-latest", "XanMod Latest", "The newest XanMod release, version 7.2"),
];


/// What a computer is for: an example package folder each (`gaming`) with `apps`; `more` are
/// offered unticked. An app taken out goes in `without:`, one added in `packages:`.
pub struct Need {
    pub name: &'static str,
    pub title: &'static str,
    pub line: &'static str,
    pub apps: &'static [(&'static str, &'static str)],
    pub more: &'static [(&'static str, &'static str)],
}

pub const NEEDS: [Need; 8] = [
    Need { name: "gaming", title: "Games", line: "Steam, other game stores and GameMode",
        apps: &[("steam", "Steam"), ("heroic", "Heroic: Epic, GOG, Amazon"), ("protonup-qt", "ProtonUp-Qt"), ("gamemode", "GameMode"), ("mangohud", "MangoHud")],
        more: &[("lutris", "Lutris"), ("bottles", "Bottles"), ("prismlauncher", "Prism: Minecraft"), ("retroarch", "RetroArch"), ("discord", "Discord")] },
    Need { name: "coding", title: "Coding", line: "A code editor, containers, Git and an SSH agent",
        apps: &[("vscode", "Visual Studio Code"), ("docker", "Docker"), ("git", "git"), ("gh", "GitHub CLI"), ("meld", "Meld")],
        more: &[("zed-editor", "Zed"), ("podman", "Podman"), ("gnome-builder", "Builder"), ("dbeaver-bin", "DBeaver"), ("bruno", "Bruno")] },
    Need { name: "office", title: "Office and Email", line: "Documents, spreadsheets, slides, PDFs and mail",
        apps: &[("libreoffice", "LibreOffice"), ("thunderbird", "Thunderbird"), ("papers", "Papers")],
        more: &[("onlyoffice-desktopeditors", "ONLYOFFICE"), ("obsidian", "Obsidian"), ("joplin-desktop", "Joplin"), ("xournalpp", "Xournal++")] },
    Need { name: "photos", title: "Photos and Drawing", line: "Edit photos, paint and create vector graphics",
        apps: &[("gimp", "GIMP"), ("krita", "Krita"), ("inkscape", "Inkscape"), ("darktable", "darktable")],
        more: &[("digikam", "digiKam"), ("rawtherapee", "RawTherapee"), ("scribus", "Scribus"), ("pinta", "Pinta")] },
    Need { name: "video", title: "Video and Audio", line: "Edit video, record, stream and make music",
        apps: &[("kdePackages.kdenlive", "Kdenlive"), ("obs-studio", "OBS Studio"), ("audacity", "Audacity"), ("handbrake", "HandBrake")],
        more: &[("shotcut", "Shotcut"), ("ardour", "Ardour"), ("lmms", "LMMS"), ("musescore", "MuseScore"), ("davinci-resolve", "DaVinci Resolve")] },
    Need { name: "making", title: "3D and Making", line: "3D modelling and printing, CAD and circuit design",
        apps: &[("blender", "Blender"), ("freecad", "FreeCAD"), ("prusa-slicer", "PrusaSlicer"), ("openscad", "OpenSCAD")],
        more: &[("orca-slicer", "OrcaSlicer"), ("kicad", "KiCad"), ("librecad", "LibreCAD")] },
    Need { name: "talking", title: "Communication", line: "Messages and calls",
        apps: &[("signal-desktop", "Signal"), ("element-desktop", "Element"), ("telegram-desktop", "Telegram")],
        more: &[("discord", "Discord"), ("slack", "Slack"), ("zoom-us", "Zoom"), ("teams-for-linux", "Teams")] },
    Need { name: "learning", title: "Learning", line: "Flash cards, maths, astronomy and games for children",
        apps: &[("anki", "Anki"), ("geogebra6", "GeoGebra"), ("stellarium", "Stellarium"), ("gcompris", "GCompris")],
        more: &[("tuxpaint", "Tux Paint")] },
];

pub fn catalog_icon(attr: &str) -> Option<std::path::PathBuf> {
    let root = std::env::var_os("NAMI_ROOT").map(std::path::PathBuf::from).unwrap_or_else(|| "/".into());
    // nami's folder is /nami, or the old one on a computer whose `/` can't hold it.
    ["nami", "nix/var/nami"].iter().flat_map(|d| ["png", "svg"].map(|e| root.join(format!("{d}/icons/{attr}.{e}")))).find(|p| p.is_file())
}

pub fn pick_frame(id: ElementId, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(12.))
        .rounded(crate::look::round(shape::MODULE))
        .border_1()
        .border_color(if on { rgb(color::accent_fill()) } else { color::module_line() })
        .bg(color::module())
        .shadow(module_edge())
        .cursor_pointer()
        .when(!on, |d| d.hover(|s| s.border_color(color::switch_off())))
        .press_row()
}

pub fn pick_head(tick_id: ElementId, on: bool, title: &str, line: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(tick(tick_id, on))
        .child(div().flex().flex_col().flex_1().min_w_0().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(title.to_string())).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(line.to_string())))
}

/// A need's row; once ticked, its apps to take out (`chips`) and others to add (`more`).
pub fn need_row(id: ElementId, need: &Need, on: bool, chips: Vec<Stateful<Div>>, more: Vec<Stateful<Div>>) -> Stateful<Div> {
    // Tools like git have no picture.
    let faces = div().flex().gap(px(4.)).flex_none().children(need.apps.iter().chain(need.more).filter_map(|(a, _)| catalog_icon(a)).take(4).map(|p| icon(Some(&p), "", 24.)));
    let head = pick_head(ElementId::Name(format!("{}-tick", need.name).into()), on, need.title, need.line).child(faces);
    pick_frame(id, on)
        .child(head)
        .when(on, |d| {
            d.child(div().flex().flex_wrap().gap(px(6.)).pl(px(30.)).children(chips))
                .when(!more.is_empty(), |d| d.child(div().flex().flex_wrap().items_center().gap(px(6.)).pl(px(30.)).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).mr(px(2.)).child("More:")).children(more)))
        })
}

pub fn app_chip(id: ElementId, attr: &str, label: &str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(4.))
        .pr(px(10.))
        .h(px(28.))
        .rounded(crate::look::ends(28.))
        .border_1()
        .border_color(if on { rgb(color::accent_fill()) } else { color::hairline() })
        .bg(color::module())
        .text_size(px(text::META))
        .text_color(rgb(if on { color::text() } else { color::muted() }))
        .cursor_pointer()
        .press()
        .child(icon(catalog_icon(attr).as_deref(), label, 18.))
        .child(label.to_string())
        .child(div().text_color(rgb(if on { color::text() } else { color::muted() })).child(if on { "✓" } else { "+" }))
}

pub const ADDONS: [(&str, &str, &str); 8] = [
    ("tailscale", "Tailscale", "A private network for your devices"),
    ("docker", "Docker", "Run containers with docker and docker compose"),
    ("podman", "Podman", "Run containers without a background service"),
    ("vscode", "Visual Studio Code", "Microsoft's code editor"),
    ("nvidia", "NVIDIA driver", "For NVIDIA graphics cards, with CUDA"),
    ("printing-extra", "Extra printer drivers", "For older printers. Newer printers don't need them."),
    ("input-cjk", "Chinese, Japanese, Korean", "Input methods for typing these languages"),
    ("speech", "Screen reader voices", "Lets the screen reader speak. Uses 0.7 GB."),
];

pub const NVIDIA: [(&str, &str, &str); 2] = [
    ("nvidia", "NVIDIA driver", "GTX 16xx, RTX 20xx and newer, with CUDA"),
    ("nvidia-legacy", "NVIDIA driver for older cards", "GTX 750 to 1080 Ti, Quadro M and P, Titan V"),
];

/// The add-ons to offer, of those nami `has`. On this computer (`here`) the NVIDIA driver is the
/// one for its `gpu`; for a USB drive, both, noting this computer's card.
pub fn addon_list(has: impl Fn(&str) -> bool, gpu: Option<&crate::nami::Hardware>, here: bool) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (name, title, line) in ADDONS {
        if name != "nvidia" {
            if has(name) {
                out.push((name.to_string(), title.to_string(), line.to_string()));
            }
            continue;
        }
        match (here, gpu) {
            (true, Some(g)) if has(&g.package) => out.push((g.package.clone(), "NVIDIA driver".into(), format!("For this computer's {}", g.name()))),
            (true, _) if has("nvidia") => out.push(("nvidia".into(), "NVIDIA driver".into(), "For NVIDIA graphics cards. This computer doesn't have one.".into())),
            (true, _) => {}
            (false, _) => {
                for (n, t, l) in NVIDIA.iter().filter(|(n, _, _)| has(n)) {
                    let line = match gpu {
                        Some(g) if g.package == *n => format!("{l}. This computer has a {}.", g.name()),
                        _ => l.to_string(),
                    };
                    out.push((n.to_string(), t.to_string(), line));
                }
            }
        }
    }
    out
}

pub fn addon(id: ElementId, title: &str, line: &str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(10.))
        .p(px(12.))
        .rounded(crate::look::round(shape::MODULE))
        .border_1()
        .border_color(if on { rgb(color::accent_fill()) } else { color::module_line() })
        .bg(color::module())
        .shadow(module_edge())
        .cursor_pointer()
        .when(!on, |d| d.hover(|s| s.border_color(color::switch_off())))
        .press_row()
        .child(tick(ElementId::Name(format!("{title}-tick").into()), on))
        .child(div().flex().flex_col().min_w_0().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(title.to_string())).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(line.to_string())))
}

/// Add-ons, two to a row (one in a narrow window).
pub fn addons(cards: Vec<Stateful<Div>>) -> Div {
    crate::fit::grid(260., 8., 2).children(cards)
}

/// An app's icon: a rounded square with a hairline, its catalog picture or first letter.
pub fn icon(path: Option<&std::path::Path>, name: &str, size: f32) -> gpui::AnyElement {
    icon_named(path, name, None, size)
}

/// A found app's icon: a cask or Flathub app without a picture gets its title's first letter,
/// an AUR package its name's.
pub fn app_icon(f: &crate::nami::Found, size: f32) -> gpui::AnyElement {
    let title = if f.cask() || f.flathub() || f.appstore() { f.title.as_deref() } else { None };
    let attr = if f.aur() { f.attr.trim_start_matches("aur:") } else { &f.attr };
    icon_named(f.icon.as_deref(), attr, title, size)
}

fn from_elsewhere(name: &str) -> bool {
    name.starts_with("cask:") || name.starts_with("flathub:") || name.starts_with("appstore:") || name.starts_with("formula:")
}

/// The letter an app without a picture is shown with: its name's first, never its source's
/// (`cask:google-chrome` is G; `flathub:org.gimp.GIMP`, the id's last part, G; a community
/// package's, its folder's: github:ada/nami-packages/packages/fzf is F).
pub fn letter(name: &str) -> String {
    letter_source(name).chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default()
}

/// The part of a name its letter is from: past the source (`cask:`, `flathub:`, `github:`).
fn letter_source(name: &str) -> &str {
    match name.split_once(':') {
        Some(("flathub", id)) => id.rsplit('.').next().unwrap_or(id),
        Some(("cask" | "formula", token)) => token.rsplit('/').next().unwrap_or(token),
        Some(("github", path)) => path.trim_end_matches('/').rsplit('/').next().unwrap_or(path),
        _ => name,
    }
}

#[cfg(test)]
#[test]
fn an_apps_letter_is_its_names() {
    assert_eq!(letter("cask:google-chrome"), "G");
    assert_eq!(letter("Google Chrome"), "G");
    assert_eq!(letter("cask:1password"), "1");
    assert_eq!(letter("flathub:org.gimp.GIMP"), "G");
    assert_eq!(letter("flathub:com.visualstudio.code"), "C");
    assert_eq!(letter("github:ada/nami-packages/packages/fzf"), "F");
    assert_eq!(letter("gimp"), "G");
    assert_eq!(letter("_private-tool"), "P");
    assert_eq!(letter("iTerm2"), "I");
    assert_eq!(letter(""), "");
    // A title with a colon in it is a title.
    assert_eq!(letter("Mail: Inbox"), "M");
    // A cask's name isn't a language's: no developer's mark for RubyMine or Python's apps.
    assert!(from_elsewhere("cask:rubymine") && from_elsewhere("flathub:org.python.Idle") && !from_elsewhere("ruby"));
}

fn icon_named(path: Option<&std::path::Path>, name: &str, title: Option<&str>, size: f32) -> gpui::AnyElement {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.24))
        .border_1()
        .border_color(color::hairline())
        .bg(rgb(color::tile()))
        .flex()
        .items_center()
        .justify_center();
    // Small ones (in a chip) leave less room around the picture.
    let inner = size * if size < 28. { 0.78 } else { 0.66 };
    match path.filter(|p| p.is_file()) {
        // A symbolic one (a theme's, one colour): drawn in the text's, as GTK does, in either look.
        Some(p) if p.file_name().is_some_and(|n| n.to_string_lossy().ends_with("-symbolic.svg")) => tile
            .child(gpui::svg().external_path(p.display().to_string()).size(px(size * 0.5)).text_color(rgb(color::text())))
            .into_any_element(),
        Some(p) => tile.child(gpui::img(crate::pictures::sharp(p, inner)).size(px(inner))).into_any_element(),
        // A developer tool: its language's mark.
        None if !from_elsewhere(name) && crate::icons::dev_mark(name).is_some() => tile
            .child(gpui::svg().path(format!("dev/{}.svg", crate::icons::dev_mark(name).unwrap_or_default())).size(px(size * 0.5)).text_color(rgb(color::text())))
            .into_any_element(),
        None => monogram(title.unwrap_or(name), size),
    }
}

/// Calm tints for a monogram, (light ground, light letter, dark ground, dark letter): slate,
/// teal, sage, plum, rose, steel. Soft enough to sit beside real icons.
const TINTS: [(u32, u32, u32, u32); 6] = [
    (0xe4eaf4, 0x3e5a86, 0x2a3446, 0xa9bedf),
    (0xddefec, 0x2f6f68, 0x233a38, 0x9cd3cb),
    (0xe5eede, 0x4c6b3c, 0x2c3826, 0xb3cfa0),
    (0xede4f2, 0x6b4a7e, 0x372b3e, 0xcdb2db),
    (0xf4e3e5, 0x8a4651, 0x3d2a2e, 0xe0aab2),
    (0xe1eaee, 0x40606e, 0x283439, 0xa6c3cf),
];

/// Which tint a name gets: always the same one for the same name.
pub fn tint_of(name: &str) -> usize {
    let key = letter_source(name).to_lowercase();
    key.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) as usize % TINTS.len()
}

/// An app without a picture: its first letter on a tile tinted for its name, the shape of an
/// icon's, so a row of them reads as a set rather than as something missing.
pub fn monogram(name: &str, size: f32) -> gpui::AnyElement {
    let (light_ground, light_letter, dark_ground, dark_letter) = TINTS[tint_of(name)];
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let (ground, ink) = if dark { (dark_ground, dark_letter) } else { (light_ground, light_letter) };
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.24))
        .bg(rgb(ground))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.44))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(ink))
        .child(letter(name))
        .into_any_element()
}

/// A search result: icon, name, line, and its add button (`action`; Err: why there's none).
pub fn app_row(id: ElementId, f: &crate::nami::Found, action: Result<Stateful<Div>, String>) -> Stateful<Div> {
    let action = match action {
        Ok(a) => a.into_any_element(),
        Err(why) => div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(why).into_any_element(),
    };
    app_row_with(id, f, None, action)
}

/// A small grey tag: what a package does besides installing its program ("service",
/// "system files", "shell init", "builds"), or "Community" where a trust word is needed.
pub fn effect_tag(label: impl Into<gpui::SharedString>) -> Div {
    let label = tag_said(label.into());
    div().flex_none().h(px(18.)).px(px(6.)).flex().items_center().rounded(crate::look::round(5.)).border_1().border_color(color::hairline()).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child(label)
}

/// A tag as it's shown: nami's word.
pub fn tag_said(t: gpui::SharedString) -> gpui::SharedString {
    t
}

/// After a name: where it comes from (its source's mark; a community package's repo too), and
/// its effects' tags when it has any. `key` keeps each mark's tooltip its own.
pub fn marks(key: &str, f: &crate::nami::Found) -> Div {
    marks_picking(key, f, None)
}

/// A source picked among a program's marks: its package's address.
pub type Pick = std::rc::Rc<dyn Fn(&str, &mut gpui::Window, &mut gpui::App)>;

/// What a program from more than one source says on its AUR mark.
pub const AUR_MARK_SAID: &str = "From the AUR · built on this computer";

/// `marks`; a program from more than one source has each source's mark, the recommended
/// first, and with `pick` a mark opens that source's page.
pub fn marks_picking(key: &str, f: &crate::nami::Found, pick: Option<Pick>) -> Div {
    let quiet = color::muted();
    if f.same.len() > 1 {
        let marks = f.same.iter().map(|a| {
            let origin = crate::nami::origin_of(a);
            let said = if origin == crate::nami::Origin::Aur { AUR_MARK_SAID } else { origin.said() };
            let mark = crate::icons::source_mark(ElementId::Name(format!("src-{key}-{a}").into()), origin.mark(), said, 13., quiet);
            match pick.clone() {
                Some(pick) => {
                    let a = a.clone();
                    mark.cursor_pointer().on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        pick(&a, window, cx);
                    })
                }
                None => mark,
            }
        });
        return div().flex().min_w_0().items_center().gap(px(6.)).child(div().flex().flex_none().items_center().gap(px(4.)).children(marks)).when(!f.effect_tags.is_empty(), |d| d.child(tags_line(f.effect_tags.iter().map(|t| effect_tag(t.clone())))));
    }
    let origin = f.origin();
    let mark = crate::icons::source_mark(ElementId::Name(format!("src-{key}-{}", f.attr).into()), origin.mark(), origin.said(), 13., quiet);
    // (They give way to the name before it: the repo shortens, and the tags that don't fit on
    // the line go to a second one that's never shown, so a tag is whole or not there.)
    div().flex().min_w_0().items_center().gap(px(6.)).child(div().flex_none().flex().child(mark))
        .when(f.community(), |d| d.children(f.repo().map(|r| div().min_w_0().truncate().text_size(px(text::META)).text_color(rgb(quiet)).child(r))))
        .when(!f.effect_tags.is_empty(), |d| d.child(tags_line(f.effect_tags.iter().map(|t| effect_tag(t.clone())))))
}

/// Tags on one line, as many as fit whole: the rest wrap to a line that's cut off.
pub fn tags_line(tags: impl IntoIterator<Item = Div>) -> Div {
    // (Led by nothing, so even the first wraps away when it doesn't fit whole.)
    let tags = tags.into_iter().enumerate().map(|(i, t)| t.when(i > 0, |t| t.ml(px(6.))));
    div().min_w_0().h(px(18.)).overflow_hidden().flex().flex_wrap().items_center().gap_y(px(8.)).child(div().w(px(0.)).h(px(18.))).children(tags)
}

/// The small label on an app from Flathub.
pub fn flathub_label() -> Div {
    div().flex_none().text_size(px(text::CAPTION)).px(px(6.)).rounded(crate::look::round(4.)).border_1().border_color(color::hairline()).text_color(rgb(color::muted())).child("Flathub")
}

pub fn app_row_with(id: ElementId, f: &crate::nami::Found, line: Option<gpui::AnyElement>, action: gpui::AnyElement) -> Stateful<Div> {
    app_row_picking(id, f, line, action, None)
}

/// `app_row_with`, its marks picking a source (`marks_picking`).
pub fn app_row_picking(id: ElementId, f: &crate::nami::Found, line: Option<gpui::AnyElement>, action: gpui::AnyElement, pick: Option<Pick>) -> Stateful<Div> {
    let line = line.unwrap_or_else(|| div().truncate().child(f.line()).into_any_element());
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(8.))
        .py(px(8.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .cursor_pointer()
        .hover(|s| s.bg(color::hover_pill()))
        .press_row()
        .child(app_icon(f, 36.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div().flex().items_center().gap(px(8.)).min_w_0()
                        .child(div().flex_none().max_w_full().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(f.name())))
                        .when(!f.flathub() && f.title.as_ref().is_some_and(|t| !t.eq_ignore_ascii_case(&f.attr)), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(f.attr.clone())))
                        .child(marks_picking("row", f, pick))
                        // (An AUR package may be an app or a command: the AUR doesn't say.)
                        .when(!f.app && !f.community() && !f.aur(), |d| d.child(div().text_size(px(text::CAPTION)).px(px(6.)).rounded(crate::look::round(4.)).bg(color::push()).text_color(rgb(color::muted())).child("command"))),
                )
                .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).min_w_0().child(line)),
        )
        .child(action)
}

/// A slider: a line with a round knob on it, in a box that's easier to press. Its glyph is beside
/// the line, at the box's left (`GLYPH_ROOM`; 0 for one without).
pub const TRACK: f32 = 22.;
pub const TRACK_LONG: f32 = 220.;
pub const GLYPH_ROOM: f32 = 26.;
pub const KNOB: f32 = 16.;
pub const LINE: f32 = 4.;

/// Where the knob's middle is at `percent`.
pub fn knob_at(percent: f32, room: f32) -> f32 {
    room + KNOB / 2. + percent.clamp(0., 100.) / 100. * (TRACK_LONG - room - KNOB)
}

/// The inverse, in a slider with these bounds: the level a press at `x` sets, so the knob lands
/// where pressed.
pub fn percent_in(bounds: gpui::Bounds<gpui::Pixels>, x: gpui::Pixels, room: f32) -> u32 {
    let (x, long) = (f32::from(x - bounds.left()) / scale(), f32::from(bounds.size.width) / scale());
    (((x - room - KNOB / 2.) / (long - room - KNOB).max(1.)).clamp(0., 1.) * 100.).round() as u32
}

/// How thick a slider's line is.
fn thick() -> f32 {
    match kit().sliders {
        Sliders::Knob => LINE,
        Sliders::Thick => 12.,
        Sliders::Bar => 16.,
        Sliders::Thin => 2.,
    }
}

/// A line's ends: round, or less by a design with less rounding.
fn line_round() -> gpui::Pixels {
    if kit().sliders == Sliders::Knob { px(LINE / 2.) } else { ends(thick()) }
}

/// The line, filled for `fill` of it from its left. Its box is the slider's, which places it.
pub fn slider_line(fill: f32, color: u32) -> Div {
    let h = thick();
    div().absolute().top(px((TRACK - h) / 2.)).h(px(h)).rounded(line_round()).bg(color::level_track()).child(div().h_full().w(px(fill)).rounded(line_round()).bg(rgb(color)))
}

/// The knob, with its middle at `x`.
pub fn slider_knob(x: f32) -> Div {
    let at = |w: f32, h: f32| div().absolute().top(px((TRACK - h) / 2.)).left(px(x - w / 2.)).w(px(w)).h(px(h)).rounded(px(w / 2.));
    match kit().sliders {
        Sliders::Knob => at(KNOB, KNOB).bg(rgb(color::level_knob())).shadow(knob_shadow()),
        // (The gap beside it is the card's.)
        Sliders::Thick => at(10., TRACK).bg(rgb(color::panel())).flex().justify_center().child(div().w(px(4.)).h_full().rounded(px(2.)).bg(rgb(color::accent_fill()))),
        Sliders::Bar => at(0., 0.),
        Sliders::Thin => at(10., 10.).bg(rgb(color::accent_fill())),
    }
}

/// A level drawn at `percent`, `TRACK_LONG` wide unless the caller gives another width. The press,
/// glyph and keys are the caller's.
pub fn level(id: impl Into<ElementId>, percent: f32, room: f32) -> Stateful<Div> {
    let part = percent.clamp(0., 100.) / 100.;
    let h = thick();
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(px(TRACK_LONG))
        .h(px(TRACK))
        .rounded_full()
        .cursor_pointer()
        .touch_drags()
        .child(slider_line(0., color::accent_fill()).left(px(room)).right_0())
        // Where the knob's middle goes, whatever the width.
        .child(
            div().absolute().top_0().h_full().left(px(room + KNOB / 2.)).right(px(KNOB / 2.))
                .child(div().absolute().top(px((TRACK - h) / 2.)).h(px(h)).left(px(-KNOB / 2.)).right(gpui::relative(1. - part)).rounded(line_round()).bg(rgb(color::accent_fill())))
                .child(div().absolute().top_0().left(gpui::relative(part)).child(slider_knob(0.))),
        )
}

/// A mark at `x` on a level, such as 100% on one that goes on to 150%.
pub fn level_mark(x: f32) -> Div {
    div().absolute().top(px((TRACK - 8.) / 2.)).left(px(x - 1.)).w(px(2.)).h(px(8.)).rounded_full().bg(gpui::rgba(0x8080_80c0))
}

pub fn level_glyph(icon: &str) -> Div {
    div().absolute().top_0().left_0().w(px(GLYPH_ROOM)).h(px(TRACK)).flex().items_center().justify_center().child(crate::icons::glyph(icon, 14., color::muted()))
}

// The quiet look, as a Mac's store and settings: the accent only for what's on or picked as a
// small mark (a switch, a checkbox, a slider's fill, a picked tile's ring, the default button);
// selections are grey (the sidebar's pick, a segment, a list's line); counts and tags grey.
// Colour only where it means something.

fn dark() -> bool {
    color::DARK.load(std::sync::atomic::Ordering::Relaxed)
}

/// The text's colour at `alpha` (0-255): the same greys in light and dark.
pub fn ink(alpha: u32) -> gpui::Rgba {
    gpui::rgba((color::text() << 8) | alpha)
}

thread_local! {
    /// Whether the window being drawn is the one in front (`set_in_front`).
    static IN_FRONT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Said by the window as it's drawn: the sidebar's pick is a step quieter while another
/// window is in front, as on a Mac.
pub fn set_in_front(in_front: bool) {
    IN_FRONT.with(|f| f.set(in_front));
}

/// A sidebar line picked in the window in front.
fn side_lit(picked: bool) -> bool {
    picked && IN_FRONT.with(|f| f.get())
}

/// High Contrast keeps its strong pick: the accent, white on it.
fn side_strong(picked: bool) -> bool {
    side_lit(picked) && color::high_contrast()
}

/// A sidebar line: picked, a lifted grey pill with the words as they are (as a Mac's System
/// Settings; High Contrast's is its accent), a step quieter behind another window; else its hover.
pub fn side_row(id: impl Into<ElementId>, picked: bool) -> Stateful<Div> {
    let row = div()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(crate::look::round(shape::ROW))
        .text_size(px(text::BODY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(color::text()));
    if side_strong(picked) {
        row.bg(rgb(color::accent_fill())).text_color(rgb(color::on_accent())).press_row()
    } else if picked {
        row.bg(color::side_picked(side_lit(picked))).press_row()
    } else {
        row.hover(|s| s.bg(color::hover_pill())).press_row()
    }
}

/// A sidebar icon's colour: the text's when picked (white on High Contrast's accent), quiet
/// otherwise, faint when not `on`.
pub fn side_icon(picked: bool, on: bool) -> u32 {
    if !on {
        color::faint()
    } else if side_strong(picked) {
        color::on_accent()
    } else if picked {
        color::text()
    } else {
        color::side_muted()
    }
}

/// A count at a line's end (updates waiting, files an app changed): grey, never the accent.
pub fn badge(n: usize) -> Div {
    div()
        .flex_none()
        .ml_auto()
        .min_w(px(20.))
        .h(px(20.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::look::ends(20.))
        .bg(ink(0x17))
        .text_color(rgb(color::side_muted()))
        .text_size(px(text::META))
        .font_weight(FontWeight::SEMIBOLD)
        .child(n.to_string())
}

/// A line's value at its end (the network it's on, "On", "82%"): grey, quieter than its name,
/// as a Mac's and an iPad's have them; on High Contrast's accent, its white, a little fainter.
pub fn side_value(said: impl Into<gpui::SharedString>, picked: bool) -> Div {
    let colour = if side_strong(picked) { gpui::rgba((color::on_accent() << 8) | 0xcc) } else { gpui::rgba((color::side_muted() << 8) | 0xff) };
    // (What room there is after the name, which never gives way: cut short there, at the right.)
    div().flex_1().min_w_0().flex().justify_end().child(div().min_w_0().truncate().text_size(px(text::CALLOUT)).font_weight(FontWeight::NORMAL).text_color(colour).child(said.into()))
}

/// A sidebar line's count: `badge`, white on High Contrast's accent when the line's lit.
pub fn side_badge(n: usize, picked: bool) -> Div {
    if side_strong(picked) {
        badge(n).bg(gpui::rgba((color::on_accent() << 8) | 0x33)).text_color(rgb(color::on_accent()))
    } else {
        badge(n)
    }
}

pub fn tag(said: impl Into<gpui::SharedString>) -> Div {
    div()
        .flex_none()
        .px(px(8.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(crate::look::ends(20.))
        .border_1()
        .border_color(ink(0x26))
        .text_size(px(text::META))
        .text_color(rgb(color::muted()))
        .child(said.into())
}

pub fn grey(id: impl Into<ElementId>, label: impl Into<gpui::SharedString>) -> Stateful<Div> {
    push_button(id, label, false, true).font_weight(FontWeight::SEMIBOLD)
}

/// The screen's one slate button, for what it's for (Install, Update All, Keep).
pub fn main_button(id: impl Into<ElementId>, label: impl Into<gpui::SharedString>, enabled: bool) -> Stateful<Div> {
    push_button(id, label, true, enabled).font_weight(FontWeight::SEMIBOLD)
}

pub fn round_button(id: impl Into<ElementId>, glyph: &str, label: impl Into<gpui::SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color::push())
        .cursor_pointer()
        .hover(|s| s.bg(color::round_off()))
        .press_row()
        .role(gpui::Role::Button)
        .aria_label(label.into())
        .child(crate::icons::glyph(glyph, 14., color::text()))
}

pub fn link(id: impl Into<ElementId>, label: impl Into<gpui::SharedString>) -> Stateful<Div> {
    div().id(id).flex_none().text_color(rgb(color::accent())).cursor_pointer().press().hover(|s| s.underline()).child(label.into())
}

/// A segmented control: a grey track, the picked one a raised pill. `round` no longer changes
/// the shape; it's kept for the callers.
pub fn filters(_round: bool) -> Div {
    div().flex().flex_none().items_center().p(px(3.)).gap(px(2.)).rounded(crate::look::ends(34.)).bg(color::segment_track())
}

pub fn filter(id: impl Into<ElementId>, label: impl Into<gpui::SharedString>, picked: bool, _round: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::look::ends(28.))
        .text_size(px(text::CALLOUT))
        .cursor_pointer()
        .role(gpui::Role::Button)
        .when(picked, |d| d.bg(rgb(color::segment_on())).shadow(pick_shadow()).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::text())))
        .when(!picked, |d| d.font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).hover(|s| s.bg(color::hover_pill())))
        .press_row()
        .child(label.into())
}

pub fn sheet() -> Div {
    div().rounded(crate::look::round(shape::CARD)).bg(rgb(color::panel())).border_1().border_color(crate::look::line_or(ink(0x14).into())).overflow_hidden()
}

pub fn sheet_row(first: bool) -> Div {
    div().flex().items_center().gap(px(14.)).px(px(18.)).py(px(10.)).when(!first, |d| d.border_t_1().border_color(ink(0x10)))
}

pub fn page_title(title: impl Into<gpui::SharedString>, line: Option<gpui::AnyElement>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().text_size(px(text::TITLE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(title.into()))
        .children(line.map(|l| div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(l)))
}

/// A tile of a few letters in mono, for what has no icon (a command, a file, a language).
pub fn letters(said: &str, size: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.26))
        .bg(ink(0x10))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((size * 0.37).max(10.)))
        .font_family("Geist Mono")
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color::muted()))
        .child(said.to_string())
}

pub fn code_block(text: impl Into<gpui::SharedString>) -> Div {
    div()
        .px(px(14.))
        .py(px(10.))
        .rounded(crate::look::round(shape::CONTROL))
        .bg(rgb(if dark() { 0x0e1117 } else { 0x15181f }))
        .text_color(rgb(0xe4e6eb))
        .font_family("Geist Mono")
        .text_size(px(text::CALLOUT))
        .line_height(px(21.))
        .child(text.into())
}

pub fn dot(colour: u32) -> Div {
    div().size(px(8.)).flex_none().rounded_full().bg(rgb(colour))
}

pub fn column_heading(title: &str) -> Div {
    div().px(px(6.)).pt(px(10.)).pb(px(2.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::grouped_muted())).child(title.to_uppercase())
}

pub fn list_row(id: impl Into<ElementId>, picked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .rounded(crate::look::round(shape::CONTROL + 1.))
        .cursor_pointer()
        .when(picked, |d| d.bg(ink(0x12)))
        .when(!picked, |d| d.hover(|s| s.bg(color::hover_pill())))
        .press_row()
}

pub fn quiet(said: impl Into<gpui::SharedString>) -> Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said.into())
}

/// A group line: the label on the left, its control on the right (`look::group_row`).
pub fn setting_row(label: &str, hint: &str, control: gpui::AnyElement, last: bool) -> Div {
    crate::look::group_row(last)
        .flex_wrap()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(150.))
                .child(div().text_size(px(text::BODY)).truncate().child(label.to_string()))
                .when(!hint.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(hint.to_string()))),
        )
        // No wider than the row: long choices wrap onto a second line, at its right.
        .child(div().flex_none().max_w_full().flex().justify_end().child(control))
}

pub fn setting_card(title: &str, rows: Vec<Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .when(!title.is_empty(), |d| d.child(crate::look::group_heading(title)))
        .child(crate::look::group().children(rows))
}

pub fn switch(id: ElementId, on: bool) -> Stateful<Div> {
    div().id(id).flex_none().rounded_full().cursor_pointer().press().child(crate::ui::switch_look("switch", on))
}

/// A switch, as a screen reader's told of it.
pub fn said_switch(el: Stateful<Div>, label: &str, on: bool) -> Stateful<Div> {
    el.role(gpui::Role::Switch).aria_label(label.to_string()).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
}
