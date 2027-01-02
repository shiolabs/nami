//! The catalog in use is the newest published one. Before a command that chooses versions, the
//! channel's file (one release name) is compared with the release here, and a newer catalog is
//! fetched first. What says exactly what it wants stays as it is: `--locked`, `--plan-hash`, a
//! deploy's packages.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cli::Command;
use crate::index::Index;
use crate::store::{Store, write_atomic};

/// How long a check counts: the site's own copies of a channel's file are kept this long too.
const COUNTS_FOR: Duration = Duration::from_secs(60);
/// How long `nami search` waits for a newer catalog before it answers from the one here: an
/// install may hold the store.
const LOOKING: Duration = Duration::from_secs(8);

/// Commands that choose versions from the catalog, once the store is open.
pub fn chooses(command: &Command) -> bool {
    match command {
        Command::Install { .. } | Command::Upgrade { flathub: false, .. } | Command::Build { .. } => true,
        Command::Apply { locked, plan_hash, .. } => !locked && plan_hash.is_none(),
        Command::SystemUse { locked, .. } => !locked,
        Command::Shell { upgrade, locked, .. } => *upgrade && !locked,
        _ => false,
    }
}

/// Brings the newest catalog, if there's a newer one. A computer that can't reach it goes on
/// with the one it has, and says so.
pub fn ensure(store: &Store) {
    if crate::deploy::active() || checked_lately(store) {
        return;
    }
    let found = Index::newer_release(store);
    // (A failure too: offline, one wait a minute is enough.)
    let note = || drop(write_atomic(&memo(store), Index::resolved(store).unwrap_or_default().as_bytes()));
    let result = match found {
        Ok(None) => return note(),
        Ok(Some(_)) => match store.daemon() {
            Some(socket) => crate::daemon::client::refresh_index(socket),
            None => Index::refresh(store),
        },
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        let of = Index::made(store).map(|t| format!(", made {}", crate::openpgp::date(t))).unwrap_or_default();
        let why = match crate::errors::offline(&format!("{e:#}")) {
            true => "no network".to_string(),
            false => format!("{e:#}"),
        };
        crate::say!("note: no newer catalog could be fetched ({why}); using the one here{of}");
    }
    note();
}

/// The same for a command that only shows something, which never waits long for it.
pub fn ensure_to_look(root: &Path) {
    let Ok(store) = Store::open_direct_readonly(root) else { return };
    if checked_lately(&store) || Index::resolved(&store).is_none() {
        return;
    }
    let root = root.to_path_buf();
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(store) = Store::open(&root) {
            ensure(&store);
        }
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(LOOKING);
}

/// Root's is beside the catalog; a person's own is in their cache.
fn memo(store: &Store) -> PathBuf {
    if crate::profile::is_root() {
        return crate::layout::catalog(&store.var_dir()).join("checked");
    }
    let dir = crate::sys::cache_home().unwrap_or_else(|| PathBuf::from("/tmp")).join("nami");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("catalog-checked")
}

/// Checked within the last minute, and it's still that catalog.
fn checked_lately(store: &Store) -> bool {
    let file = memo(store);
    let lately = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e < COUNTS_FOR);
    lately && std::fs::read_to_string(&file).ok() == Some(Index::resolved(store).unwrap_or_default())
}
