//! Apps' Get Apps (Discover, inside): nami as a store. One search for apps and command-line tools, the kinds to look
//! through, today's app and the most used. An app's page opens from any of them (explore.rs).

use gpui::prelude::*;
use crate::look::Press;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, ParentElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;

use super::explore::{self, KINDS};
use crate::nami::{Found, Origin};
use crate::ui::{app_icon, app_row_picking, color, filter, filters, ink, sheet};
use crate::Shell;

const POPULAR: usize = 8;
const MAC_WINDOWS: &str = "Apps with a window install too. nami adds them to Applications, in a folder named nami Apps, so you can open them from Spotlight, the Dock or Finder.";
pub const MAC_CASKS: &str = "From Homebrew's casks. nami downloads each app from its developer, checks it, and adds it to Applications, in nami Apps. macOS asks before you open it the first time.";
const PAGE: usize = 24;
/// The sources a search's results can be narrowed to, on this computer (Homebrew and the App Store on a
/// Mac, Flathub on Linux, and the AUR where nami builds its packages).
pub fn sources() -> Vec<Origin> {
    if crate::look::MAC {
        vec![Origin::Nixpkgs, Origin::Homebrew, Origin::AppStore, Origin::Community]
    } else if crate::nami::aur_here() {
        vec![Origin::Nixpkgs, Origin::Flathub, Origin::Community, Origin::Aur]
    } else {
        vec![Origin::Nixpkgs, Origin::Flathub, Origin::Community]
    }
}

/// What's said under the AUR's packages, where they are.
pub const AUR_SAID: &str = "Each AUR package is built on this computer from its PKGBUILD, which nami hasn't reviewed.";

/// A search's results as one list, in nami's order (the catalog's, then Flathub's or
/// Homebrew's, then the community's, then the AUR's), narrowed to one source when one is
/// picked. nami's own apps count as nixpkgs': the catalog has both. The AUR's come last: an
/// AUR package of a name the others have is left out (nami search leaves it out too).
/// With every source, a program from more than one (`same`) is one row, where the first of
/// its packages is, the recommended one's: nixpkgs', Flathub's, Homebrew's, the AUR's. With
/// one source, each package is a row of its own, its other sources on its page.
pub fn one_list(found: &[Found], more: &[Found], aur: &[Found], source: Option<Origin>) -> Vec<Found> {
    let list = each_source(found, more, aur, source);
    if source.is_some() {
        return list.into_iter().map(apart).collect();
    }
    crate::nami::one_each(list, |f| (f.attr.as_str(), f.same.as_slice()))
}

/// A package shown as itself alone: its program's other sources kept for its page.
fn apart(mut f: Found) -> Found {
    for s in std::mem::take(&mut f.same) {
        if s != f.attr && !f.also.contains(&s) {
            f.also.push(s);
        }
    }
    f
}

/// A program's row: each mark opens its page from that source.
pub fn pick_of(f: &Found, cx: &mut Context<Shell>) -> Option<crate::ui::Pick> {
    (f.same.len() > 1).then(|| {
        let (me, f) = (cx.entity().downgrade(), f.clone());
        std::rc::Rc::new(move |a: &str, _: &mut gpui::Window, cx: &mut gpui::App| {
            let (other, a) = (explore::other_source(&f, a), a.to_string());
            let _ = me.update(cx, |this, cx| explore::open(this, Some(other), a, cx));
        }) as crate::ui::Pick
    })
}

/// Flathub's or the AUR's shown apart, less the programs `shown` has already.
pub fn not_shown(list: Vec<Found>, shown: &[Found]) -> Vec<Found> {
    let programs: std::collections::HashSet<&String> = shown.iter().filter(|f| f.same.len() > 1).filter_map(|f| f.same.first()).collect();
    list.into_iter().filter(|f| !(f.same.len() > 1 && f.same.first().is_some_and(|p| programs.contains(p)))).collect()
}

fn each_source(found: &[Found], more: &[Found], aur: &[Found], source: Option<Origin>) -> Vec<Found> {
    let (community, catalog): (Vec<&Found>, Vec<&Found>) = found.iter().partition(|f| f.community());
    let named = |f: &Found| f.attr.rsplit(':').next().unwrap_or(&f.attr).to_lowercase();
    let taken: std::collections::HashSet<String> = found.iter().chain(more).map(named).collect();
    let aur = aur.iter().filter(|f| !taken.contains(&named(f)));
    let all = catalog.into_iter().chain(more).chain(community).chain(aur);
    let of = |f: &Found| match f.origin() {
        Origin::Nami => Origin::Nixpkgs,
        o => o,
    };
    all.filter(|f| source.is_none_or(|s| of(f) == s)).cloned().collect()
}

/// The most of a search's results shown; with every source, the AUR's best few after them
/// (as `nami search` on a terminal shows them), however many the others are.
const RESULTS: usize = 24;
const AUR_AFTER: usize = 5;

pub fn shown(list: Vec<Found>, every_source: bool) -> Vec<Found> {
    if !every_source {
        return list.into_iter().take(RESULTS).collect();
    }
    let (aur, others): (Vec<Found>, Vec<Found>) = list.into_iter().partition(Found::aur);
    others.into_iter().take(RESULTS).chain(aur.into_iter().take(AUR_AFTER)).collect()
}

pub fn search_field(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let keys = if crate::look::MAC { "⌘F" } else if g.mac_keys() { "Super F" } else { "Ctrl F" };
    g.search.update(cx, |s, _| s.bare = true);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(px(40.))
        .px(px(14.))
        .rounded(crate::look::round(11.))
        .bg(rgb(color::panel()))
        .border_1()
        .border_color(ink(0x24))
        .child(crate::icons::glyph("search", 16., color::muted()))
        .child(div().flex_1().min_w_0().child(g.search.clone()))
        .child(div().flex_none().px(px(8.)).py(px(1.)).rounded(crate::look::round(6.)).border_1().border_color(ink(0x28)).text_size(px(text::META)).text_color(rgb(color::muted())).child(keys))
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    if g.explore.app.is_some() {
        return explore::app_page(g, cx);
    }
    // (Apps' Get Apps: its head, then the search.)
    let page = div().flex().flex_col().gap(px(22.)).pt(px(20.)).child(super::apps_header(false, cx)).child(search_field(g, cx)).children(explore::offline_note());
    if g.text(&g.search, cx).chars().count() >= 2 {
        return page.child(results(g, cx));
    }
    // A Mac's catalog doesn't sort apps into kinds yet.
    if crate::look::MAC {
        return page.child(browse(g, cx));
    }
    page.child(kinds(g, cx)).child(browse(g, cx))
}

fn kinds(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let kind = g.explore.kind;
    let all = g.explore.all;
    let row = std::iter::once((None, "Featured")).chain(KINDS.iter().map(|(k, n)| (Some(*k), *n))).enumerate().map(|(i, (k, name))| {
        filter(ElementId::NamedInteger("kind".into(), i as u64), name, kind == k && !(k.is_none() && all), true).on_click(cx.listener(move |this, _, _, cx| {
            this.explore.kind = k;
            this.explore.all = false;
            this.explore.shown = PAGE;
            explore::load(this, cx);
            cx.notify();
        }))
    });
    // One line, as on a Mac: in a narrow window it slides, faded where there's more.
    let about = crate::fit::pills_about(std::iter::once("Featured").chain(KINDS.iter().map(|(_, n)| *n)));
    crate::fit::sliding("kinds", &g.explore.kinds_scroll, rgb(color::grouped()), about, div().flex().child(filters(true).children(row)))
}

fn tile(g: &Shell, id: &str, n: usize, f: &Found, cx: &mut Context<Shell>) -> gpui::Stateful<Div> {
    let action = explore::action_of(g, ElementId::NamedInteger(format!("{id}-add").into(), n as u64), f, cx);
    let (found, attr) = (f.clone(), f.attr.clone());
    div()
        .id(ElementId::NamedInteger(id.to_string().into(), n as u64))
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(12.))
        .min_w_0()
        .rounded(crate::look::round(13.))
        .bg(rgb(color::panel()))
        .border_1()
        .border_color(ink(0x14))
        .cursor_pointer()
        .press_row()
        .child(app_icon(f, 44.))
        .child(
            div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                .child(
                    div().flex().items_center().gap(px(6.)).min_w_0()
                        .child(div().flex_none().max_w_full().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).truncate().child(f.name()))
                        .child(crate::ui::marks(&format!("{id}-{n}"), f)),
                )
                .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).truncate().child(explore::line_of_app(g, ElementId::NamedInteger(format!("{id}-line").into(), n as u64), f, false, cx))),
        )
        // The button keeps its size; the name gives way.
        .child(div().flex_none().child(action))
        .on_click(cx.listener(move |this, _, _, cx| explore::open(this, Some(found.clone()), attr.clone(), cx)))
}

/// Today's app, big. Side by side where there's room; in a narrow window the icon's band above.
fn hero(f: &Found, cx: &mut Context<Shell>) -> gpui::Stateful<Div> {
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let (ground, side) = if dark { (0x232a38, 0x2c3546) } else { (0x1f2633, 0x2a3344) };
    let (found, attr) = (f.clone(), f.attr.clone());
    let stacked = crate::fit::narrower(600.);
    let words = div()
        .flex_1()
        .min_w_0()
        .px(px(if stacked { 22. } else { 32. }))
        .py(px(if stacked { 20. } else { 28. }))
        .flex()
        .flex_col()
        .justify_end()
        .gap(px(6.))
        .child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xaab4c8)).child("Today's App"))
        // Its whole name, wrapping to two lines rather than cut short.
        .child(div().text_size(px(text::TITLE)).line_height(px(32.)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xffffff)).line_clamp(2).text_ellipsis().child(f.name()))
        .child(div().text_size(px(text::SECTION)).line_height(px(21.)).text_color(rgb(0xc9d0dc)).line_clamp(if stacked { 3 } else { 2 }).text_ellipsis().child(f.line()));
    let side = div().flex_none().bg(rgb(side)).flex().items_center().justify_center();
    let side = if stacked { side.w_full().h(px(148.)).child(app_icon(f, 88.)) } else { side.w(px((crate::fit::page() * 0.36).min(300.))).h_full().child(app_icon(f, 112.)) };
    div()
        .id("hero")
        .flex()
        .when(stacked, |d| d.flex_col())
        .when(!stacked, |d| d.h(px(216.)))
        .rounded(crate::look::round(16.))
        .overflow_hidden()
        .bg(rgb(ground))
        .cursor_pointer()
        .press()
        .children(if stacked { [side, words] } else { [words, side] })
        .on_click(cx.listener(move |this, _, _, cx| explore::open(this, Some(found.clone()), attr.clone(), cx)))
}

fn tool_link(name: &'static str, after: &'static str, cx: &mut Context<Shell>) -> Div {
    div().flex().child(crate::ui::link(ElementId::Name(format!("try-{name}").into()), name).font_family("Geist Mono").on_click(cx.listener(move |this, _, window, cx| {
        this.search.update(cx, |s, cx| s.set(cx, name));
        window.focus(&gpui::Focusable::focus_handle(this.search.read(cx), cx), cx);
    }))).child(after)
}

fn browse(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    explore::load(g, cx);
    let kind = g.explore.kind;
    let shown = g.explore.shown.max(PAGE);
    let list = g.explore.list.as_ref().filter(|(k, _)| *k == kind).map(|(_, l)| l.clone());
    let mut out = div().flex().flex_col().gap(px(22.));
    let grid = |tiles: Vec<gpui::Stateful<Div>>| crate::fit::grid(crate::fit::APP_TILE, 12., 4).children(tiles);
    match list {
        Some(Ok(list)) if kind.is_none() && !g.explore.all => {
            explore::feature(g, &list, cx);
            if let Some(f) = g.explore.featured.clone() {
                out = out.child(hero(&f, cx));
            }
            // Whole rows only: six in three columns, eight in four.
            let cols = crate::fit::columns(crate::fit::APP_TILE, 12., 4);
            let shown = POPULAR / cols * cols;
            let tiles: Vec<_> = list.iter().take(shown).enumerate().map(|(n, f)| tile(g, "top", n, f, cx)).collect();
            // A Mac's: well-known casks, then tools, all shown (nami::MAC_POPULAR_APPS and MAC_POPULAR).
            let mac = crate::look::MAC;
            if mac {
                let apps: Vec<_> = list.iter().filter(|f| f.cask()).enumerate().map(|(n, f)| tile(g, "top-app", n, f, cx)).collect();
                if !apps.is_empty() {
                    out = out.child(
                        div().flex().flex_col().gap(px(12.))
                            .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child("Popular Apps"))
                            .child(grid(apps))
                            .child(crate::ui::quiet(MAC_CASKS)),
                    );
                }
            }
            let tiles = if mac { list.iter().filter(|f| !f.cask()).enumerate().map(|(n, f)| tile(g, "top", n, f, cx)).collect() } else { tiles };
            out = out.child(
                div().flex().flex_col().gap(px(12.))
                    .child(
                        div().flex().items_center().justify_between()
                            .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(if mac { "Popular Tools" } else { "Popular" }))
                            .when(!mac, |d| d.child(crate::ui::link("see-all", "See All").text_size(px(text::CALLOUT)).on_click(cx.listener(|this, _, _, cx| {
                                this.explore.all = true;
                                this.explore.shown = PAGE;
                                cx.notify();
                            })))),
                    )
                    .child(grid(tiles)),
            );
            out = out.child(
                sheet().flex().items_center().gap(px(14.)).px(px(18.)).py(px(14.))
                    .child(crate::icons::glyph("terminal", 20., color::muted()))
                    .child(
                        div().flex_1().min_w_0().flex().flex_wrap().items_center().gap(px(4.)).text_size(px(text::BODY)).text_color(rgb(color::text()))
                            .child(if mac { "Search nixpkgs for the tools you use, like" } else { "Command-line tools too. Search for" })
                            .child(tool_link("ripgrep", ",", cx))
                            .child(tool_link("nodejs", "", cx))
                            .child("or")
                            .child(tool_link("python3", if mac { "." } else { "," }, cx))
                            .when(!mac, |d| d.child("in any version.")),
                    ),
            );
            if mac {
                out = out.child(crate::look::footnote(MAC_WINDOWS));
            }
            // People's packages, by kind.
            out = out.children(super::community::featured(g, cx));
        }
        Some(Ok(list)) => {
            let title = if kind.is_none() { "Popular" } else { KINDS.iter().find(|(k, _)| Some(*k) == kind).map_or("", |(_, n)| *n) };
            let n = shown.min(list.len());
            let tiles: Vec<_> = list[..n].iter().enumerate().map(|(i, f)| tile(g, "kind-app", i, f, cx)).collect();
            out = out.child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(title)).child(grid(tiles));
            if list.len() > n {
                out = out.child(div().flex().child(crate::ui::grey("more-apps", "Show More").on_click(cx.listener(|this, _, _, cx| {
                    this.explore.shown = this.explore.shown.max(PAGE) + PAGE;
                    cx.notify();
                }))));
            }
        }
        Some(Err(why)) => out = out.child(super::failed("explore-again", "Couldn't load the apps.", why, |this: &mut Shell, cx| {
            this.explore.list = None;
            explore::load(this, cx);
        }, cx)),
        None => out = out.child(super::looking("explore-looking")),
    }
    out
}

fn results(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let words = g.text(&g.search, cx);
    let rows = |g: &Shell, id: &'static str, found: Vec<Found>, cx: &mut Context<Shell>| -> Div {
        let rows: Vec<AnyElement> = found.into_iter().enumerate().map(|(n, f)| {
            let action = explore::action_of(g, ElementId::NamedInteger(format!("{id}-add").into(), n as u64), &f, cx);
            let line = explore::line_of_app(g, ElementId::NamedInteger(format!("{id}-line").into(), n as u64), &f, false, cx);
            let (found, attr) = (f.clone(), f.attr.clone());
            app_row_picking(ElementId::NamedInteger(id.into(), n as u64), &f, Some(line), action, pick_of(&f, cx))
                .rounded(crate::look::round(0.))
                .px(px(16.))
                .py(px(10.))
                .when(n > 0, |r| r.border_t_1().border_color(ink(0x10)))
                .on_click(cx.listener(move |this, _, _, cx| explore::open(this, Some(found.clone()), attr.clone(), cx)))
                .into_any_element()
        }).collect();
        sheet().flex().flex_col().children(rows)
    };
    let mut out = div().flex().flex_col().gap(px(12.));
    // One list, each with its source's mark; narrowed to one source when one's picked.
    let more = g.found_flathub.clone().filter(|(w, _)| *w == words).map(|(_, f)| f).unwrap_or_default();
    let aur = g.found_aur.clone().filter(|(w, _)| *w == words).map(|(_, f)| f).unwrap_or_default();
    let source = g.explore.source;
    let picker = |cx: &mut Context<Shell>| {
        let pill = |n: u64, label: &'static str, on: Option<Origin>, cx: &mut Context<Shell>| {
            crate::ui::filter(ElementId::NamedInteger("source".into(), n), label, source == on, false).on_click(cx.listener(move |this, _, _, cx| {
                this.explore.source = on;
                cx.notify();
            }))
        };
        let mut pills = crate::ui::filters(false).child(pill(0, "All", None, cx));
        for (n, o) in sources().into_iter().enumerate() {
            pills = pills.child(pill(n as u64 + 1, o.name(), Some(o), cx));
        }
        div().flex().items_center().gap(px(10.)).child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Source")).child(pills)
    };
    match g.found.clone() {
        Some((q, Ok(found))) => {
            let list = shown(one_list(&found, &more, &aur, source), source.is_none());
            let aur_shown = list.iter().any(Found::aur);
            out = out.child(picker(cx));
            out = if list.is_empty() { out.child(super::community::nothing_found(&q, source)) } else { out.child(rows(g, "found", list, cx)) };
            if aur_shown {
                out = out.child(crate::ui::quiet(AUR_SAID).text_size(px(text::META)));
            }
            // Flathub's (or Homebrew's) come a moment later: said under them, where they are.
            if !more.is_empty() && source.is_none_or(|s| s == Origin::Flathub || s == Origin::Homebrew) {
                out = out.child(crate::ui::quiet(if crate::look::MAC { MAC_CASKS } else { "Flathub's packages are published by their developers. Each runs in its own sandbox, and is installed only for you." }).text_size(px(text::META)));
            }
        }
        Some((_, Err(why))) => {
            out = out.child(super::failed("search-again", "Couldn't search the catalog.", why, |g: &mut Shell, cx| {
                g.found = None;
                super::apps::search_changed(g, cx);
            }, cx))
        }
        None => out = out.child(super::looking("search-looking")),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(v: serde_json::Value) -> Found {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_aurs_come_last_and_none_of_a_name_the_others_have() {
        let catalog = vec![found(serde_json::json!({ "attr": "spotify", "app": true })), found(serde_json::json!({ "attr": "github:ada/p/packages/spot", "source": "community" }))];
        let flathub = vec![found(serde_json::json!({ "attr": "flathub:com.spotify.Client", "source": "flathub" }))];
        let aur = vec![found(serde_json::json!({ "attr": "aur:spotify", "source": "aur" })), found(serde_json::json!({ "attr": "aur:spotifast-bin", "source": "aur" }))];
        let attrs = |l: Vec<Found>| l.into_iter().map(|f| f.attr).collect::<Vec<_>>();
        assert_eq!(attrs(one_list(&catalog, &flathub, &aur, None)), ["spotify", "flathub:com.spotify.Client", "github:ada/p/packages/spot", "aur:spotifast-bin"]);
        assert_eq!(attrs(one_list(&catalog, &flathub, &aur, Some(Origin::Aur))), ["aur:spotifast-bin"]);
        assert!(one_list(&catalog, &[], &[], Some(Origin::Aur)).is_empty());
        // With every source, the AUR's best few come after however many the others are.
        let many: Vec<Found> = (0..30).map(|n| found(serde_json::json!({ "attr": format!("app{n}") }))).collect();
        let aurs: Vec<Found> = (0..9).map(|n| found(serde_json::json!({ "attr": format!("aur:x{n}"), "source": "aur" }))).collect();
        let all = shown(one_list(&many, &[], &aurs, None), true);
        assert_eq!((all.len(), all[23].attr.as_str(), all[24].attr.as_str(), all[28].attr.as_str()), (29, "app23", "aur:x0", "aur:x4"));
        assert_eq!(shown(one_list(&many, &[], &aurs, Some(Origin::Aur)), false).len(), 9);
    }

    /// `nami search`'s answers for "spotify", as it gives them with namios.dev's file (its
    /// lines of spotify and spotify-soloist): nixpkgs' spotify, Flathub's and the AUR's are one
    /// program; spotify-player, spotifyd, spotify-soloist and a -git build are their own.
    fn spotify() -> (Vec<Found>, Vec<Found>, Vec<Found>) {
        let program = serde_json::json!(["spotify", "flathub:com.spotify.Client", "aur:spotify"]);
        let catalog = vec![
            found(serde_json::json!({ "attr": "spotify", "app": true, "title": "Spotify", "same": program })),
            found(serde_json::json!({ "attr": "spotify-player" })),
            found(serde_json::json!({ "attr": "spotifyd" })),
        ];
        let flathub = vec![found(serde_json::json!({ "attr": "flathub:com.spotify.Client", "source": "flathub", "title": "Spotify", "same": program }))];
        let aur = vec![
            found(serde_json::json!({ "attr": "aur:spotify-git", "source": "aur" })),
            found(serde_json::json!({ "attr": "aur:spotify-soloist-bin", "source": "aur" })),
            found(serde_json::json!({ "attr": "aur:spotify", "source": "aur", "same": program })),
        ];
        (catalog, flathub, aur)
    }

    #[test]
    fn a_program_from_more_than_one_source_is_one_row_the_recommended_ones() {
        let (catalog, flathub, aur) = spotify();
        let attrs = |l: &[Found]| l.iter().map(|f| f.attr.clone()).collect::<Vec<_>>();
        let all = one_list(&catalog, &flathub, &aur, None);
        assert_eq!(attrs(&all), ["spotify", "spotify-player", "spotifyd", "aur:spotify-git", "aur:spotify-soloist-bin"]);
        assert_eq!(all[0].same, ["spotify", "flathub:com.spotify.Client", "aur:spotify"]);
        assert!(all[1..].iter().all(|f| f.same.is_empty()));
        // Its page offers each source, nixpkgs' first, the AUR's last.
        assert_eq!(explore::sources_of(&all[0]), ["spotify", "flathub:com.spotify.Client", "aur:spotify"]);
        let aurs = explore::other_source(&all[0], "aur:spotify");
        assert_eq!((aurs.attr.as_str(), aurs.aur(), explore::sources_of(&aurs)), ("aur:spotify", true, vec!["spotify".to_string(), "flathub:com.spotify.Client".into(), "aur:spotify".into()]));
        // Found by Flathub's alone: Flathub's row, with each mark.
        let only = one_list(&[], &flathub, &aur[2..], None);
        assert_eq!((attrs(&only), only[0].same.len()), (vec!["flathub:com.spotify.Client".to_string()], 3));
        // The recommended one, later in the list, takes the row where the first was.
        let later = crate::nami::one_each(vec![flathub[0].clone(), catalog[1].clone(), catalog[0].clone()], |f| (f.attr.as_str(), f.same.as_slice()));
        assert_eq!(attrs(&later), ["spotify", "spotify-player"]);
        // One source picked: its packages as ever, each its own row, the others on its page.
        let flat = one_list(&catalog, &flathub, &aur, Some(Origin::Flathub));
        assert_eq!((attrs(&flat), flat[0].same.is_empty()), (vec!["flathub:com.spotify.Client".to_string()], true));
        assert_eq!(explore::sources_of(&flat[0]), ["spotify", "flathub:com.spotify.Client", "aur:spotify"]);
        assert_eq!(attrs(&one_list(&catalog, &flathub, &aur, Some(Origin::Nixpkgs))), ["spotify", "spotify-player", "spotifyd"]);
        // Without the file nothing's one program.
        let bare = |l: &[Found]| l.iter().cloned().map(|mut f| { f.same.clear(); f }).collect::<Vec<_>>();
        assert_eq!(attrs(&one_list(&bare(&catalog), &bare(&flathub), &bare(&aur), None)), ["spotify", "spotify-player", "spotifyd", "flathub:com.spotify.Client", "aur:spotify-git", "aur:spotify-soloist-bin"]);
        // In Apps, Flathub's and the AUR's lists leave out what the catalog's rows are.
        assert_eq!(attrs(&not_shown(aur.clone(), &catalog)), ["aur:spotify-git", "aur:spotify-soloist-bin"]);
        assert_eq!(attrs(&not_shown(flathub.clone(), &catalog[1..])), ["flathub:com.spotify.Client"]);
    }
}
