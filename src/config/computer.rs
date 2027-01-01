//! A computer's own keys in system.nami, read on any distribution into `Config.os`.
//! namiOS makes the computer from them; elsewhere check and apply say which only work on namiOS.

use std::collections::BTreeMap;

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Deserializer};

use crate::settings::Settings;

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Os {
    /// The desktops to pick from on the login screen; the first is the default.
    #[serde(default, deserialize_with = "one_or_many")]
    pub desktop: Vec<String>,
    /// The display manager by its service name, `gdm` or `greetd`. With several, the system
    /// file's own choice, else the first desktop's.
    #[serde(default, rename = "login-screen")]
    pub login_screen: Option<String>,
    /// Whose computer it is, as a package it lists says (`provides: distribution:`).
    pub distribution: Option<Distribution>,
    /// Which package fills each of a desktop's roles, by its session: what its packages say
    /// (`provides`). Not one that's a desktop by listing a login screen.
    #[serde(default, rename = "desktop-roles")]
    pub roles: BTreeMap<String, Roles>,
    pub hostname: Option<String>,
    pub timezone: Option<String>,
    pub language: Option<String>,
    pub keyboard: Option<String>,
    #[serde(default)]
    pub users: BTreeMap<String, User>,
    #[serde(default)]
    pub settings: Option<Settings>,
    /// What the computer is made of. nami's own files list theirs here, so an ordinary
    /// computer that includes them doesn't get them.
    #[serde(default)]
    pub packages: Vec<String>,
    #[serde(default)]
    pub without: Vec<String>,
    /// Like `files:`, which wins where both set one.
    #[serde(default)]
    pub files: serde_yaml::Mapping,
    #[serde(default)]
    pub services: serde_yaml::Mapping,
    /// Units started with the computer, where their [Install] says, as `systemctl enable` does.
    #[serde(default)]
    pub start: Vec<String>,
    #[serde(default, rename = "start-per-person")]
    pub start_per_person: Vec<String>,
    #[serde(default, deserialize_with = "crate::yaml_text::text_map")]
    pub environment: BTreeMap<String, String>,
    /// "MODE path" programs that run as root, like `4755 bin/sudo`, copied to /run/wrappers/bin;
    /// `4755 <package>:<path>` when the path is in that package alone (a package's own `setuid:`).
    #[serde(default)]
    pub wrappers: Vec<String>,
    /// PAM lines for every way to log in, each after nami's own of that kind.
    #[serde(default)]
    pub login: Vec<String>,
    /// PAM rules for programs that check who you are: `login`, `su` (root goes ahead,
    /// anyone else gives their password), or the rules themselves.
    #[serde(default, rename = "login-services")]
    pub login_services: BTreeMap<String, String>,
    /// Groups everyone or the admins join; the group itself comes from a package's sysusers.
    #[serde(default)]
    pub groups: BTreeMap<String, String>,
    /// NSS modules tried before DNS (`mdns_minimal [NOTFOUND=return]`), found in the packages.
    #[serde(default, rename = "name-lookup")]
    pub name_lookup: Vec<String>,
    /// Units a package needs but doesn't bring, since nixpkgs leaves some to NixOS, or
    /// drop-ins like `gdm.service.d/nami.conf`. `user/` before the name makes it per person.
    #[serde(default)]
    pub units: BTreeMap<String, String>,
    /// Services that mustn't run, like systemd's network manager next to NetworkManager.
    #[serde(default)]
    pub mask: Vec<String>,
    /// Files made from what's installed: a path and a shell command writing it to $out.
    /// $packages is every package's folder; coreutils, grep, sed, find and `build-tools` are there.
    #[serde(default)]
    pub build: BTreeMap<String, String>,
    /// Packages `build` uses, fetched for it but not put on the computer.
    #[serde(default, rename = "build-tools")]
    pub build_tools: Vec<String>,
    #[serde(default, rename = "early-boot")]
    pub early_boot: Vec<String>,
    /// Programs the initrd needs before the root is mounted, like `bin/cryptsetup`.
    #[serde(default, rename = "initrd-programs")]
    pub initrd_programs: Vec<String>,
    #[serde(default, rename = "initrd-modules")]
    pub initrd_modules: Vec<String>,
    /// The kernel by nixpkgs name, `linux` by default; kernel packages are built for it.
    #[serde(default)]
    pub kernel: Option<String>,
    /// Out-of-tree kernel module packages; they join the kernel's own in /lib/modules.
    #[serde(default, rename = "kernel-modules")]
    pub kernel_modules: Vec<String>,
    #[serde(default)]
    pub firmware: Vec<String>,
    /// Graphics drivers, gathered in /run/opengl-driver where OpenGL, EGL, Vulkan and GBM look.
    #[serde(default)]
    pub graphics: Vec<String>,
    #[serde(default, rename = "graphics-32bit")]
    pub graphics_32bit: Vec<String>,
    /// Libraries for programs built for other distributions, through nix-ld at /lib64.
    #[serde(default)]
    pub libraries: Vec<String>,
    #[serde(default, rename = "kernel-options")]
    pub kernel_options: Vec<String>,
    /// Checks that the computer works: a command whose output matches `expect`. tests/usb.sh runs them.
    #[serde(default)]
    pub checks: BTreeMap<String, Check>,
    /// Secure Boot: where shim, signed by Microsoft, and MokManager come from.
    #[serde(default, rename = "secure-boot")]
    pub secure_boot: Option<SecureBootFiles>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub run: String,
    pub expect: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecureBootFiles {
    pub shim: Download,
    pub mokmanager: Download,
}

/// A file in a Debian package: mirrors tried in order, its sha256 and the file's path.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    #[serde(deserialize_with = "one_or_many")]
    pub from: Vec<String>,
    pub sha256: String,
    pub file: String,
}

/// A desktop's four parts, each by the package that is it (config/provides.rs).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Roles {
    /// The desktop's own.
    pub package: String,
    pub compositor: Compositor,
    pub shell: DesktopShell,
    pub lock_screen: LockScreen,
    pub notifications: Notifications,
    /// By role, the desktop's own package that another one is in place of.
    #[serde(default)]
    pub was: BTreeMap<String, String>,
}

impl Os {
    /// Each role of the desktop and its package, when one isn't the desktop's own.
    pub fn replaced(&self) -> Vec<String> {
        self.roles.values().map(Roles::shown).find(|l| !l.is_empty()).unwrap_or_default()
    }
}

impl Roles {
    /// Each role and its package, a line each, when any isn't the desktop's own:
    /// `lock-screen    dux (was namios-shell)`.
    pub fn shown(&self) -> Vec<String> {
        if self.was.is_empty() {
            return Vec::new();
        }
        [("compositor", &self.compositor.package), ("shell", &self.shell.package), ("lock-screen", &self.lock_screen.package), ("notifications", &self.notifications.package)]
            .iter()
            .map(|(role, package)| match self.was.get(*role) {
                Some(was) => format!("{role:<14} {package} (was {was})"),
                None => format!("{role:<14} {package}"),
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compositor {
    pub package: String,
    pub session: String,
    /// The user unit its session starts: the shell's is wanted by it.
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopShell {
    pub package: String,
    /// Without `.service`.
    pub service: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockScreen {
    pub package: String,
    pub command: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notifications {
    pub package: String,
}

/// What a distribution made with nami is called: on the boot menu, in os-release and in Settings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Distribution {
    pub id: String,
    pub name: String,
    pub homepage: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    #[serde(default)]
    pub admin: bool,
    pub name: Option<String>,
    pub password: Option<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    /// The keys they log in with from another computer: the lines of their `.pub` files.
    #[serde(default, rename = "ssh-key", deserialize_with = "one_or_many")]
    pub ssh_key: Vec<String>,
    /// The shell their terminals and SSH logins open: zsh or fish.
    #[serde(default, rename = "login-shell")]
    pub login_shell: Option<String>,
    /// A child: no sudo, no apps of their own, and malcontent's parental controls.
    #[serde(default)]
    pub child: bool,
    /// When a child may log in, `07:00-20:00`; their session ends at the end.
    pub hours: Option<String>,
    /// Apps a child can't use: off their menu, and their desktop won't start them.
    #[serde(default)]
    pub without: Vec<String>,
}

/// A public key's line, as `ssh-keygen` writes it to a .pub file: its kind, the key, a comment.
pub fn ssh_key(line: &str) -> Result<()> {
    ensure!(!line.contains("PRIVATE KEY"), "that's the private key, which never leaves its computer: give the line of the .pub file next to it");
    ensure!(!line.contains(['\n', '\r']), "one line, as in the .pub file (several keys are a list)");
    let mut words = line.split_whitespace();
    let (kind, key) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let known = ["ssh-ed25519", "ssh-rsa", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521", "sk-ssh-ed25519@openssh.com", "sk-ecdsa-sha2-nistp256@openssh.com"];
    ensure!(known.contains(&kind), "the line of a .pub file, like ssh-ed25519 AAAA... ada@laptop");
    // (The key says its kind again, in front: one cut short or of another kind isn't one.)
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(key).map_err(|_| anyhow!("the key after {kind} isn't whole"))?;
    let said = bytes.get(..4).map(|n| u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize).and_then(|n| bytes.get(4..4 + n));
    ensure!(said == Some(kind.as_bytes()) && bytes.len() > 4 + kind.len() + 32, "the key after {kind} isn't whole");
    Ok(())
}

/// `07:00-20:00` as seconds after midnight; the end may be 24:00.
pub fn parse_hours(s: &str) -> Option<(u32, u32)> {
    let time = |t: &str| -> Option<u32> {
        let (h, m) = t.trim().split_once(':')?;
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (m < 60 && (h < 24 || (h == 24 && m == 0)) && t.trim().len() == 5).then_some(h * 3600 + m * 60)
    };
    let (from, to) = s.split_once('-')?;
    let (from, to) = (time(from)?, time(to)?);
    (from < to).then_some((from, to))
}

pub(crate) fn one_or_many<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Either::deserialize(d)? {
        Either::One(s) => vec![s],
        Either::Many(v) => v,
    })
}

/// The desktops of the computer loaded last; none means a text console, like a server.
pub fn desktops() -> Vec<String> {
    let mut out = crate::config::folder_desktops();
    for d in super::provides::providers("desktop").into_iter().flat_map(|(n, s)| [n, s]) {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// The group of the computer's children, whom the parental controls' login rules cover.
pub const CHILDREN: &str = "children";

pub fn check(os: &Os) -> Vec<String> {
    let mut out = Vec::new();
    for d in &os.desktop {
        let known = desktops();
        if !known.contains(d) {
            let hint = if known.is_empty() { String::new() } else { format!(": listed here: {}", known.join(", ")) };
            out.push(format!("os.desktop: no desktop {d} (a desktop is a package that provides one, `desktop` in `provides`, or lists a login screen, gdm or namios-greeter{hint})"));
        }
    }
    for (g, who) in &os.groups {
        if !matches!(who.as_str(), "everyone" | "admins") {
            out.push(format!("os.groups.{g}: {who:?}: everyone or admins"));
        }
    }
    for (name, u) in &os.users {
        let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && name.len() <= 32
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !ok || ["root", "nobody", "nami"].contains(&name.as_str()) {
            out.push(format!("os.users.{name}: a user name is lowercase letters, digits, - and _ (and not a system account's)"));
        }
        if let Some(p) = &u.password
            && !p.starts_with('$') {
                out.push(format!("os.users.{name}.password: give the hash (`mkpasswd`), never the password itself; or leave it out and `nami usb` asks"));
            }
        for k in &u.ssh_key {
            if let Err(e) = ssh_key(k) {
                out.push(format!("os.users.{name}.ssh-key: {e}"));
            }
        }
        if let Some(sh) = u.login_shell.as_deref().filter(|s| !crate::home::LOGIN_SHELLS.contains(s)) {
            out.push(format!("os.users.{name}.login-shell: {sh:?}: {}", if sh == "bash" { "bash is the default: leave login-shell out" } else { "zsh or fish" }));
        }
        if u.child && u.admin {
            out.push(format!("os.users.{name}: a child can't be an admin too (child: true or admin: true)"));
        }
        if !u.child && (u.hours.is_some() || !u.without.is_empty()) {
            let key = if u.hours.is_some() { "hours" } else { "without" };
            out.push(format!("os.users.{name}.{key}: limits are for a child (child: true)"));
        }
        if let Some(h) = u.hours.as_deref().filter(|h| parse_hours(h).is_none()) {
            out.push(format!("os.users.{name}.hours: {h:?}: from-to in 24-hour time, like 07:00-20:00"));
        }
        for g in &u.groups {
            let ok = g.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_') && g.len() <= 32 && g.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
            if !ok || g == "wheel" || g == CHILDREN {
                out.push(format!("os.users.{name}.groups: {g}: a group's name, lowercase letters, digits, - and _ (`admin true` for wheel, `child true` for children)"));
            }
        }
    }
    if let Some(h) = &os.hostname
        && (h.is_empty() || h.len() > 63 || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || h.starts_with('-')) {
            out.push(format!("os.hostname: {h:?}: letters, digits and -"));
        }
    out
}

pub fn timezone_ok(zone: &str) -> bool {
    !zone.is_empty() && !zone.starts_with('/') && !zone.split('/').any(|c| c == ".." || c.is_empty()) && zone.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c))
}

/// Passwords from `--password-stdin`, by login, for whoever has no hash in the file.
pub(crate) static PASSWORDS: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();

pub fn password_from_stdin() -> Result<()> {
    let mut all = std::collections::BTreeMap::new();
    for line in std::io::stdin().lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        let (login, password) = line.split_once(':').ok_or_else(|| anyhow!("--password-stdin: a line is login:password, as chpasswd reads"))?;
        ensure!(!password.is_empty(), "--password-stdin: {login}'s password is empty");
        all.insert(login.to_string(), password.to_string());
    }
    ensure!(!all.is_empty(), "--password-stdin: no login:password lines");
    let _ = PASSWORDS.set(all);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_time_zone_is_a_name_under_zoneinfo() {
        assert!(timezone_ok("Europe/Copenhagen") && timezone_ok("UTC") && timezone_ok("America/Argentina/Buenos_Aires") && timezone_ok("Etc/GMT+5"));
        for bad in ["", "/etc/shadow", "../etc/shadow", "Europe/../../etc", "a b", "Europe//Paris", "x;rm"] {
            assert!(!timezone_ok(bad), "{bad}");
        }
    }

    /// `text` with its `packages: [..]` examples written as paths.
    pub(crate) fn listing(text: &str) -> String {
        let Some((head, rest)) = text.split_once("packages: [") else { return text.to_string() };
        let (list, tail) = rest.split_once(']').unwrap();
        let ex = |p: &str| if std::path::Path::new(&crate::config::tests::ex(p)).is_dir() { crate::config::tests::ex(p) } else { p.to_string() };
        let list: Vec<String> = list.split(',').map(|p| ex(p.trim())).collect();
        format!("{head}packages: [{}]{tail}", list.join(", "))
    }

    #[test]
    fn desktops_are_the_packages_with_a_login_screen() {
        crate::config::load_text(&listing("packages: [niri, htop]\n"), "t", Path::new(".")).unwrap();
        assert_eq!(desktops(), ["niri-desktop", "niri"], "niri listed alone is the small desktop on it");
        let os = Os { desktop: vec!["xfce".into(), "mate".into()], ..Default::default() };
        let errs = check(&os);
        assert!(errs[0].contains("no desktop xfce") && errs[1].contains("listed here: niri-desktop, niri"), "{errs:?}");
    }

    #[test]
    fn a_package_listing_a_desktop_only_picks_the_login_screen() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        // namios lists niri, which brings GDM, and namiOS's own login screen, greetd, which is nearer and wins.
        let c = crate::config::load_text(&listing("packages: [namios]\n"), "t", Path::new(".")).unwrap();
        let os = c.os.unwrap();
        assert_eq!(desktops(), ["namios-desktop", "niri"], "by its session, or the package that provides it");
        assert_eq!(os.desktop, ["niri"]);
        assert_eq!(os.login_screen.as_deref(), Some("greetd"));
        // niri's unused GDM is left out, with the GNOME shell it brings.
        assert!(!os.packages.iter().any(|p| p == "gdm" || p == "gnome-shell"), "{:?}", os.packages);
        // The folder builds nami's niri, so it's listed by path.
        assert!(os.packages.iter().any(|p| p.ends_with("/niri")));
    }

    /// Someone's own desktop next to namiOS's: `desk`, with GDM, in `dir`.
    pub(crate) fn a_desk(dir: &Path) {
        std::fs::create_dir_all(dir.join("desk")).unwrap();
        std::fs::write(dir.join("desk/package.nami"), listing("packages: [base, gdm, foot]\n")).unwrap();
    }

    #[test]
    fn namios_with_another_desktop() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("nami-another-desktop-{}", std::process::id()));
        a_desk(&dir);
        let c = crate::config::load_text(&listing("packages: [namios-bare, ./desk, git]\ndesktop: desk\nlogin-screen: greetd\nusers: { ada: { admin: true } }\n"), "t", &dir).unwrap();
        let os = c.os.unwrap();
        assert_eq!(os.desktop, ["desk", "niri"]);
        assert!(check(&os).is_empty(), "{:?}", check(&os));
        // The file's packages are its own; the computer gets what all its sets bring.
        assert_eq!(c.packages.iter().map(|p| p.rsplit('/').next().unwrap()).collect::<Vec<_>>(), ["namios-bare", "desk", "git"]);
        for p in ["niri", "nautilus", "firefox", "foot", "systemd"] {
            assert!(os.packages.iter().any(|x| x.rsplit('/').next() == Some(p)), "no {p}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn checks() {
        crate::config::load_text(&listing("packages: [niri]\n"), "t", Path::new(".")).unwrap();
        let os = |y: &str| serde_yaml::from_str::<Os>(y).unwrap();
        assert!(check(&os("desktop: xfce\nusers: { a: {} }"))[0].contains("no desktop xfce"));
        assert!(check(&os("desktop: niri")).is_empty());
        assert!(check(&os("{}")).is_empty(), "no desktop: a text console");
        assert!(!check(&os("desktop: niri\nusers: { Ada: {} }")).is_empty());
        assert!(!check(&os("desktop: niri\nusers: { ada: { password: hunter2 } }")).is_empty());
        assert!(serde_yaml::from_str::<Os>("desktops: [niri]").is_err());
        assert!(check(&os("users: { ada: { child: true, hours: 07:00-20:00, without: [discord] } }")).is_empty());
        assert!(check(&os("users: { ada: { child: true, admin: true } }"))[0].contains("can't be an admin too"));
        assert!(check(&os("users: { ada: { hours: 07:00-20:00 } }"))[0].contains("ada.hours: limits are for a child"));
        assert!(check(&os("users: { ada: { without: [steam] } }"))[0].contains("ada.without"));
        assert!(check(&os("users: { ada: { child: true, hours: 7-20 } }"))[0].contains("like 07:00-20:00"));
        assert!(check(&os("users: { ada: { groups: [children] } }"))[0].contains("child true"));
    }

    #[test]
    fn an_ssh_key_is_a_whole_public_one() {
        let good = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJq8Zq1r0m3v5x7z9B1D3F5H7J9L1N3P5R7T9V1X3Z5b ada@laptop";
        assert!(ssh_key(good).is_ok(), "{:?}", ssh_key(good));
        for (bad, why) in [
            (concat!("-----BEGIN OPENSSH PRIV", "ATE KEY-----"), "never leaves its computer"),
            ("AAAAC3NzaC1lZDI1NTE5AAAAIJq8Zq1r0m3v5x7z9B1D3F5H7J9L1N3P5R7T9V1X3Z5b", "a .pub file"),
            ("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJq8Zq1r0m3v", "isn't whole"),
            ("ssh-rsa AAAAC3NzaC1lZDI1NTE5AAAAIJq8Zq1r0m3v5x7z9B1D3F5H7J9L1N3P5R7T9V1X3Z5b", "isn't whole"),
            ("ssh-ed25519 AAAA\nssh-ed25519 BBBB", "one line"),
        ] {
            assert!(ssh_key(bad).unwrap_err().to_string().contains(why), "{bad}");
        }
        let os = |y: &str| serde_yaml::from_str::<Os>(y).unwrap();
        assert!(check(&os(&format!("users: {{ ada: {{ admin: true, ssh-key: {good} }} }}"))).is_empty());
        assert!(check(&os("users: { ada: { ssh-key: [nope] } }"))[0].contains("ada.ssh-key"));
    }

    #[test]
    fn a_childs_hours() {
        assert_eq!(parse_hours("07:00-20:00"), Some((25200, 72000)));
        assert_eq!(parse_hours("06:30-24:00"), Some((23400, 86400)));
        assert_eq!(parse_hours(" 07:00 - 20:30 "), Some((25200, 73800)));
        for bad in ["20:00-07:00", "07:00-07:00", "7:00-20:00", "07:60-20:00", "24:30-25:00", "07:00", "now-later"] {
            assert_eq!(parse_hours(bad), None, "{bad}");
        }
    }
}
