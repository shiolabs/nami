//! How nami talks to Nix: store path hashes (`base32`), a Nix-managed store (`store`), and
//! the part of the Nix language `nami import` reads (`expr`). None of it needs Nix installed.
pub mod base32;
pub mod expr;
pub mod store;
