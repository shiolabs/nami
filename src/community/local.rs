//! A package on this computer, said as the install question says one from a repo
//! (`nami package publish`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};

use super::{included, read_folder, show_once, Recipe, Shown, Store, Theirs};
use crate::effects::{self, Scope};
use crate::index::Index;

/// What the package at `path` in the repo's files at `root` does, for everyone, on any computer:
/// `r`, the entry the list would have, with what the packages it lists do. `blocked`:
/// one of those is.
pub fn shown(store: &Store, index: &Index, root: &Path, path: &str, r: &Recipe) -> Result<Shown> {
    let dir = root.join(path);
    let mut s = read_folder(&dir)?;
    s.address = r.address.clone();
    s.version = r.version.clone();
    let text = std::fs::read_to_string(crate::oldnames::find_in(&dir, crate::build::RECIPE_FILE)).context("reading its package file")?;
    let of = |text: &str| {
        let mut e = effects::of_text(text, Scope::System, false);
        effects::resolve_programs(&mut e, Some(index));
        e
    };
    let mut seen = BTreeSet::from([r.address.clone()]);
    // (Each other repo at its newest commit, as whoever installs it now gets.)
    let mut pins = BTreeMap::new();
    let mut blocked = None;
    let mut remote = |entry: &str| {
        let s = show_once(store, entry, true, &mut pins, &mut seen)?;
        if blocked.is_none() {
            blocked = s.blocked;
        }
        Ok(Theirs { commit: Some(s.commit), effects: s.effects, includes: s.includes })
    };
    s.effects = of(&text);
    s.effects.extend(crate::components::effects(&dir, &text));
    s.includes = included(&mut remote, &of, &r.address, &dir, root, &text)?;
    s.blocked = blocked;
    Ok(s)
}

/// The effects as the install question has them, without its first line, the package's name.
pub fn effects_said(s: &Shown, paint: crate::style::Paint) -> String {
    super::said(s, paint).split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default()
}
