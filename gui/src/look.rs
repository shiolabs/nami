//! The look nami's windows share (nami-gui's, namios-installer's): colors,
//! buttons, headings, cards to pick from, pills.

use gpui::prelude::*;
use gpui::{App, BorderStyle, Div, ElementId, FocusHandle, FontWeight, InteractiveElement, ParentElement, Pixels, ScrollHandle, SharedString, Stateful, Styled, canvas, div, outline, rgb};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// Text size multiplier (`namios:` in user.nami).
static SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

pub fn scale() -> f32 {
    f32::from_bits(SCALE.load(Ordering::Relaxed))
}

#[allow(dead_code)]
pub fn set_scale(scale: f32) {
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
}

#[allow(dead_code)]
pub fn scale_of(word: Option<&str>) -> f32 {
    match word {
        Some("small") => 0.9,
        Some("large") => 1.15,
        Some("larger") => 1.3,
        _ => 1.,
    }
}

/// All drawing goes through this, so the text size scales everything.
pub fn px(n: f32) -> Pixels {
    gpui::px(n * scale())
}

/// The line round a surface.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)]
pub enum Line {
    None,
    /// The theme's line, or the light rim of glass.
    Fine,
    /// In the text's color.
    Strong,
}

/// What a surface throws on what's behind it.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)]
pub enum Shadow {
    None,
    Soft,
    Deep,
    /// Its own outline, moved down and to the right.
    Hard,
}

/// Words a design's file has for one of its parts, the first as in namiOS's own.
macro_rules! words {
    ($(#[$about:meta])* $name:ident { $first:ident $said:literal $(, $(#[$of:meta])* $more:ident $word:literal)* $(,)? }) => {
        $(#[$about])*
        #[derive(Clone, Copy, PartialEq, Debug, Default)]
        #[allow(dead_code)]
        pub enum $name { #[default] $first, $($(#[$of])* $more),* }
        #[allow(dead_code)]
        impl $name {
            pub const WORDS: &'static [(&'static str, $name)] = &[($said, $name::$first) $(, ($word, $name::$more))*];
            pub fn word(self) -> &'static str {
                Self::WORDS.iter().find(|w| w.1 == self).map_or($said, |w| w.0)
            }
            pub fn of(word: &str) -> Option<$name> {
                Self::WORDS.iter().find(|w| w.0 == word).map(|w| w.1)
            }
        }
    };
}

words!(/// What a button that isn't the default one is drawn as. Its ends are the corners'.
    Buttons { Soft "soft",
        /// A tint of the accent.
        Tonal "tonal", Outlined "outlined",
        /// Its words alone, in the accent.
        Plain "plain" });
words!(Switches { Compact "compact",
        /// A large white knob that fills the track.
        Wide "wide",
        /// A small knob in an outline that grows as it's turned on.
        Outlined "outlined", Square "square" });
words!(Sliders { Knob "knob",
        /// A thick line on both sides of an upright handle.
        Thick "thick",
        /// The filled part alone, without a knob.
        Bar "bar",
        /// A hairline and a small dot.
        Thin "thin" });
words!(Fields { Boxed "boxed", Filled "filled",
        /// A line under it.
        Line "line" });
words!(Lists { Grouped "grouped",
        /// Each line a box of its own, close to the next.
        Separate "separate",
        /// Lines on the page itself.
        Plain "plain" });
words!(Spacing { Normal "normal", Compact "compact", Roomy "roomy" });
words!(Motion { Calm "calm", None "none", Springy "springy" });

/// What a design's controls are like.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[allow(dead_code)]
pub struct Kit {
    pub buttons: Buttons,
    pub switches: Switches,
    pub sliders: Sliders,
    pub fields: Fields,
    pub lists: Lists,
    pub spacing: Spacing,
    pub motion: Motion,
}

static KIT: std::sync::RwLock<Option<Kit>> = std::sync::RwLock::new(None);

#[allow(dead_code)]
pub fn set_kit(kit: Kit) {
    if let Ok(mut k) = KIT.write() {
        *k = Some(kit);
    }
}

#[allow(dead_code)]
pub fn kit() -> Kit {
    KIT.read().ok().and_then(|k| *k).unwrap_or_default()
}

/// A distance between and in lines, as the design's spacing has it.
#[allow(dead_code)]
pub fn spaced(n: f32) -> f32 {
    n * match kit().spacing {
        Spacing::Compact => 0.85,
        Spacing::Normal => 1.,
        Spacing::Roomy => 1.25,
    }
}

static CORNERS: AtomicU32 = AtomicU32::new(0x3f80_0000);
static EDGE: std::sync::RwLock<(Line, Shadow)> = std::sync::RwLock::new((Line::Fine, Shadow::Soft));
static FONTS: std::sync::RwLock<(gpui::SharedString, gpui::SharedString)> = std::sync::RwLock::new((gpui::SharedString::new_static("Geist"), gpui::SharedString::new_static("Geist")));

/// What the design picked says (designs.rs; what never picks one keeps namiOS's own).
#[allow(dead_code)]
pub fn set_design(corners: f32, line: Line, shadow: Shadow, font: &str, headings: &str) {
    CORNERS.store(corners.to_bits(), Ordering::Relaxed);
    if let (Ok(mut edge), Ok(mut fonts)) = (EDGE.write(), FONTS.write()) {
        *edge = (line, shadow);
        *fonts = (font.to_string().into(), headings.to_string().into());
    }
}

fn edge() -> (Line, Shadow) {
    EDGE.read().map_or((Line::Fine, Shadow::Soft), |e| *e)
}

/// A corner of `n` as the design has it. A circle is `rounded_full`, the same in each.
pub fn corner(n: f32) -> f32 {
    n * f32::from_bits(CORNERS.load(Ordering::Relaxed))
}

/// `corner`, with the text size as in `px`.
pub fn round(n: f32) -> Pixels {
    px(corner(n))
}

/// The ends of a control `h` tall: round, or less by a design with less rounding.
#[allow(dead_code)]
pub fn ends(h: f32) -> Pixels {
    round(h / 2.)
}

pub fn font() -> gpui::SharedString {
    FONTS.read().map(|f| f.0.clone()).unwrap_or_else(|_| "Geist".into())
}

/// Of titles, from `text::HEADLINE` up.
pub fn headings() -> gpui::SharedString {
    FONTS.read().map(|f| f.1.clone()).unwrap_or_else(|_| "Geist".into())
}

/// A surface's line: `fine`, unless the design has none or a strong one.
pub fn line_or(fine: gpui::Rgba) -> gpui::Rgba {
    line_as(edge().0, fine)
}

pub fn line_as(line: Line, fine: gpui::Rgba) -> gpui::Rgba {
    match line {
        Line::None => gpui::rgba(0),
        Line::Fine => fine,
        Line::Strong => rgb(color::text()),
    }
}

/// The line between a menu's groups: strong where the style's lines are, and there in a style
/// without lines too, since nothing else parts them.
#[allow(dead_code)]
pub fn divider() -> gpui::Rgba {
    match edge().0 {
        Line::Strong => rgb(color::text()),
        Line::None | Line::Fine => color::hairline(),
    }
}

/// `soft`, as the design has shadows.
pub fn shadow_as(shadow: Shadow, soft: Vec<gpui::BoxShadow>) -> Vec<gpui::BoxShadow> {
    match shadow {
        Shadow::None => Vec::new(),
        Shadow::Soft => soft,
        Shadow::Deep => soft
            .into_iter()
            .map(|mut s| {
                s.color.a = (s.color.a * 1.5).min(1.);
                s.offset.y = s.offset.y * 1.4;
                s.blur_radius = s.blur_radius * 1.4;
                s
            })
            .collect(),
        Shadow::Hard => vec![hard_shadow()],
    }
}

fn hard_shadow() -> gpui::BoxShadow {
    let dark = color::DARK.load(Ordering::Relaxed);
    let ink = if dark { gpui::rgba((color::muted() << 8) | 0x90) } else { rgb(color::text()) };
    gpui::BoxShadow { color: ink.into(), offset: gpui::point(px(3.), px(3.)), blur_radius: gpui::px(0.), spread_radius: gpui::px(0.), inset: false }
}

thread_local! {
    /// Tab stops by element id, stable across frames.
    static STOPS: RefCell<HashMap<String, FocusHandle>> = RefCell::new(HashMap::new());
    static SCROLLER: RefCell<Option<ScrollHandle>> = const { RefCell::new(None) };
    /// Last stop scrolled into view: scroll only as focus arrives, so scrolling by hand still works.
    static SHOWN: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
    /// What's made now only shows what it is: Tab goes past its controls.
    static SHOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `make`'s element with no Tab stop inside it, also in the views it holds.
#[allow(dead_code)]
pub fn no_stops(make: impl FnOnce() -> gpui::AnyElement) -> NoStops {
    NoStops(passed(make))
}

fn passed<R>(f: impl FnOnce() -> R) -> R {
    let was = SHOWS.replace(true);
    let r = f();
    SHOWS.set(was);
    r
}

pub struct NoStops(gpui::AnyElement);

impl gpui::IntoElement for NoStops {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for NoStops {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&gpui::GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut gpui::Window, cx: &mut App) -> (gpui::LayoutId, ()) {
        // (A view makes what it holds here.)
        (passed(|| self.0.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&gpui::GlobalElementId>, _: Option<&gpui::InspectorElementId>, _: gpui::Bounds<Pixels>, _: &mut (), window: &mut gpui::Window, cx: &mut App) {
        passed(|| self.0.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&gpui::GlobalElementId>, _: Option<&gpui::InspectorElementId>, _: gpui::Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut gpui::Window, cx: &mut App) {
        self.0.paint(window, cx);
    }
}

#[allow(dead_code)]
pub fn set_scroller(scroller: ScrollHandle) {
    SCROLLER.with(|s| *s.borrow_mut() = Some(scroller));
}

/// Keyboard-reachable button: a Tab stop whose `on_click` hears Enter and Space, with a focus
/// ring only while keys are in use.
#[allow(dead_code)]
pub trait Stop: Sized {
    fn stop(self, cx: &App) -> Self;
    fn stop_in(self, scroller: &ScrollHandle, cx: &App) -> Self;
}

fn stop_handle(id: &Option<ElementId>, cx: &App) -> FocusHandle {
    STOPS.with(|s| s.borrow_mut().entry(format!("{id:?}")).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone())
}

/// Focus the `stop` with this id (a sheet's Cancel).
#[allow(dead_code)]
pub fn focus_stop(id: impl Into<ElementId>, window: &mut gpui::Window, cx: &mut App) {
    let focus = stop_handle(&Some(id.into()), cx);
    window.focus(&focus, cx);
}

fn stop_with(mut el: Stateful<Div>, scroller: Option<ScrollHandle>, cx: &App) -> Stateful<Div> {
    if SHOWS.get() {
        return el;
    }
    let focus = stop_handle(&el.interactivity().element_id, cx);
    let radius = el.style().corner_radii.top_left.map_or(gpui::px(6.), |r| r.to_pixels(gpui::px(16.)));
    let (seen, ring) = (focus.clone(), focus.clone());
    let ring_id = format!("{:?}", el.interactivity().element_id);
    // Inside a scroller the ring would be clipped, and rows run edge to edge: draw it inside.
    let out = if scroller.is_some() { gpui::px(-1.) } else { gpui::px(4.) };
    // Already positioned: `relative` would undo an absolute one.
    if el.style().position.is_none() {
        el = el.relative();
    }
    el.track_focus(&focus).child(
        canvas(
            move |bounds, window, _| {
                if !seen.is_focused(window) || !window.last_input_was_keyboard() || SHOWN.with(|s| s.borrow().as_ref() == Some(&seen)) {
                    return;
                }
                SHOWN.with(|s| *s.borrow_mut() = Some(seen.clone()));
                let Some(scroller) = scroller.clone().or_else(|| SCROLLER.with(|s| s.borrow().clone())) else { return };
                let view = scroller.bounds();
                if bounds.left() < view.left() || bounds.left() > view.right() {
                    return;
                }
                let mut offset = scroller.offset();
                let room = gpui::px(12.);
                if bounds.bottom() + room > view.bottom() {
                    offset.y -= bounds.bottom() + room - view.bottom();
                } else if bounds.top() - room < view.top() {
                    offset.y += view.top() - bounds.top() + room;
                } else {
                    return;
                }
                scroller.set_offset(offset);
                // This frame is already laid out.
                window.on_next_frame(|window, _| window.refresh());
            },
            move |bounds, _, window, _| {
                if ring.is_focused(window) && window.last_input_was_keyboard() {
                    note_ring(&ring_id);
                    let ring_at = bounds.dilate(out);
                    // A pill's radius is huge: clamp it.
                    let round = (radius + out).min(ring_at.size.width.min(ring_at.size.height) / 2.);
                    window.paint_quad(outline(ring_at, color::ring(), BorderStyle::Solid).border_widths(gpui::px(2.)).corner_radii(round));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

/// Which element has the ring, for tests/vm-quick.sh (`$XDG_RUNTIME_DIR/<program>-ring`).
fn note_ring(id: &str) {
    thread_local! { static LAST: RefCell<String> = const { RefCell::new(String::new()) }; }
    if LAST.with(|l| *l.borrow() == id) {
        return;
    }
    LAST.with(|l| *l.borrow_mut() = id.to_string());
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let program = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{program}-ring")), format!("ring={id}\n"));
}

impl Stop for Stateful<Div> {
    fn stop(self, cx: &App) -> Self {
        stop_with(self, None, cx)
    }

    fn stop_in(self, scroller: &ScrollHandle, cx: &App) -> Self {
        stop_with(self, Some(scroller.clone()), cx)
    }
}

/// Pressed look on mouse down; the action still waits for release over it (gpui's `on_click`).
/// Moving off while held drops the pressed look (vendor/gpui-pre, `ElementClickedState::away`).
#[allow(dead_code)]
pub trait Press: Sized {
    fn press(self) -> Self;
    fn press_row(self) -> Self;
}

impl Press for Stateful<Div> {
    fn press(self) -> Self {
        self.active(|s| s.opacity(0.7))
    }

    fn press_row(self) -> Self {
        self.active(|s| s.bg(color::pressed()))
    }
}

pub mod color {
    //! The window's colours, light or dark as the desktop is (`DARK`).
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    pub static DARK: AtomicBool = AtomicBool::new(false);
    /// Set when this program draws mostly on glass (bar, Dock, panels): `muted` gets stronger.
    pub static ON_GLASS: AtomicBool = AtomicBool::new(false);
    /// Set while the High Contrast theme's on (`themes::apply`): picks keep its strong accent.
    pub static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);

    #[allow(dead_code)]
    pub fn high_contrast() -> bool {
        HIGH_CONTRAST.load(Ordering::Relaxed)
    }

    /// Theme overrides (`themes`); `OWN` means namiOS's own colour.
    const OWN: u32 = u32::MAX;
    #[allow(clippy::declare_interior_mutable_const)]
    const NOT_SET: AtomicU32 = AtomicU32::new(OWN);
    #[allow(clippy::declare_interior_mutable_const)]
    const ROW: [AtomicU32; 14] = [NOT_SET; 14];
    /// The accent is a design's own, which says what's on it in light and in dark.
    pub static BROUGHT: AtomicBool = AtomicBool::new(false);
    static THEME: [[AtomicU32; 14]; 2] = [ROW; 2];

    #[allow(dead_code)]
    pub fn set_slot(dark: bool, slot: usize, value: Option<u32>) {
        THEME[dark as usize][slot].store(value.unwrap_or(OWN), Ordering::Relaxed);
    }

    /// Every color a theme or a design has set, to put back.
    #[allow(dead_code)]
    pub struct Kept([[u32; 14]; 2], bool);

    #[allow(dead_code)]
    pub fn keep() -> Kept {
        Kept(THEME.each_ref().map(|look| look.each_ref().map(|c| c.load(Ordering::Relaxed))), BROUGHT.load(Ordering::Relaxed))
    }

    #[allow(dead_code)]
    pub fn put_back(kept: &Kept) {
        for (look, had) in THEME.iter().zip(&kept.0) {
            for (slot, had) in look.iter().zip(had) {
                slot.store(*had, Ordering::Relaxed);
            }
        }
        BROUGHT.store(kept.1, Ordering::Relaxed);
    }

    fn themed(slot: usize, light: u32, dark: u32) -> u32 {
        let is_dark = DARK.load(Ordering::Relaxed);
        match THEME[is_dark as usize][slot].load(Ordering::Relaxed) {
            OWN => if is_dark { dark } else { light },
            value => value,
        }
    }

    fn pick(light: u32, dark: u32) -> u32 {
        if DARK.load(Ordering::Relaxed) { dark } else { light }
    }

    pub fn text() -> u32 { themed(0, 0x18181b, 0xf2f3f6) }
    /// On frosted glass a flat light grey washes out over the blur, so use a stronger one.
    pub fn muted() -> u32 {
        if ON_GLASS.load(Ordering::Relaxed) { muted_on_glass() } else { themed(1, 0x66666f, 0x9aa2b2) }
    }
    pub fn muted_on_glass() -> u32 {
        if super::vibrant() { themed(1, 0x52525b, 0xbcc2ce) } else { themed(1, 0x66666f, 0x9aa2b2) }
    }
    pub fn faint() -> u32 { themed(2, 0xa1a1aa, 0x5d6476) }
    pub fn line() -> u32 { themed(3, 0xe4e4e7, 0x2a3040) }
    pub fn field_line() -> u32 { themed(4, 0xd4d4d8, 0x3a4152) }
    pub fn soft() -> u32 { themed(5, 0xf4f4f5, 0x212634) }
    pub fn tile() -> u32 { themed(6, 0xffffff, 0x1e2330) }
    pub fn ground() -> u32 { themed(7, 0xfafafa, 0x13161d) }
    pub fn panel() -> u32 { themed(8, 0xffffff, 0x191d26) }
    pub fn fill() -> u32 { themed(9, 0x18181b, 0xf2f3f6) }
    pub fn on_text() -> u32 { themed(10, 0xffffff, 0x13161d) }
    pub fn bad() -> u32 { themed(13, BAD.0, BAD.1) }
    pub const BAD: (u32, u32) = (0xb3443c, 0xe08a8a);
    pub fn bad_soft() -> u32 { pick(0xf8eeec, 0x3a2427) }
    pub fn on_bad() -> u32 { pick(0xffffff, 0x13161d) }
    pub fn good() -> u32 { pick(0x4f7a5a, 0x9cc4a4) }
    pub fn good_soft() -> u32 { pick(0xeef4ef, 0x1c2b23) }
    /// The microphone in use: the bar's dot orange, as a Mac's (a camera's is `good()`'s green).
    #[allow(dead_code)]
    pub fn listening() -> u32 { pick(0xd9730d, 0xf5a142) }
    /// Today on a calendar: red, white on it, dark on dark's paler one (tests); with a theme's or a
    /// design's colors, their accent.
    #[allow(dead_code)]
    pub fn today() -> u32 { if others_panel() { accent() } else { pick(0xd0342c, 0xf07c74) } }
    #[allow(dead_code)]
    pub fn on_today() -> u32 { if others_panel() { on_accent() } else { pick(0xffffff, 0x13161d) } }
    /// The days around the month on a calendar: well apart from the month's in every design, whose
    /// `faint()` can be close to its text.
    #[allow(dead_code)]
    pub fn day_outside() -> u32 { mix(text(), panel(), 0.4) }
    #[allow(dead_code)]
    pub fn deep() -> u32 { pick(0x2a3650, 0xc2cfe4) }
    // The accent, as a Mac has its one: slate unless another's picked (themes::DEFAULT_ACCENT).
    // It's for what's on or picked, as a small mark: a switch on, a checkbox ticked, a radio
    // picked, a slider's filled part, a picked tile's ring, the focus ring and selected text,
    // the default button, a menu's lit line, a Control Center button that's on. Selections are
    // grey (the sidebar's pick, a segment, a list's line: `side_picked`, `segment_on`,
    // `row_picked`), `fill()` too (the neutral ink of charts and levels).

    /// Blue: on light (white words read on it), and pale, for words on dark (themes::ACCENTS).
    #[allow(dead_code)]
    pub const BLUE: (u32, u32) = (0x2f6fde, 0x7aa7f0);
    /// Slate, picked: on light, pale on dark, and deep, a fill on dark white reads on.
    pub const SLATE: (u32, u32, u32) = (0x45577a, 0xa9bad6, 0x5a72a3);

    /// The accent as lines, glyphs and words (links): in dark, its pale value, which reads on
    /// the dark ground.
    pub fn accent() -> u32 { themed(11, SLATE.0, SLATE.1) }
    /// The accent as a fill with white on it (`on_accent`): in dark, its deep value, as a Mac's.
    #[allow(dead_code)]
    pub fn accent_fill() -> u32 {
        if BROUGHT.load(Ordering::Relaxed) {
            return themed(9, SLATE.0, SLATE.2);
        }
        match THEME[0][11].load(Ordering::Relaxed) {
            _ if !DARK.load(Ordering::Relaxed) => accent(),
            OWN => SLATE.2,
            accent if accent == SLATE.0 => SLATE.2,
            accent => accent,
        }
    }
    /// What's on `accent_fill`.
    #[allow(dead_code)]
    pub fn on_accent() -> u32 { if BROUGHT.load(Ordering::Relaxed) { themed(10, 0xffffff, 0xffffff) } else { 0xffffff } }
    /// A switch that's on: the accent, unless the design has a color for it.
    #[allow(dead_code)]
    pub fn switch_on() -> u32 {
        match THEME[DARK.load(Ordering::Relaxed) as usize][12].load(Ordering::Relaxed) {
            OWN => accent_fill(),
            on => on,
        }
    }
    /// Whether the accent is the theme's own: none picked (slate), with namiOS's own colours.
    fn own_accent() -> bool {
        let slot = THEME[0][11].load(Ordering::Relaxed);
        slot == OWN || slot == SLATE.0
    }
    /// The default button's (Continue, Done, Save): the accent picked; with none, the theme's
    /// own ink, as the first start's setup, the namiOS site's main button and the USB Writer
    /// have it (near-black; near-white in dark), not slate's blue. (Another theme's own accent
    /// is its ink already: Nord's, Gruvbox's.)
    #[allow(dead_code)]
    pub fn default_fill() -> u32 {
        if own_accent() { fill() } else { accent_fill() }
    }
    /// What's on `default_fill`.
    #[allow(dead_code)]
    pub fn on_default() -> u32 {
        if own_accent() { on_text() } else { on_accent() }
    }
    /// A soft tint of it, mixed into the panel.
    pub fn accent_soft() -> u32 {
        let accent = match THEME[0][11].load(Ordering::Relaxed) {
            OWN => SLATE.0,
            accent => accent,
        };
        mix(accent, panel(), if DARK.load(Ordering::Relaxed) { 0.22 } else { 0.1 })
    }
    /// See-through, under words. Light enough that text on it stays AA over the thinnest
    /// ground (tests).
    #[allow(dead_code)]
    pub fn accent_wash() -> gpui::Rgba {
        gpui::rgba((accent() << 8) | pick(0x1a, 0x1e))
    }
    /// Selected text's ground, as a Mac's: the accent, see-through.
    #[allow(dead_code)]
    pub fn selection(tiny: bool) -> gpui::Rgba {
        gpui::rgba((accent() << 8) | if tiny { 0x9c } else { 0x5c })
    }

    /// `a` over `b`, `t` of it.
    fn mix(a: u32, b: u32, t: f32) -> u32 {
        let part = |shift: u32| {
            let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
            ((x * t + y * (1. - t)).round() as u32) << shift
        };
        part(16) | part(8) | part(0)
    }
    /// WCAG's: 1 to 21.
    #[allow(dead_code)]
    pub fn contrast(a: u32, b: u32) -> f32 {
        let light = |c: u32| [(16, 0.2126), (8, 0.7152), (0, 0.0722)].iter().map(|(shift, share)| {
            let v = (c >> shift & 0xff) as f32 / 255.;
            share * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        }).sum::<f32>() + 0.05;
        let (a, b) = (light(a), light(b));
        (a / b).max(b / a)
    }

    /// `c`, or as near to it on the way to `text` as reads (4.5:1) on all of `on`.
    #[allow(dead_code)]
    pub fn readable(c: u32, text: u32, on: &[u32]) -> u32 {
        (0..=20).map(|step| mix(text, c, step as f32 / 20.)).find(|c| on.iter().all(|on| contrast(*c, *on) >= 4.5)).unwrap_or(text)
    }

    /// `c`, or as near to it as has `least` against `with`: darker under something light, else lighter.
    #[allow(dead_code)]
    pub fn under(c: u32, with: u32, least: f32) -> u32 {
        let to = if contrast(with, 0) > contrast(with, 0xffffff) { 0 } else { 0xffffff };
        (0..=20).map(|step| mix(to, c, step as f32 / 20.)).find(|c| contrast(*c, with) >= least).unwrap_or(to)
    }

    /// A line's ground while it's picked (`row_picked`), on `panel`.
    #[allow(dead_code)]
    pub fn picked_on(panel: u32, text: u32, dark: bool) -> u32 {
        mix(text, panel, if dark { 0x12 } else { 0x1a } as f32 / 255.)
    }

    pub fn ring() -> gpui::Rgba {
        gpui::rgba((accent() << 8) | 0xd0)
    }
    pub fn comment() -> u32 { pick(0x8b8b93, 0x6f7686) }
    /// A nami file's syntax colours, matching the website (site/src/data/hl.js).
    #[allow(dead_code)]
    pub fn code_inner_key() -> u32 { pick(0x52525b, 0xb3bac7) }
    #[allow(dead_code)]
    pub fn code_number() -> u32 { pick(0x8a6a2e, 0xd8bd8a) }
    #[allow(dead_code)]
    pub fn code_string() -> u32 { pick(0x4f7a5a, 0x9cc4a4) }
    #[allow(dead_code)]
    pub fn code_secret() -> u32 { pick(0x6e5a8a, 0xc2acd6) }
    #[allow(dead_code)]
    pub fn current_line() -> gpui::Rgba {
        gpui::rgba((text() << 8) | pick(0x06, 0x07))
    }
    #[allow(dead_code)]
    pub fn indent_guide() -> gpui::Rgba {
        gpui::rgba((text() << 8) | pick(0x1c, 0x1c))
    }

    /// Text keeps WCAG AA over anything behind it, `side_muted()` 3:1 (tests below).
    pub fn sidebar_glass() -> gpui::Rgba {
        super::frosted(ground(), super::Pane::Sidebar)
    }
    pub fn side_muted() -> u32 { pick(0x52525b, 0xb4bac7) }
    /// A text field's placeholder (TextInput's): AA wherever a field is, on every glass step,
    /// light and dark (tests). On glass the field's fill is `steadied`.
    pub fn placeholder() -> u32 { pick(0x45454d, 0xc8cdd8) }
    /// Under a field's fill on glass: steadies what shows through, so what's in it (its
    /// placeholder, a shortcut in `side_muted()`) keeps AA on every glass step (tests).
    pub fn search_ground() -> gpui::Rgba {
        gpui::rgba(pick(0xffffff60, 0x13161d80))
    }
    /// A field's fill (`tint`) over `search_ground()`, as one colour: what's behind shows
    /// through both the same.
    pub fn steadied(tint: gpui::Rgba) -> gpui::Rgba {
        layered(tint, search_ground())
    }
    /// `top` over `under`, both see-through, as one colour.
    pub fn layered(top: gpui::Rgba, under: gpui::Rgba) -> gpui::Rgba {
        let a = top.a + under.a * (1. - top.a);
        let mix = |t: f32, u: f32| if a == 0. { 0. } else { (t * top.a + u * under.a * (1. - top.a)) / a };
        gpui::Rgba { r: mix(top.r, under.r), g: mix(top.g, under.g), b: mix(top.b, under.b), a }
    }
    #[allow(dead_code)]
    pub fn picked_pill() -> gpui::Rgba {
        gpui::rgba(pick(0xffffffc8, 0xffffff1f))
    }
    pub fn hover_pill() -> gpui::Rgba {
        gpui::rgba(pick(0x0000000c, 0xffffff10))
    }
    /// The sidebar's pick: a lifted grey pill, a step deeper than the hover; quieter while
    /// another window's in front. Tests keep the words at AA on it.
    #[allow(dead_code)]
    pub fn side_picked(in_front: bool) -> gpui::Rgba {
        if super::kit().buttons == super::Buttons::Tonal && !high_contrast() {
            return gpui::Rgba { a: if in_front { 1. } else { 0.6 }, ..gpui::rgb(tonal()) };
        }
        gpui::rgba((text() << 8) | if in_front { pick(0x1a, 0x1e) } else { pick(0x10, 0x15) })
    }
    /// Grey, not slate: slate is for what's on. Tests keep the words at AA on it.
    #[allow(dead_code)]
    pub fn row_hover() -> gpui::Rgba {
        gpui::rgba((text() << 8) | pick(0x0f, 0x0a))
    }
    #[allow(dead_code)]
    pub fn row_picked() -> gpui::Rgba {
        gpui::rgba((text() << 8) | pick(0x1a, 0x12))
    }
    pub fn pressed() -> gpui::Rgba {
        gpui::rgba((text() << 8) | 0x24)
    }
    pub fn dim() -> gpui::Rgba {
        gpui::rgba(0x0e111966)
    }
    pub fn card_line() -> u32 { pick(0xececef, 0x252a38) }

    #[allow(dead_code)]
    pub fn controls_ground() -> u32 { themed(7, 0xe6e8ec, 0x161920) }
    /// Whether the panel's color is a theme's or a design's, not namiOS's own.
    fn others_panel() -> bool {
        THEME[DARK.load(Ordering::Relaxed) as usize][8].load(Ordering::Relaxed) != OWN
    }
    /// Tests keep the text on it at AA over anything. With Glass, on Control Center's clear
    /// ground, it brings its own ground under its words (`Lens::module_scrim`).
    #[allow(dead_code)]
    pub fn module() -> gpui::Rgba {
        let lift = if others_panel() { gpui::rgba((panel() << 8) | 0xd9) } else { gpui::rgba(pick(0xffffffb8, 0xffffff10)) };
        // (See-through, it'd show its own shadow.)
        if super::edge().1 == super::Shadow::Hard {
            return layered(lift, gpui::rgb(controls_ground()));
        }
        let dark = DARK.load(Ordering::Relaxed);
        match super::desktop_lens().map(|lens| lens.module_scrim(dark)) {
            Some(scrim) if scrim > 0 => layered(lift, gpui::rgba((controls_ground() << 8) | scrim)),
            _ => lift,
        }
    }
    #[allow(dead_code)]
    pub fn module_line() -> gpui::Rgba {
        gpui::rgba(pick(0x0f172a0d, 0xffffff0a))
    }
    #[allow(dead_code)]
    pub fn module_lit() -> gpui::Rgba {
        gpui::rgba(pick(0xffffffe6, 0xffffff1a))
    }
    #[allow(dead_code)]
    pub fn round_off() -> gpui::Rgba {
        gpui::rgba((text() << 8) | 0x1f)
    }
    #[allow(dead_code)]
    pub fn hairline() -> gpui::Rgba {
        gpui::rgba((text() << 8) | 0x1a)
    }
    #[allow(dead_code)]
    pub fn level_track() -> gpui::Rgba {
        gpui::rgba((text() << 8) | pick(0x17, 0x24))
    }
    #[allow(dead_code)]
    pub fn level_fill() -> u32 { pick(0x323a4b, 0xe4e7ec) }
    /// The glyph on Control Center's white fill, the same in light and dark.
    #[allow(dead_code)]
    pub fn level_ink() -> u32 { 0x6b7180 }
    #[allow(dead_code)]
    pub fn level_knob() -> u32 { 0xffffff }
    /// A module made solid, for stacked things (notifications) where see-through would show the one under.
    #[allow(dead_code)]
    pub fn module_solid() -> u32 { pick(0xf8f9fa, 0x25272e) }

    #[allow(dead_code)]
    pub fn grouped() -> u32 { themed(7, 0xf0f1f4, 0x161920) }
    /// In light, `muted()` is under AA on the grey (tests).
    #[allow(dead_code)]
    pub fn grouped_muted() -> u32 {
        if DARK.load(Ordering::Relaxed) || others_panel() { muted() } else { 0x5f5f68 }
    }
    #[allow(dead_code)]
    pub fn segment_track() -> gpui::Rgba {
        gpui::rgba((text() << 8) | 0x12)
    }
    /// A segmented control's pick: a raised white pill, a lighter grey in dark, as a Mac's
    /// (never the accent; grey, not slate, in dark).
    #[allow(dead_code)]
    pub fn segment_on() -> u32 {
        if super::kit().buttons == super::Buttons::Tonal {
            tonal()
        } else if others_panel() && DARK.load(Ordering::Relaxed) {
            mix(text(), panel(), 0.24)
        } else {
            pick(0xffffff, 0x5a5e69)
        }
    }
    /// The accent's tint under what's picked and under buttons, in a tonal design.
    #[allow(dead_code)]
    pub fn tonal() -> u32 {
        let accent = match THEME[0][11].load(Ordering::Relaxed) {
            OWN => SLATE.0,
            accent => accent,
        };
        mix(accent, panel(), if DARK.load(Ordering::Relaxed) { 0.5 } else { 0.18 })
    }
    #[allow(dead_code)]
    pub fn push() -> gpui::Rgba {
        gpui::rgba((text() << 8) | 0x14)
    }
    #[allow(dead_code)]
    pub fn switch_off() -> gpui::Rgba {
        gpui::rgba((text() << 8) | 0x2e)
    }

    /// The island mimics iOS's Dynamic Island on purpose (the one place namiOS looks like Apple):
    /// pure black, with iOS's dark fills and track.
    #[allow(dead_code)]
    pub fn island() -> u32 { 0x000000 }
    #[allow(dead_code)]
    pub fn island_raised() -> u32 { 0x1c1c1e }
    #[allow(dead_code)]
    pub fn island_pressed() -> u32 { 0x2c2c2e }
    #[allow(dead_code)]
    pub fn on_island() -> u32 { 0xffffff }
    #[allow(dead_code)]
    pub fn island_muted() -> u32 { 0x949494 }
    #[allow(dead_code)]
    pub fn island_track() -> u32 { 0x3a3a3c }
    #[allow(dead_code)]
    pub fn island_faint() -> u32 { 0x616161 }
    #[allow(dead_code)]
    pub fn island_good() -> u32 { 0x7fcf92 }
    #[allow(dead_code)]
    pub fn island_low() -> u32 { 0xe08a8a }
    /// The microphone in use, orange as iOS's dot.
    #[allow(dead_code)]
    pub fn island_listening() -> u32 { 0xff9f0a }

    /// The colours as if the desktop were dark (or light) while it's held, then as they were:
    /// what's drawn straight on the wallpaper (the clear menu bar) reads by the picture under
    /// it, not by the desktop's look. Only for what's built while it's held: a colour asked
    /// for later (an animation's) is as the desktop is.
    #[allow(dead_code)]
    pub struct AsIf(bool);

    #[allow(dead_code)]
    pub fn as_if_dark(dark: bool) -> AsIf {
        AsIf(DARK.swap(dark, Ordering::Relaxed))
    }

    impl Drop for AsIf {
        fn drop(&mut self) {
            DARK.store(self.0, Ordering::Relaxed);
        }
    }
}

/// One geometry for every window: a radius family, gutters, one soft shadow.
#[allow(dead_code)]
pub mod shape {
    pub const CARD: f32 = 14.;
    /// As round as a card, so a card in one sits in it as in a page.
    pub const PANEL: f32 = CARD;
    pub const FLOATING: f32 = 18.;
    pub const CONTROL: f32 = 10.;
    pub const ROW: f32 = 8.;
    pub const SMALL: f32 = 5.;
    pub const GUTTER: f32 = 28.;
    pub const GAP: f32 = 16.;
    /// (Room for a line's name and its value at the end: "Wi-Fi & Network   Ethernet".)
    pub const SIDEBAR: f32 = 240.;
    pub const BUTTON: f32 = 36.;
    pub const BUTTON_LARGE: f32 = 40.;
    pub const MODULE: f32 = CARD;
    /// Nearly concentric with its modules (10 in).
    pub const CONTROLS: f32 = 22.;
    pub const MODULE_INSET: f32 = 12.;
    pub const MENU: f32 = 12.;
    pub const GROUP_ROW: f32 = 40.;
    pub const PUSH: f32 = 28.;
}

/// Type steps. `tracking` is applied to every size by the text system; `leading` through
/// `Type::type_size`.
#[allow(dead_code)]
pub mod text {
    pub const DISPLAY: f32 = 38.;
    pub const TITLE: f32 = 26.;
    pub const DIALOG: f32 = 20.;
    pub const HEADLINE: f32 = 17.;
    pub const SECTION: f32 = 15.;
    pub const BODY: f32 = 14.;
    pub const CALLOUT: f32 = 13.;
    pub const META: f32 = 12.;
    pub const CAPTION: f32 = 11.;

    /// Letter spacing in ems at `size` px as drawn (text size already applied). Rounded to
    /// thousandths so nearby sizes share shaping.
    pub fn tracking(size: f32) -> f32 {
        const AT: [(f32, f32); 8] = [(10., 0.02), (11., 0.012), (12., 0.006), (13., 0.), (16., 0.), (20., -0.01), (28., -0.02), (72., -0.022)];
        let em = match AT.iter().position(|(s, _)| size < *s) {
            Some(0) => AT[0].1,
            None => AT[AT.len() - 1].1,
            Some(i) => {
                let ((s0, t0), (s1, t1)) = (AT[i - 1], AT[i]);
                t0 + (t1 - t0) * (size - s0) / (s1 - s0)
            }
        };
        (em * 1000.).round() / 1000.
    }

    /// Line height as a multiple of `size` (Geist's own is 1.3).
    pub fn leading(size: f32) -> f32 {
        match size {
            s if s >= 32. => 1.1,
            s if s >= 24. => 1.15,
            s if s >= 20. => 1.2,
            s if s >= 17. => 1.3,
            s if s >= 13. => 1.45,
            _ => 1.35,
        }
    }
}

/// Digits of one width: a clock, a percentage or a size doesn't move what's beside it as it changes.
#[allow(dead_code)]
pub fn figures() -> gpui::FontFeatures {
    static TABULAR: std::sync::LazyLock<std::sync::Arc<Vec<(String, u32)>>> = std::sync::LazyLock::new(|| std::sync::Arc::new(vec![("tnum".into(), 1)]));
    gpui::FontFeatures(TABULAR.clone())
}

/// Installs `text::tracking` in the text system, before any window. Linux only: there gpui's
/// text system is namiOS's (vendor/gpui-pre-wgpu).
#[allow(dead_code)]
pub fn set_type() {
    #[cfg(target_os = "linux")]
    gpui_wgpu::set_tracking(text::tracking);
}

/// Sets size with its leading. For standalone text, not a row label its row centres.
#[allow(dead_code)]
pub trait Type: Styled + Sized {
    fn type_size(self, size: f32) -> Self {
        let of = self.text_size(px(size)).line_height(gpui::relative(text::leading(size)));
        if size >= text::HEADLINE { of.font_family(headings()) } else { of }
    }

    fn display(self, size: f32) -> Self {
        self.type_size(size).font_weight(FontWeight::SEMIBOLD)
    }
}

impl<E: Styled> Type for E {}

#[allow(dead_code)]
pub fn soft_shadow() -> Vec<gpui::BoxShadow> {
    let dark = color::DARK.load(Ordering::Relaxed);
    let (near, far) = if dark { (0x00000038, 0x00000030) } else { (0x0f172a0a, 0x0f172a0c) };
    shadow_of(near, 2., far, 4., 14.)
}

/// A switch as the design has it, `off` its track's color; the caller handles the press.
#[allow(dead_code)]
pub fn switch_drawn(id: SharedString, on: bool, off: gpui::Rgba) -> Div {
    use gpui::AnimationExt;
    let kind = kit().switches;
    let ((w, h), knob, round) = match kind {
        Switches::Compact => ((34., 20.), 16., 10.),
        Switches::Wide => ((42., 25.), 21., 12.5),
        Switches::Outlined => ((42., 25.), 17., 12.5),
        Switches::Square => ((36., 20.), 14., corner(4.)),
    };
    let t = if on { 1f32 } else { 0f32 };
    let snap = || crate::motion::spring(crate::motion::SNAP).to(t);
    let outlined = matches!(kind, Switches::Outlined | Switches::Square);
    // (Read here: what's drawn later may be under another design's colors.)
    let (quiet, white, knob_round) = (color::muted(), color::level_knob(), corner(2.));
    let turned = if color::switch_on() == color::accent_fill() { color::on_accent() } else { 0xffffff };
    let ink = gpui::Rgba { a: 1., ..rgb(color::muted()) };
    let lit = rgb(color::switch_on());
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .rounded(px(round))
        .when(!outlined, |d| d.bg(off))
        .when(outlined, |d| d.child(div().absolute().top_0().left_0().size_full().rounded(px(round)).border(px(1.5)).border_color(ink)))
        .child(div().absolute().top_0().left_0().size_full().rounded(px(round)).bg(lit).with_spring(ElementId::NamedInteger(id.clone(), 1), snap(), |el, t| el.opacity(t.clamp(0., 1.))))
        .child(div().absolute().when(!outlined, |d| d.shadow(knob_shadow())).with_spring(ElementId::NamedInteger(id, 2), snap(), move |el, t| {
            // (Outlined, it's small until it's on.)
            let size = if kind == Switches::Outlined { knob * (0.68 + 0.32 * t) } else { knob };
            let middle = h / 2. + (w - h) * t;
            let fill = if outlined { crate::motion::mix(quiet, turned, t) } else { rgb(white) };
            el.size(px(size)).top(px((h - size) / 2.)).left(px(middle - size / 2.)).rounded(px(if kind == Switches::Square { knob_round } else { size / 2. })).bg(fill)
        }))
}

/// Of a segment that's picked: none in a design without shadows.
#[allow(dead_code)]
pub fn pick_shadow() -> Vec<gpui::BoxShadow> {
    if edge().1 == Shadow::None { Vec::new() } else { knob_shadow() }
}

/// White, lifted by a shadow and a faint ring so it shows on a white fill too.
#[allow(dead_code)]
pub fn knob_shadow() -> Vec<gpui::BoxShadow> {
    let one = |c: u32, down: f32, blur: f32, spread: f32| gpui::BoxShadow { color: gpui::rgba(c).into(), offset: gpui::point(gpui::px(0.), px(down)), blur_radius: px(blur), spread_radius: px(spread), inset: false };
    vec![one(0x0000001f, 0., 0., 0.5), one(0x00000038, 1., 3., 0.)]
}

/// What clips cards leaves this much at their right and bottom for the hard shadow of a design with one.
#[allow(dead_code)]
pub fn shadow_room() -> f32 {
    if edge().1 == Shadow::Hard { 4. } else { 0. }
}

#[allow(dead_code)]
pub fn module_edge() -> Vec<gpui::BoxShadow> {
    // (With glass a light top edge; the others' cards say it as their panels do.)
    match edge() {
        (Line::Fine, Shadow::Soft | Shadow::Deep) => {}
        (_, Shadow::Hard) => return vec![hard_shadow()],
        _ => return Vec::new(),
    }
    vec![gpui::BoxShadow { color: color::module_lit().into(), offset: gpui::point(gpui::px(0.), px(1.)), blur_radius: gpui::px(0.), spread_radius: gpui::px(0.), inset: true }]
}

#[allow(dead_code)]
pub fn module() -> Div {
    div()
        .flex()
        .flex_col()
        .p(px(shape::MODULE_INSET))
        .rounded(crate::look::round(shape::MODULE))
        .bg(color::module())
        .border_1()
        .border_color(line_or(color::module_line()))
        .shadow(module_edge())
}

#[allow(dead_code)]
pub fn module_title(title: impl Into<SharedString>) -> Div {
    div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(title.into().to_string()))
}

/// Frosted only where niri blurs behind it (`see_through`), solid otherwise.
#[allow(dead_code)]
pub fn chip(see_through: bool) -> Div {
    let fill = if see_through { frosted(color::panel(), Pane::Panel) } else { rgb(color::panel()) };
    div()
        .rounded(crate::look::round(shape::ROW))
        .border_1()
        .border_color(if see_through { glass_line() } else { rgb(color::line()) })
        .bg(fill)
        .shadow(if see_through { material(Depth::Chip) } else { popup_shadow() })
}

#[allow(dead_code)]
pub fn group() -> Div {
    match kit().lists {
        Lists::Plain => div().flex().flex_col(),
        _ => module().p_0().overflow_hidden(),
    }
}

/// All but the `last` get a hairline starting where the words do, as on a Mac.
#[allow(dead_code)]
pub fn group_row(last: bool) -> Div {
    div()
        .relative()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .min_h(px(spaced(shape::GROUP_ROW)))
        .px(px(if kit().lists == Lists::Plain { 2. } else { spaced(shape::MODULE_INSET) }))
        .py(px(spaced(6.)))
        .when(!last, |d| d.child(match kit().lists {
            // (The page seen between them.)
            Lists::Separate => div().absolute().bottom_0().left_0().right_0().h(px(3.)).bg(rgb(color::grouped())),
            Lists::Plain => div().absolute().bottom_0().left_0().right_0().h(gpui::px(1.)).bg(color::hairline()),
            Lists::Grouped => div().absolute().bottom_0().left(px(spaced(shape::MODULE_INSET))).right_0().h(gpui::px(1.)).bg(color::hairline()),
        }))
}

#[allow(dead_code)]
pub fn segments() -> Div {
    div().flex().flex_none().items_center().p(px(3.)).gap(px(2.)).rounded(ends(shape::PUSH + 2.)).bg(color::segment_track())
}

#[allow(dead_code)]
pub fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, picked: bool) -> Stateful<Div> {
    segment_base(id, picked).child(label.into())
}

#[allow(dead_code)]
pub fn icon_segment(id: impl Into<ElementId>, icon: &str, label: impl Into<SharedString>, picked: bool) -> Stateful<Div> {
    segment_base(id, picked).gap(px(6.)).child(crate::icons::glyph(icon, 14., if picked { color::text() } else { color::muted() })).child(label.into())
}

#[allow(dead_code)]
fn segment_base(id: impl Into<ElementId>, picked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(shape::PUSH - 4.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(ends(shape::PUSH - 4.))
        .text_size(px(text::CALLOUT))
        .cursor_pointer()
        .when(picked, |d| d.bg(rgb(color::segment_on())).shadow(pick_shadow()).font_weight(FontWeight::MEDIUM))
        .when(!picked, |d| d.hover(|s| s.bg(color::hover_pill())))
        .press_row()
}

#[allow(dead_code)]
pub fn push_button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool, enabled: bool) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex_none()
        .h(px(shape::PUSH))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(ends(shape::PUSH))
        .text_size(px(text::CALLOUT))
        .font_weight(FontWeight::MEDIUM)
        .child(label.into());
    let b = if primary {
        b.bg(rgb(color::default_fill())).text_color(rgb(color::on_default()))
    } else {
        match kit().buttons {
            Buttons::Soft => b.bg(color::push()).text_color(rgb(color::text())),
            Buttons::Tonal => b.bg(rgb(color::tonal())).text_color(rgb(color::text())),
            Buttons::Outlined => b.border_1().border_color(color::switch_off()).text_color(rgb(color::text())),
            Buttons::Plain => b.text_color(rgb(color::accent())),
        }
    };
    match (enabled, primary) {
        (false, _) => b.opacity(0.4),
        (true, true) => b.cursor_pointer().hover(|s| s.opacity(0.88)).press(),
        (true, false) => b.cursor_pointer().hover(|s| s.bg(color::round_off())).press_row(),
    }
}

#[allow(dead_code)]
pub fn lifted_shadow() -> Vec<gpui::BoxShadow> {
    let dark = color::DARK.load(Ordering::Relaxed);
    let (near, far) = if dark { (0x00000050, 0x00000060) } else { (0x0f172a14, 0x0f172a1f) };
    shadow_of(near, 3., far, 10., 30.)
}

/// Tight enough for a pop-up, which has little room round it: a shadow cut off at that edge
/// shows as a faint rectangle. gpui's blur radius is sigma; it reaches about 3x.
#[allow(dead_code)]
pub fn popup_shadow() -> Vec<gpui::BoxShadow> {
    let dark = color::DARK.load(Ordering::Relaxed);
    let (near, far) = if dark { (0x00000050, 0x00000060) } else { (0x0f172a14, 0x0f172a1f) };
    shadow_of(near, 2., far, 4., 4.)
}

/// A notification's: it ends inside the room round it, and before it darkens the next one.
#[allow(dead_code)]
pub fn banner_shadow() -> Vec<gpui::BoxShadow> {
    let dark = color::DARK.load(Ordering::Relaxed);
    let (near, far) = if dark { (0x00000048, 0x00000050) } else { (0x0f172a14, 0x0f172a1c) };
    let mut shadows = shadow_of(near, 1.5, far, 2., 4.);
    shadows.extend(lit_edge());
    shadows
}

/// How far `popup_shadow` reaches below what it's under.
#[allow(dead_code)]
pub const POPUP_SHADOW_REACH: f32 = 4. + 3. * 4.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Depth {
    Chip,
    Panel,
    Sheet,
}

#[allow(dead_code)]
pub fn material(depth: Depth) -> Vec<gpui::BoxShadow> {
    let mut shadows = match depth {
        Depth::Chip => popup_shadow(),
        Depth::Panel => lifted_shadow(),
        Depth::Sheet => {
            let dark = color::DARK.load(Ordering::Relaxed);
            let (near, far) = if dark { (0x00000058, 0x00000078) } else { (0x0f172a18, 0x0f172a2a) };
            shadow_of(near, 4., far, 18., 44.)
        }
    };
    shadows.extend(lit_edge());
    shadows
}

/// Of what's black in every look and stands over the windows: the open Island, AirPods' card.
#[allow(dead_code)]
pub fn black_card_shadow() -> Vec<gpui::BoxShadow> {
    shadow_of(0x00000030, 4., 0x00000052, 11., 30.)
}

/// The Dock's: the desktop is under it, so it has a shadow only in a design with hard ones.
#[allow(dead_code)]
pub fn dock_edge() -> Vec<gpui::BoxShadow> {
    let hard = (edge().1 == Shadow::Hard).then(hard_shadow);
    hard.into_iter().chain(lit_edge()).collect()
}

#[allow(dead_code)]
pub fn lit_edge() -> Vec<gpui::BoxShadow> {
    if !(glass().on() && in_namios()) {
        return Vec::new();
    }
    let dark = color::DARK.load(Ordering::Relaxed);
    let edge = |colour: u32, x: f32, y: f32| gpui::BoxShadow { color: gpui::rgba(colour).into(), offset: gpui::point(gpui::px(x), gpui::px(y)), blur_radius: gpui::px(0.), spread_radius: gpui::px(0.), inset: true };
    let lens = lens();
    if !lens.on() {
        return vec![edge(if dark { 0xffffff1c } else { 0xffffffd0 }, 0., 1.)];
    }
    // With Glass, niri lights the rim from the top left, so one line along the top. Lines on the
    // other sides made a second outline over dark wallpapers.
    let s = lens.strength();
    let lit = if dark { 0x1c + (0x18 as f32 * s) as u32 } else { 0xd8 + (0x27 as f32 * s) as u32 };
    vec![edge(0xffffff00 | lit, 0., 1.)]
}

static LENS: AtomicU8 = AtomicU8::new(0);

#[allow(dead_code)]
pub fn set_lens(lens: Lens) {
    LENS.store(Lens::ALL.iter().position(|l| *l == lens).unwrap_or(0) as u8, Ordering::Relaxed);
}

#[allow(dead_code)]
pub fn lens() -> Lens {
    Lens::ALL.get(LENS.load(Ordering::Relaxed) as usize).copied().unwrap_or(Lens::Off)
}

/// A frosted surface `t` of the way in (0..1): its shadow lifts it as it arrives. The blur is
/// niri's and there at once, so with glass it starts half opaque; gpui can't scale an element.
#[allow(dead_code)]
/// Faded in or out (`t` 0 to 1), its shadow where it'll be all along: nothing moves, as a Mac's
/// menus. (Frosted, from half: the blur behind it is there at once.)
pub fn fade<E: Styled>(el: E, t: f32, depth: Depth) -> E {
    let t = t.clamp(0., 1.);
    let frosted = glass().on() && in_namios();
    el.opacity(if frosted { 0.5 + 0.5 * t } else { t }).shadow(material(depth))
}

pub fn materialize<E: Styled>(el: E, t: f32, depth: Depth) -> E {
    let t = t.clamp(0., 1.);
    let frosted = glass().on() && in_namios();
    let shadows = material(depth)
        .into_iter()
        .map(|mut s| {
            if !s.inset {
                s.color.a *= t;
                s.offset.y = s.offset.y * t;
                s.blur_radius = s.blur_radius * (0.6 + 0.4 * t);
            }
            s
        })
        .collect();
    el.opacity(if frosted { 0.5 + 0.5 * t } else { t }).shadow(shadows)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Edge {
    Top,
    Bottom,
}

#[allow(dead_code)]
pub const EDGE_FADE: f32 = 18.;

/// Fade where scrolled content goes under something floating at `edge`, only while something is
/// under there. Place it after the scroller, in a `.relative()` parent.
#[allow(dead_code)]
pub fn scroll_edge(scroller: &ScrollHandle, edge: Edge, fill: gpui::Rgba) -> Option<Div> {
    let (at, most) = (scroller.offset().y, scroller.max_offset().y);
    let under = match edge {
        Edge::Top => at < gpui::px(-0.5),
        Edge::Bottom => -at < most - gpui::px(0.5),
    };
    let clear = gpui::Rgba { a: 0., ..fill };
    let fade = div().absolute().left_0().right_0().h(px(EDGE_FADE));
    under.then(|| match edge {
        Edge::Top => fade.top_0().bg(gpui::linear_gradient(180., gpui::linear_color_stop(fill, 0.), gpui::linear_color_stop(clear, 1.))),
        Edge::Bottom => fade.bottom_0().bg(gpui::linear_gradient(0., gpui::linear_color_stop(fill, 0.), gpui::linear_color_stop(clear, 1.))),
    })
}

thread_local! {
    /// Each scroll indicator's last offset and when it last moved, by name.
    static SCROLLED: RefCell<HashMap<&'static str, (f32, std::time::Instant)>> = RefCell::new(HashMap::new());
}

/// How long an indicator stays after the scrolling stops, and how long it takes to fade.
const INDICATOR_STAYS: f32 = 0.8;
const INDICATOR_FADES: f32 = 0.3;

/// A Mac's overlay scroll indicator for `scroller`: a thin rounded bar at its right edge, its
/// length what's shown of all there is, there while it's being scrolled and fading out a moment
/// after; nothing when everything fits. Place it after the scroller, in a `.relative()` parent.
pub fn scroll_indicator(name: &'static str, scroller: &ScrollHandle, window: &mut gpui::Window) -> Option<Div> {
    let (at, most) = (-f32::from(scroller.offset().y), f32::from(scroller.max_offset().y));
    let seen = f32::from(scroller.bounds().size.height);
    if most < 1. || seen < 1. {
        return None;
    }
    let now = std::time::Instant::now();
    let since = SCROLLED.with(|s| {
        let mut s = s.borrow_mut();
        match s.get(name) {
            Some((was, when)) if (was - at).abs() < 0.5 => now.duration_since(*when).as_secs_f32(),
            // (Its first frame counts as still: an indicator flashing as a page opens is noise.)
            None => {
                s.insert(name, (at, now - std::time::Duration::from_secs(10)));
                f32::MAX
            }
            _ => {
                s.insert(name, (at, now));
                0.
            }
        }
    });
    let shown = if since < INDICATOR_STAYS { 1. } else { 1. - ((since - INDICATOR_STAYS) / INDICATOR_FADES).min(1.) };
    if shown <= 0. {
        return None;
    }
    window.request_animation_frame();
    let inset = 3.;
    let track = seen - inset * 2.;
    let long = (track * seen / (seen + most)).clamp(28., track);
    let top = inset + (track - long) * (at / most).clamp(0., 1.);
    Some(
        div()
            .absolute()
            .right(px(3.))
            .top(gpui::px(top))
            .w(px(6.))
            .h(gpui::px(long))
            .rounded_full()
            .bg(gpui::rgba(if color::DARK.load(Ordering::Relaxed) { 0xffffff73 } else { 0x00000059 }))
            .opacity(shown),
    )
}

fn shadow_of(near: u32, near_blur: f32, far: u32, far_down: f32, far_blur: f32) -> Vec<gpui::BoxShadow> {
    let one = |c: u32, down: f32, blur: f32| gpui::BoxShadow { color: gpui::rgba(c).into(), offset: gpui::point(gpui::px(0.), px(down)), blur_radius: px(blur), spread_radius: gpui::px(0.), inset: false };
    shadow_as(edge().1, vec![one(near, 1., near_blur), one(far, far_down, far_blur)])
}

/// Frosted glass (Settings > Appearance): per step, niri's blur (desktop/settings.rs), the tint
/// and saturation. Every step keeps text() at WCAG AA over anything behind (tests below).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(dead_code)]
pub enum Glass {
    Off,
    #[default]
    Subtle,
    Medium,
    Strong,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Pane {
    Bar,
    Panel,
    Controls,
    Sidebar,
    Scrim,
    Widget,
    QuietWidget,
}

#[allow(dead_code)]
impl Glass {
    pub const ALL: [Glass; 4] = [Glass::Off, Glass::Subtle, Glass::Medium, Glass::Strong];

    /// `glass`, or the older `blur` setting (off, wallpaper, everything); Subtle with neither.
    /// Always solid with Reduce transparency or high contrast.
    pub fn read(glass: Option<&str>, blur: Option<&str>, reduce: bool, high_contrast: bool) -> Glass {
        if reduce || high_contrast {
            return Glass::Off;
        }
        Glass::chosen(glass, blur)
    }

    pub fn chosen(glass: Option<&str>, blur: Option<&str>) -> Glass {
        match glass.and_then(Glass::of_word) {
            Some(g) => g,
            None => match blur {
                Some("off") => Glass::Off,
                Some("wallpaper") => Glass::Medium,
                Some("everything") => Glass::Strong,
                _ => Glass::Subtle,
            },
        }
    }

    pub fn of_word(word: &str) -> Option<Glass> {
        Glass::ALL.into_iter().find(|g| g.word() == word)
    }

    /// Apps' windows (`glass-in-apps`): solid unless it's on, then this step.
    pub fn in_apps(self, glass_in_apps: Option<bool>) -> Glass {
        if glass_in_apps == Some(true) { self } else { Glass::Off }
    }

    pub fn word(self) -> &'static str {
        match self {
            Glass::Off => "off",
            Glass::Subtle => "subtle",
            Glass::Medium => "medium",
            Glass::Strong => "strong",
        }
    }

    pub fn on(self) -> bool {
        self != Glass::Off
    }

    /// niri's blur: passes, offset (together the width) and saturation.
    pub fn blur(self) -> (u8, f32, f32) {
        match self {
            Glass::Off => (3, 3., 1.5),
            Glass::Subtle => (3, 4., 1.6),
            Glass::Medium => (4, 4.5, 1.8),
            Glass::Strong => (4, 6., 2.),
        }
    }

    /// Always over everything behind, as on a Mac: over the wallpaper alone, a window over dark
    /// windows looked solid.
    pub fn xray(self) -> bool {
        false
    }

    /// Tint alpha per pane. Light is thicker (milky, as on a Mac) so it stays light over dark
    /// windows: niri's blur lifts colour, not lightness.
    pub fn alpha(self, pane: Pane, dark: bool) -> u32 {
        let (light, darker) = match (self, pane) {
            (Glass::Off, Pane::Widget) => (0xf2, 0xec),
            (Glass::Off, Pane::QuietWidget) => (0xd8, 0xc8),
            (Glass::Off, Pane::Scrim) => (0xf2, 0xf2),
            (Glass::Off, _) => (0xff, 0xff),
            (Glass::Subtle, Pane::Bar) => (0xc8, 0xa8),
            (Glass::Subtle, Pane::Panel) => (0xd0, 0xb0),
            (Glass::Subtle, Pane::Controls) => (0xc0, 0xa8),
            (Glass::Subtle, Pane::Sidebar) => (0xd0, 0xb0),
            (Glass::Subtle, Pane::Scrim) => (0xb0, 0xa8),
            (Glass::Subtle, Pane::Widget) => (0xd0, 0xb0),
            (Glass::Subtle, Pane::QuietWidget) => (0xb0, 0x90),
            (Glass::Medium, Pane::Bar) => (0xb8, 0x98),
            (Glass::Medium, Pane::Panel) => (0xc0, 0xa0),
            (Glass::Medium, Pane::Controls) => (0xb0, 0x98),
            (Glass::Medium, Pane::Sidebar) => (0xc0, 0xa0),
            (Glass::Medium, Pane::Scrim) => (0xa0, 0x98),
            (Glass::Medium, Pane::Widget) => (0xc0, 0x98),
            (Glass::Medium, Pane::QuietWidget) => (0xa0, 0x78),
            (Glass::Strong, Pane::Bar) => (0xa8, 0x88),
            (Glass::Strong, Pane::Panel) => (0xb0, 0x90),
            (Glass::Strong, Pane::Controls) => (0xa0, 0x8c),
            (Glass::Strong, Pane::Sidebar) => (0xb0, 0x90),
            (Glass::Strong, Pane::Scrim) => (0x90, 0x88),
            (Glass::Strong, Pane::Widget) => (0xb0, 0x88),
            (Glass::Strong, Pane::QuietWidget) => (0x90, 0x60),
        };
        if dark { darker } else { light }
    }

    /// GTK apps' tint percentages: window, title bar (and unfocused), sidebar (and unfocused),
    /// Files' bars and sidebar. Thicker than ours because their quiet text is fainter (tests below).
    pub fn gtk(self, dark: bool) -> [u32; 7] {
        match (self, dark) {
            (Glass::Off, _) => [100; 7],
            (Glass::Subtle, false) => [86, 82, 78, 74, 70, 86, 76],
            (Glass::Subtle, true) => [74, 70, 66, 64, 60, 74, 64],
            (Glass::Medium, false) => [80, 76, 72, 66, 62, 80, 68],
            (Glass::Medium, true) => [66, 62, 58, 58, 54, 66, 58],
            (Glass::Strong, false) => [72, 68, 64, 58, 54, 72, 60],
            (Glass::Strong, true) => [58, 54, 50, 54, 50, 58, 54],
        }
    }

    pub fn terminal(self) -> Option<f32> {
        match self {
            Glass::Off => None,
            Glass::Subtle => Some(0.9),
            Glass::Medium => Some(0.82),
            Glass::Strong => Some(0.75),
        }
    }
}

/// Glass (Settings > Appearance): niri bends what's behind the desktop's surfaces at their
/// edges, with a lit rim (desktop/niri/23, docs/glass.md). Separate from Frosted glass's blur.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(dead_code)]
pub enum Lens {
    #[default]
    Off,
    Subtle,
    Medium,
    Strong,
}

#[allow(dead_code)]
impl Lens {
    pub const ALL: [Lens; 4] = [Lens::Off, Lens::Subtle, Lens::Medium, Lens::Strong];

    /// Off with Reduce transparency or high contrast.
    pub fn read(lens: Option<&str>, reduce: bool, high_contrast: bool) -> Lens {
        if reduce || high_contrast {
            return Lens::Off;
        }
        lens.and_then(Lens::of_word).unwrap_or_default()
    }

    pub fn of_word(word: &str) -> Option<Lens> {
        Lens::ALL.into_iter().find(|l| l.word() == word)
    }

    pub fn word(self) -> &'static str {
        match self {
            Lens::Off => "off",
            Lens::Subtle => "subtle",
            Lens::Medium => "medium",
            Lens::Strong => "strong",
        }
    }

    pub fn on(self) -> bool {
        self != Lens::Off
    }

    /// niri's `glass` strength, 0 to 1.
    pub fn strength(self) -> f32 {
        match self {
            Lens::Off => 0.,
            Lens::Subtle => 0.4,
            Lens::Medium => 0.7,
            Lens::Strong => 1.,
        }
    }

    /// Glass alone barely blurs, as a Mac's clear glass, so the bent edges show.
    pub fn blur(self) -> (u8, f32, f32) {
        (1, 1.0, 1.2)
    }

    /// The tint where there's nothing to read on it: the Dock, Control Center's ground between
    /// its modules. Clear as a Mac's glass, only a thin tint left so it's still a shelf; the
    /// stronger the glass, the clearer.
    pub fn clear(self, dark: bool) -> u32 {
        match (self, dark) {
            (Lens::Off, _) => 0xff,
            (Lens::Subtle, false) => 0x70,
            (Lens::Subtle, true) => 0x68,
            (Lens::Medium, false) => 0x58,
            (Lens::Medium, true) => 0x50,
            (Lens::Strong, false) => 0x40,
            (Lens::Strong, true) => 0x3c,
        }
    }

    /// The tint under words: as clear as they stay readable over anything behind (tests
    /// below). Light, well clearer than Frosted glass's same step; dark, words need about as
    /// much as Strong frost has.
    pub fn words(self, dark: bool) -> u32 {
        match (self, dark) {
            (Lens::Off, _) => 0xff,
            (Lens::Subtle, false) => 0xb0,
            (Lens::Subtle, true) => 0xa0,
            (Lens::Medium, false) => 0x9c,
            (Lens::Medium, true) => 0x94,
            (Lens::Strong, false) => 0x8c,
            (Lens::Strong, true) => 0x90,
        }
    }

    /// Tint per pane with Glass: what has words on it as thick as they need (`words`), never
    /// thicker than Frosted glass's same step has it; Control Center's ground (the modules'
    /// panels) as clear as the Dock (`clear`), its words on modules or on `scrim`. (An app's
    /// sidebar isn't the desktop's: frosted.)
    pub fn alpha(self, pane: Pane, dark: bool) -> u32 {
        let frost = self.material(Glass::Off).alpha(pane, dark);
        match pane {
            Pane::Controls => self.clear(dark),
            Pane::Sidebar => frost,
            _ => self.words(dark).min(frost),
        }
    }

    /// What's laid under words on the clear ground (`look::words_ground`): with it, the
    /// ground's as thick as `words` there.
    pub fn scrim(self, dark: bool) -> u32 {
        let (clear, words) = (f64::from(self.clear(dark)) / 255., f64::from(self.words(dark)) / 255.);
        if clear >= 1. {
            return 0;
        }
        (255. * (1. - (1. - words) / (1. - clear))).ceil().clamp(0., 255.) as u32
    }

    /// What a module brings under its words on the clear ground: light, its own white's
    /// enough; dark, its lift is faint, so the `scrim` (tests below).
    pub fn module_scrim(self, dark: bool) -> u32 {
        if dark { self.scrim(dark) } else { 0 }
    }

    /// The tint: Frosted glass's when on, otherwise the same step's (whose contrast is tested).
    pub fn material(self, frost: Glass) -> Glass {
        match (frost, self) {
            (frost, _) if frost.on() => frost,
            (_, Lens::Off) => Glass::Off,
            (_, Lens::Subtle) => Glass::Subtle,
            (_, Lens::Medium) => Glass::Medium,
            (_, Lens::Strong) => Glass::Strong,
        }
    }
}

/// Off until set, so what never reads the file (the installer) stays solid.
static GLASS: AtomicU8 = AtomicU8::new(0);

#[allow(dead_code)]
pub fn set_glass(glass: Glass) {
    GLASS.store(Glass::ALL.iter().position(|g| *g == glass).unwrap_or(0) as u8, Ordering::Relaxed);
}

#[allow(dead_code)]
pub fn glass() -> Glass {
    Glass::ALL.get(GLASS.load(Ordering::Relaxed) as usize).copied().unwrap_or(Glass::Off)
}

/// Only in namiOS's desktop, where niri blurs behind us (desktop/settings.rs).
#[allow(dead_code)]
pub fn vibrant() -> bool {
    glass().on() && in_namios()
}

fn in_namios() -> bool {
    static IN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IN.get_or_init(|| std::env::var_os("NIRI_SOCKET").is_some() && on_namios())
}

/// Preview the window as on another distribution: NAMI_GUI_AS=other-linux or `--as-other-linux`.
/// namiOS-only pages and look are hidden; namiOS-only actions (making a USB drive) say it's a preview.
#[allow(dead_code)]
pub fn as_other_linux() -> bool {
    static AS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AS.get_or_init(|| as_other_linux_said(std::env::var("NAMI_GUI_AS").ok().as_deref(), std::env::args().any(|a| a == "--as-other-linux")))
}

fn as_other_linux_said(env: Option<&str>, flag: bool) -> bool {
    flag || env.is_some_and(|v| matches!(v.trim(), "other-linux" | "other"))
}

#[allow(dead_code)]
pub fn on_namios() -> bool {
    !as_other_linux() && std::path::Path::new("/etc/namios").exists()
}

#[allow(dead_code)]
pub fn frosted(base: u32, pane: Pane) -> gpui::Rgba {
    let dark = color::DARK.load(Ordering::Relaxed);
    // (With Glass, the desktop's own panes are clear glass; an app's sidebar stays frosted.)
    if let Some(lens) = desktop_lens().filter(|_| pane != Pane::Sidebar) {
        return gpui::rgba((base << 8) | lens.alpha(pane, dark));
    }
    let glass = if in_namios() { glass() } else { Glass::Off };
    gpui::rgba((base << 8) | glass.alpha(pane, dark))
}

/// Glass, when it's on in namiOS's desktop (only the desktop sets it: apps' windows aren't
/// bent).
#[allow(dead_code)]
pub fn desktop_lens() -> Option<Lens> {
    let lens = lens();
    (lens.on() && in_namios()).then_some(lens)
}

/// Under words on clear glass (Control Center's ground between its modules): its colour,
/// thickening the ground to `Lens::words` there. None without Glass: the ground's enough.
#[allow(dead_code)]
pub fn words_ground() -> Option<gpui::Rgba> {
    let lens = desktop_lens()?;
    Some(gpui::rgba((color::controls_ground() << 8) | lens.scrim(color::DARK.load(Ordering::Relaxed))))
}

/// The line round a desktop surface: a panel's, or with Glass none drawn, only a faint light
/// rim where the glass catches the light (niri lights the bent edge itself), as the Dock's. In a
/// design with neither lines nor shadows too: over a window of its own color nothing else says
/// where the surface ends.
#[allow(dead_code)]
pub fn glass_line() -> gpui::Rgba {
    match edge() {
        (Line::None, Shadow::None) => glass_rim(),
        (line, _) => line_as(line, glass_rim()),
    }
}

/// The line glass itself has, whatever the design.
#[allow(dead_code)]
pub fn glass_rim() -> gpui::Rgba {
    if desktop_lens().is_none() {
        return rgb(color::line());
    }
    gpui::rgba(if color::DARK.load(Ordering::Relaxed) { 0xffffff24 } else { 0xffffff70 })
}

#[allow(dead_code)]
pub fn sidebar_fill(vibrant: bool) -> gpui::Rgba {
    if vibrant { color::sidebar_glass() } else { rgb(color::ground()) }
}

/// Round-cornered rectangle as strips, for a surface's input region: niri blurs only where a
/// surface takes the pointer (desktop/niri/03), so this keeps the blur round. `bounds` are scaled.
#[allow(dead_code)]
pub fn rounded_region(bounds: gpui::Bounds<Pixels>, radius: f32) -> Vec<gpui::Bounds<Pixels>> {
    use gpui::{point, px, size, Bounds};
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let r = (radius * scale()).min(w / 2.).min(h / 2.);
    let mut strips = vec![Bounds::new(point(px(x), px(y + r)), size(px(w), px((h - 2. * r).max(0.))))];
    for row in 0..r.ceil() as i32 {
        let across = r - row as f32 - 0.5;
        let inset = r - (r * r - across * across).max(0.).sqrt();
        let width = px((w - 2. * inset).max(0.));
        strips.push(Bounds::new(point(px(x + inset), px(y + row as f32)), size(width, px(1.))));
        strips.push(Bounds::new(point(px(x + inset), px(y + h - row as f32 - 1.)), size(width, px(1.))));
    }
    strips
}

#[allow(dead_code)]
pub fn card() -> Div {
    div().rounded(crate::look::round(shape::CARD)).bg(rgb(color::panel())).border_1().border_color(line_or(rgb(color::card_line()))).shadow(soft_shadow())
}

#[allow(dead_code)]
pub fn side_row(id: impl Into<ElementId>, picked: bool) -> Stateful<Div> {
    let row = div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(crate::look::round(shape::ROW))
        .text_size(px(text::BODY));
    if picked && color::high_contrast() {
        row.bg(rgb(color::accent_fill())).text_color(rgb(color::on_accent())).font_weight(FontWeight::MEDIUM).press()
    } else if picked {
        row.bg(color::side_picked(true)).text_color(rgb(color::text())).font_weight(FontWeight::MEDIUM).press()
    } else {
        row.hover(|s| s.bg(color::hover_pill())).press_row()
    }
}

#[allow(dead_code)]
pub fn side_icon(picked: bool, on: bool) -> u32 {
    if !on { color::faint() } else if picked && color::high_contrast() { color::on_accent() } else if picked { color::text() } else { color::side_muted() }
}

/// Sentence case: "THIS COMPUTER" becomes "This computer".
#[allow(dead_code)]
pub fn side_heading(title: &str) -> Div {
    // Without words: the space between two groups, as a Mac's sidebar has it.
    if title.is_empty() {
        return div().flex_none().h(px(14.));
    }
    let low = title.to_lowercase();
    let said = match low.char_indices().nth(1) {
        Some((at, _)) => low[..at].to_uppercase() + &low[at..],
        None => low.to_uppercase(),
    };
    div().flex_none().px(px(10.)).pt(px(14.)).pb(px(4.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::side_muted())).child(said)
}

#[allow(dead_code)]
pub fn group_heading(title: &str) -> Div {
    div().px(px(if kit().lists == Lists::Plain { 2. } else { shape::MODULE_INSET })).text_size(px(text::CALLOUT)).font_family(headings()).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::grouped_muted())).child(title.to_string())
}

#[allow(dead_code)]
pub fn footnote(said: impl Into<SharedString>) -> Div {
    div().px(px(if kit().lists == Lists::Plain { 2. } else { shape::MODULE_INSET })).text_size(px(text::META)).line_height(gpui::relative(text::leading(text::META))).text_color(rgb(color::grouped_muted())).child(said.into())
}

#[allow(dead_code)]
pub fn search_pill(glass: impl IntoElement, field: impl IntoElement, shortcut: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .w_full()
        .h(px(shape::PUSH))
        .pl(px(8.))
        .pr(px(8.))
        .rounded(crate::look::round(shape::ROW))
        .bg(color::steadied(color::push()))
        .child(glass)
        .child(div().flex_1().min_w_0().child(field))
        .child(div().flex_none().text_size(px(text::CAPTION)).text_color(rgb(color::side_muted())).child(shortcut.to_string()))
}

/// How many of four bars a Wi-Fi signal (0 to 100) is.
#[allow(dead_code)]
pub fn bars(strength: u32) -> u32 {
    match strength {
        0..=30 => 1,
        31..=50 => 2,
        51..=75 => 3,
        _ => 4,
    }
}

/// A network's signal as four bars, as a Mac shows it (Control Center's, Settings').
#[allow(dead_code)]
pub fn signal_bars(strength: u32) -> Div {
    let lit = bars(strength);
    div().flex().flex_none().items_end().gap(px(2.)).h(px(12.)).children((1..=4).map(|i| {
        div().w(px(3.)).h(px(3. * i as f32)).rounded(crate::look::round(1.)).bg(rgb(if i <= lit { color::text() } else { color::faint() })).when(i > lit, |d| d.opacity(0.5))
    }))
}

#[allow(dead_code)]
pub fn tab(id: impl Into<ElementId>, label: impl Into<SharedString>, picked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(ends(30.))
        .text_size(px(text::CALLOUT))
        .cursor_pointer()
        .text_color(rgb(if picked { color::text() } else { color::muted() }))
        .when(picked, |d| d.bg(rgb(color::soft())).font_weight(FontWeight::MEDIUM))
        .when(!picked, |d| d.hover(|s| s.text_color(rgb(color::text()))))
        .press_row()
        .child(label.into())
}

#[allow(dead_code)]
pub fn windows_float() -> bool {
    windows_mode() == "floating"
}

/// Whether our window floats, as niri last said: 0 unknown, 1 no, 2 yes.
static FLOATING: AtomicU8 = AtomicU8::new(0);

/// Until niri says, assume floating: namios-shell opens Settings and System Monitor floating,
/// and other desktops float windows (so all three buttons show).
#[allow(dead_code)]
pub fn window_floats() -> bool {
    FLOATING.load(Ordering::Relaxed) != 1
}

/// Tracks whether our `app_id` window floats from niri's `Windows` answer; returns whether it changed.
#[allow(dead_code)]
pub fn follow_floating(windows: &serde_json::Value, app_id: &str) -> bool {
    let me = std::process::id() as u64;
    let Some(window) = windows.as_array().into_iter().flatten().find(|w| w["pid"].as_u64() == Some(me) && w["app_id"] == app_id) else { return false };
    let now = if window["is_floating"] == true { 2 } else { 1 };
    FLOATING.swap(now, Ordering::Relaxed) != now
}

/// "scrolling" (the default), "tiling" or "floating". The file includes Tiling's or Floating's;
/// Scrolling has none.
#[allow(dead_code)]
pub fn windows_mode() -> &'static str {
    let Some(home) = std::env::var_os("HOME") else { return "scrolling" };
    windows_mode_of(std::fs::read_to_string(std::path::Path::new(&home).join(".local/state/nami/windows.kdl")).ok().as_deref())
}

#[allow(dead_code)]
fn windows_mode_of(file: Option<&str>) -> &'static str {
    match file {
        None => "scrolling",
        Some(file) if file.contains("windows-tiling") => "tiling",
        Some(_) => "floating",
    }
}

/// Settings and Control Center offer these.
#[allow(dead_code)]
pub const WINDOWS_MODES: [(&str, &str, &str); 3] = [("scrolling", "Scrolling", "windows-scrolling"), ("tiling", "Tiling", "windows-tiling"), ("floating", "Floating", "windows-floating")];

#[allow(dead_code)]
pub fn windows_switch() -> Option<String> {
    if as_other_linux() {
        return None;
    }
    if let Ok(other) = std::env::var("NAMI_WINDOWS") {
        return Some(other).filter(|f| std::path::Path::new(f).is_file());
    }
    // (A computer can have another compositor's desktop beside namiOS's: it moves niri's windows.)
    let niri = std::env::var("XDG_CURRENT_DESKTOP").map_or(true, |d| d.is_empty() || d.split(':').any(|d| d.eq_ignore_ascii_case("niri")));
    Some("/etc/namios/windows".to_string()).filter(|f| niri && std::path::Path::new(f).is_file())
}

/// Runs namiOS's switch, as the keyboard shortcut does; the error text if it failed. It blocks
/// until the windows have moved, so don't call it from a window that must keep drawing.
#[allow(dead_code)]
pub fn switch_windows(script: &str, mode: &str) -> Result<(), String> {
    match std::process::Command::new(script).arg(mode).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(e) => Err(format!("{script}: {e}")),
    }
}

/// A window button's mark, shown while `group` is hovered. It covers the whole 14px circle
/// (icons::WINDOW_MARKS) so it sits on the circle's pixels.
fn mark(id: &'static str, group: &'static str, colour: u32) -> gpui::Svg {
    gpui::svg()
        .path(format!("icons/{id}.svg"))
        .absolute()
        .top_0()
        .left_0()
        .size(px(14.))
        .text_color(gpui::rgba(0))
        .group_hover(group, move |s| s.text_color(rgb(colour)))
}

#[allow(dead_code)]
pub fn window_buttons(zoomed: bool, active: bool) -> Div {
    use crate::tip::Tip;
    const GROUP: &str = "window-buttons";
    let rest_bg = if active { 0x64708a8c } else { 0x64708a40 };
    let circle = |id: &'static str, hover: u32| {
        let light_mark = hover == 0x45577a;
        div()
            .id(id)
            .group(id)
            .size(px(14.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(gpui::rgba(rest_bg))
            .group_hover(GROUP, |s| s.bg(rgb(0x9aa3b5)))
            .hover(move |s| s.bg(rgb(hover)))
            .active(|s| s.bg(rgb(0x2a3650)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // An element answers to one group: a dark mark shown with the group's hover, and for minimize
            // and zoom a light one over it on their own.
            .relative()
            .child(mark(id, GROUP, 0x1d2330))
            .when(light_mark, |d| d.child(mark(id, id, 0xf4f5f8)))
    };
    let floats = window_floats() || zoomed;
    // A lone plain circle would look like something's missing: close shows its mark at rest.
    let rest = (!floats).then(|| {
        let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
        gpui::svg()
            .path("icons/window-close.svg")
            .absolute()
            .top_0()
            .left_0()
            .size(px(14.))
            .text_color(gpui::rgba(if dark { 0xe6e9efd0 } else { 0x1d2330c0 }))
            .group_hover(GROUP, |s| s.text_color(gpui::rgba(0)))
    });
    div()
        .group(GROUP)
        .flex()
        .flex_none()
        .gap(px(6.))
        .child(circle("window-close", 0x45577a).children(rest).tip("Close").on_click(|_, window, _| window.remove_window()))
        .when(floats, |d| {
            d.child(circle("window-minimize", 0x45577a).tip("Minimize").on_click(|_, window, _| window.minimize_window()))
                .child(circle("window-zoom", 0x45577a).tip(if zoomed { "Restore" } else { "Zoom" }).on_click(|_, window, _| window.zoom_window()))
        })
}

/// Whether we draw our own frame: everywhere but niri, which frames us, and macOS, which draws
/// its own buttons (`MAC_BUTTONS`).
#[allow(dead_code)]
pub fn own_frame() -> bool {
    !MAC && std::env::var_os("NIRI_SOCKET").is_none()
}

/// nami on a Mac: macOS's menu bar, window buttons and keys (mac.rs), Mac features only (docs/macos.md).
#[allow(dead_code)]
pub const MAC: bool = cfg!(target_os = "macos");

/// Where macOS draws its window buttons, from the top left: on the sidebar's first row.
#[allow(dead_code)]
pub const MAC_BUTTONS: (f32, f32) = (16., 16.);

/// On a Mac, empty room where macOS draws its buttons (`MAC_BUTTONS`).
#[allow(dead_code)]
pub fn window_controls(zoomed: bool, active: bool) -> Div {
    if MAC {
        // Three 14px buttons, 6 apart, and a little room after.
        return div().flex_none().w(px(58.)).h(px(14.));
    }
    window_buttons(zoomed, active)
}

#[allow(dead_code)]
pub fn decorations() -> Option<gpui::WindowDecorations> {
    own_frame().then_some(gpui::WindowDecorations::Client)
}

/// niri's rules and nami.desktop know the window by its app id.
#[allow(dead_code)]
pub fn app_id() -> &'static str {
    if own_frame() { "nami" } else { "nami-gui" }
}

/// As round as niri rounds namiOS's windows (namios-shell: 12).
pub const FRAME_ROUND: f32 = 12.;
/// The room around a framed window for its shadow, and to take hold of its edges.
pub const FRAME_INSET: f32 = 26.;

thread_local! {
    /// Corner radius of the window drawn now (0 when square), for what's drawn at its edges.
    static ROUND: std::cell::Cell<f32> = const { std::cell::Cell::new(0.) };
    /// Pressed on the move area but not moved yet, so a double-click can zoom instead.
    static MOVE_FROM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Nothing clips content to a framed window's shape, so what touches its corners rounds itself by this.
#[allow(dead_code)]
pub fn frame_round() -> Pixels {
    gpui::px(ROUND.with(|r| r.get()))
}

/// Title-bar behaviour: drag moves, double-click zooms. The move starts only once the pointer
/// moves, so a double-click's second click is still heard.
#[allow(dead_code)]
pub fn moves_window<E: InteractiveElement>(e: E) -> E {
    e.touch_drags().on_mouse_down(gpui::MouseButton::Left, |ev, window, _| {
        if ev.click_count == 2 {
            MOVE_FROM.with(|m| m.set(false));
            // On a Mac, follow the system setting: zoom, minimize, or nothing.
            if MAC { window.titlebar_double_click() } else { window.zoom_window() }
        } else {
            MOVE_FROM.with(|m| m.set(true));
        }
    })
    .on_mouse_move(|ev, window, _| {
        if ev.pressed_button == Some(gpui::MouseButton::Left) && MOVE_FROM.with(|m| m.replace(false)) {
            window.start_window_move();
        }
    })
    .on_mouse_up(gpui::MouseButton::Left, |_, _, _| MOVE_FROM.with(|m| m.set(false)))
}

fn resize_edge(at: gpui::Point<Pixels>, inset: Pixels, size: gpui::Size<Pixels>, tiling: gpui::Tiling) -> Option<gpui::ResizeEdge> {
    use gpui::ResizeEdge::*;
    // (Corners take a little more room, as a desktop's frame gives them.)
    let corner = inset + gpui::px(10.);
    let (left, right) = (!tiling.left && at.x < inset, !tiling.right && at.x > size.width - inset);
    let (top, bottom) = (!tiling.top && at.y < inset, !tiling.bottom && at.y > size.height - inset);
    let (near_left, near_right) = (at.x < corner, at.x > size.width - corner);
    let (near_top, near_bottom) = (at.y < corner, at.y > size.height - corner);
    Some(match () {
        _ if (top && near_left) || (left && near_top) => TopLeft,
        _ if (top && near_right) || (right && near_top) => TopRight,
        _ if (bottom && near_left) || (left && near_bottom) => BottomLeft,
        _ if (bottom && near_right) || (right && near_bottom) => BottomRight,
        _ if top => Top,
        _ if bottom => Bottom,
        _ if left => Left,
        _ if right => Right,
        _ => return None,
    })
}

/// A self-framed window (`own_frame`): rounded, shadowed, hairline, with room round it to grab
/// the edges; square without the room when tiled or zoomed. Sets `frame_round` before drawing `content`.
#[allow(dead_code)]
pub fn frame(window: &mut gpui::Window, content: impl FnOnce(&mut gpui::Window) -> gpui::AnyElement) -> gpui::AnyElement {
    let gpui::Decorations::Client { tiling } = window.window_decorations() else {
        ROUND.with(|r| r.set(0.));
        return content(window);
    };
    let zoomed = window.is_maximized() || window.is_fullscreen();
    let alone = !tiling.is_tiled() && !zoomed;
    let inset = if zoomed { gpui::px(0.) } else { gpui::px(FRAME_INSET) };
    window.set_client_inset(inset);
    let round = if alone { FRAME_ROUND } else { 0. };
    ROUND.with(|r| r.set(round));
    let content = content(window);
    let r = gpui::px(round);
    let active = window.is_window_active();
    let dark = color::DARK.load(Ordering::Relaxed);
    // Like niri's shadow for namiOS windows; the hairline keeps the edge visible on a dark desktop.
    let shadow = gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., match (active, dark) {
            (true, false) => 0.30,
            (false, false) => 0.16,
            (true, true) => 0.55,
            (false, true) => 0.35,
        }),
        offset: gpui::point(gpui::px(0.), gpui::px(6.)),
        blur_radius: gpui::px(22.),
        spread_radius: gpui::px(0.),
        inset: false,
    };
    let edge = if dark { gpui::rgba(0xffffff1f) } else { gpui::rgba(0x0000002e) };
    let side = |tiled: bool| if tiled || zoomed { gpui::px(0.) } else { inset };
    div()
        .id("window-frame")
        .size_full()
        .pt(side(tiling.top))
        .pb(side(tiling.bottom))
        .pl(side(tiling.left))
        .pr(side(tiling.right))
        .child(
            canvas(
                |_, window, _| {
                    let size = window.window_bounds().get_bounds().size;
                    window.insert_hitbox(gpui::Bounds::new(gpui::point(gpui::px(0.), gpui::px(0.)), size), gpui::HitboxBehavior::Normal)
                },
                move |_, hitbox, window, _| {
                    let size = window.window_bounds().get_bounds().size;
                    let Some(edge) = resize_edge(window.mouse_position(), inset, size, tiling) else { return };
                    use gpui::ResizeEdge::*;
                    window.set_cursor_style(
                        match edge {
                            Top | Bottom => gpui::CursorStyle::ResizeUpDown,
                            Left | Right => gpui::CursorStyle::ResizeLeftRight,
                            TopLeft | BottomRight => gpui::CursorStyle::ResizeUpLeftDownRight,
                            TopRight | BottomLeft => gpui::CursorStyle::ResizeUpRightDownLeft,
                        },
                        &hitbox,
                    );
                },
            )
            .size_full()
            .absolute(),
        )
        .on_mouse_move(|_, window, _| window.refresh())
        .on_mouse_down(gpui::MouseButton::Left, move |e, window, _| {
            let size = window.window_bounds().get_bounds().size;
            if let Some(edge) = resize_edge(e.position, inset, size, tiling) {
                window.start_window_resize(edge);
            }
        })
        .child(
            div()
                .size_full()
                .rounded(r)
                .when(alone, |d| d.shadow(vec![shadow]))
                .child(div().size_full().rounded(r).overflow_hidden().child(content))
                // Over the content, so a page's own ground doesn't hide it.
                .when(!zoomed, |d| d.child(div().absolute().inset_0().rounded(r).border_1().border_color(edge))),
        )
        .into_any_element()
}

pub fn button(id: &'static str, label: impl Into<SharedString>, primary: bool, enabled: bool) -> Stateful<Div> {
    let b = div()
        .id(id)
        .px(px(16.))
        .h(px(shape::BUTTON))
        .flex()
        .items_center()
        .rounded(crate::look::round(shape::CONTROL))
        .text_size(px(text::BODY))
        .font_weight(FontWeight::MEDIUM)
        .child(label.into());
    let b = if primary {
        b.bg(rgb(color::default_fill())).text_color(rgb(color::on_default()))
    } else {
        b.border_1().border_color(rgb(color::line())).bg(rgb(color::panel())).text_color(rgb(color::text()))
    };
    if enabled { b.cursor_pointer().hover(|s| s.opacity(0.85)).press() } else { b.opacity(0.4) }
}

#[allow(dead_code)]
pub fn destructive_button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(16.))
        .h(px(shape::BUTTON))
        .flex()
        .items_center()
        .rounded(crate::look::round(shape::CONTROL))
        .text_size(px(text::BODY))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(color::bad()))
        .text_color(rgb(color::on_bad()))
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .press()
        .child(label.into())
}

#[allow(dead_code)]
pub fn choice(id: impl Into<gpui::ElementId>, title: impl Into<SharedString>, about: impl Into<SharedString>, picked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .gap(px(12.))
        .items_start()
        .p(px(12.))
        .rounded(crate::look::round(crate::look::shape::CONTROL))
        .border_1()
        .border_color(rgb(if picked { color::text() } else { color::line() }))
        .bg(if picked { rgb(color::soft()) } else { rgb(color::panel()) })
        .cursor_pointer()
        .hover(|s| s.bg(rgb(color::soft())))
        .press_row()
        .child(
            div()
                .mt(px(2.))
                .size(px(16.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(rgb(if picked { color::text() } else { color::faint() }))
                .flex()
                .items_center()
                .justify_center()
                .when(picked, |d| d.child(div().size(px(8.)).rounded_full().bg(rgb(color::text())))),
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

pub fn heading(title: &str, line: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().type_size(text::TITLE).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
        .child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(line.to_string()))
}

pub fn pill(id: ElementId, text: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(12.))
        .h(px(30.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(ends(30.))
        .border_1()
        .border_color(rgb(if on { color::fill() } else { color::line() }))
        .bg(if on { rgb(color::fill()) } else { rgb(color::panel()) })
        .text_color(if on { rgb(color::on_text()) } else { rgb(color::text()) })
        .text_size(px(text::CALLOUT))
        .cursor_pointer()
        .press()
        .child(text.into())
}


#[allow(dead_code)]
pub fn tick(id: ElementId, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(20.))
        .flex_none()
        .rounded(crate::look::round(crate::look::shape::SMALL))
        .border_1()
        .border_color(rgb(if on { color::accent_fill() } else { color::faint() }))
        .bg(if on { rgb(color::accent_fill()) } else { rgb(color::panel()) })
        .text_color(rgb(color::on_accent()))
        .text_size(px(text::CALLOUT))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .press()
        .child(if on { "✓" } else { "" })
}

thread_local! {
    static PLACES: RefCell<std::collections::BTreeMap<&'static str, [i32; 5]>> = RefCell::new(Default::default());
}

/// Where a control is drawn, for tests/vm-quick.sh to press it by name rather than by position:
/// `$XDG_RUNTIME_DIR/<program>-places`, a line each, `<name> <x> <y> <w> <h> <window height>`,
/// the middle in points from the window's corner. Put it as a child of a `relative` control.
#[allow(dead_code)]
pub fn placed(name: &'static str) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let at = [bounds.center().x, bounds.center().y, bounds.size.width, bounds.size.height, window.viewport_size().height].map(|n| f32::from(n).round() as i32);
            PLACES.with(|p| {
                let mut p = p.borrow_mut();
                if p.insert(name, at) == Some(at) {
                    return;
                }
                let text: String = p.iter().map(|(n, [x, y, w, h, tall])| format!("{n} {x} {y} {w} {h} {tall}\n")).collect();
                let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
                let program = std::env::current_exe().ok().and_then(|e| e.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{program}-places")), text);
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text is in one of `text`'s sizes: a number is only for what isn't words (an emoji, a key's
    /// letter, a sample of a font), listed here.
    #[test]
    fn text_has_the_sizes_there_are() {
        const NOT_WORDS: [(&str, usize); 6] = [("emoji.rs", 1), ("keys.rs", 1), ("accents.rs", 2), ("welcome.rs", 1), ("studio.rs", 1), ("explore.rs", 1)];
        fn files(at: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() { files(&p, out) } else if p.extension().is_some_and(|x| x == "rs") { out.push(p) }
            }
        }
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut all = Vec::new();
        files(&here.join("src"), &mut all);
        let number = ["text_size(px(", ""].concat();
        for f in all {
            let n = std::fs::read_to_string(&f).unwrap().split(&number).skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()) && !rest[..rest.find(')').unwrap_or(0)].contains('*')).count();
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            let most = NOT_WORDS.iter().find(|(f, _)| *f == name).map_or(0, |(_, n)| *n);
            assert!(n <= most, "{}: {n} sizes of its own: use look::text's", f.display());
        }
    }

    #[test]
    fn as_other_linux_only_when_asked() {
        assert!(as_other_linux_said(Some("other-linux"), false));
        assert!(as_other_linux_said(Some(" other "), false));
        assert!(as_other_linux_said(None, true));
        assert!(!as_other_linux_said(None, false));
        assert!(!as_other_linux_said(Some(""), false));
        assert!(!as_other_linux_said(Some("namios"), false));
    }

    #[test]
    fn the_windows_way_as_its_file_keeps_it() {
        // No file: Scrolling; Tiling's file includes its own; anything else is Floating.
        assert_eq!(windows_mode_of(None), "scrolling");
        assert_eq!(windows_mode_of(Some("include \"/etc/namios/windows-tiling.kdl\"\n")), "tiling");
        assert_eq!(windows_mode_of(Some("include \"/etc/namios/windows-floating.kdl\"\n")), "floating");
        let words: Vec<_> = WINDOWS_MODES.iter().map(|(w, _, _)| *w).collect();
        assert_eq!(words, ["scrolling", "tiling", "floating"]);
    }

    /// WCAG's contrast ratio of a colour and one as floats.
    fn ratio(a: u32, b: [f64; 3]) -> f64 {
        let channel = |v: f64| {
            let v = v / 255.;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let lum = |c: [f64; 3]| 0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2]);
        let a = lum([f64::from(a >> 16), f64::from((a >> 8) & 255), f64::from(a & 255)]);
        let b = lum(b);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn over(colour: u32, alpha: u32, behind: f64) -> [f64; 3] {
        let a = f64::from(alpha) / 255.;
        [colour >> 16, (colour >> 8) & 255, colour & 255].map(|c| f64::from(c) * a + behind * (1. - a))
    }

    /// Every tint words can be on: each Frosted glass step, and each Glass step's (where words
    /// are on Control Center's clear ground, that ground with the scrim under them).
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Tint {
        Frost(Glass),
        Lens(Lens),
    }

    impl Tint {
        fn all() -> Vec<Tint> {
            Glass::ALL.into_iter().map(Tint::Frost).chain(Lens::ALL.into_iter().filter(|l| l.on()).map(Tint::Lens)).collect()
        }

        fn alpha(self, pane: Pane, dark: bool) -> u32 {
            match self {
                Tint::Frost(glass) => glass.alpha(pane, dark),
                Tint::Lens(lens) if pane == Pane::Controls => under_words(lens, dark),
                Tint::Lens(lens) => lens.alpha(pane, dark),
            }
        }

        /// As see-through as it says: quiet words needn't read on it over mid grey.
        fn strong(self) -> bool {
            matches!(self, Tint::Frost(Glass::Strong) | Tint::Lens(Lens::Strong))
        }
    }

    /// The clear ground with the scrim laid on it, as one alpha (rounded down: never thicker
    /// than it is).
    fn under_words(lens: Lens, dark: bool) -> u32 {
        let (clear, scrim) = (lens.alpha(Pane::Controls, dark), lens.scrim(dark));
        255 - ((255 - clear) * (255 - scrim)).div_ceil(255)
    }

    #[test]
    fn glass_is_clear_where_nothing_is_read_and_reads_where_words_are() {
        for dark in [false, true] {
            for lens in Lens::ALL.into_iter().filter(|l| l.on()) {
                let glass = lens.material(Glass::Off);
                // Clearer than Frosted glass's same step everywhere; the ground between the
                // modules as clear as the Dock.
                for pane in [Pane::Bar, Pane::Panel, Pane::Controls, Pane::Widget, Pane::QuietWidget, Pane::Scrim] {
                    assert!(lens.alpha(pane, dark) <= glass.alpha(pane, dark), "{lens:?} {pane:?} dark={dark}");
                }
                assert!(lens.alpha(Pane::Controls, dark) + 0x30 <= glass.alpha(Pane::Controls, dark), "{lens:?} dark={dark}");
                assert!(dark || lens.alpha(Pane::Panel, dark) + 0x20 <= glass.alpha(Pane::Panel, dark), "{lens:?}");
                assert_eq!(lens.alpha(Pane::Controls, dark), lens.clear(dark));
                assert_eq!(lens.alpha(Pane::Sidebar, dark), glass.alpha(Pane::Sidebar, dark));
                assert!(lens.clear(dark) < lens.words(dark));
                // The scrim makes the clear ground at least as thick as words need.
                assert!(under_words(lens, dark) >= lens.words(dark), "{lens:?} dark={dark}");
            }
            assert!(Lens::ALL.windows(2).all(|w| w[0].clear(dark) > w[1].clear(dark) && w[0].words(dark) >= w[1].words(dark)));
        }
        // A module on the clear ground: its words read over anything, quiet ones over mid grey.
        for (dark, ground, text, muted, lift) in [(false, 0xe6e8ec, 0x18181b, 0x52525b, 0xb8), (true, 0x161920, 0xf2f3f6, 0xbcc2ce, 0x10)] {
            for lens in Lens::ALL.into_iter().filter(|l| l.on()) {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    let clear = over(ground, lens.clear(dark), behind);
                    let a = f64::from(lens.module_scrim(dark)) / 255.;
                    let c = [ground >> 16, (ground >> 8) & 255, ground & 255].map(f64::from);
                    let scrimmed = [0, 1, 2].map(|i| c[i] * a + clear[i] * (1. - a));
                    let l = f64::from(lift) / 255.;
                    let module = scrimmed.map(|v| 255. * l + v * (1. - l));
                    let r = ratio(text, module);
                    assert!(r >= least, "{lens:?} module dark={dark} over {behind}: {r:.2}");
                    if behind == 128. {
                        assert!(ratio(muted, module) >= 3., "{lens:?} module muted dark={dark}");
                    }
                }
            }
        }
    }

    #[test]
    fn frosted_text_reads_over_anything() {
        for (dark, panel, ground, text, muted, side_muted) in [(false, 0xffffff, 0xfafafa, 0x18181b, 0x66666f, 0x52525b), (true, 0x191d26, 0x13161d, 0xf2f3f6, 0x9aa2b2, 0xb4bac7)] {
            for glass in Tint::all() {
                // Blurred backgrounds are rarely pure black or white: 4.5:1 over greys, 3:1 over black or white.
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    for pane in [Pane::Bar, Pane::Panel, Pane::Scrim, Pane::Widget] {
                        let r = ratio(text, over(panel, glass.alpha(pane, dark), behind));
                        assert!(r >= least, "{glass:?} {pane:?} dark={dark} over {behind}: {r:.1}");
                    }
                    let side = over(ground, glass.alpha(Pane::Sidebar, dark), behind);
                    assert!(ratio(text, side) >= least, "{glass:?} sidebar dark={dark} over {behind}");
                }
                // Quiet words over mid grey, except on Strong (as see-through as it says).
                if !glass.strong() {
                    let r = ratio(muted, over(panel, glass.alpha(Pane::Panel, dark), 128.));
                    assert!(r >= 3., "{glass:?} muted dark={dark}: {r:.1}");
                    assert!(ratio(side_muted, over(ground, glass.alpha(Pane::Sidebar, dark), 128.)) >= 3., "{glass:?} sidebar muted dark={dark}");
                }
            }
        }
    }

    #[test]
    fn placeholders_read_wherever_a_field_is() {
        let lay = |under: [f64; 3], colour: u32, alpha: u32| {
            let a = f64::from(alpha) / 255.;
            let c = [colour >> 16, (colour >> 8) & 255, colour & 255].map(f64::from);
            [0, 1, 2].map(|i| c[i] * a + under[i] * (1. - a))
        };
        // light, dark: ground, panel, text, placeholder, side_muted, search_ground (colour, alpha).
        for (dark, ground, panel, text, holder, quiet, base, base_alpha) in [(false, 0xfafafa, 0xffffff, 0x18181b, 0x45454d, 0x52525b, 0xffffff, 0x60), (true, 0x13161d, 0x191d26, 0xf2f3f6, 0xc8cdd8, 0xb4bac7, 0x13161d, 0x80)] {
            // On a window's own ground: a boxed field (the panel's white), an inset one (push()
            // over a card over the ground).
            let card = lay([ground >> 16, (ground >> 8) & 255, ground & 255].map(f64::from), 0xffffff, if dark { 0x10 } else { 0xb8 });
            for under in [[panel >> 16, (panel >> 8) & 255, panel & 255].map(f64::from), lay(card, text, 0x14)] {
                assert!(ratio(holder, under) >= 4.5, "on a window dark={dark}: {:.2}", ratio(holder, under));
            }
            // On glass, in a field's fill (push(), a well, round_off()) steadied: the sidebar's,
            // the desktop's panes. 4.5:1 over greys, 3:1 over black or white, every step.
            for glass in Tint::all() {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    let grounds = [(ground, Pane::Sidebar), (panel, Pane::Bar), (panel, Pane::Panel), (panel, Pane::Controls), (panel, Pane::Widget)];
                    for (colour, pane) in grounds {
                        for tint in [0x14, 0x1f] {
                            let fill = lay(lay(over(colour, glass.alpha(pane, dark), behind), base, base_alpha), text, tint);
                            for (what, ink) in [("placeholder", holder), ("typed", text), ("shortcut", quiet)] {
                                // (The shortcut's only in the sidebar's search, on push().)
                                if what == "shortcut" && (pane != Pane::Sidebar || tint != 0x14) {
                                    continue;
                                }
                                let r = ratio(ink, fill);
                                assert!(r >= least, "{what} {glass:?} {pane:?} tint={tint:x} dark={dark} over {behind}: {r:.2}");
                            }
                        }
                    }
                }
            }
        }
        // steadied()'s one colour is the two layers, over anything.
        let (tint, ground) = (gpui::rgba(0x18181b14), gpui::rgba(0x13161d80));
        let one = color::layered(tint, ground);
        for behind in [0f32, 0.3, 0.75, 1.] {
            let on = |c: gpui::Rgba, under: f32| [c.r, c.g, c.b].map(|v| v * c.a + under * (1. - c.a));
            let two = on(tint, 0.).iter().zip(on(ground, behind)).map(|(t, g)| t + g * (1. - tint.a)).collect::<Vec<_>>();
            for (x, y) in on(one, behind).iter().zip(two) {
                assert!((x - y).abs() < 1e-5, "{x} {y}");
            }
        }
    }

    #[test]
    fn glass_is_read_on_its_own_and_combines_with_frost() {
        assert_eq!(Lens::read(None, false, false), Lens::Off);
        assert_eq!(Lens::read(Some("strong"), false, false), Lens::Strong);
        assert_eq!(Lens::read(Some("thick"), false, false), Lens::Off);
        assert_eq!(Lens::read(Some("strong"), true, false), Lens::Off);
        assert_eq!(Lens::read(Some("strong"), false, true), Lens::Off);
        for lens in Lens::ALL {
            assert_eq!(Lens::of_word(lens.word()), Some(lens));
        }
        assert!(Lens::ALL.windows(2).all(|w| w[0].strength() < w[1].strength()));
        assert!(Lens::ALL.iter().all(|l| (0. ..=1.).contains(&l.strength())));
        for frost in Glass::ALL.into_iter().filter(|g| g.on()) {
            for lens in Lens::ALL {
                assert_eq!(lens.material(frost), frost);
            }
        }
        assert_eq!(Lens::Off.material(Glass::Off), Glass::Off);
        assert_eq!(Lens::Subtle.material(Glass::Off), Glass::Subtle);
        assert_eq!(Lens::Strong.material(Glass::Off), Glass::Strong);
    }

    #[test]
    fn quiet_words_on_glass_read_at_every_step() {
        for (dark, panel, glass_muted) in [(false, 0xffffff, 0x52525b), (true, 0x191d26, 0xbcc2ce)] {
            for glass in Tint::all() {
                for pane in [Pane::Bar, Pane::Panel, Pane::Widget] {
                    for behind in [64., 128., 192.] {
                        let r = ratio(glass_muted, over(panel, glass.alpha(pane, dark), behind));
                        assert!(r >= 3., "{glass:?} {pane:?} dark={dark} over {behind}: {r:.1}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_type_scale_goes_down_a_step_at_a_time() {
        use text::*;
        let steps = [DISPLAY, TITLE, DIALOG, HEADLINE, SECTION, BODY, CALLOUT, META, CAPTION];
        assert!(steps.windows(2).all(|w| w[0] > w[1]), "{steps:?}");
        // Below a headline, at least a pixel apart: half a step is a size between two.
        assert!(steps[3..].windows(2).all(|w| w[0] - w[1] >= 1.), "{steps:?}");
    }

    #[test]
    fn what_floats_is_rounder_than_what_it_holds() {
        use shape::*;
        assert!(FLOATING > PANEL && PANEL >= CARD && CARD > CONTROL && CONTROL > ROW && ROW > SMALL);
        assert!(BUTTON < BUTTON_LARGE);
        assert!(CONTROLS > MODULE && CONTROLS > FLOATING);
    }

    #[test]
    fn control_centers_modules_read_over_anything() {
        for (dark, ground, module, text, muted) in [(false, 0xe6e8ec, 0xb8, 0x18181b, 0x52525b), (true, 0x161920, 0x10, 0xf2f3f6, 0xbcc2ce)] {
            for glass in Tint::all() {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    let panel = over(ground, glass.alpha(Pane::Controls, dark), behind);
                    let a = f64::from(module) / 255.;
                    let on = |c: [f64; 3]| c.map(|v| 255. * a + v * (1. - a));
                    let r = (ratio(text, panel), ratio(text, on(panel)));
                    assert!(r.0 >= least && r.1 >= least, "{glass:?} dark={dark} over {behind}: {r:.1?}");
                    if behind == 128. {
                        assert!(ratio(muted, on(panel)) >= 3., "{glass:?} muted dark={dark}");
                    }
                }
            }
        }
        for fill in [color::SLATE.0, color::SLATE.2, color::BLUE.0] {
            assert!(ratio(0xffffff, over(fill, 255, 0.)) >= 4.5, "{fill:06x}");
        }
        for (ink, fill) in [(0xd4d8e0, 0x323a4b), (0x5d6370, 0xe4e7ec)] {
            assert!(ratio(ink, over(fill, 255, 0.)) >= 4.5, "{ink:06x} on {fill:06x}");
        }
    }

    #[test]
    fn the_bar_panels_read_over_anything() {
        // The calendar, notifications and meters sit on Control Center's ground, the bar's menus on a panel.
        let cases = [(false, 0xe6e8ec, 0xffffff, 0x18181b, 0x52525b, color::BLUE.0, 0xf8f9fa), (true, 0x161920, 0x191d26, 0xf2f3f6, 0xbcc2ce, color::BLUE.1, 0x25272e)];
        // (Slate's as blue's.)
        let slate = cases.map(|(dark, g, p, t, m, _, s)| (dark, g, p, t, m, if dark { color::SLATE.1 } else { color::SLATE.0 }, s));
        for (dark, ground, panel, text, muted, key, solid) in cases.into_iter().chain(slate) {
            let wash = if dark { 0x1e } else { 0x1a };
            let tint = |under: [f64; 3], colour: u32, alpha: u32| {
                let a = f64::from(alpha) / 255.;
                let c = [colour >> 16, (colour >> 8) & 255, colour & 255].map(f64::from);
                [0, 1, 2].map(|i| c[i] * a + under[i] * (1. - a))
            };
            for glass in Tint::all() {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    for (name, under) in [("ground", over(ground, glass.alpha(Pane::Controls, dark), behind)), ("panel", over(panel, glass.alpha(Pane::Panel, dark), behind))] {
                        // A notification's buttons sit on a panel: the text's colour at 8%.
                        let button = if name == "panel" { ratio(text, tint(under, text, 0x14)) } else { least };
                        let r = [ratio(text, under), ratio(text, tint(under, key, wash)), button];
                        assert!(r.iter().all(|r| *r >= least), "{glass:?} {name} dark={dark} over {behind}: {r:.1?}");
                        if behind == 128. && !glass.strong() {
                            assert!(ratio(muted, under) >= 3., "{glass:?} {name} muted dark={dark}");
                        }
                    }
                }
            }
            // A notification in the list is a solid module: it must match the module mixed onto the ground.
            let module = if dark { 0x10 } else { 0xb8 };
            let made = tint(over(ground, 255, 0.), 0xffffff, module);
            let c = [solid >> 16, (solid >> 8) & 255, solid & 255].map(f64::from);
            assert!((0..3).all(|i| (c[i] - made[i]).abs() <= 1.5), "{solid:06x} is {made:?}");
            let on = over(solid, 255, 0.);
            assert!(ratio(text, on) >= 4.5 && ratio(text, tint(on, text, 0x14)) >= 4.5 && ratio(muted, on) >= 4.5, "dark={dark}");
        }
    }

    #[test]
    fn the_launcher_switcher_and_level_read_over_anything() {
        // An app's name on the slate plate (launcher, switcher), and the level's fill against its track:
        // the fill is a mark, not words, so 3:1 over greys.
        for (dark, panel, text, key, plate, fill) in [(false, 0xffffff, 0x18181b, color::SLATE.0, 0x2e, 0x323a4b), (true, 0x191d26, 0xf2f3f6, color::SLATE.2, 0x40, 0xe4e7ec)] {
            let track = if dark { 0x24 } else { 0x17 };
            let tint = |under: [f64; 3], colour: u32, alpha: u32| {
                let a = f64::from(alpha) / 255.;
                let c = [colour >> 16, (colour >> 8) & 255, colour & 255].map(f64::from);
                [0, 1, 2].map(|i| c[i] * a + under[i] * (1. - a))
            };
            for glass in Tint::all() {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    let under = over(panel, glass.alpha(Pane::Panel, dark), behind);
                    let r = ratio(text, tint(under, key, plate));
                    assert!(r >= least, "plate {glass:?} dark={dark} over {behind}: {r:.1}");
                    // Over black or white, a mark on Strong glass is as see-through as it says.
                    let r = (ratio(fill, tint(under, text, track)), ratio(fill, under));
                    if least > 3. {
                        assert!(r.0 >= 3. && r.1 >= 3., "level {glass:?} dark={dark} over {behind}: {r:.1?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_grey_hover_and_pick_read_over_anything() {
        // Grey (not slate) hover and pick: words stay AA, and the pick is a step deeper than the hover.
        for (dark, text, panel, ground, hover, picked) in [(false, 0x18181b, 0xffffff, 0xe6e8ec, 0x0f, 0x1a), (true, 0xf2f3f6, 0x191d26, 0x161920, 0x0a, 0x12)] {
            assert!(picked > hover);
            for glass in Tint::all() {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    for under in [over(panel, glass.alpha(Pane::Panel, dark), behind), over(ground, glass.alpha(Pane::Controls, dark), behind)] {
                        for wash in [hover, picked] {
                            let a = f64::from(wash) / 255.;
                            let c = [text >> 16, (text >> 8) & 255, text & 255].map(f64::from);
                            let on = [0, 1, 2].map(|i| c[i] * a + under[i] * (1. - a));
                            let r = ratio(text, on);
                            assert!(r >= least, "{glass:?} dark={dark} over {behind}: {r:.1}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_sidebars_grey_pick_reads_and_shows() {
        // The sidebar's pick is grey, not the accent (`side_picked`): its words stay AA on it
        // over the frosted sidebar, it's a step deeper than the hover (`hover_pill`), and
        // quieter behind another window.
        for (dark, text, ground, hover, front, behind) in [(false, 0x18181b, 0xfafafa, 0x0c, 0x1a, 0x10), (true, 0xf2f3f6, 0x13161d, 0x10, 0x1e, 0x15)] {
            assert!(front > behind && behind > hover, "dark={dark}");
            for glass in Tint::all() {
                for back in [0., 64., 128., 192., 255.] {
                    // (Strong is as see-through as it says: 3:1 over anything there.)
                    let least = if back == 0. || back == 255. || glass.strong() { 3. } else { 4.5 };
                    let side = over(ground, glass.alpha(Pane::Sidebar, dark), back);
                    for pill in [front, behind] {
                        let a = f64::from(pill) / 255.;
                        let c = [text >> 16, (text >> 8) & 255, text & 255].map(f64::from);
                        let on = [0, 1, 2].map(|i| c[i] * a + side[i] * (1. - a));
                        let r = ratio(text, on);
                        assert!(r >= least, "{glass:?} dark={dark} over {back}: {r:.1}");
                    }
                }
            }
        }
    }

    #[test]
    fn settings_groups_read_light_and_dark() {
        // Settings' page is solid; only its sidebar is frosted.
        let tint = |under: [f64; 3], colour: u32, alpha: u32| {
            let a = f64::from(alpha) / 255.;
            let c = [colour >> 16, (colour >> 8) & 255, colour & 255].map(f64::from);
            [0, 1, 2].map(|i| c[i] * a + under[i] * (1. - a))
        };
        for (dark, grouped, module, text, muted, heading, segment, strong) in [(false, 0xf0f1f4, 0xb8, 0x18181b, 0x71717a, 0x5f5f68, 0xffffff, color::BLUE.0), (true, 0x161920, 0x10, 0xf2f3f6, 0x9aa2b2, 0x9aa2b2, 0x5a5e69, color::BLUE.0)] {
            let ground = over(grouped, 255, 0.);
            let group = tint(ground, 0xffffff, module);
            assert!(ratio(text, ground) >= 7. && ratio(text, group) >= 7., "dark={dark}");
            assert!(ratio(muted, group) >= 4.5, "hint dark={dark}: {:.2}", ratio(muted, group));
            assert!(ratio(heading, ground) >= 4.5, "heading dark={dark}: {:.2}", ratio(heading, ground));
            // muted() on the grey is why grouped_muted() exists: under AA in light.
            assert!(dark || ratio(muted, ground) < 4.5);
            assert!(ratio(text, tint(group, text, 0x14)) >= 4.5 && ratio(text, tint(group, text, 0x1f)) >= 4.5, "push dark={dark}");
            let track = tint(group, text, 0x12);
            assert!(ratio(text, over(segment, 255, 0.)) >= 4.5 && ratio(text, track) >= 4.5, "segments dark={dark}");
            assert!(ratio(segment, track) >= 1.15, "segment dark={dark}: {:.2}", ratio(segment, track));
            assert!(ratio(0xffffff, over(strong, 255, 0.)) >= 4.5, "picked dark={dark}");
            assert!(group.iter().zip(ground.iter()).all(|(g, p)| g > p), "dark={dark}");
        }
        for (dark, ground, text, side_muted) in [(false, 0xfafafa, 0x18181b, 0x52525b), (true, 0x13161d, 0xf2f3f6, 0xb4bac7)] {
            for glass in Tint::all() {
                for behind in [0., 64., 128., 192., 255.] {
                    let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                    let field = tint(over(ground, glass.alpha(Pane::Sidebar, dark), behind), text, 0x14);
                    assert!(ratio(text, field) >= least, "{glass:?} search dark={dark} over {behind}: {:.2}", ratio(text, field));
                    if behind == 128. && !glass.strong() {
                        assert!(ratio(side_muted, field) >= 3., "{glass:?} search's keys dark={dark}");
                    }
                }
            }
        }
    }

    #[test]
    fn each_step_is_more_see_through_and_more_blurred() {
        for pane in [Pane::Bar, Pane::Panel, Pane::Controls, Pane::Sidebar, Pane::Scrim, Pane::Widget, Pane::QuietWidget] {
            for dark in [false, true] {
                let alphas = Glass::ALL.map(|g| g.alpha(pane, dark));
                assert!(alphas.windows(2).all(|w| w[0] > w[1]), "{pane:?} {alphas:?}");
            }
        }
        let wide = |g: Glass| {
            let (passes, offset, _) = g.blur();
            offset * f32::from(1u8 << passes)
        };
        assert!(wide(Glass::Subtle) < wide(Glass::Medium) && wide(Glass::Medium) < wide(Glass::Strong));
    }

    #[test]
    fn erase_reads_on_its_red() {
        for (bad, on_bad) in [(0xb3443c, 0xffffff), (0xe08a8a, 0x13161d)] {
            let r = ratio(on_bad, over(bad, 255, 0.));
            assert!(r >= 4.5, "{bad:06x}: {r:.1}");
        }
    }

    #[test]
    fn gtk_is_milky_in_light_and_clearer_in_dark() {
        for glass in Glass::ALL {
            let (light, dark) = (glass.gtk(false), glass.gtk(true));
            if glass.on() {
                assert!(light.iter().zip(dark).all(|(l, d)| *l > d), "{glass:?} {light:?} {dark:?}");
            } else {
                assert_eq!((light, dark), ([100; 7], [100; 7]));
            }
        }
        for dark in [false, true] {
            for part in 0..7 {
                let steps = Glass::ALL.map(|g| g.gtk(dark)[part]);
                assert!(steps.windows(2).all(|w| w[0] >= w[1]) && steps[1] > steps[3], "part {part} dark={dark} {steps:?}");
            }
        }
    }

    #[test]
    fn gtk_text_reads_over_anything() {
        // Each GTK part over its colour (themes::gtk_css).
        for (dark, ground, panel, soft, text) in [(false, 0xfafafa, 0xffffff, 0xf4f4f5, 0x18181b), (true, 0x13161d, 0x191d26, 0x212634, 0xf2f3f6)] {
            let under = [ground, panel, ground, soft, ground, ground, soft];
            for glass in Glass::ALL {
                for (part, (percent, colour)) in glass.gtk(dark).into_iter().zip(under).enumerate() {
                    for behind in [0., 64., 128., 192., 255.] {
                        let least = if behind == 0. || behind == 255. { 3. } else { 4.5 };
                        let r = ratio(text, over(colour, percent * 255 / 100, behind));
                        assert!(r >= least, "{glass:?} part {part} dark={dark} over {behind}: {r:.1}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_old_blur_setting_still_reads() {
        assert_eq!(Glass::read(None, None, false, false), Glass::Subtle);
        assert_eq!(Glass::read(None, Some("off"), false, false), Glass::Off);
        assert_eq!(Glass::read(None, Some("wallpaper"), false, false), Glass::Medium);
        assert_eq!(Glass::read(None, Some("everything"), false, false), Glass::Strong);
        // The new setting wins; an unknown word is ignored.
        assert_eq!(Glass::read(Some("subtle"), Some("everything"), false, false), Glass::Subtle);
        assert_eq!(Glass::read(Some("very"), Some("everything"), false, false), Glass::Strong);
        assert_eq!(Glass::read(Some("strong"), None, true, false), Glass::Off);
        assert_eq!(Glass::read(Some("strong"), None, false, true), Glass::Off);
    }

    #[test]
    fn letters_close_up_as_type_grows() {
        let sizes = [9., 10., 11., 12., 12.5, 13., 14., 16., 17., 20., 26., 28., 38., 104., 200.];
        let t = sizes.map(text::tracking);
        assert!(t.windows(2).all(|w| w[0] >= w[1]), "{t:?}");
        assert_eq!(text::tracking(text::BODY), 0.);
        assert!(text::tracking(text::CAPTION) > 0. && text::tracking(text::CAPTION) <= 0.015);
        assert!((text::tracking(text::TITLE) + 0.0175).abs() < 0.002);
        assert!(text::tracking(104.) >= -0.022);
        let l = sizes.map(text::leading);
        assert!(l[5..].windows(2).all(|w| w[0] >= w[1]), "{l:?}");
        assert!(text::leading(text::DISPLAY) < text::leading(text::BODY));
    }

    /// The text system spaces Geist's letters as `text::tracking` has it, and not Geist Mono's.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_text_system_tracks_by_size() {
        use gpui::{FontRun, PlatformTextSystem};
        let system = gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Geist");
        system.add_fonts(vec![include_bytes!("../fonts/Geist-SemiBold.ttf").as_slice().into(), include_bytes!("../fonts/GeistMono-Regular.otf").as_slice().into()]).unwrap();
        let width = |family: &str, size: f32| {
            let font = system.font_id(&gpui::font(family.to_string())).unwrap();
            f32::from(system.layout_line("Wednesday 12", gpui::px(size), &[FontRun { len: 12, font_id: font }]).width)
        };
        let (big, small, mono) = (width("Geist", 60.), width("Geist", 10.), width("Geist Mono", 60.));
        set_type();
        // (12 letters: each one's spacing on the width.)
        assert!((width("Geist", 60.) - (big + 12. * 60. * text::tracking(60.))).abs() < 0.5);
        assert!((width("Geist", 10.) - (small + 12. * 10. * text::tracking(10.))).abs() < 0.1);
        assert_eq!(width("Geist Mono", 60.), mono);
    }

    #[test]
    fn bigger_surfaces_are_thicker() {
        let far = |d: Depth| material(d).iter().filter(|s| !s.inset).map(|s| (f32::from(s.blur_radius), s.color.a)).fold((0f32, 0f32), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        let (chip, panel, sheet) = (far(Depth::Chip), far(Depth::Panel), far(Depth::Sheet));
        assert!(chip.0 < panel.0 && panel.0 < sheet.0 && panel.1 < sheet.1, "{chip:?} {panel:?} {sheet:?}");
        let mut start = materialize(div(), 0., Depth::Sheet);
        assert!(start.style().box_shadow.as_ref().is_some_and(|s| s.iter().all(|s| s.inset || s.color.a == 0.)));
    }

    #[test]
    fn a_round_region_is_inside_its_bounds() {
        let b = gpui::Bounds::new(gpui::point(gpui::px(10.), gpui::px(20.)), gpui::size(gpui::px(100.), gpui::px(40.)));
        let strips = rounded_region(b, 14.);
        assert!(strips.iter().all(|s| s.origin.x >= b.origin.x && s.origin.y >= b.origin.y && s.origin.x + s.size.width <= b.origin.x + b.size.width && s.origin.y + s.size.height <= b.origin.y + b.size.height));
        assert!(strips[1].size.width < strips[0].size.width);
    }
}
