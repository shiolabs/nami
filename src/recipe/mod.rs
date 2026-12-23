//! `nami recipe`: a package.nami.yaml written for you, ready for `nami build`, from a
//! Debian package (from_deb.rs) or from source (from_source.rs), or moved to its
//! newest release (update.rs). names.rs maps what builds ask for to the
//! catalog's packages.

mod from_deb;
pub(crate) mod fork;
pub(crate) mod fork_github;
pub(crate) mod merge;
mod from_source;
pub(crate) mod names;
mod update;
pub mod upstream;
pub(crate) mod wants;

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub use from_deb::{from_deb, parse_depends, version_cmp, RELEASE};
pub use from_source::{from_source, Options};
pub use names::{deb_package, package_with_library, soname_package};
pub use update::update;

pub(crate) fn relative_to(path: &Path, base: &Path) -> PathBuf {
    let (p, b): (Vec<_>, Vec<_>) = (path.components().collect(), base.components().collect());
    let common = p.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common <= 1 {
        return path.to_path_buf();
    }
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn download(store: &crate::store::Store, url: &str) -> Result<Vec<u8>> {
    crate::say!("fetching {url}");
    let mut data = Vec::new();
    store.http().get(url).call().with_context(|| format!("fetching {url}"))?.into_reader().read_to_end(&mut data).with_context(|| format!("downloading {url}"))?;
    Ok(data)
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn shown_dir(dir: &Path) -> String {
    let cwd = std::env::current_dir().ok();
    let rel = match cwd.as_deref().and_then(|c| dir.strip_prefix(c).ok()) {
        Some(r) if r.as_os_str().is_empty() => return ".".into(),
        Some(r) => r.to_path_buf(),
        None => return dir.display().to_string(),
    };
    format!("./{}", rel.display())
}
