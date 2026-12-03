//! Settings and the files, kept in step both ways. Each change Settings writes shows its line
//! for a few seconds, with Show in File; a row's right-click asks for it again. Changes made by
//! hand or by `nami` show within a second; a file with a mistake gets a calm banner and the
//! last working values stay.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{Context, Div, ElementId, FontWeight, div, rgb};

use crate::file_diff::{self, Mark, Row};
use crate::look::px;
use crate::look::text;
use crate::ui::color;
use crate::{Page, Shell};

pub const SHOWN: Duration = Duration::from_secs(6);
const EVERY: Duration = Duration::from_millis(700);

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub file: PathBuf,
    /// As Developer mode names it: user.nami.yaml, system.nami.yaml, ann/user.nami.yaml.
    pub name: String,
    /// e.g. `namios.appearance.blur`.
    pub path: Vec<String>,
    pub what: String,
    pub more: usize,
    pub line: Option<usize>,
    pub at: Instant,
    /// From a row's right-click: stays until the next one.
    pub asked: bool,
}

impl Said {
    pub fn fresh(&self) -> bool {
        self.asked || self.at.elapsed() < SHOWN
    }

    pub fn text(&self) -> String {
        let more = if self.more > 0 { format!("  (and {} more)", self.more) } else { String::new() };
        format!("{} · {}{more}", self.name, self.what)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mistake {
    pub file: PathBuf,
    pub name: String,
    pub line: Option<usize>,
    pub message: String,
}

pub fn name_of(g: &Shell, file: &Path) -> String {
    let same = |p: &Path| p == file || p.canonicalize().ok().is_some_and(|c| file.canonicalize().ok().is_some_and(|f| f == c));
    if let Ok(role) = &g.role {
        // (By the name it has: user.nami.yaml, or user.nami until it's renamed.)
        let named = |p: &Path, new: &str| p.file_name().map_or(new.to_string(), |n| n.to_string_lossy().into_owned());
        if same(&role.user) {
            return named(&role.user, "user.nami.yaml");
        }
        if same(&role.system) {
            return named(&role.system, "system.nami.yaml");
        }
    }
    // Someone else's file: their login and the file name.
    let parent = file.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match parent {
        Some(p) if matches!(name.split('.').next(), Some("user" | "package")) && crate::nami::is_nami_file(&name) => format!("{p}/{name}"),
        _ => name,
    }
}

fn shown_value(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => "~".into(),
        other => other.to_string(),
    }
}

/// e.g. `namios.appearance.blur: wallpaper`, `packages: + gimp`.
pub fn what_of(r: &Row) -> String {
    let dotted = r.path.join(".");
    let parent = r.path[..r.path.len().saturating_sub(1)].join(".");
    let last = r.path.last().cloned().unwrap_or_default();
    match (r.mark, r.item) {
        (Mark::Added, true) => format!("{parent}: + {last}{}", r.to.as_ref().map(|v| format!(" {v}")).unwrap_or_default()),
        (Mark::Removed, true) => format!("{parent}: − {last}"),
        (Mark::Removed, false) => format!("{dotted}: reset to default"),
        _ => format!("{dotted}: {}", r.to.clone().unwrap_or_default()),
    }
}

/// Falls back to the edit itself when the file can't be read.
pub fn from_written(name: String, file: &Path, before: Option<&str>, after: Option<&str>, op: Option<&serde_json::Value>) -> Option<Said> {
    let rows: Option<Vec<Row>> = match (before, after) {
        (Some(b), Some(a)) => file_diff::changes(b, a).ok().map(|s| s.into_iter().flat_map(|s| s.rows).collect()),
        _ => None,
    };
    let (path, what, more) = match rows.as_deref() {
        Some([]) => return None,
        Some(rows) => (rows[0].path.clone(), what_of(&rows[0]), rows.len() - 1),
        None => {
            let op = op?;
            let (kind, body) = op.as_object()?.iter().next()?;
            let path: Vec<String> = body["path"].as_array()?.iter().map(shown_value).collect();
            let value = &body["value"];
            let dotted = path.join(".");
            let what = match kind.as_str() {
                "add" => format!("{dotted}: + {}", shown_value(value)),
                "remove" => format!("{dotted}: − {}", shown_value(value)),
                "unset" => format!("{dotted}: reset to default"),
                _ => format!("{dotted}: {}", shown_value(value)),
            };
            (path, what, 0)
        }
    };
    let refs: Vec<&str> = path.iter().map(String::as_str).collect();
    let line = after.and_then(|t| file_diff::line_of(t, &refs)).map(|(l, _)| l);
    Some(Said { file: file.to_path_buf(), name, path, what, more, line, at: Instant::now(), asked: false })
}

/// From a row's right-click.
pub fn for_setting(g: &Shell, path: &[&str]) -> Option<Said> {
    let file = g.file(false)?;
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let found = file_diff::line_of(&text, path);
    let whole = found.is_some_and(|(_, d)| d == path.len());
    let value = path.iter().fold(&g.user, |v, k| &v[*k]);
    let dotted = path.join(".");
    let what = if whole { format!("{dotted}: {}", shown_value(value)) } else { format!("{dotted}: not set, using default") };
    Some(Said { name: name_of(g, &file), file, path: path.iter().map(|s| s.to_string()).collect(), what, more: 0, line: found.map(|(l, _)| l), at: Instant::now(), asked: true })
}

pub fn take_written(g: &mut Shell, cx: &mut Context<Shell>) {
    let written = crate::nami::written();
    let Some(said) = written.iter().rev().find_map(|w| from_written(name_of(g, &w.file), &w.file, w.before.as_deref(), w.after.as_deref(), w.op.as_ref())) else { return };
    g.said_file = Some(said);
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(SHOWN + Duration::from_millis(50)).await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

pub fn line(said: &Said, id: &str, cx: &mut Context<Shell>) -> Div {
    let (file, at) = (said.file.clone(), said.line);
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().flex_1().min_w_0().truncate().font_family("Geist Mono").text_size(px(text::META)).text_color(rgb(color::muted())).child(said.text()))
        .child(
            div()
                .id(ElementId::Name(format!("show-in-file-{id}").into()))
                .flex_none()
                .text_size(px(text::META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(color::accent()))
                .cursor_pointer()
                .press()
                .hover(|s| s.underline())
                .role(gpui::Role::Link)
                .aria_label("Show in File")
                .on_click(cx.listener(move |this, _, _, cx| show_in_file(this, &file, at, cx)))
                .child("Show in File"),
        )
}

pub fn under_row(g: &Shell, path: &[&str], cx: &mut Context<Shell>) -> Option<gpui::AnyElement> {
    let said = g.said_file.as_ref().filter(|s| s.fresh() && s.path.iter().map(String::as_str).eq(path.iter().copied()))?;
    Some(crate::motion::enter(ElementId::Name(format!("file-line-{}", path.join(".")).into()), line(said, &path.join("."), cx).px(px(14.)).pb(px(8.)).mt(px(-4.))))
}

/// Outside a settings row (Apps, People, ...): a small card at the bottom of the page.
pub fn toast(g: &Shell, in_row: bool, cx: &mut Context<Shell>) -> Option<Div> {
    let said = g.said_file.as_ref().filter(|s| s.fresh() && !in_row)?;
    Some(
        div()
            .absolute()
            .bottom(px(16.))
            .right(px(crate::look::shape::GUTTER))
            .max_w(px(520.))
            .px(px(14.))
            .py(px(9.))
            .rounded(px(crate::look::shape::CONTROL))
            .border_1()
            .border_color(color::hairline())
            .bg(rgb(color::panel()))
            .shadow(crate::look::soft_shadow())
            .child(line(said, "toast", cx)),
    )
}

/// In Developer mode its own editor; otherwise Text Editor.
pub fn show_in_file(g: &mut Shell, file: &Path, line: Option<usize>, cx: &mut Context<Shell>) {
    if g.dev.on {
        let files = crate::pages::dev::files(g);
        let same = |p: &Path| p == file || p.canonicalize().ok().is_some_and(|c| file.canonicalize().ok().is_some_and(|f| f == c));
        if let Some(i) = files.iter().position(|(_, p)| same(p)) {
            crate::pages::dev::open(g, i, cx);
            g.page = Page::File(i);
            if let Some(n) = line {
                g.dev.editor.update(cx, |e, cx| e.go_to_line(n, cx));
                scroll_to_line(n, cx);
            }
            cx.notify();
            return;
        }
    }
    g.problem = crate::launch::open_text_file(file, line).err().map(crate::Problem::under("The file didn't open."));
    cx.notify();
}

/// Puts line `n` a third of the way down, once the page with it is drawn.
fn scroll_to_line(n: usize, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        for wait in [60, 200] {
            cx.background_executor().timer(Duration::from_millis(wait)).await;
            let _ = this.update(cx, |g, cx| {
                let Some(top) = g.dev.editor.read(cx).line_top(n) else { return };
                let view = g.page_scroll.bounds();
                let at = g.page_scroll.offset();
                let y = (at.y - (top - view.top() - view.size.height / 3.)).min(gpui::px(0.));
                g.page_scroll.set_offset(gpui::point(at.x, y));
                cx.notify();
            });
        }
    })
    .detach();
}

fn stamp(file: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(file).ok()?;
    Some((m.modified().ok()?, m.len()))
}

pub fn watch(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let mut seen: Vec<(PathBuf, Option<(SystemTime, u64)>)> = Vec::new();
        loop {
            cx.background_executor().timer(EVERY).await;
            let Ok(files) = this.update(cx, |g, _| g.role.as_ref().ok().map(|r| if r.admin { vec![r.user.clone(), r.system.clone()] } else { vec![r.user.clone()] }).unwrap_or_default()) else { return };
            let now: Vec<(PathBuf, Option<(SystemTime, u64)>)> = files.iter().map(|f| (f.clone(), stamp(f))).collect();
            if seen.is_empty() || now.len() != seen.len() {
                seen = now;
                continue;
            }
            // If not taken (a change is going in), it's looked at again next time.
            if now != seen && this.update(cx, |g, cx| g.files_changed(cx)).unwrap_or(false) {
                seen = now;
            }
        }
    })
    .detach();
}

/// Line and message from nami's error (`... at line 12 column 3`).
pub fn mistake_in(name: String, file: &Path, said: &str) -> Mistake {
    let line = said.split(" line ").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse().ok());
    let message = said.split(" at line ").next().unwrap_or(said).trim();
    // Without the path in front: the banner names the file. And without `line 4: ` (nami's own
    // words for a YAML mistake have it): the banner says where.
    let message = [".nami.yaml: ", ".nami.yml: ", ".nami: "].iter().find_map(|e| message.rsplit_once(e)).map_or(message, |(_, m)| m).trim();
    let message = message.strip_prefix("line ").and_then(|r| r.split_once(": ")).filter(|(n, _)| n.parse::<usize>().is_ok()).map_or(message, |(_, m)| m);
    Mistake { file: file.to_path_buf(), name, line, message: message.to_string() }
}

pub fn banner(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let m = g.mistake.as_ref()?;
    let (file, at) = (m.file.clone(), m.line);
    let where_ = m.line.map(|l| format!(" on line {l}")).unwrap_or_default();
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .mx(px(crate::look::shape::GUTTER))
            // In Developer mode nothing's above it, so keep clear of the window's top.
            .when(g.dev.on, |d| d.mt(px(16.)))
            .mb(px(8.))
            .px(px(14.))
            .py(px(10.))
            .rounded(px(crate::look::shape::CONTROL))
            .bg(rgb(color::accent_soft()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(format!("{} has an error{where_}: {}", m.name, m.message)))
                    .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("Settings show the last working version until the error is fixed.")),
            )
            .child(
                crate::ui::button("mistake-show", "Show in File", false, true).on_click(cx.listener(move |this, _, _, cx| show_in_file(this, &file, at, cx))),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_says_its_line() {
        let before = "namios:\n  appearance:\n    blur: off\n";
        let after = "namios:\n  appearance:\n    blur: wallpaper\n";
        let s = from_written("user.nami.yaml".into(), Path::new("/h/user.nami.yaml"), Some(before), Some(after), None).unwrap();
        assert_eq!(s.text(), "user.nami.yaml · namios.appearance.blur: wallpaper");
        assert_eq!(s.line, Some(3));
    }

    #[test]
    fn an_app_added_and_taken_off() {
        let before = "packages:\n  - firefox\n";
        let after = "packages:\n  - firefox\n  - gimp\n";
        let s = from_written("system.nami.yaml".into(), Path::new("/etc/nami/system.nami.yaml"), Some(before), Some(after), None).unwrap();
        assert_eq!(s.what, "packages: + gimp");
        assert_eq!(s.line, Some(3));
        let s = from_written("system.nami.yaml".into(), Path::new("/etc/nami/system.nami.yaml"), Some(after), Some(before), None).unwrap();
        assert_eq!(s.what, "packages: − gimp");
        assert_eq!(s.line, Some(1));
    }

    #[test]
    fn the_same_text_says_nothing() {
        assert!(from_written("user.nami.yaml".into(), Path::new("/u"), Some("a: 1\n"), Some("a: 1  # x\n"), None).is_none());
    }

    #[test]
    fn unread_it_says_the_edit() {
        let op = serde_json::json!({ "set": { "path": ["timezone"], "value": "Europe/Copenhagen" } });
        let s = from_written("system.nami.yaml".into(), Path::new("/c"), None, None, Some(&op)).unwrap();
        assert_eq!(s.what, "timezone: Europe/Copenhagen");
        assert_eq!(s.line, None);
    }

    #[test]
    fn a_person_added_says_how_many_more() {
        let before = "users:\n  ann:\n    admin: true\n";
        let after = "users:\n  ann:\n    admin: true\n  bo:\n    name: Bo\n    child: true\n";
        let s = from_written("system.nami.yaml".into(), Path::new("/c"), Some(before), Some(after), None).unwrap();
        assert_eq!(s.what, "users.bo.name: Bo");
        assert_eq!(s.more, 1);
        assert_eq!(s.line, Some(5));
    }

    #[test]
    fn a_mistakes_line() {
        let m = mistake_in("user.nami.yaml".into(), Path::new("/u"), "/home/ada/user.nami.yaml: did not find expected key at line 12 column 3, while parsing a block mapping");
        assert_eq!(m.line, Some(12));
        assert_eq!(m.message, "did not find expected key");
        let m = mistake_in("user.nami.yaml".into(), Path::new("/u"), "unknown key `namioss`");
        assert_eq!(m.line, None);
        // nami's strict reader's words, with what to do: the line said once.
        let said = super::super::nami::failed(br#"{"error":{"code":"invalid_file","hint":"line it up with `on:` or with `dock:`, by where it belongs","message":"reading /home/ada/user.nami.yaml: line 4: `size:` is indented less than `on:` above it, and more than `dock:` on line 2"}}"#, b"error: can't read /home/ada/user.nami.yaml: line 4: ...");
        let m = mistake_in("user.nami.yaml".into(), Path::new("/u"), &said);
        assert_eq!(m.line, Some(4));
        assert_eq!(m.message, "`size:` is indented less than `on:` above it, and more than `dock:` on line 2 (line it up with `on:` or with `dock:`, by where it belongs)");
        assert_eq!(super::super::nami::failed(b"", b"error: no such file\n"), "error: no such file");
    }
}
