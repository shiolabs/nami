//! Where nami's window meets the system it's on. On namiOS nami-gui is also the system's
//! Settings; that comes in through `Os`, picked at build time: `Plain` (nami's own window, as the
//! public app is), or namiOS's (with the `namios` feature).
//! nami's own code never names namiOS's: it goes through `Active`.

use gpui::{AnyElement, App, Context, Div, KeyDownEvent, Window};

use crate::shell::{Line, Side};
use crate::{Page, Shell};

/// What a system adds to nami's window. Every method defaults to nami's own answer.
pub trait Os {
    type State;
    type Page: Copy + PartialEq + std::fmt::Debug;
    type Line: Copy;

    /// Whether nami-gui is the system's Settings here, not only nami's window.
    fn on() -> bool {
        false
    }

    /// A command of the system's (`nami-gui privacy …`): whether it was one (it's done).
    fn command(_args: &[String]) -> bool {
        false
    }
    /// A program of its own, run instead of the window (the backups' timeline): whether it ran.
    fn run_apart() -> bool {
        false
    }
    /// Whether one of its own windows is asked for (namiOS's welcome, Install namiOS).
    fn own_window_asked() -> bool {
        false
    }
    fn open_own_window(_cx: &mut App) -> bool {
        false
    }
    /// Whether the version that's running has a What's New window of its own (namiOS's).
    fn has_whats_new() -> bool {
        false
    }
    fn open_whats_new() {}

    /// What its pages show, asked as the program starts, beside gpui's start (`crate::early`).
    fn early() {}
    /// As the window's first frame is made: what `early` started, in it if it's there.
    fn first_look(_g: &mut Shell, _cx: &mut Context<Shell>) {}

    fn state(cx: &mut Context<Shell>) -> Self::State;
    /// The page the window opens at, if it's the system's (else Discover).
    fn first_page() -> Option<Page> {
        None
    }
    /// Which part of a page is showing, so the page starts at its top when it changes.
    fn subpage(_os: &Self::State) -> usize {
        0
    }

    /// One of its pages, by the name it's asked for by (`--page`, `nami desktop settings`).
    fn page_named(_name: &str) -> Option<Page> {
        None
    }
    /// A name the desktop asked for that isn't one of nami's pages: true if the system took it.
    fn route(_g: &mut Shell, _name: &str, _cx: &mut Context<Shell>) -> bool {
        false
    }
    fn first_route(_g: &mut Shell, _name: &str, _cx: &mut Context<Shell>) -> bool {
        false
    }
    /// After the first frame: opens a page asked for that no page claims (a Settings category).
    fn first_part(_g: &mut Shell, _asked: Option<String>, _cx: &mut Context<Shell>) {}
    fn entering(_g: &mut Shell, _page: Page, _cx: &mut Context<Shell>) {}
    /// Its page's title, in the toolbar (None: the page has its own).
    fn title(g: &Shell, page: Self::Page, cx: &App) -> Option<String>;
    fn render(g: &mut Shell, page: Self::Page, cx: &mut Context<Shell>) -> Div;
    fn widest(page: Self::Page) -> f32;
    /// Whether its page has no footer unless something's going (the Overview).
    fn bare(_page: Self::Page) -> bool {
        false
    }
    /// Whether Developer mode, turned on at its page, starts at the computer's file.
    fn on_system_file(_page: Self::Page) -> bool {
        false
    }
    /// What "‹" says, going back from an app in a download to its page (None: not back there).
    fn back_label(_g: &Shell, _page: Self::Page) -> Option<&'static str> {
        None
    }

    /// What the sidebar lists, if it's the system's list (None: nami's own).
    fn sidebar(_s: Side) -> Option<Vec<Line>> {
        None
    }
    fn sidebar_top(_g: &Shell, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    fn line_row(g: &Shell, line: Self::Line, cx: &mut Context<Shell>) -> AnyElement;
    fn line_lit(_g: &Shell, _line: Self::Line) -> bool {
        false
    }
    fn line_stop(_line: Self::Line) -> bool {
        false
    }
    fn line_open(_g: &mut Shell, _line: Self::Line, _window: &mut Window, _cx: &mut Context<Shell>) {}
    fn line_label(_line: Self::Line) -> Option<String> {
        None
    }
    /// In Developer mode's sidebar, under the files: its own lines.
    fn dev_rows(_g: &Shell, _cx: &mut Context<Shell>) -> Vec<AnyElement> {
        Vec::new()
    }
    fn dev_foot(_g: &Shell, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// Whether Developer Mode's switch is on a page of its own (namiOS: Privacy & Security), so
    /// the sidebar has it only while it's on, to leave it.
    fn dev_switch_elsewhere() -> bool {
        false
    }

    /// Ctrl+F, where it isn't the apps' search: its own.
    fn find(_g: &mut Shell, _window: &mut Window, _cx: &mut Context<Shell>) {}
    /// A plain key the window has, before its own (Esc, Enter): whether it took it.
    fn key(_g: &mut Shell, _e: &KeyDownEvent, _window: &mut Window, _cx: &mut Context<Shell>) -> bool {
        false
    }
    /// Whether it's holding the keys for itself (a shortcut being recorded): no Esc or arrows.
    fn holds_keys(_g: &Shell) -> bool {
        false
    }
    /// Whether the arrow keys walk the sidebar from what has the focus now (its own fields).
    fn arrows_free(_g: &Shell, _window: &Window, _cx: &App) -> bool {
        false
    }
    /// Esc: what it's asking put away (whether there was something), before nami's own steps.
    fn back_asking(_g: &mut Shell, _cx: &mut Context<Shell>) -> bool {
        false
    }
    /// Esc, once nami's own steps are taken: one of its own (whether there was one).
    fn back_last(_g: &mut Shell, _cx: &mut Context<Shell>) -> bool {
        false
    }

    /// Above the page, before its title (the way back to General).
    fn above(_g: &Shell, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// Over the whole window, dimming it (a sheet of its own pages').
    fn overlay(_g: &Shell, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// Over the page, under the toolbar (Keep these display settings?).
    fn banner(_g: &Shell, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// Whether the page showing has a row for the setting at `path` (its line goes under it).
    fn has_row(_g: &Shell, _path: &[String], _cx: &App) -> bool {
        false
    }
    /// Developer mode: whether the page showing takes effect as it's changed (no footer).
    fn quiet_footer(_g: &Shell, _cx: &App) -> bool {
        false
    }
    /// For `nami-gui-status`: whether its page and the Overview's tiles are read, and its Wi-Fi password field.
    fn status(_g: &Shell, _cx: &App) -> (bool, bool, &'static str) {
        (false, false, "none")
    }

    /// `NAMI_PAGE_TIMES=1`: its page's name, and the parts it shows, each there or not yet.
    fn timed(_g: &Shell, page: Self::Page, _cx: &App) -> (String, Vec<(&'static str, bool)>) {
        (format!("{page:?}"), Vec::new())
    }

    /// What it's writing to the person's file now (a reload waits for it).
    fn writing() -> bool {
        false
    }
    fn reloaded(_g: &mut Shell, _cx: &mut Context<Shell>) {}
    fn locked(_g: &mut Shell) {}
    fn after_run(_g: &mut Shell, _cx: &mut Context<Shell>) {}
    fn after_job(_g: &mut Shell) {}
    /// A setting at `path` and its value, as its row says them (History).
    fn in_words(_path: &[String], _value: &str) -> Option<(&'static str, String)> {
        None
    }
}

#[cfg_attr(feature = "namios", allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nothing {}

#[cfg_attr(feature = "namios", allow(dead_code))]
pub struct Plain;

impl Os for Plain {
    type State = ();
    type Page = Nothing;
    type Line = Nothing;

    fn state(_: &mut Context<Shell>) {}
    fn title(_: &Shell, page: Nothing, _: &App) -> Option<String> {
        match page {}
    }
    fn render(_: &mut Shell, page: Nothing, _: &mut Context<Shell>) -> Div {
        match page {}
    }
    fn widest(page: Nothing) -> f32 {
        match page {}
    }
    fn line_row(_: &Shell, line: Nothing, _: &mut Context<Shell>) -> AnyElement {
        match line {}
    }
}

/// The system nami-gui is built for: namiOS's Settings with the `namios` feature, nami's own
/// window without it.
#[cfg(feature = "namios")]
pub type Active = crate::namios::Namios;
#[cfg(not(feature = "namios"))]
pub type Active = Plain;

pub fn page_named(name: &str) -> Option<Page> {
    Active::page_named(name)
}
