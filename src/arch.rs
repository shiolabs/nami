//! The kind of computer nami runs on, x86_64 or aarch64, and the names Linux distributions give
//! its loader, library folder and package architecture. Catalogs' platform is `index::SYSTEM`.

pub const ARCH: &str = std::env::consts::ARCH;
pub const ARM: bool = cfg!(target_arch = "aarch64");
pub const LOADER: &str = if ARM { "/lib/ld-linux-aarch64.so.1" } else { "/lib64/ld-linux-x86-64.so.2" };
/// bundle_format::loader_name for another.
pub const LOADER_NAME: &str = if ARM { "ld-linux-aarch64.so.1" } else { "ld-linux-x86-64.so.2" };
pub const MULTIARCH: &str = if ARM { "aarch64-linux-gnu" } else { "x86_64-linux-gnu" };
pub const DEB: &str = if ARM { "arm64" } else { "amd64" };

#[cfg(test)]
mod tests {
    #[test]
    fn names_go_together() {
        assert_eq!(super::LOADER_NAME, crate::bundle_format::loader_name(super::ARCH));
        assert!(super::LOADER.ends_with(super::LOADER_NAME));
        assert!(super::MULTIARCH.starts_with(super::ARCH));
    }
}
