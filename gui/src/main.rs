//! nami-gui: nami with a window. The files are the truth, edited in place (comments kept), and
//! each change applies as it's made, as a Mac's Settings does; only Developer mode waits for Apply.

// Built without namiOS (without the `namios` feature, as nami's public repo has it), what only
// namiOS uses of the shared parts (nami.rs's backups and installing, some of look.rs and ui.rs)
// is left unused.
#![cfg_attr(not(feature = "namios"), allow(dead_code))]

mod bounded;
#[cfg(unix)]
#[allow(dead_code)]
mod clock;
mod early;
mod editor;
#[cfg(feature = "namios")]
#[path = "../../src/bar_items.rs"]
mod bar_items;
#[path = "../../src/file_diff.rs"]
mod file_diff;
#[cfg(feature = "namios")]
#[path = "../../src/redact.rs"]
mod redact;
// nami's strict reader of nami files (Developer mode writes out what it leaves out), and for
// the tests its writer, as `nami config json` changes a file: what Settings writes is checked
// with both.
#[allow(dead_code)]
#[path = "../../src/lang.rs"]
mod lang;
#[path = "../../src/yaml_text.rs"]
#[allow(dead_code)]
mod yaml_text;
#[cfg(test)]
#[path = "../../src/config_edit.rs"]
mod config_edit;
#[cfg(test)]
#[path = "../../src/format.rs"]
#[allow(dead_code)]
mod format;
#[cfg(test)]
mod cli_check;
mod file_check;
mod file_lines;
mod folders;
mod icons;
#[allow(dead_code)]
mod designs;
mod themes;
mod input;
mod installs;
mod jobs;
mod launch;
mod look;
mod tip;
mod menu;
/// Menus need no theming of their own: the window has set it.
pub fn menu_theme(_: &mut gpui::Window, _: &mut gpui::App) {}
mod pages;
mod os;
use os::{Active, Os};
// namiOS's: its Settings pages, what they share with its desktop, its own windows (from the
// namios folder beside nami/, with the `namios` feature).
#[cfg(feature = "namios")]
#[path = "../../../namios/gui/mod.rs"]
mod namios;
#[cfg(feature = "namios")]
use namios::shared::*;
mod pictures;
mod nami;
#[cfg(target_os = "macos")]
mod mac;
mod fit;
mod motion;
mod online;
mod page_times;
mod levels;
mod picker;
mod progress;
mod ui;
mod vim;
// The namiOS USB Writer's own (stick/), for Move to namiOS (pages/move_to.rs).
#[path = "stick/release.rs"]
#[allow(dead_code)]
mod release;
#[path = "stick/disks.rs"]
#[allow(dead_code)]
mod disks;
#[path = "stick/seed.rs"]
#[allow(dead_code)]
mod seed;
#[path = "stick/gpt.rs"]
mod gpt;
#[path = "stick/write.rs"]
#[allow(dead_code)]
mod write;
#[path = "../../src/net.rs"]
#[allow(dead_code)]
mod net;
mod file_view;
mod shell;

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{App, Bounds, Entity, KeyBinding, Window, WindowBounds, WindowOptions, actions, size};
use crate::look::px;
use serde_json::Value;

pub use shell::{CHANGING, Page, Problem, Run, Shell, Taking, Undo, Undoing};
pub(crate) use shell::desktop_part;
use shell::{FIRST_LOOK, look_up};

actions!(gui, [FocusNext, FocusPrev]);

/// The page the desktop asked for, if it asked (Super+Comma, the launcher, the control center).
fn asked_page() -> Option<String> {
    // A preview leaves what's asked of Settings to Settings.
    if look::as_other_linux() {
        return None;
    }
    let file = std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?).join("nami-gui-settings");
    let text = std::fs::read_to_string(&file).ok()?;
    std::fs::remove_file(&file).ok()?;
    Some(text)
}

/// Your user.nami, read directly so the window looks right from its first frame.
fn own_file() -> Value {
    let text = std::fs::read_to_string(crate::nami::user_file()).ok();
    text.and_then(|t| crate::nami::yaml(&t).ok()).and_then(|v| serde_json::to_value(v).ok()).unwrap_or(Value::Null)
}

/// The height a bottom Dock takes when it's always shown: its icons, padding and edge (dock.rs).
fn dock_room(user: &Value) -> f32 {
    let dock = &user["namios"]["dock"];
    let bottom = dock["position"].as_str().is_none_or(|p| p == "bottom");
    if dock["on"].as_bool() != Some(true) || dock["hide"].as_bool() == Some(true) || !bottom {
        return 0.;
    }
    let icons = match &dock["size"] {
        Value::String(w) if w.trim() == "medium" => 44.,
        Value::String(w) if w.trim() == "large" => 56.,
        Value::Number(n) => n.as_f64().unwrap_or(36.) as f32,
        Value::String(w) => w.trim().trim_end_matches("px").trim().parse().unwrap_or(36.),
        _ => 36.,
    };
    icons.clamp(24., 96.) + 2. * 6. + 8.
}

/// This window's Frosted glass: an app's, so solid unless Frosted glass in apps is on
/// (`glass-in-apps`), as the desktop's settings.rs has it.
fn glass_of(user: &Value) -> crate::look::Glass {
    let look = &user["namios"]["appearance"];
    let glass = crate::look::Glass::read(look["glass"].as_str(), look["blur"].as_str(), designs::solid(designs::named(look), look["reduce-transparency"].as_bool()), look["theme"].as_str() == Some(themes::HIGH_CONTRAST));
    glass.in_apps(look["glass-in-apps"].as_bool())
}

fn follow_look(user: &Value, cx: &mut App) {
    let look = &user["namios"]["appearance"];
    themes::apply(look["theme"].as_str(), look["accent"].as_str(), designs::named(look));
    designs::apply(designs::named(look));
    #[cfg(feature = "namios")]
    component_run::follow_clock(user["namios"]["bar"]["clock"].as_str());
    crate::look::set_glass(glass_of(user));
    crate::look::set_scale(crate::look::scale_of(look["text-size"].as_str()));
    cx.set_reduce_motion(crate::designs::still(designs::named(look), look["animations"].as_bool() == Some(false)));
    crate::motion::set_reduced(look["reduce-motion"].as_bool() == Some(true));
}

/// Asked of niri on its socket, not via `niri msg`; None if it doesn't answer soon.
fn niri(request: Value) -> Option<Value> {
    use std::io::{BufRead, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(std::env::var_os("NIRI_SOCKET")?).ok()?;
    stream.set_read_timeout(Some(std::time::Duration::from_millis(500))).ok()?;
    stream.set_write_timeout(Some(std::time::Duration::from_millis(500))).ok()?;
    stream.write_all(format!("{request}\n").as_bytes()).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(stream).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// Settings' window id, if it's open (only niri can say). (Titled Apps while it shows Apps.)
fn already_open() -> Option<u64> {
    let answer = niri(serde_json::json!("Windows"))?;
    answer["Ok"]["Windows"].as_array()?.iter().find(|w| w["app_id"] == "nami-gui" && (w["title"] == "Settings" || w["title"] == "Apps"))?["id"].as_u64()
}

/// Settings is one window: whether this is it. A second start hands its page to the first and
/// brings it forward. The lock is held for the whole run, as niri sees no window until it's drawn.
fn the_only_settings() -> bool {
    static HELD: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
    // Only niri can bring it forward; elsewhere each start is a window.
    let (Some(dir), Some(_)) = (std::env::var_os("XDG_RUNTIME_DIR"), std::env::var_os("NIRI_SOCKET")) else { return true };
    // A preview gets a window of its own, next to Settings.
    if look::as_other_linux() {
        return true;
    }
    let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(Path::new(&dir).join("nami-gui-settings.lock")) else { return true };
    if file.try_lock().is_ok() {
        let _ = HELD.set(file);
        return true;
    }
    // An app from the launcher: the one running takes it, as it is, window or none.
    if install_app().is_some() {
        return false;
    }
    let asked = if let Some(f) = open_file_arg() {
        Some(format!("file:{}", f.display()))
    } else if std::env::args().any(|a| a == "--install") {
        Some("install".into())
    } else if std::env::args().any(|a| a == "--apps") {
        // (Apps' Get Apps: the Dock's and the launcher's Apps, the welcome's.)
        Some("discover".into())
    } else {
        std::env::args().skip_while(|a| a != "--page").nth(1)
    };
    let file = Path::new(&dir).join("nami-gui-settings");
    match asked {
        Some(page) => {
            let _ = std::fs::write(&file, page);
        }
        // Just its window (the running one may have none), unless the desktop asked for a page already.
        None => {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
                let _ = f.write_all(b"show");
            }
        }
    }
    for _ in 0..40 {
        if let Some(id) = already_open() {
            niri(serde_json::json!({"Action": {"FocusWindow": {"id": id}}}));
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    false
}

/// `--open-file <path>`: a download to install (.deb, .rpm, AppImage, tarball; `nami open-package`).
fn open_file_arg() -> Option<PathBuf> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let at = args.iter().position(|a| a == "--open-file")?;
    let p = PathBuf::from(args.get(at + 1)?);
    Some(std::fs::canonicalize(&p).unwrap_or(p))
}

/// `--install-app <attr>`: from the launcher, to install that app without a window.
fn install_app() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == "--install-app").and_then(|i| args.get(i + 1).cloned())
}

/// Settings, kept as long as it runs: its window can close while an app goes on.
struct Main {
    _held: Entity<Shell>,
}
impl gpui::Global for Main {}

fn open_window(shell: Entity<Shell>, cx: &mut App) {
    // As tall as the sidebar wants, but never taller than niri's max-height rule, so it's drawn at
    // its final size from the first frame.
    let screen = cx.primary_display().map(|d| d.bounds().size.height.as_f32()).unwrap_or(800.);
    let room = if look::own_frame() { 2. * look::FRAME_INSET } else { 0. };
    // Centred on the screen, it stays clear of a Dock that's always shown at the bottom.
    let dock = 2. * dock_room(&own_file());
    let bounds = Bounds::centered(None, size(px(980. + room), gpui::px((760. * crate::look::scale()).min(780.).min(screen - 56. - dock).max(520.) + room)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some(look::app_id().into()),
            titlebar: Some(if look::MAC {
                gpui::TitlebarOptions { title: Some("nami".into()), appears_transparent: true, traffic_light_position: Some(gpui::point(gpui::px(look::MAC_BUTTONS.0), gpui::px(look::MAC_BUTTONS.1))) }
            } else {
                gpui::TitlebarOptions { title: Some(if look::as_other_linux() { "Settings on Other Distributions" } else if look::own_frame() { "nami" } else { "Settings" }.into()), ..Default::default() }
            }),
            // Own frame: round on its shadow, so what's outside the corners shows through.
            window_decorations: look::decorations(),
            window_background: if look::own_frame() { gpui::WindowBackgroundAppearance::Transparent } else { gpui::WindowBackgroundAppearance::Opaque },
            ..Default::default()
        },
        |window, cx| {
            follow_theme(window);
            window.observe_window_appearance(|window, _| follow_theme(window)).detach();
            shell.update(cx, |_, cx| {
                cx.observe_window_activation(window, |this, window, cx| {
                    if window.is_window_active() {
                        this.look_again(cx);
                    }
                    // (The sidebar's pick: the accent in front, grey behind.)
                    cx.notify();
                })
                .detach();
            });
            shell
        },
    )
    .unwrap_or_else(|e| no_window(&e.to_string()));
    cx.activate(true);
}

fn main() {
    page_times::started();
    // On a Mac, nami's programs on PATH first: started from Finder, it only has launchd's.
    #[cfg(target_os = "macos")]
    mac::prepare();
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("nami-gui {}", option_env!("NAMI_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")));
        return;
    }
    look::set_type();
    input::set_inset();
    if Active::command(&std::env::args().skip(1).collect::<Vec<_>>()) {
        return;
    }
    if pages::move_to::command(&std::env::args().skip(1).collect::<Vec<_>>()) {
        return;
    }
    if let Some(attr) = install_app() {
        if let Err(e) = installs::ask(&attr) {
            eprintln!("can't ask for {attr}: {e}");
            std::process::exit(1);
        }
    }
    if Active::run_apart() {
        return;
    }
    let own_window = Active::own_window_asked();
    if !own_window && !the_only_settings() {
        return;
    }
    // Asked now, alongside gpui's start, so it's known by the time the window is.
    std::thread::spawn(|| *DESKTOP_DARK);
    if !own_window {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(crate::page_times::took("first look (role, files)", look_up)));
        if let Ok(mut f) = FIRST_LOOK.lock() {
            *f = Some(rx);
        }
        // (Not for an app installed from the launcher: no window.)
        if install_app().is_none() {
            shell::start_early();
        }
    }
    let app = gpui_platform::application().with_assets(icons::Assets);
    #[cfg(target_os = "macos")]
    mac::on_reopen(&app);
    app.run(move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        mac::menus(cx);
        // Apps' pictures are made sharp for their size in the background: redraw as they come.
        // (As they're made, not looked for: those made together, a quarter second apart at
        // most, are drawn once.)
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            let mut made = pictures::changes();
            while made.next().await.is_some() {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                while made.try_recv().is_ok() {}
                let _ = cx.update(|cx| cx.refresh_windows());
                // (And the files they were made from, drawn till then, let go of.)
                let _ = cx.update(pictures::forget_replaced);
            }
        })
        .detach();
        // Geist is bundled so it's the same everywhere (the usual variable fonts lose their bold in gpui).
        let fonts = [&include_bytes!("../fonts/Geist-Regular.ttf")[..], include_bytes!("../fonts/Geist-Medium.ttf"), include_bytes!("../fonts/Geist-Light.ttf"), include_bytes!("../fonts/Geist-SemiBold.ttf"), include_bytes!("../fonts/Geist-Bold.ttf")];
        cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).chain(crate::designs::fonts()).collect()).expect("nami-gui's fonts");
        input::bind_keys(cx);
        editor::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("tab", FocusNext, None), KeyBinding::new("shift-tab", FocusPrev, None)]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() && !cx.has_global::<Main>() {
                cx.quit();
            }
        })
        .detach();
        if own_window && Active::open_own_window(cx) {
            return;
        }
        let shell = cx.new(Shell::new);
        shell.update(cx, |shell, cx| shell.take_first_look(cx));
        cx.set_global(Main { _held: shell.clone() });
        if install_app().is_none() {
            open_window(shell.clone(), cx);
        }
        if std::env::args().any(|a| a == "--smoke-test") {
            smoke_test(shell, cx);
        }
    });
}

/// `--smoke-test` (CI's, on each Mac): opens the window, waits for nami's first look and a frame,
/// then exits. Changes nothing; fails after 60 seconds.
fn smoke_test(shell: Entity<Shell>, cx: &mut App) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DREW: AtomicBool = AtomicBool::new(false);
    let started = std::time::Instant::now();
    cx.spawn(async move |cx| {
        let mut asked = false;
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
            let done = cx.update(|cx| {
                let looked = shell.read(cx).first_looked();
                let window = cx.windows().into_iter().next();
                if let (Some((page, nami)), Some(window)) = (looked, window) {
                    if DREW.load(Ordering::Relaxed) {
                        if let Err(why) = letters(cx) {
                            eprintln!("nami-gui: the window drew, but no letters: {why}");
                            std::process::exit(1);
                        }
                        println!("nami-gui: the window opened and drew, at {page:?} (nami answered: {nami})");
                        cx.quit();
                        return true;
                    }
                    if !asked {
                        asked = true;
                        let _ = window.update(cx, |_, window, _| {
                            window.on_next_frame(|_, _| DREW.store(true, Ordering::Relaxed));
                            window.refresh();
                        });
                    }
                }
                if started.elapsed() > std::time::Duration::from_secs(60) {
                    eprintln!("nami-gui: the window didn't open and draw in 60 seconds");
                    std::process::exit(1);
                }
                false
            });
            if done {
                return;
            }
        }
    })
    .detach();
}

/// The smoke test's check that text is really drawn. gpui's macOS part built without its
/// `font-kit` feature drops every letter yet still lays text out monospaced; nami.app 0.21.0
/// shipped so.
fn letters(cx: &App) -> Result<(), String> {
    let text = cx.text_system();
    let names = text.all_font_names();
    for family in ["Geist", "Geist Mono"] {
        if !names.iter().any(|n| n == family) {
            return Err(format!("the text system has no {family} ({} fonts in it)", names.len()));
        }
    }
    let geist = text.resolve_font(&gpui::font("Geist"));
    let width = |c| text.advance(geist, px(13.), c).map(|a| f32::from(a.width)).map_err(|e| e.to_string());
    let (i, w) = (width('i')?, width('W')?);
    if !(i > 0. && w > i * 2.) {
        return Err(format!("Geist's i and W are {i} and {w} wide"));
    }
    Ok(())
}

/// The window couldn't open (gpui needs Vulkan, or a display): say so in the terminal and a
/// notification, since from the app menu nothing else would show.
fn no_window(why: &str) -> ! {
    // A Mac draws with Metal, which every Mac nami runs on has.
    if look::MAC {
        eprintln!("nami's window couldn't open: {why}. Use `nami --help` in Terminal to do the same things there.");
        std::process::exit(1)
    }
    let say = format!("nami's window couldn't open: {why}. The window needs Vulkan. Run `nami doctor` to check the graphics drivers, or use `nami --help` to do the same things from the terminal.");
    eprintln!("{say}");
    let _ = std::process::Command::new("notify-send").args(["--app-name=nami", "--", "nami's window couldn't open", &say]).status();
    std::process::exit(1)
}

/// Light or dark, as the window opens. gpui assumes light until the portal answers over D-Bus,
/// after the window's up, so a dark desktop's window would flash white as niri animates it
/// open. So it's asked first.
fn follow_theme(window: &mut Window) {
    use std::sync::atomic::{AtomicBool, Ordering};
    // Whether gpui has said dark yet: a just-started portal says light a few times first.
    static HEARD_DARK: AtomicBool = AtomicBool::new(false);
    let says_dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
    if says_dark {
        HEARD_DARK.store(true, Ordering::Relaxed);
    }
    let dark = match std::env::var("NAMI_THEME").as_deref() {
        Ok("dark") => true,
        Ok("light") => false,
        _ if says_dark || HEARD_DARK.load(Ordering::Relaxed) => says_dark,
        // gpui's light before it ever said dark: follow the desktop (asked again later, as it may have just changed).
        _ => match *DESKTOP_DARK {
            Some(true) if ui::color::DARK.load(Ordering::Relaxed) => desktop_dark_now().unwrap_or(true),
            Some(dark) => dark,
            None => false,
        },
    };
    ui::color::DARK.store(dark, Ordering::Relaxed);
    window.refresh();
}

fn desktop_dark_now() -> Option<bool> {
    gnome_scheme_dark(&crate::bounded::text("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"], std::time::Duration::from_millis(500)))
}

/// Whether the desktop is dark, asked once: GNOME's colour scheme from dconf (milliseconds; the
/// portal, just after login, takes a third of a second to start), else the portal's
/// `color-scheme` (1 dark, 2 light) if it answers quickly.
static DESKTOP_DARK: std::sync::LazyLock<Option<bool>> = std::sync::LazyLock::new(|| {
    if look::MAC {
        return None;
    }
    if let Some(dark) = desktop_dark_now() {
        return Some(dark);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ask = || -> Option<bool> {
            let conn = zbus::blocking::Connection::session().ok()?;
            let reply = conn.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.Settings"), "ReadOne", &("org.freedesktop.appearance", "color-scheme")).ok()?;
            let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
            color_scheme_dark(&value)
        };
        let _ = tx.send(ask());
    });
    rx.recv_timeout(std::time::Duration::from_millis(400)).ok().flatten()
});

fn gnome_scheme_dark(said: &str) -> Option<bool> {
    match said.trim().trim_matches('\'') {
        "prefer-dark" => Some(true),
        "prefer-light" | "default" => Some(false),
        _ => None,
    }
}

/// The portal's colour scheme (a u32, sometimes wrapped in a variant): 1 dark, 2 light, 0 none.
fn color_scheme_dark(value: &zbus::zvariant::Value) -> Option<bool> {
    match value {
        zbus::zvariant::Value::Value(inner) => color_scheme_dark(inner),
        zbus::zvariant::Value::U32(1) => Some(true),
        zbus::zvariant::Value::U32(2) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn the_portals_dark_is_one() {
    use zbus::zvariant::Value;
    assert_eq!(color_scheme_dark(&Value::U32(1)), Some(true));
    assert_eq!(color_scheme_dark(&Value::U32(2)), Some(false));
    // A just-started portal answers 0, so GNOME's setting is asked.
    assert_eq!(color_scheme_dark(&Value::U32(0)), None);
    assert_eq!(color_scheme_dark(&Value::Value(Box::new(Value::U32(1)))), Some(true));
    assert_eq!(gnome_scheme_dark("'prefer-dark'\n"), Some(true));
    assert_eq!(gnome_scheme_dark("'default'"), Some(false));
    assert_eq!(gnome_scheme_dark(""), None);
}

#[cfg(test)]
mod dock_tests {
    #[test]
    fn the_window_keeps_clear_of_an_always_shown_dock() {
        let file = |y: &str| serde_json::to_value(crate::nami::yaml(y).unwrap()).unwrap();
        assert_eq!(super::dock_room(&file("namios:\n  dock:\n    on: true\n")), 56.);
        assert_eq!(super::dock_room(&file("namios:\n  dock:\n    on: true\n    size: large\n")), 76.);
        assert_eq!(super::dock_room(&file("namios:\n  dock:\n    on: true\n    hide: true\n")), 0.);
        assert_eq!(super::dock_room(&file("namios:\n  dock:\n    on: true\n    position: left\n")), 0.);
        assert_eq!(super::dock_room(&serde_json::Value::Null), 0.);
    }
}
