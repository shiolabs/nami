//! Uninstall nami…: nami itself off this computer, for people who don't use a terminal. On a Mac
//! in the nami menu and on Installed; on another Linux on Installed. Never on namiOS, where nami
//! is the system (its preview of another distribution only says what it would do).
//!
//! It asks first, then the system's password prompt (pkexec, or osascript on a Mac) runs
//! `nami self-uninstall --yes`. A cancelled prompt changes nothing, quietly. Once it's done the
//! app quits: the uninstaller took it away too.

use gpui::prelude::*;
use gpui::{Context, Div, FontWeight, div, relative, rgb};

use crate::look::{Stop, color, px, text};
use crate::Shell;

#[derive(Default)]
pub enum Uninstall {
    #[default]
    Idle,
    Asking,
    /// The password given (or being asked for): nami's uninstaller is running.
    Working,
    /// It's done: nami is gone. Quit is all that's left.
    Done,
    Failed(String),
    /// namiOS's preview of another distribution: what would have happened.
    Previewed,
}

/// Where a Mac's nami keeps its store (nami's mac_store, install-mac.sh).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MacStore {
    /// /nix links to nami's folder (new installs): it goes whole.
    Folder,
    /// The Nix Store volume nami made (earlier installs): it goes whole.
    Volume,
    /// Nix's own /nix, or one made by hand: only nami's part goes.
    Shared,
}

impl MacStore {
    pub fn here() -> MacStore {
        use std::path::Path;
        if Path::new("/nix/var/nix/db/db.sqlite").exists() {
            MacStore::Shared
        } else if std::fs::read_link("/nix").is_ok_and(|t| {
            // (However the link's written: from /, absolute, or by the Data volume's path.)
            let t = t.strip_prefix("/").unwrap_or(&t);
            t.strip_prefix("System/Volumes/Data").unwrap_or(t) == Path::new("nami/nix")
        }) {
            MacStore::Folder
        } else if Path::new("/Library/LaunchDaemons/dev.namios.store.plist").exists() {
            MacStore::Volume
        } else {
            MacStore::Shared
        }
    }
}

pub fn asking_words(mac: bool, store: MacStore) -> (&'static str, String, &'static str) {
    let (computer, store) = match (mac, store) {
        (true, MacStore::Volume) => ("Mac", "and the Nix Store volume it keeps them on"),
        (true, MacStore::Folder) => ("Mac", "and /nix, the folder it keeps them in"),
        (true, MacStore::Shared) => ("Mac", "and its part of /nix"),
        _ => ("computer", "and its store in /nix"),
    };
    let goes = format!("This uninstalls nami itself from this {computer}, not one app: nami, this app, every app and tool installed with nami, {store}.");
    let stays = if mac {
        "nami doesn't change your user.nami or your home folder. To remove one app instead, click Remove on its page."
    } else {
        "nami doesn't change your user.nami, system.nami or home folder. To remove one app instead, click Remove on its page."
    };
    ("Uninstall nami?", goes, stays)
}

/// A word for the shell, whatever's in it: in single quotes.
pub(crate) fn shell_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// A Mac's `do shell script` of `run` with administrator privileges, asking with `prompt`: the
/// escaping is for AppleScript's own quotes.
pub(crate) fn as_mac_administrator(run: &str, prompt: &str) -> (String, Vec<String>) {
    let script = format!("do shell script \"{}\" with prompt \"{prompt}\" with administrator privileges", run.replace('\\', "\\\\").replace('"', "\\\""));
    ("/usr/bin/osascript".into(), vec!["-e".into(), script])
}

/// (program, arguments) that run it with an administrator's password. `nami`: nami's path.
pub fn command(mac: bool, nami: &str) -> (String, Vec<String>) {
    if mac {
        as_mac_administrator(&format!("{} self-uninstall --yes", shell_word(nami)), "nami wants to uninstall nami from this Mac.")
    } else {
        (crate::nami::pkexec().into(), vec![nami.into(), "self-uninstall".into(), "--yes".into()])
    }
}

/// A cancelled prompt changes nothing and says nothing. pkexec: 126, the dialog dismissed;
/// 127, not authorized. osascript: error -128, "User canceled.".
pub fn cancelled(mac: bool, code: Option<i32>, said: &str) -> bool {
    if mac { said.contains("(-128)") || said.contains("User canceled") } else { matches!(code, Some(126 | 127)) }
}

/// nami's own folder's binary, as root runs it: the system's, never what NAMI names.
pub(crate) fn nami_path(mac: bool) -> String {
    let places: &[&str] = if mac { &["/nix/var/nami/bin/nami"] } else { &crate::nami::NAMI_AS_ROOT };
    places.iter().find(|p| std::path::Path::new(p).is_file()).unwrap_or(&places[0]).to_string()
}

/// Whether this is namiOS itself (not its preview of another distribution).
fn real_namios(g: &Shell) -> bool {
    !crate::look::MAC && (g.nami_os || std::path::Path::new("/etc/namios").exists())
}

/// Whether Uninstall nami… is offered here: wherever nami is, but namiOS.
pub fn offered(g: &Shell) -> bool {
    g.role.is_ok() && (!real_namios(g) || crate::look::as_other_linux())
}

pub fn ask(g: &mut Shell, cx: &mut Context<Shell>) {
    if offered(g) && matches!(g.uninstall, Uninstall::Idle | Uninstall::Failed(_) | Uninstall::Previewed) {
        g.uninstall = Uninstall::Asking;
        cx.notify();
    }
}

/// Esc: puts the question away (not while it's uninstalling, or once it's done).
pub fn back(g: &mut Shell) -> bool {
    match g.uninstall {
        Uninstall::Asking | Uninstall::Failed(_) | Uninstall::Previewed => {
            g.uninstall = Uninstall::Idle;
            true
        }
        _ => false,
    }
}

fn go(g: &mut Shell, cx: &mut Context<Shell>) {
    if real_namios(g) {
        g.uninstall = Uninstall::Previewed;
        cx.notify();
        return;
    }
    g.uninstall = Uninstall::Working;
    cx.notify();
    let mac = crate::look::MAC;
    let (program, args) = command(mac, &nami_path(mac));
    Shell::later(cx, move || std::process::Command::new(&program).args(&args).stdin(std::process::Stdio::null()).output(), move |g, out, _| {
        g.uninstall = match out {
            Ok(o) if o.status.success() => Uninstall::Done,
            Ok(o) => {
                let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                if cancelled(mac, o.status.code(), &said) { Uninstall::Idle } else { Uninstall::Failed(said.trim().to_string()) }
            }
            Err(e) => Uninstall::Failed(format!("Couldn't ask for an administrator's password ({}): {e}", if mac { "osascript" } else { "pkexec" })),
        };
    });
}

pub fn row(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    if !offered(g) {
        return None;
    }
    let version = g.updates.nami.as_ref().and_then(|n| n.as_ref().ok()).map(|n| format!("Version {}", n.current));
    let busy = g.busy();
    Some(
        div().flex().flex_col().gap(px(8.)).mt(px(4.)).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("nami")).child(
            crate::ui::sheet().child(
                crate::ui::sheet_row(true)
                    .py(px(12.))
                    .child(crate::icons::glyph("mark", 30., color::text()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child("nami"))
                            .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(version.map_or_else(|| "nami itself, and every app installed with it".to_string(), |v| format!("{v} · nami itself, and every app installed with it")))),
                    )
                    .child(crate::ui::grey("uninstall-nami", "Uninstall nami…").stop(cx).when(busy, |b| b.opacity(0.45)).when(!busy, |b| b.on_click(cx.listener(|g, _, _, cx| ask(g, cx))))),
            ),
        ),
    )
}

pub fn overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<gpui::AnyElement> {
    use crate::look::{button, destructive_button};
    let mac = crate::look::MAC;
    let body = |t: String| div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(t);
    let title = |t: &str| div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(t.to_string());
    let buttons = || div().flex().justify_end().gap(px(8.)).mt(px(8.));
    let card = match &g.uninstall {
        Uninstall::Idle => return None,
        Uninstall::Asking => {
            let (t, goes, stays) = asking_words(mac, MacStore::here());
            div()
                .child(title(t))
                .child(body(goes))
                .child(body(stays.to_string()))
                .child(
                    buttons()
                        .child(button("uninstall-cancel", "Cancel", false, true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                            g.uninstall = Uninstall::Idle;
                            cx.notify();
                        })))
                        .child(destructive_button("uninstall-go", "Uninstall nami").stop(cx).on_click(cx.listener(|g, _, _, cx| go(g, cx)))),
                )
        }
        Uninstall::Working => div()
            .child(div().flex().items_center().gap(px(10.)).child(crate::motion::spinner("uninstall-spin", 16., color::muted(), true)).child(title("Uninstalling nami…")))
            .child(body("nami and the apps installed with it are being removed. This takes a moment.".into())),
        Uninstall::Done => div()
            .child(title("nami is uninstalled"))
            .child(body(if mac { "Your user.nami and your home folder are unchanged. To use nami again, install it from namios.dev." } else { "Your nami files and your home folder are unchanged. To use nami again, install it from namios.dev." }.into()))
            .child(buttons().child(button("uninstall-quit", "Quit", true, true).stop(cx).on_click(|_, _, cx| cx.quit()))),
        Uninstall::Failed(said) => div()
            .child(title("nami couldn't be uninstalled"))
            .child(crate::pages::trouble("uninstall-failed", "nami's uninstaller stopped before it finished.", said.clone(), cx))
            .child(buttons().child(button("uninstall-ok", "OK", true, true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                g.uninstall = Uninstall::Idle;
                cx.notify();
            })))),
        Uninstall::Previewed => div()
            .child(title("Preview"))
            .child(body("On another distribution, nami would now be uninstalled. Nothing was removed.".into()))
            .child(buttons().child(button("uninstall-ok", "OK", true, true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                g.uninstall = Uninstall::Idle;
                cx.notify();
            })))),
    };
    Some(dialog("uninstall-ask", "Uninstall nami", card, cx))
}

/// A dialog over the window, as a Mac's alerts: the window dimmed, nothing under it reachable.
pub fn dialog(id: &'static str, label: &'static str, card: Div, _cx: &mut Context<Shell>) -> gpui::AnyElement {
    div()
        .id(gpui::ElementId::Name(format!("{id}-over").into()))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::look::frame_round())
        .bg(color::dim())
        .occlude()
        .child(crate::motion::enter(
            id,
            card.id(gpui::ElementId::Name(format!("{id}-card").into()))
                .w(px(440.))
                .max_w(relative(0.92))
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(24.))
                .rounded(crate::look::round(crate::look::shape::CARD))
                .bg(rgb(color::panel()))
                .border_1()
                .border_color(rgb(color::line()))
                .shadow(crate::look::lifted_shadow())
                .role(gpui::Role::Dialog)
                .aria_label(label),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_its_nami_itself_and_what_stays() {
        let (title, goes, stays) = asking_words(false, MacStore::Shared);
        assert_eq!(title, "Uninstall nami?");
        assert!(goes.contains("nami itself") && goes.contains("not one app") && goes.contains("every app and tool installed with nami"), "{goes}");
        assert!(stays.contains("user.nami") && stays.contains("system.nami") && stays.contains("home folder"), "{stays}");
        let (_, goes, stays) = asking_words(true, MacStore::Volume);
        assert!(goes.contains("from this Mac") && goes.contains("Nix Store volume"), "{goes}");
        assert!(!stays.contains("system.nami"));
        let (_, goes, _) = asking_words(true, MacStore::Folder);
        assert!(goes.contains("/nix, the folder it keeps them in") && !goes.contains("volume"), "{goes}");
        let (_, goes, _) = asking_words(true, MacStore::Shared);
        assert!(!goes.contains("volume"), "Nix's volume stays: {goes}");
        for (a, b, c) in [asking_words(false, MacStore::Shared), asking_words(true, MacStore::Volume), asking_words(true, MacStore::Folder), asking_words(true, MacStore::Shared)] {
            assert!(!format!("{a}{b}{c}").to_lowercase().contains("tray"));
        }
    }

    #[test]
    fn the_systems_own_prompt_runs_nami_self_uninstall() {
        let (p, args) = command(false, "/nami/bin/nami");
        assert!(p.starts_with('/') && p.ends_with("/pkexec"), "{p}");
        assert_eq!(args, vec!["/nami/bin/nami".to_string(), "self-uninstall".into(), "--yes".into()]);
        let (p, args) = command(true, "/nix/var/nami/bin/nami");
        assert_eq!(p, "/usr/bin/osascript");
        assert_eq!(args[0], "-e");
        assert_eq!(args[1], "do shell script \"'/nix/var/nami/bin/nami' self-uninstall --yes\" with prompt \"nami wants to uninstall nami from this Mac.\" with administrator privileges");
        // A path with a space or a quote is still one word to the shell.
        let (_, args) = command(true, "/x y/it's \"n\"");
        assert_eq!(args[1], "do shell script \"'/x y/it'\\\\''s \\\"n\\\"' self-uninstall --yes\" with prompt \"nami wants to uninstall nami from this Mac.\" with administrator privileges");
        // And NAMI never picks what runs as root: it's one of the system's own places.
        assert!(crate::nami::NAMI_AS_ROOT.contains(&nami_path(false).as_str()));
        assert_eq!(nami_path(true), "/nix/var/nami/bin/nami");
    }

    #[test]
    fn a_cancelled_prompt_is_nothing() {
        assert!(cancelled(false, Some(126), ""));
        assert!(cancelled(false, Some(127), "Error executing command as another user: Not authorized"));
        assert!(!cancelled(false, Some(1), "error: nami's uninstaller isn't here"));
        assert!(cancelled(true, Some(1), "0:76: execution error: User canceled. (-128)"));
        assert!(!cancelled(true, Some(1), "error: something else (-1)"));
    }
}
