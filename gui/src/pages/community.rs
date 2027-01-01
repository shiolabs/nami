//! What a package does, said before it changes the computer: the question before installing
//! one with effects (a service, files, shell lines, a build) or from the community, and the one
//! before removing one, from `nami package show`. Also community packages (people's, on
//! GitHub, tested by the index but not reviewed by nami): Discover's cards, their page's
//! Effects and Package File, and a copy to change (`nami package fork`).

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, ParentElement, Stateful, Styled, div, rgb};
use serde_json::json;

use super::explore::{self, Target};
use crate::look::{Press, px, text};
use crate::nami::{self, CommunityInfo, Effect, Found, Origin, Shown};
use crate::ui::{app_icon, color};
use crate::Shell;

/// Installing a package that does more than install its program, asked: what it does, once
/// nami has read it.
#[derive(Clone)]
pub struct Asking {
    pub attr: String,
    pub name: String,
    pub target: Target,
    /// Someone's on GitHub: Cancel is the question's default.
    pub community: bool,
    /// What the search said it does, until nami answers.
    pub known: Vec<Effect>,
    pub shown: Option<Result<Shown, String>>,
    /// Installed already: an AUR package's newer commit, asked about as an install is.
    pub update: bool,
}

/// Removing a package, asked: exactly what goes with it.
#[derive(Clone)]
pub struct Removing {
    pub attr: String,
    pub name: String,
    pub target: Target,
    pub shown: Option<Result<Shown, String>>,
}

/// A copy to change being made (None), or made: its folder, or why not.
#[derive(Clone)]
pub struct Copying {
    pub attr: String,
    pub done: Option<Result<String, String>>,
}

/// Discover's groups of community packages: (kind, heading).
pub const KINDS: [(&str, &str); 4] = [("self-hosting", "Self-Hosting"), ("shell", "Shell and Terminal"), ("developer", "Developer Tools"), ("newer", "Newer Than nixpkgs")];

/// Under Community Packages: who makes them, and what nami does and doesn't do with them.
pub const SAID: &str = "Shared on GitHub. nami builds and tests each one automatically, but doesn't review them.";

/// Said in the question and on its page: that nami hasn't reviewed it.
pub fn trust_line(listed: bool) -> &'static str {
    if listed { "Not reviewed by nami. nami builds and tests every community package automatically." } else { "Not in the community list: nami hasn't tested or reviewed it." }
}

/// Whether installing it goes into system.nami.
fn for_system(g: &Shell, t: &Target) -> bool {
    t.file.is_some() && t.file == g.file(true)
}

// ---- Discover ----

/// Every listed community package, asked once, for Discover.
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

/// The packages in each of `KINDS`, up to `per` each, each once (in its first kind).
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

/// A card's tags: what it does besides installing its program, and where it runs.
pub fn tags(f: &Found) -> Vec<String> {
    let mut out = f.effect_tags.clone();
    if f.community.as_ref().is_some_and(CommunityInfo::mac_and_linux) {
        out.push("Mac + Linux".to_string());
    }
    out
}

/// The address of a community package, without a commit or branch it's kept at.
pub fn address(entry: &str) -> &str {
    let entry = entry.split_once("#approved=").map_or(entry, |(a, _)| a);
    entry.split_once('@').map_or(entry, |(a, _)| a)
}

/// The program of a community package that's yours already, from another source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Have {
    pub from: &'static str,
    /// The package sets up the very program you have (else its own is installed beside it).
    pub same: bool,
}

impl Have {
    /// On its card and page: "You have atuin from nixpkgs".
    pub fn line(self, name: &str) -> String {
        format!("You have {name} from {}", self.from)
    }

    /// In its question: what becomes of the one you have.
    pub fn said(self, name: &str) -> String {
        if self.same {
            format!("You have {name} from {}. This keeps it and adds the setup below.", self.from)
        } else {
            format!("You have {name} from {}. Both stay installed, and this one is the one that starts.", self.from)
        }
    }
}

/// `name` among `listed`, from a source that isn't the community.
pub fn have_in<'a>(name: &str, builds: bool, mut listed: impl Iterator<Item = &'a serde_json::Value>) -> Option<Have> {
    listed.find_map(|e| {
        let key = super::without_nixpkgs(super::entry_key(e));
        let from = match key.split_once(':') {
            None => Origin::Nixpkgs,
            Some(("cask" | "formula", _)) => Origin::Homebrew,
            Some(("aur", _)) => Origin::Aur,
            _ => return None,
        };
        (key.split_once(':').map_or(key, |(_, n)| n) == name).then(|| Have { from: if from == Origin::Aur { "the AUR" } else { from.name() }, same: from == Origin::Nixpkgs && !builds })
    })
}

/// The same for `f`, in your file, your folders' and the computer's; none once `f` is listed itself.
pub fn have(g: &Shell, f: &Found) -> Option<Have> {
    if !f.community() || Target::for_app(g, &f.attr).entry(&f.attr).is_some() {
        return None;
    }
    let name = f.attr.rsplit('/').next().map(address)?;
    let all: Vec<serde_json::Value> = [&g.user, &g.system].into_iter().chain(g.folders.iter().map(|x| &x.value)).flat_map(super::packages).collect();
    have_in(name, f.community.as_ref().is_some_and(|c| c.builds), all.iter())
}

/// Said of each file of yours a package's takes the place of.
pub fn replaces_line(files: &[String]) -> Option<String> {
    (!files.is_empty()).then(|| {
        let (are, come) = if files.len() == 1 { ("is", "comes") } else { ("are", "come") };
        format!("Replaces your {}. Yours {are} kept with .nami-backup after the name, and {come} back when you remove this package.", and_list(files))
    })
}

/// "You have atuin from nixpkgs", with a check, on a card and a page.
fn have_line(h: Have, name: &str) -> Div {
    div().flex().items_center().gap(px(6.)).min_w_0().text_size(px(text::META)).text_color(rgb(color::text()))
        .child(crate::icons::glyph("check", 12., color::text()))
        .child(div().min_w_0().truncate().child(h.line(name)))
}

/// A package newer than nixpkgs': its version, and nixpkgs' (each shown with its source's mark).
pub fn newer(c: &CommunityInfo, version: &str) -> Option<(String, String)> {
    let was = c.catalog_version.clone().filter(|w| !w.is_empty() && w != version && c.kinds.iter().any(|k| k == "newer"))?;
    (!version.is_empty()).then(|| (version.to_string(), was))
}

/// Two versions side by side, each with where it's from: the community's 16.1, nixpkgs' 16.0.
fn versions_tag(key: &str, ours: String, theirs: String) -> Div {
    let mark = |id: String, origin: Origin| crate::icons::source_mark(ElementId::Name(id.into()), origin.mark(), origin.said(), 11., color::muted());
    crate::ui::effect_tag(ours).gap(px(4.)).child(div().pl(px(4.)).child(mark(format!("v-nix-{key}"), Origin::Nixpkgs))).child(theirs)
}

fn stars(n: u64) -> Div {
    div().flex().flex_none().items_center().gap(px(3.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::icons::glyph("star", 12., color::muted())).child(n.to_string())
}

/// A community package's card: its icon, name and repo, what it is, its tags, and Get.
fn card(g: &Shell, id: &str, n: usize, f: &Found, cx: &mut Context<Shell>) -> Stateful<Div> {
    let action = explore::action_of(g, ElementId::NamedInteger(format!("{id}-add").into(), n as u64), f, cx);
    let c = f.community.clone().unwrap_or_default();
    let (found, attr) = (f.clone(), f.attr.clone());
    let origin = Origin::Community;
    div()
        .id(ElementId::NamedInteger(id.to_string().into(), n as u64))
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(14.))
        .min_w_0()
        .rounded(crate::look::round(crate::look::shape::CARD))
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
                                .child(crate::icons::source_mark(ElementId::Name(format!("src-{id}-{n}").into()), origin.mark(), origin.said(), 12., color::muted()))
                                .child(div().min_w_0().truncate().text_size(px(text::META)).text_color(rgb(color::muted())).child(c.repo.clone()))
                                .child(stars(c.stars)),
                        ),
                ),
        )
        .child(div().h(px(36.)).text_size(px(text::META)).line_height(px(18.)).text_color(rgb(color::muted())).line_clamp(2).text_ellipsis().child(f.line()))
        .children(have(g, f).map(|h| have_line(h, &f.name())))
        // Its tags, and Get at the end of the same line, so the name and repo have the room.
        .child(
            div().flex().items_center().gap(px(8.))
                .child(
                    div().flex_1().min_w_0().flex().flex_wrap().gap(px(6.))
                        .children(tags(f).into_iter().map(crate::ui::effect_tag))
                        .children(newer(&c, &f.version).map(|(ours, theirs)| versions_tag(&format!("{id}-{n}"), ours, theirs))),
                )
                .child(div().flex_none().child(action)),
        )
        .on_click(cx.listener(move |this, _, _, cx| explore::open(this, Some(found.clone()), attr.clone(), cx)))
}

/// Discover's Community Packages: a few of each kind. Nothing while they're asked for, or when
/// this nami has none to show.
pub fn featured(g: &mut Shell, cx: &mut Context<Shell>) -> Option<Div> {
    load(g, cx);
    let all = g.explore.community.clone()?.ok().filter(|l| !l.is_empty())?;
    let cols = crate::fit::columns(crate::fit::APP_TILE, 12., 3);
    let per = if cols >= 3 { 3 } else { 2 };
    let mut out = div().flex().flex_col().gap(px(12.)).child(
        div().pt(px(10.)).flex().flex_col().gap(px(4.))
            .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child("Community Packages"))
            .child(note(SAID)),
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

/// Said where a search found nothing (from one source, or any).
pub fn nothing_found(q: &str, from: Option<Origin>) -> Div {
    let title = match from {
        Some(Origin::Aur) => format!("No Results from the AUR for “{q}”"),
        Some(o) => format!("No Results from {} for “{q}”", o.name()),
        None => format!("No Results for “{q}”"),
    };
    div().flex().flex_col().items_center().gap(px(8.)).py(px(56.))
        .child(div().size(px(52.)).rounded_full().bg(color::push()).flex().items_center().justify_center().child(crate::icons::glyph("search", 22., color::muted())))
        .child(div().pt(px(6.)).text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(if from.is_some() { "Try All sources, or a different search." } else { "Check the spelling, or try a different search." }))
}

// ---- What it does ----

/// "a", "a and b", "a, b and c".
fn and_list(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An effect's line, compact: its glyph in a small square, then exactly what nami says.
fn effect_row(glyph: &'static str, said: String) -> Div {
    div().flex().items_start().gap(px(10.)).min_w_0()
        .child(div().flex_none().mt(px(1.)).size(px(20.)).rounded(crate::look::round(5.)).bg(color::push()).flex().items_center().justify_center().child(crate::icons::glyph(glyph, 12., color::text())))
        .child(div().flex_1().min_w_0().text_size(px(text::CALLOUT)).line_height(px(21.)).child(said))
}

fn effect_rows(lines: Vec<(&'static str, String)>) -> Div {
    div().flex().flex_col().gap(px(6.)).children(lines.into_iter().map(|(glyph, said)| effect_row(glyph, said)))
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// A quiet line with an info glyph.
fn note(said: impl Into<gpui::SharedString>) -> Div {
    div().flex().items_start().gap(px(8.)).text_size(px(text::CALLOUT)).line_height(px(18.)).text_color(rgb(color::muted()))
        .child(div().pt(px(1.)).child(crate::icons::glyph("info", 16., color::muted())))
        .child(div().flex_1().min_w_0().child(said.into()))
}

/// Where it's from, with its source's mark: "Community · ada/nami-packages", "From nixpkgs".
fn from_line(key: &str, f: &Found) -> Div {
    let origin = f.origin();
    div().flex().items_center().gap(px(6.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted()))
        .child(crate::icons::source_mark(ElementId::Name(format!("from-{key}").into()), origin.mark(), origin.said(), 13., color::muted()))
        .child(f.from_said())
}

/// What's known of `attr` here (its page, a search, Discover's), for its icon and effects.
fn known(g: &Shell, attr: &str) -> Option<Found> {
    let page = g.explore.app.iter().flat_map(|v| v.first.iter().chain(v.info.as_ref().and_then(|r| r.as_ref().ok())));
    let found = g.found.as_ref().and_then(|(_, r)| r.as_ref().ok()).into_iter().flatten().chain(g.found_aur.iter().flat_map(|(_, f)| f));
    let listed = g.explore.community.as_ref().and_then(|r| r.as_ref().ok()).into_iter().flatten();
    let catalog = g.catalog.get(attr);
    let mut all = page.chain(found).chain(listed).chain(catalog).filter(|f| f.attr == attr);
    let first = all.next()?.clone();
    // The one that says what it does, if any does.
    Some(if first.has_effects() { first } else { all.find(|f| f.has_effects()).cloned().unwrap_or(first) })
}

fn known_or_bare(g: &Shell, attr: &str) -> Found {
    known(g, attr).unwrap_or_else(|| serde_json::from_value(json!({ "attr": attr })).expect("a Found needs only its attr"))
}

// ---- The question before it's installed ----

/// Whether installing `attr` asks first: a community package, an AUR package (built here from
/// someone's PKGBUILD, as `nami install` asks), a cask from someone's tap, or one that does
/// more than install its program. A plain package installs at once.
pub fn asks(g: &Shell, attr: &str) -> bool {
    attr.starts_with("github:") || nami::is_aur(attr) || nami::is_tap_cask(attr) || known(g, attr).is_some_and(|f| f.community() || f.has_effects())
}

/// Nobody at nami or Homebrew reviewed it: its question's default is Cancel.
fn unreviewed(a: &Asking) -> bool {
    a.community || nami::is_aur(&a.attr) || nami::is_tap_cask(&a.attr)
}

/// Said in the question of a tap's cask that nami installs by running its file.
pub const FILE_ASKED: &str = "nami installs it by running its cask file, Ruby from the tap. It runs as you, without network access, and can change only its own download.";

/// The same for one of Homebrew's casks that runs steps as it's installed (its steps.json).
pub const STEPS_ASKED: &str = "It runs these steps as it's installed. Installing says yes to them; changed steps ask again.";

/// The same for one of Homebrew's casks that runs its cask file (Ruby) as it's installed.
pub const HOMEBREW_FILE_ASKED: &str = "nami installs it by running its cask file from Homebrew. It runs as you, without network access, and can change only its own download.";

/// Install pressed on a package that asks: ask, with what nami says it does.
pub fn ask(g: &mut Shell, target: Target, attr: &str, cx: &mut Context<Shell>) {
    asking(g, target, attr, false, cx)
}

/// An installed AUR package's Update: what its newest commit does, asked, as its install was.
/// (Also a failed install's Try Again: what it is now, asked again.)
pub fn ask_again(g: &mut Shell, attr: &str, cx: &mut Context<Shell>) {
    let t = Target::for_app(g, attr);
    let update = t.entry(attr).is_some();
    asking(g, t, attr, update, cx)
}

fn asking(g: &mut Shell, target: Target, attr: &str, update: bool, cx: &mut Context<Shell>) {
    let system = for_system(g, &target);
    let f = known_or_bare(g, attr);
    let name = if f.title.is_some() { f.name() } else { g.app_name(attr) };
    g.explore.asking = Some(Asking { attr: attr.to_string(), name, target, community: f.community(), known: f.effects.clone(), shown: None, update });
    let (a, asked) = (attr.to_string(), attr.to_string());
    Shell::later(cx, move || nami::package_show(&a, system), move |g, shown, _| {
        if let Some(asking) = g.explore.asking.as_mut().filter(|x| x.attr == asked) {
            asking.shown = Some(shown);
        }
    });
    cx.notify();
}

/// An AUR package's Update, on its row in Updates: what its newest commit does, asked first
/// (Update All doesn't build it: `nami upgrade` asks in a terminal only).
pub fn update_button(g: &Shell, id: ElementId, attr: &str, cx: &mut Context<Shell>) -> AnyElement {
    let busy = g.busy() || g.job(attr).is_some_and(|j| matches!(j.state, crate::jobs::State::Waiting | crate::jobs::State::Going));
    let a = attr.to_string();
    explore::small_action(id, "Update".into())
        .when(busy, |b| b.opacity(0.5).cursor_default())
        .when(!busy, |b| {
            b.on_click(cx.listener(move |g, _, _, cx| {
                cx.stop_propagation();
                ask_again(g, &a, cx);
            }))
        })
        .into_any_element()
}

/// Esc: puts the question away.
pub fn back(g: &mut Shell) -> bool {
    g.explore.asking.take().is_some() || g.explore.removing.take().is_some()
}

/// Return: the question's default. Install for a package with effects (once nami has read
/// it); Cancel for a community package, as for anything that asks for care.
pub fn enter(g: &mut Shell, cx: &mut Context<Shell>) -> bool {
    if g.explore.removing.take().is_some() {
        cx.notify();
        return true;
    }
    let Some(a) = g.explore.asking.as_ref() else { return false };
    if default_is_cancel(unreviewed(a)) {
        g.explore.asking = None;
        cx.notify();
    } else if matches!(a.shown, Some(Ok(_))) {
        install(g, cx);
    }
    true
}

/// A community or AUR package's question, or a tap's cask's, defaults to Cancel (No, as `nami install` asks);
/// others' to Install.
pub fn default_is_cancel(unreviewed: bool) -> bool {
    unreviewed
}

/// Said in an AUR package's question, under where it's from.
pub const AUR_ASKED: &str = "It's built on this computer from its PKGBUILD, which nami hasn't reviewed.";

fn install(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(a) = g.explore.asking.take() else { return };
    match approved_of(&a) {
        // An AUR package, or a tap's cask file: installed at exactly what was shown.
        Some(token) => explore::put_approved(g, a.target, &a.attr, token, cx),
        None if a.update => g.problem = Some(crate::Problem::of(format!("Couldn't update {}.", a.name), "nami didn't say which commit to build. Update nami, then try again.")),
        None => explore::put(g, a.target, &a.attr, json!(a.attr), cx),
    }
    cx.notify();
}

/// An AUR or community package's yes, or one to a tap's cask file, as its question showed it (`nami package
/// show`'s `approved`), when it goes into your file or the computer's (a package folder's is
/// applied, and asks there).
pub fn approved_of(a: &Asking) -> Option<String> {
    let s = a.shown.as_ref()?.as_ref().ok()?;
    let ours = |t: &str| nami::is_aur(&a.attr) || nami::is_file_yes(t) || nami::is_community_yes(t);
    let token = s.approved.clone().filter(|t| ours(t) && t.split_once("#approved=").is_some_and(|(entry, _)| entry == a.attr))?;
    (a.target.pick.is_none() && a.target.folder.is_none()).then_some(token)
}

/// The question's title.
pub fn title(name: &str) -> String {
    format!("Install {name}?")
}

/// What the question lists: nami's answer, else what the search said, else nothing yet.
fn effects_of(shown: &Option<Result<Shown, String>>, known: &[Effect]) -> Vec<(&'static str, String)> {
    match shown {
        Some(Ok(s)) if !s.effects.is_empty() || !s.includes.is_empty() => s.lines(),
        _ => nami::effect_lines(known),
    }
}

pub fn overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    removing_overlay(g, cx).or_else(|| asking_overlay(g, cx))
}

fn asking_overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    use crate::look::button;
    let a = g.explore.asking.as_ref()?;
    let it = known_or_bare(g, &a.attr);
    let have = have(g, &it);
    let adds = have.is_some_and(|h| h.same);
    let mut card = div()
        .child(div().pb(px(4.)).child(app_icon(&it, 56.)))
        .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(if a.update { format!("Update {}?", a.name) } else if adds { format!("Add setup to {}?", a.name) } else { title(&a.name) }))
        .child(from_line("ask", &it));
    let ready = matches!(a.shown, Some(Ok(_)));
    let listed = match &a.shown {
        Some(Ok(s)) => s.listed || !a.community,
        _ => true,
    };
    if a.community {
        card = card.child(div().pt(px(4.)).child(note(trust_line(listed))));
    }
    if nami::is_aur(&a.attr) {
        card = card.child(div().pt(px(4.)).child(note(AUR_ASKED)));
    }
    if let Some(h) = have {
        card = card.child(div().pt(px(4.)).child(note(h.said(&a.name))));
    }
    if let Some(Ok(s)) = &a.shown
        && let Some(said) = replaces_line(&s.replaces)
    {
        card = card.child(div().pt(px(4.)).child(note(said)));
    }
    // A tap's cask whose file runs: what running it may do, and the file, whole.
    if let Some(Ok(s)) = &a.shown
        && s.approved.as_deref().is_some_and(nami::is_file_yes)
        && let Some((name, text)) = s.package_files.iter().next()
    {
        card = card.child(div().pt(px(4.)).child(note(if nami::is_tap_cask(&a.attr) { FILE_ASKED } else if name.ends_with(".rb") { HOMEBREW_FILE_ASKED } else { STEPS_ASKED })));
        card = card.child(div().id("cask-file").mt(px(6.)).max_h(px(280.)).overflow_y_scroll().child(code(name, text, true).0));
    }
    let lines = effects_of(&a.shown, &a.known);
    match &a.shown {
        Some(Err(why)) => card = card.child(crate::pages::trouble("package-failed", "Couldn't read what it does.", why.clone(), cx)),
        None if lines.is_empty() => {
            card = card.child(div().flex().items_center().gap(px(10.)).py(px(8.)).child(crate::motion::spinner("package-spin", 14., color::muted(), true)).child(crate::ui::quiet("Reading what it does…")));
        }
        _ => {
            card = card.child(div().pt(px(8.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child("EFFECTS"));
            card = card.child(effect_rows(lines));
            if matches!(&a.shown, Some(Ok(s)) if s.as_root) {
                card = card.child(div().pt(px(2.)).text_size(px(text::META)).text_color(rgb(color::muted())).child("It goes into system.nami, for everyone on this computer."));
            }
        }
    }
    // The default is the filled one, and Return's.
    let cancel_first = default_is_cancel(unreviewed(a));
    let buttons = div().flex().justify_end().gap(px(8.)).mt(px(10.))
        .child(button("package-cancel", "Cancel", cancel_first, true).on_click(cx.listener(|g, _, _, cx| {
            g.explore.asking = None;
            cx.notify();
        })))
        .child(button("package-install", if a.update { "Update" } else if adds { "Add Setup" } else { "Install" }, !cancel_first, ready).when(ready, |b| b.on_click(cx.listener(|g, _, _, cx| install(g, cx)))));
    Some(super::uninstall_nami::dialog("package-ask", "Install a package", card.child(buttons), cx))
}

// ---- The question before it's removed ----

/// Remove pressed: ask, with exactly what goes (`nami package show`'s effects).
pub fn ask_remove(g: &mut Shell, target: Target, attr: &str, cx: &mut Context<Shell>) {
    let system = for_system(g, &target);
    let f = known_or_bare(g, attr);
    let name = if f.title.is_some() { f.name() } else { g.app_name(attr) };
    g.explore.removing = Some(Removing { attr: attr.to_string(), name, target, shown: None });
    let (a, asked) = (attr.to_string(), attr.to_string());
    Shell::later(cx, move || nami::package_show(&a, system), move |g, shown, _| {
        if let Some(r) = g.explore.removing.as_mut().filter(|x| x.attr == asked) {
            r.shown = Some(shown);
        }
    });
    cx.notify();
}

/// What removing it takes away, a line each: units stopped and removed, files, shell lines, groups.
pub fn removed_lines(effects: &[Effect]) -> Vec<(&'static str, String)> {
    effects.iter().filter_map(|e| e.removed().map(|l| (e.glyph(), capitalised(&l)))).collect()
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn removing_overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    use crate::look::{button, destructive_button};
    let r = g.explore.removing.as_ref()?;
    let it = known_or_bare(g, &r.attr);
    let file = r.target.said(g);
    let mut card = div()
        .child(div().pb(px(4.)).child(app_icon(&it, 56.)))
        .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(format!("Remove {}?", r.name)))
        .child(from_line("remove", &it));
    match &r.shown {
        None => card = card.child(div().flex().items_center().gap(px(10.)).py(px(8.)).child(crate::motion::spinner("remove-spin", 14., color::muted(), true)).child(crate::ui::quiet("Reading what it set up…"))),
        Some(Ok(s)) => {
            let lines = removed_lines(&s.effects);
            card = card.child(crate::ui::quiet(format!("It's taken out of {file}, with what it set up:")).pt(px(6.)));
            card = card.child(if lines.is_empty() { effect_rows(vec![("package", "It set up only its program.".into())]) } else { effect_rows(lines) });
        }
        // Not known: it's removed as any package is.
        Some(Err(_)) => card = card.child(crate::ui::quiet(format!("It's removed from {file}."))),
    }
    card = card.child(div().pt(px(4.)).child(crate::ui::quiet("You can install it again any time, or undo this in History.").text_size(px(text::META))));
    let buttons = div().flex().justify_end().gap(px(8.)).mt(px(10.))
        .child(button("remove-cancel", "Cancel", false, true).on_click(cx.listener(|g, _, _, cx| {
            g.explore.removing = None;
            cx.notify();
        })))
        .child(destructive_button("remove-go", "Remove").relative().child(crate::look::placed("remove-go")).on_click(cx.listener(|g, _, _, cx| {
            if let Some(r) = g.explore.removing.take() {
                explore::take_off(g, r.target, &r.attr, cx);
            }
            cx.notify();
        })));
    Some(super::uninstall_nami::dialog("package-remove", "Remove a package", card.child(buttons), cx))
}

// ---- Its page ----

/// Lines shown of a package file before Show All.
pub const SHOWN_LINES: usize = 20;

/// Its files in the order people read them: package.nami, checks.nami, the rest.
pub fn ordered(files: &std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    let rank = |n: &str| match n {
        "package.nami" => 0,
        "checks.nami" => 1,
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
    let mut tones = crate::editor::lang::Colours::of(text);
    let rows = lines.into_iter().enumerate().map(|(i, l)| {
        let mut at = 0;
        let colours: Vec<_> = crate::editor::runs(&mut tones, l, base.clone())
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
                .child(crate::icons::glyph("file", 14., color::muted()))
                .child(div().font_family("Geist Mono").text_size(px(text::META)).font_weight(FontWeight::MEDIUM).child(name.to_string()))
                .child(div().text_size(px(text::META)).text_color(rgb(color::faint())).child(if total == 1 { "1 line".to_string() } else { format!("{total} lines") })),
        )
        .child(
            div().rounded(crate::look::round(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::line())).bg(rgb(color::ground())).py(px(10.)).pr(px(12.))
                .font_family("Geist Mono").text_size(px(text::META)).line_height(px(19.)).overflow_hidden()
                .children(rows),
        );
    (block, more)
}

/// The Package File box: package.nami (and checks.nami) at the tested commit.
fn package_files(g: &Shell, c: &CommunityInfo, own: &std::collections::BTreeMap<String, String>, left_out: &[String], cx: &mut Context<Shell>) -> Div {
    use crate::ui::{link, quiet, sheet};
    let all = g.explore.file_all;
    let at = if c.commit.is_empty() { String::new() } else { format!(" at commit {}", short(&c.commit)) };
    let url = format!("https://github.com/{}/tree/{}/{}", c.repo, if c.commit.is_empty() { "HEAD" } else { &c.commit }, c.path);
    let mut out = sheet().min_w_0().p(px(18.)).flex().flex_col().gap(px(14.))
        .child(
            div().flex().items_center().justify_between().gap(px(12.))
                .child(
                    div().flex().flex_col().gap(px(2.)).min_w_0()
                        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Package File"))
                        .child(quiet(format!("As nami tested it{at}.")).text_size(px(text::META))),
                )
                .when(!c.repo.is_empty(), |d| d.child(link("package-on-github", "View on GitHub").text_size(px(text::CALLOUT)).on_click(move |_, _, cx| cx.open_url(&url)))),
        );
    let mut more = 0;
    for (name, text) in ordered(own) {
        let (block, hidden) = code(&name, &text, all);
        more += hidden;
        out = out.child(block);
    }
    if more > 0 || all {
        let label = if all { "Show Fewer".to_string() } else { "Show All".to_string() };
        out = out.child(div().flex().child(link("package-file-all", label).text_size(px(text::CALLOUT)).on_click(cx.listener(move |g, _, _, cx| {
            g.explore.file_all = !all;
            cx.notify();
        }))));
    }
    if !left_out.is_empty() {
        out = out.child(quiet(format!("Not shown: {}.", and_list(left_out))).text_size(px(text::META)));
    }
    out
}

/// What `nami package show` says of the package whose page is open, asked as it opens.
pub fn look(g: &mut Shell, attr: &str, cx: &mut Context<Shell>) {
    if g.explore.package_shown.as_ref().is_some_and(|(a, _)| a == attr) {
        return;
    }
    g.explore.package_shown = Some((attr.to_string(), None));
    g.explore.file_all = false;
    let system = for_system(g, &Target::for_app(g, attr));
    let (a, asked) = (attr.to_string(), attr.to_string());
    Shell::later(cx, move || nami::package_show(&a, system), move |g, shown, _| {
        if let Some((_, r)) = g.explore.package_shown.as_mut().filter(|(a, _)| *a == asked) {
            *r = Some(shown);
        }
    });
}

/// A package page's Effects box: exactly what it does besides installing its program.
pub fn effects_box(g: &Shell, f: &Found, narrow: bool) -> Option<Div> {
    let shown = g.explore.package_shown.as_ref().filter(|(a, _)| *a == f.attr).and_then(|(_, r)| r.clone());
    let lines = match &shown {
        Some(Ok(s)) if !s.effects.is_empty() || !s.includes.is_empty() => s.lines(),
        _ => nami::effect_lines(&f.effects),
    };
    if lines.is_empty() && !f.community() {
        return None;
    }
    let listed = !matches!(&shown, Some(Ok(s)) if !s.listed);
    let lines = if lines.is_empty() { vec![("package", "nothing besides installing its program".to_string())] } else { lines };
    Some(
        crate::ui::sheet().when(!narrow, |d| d.flex_1()).min_w_0().p(px(18.)).flex().flex_col().gap(px(10.))
            .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Effects"))
            .when(f.community(), |d| d.child(note(trust_line(listed))))
            .child(effect_rows(lines)),
    )
}

/// Make a copy to change: `nami package fork`, then where the copy is. In system.nami, an
/// admin's password first, as for any change there.
fn copy(g: &mut Shell, attr: &str, system: bool, cx: &mut Context<Shell>) {
    let run = {
        let attr = attr.to_string();
        move |g: &mut Shell, cx: &mut Context<Shell>| {
            g.explore.copying = Some(Copying { attr: attr.clone(), done: None });
            let a = attr.clone();
            Shell::later(cx, move || nami::package_fork(&a, system), move |g, done, cx| {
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
            let about = format!("A copy of {} is being made on the system, for everyone on this computer.", g.app_name(attr));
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
    let file = if system { "system.nami" } else { "user.nami" };
    let c = f.community.clone().unwrap_or_default();
    let mut out = sheet().min_w_0().p(px(18.)).flex().flex_col().gap(px(12.)).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Copies"));
    let mut lines = Vec::new();
    if let Some(from) = &c.forked_from {
        lines.push(("git-fork", format!("A copy of {}", from.strip_prefix("github:").unwrap_or(from))));
    }
    lines.push(("git-fork", match c.forks {
        0 => "No one has shared a copy of it yet".to_string(),
        1 => "1 shared copy".to_string(),
        n => format!("{n} shared copies"),
    }));
    out = out.child(effect_rows(lines));
    match g.explore.copying.as_ref().filter(|x| x.attr == f.attr) {
        Some(Copying { done: None, .. }) => out = out.child(div().flex().child(explore::busy_pill("copy-spin".into(), "Making a copy…", true))),
        Some(Copying { done: Some(Ok(folder)), .. }) => out = out.child(effect_row("check", copied_line(folder, file))),
        Some(Copying { done: Some(Err(why)), .. }) => out = out.child(crate::pages::trouble("copy-failed", "Couldn't make a copy.", why.clone(), cx)),
        None => {}
    }
    if !g.explore.copying.as_ref().is_some_and(|x| x.attr == f.attr && x.done.as_ref().is_none_or(Result::is_ok)) {
        let a = f.attr.clone();
        out = out.child(
            div().flex().items_center().gap(px(12.)).flex_wrap()
                .child(grey("package-copy", "Make a Copy to Change").on_click(cx.listener(move |g, _, _, cx| copy(g, &a, system, cx))))
                .child(quiet(format!("It goes in your packages folder, and {file} uses it from then on.")).text_size(px(text::META))),
        );
    }
    out
}

/// A community package's page, laid out as any package's: the header with its Install, its
/// Effects and how it's in your file, its package file, and its copies.
pub fn page(g: &mut Shell, f: &Found, mut out: Div, install: Div, in_file: Div, narrow: bool, cx: &mut Context<Shell>) -> Div {
    let c = f.community.clone().unwrap_or_default();
    let repo = f.repo().unwrap_or_default();
    let url = format!("https://github.com/{repo}");
    let origin = Origin::Community;
    let mut by = div().flex().flex_wrap().items_center().gap(px(10.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted()))
        .child(
            div().flex().items_center().gap(px(6.))
                .child(crate::icons::source_mark("page-src", origin.mark(), origin.said(), 14., color::muted()))
                .child(div().child("Community ·"))
                .child(crate::ui::link("page-repo", repo.clone()).on_click(move |_, _, cx| cx.open_url(&url))),
        )
        .child(stars(c.stars));
    if !f.version.is_empty() {
        by = by.child(div().child(format!("Version {}", f.version)));
    }
    let head = div().flex().items_start().gap(px(if narrow { 16. } else { 24. }))
        .child(app_icon(f, if narrow { 72. } else { 104. }))
        .child(
            div().flex_1().min_w_0().pt(px(if narrow { 2. } else { 6. })).flex().flex_col().gap(px(8.))
                .child(div().text_size(px(text::TITLE)).line_height(px(32.)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(f.name()))
                .child(div().text_size(px(text::SECTION)).line_height(px(21.)).text_color(rgb(color::text())).opacity(0.8).child(explore::line_of_app(g, "app-line".into(), f, false, cx)))
                .child(by)
                .child(div().flex().flex_wrap().gap(px(6.)).children(f.effect_tags.iter().map(|t| crate::ui::effect_tag(t.clone()))))
                .children(have(g, f).map(|h| have_line(h, &f.name()))),
        );
    out = if narrow { out.child(head).child(install) } else { out.child(head.child(install)) };

    let effects = effects_box(g, f, narrow);
    out = out.child(div().flex().when(narrow, |d| d.flex_col()).gap(px(16.)).children(effects).child(in_file.when(!narrow, |d| d.flex_1())));
    // Its package file, as nami tested it: one click from what it does.
    let shown = g.explore.package_shown.as_ref().filter(|(a, _)| *a == f.attr).and_then(|(_, r)| r.clone());
    let (own, left_out) = match &shown {
        Some(Ok(r)) if !r.package_files.is_empty() => (r.package_files.clone(), r.files_left_out.clone()),
        _ => (c.files.clone(), c.files_left_out.clone()),
    };
    if !own.is_empty() || !left_out.is_empty() {
        out = out.child(package_files(g, &c, &own, &left_out, cx));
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

    fn found(v: serde_json::Value) -> Found {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_community_packages_question_defaults_to_cancel() {
        assert!(default_is_cancel(true) && !default_is_cancel(false));
        assert_eq!(title("syncthing"), "Install syncthing?");
        assert!(trust_line(true).starts_with("Not reviewed by nami."));
        assert!(trust_line(false).contains("hasn't tested or reviewed"));
    }

    #[test]
    fn the_question_lists_nami_s_answer_else_what_the_search_said() {
        let known: Vec<Effect> = serde_json::from_value(json!([{ "kind": "build", "with": "go" }])).unwrap();
        assert_eq!(effects_of(&None, &known), vec![("hammer", "built from source on this computer (go)".to_string())]);
        let shown = Shown::from_json(json!({ "effects": [{ "kind": "unit", "scope": "system", "name": "caddy.service", "enabled": true, "starts": "boot", "runs_as": "caddy" }] })).unwrap();
        assert_eq!(effects_of(&Some(Ok(shown)), &known)[0].1, "systemd system unit caddy.service — enabled, started at boot, runs as caddy");
    }

    #[test]
    fn a_card_says_the_program_is_yours_already() {
        let l = json!(["zsh", "npm:atuin", "github:ada/r/packages/atuin", { "nixpkgs:atuin": "18" }]);
        let listed = l.as_array().unwrap();
        let h = have_in("atuin", false, listed.iter()).unwrap();
        assert_eq!((h.line("atuin").as_str(), h.same), ("You have atuin from nixpkgs", true));
        assert!(h.said("atuin").contains("keeps it"));
        let own = have_in("atuin", true, listed.iter()).unwrap();
        assert!(!own.same && own.said("atuin").contains("Both stay installed"));
        assert_eq!(have_in("atuin", false, listed[..3].iter()), None);
        assert_eq!(have_in("atuin", false, [json!("formula:atuin")].iter()).unwrap(), Have { from: "Homebrew", same: false });
        assert_eq!(address("github:ada/r/packages/atuin#approved=abc"), address("github:ada/r/packages/atuin@v2"));
        assert_eq!(replaces_line(&[]), None);
        assert!(replaces_line(&["~/.config/atuin/config.toml".into()]).unwrap().starts_with("Replaces your ~/.config/atuin/config.toml. Yours is kept"));
    }

    #[test]
    fn a_community_package_is_listed_by_its_address() {
        let t = |l: serde_json::Value| Target { file: None, pick: None, listed: l.as_array().unwrap().clone(), for_system: false, folder: None };
        let a = "github:ada/r/packages/atuin";
        assert!(t(json!([a])).entry(a).is_some());
        assert!(t(json!([{ "github:ada/r/packages/atuin": { "env": {} } }])).entry(a).is_some());
        assert!(t(json!(["atuin"])).entry(a).is_none(), "nixpkgs' is another");
        assert!(t(json!(["github:bob/r/packages/atuin"])).entry(a).is_none());
    }

    #[test]
    fn removing_says_exactly_what_goes() {
        let effects: Vec<Effect> = serde_json::from_value(json!([
            { "kind": "unit", "scope": "system", "name": "caddy.service", "enabled": true, "starts": "boot" },
            { "kind": "file", "path": "/etc/caddy/Caddyfile", "mode": "0644", "owner": "root:root" },
            { "kind": "group", "name": "caddy" },
            { "kind": "build", "with": "go" },
            { "kind": "source", "address": "github:ada/nami-packages/packages/caddy" }
        ]))
        .unwrap();
        let said: Vec<String> = removed_lines(&effects).into_iter().map(|(_, l)| l).collect();
        assert_eq!(said, ["Stops and removes the system unit caddy.service", "Removes /etc/caddy/Caddyfile", "Removes the group caddy"]);
    }

    #[test]
    fn discover_groups_each_package_once_and_tags_it() {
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
        let caddy = found(json!({ "attr": "github:ada/r/packages/caddy", "source": "community", "effect_tags": ["service", "system files"], "community": { "systems": ["x86_64-linux"], "kinds": ["newer"], "catalog_version": "2.10" } }));
        assert_eq!(tags(&caddy), vec!["service", "system files"]);
        assert_eq!(newer(caddy.community.as_ref().unwrap(), "2.11"), Some(("2.11".to_string(), "2.10".to_string())));
        assert_eq!(newer(caddy.community.as_ref().unwrap(), "2.10"), None);
    }

    #[test]
    fn its_files_come_package_first_and_long_ones_are_cut() {
        let files: std::collections::BTreeMap<String, String> = [("checks.nami", "a"), ("extra.patch", "b"), ("package.nami", "c")].into_iter().map(|(n, t)| (n.to_string(), t.to_string())).collect();
        let names: Vec<String> = ordered(&files).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["package.nami", "checks.nami", "extra.patch"]);
        let long: String = (1..=40).map(|i| format!("line{i}\n")).collect();
        let (shown, more) = lines_shown(&long, false);
        assert_eq!((shown.len(), more, shown[0]), (SHOWN_LINES, 20, "line1"));
        assert_eq!(lines_shown(&long, true).0.len(), 40);
        // A few over: shown whole.
        let short: String = (1..=23).map(|i| format!("l{i}\n")).collect();
        assert_eq!(lines_shown(&short, false).1, 0);
    }

    #[test]
    fn the_copy_says_where_it_is() {
        assert!(copied_line("~/.config/nami/packages/fzf", "user.nami").starts_with("Your copy is in ~/.config/nami/packages/fzf. user.nami now uses it"));
        assert_eq!(and_list(&["a".into(), "b".into(), "c".into()]), "a, b and c");
    }
}
