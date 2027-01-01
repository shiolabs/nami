//! Motion tokens and helpers shared by nami-gui and nami-desktop (which includes this file).
//! With Animations off gpui keeps everything still; with Reduce motion, what would move fades
//! instead (`reduced`). `NAMI_SLOW_MOTION=10` slows it all down ten times.
// Not every program uses every token.
#![allow(dead_code)]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Animation, AnimationExt, AnyElement, ElementId, Rgba, SpringAnimation, SpringConfig, Styled, div, pulsating_between, relative, rgb};
use crate::look::px;
use crate::look::text;

use crate::ui::color;

/// A spring as Apple specifies one: `response` in seconds (time to get most of the way, not a
/// duration) and `damping` (1 no overshoot, 0.8 a little).
pub const fn response(response: f32, damping: f32) -> SpringConfig {
    let w = 2. * std::f32::consts::PI / response;
    SpringConfig::new(w * w, 2. * damping * w, 1.)
}

/// What's opened, growing from what opened it.
pub const OPEN: SpringConfig = response(0.35, 1.);
pub const CLOSE: SpringConfig = response(0.28, 1.);
/// Let go while moving: carries on at the hand's speed and settles with a little bounce.
pub const THROWN: SpringConfig = response(0.35, 0.8);
/// Reduce motion's fade lengths, in and out.
pub const FADE_IN: u64 = 180;
pub const FADE_OUT: u64 = 150;
/// A menu fades in this fast.
pub const PANEL_IN: u64 = 120;

pub const GLIDE: SpringConfig = SpringConfig::new(170., 26., 1.);

pub fn ease_out() -> impl Fn(f32) -> f32 {
    let [x1, y1, x2, y2] = EASE_OUT;
    cubic_bezier(x1, y1, x2, y2)
}
/// As CSS's cubic-bezier (and niri's `curve "cubic-bezier"`).
pub const EASE_OUT: [f32; 4] = [0.23, 1.0, 0.32, 1.0];
pub fn ease_in_out() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.77, 0.0, 0.175, 1.0)
}
pub fn ease_drawer() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.32, 0.72, 0.0, 1.0)
}

pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 {
    let (cx, cy) = (3. * x1, 3. * y1);
    let (bx, by) = (3. * (x2 - x1) - cx, 3. * (y2 - y1) - cy);
    let (ax, ay) = (1. - cx - bx, 1. - cy - by);
    move |t: f32| {
        let t = t.clamp(0., 1.);
        if t == 0. || t == 1. {
            return t;
        }
        let x_at = |s: f32| ((ax * s + bx) * s + cx) * s;
        let slope = |s: f32| (3. * ax * s + 2. * bx) * s + cx;
        // Newton's method first; bisection where the curve is too flat for it.
        let mut s = t;
        for _ in 0..8 {
            let off = x_at(s) - t;
            let d = slope(s);
            if off.abs() < 1e-5 || d.abs() < 1e-6 {
                break;
            }
            s -= off / d;
        }
        if !(0. ..=1.).contains(&s) || (x_at(s) - t).abs() >= 1e-5 {
            let (mut lo, mut hi) = (0f32, 1f32);
            s = t;
            for _ in 0..30 {
                let x = x_at(s);
                if (x - t).abs() < 1e-5 {
                    break;
                }
                if x < t { lo = s } else { hi = s }
                s = (lo + hi) / 2.;
            }
        }
        ((ay * s + by) * s + cy) * s
    }
}

/// A wrong password's shake: -10, 8, -5, 2, 0 px over 270 ms. None once it's still.
/// With Animations off don't start it: the red says enough.
pub fn shake(elapsed: Duration) -> Option<f32> {
    const SWINGS: [(f32, f32); 5] = [(50., -10.), (70., 8.), (60., -5.), (50., 2.), (40., 0.)];
    let mut at = elapsed.as_secs_f32() * 1000. / slowdown();
    let mut from = 0.;
    for (n, (length, to)) in SWINGS.iter().enumerate() {
        if at < *length {
            let t = at / length;
            // Out-quad at the ends, in-out-sine for the swings between.
            let eased = if n == 0 || n == SWINGS.len() - 1 { 1. - (1. - t) * (1. - t) } else { (1. - (std::f32::consts::PI * t).cos()) / 2. };
            return Some(from + (to - from) * eased);
        }
        at -= length;
        from = *to;
    }
    None
}

/// Milliseconds.
pub const QUICK: u64 = 150;
pub const ENTER: u64 = 200;
pub const SLIDE: u64 = 300;
pub const LEAVE: u64 = 150;
/// Light/dark cross-fade over the whole screen (niri's screen transition).
pub const CROSS_FADE: u64 = 250;

pub const SNAP: SpringConfig = SpringConfig::new(631.65, 50.27, 1.);
pub const SPRING: SpringConfig = SpringConfig::new(157.91, 20.11, 1.);
/// niri's own workspace spring (damping-ratio 1, stiffness 1000): the bar moves as the screen does.
pub const WORKSPACE: SpringConfig = SpringConfig::new(1000., 63.25, 1.);

/// The island resizing on the bar (and its card from one tab to the next): critically damped,
/// so it never overshoots, and quick: most of the way in a quarter of a second.
pub const ISLAND: SpringConfig = response(0.28, 1.);

/// A value on a spring for what's drawn by hand (the island's outline). Retargeted, it keeps
/// its position and speed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sprung {
    pub now: f32,
    pub speed: f32,
    pub to: f32,
}

impl Sprung {
    pub fn at(v: f32) -> Sprung {
        Sprung { now: v, speed: 0., to: v }
    }

    pub fn aim(&mut self, to: f32) {
        self.to = to;
    }

    pub fn snap(&mut self) {
        self.now = self.to;
        self.speed = 0.;
    }

    pub fn settled(&self) -> bool {
        self.now == self.to && self.speed == 0.
    }

    /// Let go at `now`, moving at `speed` (units/s): the spring takes over from the hand without a seam.
    pub fn throw(&mut self, now: f32, speed: f32, to: f32) {
        (self.now, self.speed, self.to) = (now, speed, to);
    }

    pub fn hold(&mut self, v: f32) {
        (self.now, self.speed, self.to) = (v, 0., v);
    }

    pub fn step(&mut self, config: SpringConfig, dt: f32) -> bool {
        // Within a quarter of a pixel and slow enough counts as there.
        self.step_within(config, dt, 0.25)
    }

    /// For values not in pixels: settled within `near`.
    pub fn step_within(&mut self, config: SpringConfig, dt: f32, near: f32) -> bool {
        if self.settled() {
            return false;
        }
        let state = tuned(config).step(gpui::SpringState { position: self.now, velocity: self.speed }, self.to, dt);
        (self.now, self.speed) = (state.position, state.velocity);
        if (self.now - self.to).abs() < near && self.speed.abs() < near * 16. {
            self.snap();
            return false;
        }
        true
    }
}

/// Reduce motion (Settings > Accessibility): what would move fades briefly instead, nothing
/// overshoots. Animations off is gpui's `reduce_motion`, where nothing moves or fades.
static REDUCED: AtomicBool = AtomicBool::new(false);

pub fn set_reduced(on: bool) {
    REDUCED.store(on, Ordering::Relaxed);
}

pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

pub fn moves(cx: &gpui::App) -> bool {
    !cx.reduce_motion() && !reduced()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Arrival {
    Grows,
    Fades,
    /// Opened by a key, or with Animations off.
    AtOnce,
}

impl Arrival {
    pub fn of(clicked: bool, cx: &gpui::App) -> Arrival {
        // (Slowed down it's to be looked at, whatever opened it.)
        if !(clicked || slowdown() > 1.) || cx.reduce_motion() {
            Arrival::AtOnce
        } else if reduced() {
            Arrival::Fades
        } else {
            Arrival::Grows
        }
    }
}

/// Something opened, 0 to 1, stepped as it's drawn. Sent back mid-way it turns where it is, at
/// the speed it had, so it never jumps.
#[derive(Clone, Debug)]
pub struct Opening {
    there: Sprung,
    pub how: Arrival,
    leaving: bool,
    frame: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub open: f32,
    pub moving: bool,
    pub gone: bool,
}

impl Opening {
    pub fn new(how: Arrival) -> Opening {
        let mut there = Sprung::at(0.);
        there.aim(1.);
        if how == Arrival::AtOnce {
            there.snap();
        }
        Opening { there, how, leaving: false, frame: None }
    }

    /// Returns whether it's gone at once (opened by a key, it goes as it came).
    pub fn leave(&mut self) -> bool {
        self.leaving = true;
        self.there.aim(0.);
        self.frame = None;
        if self.how == Arrival::AtOnce {
            self.there.snap();
        }
        self.how == Arrival::AtOnce
    }

    pub fn come_back(&mut self) {
        self.leaving = false;
        self.there.aim(1.);
        self.frame = None;
    }

    pub fn leaving(&self) -> bool {
        self.leaving
    }

    /// The first step counts from when it was last retargeted.
    pub fn step(&mut self) -> Shown {
        let t = Instant::now();
        let dt = self.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        self.frame = Some(t);
        self.step_by(dt)
    }

    pub fn step_by(&mut self, dt: f32) -> Shown {
        let moving = match self.how {
            Arrival::AtOnce => {
                self.there.snap();
                false
            }
            // Steady rate either way, so turning carries on from where it is.
            Arrival::Fades => {
                let length = ms(if self.leaving { FADE_OUT } else { PANEL_IN }).as_secs_f32().max(1e-3);
                let by = dt / length;
                self.there.now = if self.leaving { (self.there.now - by).max(0.) } else { (self.there.now + by).min(1.) };
                self.there.speed = 0.;
                self.there.now != self.there.to
            }
            // Leaving, it's gone within 2%: the spring's invisible tail would hold it there a moment, as
            // if stuck.
            Arrival::Grows => self.there.step_within(if self.leaving { CLOSE } else { OPEN }, dt, if self.leaving { 0.02 } else { 0.002 }),
        };
        let open = self.there.now.clamp(0., 1.);
        Shown { open, moving, gone: self.leaving && !moving && open <= 0. }
    }

    pub fn grows(&self) -> bool {
        self.how == Arrival::Grows
    }
}

/// How far something thrown at `speed` (units/s) carries on, as a scrolled list (Apple's
/// `deceleration` per ms: 0.998 normal, 0.99 snappier).
pub fn project(speed: f32, deceleration: f32) -> f32 {
    speed / 1000. * deceleration / (1. - deceleration)
}

pub const DECELERATION: f32 = 0.998;

/// Rubber band: pulled `over` past an edge of something `size` big, it goes less and less far,
/// never as far as `size`.
pub fn rubber_band(over: f32, size: f32) -> f32 {
    const C: f32 = 0.55;
    if size <= 0. {
        return 0.;
    }
    over * size * C / (size + C * over.abs())
}

/// The rubber band's share of the hand's speed, for the release speed so it springs back
/// without a seam.
pub fn rubber_band_slope(over: f32, size: f32) -> f32 {
    const C: f32 = 0.55;
    if size <= 0. {
        return 0.;
    }
    let d = size + C * over.abs();
    size * size * C / (d * d)
}

pub fn banded(v: f32, lo: f32, hi: f32, size: f32) -> f32 {
    if v < lo {
        lo + rubber_band(v - lo, size)
    } else if v > hi {
        hi + rubber_band(v - hi, size)
    } else {
        v
    }
}

pub fn landing(at: f32, speed: f32, stops: &[f32]) -> f32 {
    let goes_to = at + project(speed, DECELERATION);
    stops.iter().copied().min_by(|a, b| (a - goes_to).abs().total_cmp(&(b - goes_to).abs())).unwrap_or(at)
}

/// Whether something let go at `at` with `speed` goes away (`far` being far enough). Decided by
/// where it's heading; a hand moving back keeps it however far it got.
pub fn goes(at: f32, speed: f32, far: f32) -> bool {
    let back = speed * far.signum() < -50.;
    !back && (at + project(speed, DECELERATION)) * far.signum() >= far.abs()
}

/// How far the pointer moves before a drag picks a direction, so a wobbly press stays a press.
pub const HYSTERESIS: f32 = 10.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Along,
    /// Not this drag's (a scroll, a slipped press).
    Across,
}

/// Something dragged along one line. The grabbed point stays under the pointer once past
/// `HYSTERESIS`; recent positions give the release speed.
#[derive(Clone, Debug)]
pub struct Track {
    /// Pointer-down (along, across), and where the dragged thing was.
    from: (f32, f32),
    grabbed_at: f32,
    pub way: Option<Way>,
    lately: Vec<(f32, Instant)>,
}

impl Track {
    pub fn new(along: f32, across: f32, at: f32) -> Track {
        Track { from: (along, across), grabbed_at: at, way: None, lately: Vec::new() }
    }

    /// Already this drag's from the start (a slider's knob, a swipe).
    pub fn along(along: f32, at: f32) -> Track {
        Track { from: (along, 0.), grabbed_at: at, way: Some(Way::Along), lately: Vec::new() }
    }

    /// None until it's this drag's, or if it went across.
    pub fn moved(&mut self, along: f32, across: f32) -> Option<f32> {
        self.moved_at(along, across, Instant::now())
    }

    pub fn moved_at(&mut self, along: f32, across: f32, when: Instant) -> Option<f32> {
        let (d, x) = (along - self.from.0, across - self.from.1);
        if self.way.is_none() && d.hypot(x) >= HYSTERESIS {
            self.way = Some(if d.abs() >= x.abs() { Way::Along } else { Way::Across });
            // Start from here so it doesn't jump by the threshold.
            self.from.0 += HYSTERESIS.min(d.abs()) * d.signum();
        }
        if self.way != Some(Way::Along) {
            return None;
        }
        let at = self.grabbed_at + along - self.from.0;
        self.lately.push((at, when));
        // The last 100 ms give the speed.
        self.lately.retain(|(_, t)| when.saturating_duration_since(*t) <= Duration::from_millis(100));
        Some(at)
    }

    pub fn dragging(&self) -> bool {
        self.way == Some(Way::Along)
    }

    /// Units a second; 0 if it's been still a moment.
    pub fn speed(&self) -> f32 {
        self.speed_at(Instant::now())
    }

    pub fn speed_at(&self, now: Instant) -> f32 {
        let (Some(first), Some(last)) = (self.lately.first(), self.lately.last()) else { return 0. };
        if now.saturating_duration_since(last.1) > Duration::from_millis(60) {
            return 0.;
        }
        let dt = last.1.saturating_duration_since(first.1).as_secs_f32();
        if dt < 0.008 { 0. } else { (last.0 - first.0) / dt }
    }
}

/// The island's incoming content: starts once the old has mostly gone (the first third), then eases out.
pub fn cross_in() -> impl Fn(f32) -> f32 {
    let out = ease_out();
    move |t: f32| out(((t - 0.33) / 0.67).clamp(0., 1.))
}

fn slowdown() -> f32 {
    static SLOW: OnceLock<f32> = OnceLock::new();
    *SLOW.get_or_init(|| std::env::var("NAMI_SLOW_MOTION").ok().and_then(|v| v.parse::<f32>().ok()).filter(|f| *f >= 1.).unwrap_or(1.))
}

/// `NAMI_FRAME_TIMES=1`: hand-drawn animations log frame intervals and draw times to stderr.
pub fn frame_times() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("NAMI_FRAME_TIMES").is_ok_and(|v| v == "1"))
}

/// Scaled by `NAMI_SLOW_MOTION`.
pub fn ms(n: u64) -> Duration {
    Duration::from_secs_f32(n as f32 / 1000. * slowdown())
}

pub fn tuned(config: SpringConfig) -> SpringConfig {
    let f = slowdown();
    SpringConfig::new(config.stiffness / (f * f), config.damping / f, config.mass)
}

/// With Animations off gpui jumps to the end; with Reduce motion it's quick with no overshoot.
pub fn spring(config: SpringConfig) -> SpringAnimation {
    use crate::look::Motion;
    SpringAnimation::new(tuned(match crate::look::kit().motion {
        _ if reduced() => QUIET,
        Motion::Calm | Motion::None => config,
        Motion::Springy => SpringConfig::new(config.stiffness, config.damping * 0.7, config.mass),
    }))
}

/// Reduce motion's spring: well under a fifth of a second, no overshoot.
pub const QUIET: SpringConfig = response(0.15, 1.);

/// Small things that come and go by themselves (the sound level): within 1% in about 160 ms.
pub const BRIEF: SpringConfig = response(0.15, 1.);
/// Milliseconds after it starts leaving on `BRIEF` that it's gone.
pub const GONE_AFTER: u64 = 180;

pub fn mix(from: u32, to: u32, t: f32) -> Rgba {
    let (a, b, t) = (rgb(from), rgb(to), t.clamp(0., 1.));
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

pub fn drop_in<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, el: E) -> AnyElement {
    if reduced() {
        return fade_in(id, el);
    }
    el.relative()
        .with_animation(id, Animation::new(ms(ENTER)).with_easing(ease_out()), |el, t| el.opacity(t).top(px(-6. * (1. - t))))
        .into_any_element()
}

/// Blur behind a panel appears at once, so start the panel half opaque, not behind a frosted pane.
pub fn drop_in_glass<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, el: E) -> AnyElement {
    if reduced() {
        return el.with_animation(id, Animation::new(ms(FADE_IN)), |el, t| el.opacity(0.5 + 0.5 * t)).into_any_element();
    }
    el.relative()
        .with_animation(id, Animation::new(ms(ENTER)).with_easing(ease_out()), |el, t| el.opacity(0.5 + 0.5 * t).top(px(-6. * (1. - t))))
        .into_any_element()
}

pub fn enter<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, el: E) -> AnyElement {
    if reduced() {
        return fade_in(id, el);
    }
    el.relative()
        .with_animation(id, Animation::new(ms(110)).with_easing(ease_out()), |el, t| el.opacity(t).top(px(6. * (1. - t))))
        .into_any_element()
}

pub fn slide_in_left<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, el: E) -> AnyElement {
    if reduced() {
        return fade_in(id, el);
    }
    el.relative()
        .with_animation(id, Animation::new(ms(ENTER)).with_easing(ease_out()), |el, t| el.opacity(t).left(px(-16. * (1. - t))))
        .into_any_element()
}

/// What Reduce motion uses instead of a slide or a rise.
pub fn fade_in<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, el: E) -> AnyElement {
    el.with_animation(id, Animation::new(ms(FADE_IN)), |el, t| el.opacity(t)).into_any_element()
}

/// Only shows if the lookup takes a while.
pub fn looking(id: impl Into<ElementId>, text: &'static str) -> AnyElement {
    crate::page_times::looking();
    div()
        .text_size(px(text::BODY))
        .text_color(rgb(color::muted()))
        .child(text)
        .with_animation(id, Animation::new(ms(600)).with_easing(|t| ((t - 0.5) * 2.).clamp(0., 1.)), |el, t| el.opacity(t))
        .into_any_element()
}

/// Indeterminate (a moving segment) while `part` is None.
pub fn bar(id: &str, part: Option<f32>, height: f32, tone: u32) -> AnyElement {
    let track = div().h(px(height)).w_full().rounded_full().bg(color::level_track()).relative().overflow_hidden();
    match part {
        Some(p) => track.child(fill(ElementId::Name(format!("{id}-fill").into()), p, div().h_full().rounded_full().bg(rgb(tone)))).into_any_element(),
        None => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.3))
                    .rounded_full()
                    .bg(rgb(tone))
                    .with_animation(ElementId::Name(format!("{id}-wait").into()), Animation::new(ms(1400)).repeat(), |el, t| el.left(relative(-0.3 + 1.3 * t))),
            )
            .into_any_element(),
    }
}

/// A meter's fill: glides to each reading so a sample never jumps it. New, it's there at once,
/// so an opening panel doesn't fill up from empty.
pub fn fill<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, part: f32, el: E) -> AnyElement {
    el.with_spring(id, spring(GLIDE).to(part.clamp(0., 1.)), |el, v| el.w(relative(v.clamp(0., 1.)))).into_any_element()
}

pub fn fill_up<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, part: f32, el: E) -> AnyElement {
    el.with_spring(id, spring(GLIDE).to(part.clamp(0., 1.)), |el, v| el.h(relative(v.clamp(0., 1.)))).into_any_element()
}

/// Indeterminate progress: an arc turning on a ring; just the ring while waiting its turn.
pub fn spinner(id: impl Into<ElementId>, size: f32, tone: u32, turning: bool) -> AnyElement {
    let ring = gpui::svg().path("icons/ring.svg").absolute().top_0().left_0().size(px(size)).text_color(rgb(if turning { color::line() } else { color::faint() }));
    let d = div().size(px(size)).flex_none().relative().child(ring);
    if !turning {
        return d.into_any_element();
    }
    let arc = gpui::svg()
        .path("icons/arc.svg")
        .absolute()
        .top_0()
        .left_0()
        .size(px(size))
        .text_color(rgb(tone))
        .with_animation(id, Animation::new(ms(850)).repeat(), |s, t| s.with_transformation(gpui::Transformation::rotate(gpui::percentage(t))));
    d.child(arc).into_any_element()
}

pub fn dot(id: impl Into<ElementId>, on: bool, tone: u32) -> AnyElement {
    let d = div().size(px(8.)).flex_none().rounded_full().bg(rgb(if on { tone } else { color::faint() }));
    if on {
        d.with_animation(id, Animation::new(ms(2000)).repeat().with_easing(pulsating_between(0.45, 1.)), |el, t| el.opacity(t)).into_any_element()
    } else {
        d.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn curves_start_and_end_where_they_should() {
        let out = super::ease_out();
        assert_eq!(out(0.), 0.);
        assert_eq!(out(1.), 1.);
        // CSS's own values for this curve: 0.398 at a tenth, 0.966 at half.
        assert!((out(0.1) - 0.398).abs() < 0.002);
        assert!((0.95..0.98).contains(&out(0.5)));
        let drawer = super::ease_drawer();
        assert!(drawer(0.25) > 0.5);
    }

    #[test]
    fn springs_as_apple_gives_them() {
        let (w, z) = super::OPEN.canonical();
        assert!((z - 1.).abs() < 1e-4);
        assert!((w - 2. * std::f32::consts::PI / 0.35).abs() < 1e-3);
        assert!((super::THROWN.canonical().1 - 0.8).abs() < 1e-4);
        assert!(super::CLOSE.canonical().0 > w);
    }

    #[test]
    fn an_opening_turns_where_it_is() {
        use super::{Arrival, Opening};
        let mut o = Opening::new(Arrival::Grows);
        let mut last = 0.;
        for _ in 0..6 {
            let s = o.step_by(1. / 60.);
            assert!(s.open >= last && s.open <= 1.);
            last = s.open;
        }
        assert!(last > 0.2 && last < 1.);
        // Sent back mid-way: no jump (it's still going out a moment).
        o.leave();
        let mut s = o.step_by(1. / 60.);
        assert!((s.open - last).abs() < 0.08);
        for _ in 0..120 {
            s = o.step_by(1. / 60.);
        }
        assert!(s.gone && s.open == 0.);
        let mut keyed = Opening::new(Arrival::AtOnce);
        assert_eq!(keyed.step_by(0.).open, 1.);
        assert!(keyed.leave());
        let mut faded = Opening::new(Arrival::Fades);
        let a = faded.step_by(0.06).open;
        assert!((a - 0.5).abs() < 0.01);
        faded.leave();
        assert!((faded.step_by(0.03).open - 0.3).abs() < 0.01);
    }

    #[test]
    fn a_throw_carries_on_as_apples_do() {
        // 1000 px/s at 0.998 a millisecond carries on 499 px; at 0.99, 99.
        assert!((super::project(1000., 0.998) - 499.).abs() < 0.5);
        assert!((super::project(1000., 0.99) - 99.).abs() < 0.1);
        assert_eq!(super::project(0., 0.998), 0.);
        assert!(super::project(-500., 0.998) < 0.);
        // Nearest to where it's going, not to where it was let go.
        let stops = [0., -800., -1600.];
        assert_eq!(super::landing(-300., 0., &stops), 0.);
        assert_eq!(super::landing(-300., -1000., &stops), -800.);
        assert_eq!(super::landing(-100., -3000., &stops), -1600.);
        assert!(super::goes(40., 800., 190.));
        assert!(!super::goes(40., 0., 190.));
        assert!(super::goes(200., 0., 190.));
        assert!(!super::goes(300., -200., 190.));
        assert!(super::goes(-40., -800., -190.));
    }

    #[test]
    fn past_an_edge_less_and_less() {
        use super::{banded, rubber_band};
        assert_eq!(rubber_band(0., 300.), 0.);
        let (a, b, c) = (rubber_band(50., 300.), rubber_band(100., 300.), rubber_band(1000., 300.));
        assert!(a > 0. && a < 50. && b > a && c > b && c < 300.);
        assert!(b - a < a);
        assert_eq!(rubber_band(-50., 300.), -a);
        assert_eq!(banded(150., 0., 300., 300.), 150.);
        assert_eq!(banded(350., 0., 300., 300.), 300. + a);
        assert_eq!(banded(-50., 0., 300., 300.), -a);
        use super::rubber_band_slope as slope;
        let at = |x: f32| (rubber_band(x + 0.01, 300.) - rubber_band(x - 0.01, 300.)) / 0.02;
        assert!((slope(0., 300.) - 0.55).abs() < 1e-4);
        assert!((slope(80., 300.) - at(80.)).abs() < 1e-2);
        assert!(slope(200., 300.) < slope(80., 300.));
        assert_eq!(slope(-80., 300.), slope(80., 300.));
        assert_eq!(slope(10., 0.), 0.);
    }

    #[test]
    fn a_drag_says_its_way_then_follows_the_hand() {
        use super::{Track, Way};
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut drag = Track::new(130., 0., 100.);
        assert_eq!(drag.moved_at(136., 2., at(8)), None);
        assert!(!drag.dragging());
        let first = drag.moved_at(141., 2., at(16)).unwrap();
        assert!((first - 101.).abs() < 0.01);
        assert_eq!(drag.way, Some(Way::Along));
        assert!((drag.moved_at(171., 2., at(32)).unwrap() - 131.).abs() < 0.01);
        let speed = drag.speed_at(at(32));
        assert!((speed - 1875.).abs() < 1.);
        assert_eq!(drag.speed_at(at(200)), 0.);
        let mut across = Track::new(0., 0., 0.);
        assert_eq!(across.moved_at(3., 12., at(10)), None);
        assert_eq!(across.way, Some(Way::Across));
        assert_eq!(across.moved_at(40., 12., at(20)), None);
    }

    #[test]
    fn what_comes_and_goes_is_gone_in_time() {
        let mut s = super::Sprung::at(1.);
        s.aim(0.);
        let mut lowest = 1f32;
        for n in 1..=super::GONE_AFTER {
            s.step_within(super::BRIEF, 0.001, 1e-4);
            lowest = lowest.min(s.now);
            if n == super::GONE_AFTER / 3 {
                assert!(s.now < 0.5);
            }
        }
        assert!(s.now < 0.01 && lowest >= 0.);
    }

    #[test]
    fn a_shake_swings_and_settles() {
        use std::time::Duration;
        let at = |ms: u64| super::shake(Duration::from_millis(ms));
        assert_eq!(at(0), Some(0.));
        assert!((at(50).unwrap() + 10.).abs() < 0.01);
        assert!((at(120).unwrap() - 8.).abs() < 0.01);
        assert!(at(265).unwrap().abs() < 1.);
        assert_eq!(at(270), None);
        assert!((0..270).all(|ms| at(ms).unwrap().abs() <= 10.));
    }
}
