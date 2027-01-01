//! Opening things outside the window: a terminal in a project's folder
//! with its tools (`nami shell`), an editor on it, an app.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|f| f.is_file()))
}

/// Its exit is collected, so it leaves no zombie.
fn detach(mut cmd: Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("can't start {name}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// `$TERMINAL`, then the ones namiOS and common Linuxes come with.
pub fn terminal() -> Option<(&'static str, String)> {
    // A Mac's is whatever opens .command files.
    if crate::look::MAC {
        return Some(("Terminal", "open".into()));
    }
    if let Some(t) = std::env::var("TERMINAL").ok().filter(|t| which(t).is_some()) {
        return Some(("Terminal", t));
    }
    const KNOWN: [(&str, &str); 11] = [
        ("ptyxis", "Terminal"), ("kgx", "Console"), ("gnome-terminal", "Terminal"), ("konsole", "Konsole"), ("cosmic-term", "Terminal"),
        ("ghostty", "Ghostty"), ("foot", "foot"), ("alacritty", "Alacritty"), ("kitty", "kitty"), ("wezterm", "WezTerm"), ("xterm", "XTerm"),
    ];
    KNOWN.iter().find(|(bin, _)| which(bin).is_some()).map(|(bin, label)| (*label, bin.to_string()))
}

pub fn open_terminal(dir: &Path) -> Result<(), String> {
    if crate::look::MAC {
        return mac_terminal(dir);
    }
    in_terminal(dir, &[std::env::var_os("NAMI").unwrap_or_else(|| "nami".into()), "shell".into()])
}

/// A terminal window that runs `command`. (Not a Mac's.)
pub fn in_terminal(dir: &Path, command: &[std::ffi::OsString]) -> Result<(), String> {
    let (_, bin) = terminal().ok_or("No terminal found. Set TERMINAL or install one, such as Ptyxis, Konsole or foot.")?;
    let d = dir.display().to_string();
    let mut cmd = Command::new(&bin);
    let name = Path::new(&bin).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.as_str() {
        "ptyxis" => cmd.args(["--new-window", "-d", &d, "--"]),
        "kgx" | "gnome-terminal" => cmd.args([&format!("--working-directory={d}"), "--"]),
        "konsole" => cmd.args(["--workdir", &d, "-e"]),
        "ghostty" => cmd.args([&format!("--working-directory={d}"), "-e"]),
        "foot" => cmd.args(["-D", &d]),
        "alacritty" => cmd.args(["--working-directory", &d, "-e"]),
        "kitty" => cmd.args(["--directory", &d]),
        "wezterm" => cmd.args(["start", "--cwd", &d, "--"]),
        _ => cmd.args(["-e"]),
    };
    cmd.args(command).current_dir(dir);
    detach(cmd)
}

pub fn open_text_file(file: &Path, line: Option<usize>) -> Result<(), String> {
    if crate::look::MAC {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-t").arg(file);
        return detach(cmd);
    }
    if let Some(bin) = which("gnome-text-editor") {
        let mut cmd = Command::new(bin);
        if let Some(n) = line {
            cmd.arg(format!("+{n}"));
        }
        cmd.arg(file);
        return detach(cmd);
    }
    let mut cmd = Command::new("xdg-open");
    cmd.arg(file);
    detach(cmd)
}

/// What the button that shows a file in its folder says.
pub fn show_in_files_label() -> &'static str {
    if crate::look::MAC { "Show in Finder" } else { "Show in Files" }
}

/// A file, picked in its folder: Finder on a Mac (`open -R`); else the file manager, asked
/// over D-Bus (FileManager1's ShowItems) to pick it, or its folder opened when it can't be asked.
pub fn show_in_files(file: &Path) -> Result<(), String> {
    if crate::look::MAC {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-R").arg(file);
        return detach(cmd);
    }
    let file = file.to_path_buf();
    let folder = file.parent().map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    if which("gdbus").is_none() {
        let mut cmd = Command::new("xdg-open");
        cmd.arg(&folder);
        return detach(cmd);
    }
    std::thread::spawn(move || {
        let address: String = file.as_os_str().as_encoded_bytes().iter().map(|&b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let mut ask = Command::new("gdbus");
        ask.args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1", "--method", "org.freedesktop.FileManager1.ShowItems"]).arg(format!("['file://{address}']")).arg("");
        let asked = crate::bounded::output(&mut ask, std::time::Duration::from_secs(5));
        if !asked.is_some_and(|o| o.status.success()) {
            let mut cmd = Command::new("xdg-open");
            cmd.arg(&folder);
            let _ = detach(cmd);
        }
    });
    Ok(())
}

pub fn editor() -> Option<(&'static str, PathBuf)> {
    if crate::look::MAC {
        return mac_editor();
    }
    const KNOWN: [(&str, &str); 7] = [("code", "VS Code"), ("codium", "VSCodium"), ("zeditor", "Zed"), ("zed", "Zed"), ("subl", "Sublime Text"), ("kate", "Kate"), ("gnome-builder", "Builder")];
    KNOWN.into_iter().find_map(|(bin, label)| which(bin).map(|p| (label, p)))
}

/// Also looks inside the .app, since people rarely put its command on PATH.
fn mac_editor() -> Option<(&'static str, PathBuf)> {
    const KNOWN: [(&str, &str, &str, &str); 5] = [
        ("VS Code", "code", "Visual Studio Code.app", "Contents/Resources/app/bin/code"),
        ("Cursor", "cursor", "Cursor.app", "Contents/Resources/app/bin/cursor"),
        ("VSCodium", "codium", "VSCodium.app", "Contents/Resources/app/bin/codium"),
        ("Zed", "zed", "Zed.app", "Contents/MacOS/cli"),
        ("Sublime Text", "subl", "Sublime Text.app", "Contents/SharedSupport/bin/subl"),
    ];
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let folders: Vec<PathBuf> = [Some(PathBuf::from("/Applications")), home.map(|h| h.join("Applications"))].into_iter().flatten().collect();
    KNOWN.into_iter().find_map(|(label, bin, app, cli)| {
        which(bin).or_else(|| folders.iter().map(|f| f.join(app).join(cli)).find(|p| p.is_file())).map(|p| (label, p))
    })
}

/// A .command file opened as a double-click in Finder would, so macOS doesn't ask
/// to let us control another app.
fn mac_terminal(dir: &Path) -> Result<(), String> {
    use std::hash::{Hash, Hasher};
    let quote = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
    let nami = which("nami").unwrap_or_else(|| PathBuf::from(crate::nami::program()));
    // One per folder, rewritten each time, so they don't pile up.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dir.hash(&mut h);
    let file = std::env::temp_dir().join(format!("nami-shell-{:016x}.command", h.finish()));
    let text = format!("#!/bin/sh\n# Made by nami's app: `nami shell` in {}\ncd {} && exec {} shell\n", dir.display(), quote(dir), quote(&nami));
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg(&file);
    detach(cmd)
}

/// With the project's tools on PATH so its language support finds them.
/// `nami env` can download them: don't call this on the UI thread.
pub fn open_editor(dir: &Path) -> Result<(), String> {
    let (_, bin) = editor().ok_or("No code editor found. Install one, such as VS Code, Zed or Kate.")?;
    let out = Command::new(std::env::var("NAMI").unwrap_or_else(|_| "nami".into())).args(["env", "--project"]).arg(dir).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    // Found on our PATH, not the project's.
    let mut cmd = Command::new(bin);
    cmd.envs(exports(&String::from_utf8_lossy(&out.stdout))).arg(".").current_dir(dir);
    detach(cmd)
}

/// `export NAME='value'` lines (sh quoting, as `nami env` writes them).
fn exports(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.strip_prefix("export ")?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).unwrap_or(v).replace("'\\''", "'")))
        .collect()
}

#[cfg(test)]
#[test]
fn reads_exports() {
    let e = exports("export PATH='/nix/a/bin:/usr/bin'\nexport GREETING='it'\\''s'\n");
    assert_eq!(e, vec![("PATH".into(), "/nix/a/bin:/usr/bin".into()), ("GREETING".into(), "it's".into())]);
}

fn entry_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    // Flatpak's are missing from XDG_DATA_DIRS if the session started before the first install.
    let flatpak = home.iter().map(|h| h.join("flatpak/exports/share")).chain([PathBuf::from("/var/lib/flatpak/exports/share")]).collect::<Vec<_>>();
    home.into_iter().chain(std::env::split_paths(&dirs)).chain([PathBuf::from("/run/current-system/sw/share")]).chain(flatpak).map(|d| d.join("applications")).collect()
}

/// Of an app's menu entries, the one that starts it; never a hidden one.
/// None: not on the computer.
/// A menu entry's file name as a package says it: one name, not a path.
fn entry_id_ok(id: &str) -> bool {
    !id.is_empty() && !id.contains('/') && !id.contains('\0') && id != "." && id != ".."
}

pub fn app_entry(attr: &str, ids: &[String]) -> Option<PathBuf> {
    if crate::look::MAC {
        return mac_app(attr);
    }
    let short = attr.rsplit('.').next().unwrap_or(attr).to_lowercase();
    // (A menu entry's name, never a path: nothing outside the menus' folders.)
    let mut ranked: Vec<&String> = ids.iter().filter(|id| entry_id_ok(id)).collect();
    ranked.sort_by_key(|id| {
        let id = id.to_lowercase();
        if id == format!("{short}.desktop") { 0 } else if id.contains(&short) { 1 } else if id.starts_with("startcenter") { 2 } else { 3 }
    });
    let dirs = entry_dirs();
    ranked.into_iter().find_map(|id| {
        let file = dirs.iter().map(|d| d.join(id)).find(|f| f.is_file())?;
        let text = std::fs::read_to_string(&file).ok()?;
        (!text.lines().any(|l| l.trim() == "NoDisplay=true")).then_some(file)
    })
}

/// Its copy in "nami Apps" (made by nami's src/mac_apps.rs), the one Spotlight and the Dock
/// know; else, for installs from before those copies, its .app in the store via the profile.
fn mac_app(attr: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let leaf = attr.rsplit('.').next().unwrap_or(attr);
    // `.nami-apps` in each: `<name>.app<TAB><store path it was copied from>` lines, and
    // `<TAB>cask:<token>` after for one of Homebrew's casks.
    let copies: Vec<(PathBuf, String, Option<String>)> = [home.join("Applications/nami Apps"), PathBuf::from("/Applications/nami Apps")]
        .iter()
        .flat_map(|f| {
            let list = std::fs::read_to_string(f.join(".nami-apps")).unwrap_or_default();
            list.lines()
                .filter_map(|l| {
                    let mut cols = l.split('\t');
                    let (n, s) = (cols.next()?, cols.next()?);
                    Some((f.join(n), s.to_string(), cols.next().and_then(|c| c.strip_prefix("cask:")).map(String::from)))
                })
                .collect::<Vec<_>>()
        })
        .filter(|(app, _, _)| app.join("Contents").is_dir())
        .collect();
    // A cask by its token (`cask:iterm2` or `iterm2`), then by package or app name.
    let token = attr.strip_prefix("cask:").unwrap_or(attr);
    let copy = copies.iter().find(|(_, _, cask)| cask.as_deref() == Some(token))
        .or_else(|| copies.iter().find(|(_, src, _)| store_name(Path::new(src)).is_some_and(|n| named(&n, leaf))))
        .or_else(|| copies.iter().find(|(app, _, _)| app.file_stem().is_some_and(|s| letters_of(&s.to_string_lossy()) == letters_of(leaf))));
    if let Some((app, _, _)) = copy {
        return Some(app.clone());
    }
    let folders = [home.join(".local/state/nami/profile/Applications"), PathBuf::from("/nix/var/nami/profiles/default/Applications")];
    let apps: Vec<(PathBuf, PathBuf)> = folders.iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten().filter_map(|e| {
        let app = e.path();
        (app.extension()? == "app").then_some(())?;
        Some((in_store(&app)?, app))
    }).collect();
    let by_package = apps.iter().find(|(real, _)| store_name(real).is_some_and(|n| named(&n, leaf)));
    let by_app = || apps.iter().find(|(_, app)| app.file_stem().is_some_and(|s| letters_of(&s.to_string_lossy()) == letters_of(leaf)));
    by_package.or_else(by_app).map(|(real, _)| real.clone())
}

fn in_store(app: &Path) -> Option<PathBuf> {
    if let Ok(to) = std::fs::canonicalize(app) {
        if to.starts_with("/nix/store") {
            return Some(to);
        }
    }
    let plist = std::fs::read_link(app.join("Contents/Info.plist")).ok()?;
    plist.parent()?.parent().map(Path::to_path_buf).filter(|p| p.starts_with("/nix/store"))
}

/// A store path's package: `firefox-150.0` of /nix/store/<hash>-firefox-150.0/Applications/...
fn store_name(path: &Path) -> Option<String> {
    let dir = path.strip_prefix("/nix/store").ok()?.components().next()?.as_os_str().to_string_lossy().into_owned();
    dir.split_once('-').map(|(_, name)| name.to_string())
}

/// Whether a store path's name (`firefox-150.0`) is of the package `attr` names (`firefox`, not
/// `firefox-esr`).
fn named(name: &str, attr: &str) -> bool {
    let (name, attr) = (name.to_lowercase(), attr.to_lowercase());
    name == attr || name.strip_prefix(&attr).and_then(|r| r.strip_prefix('-')).is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

fn letters_of(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

#[cfg(test)]
#[test]
fn a_macs_app_is_found_by_its_package() {
    assert!(named("firefox-150.0", "firefox"));
    assert!(named("iterm2-3.5.14", "iterm2"));
    assert!(!named("firefox-esr-128.4", "firefox"));
    assert!(!named("firefoxpwa-2.0", "firefox"));
    assert_eq!(store_name(Path::new("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-150.0/Applications/Firefox.app")).as_deref(), Some("firefox-150.0"));
    assert_eq!(letters_of("Visual Studio Code"), "visualstudiocode");
}

pub fn open_app(entry: &Path) -> Result<(), String> {
    if crate::look::MAC {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg(entry);
        return detach(cmd);
    }
    let text = std::fs::read_to_string(entry).map_err(|e| format!("{}: {e}", entry.display()))?;
    // gio starts a DBusActivatable app over D-Bus, which fails silently when the session bus
    // doesn't know its service (a nami profile's): its Exec line always works.
    if let Some(gio) = which("gio").filter(|_| !dbus_activatable(&text)) {
        let mut cmd = Command::new(gio);
        cmd.arg("launch").arg(entry);
        return detach(cmd);
    }
    let exec = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").find_map(|l| l.strip_prefix("Exec=")).ok_or_else(|| format!("{} has no Exec line", entry.display()))?;
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &without_field_codes(exec)]);
    detach(cmd)
}

fn dbus_activatable(text: &str) -> bool {
    text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.trim_start().starts_with('[')).any(|l| l.trim().replace(' ', "") == "DBusActivatable=true")
}

/// Field codes (%f, %U...) are for files we don't pass.
fn without_field_codes(exec: &str) -> String {
    exec.split_whitespace().filter(|w| !(w.len() == 2 && w.starts_with('%'))).collect::<Vec<_>>().join(" ").replace("%%", "%")
}

#[cfg(test)]
#[test]
fn a_dbus_app_is_started_by_its_exec_line() {
    assert!(dbus_activatable("[Desktop Entry]\nName=Mines\nDBusActivatable=true\nExec=gnome-mines\n"));
    assert!(!dbus_activatable("[Desktop Entry]\nName=Mines\nExec=gnome-mines\n[Desktop Action x]\nDBusActivatable=true\n"));
    assert!(!dbus_activatable("[Desktop Entry]\nDBusActivatable=false\n"));
}

#[cfg(test)]
#[test]
fn exec_lines_lose_their_field_codes() {
    assert_eq!(without_field_codes("gimp-2.10 %U"), "gimp-2.10");
    assert_eq!(without_field_codes("vlc --started-from-file %U --x 100%%"), "vlc --started-from-file --x 100%");
}

#[cfg(test)]
mod entry_tests {
    #[test]
    fn an_entry_is_named_never_a_path() {
        assert!(super::entry_id_ok("org.gimp.GIMP.desktop"));
        assert!(!super::entry_id_ok("../../../tmp/evil.desktop"));
        assert!(!super::entry_id_ok("/tmp/evil.desktop"));
        assert!(!super::entry_id_ok(".."));
        assert!(!super::entry_id_ok(""));
    }
}
