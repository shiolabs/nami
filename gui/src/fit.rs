//! Window-width breakpoints shared by every page, so the layout reflows as a Mac app's does
//! (never animated: a window being resized follows the pointer).
//!
//!   window < 720   sidebar folds away; gutters shrink (20, then 16 below 560)
//!   page   < 600   cards stack; < 640 Install goes under the name, master/detail stack
//!   page   > 760   settings pages stop growing; other pages past 1120

use std::sync::atomic::{AtomicU32, Ordering};

/// Logical pixels, set in `Shell::body`.
static WINDOW: AtomicU32 = AtomicU32::new(0);

/// Set as each page is drawn: settings keep labels near their controls, grids keep tiles together.
static WIDEST: AtomicU32 = AtomicU32::new(0);

/// As in macOS System Settings.
pub const SETTINGS_WIDEST: f32 = 760.;
pub const PAGE_WIDEST: f32 = 1120.;

pub const SIDEBAR_FROM: f32 = 720.;

pub fn set_window(width: f32) {
    WINDOW.store(width.to_bits(), Ordering::Relaxed);
}

/// Before the first frame, the first window's width.
pub fn window() -> f32 {
    match f32::from_bits(WINDOW.load(Ordering::Relaxed)) {
        w if w > 0. => w,
        _ => 980.,
    }
}

pub fn set_widest(width: f32) {
    WIDEST.store(width.to_bits(), Ordering::Relaxed);
}

fn widest() -> f32 {
    match f32::from_bits(WIDEST.load(Ordering::Relaxed)) {
        w if w > 0. => w,
        _ => PAGE_WIDEST,
    }
}

pub fn sidebar_folds_at(window: f32) -> bool {
    window < SIDEBAR_FROM
}

pub fn sidebar_folds() -> bool {
    sidebar_folds_at(window())
}

pub fn gutter_at(window: f32) -> f32 {
    if window < 560. {
        16.
    } else if window < SIDEBAR_FROM {
        20.
    } else {
        crate::look::shape::GUTTER
    }
}

pub fn gutter() -> f32 {
    gutter_at(window())
}

pub fn page_at(window: f32) -> f32 {
    let side = if sidebar_folds_at(window) { 0. } else { crate::look::shape::SIDEBAR };
    (window - side - 2. * gutter_at(window)).max(0.)
}

pub fn page() -> f32 {
    page_at(window()).min(widest())
}

/// Spare room beside a page held to its widest, for lining up the toolbar's title.
pub fn spare() -> f32 {
    ((page_at(window()) - widest()) / 2.).max(0.)
}

pub fn narrower(width: f32) -> bool {
    page() < width
}

pub fn columns_in(width: f32, least: f32, gap: f32, most: usize) -> usize {
    (((width + gap) / (least + gap)).floor() as usize).clamp(1, most.max(1))
}

pub fn columns(least: f32, gap: f32, most: usize) -> usize {
    columns_in(page(), least, gap, most)
}

pub fn grid(least: f32, gap: f32, most: usize) -> gpui::Div {
    use gpui::{Styled, div};
    div().grid().grid_cols(columns(least, gap, most) as u16).gap(crate::look::px(gap)).w_full()
}

/// A single-line row (e.g. filters) that scrolls sideways when wider than the page (touchpad, or
/// Shift+wheel; the wheel alone still scrolls the page) and fades into `fill` where there's more.
/// `about` is its estimated width, for the first frame before layout.
pub fn sliding(id: &'static str, scroll: &gpui::ScrollHandle, fill: gpui::Rgba, about: f32, row: gpui::Div) -> gpui::Div {
    use gpui::{InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div};
    let laid_out = scroll.bounds().size.width > gpui::px(0.);
    let (at, most) = if laid_out { (-scroll.offset().x, scroll.max_offset().x) } else { (gpui::px(0.), gpui::px((about - page()).max(0.))) };
    let clear = gpui::Rgba { a: 0., ..fill };
    let fade = || div().absolute().top_0().bottom_0().w(crate::look::px(32.));
    let left = (at > gpui::px(0.5)).then(|| fade().left_0().bg(gpui::linear_gradient(90., gpui::linear_color_stop(fill, 0.), gpui::linear_color_stop(clear, 1.))));
    let right = (at < most - gpui::px(0.5)).then(|| fade().right_0().bg(gpui::linear_gradient(270., gpui::linear_color_stop(fill, 0.), gpui::linear_color_stop(clear, 1.))));
    div()
        .relative()
        .w_full()
        .min_w_0()
        .child(div().id(id).w_full().flex().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(scroll).child(row.flex_none()))
        .children(left)
        .children(right)
}

/// Estimated width of a row of pills (Geist at callout size plus padding), for `sliding`'s first frame.
pub fn pills_about<'a>(labels: impl IntoIterator<Item = &'a str>) -> f32 {
    labels.into_iter().map(|l| l.chars().count() as f32 * 7.4 + 26. + 2.).sum::<f32>() + 6.
}

pub const APP_TILE: f32 = 236.;
pub const APP_CARD: f32 = 168.;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_folds_in_a_narrow_window() {
        assert!(sidebar_folds_at(530.));
        assert!(sidebar_folds_at(719.));
        assert!(!sidebar_folds_at(720.));
        assert_eq!(page_at(530.), 530. - 32.);
        assert_eq!(page_at(1200.), 1200. - crate::look::shape::SIDEBAR - 56.);
    }

    #[test]
    fn grids_take_as_many_columns_as_fit() {
        let cols = |w: f32| columns_in(page_at(w), APP_TILE, 12., 4);
        assert_eq!(cols(1600.), 4);
        assert_eq!(cols(1200.), 3);
        assert_eq!(cols(900.), 2);
        assert_eq!(cols(720.), 1);
        assert_eq!(cols(560.), 2);
        assert_eq!(cols(480.), 1);
        assert_eq!(columns_in(0., 200., 12., 4), 1);
        assert_eq!(columns_in(5000., 200., 12., 4), 4);
    }
}
