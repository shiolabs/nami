//! The window's pages: yours (My apps), the computer's for admins
//! (Apps, People, Settings), History, and installing from the USB drive.

pub mod app_updates;
pub mod apps;
pub mod community;
pub mod dev;
pub mod discover;
pub mod explore;
pub mod history;
pub mod install_bundle;
pub mod install_file;
pub mod installed;
pub mod move_to;
pub mod projects;
pub mod report;
pub mod requests;
pub mod storage;
pub mod sync;
pub mod uninstall_nami;
pub mod updates;
pub mod your_setup;

use serde_json::Value;
use crate::look::text;

/// Esc: one step out, as on a Mac. Whether there was a step to take.
pub fn back(g: &mut crate::Shell, cx: &mut gpui::Context<crate::Shell>) -> bool {
    use crate::Page;
    use crate::os::{Active, Os};
    let page = g.page;
    if uninstall_nami::back(g) || storage::back(g) || community::back(g) || g.asking_remove.take().is_some() || g.install_file.asking.take().is_some() || std::mem::take(&mut g.install_file.asking_remove) || g.history_view.asking.take().is_some() || Active::back_asking(g, cx) {
    } else if g.run.as_ref().is_some_and(|r| matches!(r.finished, Some(Err(_)))) {
        g.run = None;
    } else if g.details.take().is_some() {
    } else if matches!(page, Page::Discover | Page::Installed | Page::Apps | Page::Storage) && g.explore.app.take().is_some() {
    } else if page == Page::Storage {
        g.page = Page::Installed;
    } else if page == Page::InstallFile {
        install_file::go_back(g);
    } else if Active::back_last(g, cx) {
    } else {
        return false;
    }
    cx.notify();
    true
}

/// The pages of Apps' one line in the sidebar: Get Apps (Discover), Installed, Installed's
/// Storage, and the computer's apps (namiOS's Apps: System; elsewhere System Apps).
pub fn apps_page(page: crate::Page) -> bool {
    use crate::Page;
    matches!(page, Page::Discover | Page::Installed | Page::Storage | Page::Apps)
}

/// Apps' head: its name, and Get Apps or Installed (the white pill on grey, as a Mac's
/// segmented control). Get Apps finds apps to install; Installed is what you have.
pub fn apps_header(installed: bool, cx: &mut gpui::Context<crate::Shell>) -> gpui::Div {
    use gpui::prelude::*;
    let to = |page: crate::Page| move |this: &mut crate::Shell, _: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::Context<crate::Shell>| {
        if this.page != page || this.explore.app.is_some() {
            this.go(page, window, cx);
        }
    };
    let toggled = |on: bool| if on { gpui::Toggled::True } else { gpui::Toggled::False };
    gpui::div()
        .flex()
        .items_center()
        .gap(crate::look::px(12.))
        .child(crate::ui::page_title("Apps", None))
        .child(
            crate::ui::filters(true)
                .child(crate::ui::filter("apps-get", "Get Apps", !installed, true).role(gpui::Role::RadioButton).aria_toggled(toggled(!installed)).on_click(cx.listener(to(crate::Page::Discover))))
                .child(crate::ui::filter("apps-installed", "Installed", installed, true).role(gpui::Role::RadioButton).aria_toggled(toggled(installed)).on_click(cx.listener(to(crate::Page::Installed)))),
        )
}

/// Apps' two sides on namiOS, one line in the sidebar: User (your user.nami: Installed's
/// page) and System (system.nami: the computer's, for everyone on it). The white pill on grey, as a Mac's
/// segmented control.
pub fn whose_apps(everyone: bool, cx: &mut gpui::Context<crate::Shell>) -> gpui::Div {
    use gpui::prelude::*;
    let to = |page: crate::Page| move |this: &mut crate::Shell, _: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::Context<crate::Shell>| {
        if this.page != page {
            this.go(page, window, cx);
        }
    };
    gpui::div().flex().child(
        crate::ui::filters(true)
            .child(crate::ui::filter("apps-user", "Just Me", !everyone, true).role(gpui::Role::RadioButton).aria_toggled(if everyone { gpui::Toggled::False } else { gpui::Toggled::True }).on_click(cx.listener(to(crate::Page::Installed))))
            .child(crate::ui::filter("apps-system", "Everyone", everyone, true).role(gpui::Role::RadioButton).aria_toggled(if everyone { gpui::Toggled::True } else { gpui::Toggled::False }).on_click(cx.listener(to(crate::Page::Apps)))),
    )
}

/// nami as a plain package manager (another distribution, or `--as-other-linux`): no namiOS Settings.
pub fn store_mode() -> bool {
    use crate::os::Os;
    !crate::os::Active::on()
}

/// What a Mac does with an installed app with a window: nami's src/mac_apps.rs, launch.rs's `mac_app`.
pub const MAC_APPS: &str = "If this app has a window, nami adds it to Applications, in nami Apps, once it's installed, and takes it away when you remove it. Command-line tools are ready in Terminal.";

pub const LOCKED: &str = "An administrator's name and password are needed to change these settings.";
pub const UNLOCKED: &str = "Settings are unlocked. They lock again after 5 minutes without a change.";

/// For a non-admin, as macOS Ventura's Settings: why it's greyed, and Unlock… (a plain button,
/// so the page's main action keeps the accent). None for an admin.
pub fn lock_row(g: &crate::Shell, id: &'static str, cx: &mut gpui::Context<crate::Shell>) -> Option<gpui::Div> {
    use crate::look::{Stop, px};
    use gpui::prelude::*;
    if g.admin() || g.role.is_err() {
        return None;
    }
    let open = g.unlocked();
    let asking = g.unlock.asking;
    let label = if open { "Lock" } else if asking { "Unlocking…" } else { "Unlock…" };
    let button = crate::ui::button(id, label, false, !asking).stop(cx).aria_label(label).when(!asking, |b| {
        b.on_click(cx.listener(move |g, _, _, cx| {
            if open { g.lock_settings(cx) } else { g.unlock_settings(cx) }
        }))
    });
    Some(crate::look::group().child(
        crate::look::group_row(true)
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .flex_1()
                    .min_w_0()
                    .child(crate::icons::glyph(if open { "unlock" } else { "lock" }, 16., crate::ui::color::muted()))
                    .child(gpui::div().flex_1().min_w_0().text_size(px(text::CALLOUT)).text_color(gpui::rgb(crate::ui::color::muted())).child(if open { UNLOCKED } else { LOCKED })),
            )
            .child(button),
    ))
}

/// Admin-only settings, greyed and unclickable while locked (`on`).
pub fn locked(on: bool, what: impl gpui::IntoElement) -> gpui::AnyElement {
    use gpui::prelude::*;
    if !on {
        return what.into_any_element();
    }
    gpui::div().relative().child(gpui::div().opacity(0.45).child(what)).child(gpui::div().absolute().top_0().left_0().size_full().occlude()).into_any_element()
}

/// "Loading…", shown only after 300 ms so quick loads never flash it.
pub fn looking(id: impl Into<gpui::ElementId>) -> gpui::AnyElement {
    crate::motion::looking(id, "Loading…")
}

pub fn failed<V: 'static>(id: &'static str, said: impl Into<gpui::SharedString>, detail: impl Into<gpui::SharedString>, again: impl Fn(&mut V, &mut gpui::Context<V>) + 'static, cx: &mut gpui::Context<V>) -> gpui::Div {
    use crate::look::Stop;
    use gpui::prelude::*;
    let again = crate::ui::pill(gpui::ElementId::Name(id.into()), "Try Again", false).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
        again(g, cx);
        cx.notify();
    }));
    told(id, said.into(), detail.into(), Some(again.into_any_element()), cx)
}

/// What went wrong in plain words; the program's own output only behind Show Details.
pub fn trouble(id: &'static str, said: impl Into<gpui::SharedString>, detail: impl Into<gpui::SharedString>, cx: &gpui::App) -> gpui::Div {
    told(id, said.into(), detail.into(), None, cx)
}

thread_local! {
    /// Troubles showing their details, by id; survives redraws.
    static DETAILED: std::cell::RefCell<std::collections::HashSet<&'static str>> = std::cell::RefCell::new(std::collections::HashSet::new());
}

pub fn showing_details(id: &'static str) -> bool {
    DETAILED.with(|d| d.borrow().contains(id))
}

pub fn hide_details(id: &'static str) {
    DETAILED.with(|d| d.borrow_mut().remove(id));
}

pub fn flip_details(id: &'static str, window: &mut gpui::Window) {
    DETAILED.with(|d| {
        let mut d = d.borrow_mut();
        if !d.remove(id) {
            d.insert(id);
        }
    });
    window.refresh();
}

fn told(id: &'static str, said: gpui::SharedString, detail: gpui::SharedString, again: Option<gpui::AnyElement>, cx: &gpui::App) -> gpui::Div {
    use crate::look::{Stop, color, px};
    use gpui::prelude::*;
    let detail = detail.trim().to_string();
    let shown = !detail.is_empty() && showing_details(id);
    let toggle = (!detail.is_empty()).then(|| {
        crate::ui::pill(gpui::ElementId::Name(format!("{id}-details").into()), if shown { "Hide Details" } else { "Show Details" }, false).stop(cx).on_click(move |_, window, _| flip_details(id, window))
    });
    gpui::div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            gpui::div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(crate::icons::glyph("report", 16., color::muted()))
                .child(gpui::div().flex_1().min_w_0().text_size(px(text::CALLOUT)).text_color(gpui::rgb(color::muted())).child(said))
                .children(toggle)
                .children(again),
        )
        .when(shown, |d| d.child(gpui::div().pl(px(27.)).text_size(px(text::META)).font_family("Geist Mono").text_color(gpui::rgb(color::muted())).child(detail)))
}

/// The name of a `packages:` entry: `gimp` (also for `nixpkgs:gimp`), `zsh` for
/// `- zsh: {...}`, a package folder's name for `../packages/tailscale`. One from a repository is
/// its address, without the commit: nixpkgs can have another program of the same name.
pub fn entry_name(entry: &Value) -> String {
    let name = without_nixpkgs(entry_key(entry));
    if ["github:", "gitlab:", "forgejo:"].iter().any(|s| name.starts_with(s)) {
        return community::address(name).to_string();
    }
    name.rsplit('/').next().unwrap_or(name).to_string()
}

/// What a `packages:` entry lists, as it's written: `nixpkgs:gimp`, `github:ada/x/packages/fzf`.
pub fn entry_key(entry: &Value) -> &str {
    match entry {
        Value::String(s) => s,
        Value::Object(m) => m.keys().next().map(String::as_str).unwrap_or_default(),
        _ => "",
    }
}

/// `nixpkgs:gimp` is `gimp`, as nami reads it.
pub fn without_nixpkgs(name: &str) -> &str {
    match name.strip_prefix(NIXPKGS) {
        Some(rest) if !rest.is_empty() && !rest.contains(':') && !rest.starts_with(['.', '/', '~', '@', '-']) => rest,
        _ => name,
    }
}

pub const NIXPKGS: &str = "nixpkgs:";

/// An app's line as the apps pages write it, its source first: `nixpkgs:gimp`, `flathub:…`,
/// `cask:…`, `github:…`. A name nami has its own package of (docker's setup, `nami_s`) stays
/// bare: its folder is found by it.
pub fn written(attr: &str, nami_s: bool) -> String {
    if nami_s || attr.is_empty() || attr.contains([':', '/']) || attr.starts_with(['.', '~', '@']) {
        attr.to_string()
    } else {
        format!("{NIXPKGS}{attr}")
    }
}

/// [`written`] for an entry: `gimp` or `{gimp: "3.0"}`.
pub fn written_value(value: &Value, nami_s: bool) -> Value {
    match value {
        Value::String(s) => Value::String(written(s, nami_s)),
        Value::Object(m) if m.len() == 1 => Value::Object(m.iter().map(|(k, v)| (written(k, nami_s), v.clone())).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod written_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_repositorys_package_isnt_nixpkgs_of_that_name() {
        assert_eq!(entry_name(&json!("github:numtide/llm-agents.nix/packages/orca")), "github:numtide/llm-agents.nix/packages/orca");
        assert_eq!(entry_name(&json!("github:ada/r/packages/atuin@v2")), "github:ada/r/packages/atuin");
        assert_eq!(entry_name(&json!({ "gitlab:gitlab-org/cli": {} })), "gitlab:gitlab-org/cli");
        assert_eq!(entry_name(&json!("nixpkgs:orca")), "orca");
        assert_eq!(entry_name(&json!("../packages/tailscale")), "tailscale");
    }

    /// Each source's line, `nixpkgs:` by default; nami's own packages and paths bare.
    #[test]
    fn each_line_carries_its_source() {
        assert_eq!(written("gimp", false), "nixpkgs:gimp");
        assert_eq!(written("python3Packages.numpy", false), "nixpkgs:python3Packages.numpy");
        assert_eq!(written("flathub:org.gimp.GIMP", false), "flathub:org.gimp.GIMP");
        assert_eq!(written("cask:visual-studio-code", false), "cask:visual-studio-code");
        assert_eq!(written("github:ada/nami-packages/packages/fzf", false), "github:ada/nami-packages/packages/fzf");
        assert_eq!(written("nixpkgs:gimp", false), "nixpkgs:gimp");
        assert_eq!(written("./packages/foo", false), "./packages/foo");
        assert_eq!(written("docker", true), "docker");
        assert_eq!(written_value(&json!({ "firefox": "150" }), false), json!({ "nixpkgs:firefox": "150" }));
        assert_eq!(written_value(&json!("gimp"), false), json!("nixpkgs:gimp"));
    }

    /// Found and removed whichever way the file has it.
    #[test]
    fn a_line_is_found_either_way() {
        assert_eq!(entry_name(&json!("nixpkgs:gimp")), "gimp");
        assert_eq!(entry_name(&json!({ "nixpkgs:firefox": "150" })), "firefox");
        assert_eq!(entry_name(&json!("flathub:org.gimp.GIMP")), "flathub:org.gimp.GIMP");
        assert!(same_entry(&json!("gimp"), &json!("nixpkgs:gimp")));
        assert!(same_entry(&json!({ "nixpkgs:firefox": "150" }), &json!({ "firefox": "150" })));
        assert!(!same_entry(&json!({ "firefox": "150" }), &json!("firefox")));
        assert!(!same_entry(&json!("gimp"), &json!("flathub:org.gimp.GIMP")));
    }
}

/// The same line, whichever way its catalog name is written (`gimp`, `nixpkgs:gimp`).
pub fn same_entry(a: &Value, b: &Value) -> bool {
    let plain = |v: &Value| match v {
        Value::String(s) => Value::String(without_nixpkgs(s).to_string()),
        Value::Object(m) if m.len() == 1 => Value::Object(m.iter().map(|(k, v)| (without_nixpkgs(k).to_string(), v.clone())).collect()),
        other => other.clone(),
    };
    plain(a) == plain(b)
}

/// Whether a `packages:` entry is a package folder: a path, or a name in the repo's packages/
/// (`dir`: the file's folder).
pub fn is_folder(dir: Option<&std::path::Path>, entry: &Value) -> bool {
    let name = match entry {
        Value::String(s) => s.as_str(),
        Value::Object(m) => m.keys().next().map(String::as_str).unwrap_or(""),
        _ => return false,
    };
    name.contains('/') || dir.is_some_and(|dir| crate::nami::existing(dir.join("../packages").join(name).join("package.nami")).is_file())
}

pub fn list_at(file: &Value, key: &str) -> Vec<String> {
    file.get(key).and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
}

/// What a file's `packages:` lists, each package its own entry: a group (`- cask:` with a list
/// under it) is its packages, each with the prefix (`cask:ghostty`; `- nodejs: 22` under
/// `- nixpkgs:` is `nixpkgs:nodejs: 22`), as nami reads it.
pub fn packages(file: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for item in file.get("packages").and_then(Value::as_array).into_iter().flatten() {
        match group_of(item) {
            Some((source, list)) => out.extend(list.iter().map(|i| prefixed(source, i))),
            None => out.push(item.clone()),
        }
    }
    out
}

/// The sources a group can be of: nami's src/config/packages.rs `sources()`.
const GROUP_SOURCES: &[&str] = &["nixpkgs", "cask", "formula", "appstore", "flathub", "aur", "github", "gitlab", "forgejo", "conda", "pypi", "npm", "crates", "go", "gem", "dotnet", "hackage", "luarocks", "swift"];

/// `- cask:` with a list under it: its source and its list. Only a list makes a group (`- go:
/// 1.22` is go at 1.22).
fn group_of(item: &Value) -> Option<(&str, &Vec<Value>)> {
    let m = item.as_object().filter(|m| m.len() == 1)?;
    let (k, v) = m.iter().next()?;
    GROUP_SOURCES.contains(&k.as_str()).then_some((k.as_str(), v.as_array()?))
}

fn prefixed(source: &str, item: &Value) -> Value {
    match item {
        Value::String(s) => Value::String(format!("{source}:{s}")),
        Value::Object(m) if m.len() == 1 => Value::Object(m.iter().map(|(k, v)| (format!("{source}:{k}"), v.clone())).collect()),
        other => other.clone(),
    }
}

/// Where `entry` (one of [`packages`]) is in the file, for `nami config json`: `packages` and
/// the item itself, or in a group, `packages` > `- cask` and the item as the group has it.
pub fn listed_at(file: &Value, entry: &Value) -> (Vec<String>, Value) {
    for item in file.get("packages").and_then(Value::as_array).into_iter().flatten() {
        if let Some((source, list)) = group_of(item) {
            if let Some(i) = list.iter().find(|i| same_entry(&prefixed(source, i), entry)) {
                return (vec!["packages".into(), format!("- {source}")], i.clone());
            }
        }
    }
    (vec!["packages".into()], entry.clone())
}

/// The edit that takes `entry` out of the file, wherever it's listed.
pub fn remove_op(file: &Value, entry: &Value) -> Value {
    let (path, value) = listed_at(file, entry);
    serde_json::json!({ "remove": { "path": path, "value": value } })
}

/// The edits that put `with` where `entry` is: in its place, or for one in a group, out of
/// the group and into `packages:` (it's another source's).
pub fn replace_ops(file: &Value, entry: &Value, with: &Value) -> Vec<Value> {
    match listed_at(file, entry) {
        (path, value) if path.len() == 1 => vec![serde_json::json!({ "replace": { "path": path, "value": value, "with": with } })],
        (path, value) => vec![serde_json::json!({ "remove": { "path": path, "value": value } }), serde_json::json!({ "add": { "path": ["packages"], "value": with } })],
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use serde_json::json;

    /// A group's packages are each listed with their source, and found where they are.
    #[test]
    fn a_group_is_its_packages() {
        let file = json!({ "packages": ["jq", { "cask": ["ghostty", "zen"] }, { "nixpkgs": ["ripgrep", { "nodejs": "22" }] }, { "go": "1.22" }] });
        assert_eq!(packages(&file), vec![json!("jq"), json!("cask:ghostty"), json!("cask:zen"), json!("nixpkgs:ripgrep"), json!({ "nixpkgs:nodejs": "22" }), json!({ "go": "1.22" })]);
        assert_eq!(packages(&file).iter().map(entry_name).collect::<Vec<_>>(), ["jq", "cask:ghostty", "cask:zen", "ripgrep", "nodejs", "go"]);
        assert_eq!(remove_op(&file, &json!("cask:zen")), json!({ "remove": { "path": ["packages", "- cask"], "value": "zen" } }));
        assert_eq!(remove_op(&file, &json!("jq")), json!({ "remove": { "path": ["packages"], "value": "jq" } }));
        assert_eq!(listed_at(&file, &json!({ "nodejs": "22" })), (vec!["packages".to_string(), "- nixpkgs".to_string()], json!({ "nodejs": "22" })));
        assert_eq!(replace_ops(&file, &json!("ripgrep"), &json!("aur:ripgrep")).len(), 2);
        assert_eq!(replace_ops(&file, &json!("jq"), &json!("aur:jq")), vec![json!({ "replace": { "path": ["packages"], "value": "jq", "with": "aur:jq" } })]);
    }

    /// Removing from a group edits the group in the file, the comments kept.
    #[test]
    fn a_groups_package_is_removed_from_the_group() {
        let text = "packages:\n  - jq\n  - cask:  # Mac apps\n      - ghostty\n      - zen  # browser\n";
        let file = serde_json::to_value(crate::nami::yaml(text).unwrap()).unwrap();
        let op = remove_op(&file, &json!("cask:zen"));
        let out = crate::config_edit::apply(text, &crate::config_edit::Op::from_json(&op.to_string()).unwrap()).unwrap();
        assert_eq!(out, "packages:\n  - jq\n  - cask:  # Mac apps\n      - ghostty\n");
    }
}
