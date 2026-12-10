use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::*;
use super::moving::Settled;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nami-layout-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn link_of(p: &Path) -> Option<PathBuf> {
    fs::read_link(p).ok()
}

/// A folder as a nami before the layout left it: everything loose at the top.
fn unsorted(var: &Path, namios: bool) {
    write(&var.join("lock"), "");
    write(&var.join("bin/nami"), "nami");
    write(&var.join("db/abc-hello.json"), "{\"hello\":1}");
    write(&var.join("built/k1"), "{\"outputs\":{}}");
    write(&var.join("index.json"), "{}");
    write(&var.join("index.idx"), "IDX");
    write(&var.join("index-source"), "https://namios.dev/menu/nixos-unstable");
    write(&var.join("index-resolved"), "https://namios.dev/menu/abc/index.json.xz");
    write(&var.join("catalog-seen.json"), "{}");
    write(&var.join("catalog/index-x86_64-linux.json.xz"), "xz");
    write(&var.join("catalog-keys.json"), "[\"k\"]");
    write(&var.join("caches.json"), "[]");
    write(&var.join("units.json"), "{}");
    write(&var.join("etc-files.json"), "{}");
    write(&var.join("secrets/age.key"), "AGE-SECRET-KEY-1");
    fs::set_permissions(var.join("secrets"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(var.join("secrets/age.key"), fs::Permissions::from_mode(0o600)).unwrap();
    write(&var.join("keys/mine.sec"), "signing");
    write(&var.join("profiles/default-1/x"), "");
    write(&var.join("icons/firefox.png"), "png");
    write(&var.join("menus/aa.json"), "{}");
    write(&var.join("sources/x/y"), "src");
    write(&var.join("layers/repo-abc/system.nami.yaml"), "");
    write(&var.join("programs.tsv"), "#nami-programs 1");
    write(&var.join("self-update/1-2/f"), "");
    write(&var.join("firmware-v2-aaa-linux-firmware"), "/nix/store/aaa-fw-zstd2");
    if namios {
        write(&var.join("os/system-1/packages"), "");
        write(&var.join("os/firmware-v2-bbb-sof-firmware"), "/nix/store/bbb-sof-zstd2");
        write(&var.join("secure-boot/key.pem"), "KEY");
    }
}

fn settle_ok(var: &Path) -> Settled {
    // (Busy for a moment when a process another test thread forks holds a copy of the lock
    // until it execs: as nami would, it's tried again.)
    let mut s = settle(var).unwrap();
    for _ in 0..100 {
        if !s.busy {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        s = settle(var).unwrap();
    }
    assert!(s.left.is_empty() && !s.busy, "{s:?}");
    s
}

#[test]
fn a_new_folder_starts_sorted() {
    let var = scratch("fresh");
    assert!(!moved(&var));
    assert_eq!(db(&var), var.join("db"));
    settle_ok(&var);
    assert!(moved(&var));
    assert_eq!(read(&var.join(MARK)), "1\n");
    assert!(var.join("state/lock").is_file());
    assert_eq!(link_of(&var.join("lock")).unwrap(), Path::new("state/lock"));
    for d in ["state/catalog", "keys", "cache"] {
        assert!(var.join(d).is_dir(), "{d}");
    }
    assert!(!var.join("os").exists(), "os/ is namiOS's alone");
    // The old names as links already, as on a computer moved over: an older nami reads it too.
    for (old, new, dir) in old_names() {
        assert_eq!(link_of(&var.join(old)).as_deref(), Some(Path::new(new)), "{old}");
        assert!(!dir || var.join(new).is_dir(), "{new}");
    }
    assert!(!var.join("catalog").exists() && !var.join("secure-boot").exists() && link_of(&var.join("self-update")).is_none());
    assert_eq!((db(&var), catalog(&var), cache(&var), lock(&var)), (var.join("state/db"), var.join("state/catalog"), var.join("cache"), var.join("state/lock")));
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn an_unsorted_namios_folder_is_sorted_and_the_old_names_still_work() {
    let var = scratch("namios");
    unsorted(&var, true);
    // The lock as an older nami holds it: the same file after.
    let held = fs::File::open(var.join("lock")).unwrap().metadata().unwrap().ino();
    let paths_before = (catalog(&var), computer_key(&var), secure_boot(&var));
    assert_eq!(paths_before, (var.clone(), var.join("secrets/age.key"), var.join("secure-boot")));
    settle_ok(&var);
    assert!(moved(&var));
    // Where each went.
    for (new, text) in [
        ("state/db/abc-hello.json", "{\"hello\":1}"),
        ("state/built/k1", "{\"outputs\":{}}"),
        ("state/catalog/index.json", "{}"),
        ("state/catalog/index.idx", "IDX"),
        ("state/catalog/index-source", "https://namios.dev/menu/nixos-unstable"),
        ("state/catalog/catalog-seen.json", "{}"),
        ("state/catalog/offline/index-x86_64-linux.json.xz", "xz"),
        ("state/units.json", "{}"),
        ("state/etc-files.json", "{}"),
        ("keys/age.key", "AGE-SECRET-KEY-1"),
        ("keys/mine.sec", "signing"),
        ("keys/catalog-keys.json", "[\"k\"]"),
        ("keys/caches.json", "[]"),
        ("os/secure-boot/key.pem", "KEY"),
        ("os/firmware/firmware-v2-aaa-linux-firmware", "/nix/store/aaa-fw-zstd2"),
        ("os/firmware/firmware-v2-bbb-sof-firmware", "/nix/store/bbb-sof-zstd2"),
        ("cache/icons/firefox.png", "png"),
        ("cache/menus/aa.json", "{}"),
        ("cache/sources/x/y", "src"),
        ("cache/layers/repo-abc/system.nami.yaml", ""),
        ("cache/programs.tsv", "#nami-programs 1"),
        ("bin/nami", "nami"),
        ("profiles/default-1/x", ""),
        ("os/system-1/packages", ""),
    ] {
        assert_eq!(read(&var.join(new)), text, "{new}");
    }
    assert_eq!(fs::metadata(var.join("state/lock")).unwrap().ino(), held, "the lock stays the same file");
    assert_eq!(fs::metadata(var.join("keys/age.key")).unwrap().permissions().mode() & 0o777, 0o600);
    // What's kept is still at its old name, as a link an older nami reads and writes through.
    for (old, to) in [("lock", "state/lock"), ("db", "state/db"), ("built", "state/built"), ("index.json", "state/catalog/index.json"), ("index.idx", "state/catalog/index.idx"), ("index-source", "state/catalog/index-source"), ("catalog-keys.json", "keys/catalog-keys.json"), ("secrets", "keys"), ("secure-boot", "os/secure-boot"), ("units.json", "state/units.json"), ("catalog", "state/catalog/offline")] {
        assert_eq!(link_of(&var.join(old)).as_deref(), Some(Path::new(to)), "{old}");
    }
    assert_eq!(read(&var.join("secrets/age.key")), "AGE-SECRET-KEY-1");
    assert_eq!(read(&var.join("db/abc-hello.json")), "{\"hello\":1}");
    // Caches are reached at their old names too; nothing's loose at the top.
    for old in ["icons", "menus", "sources", "layers", "programs.tsv"] {
        assert_eq!(link_of(&var.join(old)).unwrap(), Path::new("cache").join(old), "{old}");
    }
    assert_eq!(read(&var.join("icons/firefox.png")), "png");
    assert!(var.join("firmware-v2-aaa-linux-firmware").symlink_metadata().is_err());
    assert!(!var.join("os/firmware-v2-bbb-sof-firmware").exists());
    let mut top: Vec<String> = fs::read_dir(&var).unwrap().flatten().filter(|e| !e.file_type().unwrap().is_symlink()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    top.sort();
    // An older nami's self-update may be running a release from there: it stays until it's empty.
    assert_eq!(top, ["bin", "cache", "keys", "os", "profiles", "self-update", "state"]);
    fs::remove_dir_all(var.join("self-update/1-2")).unwrap();
    settle_ok(&var);
    assert!(!var.join("self-update").exists());
    // The paths now.
    assert_eq!((catalog(&var), computer_key(&var), secure_boot(&var), firmware(&var)), (var.join("state/catalog"), var.join("keys/age.key"), var.join("os/secure-boot"), var.join("os/firmware")));
    // Again: nothing to do.
    assert_eq!(settle_ok(&var), Settled::default());
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn off_namios_nothing_goes_into_os() {
    let var = scratch("linux");
    unsorted(&var, false);
    write(&var.join("secure-boot/key.pem"), "someone's");
    settle_ok(&var);
    assert!(!var.join("os").exists(), "os/ would make it namiOS");
    assert_eq!(read(&var.join("secure-boot/key.pem")), "someone's");
    assert!(link_of(&var.join("secure-boot")).is_none());
    assert_eq!(read(&var.join("cache/firmware/firmware-v2-aaa-linux-firmware")), "/nix/store/aaa-fw-zstd2");
    assert_eq!(firmware(&var), var.join("cache/firmware"));
    assert_eq!(settle_ok(&var), Settled::default(), "secure-boot left as it is isn't stray");
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn halfway_through_it_finishes() {
    let var = scratch("half");
    unsorted(&var, true);
    // As a power cut would leave it: db swapped in, index.json under both names, a cache moved
    // and one copied, the firmware half-swept; no mark yet.
    fs::create_dir_all(var.join("state/catalog")).unwrap();
    fs::rename(var.join("db"), var.join("state/db")).unwrap();
    std::os::unix::fs::symlink("state/db", var.join("db")).unwrap();
    fs::hard_link(var.join("index.json"), var.join("state/catalog/index.json")).unwrap();
    fs::create_dir_all(var.join("cache")).unwrap();
    fs::rename(var.join("menus"), var.join("cache/menus")).unwrap();
    write(&var.join("cache/icons/old.png"), "older");
    write(&var.join("os/firmware/firmware-v2-aaa-linux-firmware"), "/nix/store/aaa-fw-zstd2");
    fs::create_dir_all(var.join("keys")).unwrap();
    fs::rename(var.join("secrets/age.key"), var.join("keys/age.key")).unwrap();
    assert!(!moved(&var));
    // Meanwhile, nami reads the old places, which still reach everything kept.
    assert_eq!(read(&db(&var).join("abc-hello.json")), "{\"hello\":1}");
    assert_eq!(read(&catalog(&var).join("index.json")), "{}");
    settle_ok(&var);
    assert!(moved(&var));
    assert_eq!(read(&var.join("state/db/abc-hello.json")), "{\"hello\":1}");
    assert_eq!(link_of(&var.join("index.json")).unwrap(), Path::new("state/catalog/index.json"));
    assert_eq!(read(&var.join("cache/icons/firefox.png")), "png");
    assert_eq!(read(&var.join("keys/age.key")), "AGE-SECRET-KEY-1");
    assert_eq!(link_of(&var.join("secrets")).unwrap(), Path::new("keys"));
    assert!(!var.join("firmware-v2-aaa-linux-firmware").exists());
    assert_eq!(settle_ok(&var), Settled::default());
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn an_older_nami_after_it_works_and_what_it_wrote_is_kept() {
    let var = scratch("older");
    unsorted(&var, true);
    settle_ok(&var);
    // An older nami (an older namiOS generation's, a downgrade) at the old places: it reads
    // and writes what's kept through the links...
    assert_eq!(read(&var.join("index-source")), "https://namios.dev/menu/nixos-unstable");
    write(&var.join("db/def-jq.json"), "{\"jq\":1}");
    let lock = fs::OpenOptions::new().create(true).append(true).open(var.join("lock")).unwrap();
    assert_eq!(lock.metadata().unwrap().ino(), fs::metadata(var.join("state/lock")).unwrap().ino());
    drop(lock);
    // ...but writes a file by renaming over it (store::write_atomic): a real file where the
    // link was. And makes its caches again at the top, and firmware there.
    std::thread::sleep(std::time::Duration::from_millis(20));
    crate::store::write_atomic(&var.join("index-resolved"), b"https://namios.dev/menu/def/index.json.xz").unwrap();
    assert!(link_of(&var.join("index-resolved")).is_none());
    // (Its icons as it fetches them: the old folder taken away, a new one put in its place.)
    fs::remove_file(var.join("icons")).unwrap();
    write(&var.join("icons/newer.png"), "newer");
    // And through a link to a cache: into cache/.
    write(&var.join("menus/bb.json"), "{}");
    write(&var.join("firmware-v2-ccc-linux-firmware"), "/nix/store/ccc");
    write(&var.join("nixos-mirror"), "http://mirror/");
    // A new nami reads the new places, so it's put right first.
    let s = settle_ok(&var);
    assert!(!s.moved.is_empty());
    assert_eq!(read(&var.join("state/db/def-jq.json")), "{\"jq\":1}");
    assert_eq!(read(&var.join("state/catalog/index-resolved")), "https://namios.dev/menu/def/index.json.xz", "the newer one is kept");
    assert_eq!(link_of(&var.join("index-resolved")).unwrap(), Path::new("state/catalog/index-resolved"));
    assert_eq!(read(&var.join("cache/icons/newer.png")), "newer");
    assert!(!var.join("cache/icons/firefox.png").exists(), "the cache made again is the newer");
    assert_eq!(link_of(&var.join("icons")).unwrap(), Path::new("cache/icons"));
    assert_eq!(read(&var.join("cache/menus/bb.json")), "{}");
    assert_eq!(read(&var.join("os/firmware/firmware-v2-ccc-linux-firmware")), "/nix/store/ccc");
    assert_eq!(read(&nixos_mirror(&var)), "http://mirror/");
    assert_eq!(settle_ok(&var), Settled::default());
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn an_older_copy_than_the_new_one_goes() {
    let var = scratch("stale");
    settle_ok(&var);
    write(&var.join("index-source"), "stale");
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&var.join("state/catalog/index-source"), "fresh");
    settle_ok(&var);
    assert_eq!(read(&var.join("index-source")), "fresh");
    assert!(link_of(&var.join("index-source")).is_some());
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn while_another_nami_holds_the_lock_nothing_moves() {
    let var = scratch("busy");
    unsorted(&var, false);
    let held = fs::File::open(var.join("lock")).unwrap();
    held.lock().unwrap();
    let s = settle(&var).unwrap();
    assert!(s.busy && s.moved.is_empty());
    assert!(!moved(&var));
    assert!(var.join("db").is_dir() && link_of(&var.join("db")).is_none());
    drop(held);
    // (A process another test thread forks holds the lock's copy until it execs: a moment.)
    for _ in 0..100 {
        if !settle(&var).unwrap().busy {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(moved(&var));
    fs::remove_dir_all(&var).unwrap();
}

#[test]
fn a_link_of_someone_else_stays() {
    let var = scratch("theirs");
    let elsewhere = var.parent().unwrap().join(format!("nami-layout-elsewhere-{}", std::process::id()));
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(&var).unwrap();
    std::os::unix::fs::symlink(&elsewhere, var.join("db")).unwrap();
    settle_ok(&var);
    assert_eq!(link_of(&var.join("db")).unwrap(), elsewhere);
    fs::remove_dir_all(&var).unwrap();
    fs::remove_dir_all(&elsewhere).unwrap();
}

#[test]
fn the_daemon_socket_is_in_run_and_its_old_place_a_link() {
    let root = scratch("socket");
    let var = root.join("nami");
    fs::create_dir_all(var.join("bin")).unwrap();
    fs::write(var.join("bin/nami"), "").unwrap();
    let run = if crate::index::MAC { "var/run/nami" } else { "run/nami" };
    assert_eq!(daemon_socket_at(&root), root.join(run).join("daemon.sock"));
    // Nothing listening: the new place, to say it's missing.
    assert_eq!(daemon_socket(&root), root.join(run).join("daemon.sock"));
    // An older daemon's, at the old place.
    fs::write(var.join("daemon.sock"), "").unwrap();
    assert_eq!(daemon_socket(&root), var.join("daemon.sock"));
    fs::remove_file(var.join("daemon.sock")).unwrap();
    fs::create_dir_all(root.join(run)).unwrap();
    fs::write(root.join(run).join("daemon.sock"), "").unwrap();
    link_old_socket(&root).unwrap();
    assert_eq!(link_of(&var.join("daemon.sock")).unwrap(), Path::new("..").join(run).join("daemon.sock"));
    assert!(var.join("daemon.sock").exists(), "the link reaches it");
    assert_eq!(daemon_socket(&root), root.join(run).join("daemon.sock"));
    // nami's folder deeper (/nix/var/nami): the link climbs out of it.
    let deep = scratch("socket-deep");
    fs::create_dir_all(deep.join("nix/var/nami/bin")).unwrap();
    fs::write(deep.join("nix/var/nami/bin/nami"), "").unwrap();
    fs::create_dir_all(deep.join("nami")).unwrap(); // someone's own: nami's stays in /nix/var
    if crate::migrate::var_dir(&deep) == deep.join("nix/var/nami") {
        link_old_socket(&deep).unwrap();
        assert_eq!(link_of(&deep.join("nix/var/nami/daemon.sock")).unwrap(), Path::new("../../..").join(run).join("daemon.sock"));
    }
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(&deep).unwrap();
}

#[test]
fn a_macs_records_move_into_namis_folder() {
    let root = scratch("mac");
    let var = root.join("nix/var/nami");
    fs::create_dir_all(&var).unwrap();
    let support = root.join("Library/Application Support/nami");
    write(&support.join("pkgs.json"), "{\"zoom\":[]}");
    write(&support.join("fonts"), "Agy.ttf\t/nix/store/x");
    write(&support.join("casks/zoom-1-x/nami-files/zoom.pkg"), "apps");
    let moved = mac_records(&root, &var).unwrap();
    assert_eq!(moved.len(), 2);
    assert_eq!(read(&var.join("backends/homebrew/pkgs.json")), "{\"zoom\":[]}");
    assert_eq!(read(&var.join("state/fonts")), "Agy.ttf\t/nix/store/x");
    // Named as the Mac names nami's folder, and the casks' apps stay where they are.
    assert_eq!(link_of(&support.join("pkgs.json")).unwrap(), Path::new("/nix/var/nami/backends/homebrew/pkgs.json"));
    assert_eq!(link_of(&support.join("fonts")).unwrap(), Path::new("/nix/var/nami/state/fonts"));
    assert!(support.join("casks/zoom-1-x/nami-files/zoom.pkg").is_file());
    assert!(mac_records(&root, &var).unwrap().is_empty(), "once");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn paths_before_and_after() {
    let var = scratch("paths");
    let before = [db(&var), built(&var), catalog(&var), lock(&var), units(&var), etc_files(&var), updated(&var), test_mark(&var), nixos_mirror(&var), computer_key(&var), catalog_keys(&var), release_keys(&var), caches(&var), catalog_caches(&var), cache(&var), secure_boot(&var), firmware(&var)];
    let rel = |p: &PathBuf| p.strip_prefix(&var).unwrap().display().to_string();
    assert_eq!(before.iter().map(rel).collect::<Vec<_>>(), ["db", "built", "", "lock", "units.json", "etc-files.json", "updated", "test-computer", "nixos-mirror", "secrets/age.key", "catalog-keys.json", "release-keys", "caches.json", "catalog-caches.json", "", "secure-boot", ""]);
    settle_ok(&var);
    let after = [db(&var), built(&var), catalog(&var), lock(&var), units(&var), etc_files(&var), updated(&var), test_mark(&var), nixos_mirror(&var), computer_key(&var), catalog_keys(&var), release_keys(&var), caches(&var), catalog_caches(&var), cache(&var), secure_boot(&var), firmware(&var)];
    assert_eq!(after.iter().map(rel).collect::<Vec<_>>(), ["state/db", "state/built", "state/catalog", "state/lock", "state/units.json", "state/etc-files.json", "state/updated", "state/test-computer", "state/nixos-mirror", "keys/age.key", "keys/catalog-keys.json", "keys/release-keys", "keys/caches.json", "keys/catalog-caches.json", "cache", "os/secure-boot", "cache/firmware"]);
    assert_eq!((signing_keys(&var), os(&var), backend(&var, "homebrew")), (var.join("keys"), var.join("os"), var.join("backends/homebrew")));
    fs::remove_dir_all(&var).unwrap();
}

/// What the rest of nami names by hand is in the layout's tables, so nothing's left loose.
#[test]
fn every_old_place_has_a_new_one() {
    let var = scratch("every");
    for old in ["lock", "db", "built", "index.json", "index-source", "index-resolved", "index-unsigned-ok", "versions-source", "drvs-source", "icons-source", "catalog-seen.json", "catalog", "units.json", "etc-files.json", "updated", "test-computer", "nixos-mirror", "catalog-keys.json", "release-keys", "caches.json", "catalog-caches.json", "sources", "drvs", "menus", "versions", "icons", "layers", "builds", "logs", "catalogs", "plates", "remote", "run-once", "bundle-projects", "staging", "programs.tsv", "casks"] {
        write(&var.join(old), "x");
    }
    settle_ok(&var);
    let mut top: Vec<String> = fs::read_dir(&var).unwrap().flatten().filter(|e| !e.file_type().unwrap().is_symlink()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    top.sort();
    // (The release keys' old name is a plain file, the same one as keys/release-keys.)
    assert_eq!(top, ["cache", "keys", "release-keys", "state"]);
    assert_eq!(read(&var.join("cache/homebrew")), "x");
    fs::remove_dir_all(&var).unwrap();
}

/// The release keys' old name is the same file, not a link: an older nami takes them only as a
/// plain file of root's (catalog.rs), and would trust none through a link.
#[test]
fn the_release_keys_old_name_is_the_same_file() {
    let var = scratch("release-keys");
    write(&var.join("release-keys"), "fork-1:abc\n");
    settle_ok(&var);
    let (old, new) = (var.join("release-keys"), var.join("keys/release-keys"));
    let (o, n) = (old.symlink_metadata().unwrap(), new.symlink_metadata().unwrap());
    assert!(o.is_file() && o.ino() == n.ino(), "one file, two names");
    assert_eq!(settle_ok(&var), Settled::default());
    // A setup.sh of before writes a new one over the old name (mv -f): the newer is kept, and
    // the two names are one file again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(var.join("release-keys.new"), "fork-1:abc\nfork-2:def\n").unwrap();
    fs::rename(var.join("release-keys.new"), &old).unwrap();
    settle_ok(&var);
    assert_eq!(read(&new), "fork-1:abc\nfork-2:def\n");
    assert_eq!(old.symlink_metadata().unwrap().ino(), new.symlink_metadata().unwrap().ino());
    // A folder sorted by the version before, with a symbolic link there: a hard one now.
    fs::remove_file(&old).unwrap();
    std::os::unix::fs::symlink("keys/release-keys", &old).unwrap();
    settle_ok(&var);
    assert!(old.symlink_metadata().unwrap().is_file());
    fs::remove_dir_all(&var).unwrap();
}

