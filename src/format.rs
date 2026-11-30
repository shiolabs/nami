//! The nami file format: its version and renamed keys. A file of its own,
//! as nami-gui's installer edits nami files too (config_edit.rs).

/// A file without `format:` is format 1. A later nami that reads a file
/// differently writes a higher number, so this one refuses it instead of
/// misreading it.
pub const FORMAT: u64 = 1;

pub const NEWER_NAMI: &str = "this file needs a newer nami: nami self-update";

/// (old, new). The old name works until nami 1.0, and nami says the new one.
pub const RENAMED_KEYS: &[(&str, &str)] = &[("keep-generations", "history")];
