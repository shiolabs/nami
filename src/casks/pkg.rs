//! A cask's installer package (`pkg`): Apple's installer runs it as root, so nami runs it only
//! after a question that shows exactly what runs (the command, who signed it, its scripts, where
//! its files go), never silently: without a terminal it's refused unless --yes said it first.
//!
//! What the installer put in place is recorded from its receipts (`pkgutil --files`) into the
//! cask's store path (`share/nami/pkgs/`). Once no profile has that store path any more, those
//! files are removed again (files first, then the folders they leave empty, never a folder with
//! anything else in it) and the receipts forgotten.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// Where a cask's store path has its record.
pub const RECORDS: &str = "share/nami/pkgs";

static YES: AtomicBool = AtomicBool::new(false);

/// `nami install --yes`: said yes before the question.
pub fn assume_yes() {
    YES.store(true, Ordering::Relaxed);
}

/// One package's receipt: what macOS's installer says it put in place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
    /// Its files are relative to this: the volume and the package's install location.
    pub location: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The cask's entry: `cask:zoom`.
    pub cask: String,
    pub receipts: Vec<Receipt>,
}

/// A receipt's id, as pkgutil names them: no spaces, nothing a command would read as an option.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 255 && !id.starts_with(['-', '.']) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

/// A record's file name in the store path: one per cask.
pub fn record_name(cask: &str) -> String {
    let name: String = cask.chars().map(|c| if c.is_ascii_alphanumeric() || "-._+".contains(c) { c } else { '_' }).collect();
    format!("{name}.json")
}

// ---------- What an installer package does, shown before it runs ----------

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Shown {
    pub ids: Vec<String>,
    /// Its scripts, by name (`preinstall`, `postinstall`): they run as root too.
    pub scripts: Vec<String>,
    /// Where its files go: each payload's first level, under its install location.
    pub places: Vec<String>,
    pub files: usize,
    /// Its Distribution file runs commands (`system.run`) as it checks the Mac.
    pub runs_checks: bool,
}

/// `<pkg-info identifier="…" install-location="…">`'s attribute.
pub fn attribute(xml: &str, tag: &str, name: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}"))?;
    let rest = &xml[start..];
    let end = rest.find('>')?;
    let head = &rest[..end];
    let key = format!("{name}=");
    let mut at = 0;
    while let Some(i) = head[at..].find(&key) {
        let i = at + i;
        // A whole attribute's name, not the end of another's.
        if i == 0 || head.as_bytes()[i - 1].is_ascii_whitespace() {
            let v = &head[i + key.len()..];
            let quote = v.chars().next()?;
            if quote == '"' || quote == '\'' {
                let inner = &v[1..];
                let close = inner.find(quote)?;
                return Some(inner[..close].replace("&amp;", "&").replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">"));
            }
        }
        at = i + key.len();
    }
    None
}

/// Read from the folder `pkgutil --expand-full` made of it: a product archive (a Distribution
/// and a folder per package) or one package alone.
pub fn describe(expanded: &Path) -> Shown {
    let mut shown = Shown::default();
    let mut parts = vec![expanded.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(expanded) {
        let mut inner: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.join("PackageInfo").is_file()).collect();
        inner.sort();
        parts.extend(inner);
    }
    if let Ok(text) = std::fs::read_to_string(expanded.join("Distribution")) {
        shown.runs_checks = text.contains("system.run");
    }
    for part in parts {
        let Ok(info) = std::fs::read_to_string(part.join("PackageInfo")) else { continue };
        if let Some(id) = attribute(&info, "pkg-info", "identifier") {
            shown.ids.push(id);
        }
        let location = attribute(&info, "pkg-info", "install-location").unwrap_or_else(|| "/".into());
        let payload = part.join("Payload");
        if let Ok(entries) = std::fs::read_dir(&payload) {
            let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            for n in names {
                let at = Path::new(&location).join(&n).display().to_string();
                if !shown.places.contains(&at) {
                    shown.places.push(at);
                }
            }
            shown.files += count(&payload);
        }
        if let Ok(entries) = std::fs::read_dir(part.join("Scripts")) {
            let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            for n in names {
                if !shown.scripts.contains(&n) {
                    shown.scripts.push(n);
                }
            }
        }
    }
    shown
}

fn count(dir: &Path) -> usize {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.file_type() {
        Ok(t) if t.is_dir() => count(&e.path()),
        _ => 1,
    }).sum()
}

/// Who signed it, as `pkgutil --check-signature` says: its certificate chain's first name.
pub fn signer(text: &str) -> Option<String> {
    let mut chain = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("Certificate Chain") {
            chain = true;
            continue;
        }
        if chain && let Some(name) = t.strip_prefix("1. ") {
            return Some(name.trim().to_string());
        }
    }
    None
}

/// The question's lines: what runs as root, and what it does.
pub fn question(name: &str, pkg: &Path, signed_by: Option<&str>, notarized: bool, s: &Shown, root: bool) -> String {
    let file = pkg.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let sudo = if root { "" } else { "sudo " };
    let mut out = format!("{name} comes with Apple's installer ({file}), which runs as root:\n");
    out += &format!("  {sudo}/usr/sbin/installer -pkg '{}' -target /\n", pkg.display());
    out += &format!("  Signed by: {}{}\n", signed_by.unwrap_or("nobody (it isn't signed)"), if notarized { ", notarized by Apple" } else { "" });
    if !s.scripts.is_empty() {
        out += &format!("  Its scripts run as root too: {}\n", s.scripts.join(", "));
    }
    if s.runs_checks {
        out += "  Its installer runs commands as it checks this Mac (system.run)\n";
    }
    if s.places.is_empty() {
        out += "  It puts no files in place, only what its scripts do\n";
    } else {
        let shown: Vec<&str> = s.places.iter().take(8).map(String::as_str).collect();
        let more = if s.places.len() > 8 { format!(", and {} more", s.places.len() - 8) } else { String::new() };
        out += &format!("  It puts {} in place, in {}{more}\n", files(s.files), shown.join(", "));
    }
    out += "  nami keeps its receipt, and removing the cask removes those files.\n";
    out
}

fn files(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

/// Asks, or takes --yes. Without a terminal and without --yes, nothing runs.
pub fn ask(text: &str, cask: &str) -> Result<()> {
    use std::io::{IsTerminal, Write};
    eprint!("{text}");
    if YES.load(Ordering::Relaxed) {
        eprintln!("Running it (--yes).");
        return Ok(());
    }
    if crate::errors::noninteractive() || !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err(crate::errors::coded_hint(
            crate::errors::Code::NeedsInput,
            format!("{cask} runs an installer as root, and there's nobody to ask; nothing was installed"),
            format!("Read what it runs above, then: nami install --yes {cask}"),
        ));
    }
    eprint!("Run it? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        bail!("{cask} wasn't installed: its installer didn't run");
    }
    Ok(())
}

// ---------- Running it, and its receipts ----------

fn output(cmd: &mut Command, what: &str) -> Result<String> {
    let out = cmd.stdin(Stdio::null()).output().with_context(|| format!("running {what}"))?;
    ensure!(out.status.success(), "{what}: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn expand(pkg: &Path, into: &Path) -> Result<Shown> {
    output(Command::new("/usr/sbin/pkgutil").arg("--expand-full").arg(pkg).arg(into), "pkgutil --expand-full")?;
    Ok(describe(into))
}

pub fn check_signature(pkg: &Path) -> Option<String> {
    let out = Command::new("/usr/sbin/pkgutil").arg("--check-signature").arg(pkg).stdin(Stdio::null()).output().ok()?;
    signer(&String::from_utf8_lossy(&out.stdout))
}

pub fn installed_ids() -> Result<BTreeSet<String>> {
    Ok(output(Command::new("/usr/sbin/pkgutil").arg("--pkgs"), "pkgutil --pkgs")?.lines().map(|l| l.trim().to_string()).filter(|l| valid_id(l)).collect())
}

/// `pkgutil --pkg-info`'s volume and location, joined.
pub fn location_of(info: &str) -> String {
    let field = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string());
    let volume = field("volume:").unwrap_or_else(|| "/".into());
    let location = field("location:").unwrap_or_default();
    let joined = Path::new(&volume).join(location.trim_start_matches('/'));
    let s = joined.display().to_string();
    if s.is_empty() { "/".into() } else { s }
}

pub fn receipt(id: &str) -> Result<Receipt> {
    ensure!(valid_id(id), "{id:?} isn't a receipt's name");
    let info = output(Command::new("/usr/sbin/pkgutil").arg("--pkg-info").arg(id), "pkgutil --pkg-info")?;
    let files = output(Command::new("/usr/sbin/pkgutil").arg("--files").arg(id), "pkgutil --files")?;
    Ok(Receipt { id: id.to_string(), location: location_of(&info), files: files.lines().map(String::from).filter(|l| !l.is_empty()).collect() })
}

/// Runs the installer (with sudo for someone who isn't root, which asks for their password)
/// and records what it put in place: the receipts it added, and those the package names.
pub fn run(cask: &str, pkg: &Path, shown: &Shown, root: bool) -> Result<Record> {
    let before = installed_ids().unwrap_or_default();
    let mut cmd = if root { Command::new("/usr/sbin/installer") } else {
        let mut c = Command::new("/usr/bin/sudo");
        c.arg("/usr/sbin/installer");
        c
    };
    cmd.arg("-pkg").arg(pkg).arg("-target").arg("/");
    let status = cmd.status().context("running Apple's installer")?;
    ensure!(status.success(), "Apple's installer didn't finish ({status}), so {cask} isn't installed");
    let after = installed_ids()?;
    let ids: BTreeSet<String> = after.iter().filter(|i| !before.contains(*i) || shown.ids.contains(i)).cloned().collect();
    let mut receipts = Vec::new();
    for id in ids {
        match receipt(&id) {
            Ok(r) => receipts.push(r),
            Err(e) => crate::say!("warning: couldn't read the receipt {id}: {e:#}"),
        }
    }
    Ok(Record { cask: cask.to_string(), receipts })
}

// ---------- Removing what it put in place ----------

/// Folders nami never removes, even empty.
const KEPT: &[&str] = &["/Applications", "/Library", "/Users", "/usr", "/usr/local", "/usr/local/bin", "/usr/local/lib", "/usr/local/share", "/opt", "/private", "/etc", "/var", "/tmp", "/bin", "/sbin", "/System", "/Volumes", "/Library/Application Support", "/Library/LaunchAgents", "/Library/LaunchDaemons", "/Library/Fonts", "/Library/Frameworks", "/Library/PrivilegedHelperTools", "/Library/Preferences", "/Library/Extensions"];

/// What removing a receipt's files takes: each file or link, then each folder deepest first
/// (which goes only if it's empty by then). `kind` says what's on disk now: Some(true) a
/// folder, Some(false) anything else, None nothing.
pub fn removal(r: &Receipt, kind: impl Fn(&Path) -> Option<bool>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    if !r.location.starts_with('/') || !Path::new(&r.location).components().all(|c| matches!(c, Component::RootDir | Component::Normal(_))) {
        return (files, dirs);
    }
    for f in &r.files {
        let rel = Path::new(f.trim_start_matches("./"));
        if f.is_empty() || f == "." || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            continue;
        }
        let at = Path::new(&r.location).join(rel);
        if at.components().count() < 3 || at.starts_with("/System") || KEPT.iter().any(|k| at == Path::new(k)) {
            continue;
        }
        match kind(&at) {
            Some(true) => dirs.push(at),
            Some(false) => files.push(at),
            None => {}
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    dirs.dedup();
    (files, dirs)
}

fn on_disk(p: &Path) -> Option<bool> {
    p.symlink_metadata().ok().map(|m| m.is_dir())
}

/// Removes a record's files and forgets its receipts. Someone who isn't root is asked for their
/// password by sudo; the paths go to it on stdin, never through a shell.
pub fn remove(rec: &Record, root: bool) -> Result<()> {
    use std::io::Write;
    for r in &rec.receipts {
        ensure!(valid_id(&r.id), "{:?} isn't a receipt's name", r.id);
        let (files, dirs) = removal(r, on_disk);
        if root {
            for f in &files {
                let _ = std::fs::remove_file(f);
            }
            for d in &dirs {
                let _ = std::fs::remove_dir(d);
            }
            let _ = Command::new("/usr/sbin/pkgutil").arg("--forget").arg(&r.id).stdin(Stdio::null()).stdout(Stdio::null()).status();
            continue;
        }
        let xargs = |cmd: &str, list: &[PathBuf]| -> Result<()> {
            if list.is_empty() {
                return Ok(());
            }
            let mut child = Command::new("/usr/bin/sudo").args(["/usr/bin/xargs", "-0", cmd]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().context("running sudo")?;
            let mut input = Vec::new();
            for p in list {
                use std::os::unix::ffi::OsStrExt;
                input.extend_from_slice(p.as_os_str().as_bytes());
                input.push(0);
            }
            child.stdin.take().context("sudo's input")?.write_all(&input)?;
            child.wait()?;
            Ok(())
        };
        xargs("/bin/rm", &files)?;
        xargs("/bin/rmdir", &dirs)?;
        let ok = Command::new("/usr/bin/sudo").args(["/usr/sbin/pkgutil", "--forget"]).arg(&r.id).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
        ensure!(ok, "couldn't forget the receipt {}", r.id);
    }
    Ok(())
}

// ---------- Kept in step with the profile ----------

/// Records found in a profile's casks' store paths (on disk at `phys`).
pub fn records_in(dirs: &[PathBuf]) -> BTreeMap<String, Record> {
    let mut out = BTreeMap::new();
    for d in dirs {
        for e in std::fs::read_dir(d.join(RECORDS)).into_iter().flatten().flatten() {
            if let Ok(r) = std::fs::read(e.path()).map_err(anyhow::Error::from).and_then(|t| Ok(serde_json::from_slice::<Record>(&t)?)) {
                out.insert(r.cask.clone(), r);
            }
        }
    }
    out
}

/// What was installed and no profile has now: removed. The list (`file`) says which are
/// nami's, so nothing else is touched.
pub fn sync(file: &Path, wanted: &BTreeMap<String, Record>, root: bool) {
    let had: BTreeMap<String, Record> = std::fs::read(file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
    let mut now = had.clone();
    for (cask, rec) in wanted {
        now.insert(cask.clone(), rec.clone());
    }
    for (cask, rec) in &had {
        if wanted.contains_key(cask) {
            continue;
        }
        if !root {
            crate::say!("Removing what {cask}'s installer put in place, as root: sudo asks for your password.");
        }
        match remove(rec, root) {
            Ok(()) => {
                now.remove(cask);
                crate::say!("Removed what {cask}'s installer put in place.");
            }
            Err(e) => crate::say!("warning: couldn't remove what {cask}'s installer put in place ({e:#}); nami tries again at the next change"),
        }
    }
    if now != had {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_vec_pretty(&now)
            && let Err(e) = crate::store::write_atomic(file, &text) {
                crate::say!("warning: couldn't write {}: {e:#}", file.display());
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_and_names() {
        assert!(valid_id("us.zoom.pkg.videomeeting") && valid_id("com.x-y_z+1"));
        assert!(!valid_id("-rf") && !valid_id("a b") && !valid_id("a/b") && !valid_id("") && !valid_id(".x"));
        assert_eq!(record_name("cask:ada/tools/x"), "cask_ada_tools_x.json");
        let info = "package-id: us.zoom.pkg.videomeeting\nversion: 7.2\nvolume: /\nlocation: Applications\ninstall-time: 1\n";
        assert_eq!(location_of(info), "/Applications");
        assert_eq!(location_of("package-id: x\nvolume: /\nlocation: \n"), "/");
        let sig = "Package \"x.pkg\":\n   Status: signed by a developer certificate issued by Apple for distribution\n   Notarization: trusted by the Apple notary service\n   Certificate Chain:\n    1. Developer ID Installer: Zoom Video Communications, Inc. (BJ4HAAB9B3)\n       Expires: 2027\n    2. Developer ID Certification Authority\n";
        assert_eq!(signer(sig).as_deref(), Some("Developer ID Installer: Zoom Video Communications, Inc. (BJ4HAAB9B3)"));
        assert_eq!(signer("Package \"x.pkg\":\n   Status: no signature\n"), None);
        let xml = r#"<?xml version="1.0"?><pkg-info format-version="2" xidentifier="no" identifier="us.zoom.pkg" install-location="/Applications" auth="root">"#;
        assert_eq!(attribute(xml, "pkg-info", "identifier").as_deref(), Some("us.zoom.pkg"));
        assert_eq!(attribute(xml, "pkg-info", "install-location").as_deref(), Some("/Applications"));
        assert_eq!(attribute(xml, "pkg-info", "relocatable"), None);
    }

    #[test]
    fn what_a_package_does_is_said_before() {
        let d = std::env::temp_dir().join(format!("nami-pkg-describe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = |p: &str, t: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        w("Distribution", "<installer-gui-script><script>system.run('/bin/ls')</script></installer-gui-script>");
        w("zoom.pkg/PackageInfo", r#"<pkg-info identifier="us.zoom.pkg.videomeeting" install-location="/Applications">"#);
        w("zoom.pkg/Payload/zoom.us.app/Contents/Info.plist", "x");
        w("zoom.pkg/Payload/zoom.us.app/Contents/MacOS/zoom", "x");
        w("zoom.pkg/Scripts/postinstall", "#!/bin/sh");
        w("zoom.pkg/Scripts/preinstall", "#!/bin/sh");
        w("helper.pkg/PackageInfo", r#"<pkg-info identifier="us.zoom.helper" install-location="/">"#);
        w("helper.pkg/Payload/Library/LaunchDaemons/us.zoom.plist", "x");
        let s = describe(&d);
        assert_eq!(s.ids, ["us.zoom.helper", "us.zoom.pkg.videomeeting"]);
        assert_eq!(s.scripts, ["postinstall", "preinstall"]);
        assert_eq!(s.places, ["/Library", "/Applications/zoom.us.app"]);
        assert_eq!(s.files, 3);
        assert!(s.runs_checks);
        let q = question("Zoom", Path::new("/Library/Application Support/nami/casks/zoom-1-x/nami-files/zoom.pkg"), Some("Developer ID Installer: Zoom (X)"), true, &s, false);
        assert!(q.contains("sudo /usr/sbin/installer -pkg '/Library/Application Support/nami/casks/zoom-1-x/nami-files/zoom.pkg' -target /"), "{q}");
        assert!(q.contains("Signed by: Developer ID Installer: Zoom (X), notarized by Apple"), "{q}");
        assert!(q.contains("Its scripts run as root too: postinstall, preinstall"), "{q}");
        assert!(q.contains("It puts 3 files in place, in /Library, /Applications/zoom.us.app"), "{q}");
        assert!(q.contains("runs commands as it checks"), "{q}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn removing_takes_its_files_and_folders_it_leaves_empty() {
        let d = std::env::temp_dir().join(format!("nami-pkg-remove-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let app = d.join("Applications/zoom.us.app/Contents");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Info.plist"), "x").unwrap();
        std::fs::write(d.join("Applications/mine.txt"), "mine").unwrap();
        let r = Receipt {
            id: "us.zoom".into(),
            location: d.join("Applications").display().to_string(),
            files: vec![".".into(), "zoom.us.app".into(), "zoom.us.app/Contents".into(), "zoom.us.app/Contents/Info.plist".into(), "../../etc/passwd".into(), "/etc/hosts".into(), "gone".into()],
        };
        let (files, dirs) = removal(&r, on_disk);
        assert_eq!(files, [app.join("Info.plist")]);
        assert_eq!(dirs, [app.clone(), d.join("Applications/zoom.us.app")]);
        // Kept folders and anything too near the top never go.
        let top = Receipt { id: "x".into(), location: "/".into(), files: vec!["Applications".into(), "usr/local/bin".into(), "Library".into(), "System/Library/x".into()] };
        assert_eq!(removal(&top, |_| Some(true)), (vec![], vec![]));
        let rel = Receipt { id: "x".into(), location: "../x".into(), files: vec!["a/b/c".into()] };
        assert_eq!(removal(&rel, |_| Some(false)), (vec![], vec![]));
        // As root: done here.
        remove(&Record { cask: "cask:zoom".into(), receipts: vec![Receipt { id: "us.zoom".into(), ..r }] }, true).unwrap();
        assert!(!d.join("Applications/zoom.us.app").exists());
        assert_eq!(std::fs::read_to_string(d.join("Applications/mine.txt")).unwrap(), "mine");
        assert!(remove(&Record { cask: "x".into(), receipts: vec![Receipt { id: "-rf".into(), location: "/".into(), files: vec![] }] }, true).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn records_follow_the_profile() {
        let d = std::env::temp_dir().join(format!("nami-pkg-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let files = d.join("Applications/X.app");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("x"), "x").unwrap();
        let rec = Record { cask: "cask:x".into(), receipts: vec![Receipt { id: "com.x".into(), location: d.join("Applications").display().to_string(), files: vec!["X.app".into(), "X.app/x".into()] }] };
        let path = d.join("store/aaa-cask-x-1");
        std::fs::create_dir_all(path.join(RECORDS)).unwrap();
        std::fs::write(path.join(RECORDS).join(record_name("cask:x")), serde_json::to_vec(&rec).unwrap()).unwrap();
        let wanted = records_in(std::slice::from_ref(&path));
        assert_eq!(wanted.get("cask:x"), Some(&rec));
        let list = d.join("state/pkgs.json");
        sync(&list, &wanted, true);
        assert!(files.join("x").exists());
        sync(&list, &BTreeMap::new(), true);
        assert!(!files.exists());
        let left: BTreeMap<String, Record> = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
        assert!(left.is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
