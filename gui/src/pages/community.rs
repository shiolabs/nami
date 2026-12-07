//! Community recipes: packages from people's repos on GitHub, listed (built and checked by the
//! index) but not reviewed by nami. Discover shows them by kind; installing one asks first,
//! with what it does (`nami recipe show`); its page offers a copy to change (`nami recipe fork`).

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, ParentElement, Stateful, Styled, div, rgb};
use serde_json::json;

use super::explore::{self, Target};
use crate::look::{Press, px, text};
use crate::nami::{self, CommunityInfo, Found, Recipe};
use crate::ui::{app_icon, color};
use crate::Shell;

/// Installing a community recipe, asked: what it does, once nami has read it.
#[derive(Clone)]
pub struct Asking {
    pub attr: String,
    pub name: String,
    pub target: Target,
    pub shown: Option<Result<Recipe, String>>,
}

/// A copy to change being made (None), or made: its folder, or why not.
#[derive(Clone)]
pub struct Copying {
    pub attr: String,
    pub done: Option<Result<String, String>>,
}

/// Discover's groups of community recipes: (kind, heading).
pub const KINDS: [(&str, &str); 4] = [("self-hosting", "Self-Hosting"), ("shell", "Shell and Terminal"), ("developer", "Developer Tools"), ("newer", "Newer Than nixpkgs")];

/// The line under Community Recipes' heading, and over their search results.
pub const SAID: &str = "Shared on GitHub. nami builds and tests each one automatically, but doesn't review them.";

/// Said on its page and in the question: where it's from, and that nami hasn't reviewed it.
pub fn trust_line(listed: bool) -> &'static str {
    if listed { "A community recipe. nami builds and tests it automatically, but hasn't reviewed it." } else { "Not in the community list. nami hasn't tested or reviewed it." }
}

/// Whether installing it goes into system.nami.yaml.
fn for_system(g: &Shell, t: &Target) -> bool {
    t.file.is_some() && t.file == g.file(true)
}

// ---- Discover ----

/// Every listed recipe, asked once, for Discover.
pub fn load(g: &mut Shell, cx: &mut Context<Shell>) {
    if g.explore.community.is_some() || g.explore.community_loading {
        return;
    }
    g.explore.community_loading = true;
    Shell::later(cx, nami::community_list, |g, found, _| {
        g.explore.community_loading = false;
        g.explore.community = Some(found);
    });
}

/// The recipes in each of `KINDS`, up to `per` each, each recipe once (in its first kind).
pub fn grouped(all: &[Found], per: usize) -> Vec<(&'static str, Vec<Found>)> {
    let mut shown: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for (kind, title) in KINDS {
        let these: Vec<Found> = all
            .iter()
            .filter(|f| !shown.contains(&f.attr.as_str()) && f.community.as_ref().is_some_and(|c| c.kinds.iter().any(|k| k == kind)))
            .take(per)
            .cloned()
            .collect();
        shown.extend(all.iter().filter(|f| these.iter().any(|t| t.attr == f.attr)).map(|f| f.attr.as_str()));
        if !these.is_empty() {
            out.push((title, these));
        }
    }
    out
}

/// The small labels on a recipe's card: what it is, and where it runs.
pub fn chips(c: &CommunityInfo) -> Vec<String> {
    let mut out = Vec::new();
    if !c.services.is_empty() {
        out.push("Service".to_string());
    }
    if c.mac_and_linux() {
        out.push("Mac + Linux".to_string());
    }
    out
}

/// A recipe newer than nixpkgs': its version, and nixpkgs' (each shown with its source's mark).
pub fn newer(c: &CommunityInfo, version: &str) -> Option<(String, String)> {
    let was = c.catalog_version.clone().filter(|w| !w.is_empty() && w != version && c.kinds.iter().any(|k| k == "newer"))?;
    (!version.is_empty()).then(|| (version.to_string(), was))
}

/// Two versions side by side, each with where it's from: GitHub's 15.1, nixpkgs' 14.1.
fn versions_chip(key: &str, ours: String, theirs: String) -> Div {
    let mark = |id: String, origin: nami::Origin| crate::icons::source_mark(ElementId::Name(id.into()), origin.mark(), origin.said(), 11., color::muted());
    div().flex_none().h(px(20.)).px(px(7.)).flex().items_center().gap(px(4.)).rounded(px(5.)).bg(color::push()).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted()))
        .child(mark(format!("v-gh-{key}"), nami::Origin::GitHub))
        .child(ours)
        .child(div().pl(px(4.)).child(mark(format!("v-nix-{key}"), nami::Origin::Nixpkgs)))
        .child(theirs)
}

pub fn chip(label: String) -> Div {
    div().flex_none().h(px(20.)).px(px(7.)).flex().items_center().rounded(px(5.)).bg(color::push()).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child(label)
}

fn stars(n: u64) -> Div {
    div().flex().flex_none().items_center().gap(px(3.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::icons::glyph("star", 12., color::muted())).child(n.to_string())
}

/// A recipe's card: its icon, name and repo, what it is, its labels, and Get.
fn card(g: &Shell, id: &str, n: usize, f: &Found, cx: &mut Context<Shell>) -> Stateful<Div> {
    let action = explore::action_of(g, ElementId::NamedInteger(format!("{id}-add").into(), n as u64), f, cx);
    let c = f.community.clone().unwrap_or_default();
    let (found, attr) = (f.clone(), f.attr.clone());
    div()
        .id(ElementId::NamedInteger(id.to_string().into(), n as u64))
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(14.))
        .min_w_0()
        .rounded(px(crate::look::shape::CARD))
        .border_1()
        .border_color(color::hairline())
        .bg(rgb(color::panel()))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::hover_pill()))
        .child(
            div().flex().items_center().gap(px(12.)).min_w_0()
                .child(app_icon(f, 44.))
                .child(
                    div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                        .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).truncate().child(f.name()))
                        .child(
                            div().flex().items_center().gap(px(6.)).min_w_0()
                                .child(crate::icons::source_mark(ElementId::Name(format!("src-{id}-{n}").into()), "github", "From GitHub", 12., color::muted()))
                                .child(div().min_w_0().truncate().text_size(px(text::META)).text_color(rgb(color::muted())).child(c.repo.clone()))
                                .child(stars(c.stars)),
                        ),
                )
        )
        .child(div().h(px(36.)).text_size(px(text::META)).line_height(px(18.)).text_color(rgb(color::muted())).line_clamp(2).text_ellipsis().child(f.line()))
        // Its labels, and Get at the end of the same line, so the name and repo have the room.
        .child(
            div().flex().items_center().gap(px(8.))
                .child(
                    div().flex_1().min_w_0().flex().flex_wrap().gap(px(5.))
                        .children(chips(&c).into_iter().map(chip))
                        .children(newer(&c, &f.version).map(|(ours, theirs)| versions_chip(&format!("{id}-{n}"), ours, theirs))),
                )
                .child(div().flex_none().child(action)),
        )
        .on_click(cx.listener(move |this, _, _, cx| explore::open(this, Some(found.clone()), attr.clone(), cx)))
}

/// Discover's community recipes: a few of each kind. Nothing while they're asked for, or when
/// this nami has none to show.
pub fn featured(g: &mut Shell, cx: &mut Context<Shell>) -> Option<Div> {
    load(g, cx);
    let all = g.explore.community.clone()?.ok().filter(|l| !l.is_empty())?;
    let cols = crate::fit::columns(crate::fit::APP_TILE, 12., 3);
    let per = if cols >= 3 { 3 } else { 2 };
    let mut out = div().flex().flex_col().gap(px(12.)).child(
        div().pt(px(6.)).flex().flex_col().gap(px(2.))
            .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("From the Community"))
            .child(trust_note_said(SAID)),
    );
    for (r, (title, these)) in grouped(&all, per).into_iter().enumerate() {
        let id = format!("community-{r}");
        let cards: Vec<_> = these.iter().enumerate().map(|(n, f)| card(g, &id, n, f, cx)).collect();
        out = out
            .child(div().pt(px(6.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child(title.to_uppercase()))
            .child(crate::fit::grid(crate::fit::APP_TILE, 12., 3).children(cards));
    }
    Some(out)
}

/// Said where a search found nothing at all.
pub fn nothing_found(q: &str) -> Div {
    div().flex().flex_col().items_center().gap(px(8.)).py(px(56.))
        .child(div().size(px(52.)).rounded_full().bg(color::push()).flex().items_center().justify_center().child(crate::icons::glyph("search", 22., color::muted())))
        .child(div().pt(px(6.)).text_size(px(text::HEADLINE)).font_weight(FontWeight::SEMIBOLD).child(format!("No Results for “{q}”")))
        .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Check the spelling, or try a different search."))
}

// ---- What it does ----

/// The sites a recipe downloads from: github.com for its release's tarball.
fn hosts(urls: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for u in urls {
        let host = u.split("://").nth(1).unwrap_or(u).split('/').next().unwrap_or_default().to_string();
        if !host.is_empty() && !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

/// "a", "a and b", "a, b and c".
fn and_list(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a recipe does, a line each with its glyph: built here, downloads, services, files,
/// groups, the rest; and, in system.nami.yaml, that it runs as root.
pub fn facts(r: &Recipe) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if r.builds {
        out.push(("hammer", match &r.build_system {
            Some(b) => format!("Built on this computer, with {b}"),
            None => "Built on this computer".into(),
        }));
    }
    let from = hosts(&r.downloads);
    if !from.is_empty() {
        out.push(("download", format!("Downloads from {}", and_list(&from))));
    }
    out.extend(r.services.iter().map(|s| ("server", format!("Starts {s}"))));
    out.extend(r.files.iter().map(|f| ("file", format!("Writes {f}"))));
    if !r.groups.is_empty() {
        let n = if r.groups.len() == 1 { "group" } else { "groups" };
        out.push(("people", format!("Sets up the {} {n}", and_list(&r.groups))));
    }
    if !r.other.is_empty() {
        out.push(("settings", format!("Also sets up {}", and_list(&r.other))));
    }
    if out.is_empty() {
        out.push(("package", "Installs the package, and sets nothing up".into()));
    }
    if r.as_root {
        let what = if r.services.is_empty() && r.files.is_empty() { "It runs" } else { "Its services and files run" };
        out.push(("shield", format!("Goes into system.nami.yaml, for everyone on this computer. {what} as root.")));
    }
    out
}

/// The same, from the community list alone (before `nami recipe show` has answered).
pub fn facts_listed(c: &CommunityInfo) -> Vec<(&'static str, String)> {
    let r = Recipe {
        builds: c.builds,
        downloads: c.downloads.clone(),
        services: c.services.clone(),
        other: c.sets_up.iter().filter(|k| !matches!(k.as_str(), "services" | "files" | "groups")).cloned().collect(),
        ..Default::default()
    };
    let mut out = facts(&r);
    if c.sets_up.iter().any(|k| k == "files") {
        out.insert(out.len().saturating_sub(usize::from(out.last().is_some_and(|(g, _)| *g == "package"))), ("file", "Writes files".into()));
    }
    if c.sets_up.iter().any(|k| k == "groups") {
        out.push(("people", "Sets up groups".into()));
    }
    out.retain(|(g, _)| *g != "package" || out_len_is_one(c));
    out
}

fn out_len_is_one(c: &CommunityInfo) -> bool {
    !c.builds && c.downloads.is_empty() && c.services.is_empty() && c.sets_up.is_empty()
}

/// The same, smaller: a recipe page's What It Sets Up, kept compact.
fn fact_line(glyph: &'static str, said: String) -> Div {
    div().flex().items_center().gap(px(8.)).min_w_0()
        .child(div().flex_none().size(px(20.)).rounded(px(5.)).bg(color::push()).flex().items_center().justify_center().child(crate::icons::glyph(glyph, 12., color::text())))
        .child(div().flex_1().min_w_0().text_size(px(text::CALLOUT)).line_height(px(18.)).child(crate::tip::cut(said)))
}

/// A fact's line: its glyph in a small round, then what it says.
fn fact_row(glyph: &'static str, said: String) -> Div {
    div().flex().items_center().gap(px(10.)).min_w_0()
        .child(div().flex_none().size(px(26.)).rounded(px(7.)).bg(color::push()).flex().items_center().justify_center().child(crate::icons::glyph(glyph, 14., color::text())))
        .child(div().flex_1().min_w_0().text_size(px(text::BODY)).line_height(px(19.)).child(said))
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// The note that says it's a community recipe, with an info glyph.
fn trust_note(listed: bool) -> Div {
    trust_note_said(trust_line(listed))
}

fn trust_note_said(said: &'static str) -> Div {
    div().flex().items_start().gap(px(8.)).text_size(px(text::CALLOUT)).line_height(px(18.)).text_color(rgb(color::muted()))
        .child(div().pt(px(1.)).child(crate::icons::glyph("info", 15., color::muted())))
        .child(div().flex_1().min_w_0().child(said))
}

// ---- The question before it's installed ----

/// Install pressed: ask first, with what nami reads in the recipe.
pub fn ask(g: &mut Shell, target: Target, attr: &str, cx: &mut Context<Shell>) {
    let system = for_system(g, &target);
    // Its folder's name: `fzf` for github:ada/nami-recipes/packages/fzf.
    let name = g.app_name(attr);
    g.explore.asking = Some(Asking { attr: attr.to_string(), name, target, shown: None });
    let (a, asked) = (attr.to_string(), attr.to_string());
    Shell::later(cx, move || nami::recipe_show(&a, system), move |g, shown, _| {
        if let Some(asking) = g.explore.asking.as_mut().filter(|x| x.attr == asked) {
            asking.shown = Some(shown);
        }
    });
    cx.notify();
}

/// Esc: puts the question away.
pub fn back(g: &mut Shell) -> bool {
    g.explore.asking.take().is_some()
}

/// Return: Install, the question's default, once nami has read the recipe.
pub fn enter(g: &mut Shell, cx: &mut Context<Shell>) -> bool {
    if !g.explore.asking.as_ref().is_some_and(|a| matches!(a.shown, Some(Ok(_)))) {
        return g.explore.asking.is_some();
    }
    install(g, cx);
    true
}

fn install(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(a) = g.explore.asking.take() else { return };
    explore::put(g, a.target, &a.attr, json!(a.attr), cx);
    cx.notify();
}

/// The question's title: which recipe, and from whose repo.
pub fn title(name: &str, repo: &str) -> String {
    match title_parts(name, repo) {
        (start, Some(end)) => format!("{start} {end}"),
        (start, None) => start,
    }
}

/// The title in two parts, the repo's kept on one line (a line never breaks at its slash).
fn title_parts(name: &str, repo: &str) -> (String, Option<String>) {
    if repo.is_empty() { (format!("Install the {name} recipe?"), None) } else { (format!("Install the {name} recipe from"), Some(format!("{repo}?"))) }
}

/// What's known of `attr` here (its page, a search, Discover's), for its icon.
fn known(g: &Shell, attr: &str) -> Option<Found> {
    let page = g.explore.app.iter().flat_map(|v| v.info.as_ref().and_then(|r| r.as_ref().ok()).into_iter().chain(v.first.as_ref()));
    let found = g.found.as_ref().and_then(|(_, r)| r.as_ref().ok()).into_iter().flatten();
    let listed = g.explore.community.as_ref().and_then(|r| r.as_ref().ok()).into_iter().flatten();
    page.chain(found).chain(listed).find(|f| f.attr == attr).cloned()
}

pub fn overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    use crate::look::button;
    let a = g.explore.asking.as_ref()?;
    let repo = match &a.shown {
        Some(Ok(r)) => r.repo.clone(),
        _ => a.attr.strip_prefix("github:").map(|r| r.split('/').take(2).collect::<Vec<_>>().join("/")).unwrap_or_default(),
    };
    let it = known(g, &a.attr).unwrap_or_else(|| serde_json::from_value(json!({ "attr": a.attr })).expect("a Found needs only its attr"));
    let mut card = div()
        .child(div().pb(px(4.)).child(app_icon(&it, 56.)))
        .child({
            let (start, end) = title_parts(&a.name, &repo);
            div().flex().flex_wrap().gap_x(px(5.)).text_size(px(text::HEADLINE)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(start).children(end.map(|e| div().whitespace_nowrap().child(e)))
        });
    let ready = matches!(a.shown, Some(Ok(_)));
    match &a.shown {
        None => {
            card = card.child(div().flex().items_center().gap(px(10.)).py(px(8.)).child(crate::motion::spinner("recipe-spin", 14., color::muted(), true)).child(crate::ui::quiet("Reading the recipe…")));
        }
        Some(Ok(r)) => {
            card = card
                .child(trust_note(r.listed))
                .child(div().mt(px(6.)).flex().flex_col().gap(px(8.)).children(facts(r).into_iter().map(|(glyph, said)| fact_row(glyph, said))));
            if !r.commit.is_empty() {
                card = card.child(div().mt(px(4.)).flex().items_center().gap(px(6.)).text_size(px(text::META)).text_color(rgb(color::faint())).child(crate::icons::glyph("git-commit", 13., color::faint())).child(format!("Commit {}", short(&r.commit))));
            }
        }
        Some(Err(why)) => card = card.child(crate::pages::trouble("recipe-failed", "Couldn't read the recipe.", why.clone(), cx)),
    }
    let buttons = div().flex().justify_end().gap(px(8.)).mt(px(10.))
        .child(button("recipe-cancel", "Cancel", false, true).on_click(cx.listener(|g, _, _, cx| {
            g.explore.asking = None;
            cx.notify();
        })))
        .child(button("recipe-install", "Install", true, ready).when(ready, |b| b.on_click(cx.listener(|g, _, _, cx| install(g, cx)))));
    Some(super::uninstall_nami::dialog("recipe-ask", "Install a community recipe", card.child(buttons), cx))
}

// ---- Its page ----

/// Lines shown of a recipe's file before Show All.
pub const SHOWN_LINES: usize = 20;

/// Its files in the order people read them: package.nami.yaml, checks.nami.yaml, the rest.
pub fn ordered(files: &std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    let rank = |n: &str| match n {
        "package.nami.yaml" => 0,
        "checks.nami.yaml" => 1,
        _ => 2,
    };
    let mut all: Vec<(String, String)> = files.iter().map(|(n, t)| (n.clone(), t.clone())).collect();
    all.sort_by(|(a, _), (b, _)| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    all
}

/// A file's lines to show, and how many more there are: all of them, or its first
/// SHOWN_LINES (a few more than that are shown whole, rather than hiding one or two).
pub fn lines_shown(text: &str, all: bool) -> (Vec<&str>, usize) {
    let lines: Vec<&str> = text.trim_end_matches('\n').lines().collect();
    if all || lines.len() <= SHOWN_LINES + 4 {
        return (lines, 0);
    }
    let more = lines.len() - SHOWN_LINES;
    (lines[..SHOWN_LINES].to_vec(), more)
}

/// One file, in the editor's colours, with its line numbers.
fn code(name: &str, text: &str, all: bool) -> (Div, usize) {
    use gpui::{HighlightStyle, StyledText, TextRun};
    let base = TextRun { len: 0, font: gpui::font("Geist Mono"), color: rgb(color::text()).into(), background_color: None, underline: None, strikethrough: None };
    let (lines, more) = lines_shown(text, all);
    let total = text.trim_end_matches('\n').lines().count();
    // Room for the widest number, and space either side of it.
    let width = (total.max(1).ilog10() as f32 + 1.) * 8. + 24.;
    let rows = lines.into_iter().enumerate().map(|(i, l)| {
        let mut at = 0;
        let colours: Vec<_> = crate::editor::runs(l, base.clone())
            .into_iter()
            .map(|r| {
                let range = at..at + r.len;
                at += r.len;
                (range, HighlightStyle { color: Some(r.color), font_weight: Some(r.font.weight), ..Default::default() })
            })
            .collect();
        div().flex().min_h(px(19.))
            .child(div().flex_none().w(px(width)).pl(px(10.)).pr(px(12.)).flex().justify_end().text_color(rgb(color::faint())).child((i + 1).to_string()))
            .child(div().flex_1().min_w_0().child(StyledText::new(l.to_string()).with_highlights(colours)))
    });
    let block = div().flex().flex_col()
        .child(
            div().flex().items_center().gap(px(6.)).pb(px(6.))
                .child(crate::icons::glyph("file", 13., color::muted()))
                .child(div().font_family("Geist Mono").text_size(px(text::META)).font_weight(FontWeight::MEDIUM).child(name.to_string()))
                .child(div().text_size(px(text::META)).text_color(rgb(color::faint())).child(if total == 1 { "1 line".to_string() } else { format!("{total} lines") })),
        )
        .child(
            div().rounded(px(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::line())).bg(rgb(color::ground())).py(px(10.)).pr(px(12.))
                .font_family("Geist Mono").text_size(px(text::META)).line_height(px(19.)).overflow_hidden()
                .children(rows),
        );
    (block, more)
}

/// The Recipe box: its own files (package.nami.yaml, checks.nami.yaml) at the tested commit.
fn recipe_files(g: &Shell, c: &CommunityInfo, own: &std::collections::BTreeMap<String, String>, left_out: &[String], cx: &mut Context<Shell>) -> Div {
    use crate::ui::{link, quiet, sheet};
    let all = g.explore.recipe_all;
    let at = if c.commit.is_empty() { String::new() } else { format!(" at commit {}", short(&c.commit)) };
    let url = format!("https://github.com/{}/tree/{}/{}", c.repo, if c.commit.is_empty() { "HEAD" } else { &c.commit }, c.path);
    let mut out = sheet().min_w_0().p(px(18.)).flex().flex_col().gap(px(14.))
        .child(
            div().flex().items_center().justify_between().gap(px(12.))
                .child(
                    div().flex().flex_col().gap(px(2.)).min_w_0()
                        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Recipe"))
                        .child(quiet(format!("Its own files{at}, as nami tested them.")).text_size(px(text::META))),
                )
                .when(!c.repo.is_empty(), |d| d.child(link("recipe-on-github", "View on GitHub").text_size(px(text::CALLOUT)).on_click(move |_, _, cx| cx.open_url(&url)))),
        );
    let mut more = 0;
    for (name, text) in ordered(own) {
        let (block, hidden) = code(&name, &text, all);
        more += hidden;
        out = out.child(block);
    }
    if more > 0 || all {
        let label = if all { "Show Fewer".to_string() } else { "Show All".to_string() };
        out = out.child(div().flex().child(link("recipe-all", label).text_size(px(text::CALLOUT)).on_click(cx.listener(move |g, _, _, cx| {
            g.explore.recipe_all = !all;
            cx.notify();
        }))));
    }
    if !left_out.is_empty() {
        out = out.child(quiet(format!("Not shown: {}.", and_list(left_out))).text_size(px(text::META)));
    }
    out
}

/// What `nami recipe show` says of the recipe whose page is open, asked as it opens.
pub fn look(g: &mut Shell, attr: &str, cx: &mut Context<Shell>) {
    if g.explore.recipe.as_ref().is_some_and(|(a, _)| a == attr) {
        return;
    }
    g.explore.recipe = Some((attr.to_string(), None));
    g.explore.recipe_all = false;
    let system = for_system(g, &Target::for_app(g, attr));
    let (a, asked) = (attr.to_string(), attr.to_string());
    Shell::later(cx, move || nami::recipe_show(&a, system), move |g, shown, _| {
        if let Some((_, r)) = g.explore.recipe.as_mut().filter(|(a, _)| *a == asked) {
            *r = Some(shown);
        }
    });
}

/// Make a copy to change: `nami recipe fork`, then where the copy is. In system.nami.yaml, an
/// admin's password first, as for any change there.
fn copy(g: &mut Shell, attr: &str, system: bool, cx: &mut Context<Shell>) {
    let run = {
        let attr = attr.to_string();
        move |g: &mut Shell, cx: &mut Context<Shell>| {
            g.explore.copying = Some(Copying { attr: attr.clone(), done: None });
            let a = attr.clone();
            Shell::later(cx, move || nami::recipe_fork(&a, system), move |g, done, cx| {
                if let Some(c) = g.explore.copying.as_mut().filter(|c| c.done.is_none()) {
                    c.done = Some(done.map(|d| nami::shown_path(std::path::Path::new(&d))));
                }
                g.reload(cx);
            });
            cx.notify();
        }
    };
    match g.file(true).filter(|_| system) {
        Some(file) => {
            let about = format!("A copy of the {} recipe is being made on the system, for everyone on this computer.", g.app_name(attr));
            g.as_admin(&file, &about, run, cx);
        }
        None => run(g, cx),
    }
}

/// What's said once the copy is made: where it is, and what changes now.
pub fn copied_line(folder: &str, file: &str) -> String {
    format!("Your copy is in {folder}. {file} now uses it, so what you change there is installed when you apply.")
}

/// The Copies box: what it's a copy of, how many copies there are, and a copy of your own.
fn copies(g: &Shell, f: &Found, system: bool, cx: &mut Context<Shell>) -> Div {
    use crate::ui::{grey, quiet, sheet};
    let file = if system { "system.nami.yaml" } else { "user.nami.yaml" };
    let c = f.community.clone().unwrap_or_default();
    let mut out = sheet().min_w_0().p(px(18.)).flex().flex_col().gap(px(12.)).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Copies"));
    if let Some(from) = &c.forked_from {
        out = out.child(fact_row("git-fork", format!("A copy of {}", from.strip_prefix("github:").unwrap_or(from))));
    }
    out = out.child(fact_row("git-fork", match c.forks {
        0 => "No one has shared a copy of it yet".to_string(),
        1 => "1 shared copy".to_string(),
        n => format!("{n} shared copies"),
    }));
    match g.explore.copying.as_ref().filter(|x| x.attr == f.attr) {
        Some(Copying { done: None, .. }) => out = out.child(div().flex().child(explore::busy_pill("copy-spin".into(), "Making a copy…", true))),
        Some(Copying { done: Some(Ok(folder)), .. }) => out = out.child(fact_row("check", copied_line(folder, file))),
        Some(Copying { done: Some(Err(why)), .. }) => out = out.child(crate::pages::trouble("copy-failed", "Couldn't make a copy.", why.clone(), cx)),
        None => {}
    }
    if !g.explore.copying.as_ref().is_some_and(|x| x.attr == f.attr && x.done.as_ref().is_none_or(Result::is_ok)) {
        let a = f.attr.clone();
        out = out.child(
            div().flex().items_center().gap(px(12.)).flex_wrap()
                .child(grey("recipe-copy", "Make a Copy to Change").on_click(cx.listener(move |g, _, _, cx| copy(g, &a, system, cx))))
                .child(quiet(format!("It goes in your packages folder, and {file} uses it from then on.")).text_size(px(text::META))),
        );
    }
    out
}

/// A community recipe's page, laid out as an app's: the header with its Install, what it
/// sets up, how it's in your file, and its copies.
pub fn page(g: &mut Shell, f: &Found, mut out: Div, install: Div, in_file: Div, narrow: bool, cx: &mut Context<Shell>) -> Div {
    let c = f.community.clone().unwrap_or_default();
    let repo = f.repo().unwrap_or_default();
    let url = format!("https://github.com/{repo}");
    let mut by = div().flex().flex_wrap().items_center().gap(px(10.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted()))
        .child(crate::ui::recipe_label(true))
        .child(
            div().flex().items_center().gap(px(6.))
                .child(crate::icons::source_mark("recipe-src", "github", "From GitHub", 14., color::muted()))
                .child(crate::ui::link("recipe-repo", repo.clone()).on_click(move |_, _, cx| cx.open_url(&url))),
        )
        .child(stars(c.stars));
    if !f.version.is_empty() {
        by = by.child(div().child(format!("Version {}", f.version)));
    }
    let head = div().flex().items_start().gap(px(if narrow { 16. } else { 24. }))
        .child(app_icon(f, if narrow { 72. } else { 104. }))
        .child(
            div().flex_1().min_w_0().pt(px(if narrow { 2. } else { 6. })).flex().flex_col().gap(px(8.))
                .child(div().text_size(px(if narrow { 24. } else { 30. })).line_height(px(if narrow { 29. } else { 36. })).font_weight(FontWeight::BOLD).child(f.name()))
                .child(div().text_size(px(15.)).line_height(px(21.)).text_color(rgb(color::text())).opacity(0.8).child(explore::line_of_app(g, "app-line".into(), f, false, cx)))
                .child(by),
        );
    out = if narrow { out.child(head).child(install) } else { out.child(head.child(install)) };

    let shown = g.explore.recipe.as_ref().filter(|(a, _)| *a == f.attr).and_then(|(_, r)| r.clone());
    let (listed, facts) = match &shown {
        Some(Ok(r)) => (r.listed, facts(r)),
        _ => (true, facts_listed(&c)),
    };
    let sets_up = crate::ui::sheet().when(!narrow, |d| d.flex_1()).min_w_0().p(px(18.)).flex().flex_col().gap(px(10.))
        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("What It Sets Up"))
        .child(trust_note(listed))
        .child(div().flex().flex_col().gap(px(6.)).children(facts.into_iter().map(|(glyph, said)| fact_line(glyph, said))));
    out = out.child(div().flex().when(narrow, |d| d.flex_col()).gap(px(16.)).child(sets_up).child(in_file.when(!narrow, |d| d.flex_1())));
    // Its own YAML, as nami tested it: what people read before they trust it.
    let (own, left_out) = match &shown {
        Some(Ok(r)) if !r.recipe_files.is_empty() => (r.recipe_files.clone(), r.files_left_out.clone()),
        _ => (c.files.clone(), c.files_left_out.clone()),
    };
    if !own.is_empty() || !left_out.is_empty() {
        out = out.child(recipe_files(g, &c, &own, &left_out, cx));
    }
    let system = for_system(g, &Target::for_app(g, &f.attr));
    out = out.child(copies(g, f, system, cx));

    let fact = |label: &str, value: String| div().flex().items_center().gap(px(6.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::text())).child(label.to_string())).child(value);
    let mut details = Vec::new();
    if let Some(l) = f.license.clone() {
        details.push(fact("Licence", l));
    }
    if !c.commit.is_empty() {
        details.push(fact("Commit", if c.committed.is_empty() { short(&c.commit) } else { format!("{}, {}", short(&c.commit), c.committed) }));
    }
    if !c.tested.is_empty() {
        details.push(fact("Tested", c.tested.join(", ")));
    }
    details.push(fact("Runs on", if c.mac_and_linux() { "Mac and Linux".into() } else { "Linux".into() }));
    if let Some((_, was)) = newer(&c, &f.version) {
        details.push(fact("In nixpkgs", format!("Version {was}")));
    }
    out.child(div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(8.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).children(details))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(v: serde_json::Value) -> Recipe {
        serde_json::from_value(v).unwrap()
    }

    fn found(v: serde_json::Value) -> Found {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_question_says_what_the_recipe_does() {
        let r = recipe(json!({
            "address": "github:ada/nami-recipes/packages/fzf", "repo": "ada/nami-recipes", "commit": "0123456789abcdef0123456789abcdef01234567",
            "name": "fzf", "version": "0.75.0", "listed": true, "builds": true, "build_system": "go",
            "downloads": ["https://github.com/junegunn/fzf/archive/v0.75.0.tar.gz", "https://github.com/x/y.patch", "https://proxy.golang.org/m"],
            "services": ["fzfd.service"], "files": ["/etc/fzf.conf"], "groups": ["fzf"], "other": ["users"],
            "as_root": true, "file": "system.nami.yaml", "forked_from": null
        }));
        let said: Vec<(&str, String)> = facts(&r);
        assert_eq!(
            said,
            vec![
                ("hammer", "Built on this computer, with go".to_string()),
                ("download", "Downloads from github.com and proxy.golang.org".into()),
                ("server", "Starts fzfd.service".into()),
                ("file", "Writes /etc/fzf.conf".into()),
                ("people", "Sets up the fzf group".into()),
                ("settings", "Also sets up users".into()),
                ("shield", "Goes into system.nami.yaml, for everyone on this computer. Its services and files run as root.".into()),
            ]
        );
        assert_eq!(title("fzf", "ada/nami-recipes"), "Install the fzf recipe from ada/nami-recipes?");
        assert_eq!(trust_line(true), "A community recipe. nami builds and tests it automatically, but hasn't reviewed it.");
    }

    #[test]
    fn a_plain_recipe_says_it_sets_nothing_up_and_an_unlisted_one_says_so() {
        let r = recipe(json!({ "repo": "bob/r", "commit": "abcdef0123", "listed": false, "as_root": false }));
        assert_eq!(facts(&r), vec![("package", "Installs the package, and sets nothing up".to_string())]);
        assert!(trust_line(false).contains("hasn't tested or reviewed"));
        let root = recipe(json!({ "repo": "bob/r", "groups": ["docker", "video"], "as_root": true }));
        let said = facts(&root);
        assert_eq!(said[0].1, "Sets up the docker and video groups");
        assert_eq!(said[1].1, "Goes into system.nami.yaml, for everyone on this computer. It runs as root.");
    }

    #[test]
    fn before_nami_reads_it_the_list_says_what_it_does() {
        let c: CommunityInfo = serde_json::from_value(json!({ "builds": true, "services": ["caddy.service"], "sets_up": ["services", "files", "users"], "downloads": ["https://github.com/a/b.tar.gz"] })).unwrap();
        let glyphs: Vec<&str> = facts_listed(&c).into_iter().map(|(g, _)| g).collect();
        assert_eq!(glyphs, vec!["hammer", "download", "server", "settings", "file"]);
        let nothing: CommunityInfo = Default::default();
        assert_eq!(facts_listed(&nothing).len(), 1);
    }

    #[test]
    fn discover_groups_each_recipe_once_and_labels_it() {
        let r = |name: &str, kinds: serde_json::Value| found(json!({ "attr": format!("github:ada/r/packages/{name}"), "source": "community", "community": { "kinds": kinds } }));
        let all = vec![r("syncthing", json!(["self-hosting", "newer"])), r("caddy", json!(["self-hosting"])), r("starship", json!(["shell"])), r("ripgrep", json!(["newer", "developer"]))];
        let groups = grouped(&all, 3);
        let names: Vec<(&str, Vec<String>)> = groups.iter().map(|(t, l)| (*t, l.iter().map(Found::name).collect())).collect();
        assert_eq!(
            names,
            vec![
                ("Self-Hosting", vec!["syncthing".to_string(), "caddy".into()]),
                ("Shell and Terminal", vec!["starship".to_string()]),
                ("Developer Tools", vec!["ripgrep".to_string()]),
            ]
        );
        let c: CommunityInfo = serde_json::from_value(json!({ "services": ["syncthing.service"], "kinds": ["newer"], "catalog_version": "1.27.9", "systems": ["x86_64-linux"] })).unwrap();
        assert_eq!(chips(&c), vec!["Service"]);
        assert_eq!(newer(&c, "2.0.3"), Some(("2.0.3".to_string(), "1.27.9".to_string())));
        assert_eq!(newer(&c, "1.27.9"), None);
    }

    #[test]
    fn its_files_come_package_first_and_long_ones_are_cut() {
        let files: std::collections::BTreeMap<String, String> = [("checks.nami.yaml", "a"), ("extra.patch", "b"), ("package.nami.yaml", "c")].into_iter().map(|(n, t)| (n.to_string(), t.to_string())).collect();
        let names: Vec<String> = ordered(&files).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["package.nami.yaml", "checks.nami.yaml", "extra.patch"]);
        let long: String = (1..=40).map(|i| format!("line{i}\n")).collect();
        let (shown, more) = lines_shown(&long, false);
        assert_eq!((shown.len(), more, shown[0]), (SHOWN_LINES, 20, "line1"));
        assert_eq!(lines_shown(&long, true), ((1..=40).map(|i| format!("line{i}")).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>(), 0));
        // A few over: shown whole.
        let short: String = (1..=23).map(|i| format!("l{i}\n")).collect();
        assert_eq!(lines_shown(&short, false).1, 0);
    }

    #[test]
    fn the_copy_says_where_it_is() {
        assert!(copied_line("~/.config/nami/packages/fzf", "user.nami.yaml").starts_with("Your copy is in ~/.config/nami/packages/fzf. user.nami.yaml now uses it"));
        assert_eq!(and_list(&["a".into(), "b".into(), "c".into()]), "a, b and c");
    }
}
