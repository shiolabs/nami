//! Where a Mac keeps /nix. macOS keeps `/` read-only, so /nix is made at each start from
//! /etc/synthetic.conf, in one of two ways (install-mac.sh):
//!   - a folder (new installs): `nix<TAB>System/Volumes/Data/nami/nix` makes /nix a link to
//!     /System/Volumes/Data/nami/nix, a plain folder at the top of the Mac's own Data volume
//!     (everything nami installs lives under a `nami` folder; /nix is the link packages need).
//!     Uninstalling is removing the folder and that line.
//!   - a volume (installs before this): `nix` makes an empty /nix, and the "Nix Store" APFS
//!     volume is mounted on it by the LaunchDaemon dev.namios.store.
//!
//! Store paths are always named /nix/store/..., never the folder /nix leads to: that's what
//! packages' programs name, what the store's database holds and what the catalog's paths are.
//! [`logical`] turns a path something resolved (`realpath`, `canonicalize`) back into that.

use std::path::{Path, PathBuf};

/// The folder a new install keeps /nix in: at the top of the Data volume, the writable place
/// synthetic.conf(5) gives for such a link.
pub const FOLDER: &str = "/System/Volumes/Data/nami/nix";
/// What /nix links to, as /etc/synthetic.conf says it (relative to `/`): install-mac.sh's NIX_LINK.
pub const LINK: &str = "System/Volumes/Data/nami/nix";
/// The Data volume's own path, which a link may name or leave out.
const DATA: &str = "System/Volumes/Data";

/// A link's target as a path on the Data volume, from its top: `nami/nix`.
fn on_data(target: &Path) -> &Path {
    let t = target.strip_prefix("/").unwrap_or(target);
    t.strip_prefix(DATA).unwrap_or(t)
}
/// The LaunchDaemon that mounts the Nix Store volume, on a Mac nami set up with one.
pub const VOLUME_PLIST: &str = "Library/LaunchDaemons/dev.namios.store.plist";

/// How the Mac at `root` has /nix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// A link to nami's folder, [`FOLDER`].
    Folder,
    /// The Nix Store volume nami made.
    Volume,
    /// Nix's own (Nix installed before nami, or after): nami shares its store.
    Nix,
    /// None of these: made by hand, or not a Mac.
    Other,
}

pub fn layout(root: &Path) -> Layout {
    if root.join("nix/var/nix/db/db.sqlite").exists() {
        Layout::Nix
    } else if is_folder(root) {
        Layout::Folder
    } else if root.join(VOLUME_PLIST).exists() {
        Layout::Volume
    } else {
        Layout::Other
    }
}

/// /nix is a link to nami's folder (even before the folder's there again: the link stays until
/// the Mac restarts).
pub fn is_folder(root: &Path) -> bool {
    std::fs::read_link(root.join("nix")).is_ok_and(|t| is_ours(&t))
}

/// A link's target that's nami's folder, however it's written: from `/` (as synthetic.conf
/// says it), absolute, or without the Data volume's path.
pub fn is_ours(target: &Path) -> bool {
    on_data(target) == on_data(Path::new(LINK))
}

/// `path` as nami names it: /nix/..., when it's in the folder /nix leads to (as `root` has it).
/// Anything else is returned as it is.
pub fn logical(root: &Path, path: &Path) -> PathBuf {
    let nix = root.join("nix");
    let Ok(target) = std::fs::read_link(&nix) else { return path.to_path_buf() };
    // (The folder as `root` has it, by the Data volume's path and through its firmlinks.)
    let rel = on_data(&target);
    let mut real = vec![root.join(DATA).join(rel), root.join(rel)];
    if let Ok(c) = std::fs::canonicalize(&nix) {
        real.push(c);
    }
    for r in real {
        if let Ok(rest) = path.strip_prefix(&r) {
            return Path::new("/nix").join(rest);
        }
    }
    path.to_path_buf()
}

/// `nami doctor`'s line for /nix on a Mac.
pub fn doctor_line(root: &Path) -> String {
    match layout(root) {
        Layout::Folder => format!("✓ /nix · the folder {FOLDER}, on this Mac's own disk"),
        Layout::Volume => "✓ /nix · the Nix Store volume (made by an earlier nami; it keeps working, and sudo nami self-uninstall removes it)".into(),
        Layout::Nix => "✓ /nix · Nix's own".into(),
        Layout::Other => "✓ /nix · made by hand: nami uses it unchanged".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nami-mac-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_layouts() {
        let r = scratch("layouts");
        assert_eq!(layout(&r), Layout::Other);
        std::fs::create_dir_all(r.join("Library/LaunchDaemons")).unwrap();
        std::fs::write(r.join(VOLUME_PLIST), "").unwrap();
        std::fs::create_dir_all(r.join("nix/store")).unwrap();
        assert_eq!(layout(&r), Layout::Volume);
        std::fs::create_dir_all(r.join("nix/var/nix/db")).unwrap();
        std::fs::write(r.join("nix/var/nix/db/db.sqlite"), "").unwrap();
        assert_eq!(layout(&r), Layout::Nix, "Nix's own comes first");
        std::fs::remove_dir_all(r.join("nix")).unwrap();
        std::fs::remove_file(r.join(VOLUME_PLIST)).unwrap();
        // The link, with its folder gone (uninstalled, not restarted yet): still nami's.
        symlink(LINK, r.join("nix")).unwrap();
        assert_eq!(layout(&r), Layout::Folder);
        assert!(doctor_line(&r).contains(FOLDER));
        std::fs::remove_file(r.join("nix")).unwrap();
        symlink("Users/Shared/nix", r.join("nix")).unwrap();
        assert_eq!(layout(&r), Layout::Other, "someone's own link isn't nami's");
        std::fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn resolved_store_paths_are_named_as_nix_names_them() {
        let r = scratch("logical");
        std::fs::create_dir_all(r.join(LINK).join("store/abc-hello/bin")).unwrap();
        symlink(LINK, r.join("nix")).unwrap();
        let real = std::fs::canonicalize(r.join("nix/store/abc-hello/bin")).unwrap();
        assert!(!real.starts_with(r.join("nix")), "the folder is elsewhere: {}", real.display());
        assert_eq!(logical(&r, &real), Path::new("/nix/store/abc-hello/bin"));
        assert_eq!(logical(&r, &r.join(LINK).join("store/abc-hello")), Path::new("/nix/store/abc-hello"));
        // The folder as the Data volume's firmlinks would name it.
        assert_eq!(logical(&r, &r.join("nami/nix/store/x")), Path::new("/nix/store/x"));
        // An absolute link names the same folder.
        std::fs::remove_file(r.join("nix")).unwrap();
        symlink(r.join(LINK), r.join("nix")).unwrap();
        assert_eq!(logical(&r, &real), Path::new("/nix/store/abc-hello/bin"));
        std::fs::remove_file(r.join("nix")).unwrap();
        symlink(LINK, r.join("nix")).unwrap();
        // Already /nix, or elsewhere: as it is.
        assert_eq!(logical(&r, Path::new("/nix/store/abc-hello")), Path::new("/nix/store/abc-hello"));
        assert_eq!(logical(&r, Path::new("/Applications/Safari.app")), Path::new("/Applications/Safari.app"));
        // A prefix that isn't a whole folder name isn't the folder.
        let near = PathBuf::from(format!("{}-other/store/x", r.join(LINK).display()));
        assert_eq!(logical(&r, &near), near);
        std::fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn a_volume_or_a_plain_folder_changes_nothing() {
        let r = scratch("plain");
        std::fs::create_dir_all(r.join("nix/store/abc")).unwrap();
        let real = std::fs::canonicalize(r.join("nix/store/abc")).unwrap();
        assert_eq!(logical(&r, &real), real);
        std::fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn the_folder_and_link_agree() {
        assert_eq!(Path::new("/").join(LINK), Path::new(FOLDER));
        assert_eq!(on_data(Path::new(LINK)), Path::new("nami/nix"));
        for t in [LINK, FOLDER, "nami/nix", "/nami/nix"] {
            assert!(is_ours(Path::new(t)), "{t}");
        }
        for t in ["System/Volumes/Data/nami/nix/store", "System/Volumes/Data/nami", "opt/nix", "/nix", "Users/Shared/nix", "System/Volumes/Data/nix"] {
            assert!(!is_ours(Path::new(t)), "{t}");
        }
        // install-mac.sh and uninstall-mac.sh name the same ones.
        for script in [include_str!("../install-mac.sh"), include_str!("../uninstall-mac.sh")] {
            assert!(script.contains(&format!("NIX_FOLDER={FOLDER}")) && script.contains(&format!("NIX_LINK={LINK}")));
        }
    }
}
