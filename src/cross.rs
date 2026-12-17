//! The kind of computer packages are got and built for: this one's, or another's when nami makes
//! a system for it (`nami iso --arch aarch64` on an x86_64 computer). The other's packages are
//! fetched from its own catalog and never run here, except where making the system must run
//! them (recipes' builds, the system's tools): QEMU's user emulation runs those, through a
//! binfmt_misc of nami's own user namespace (`enable`). The image tools run from this computer's.
//! (QEMU is Debian's static build: nixpkgs' is linked to libraries a build's sandbox doesn't
//! have, and its glibc aborts as an emulated thread ends, without libgcc_s.)

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{bail, ensure, Context, Result};

struct Target {
    system: &'static str,
    /// bubblewrap, this computer's: builds' sandboxes start from it.
    bwrap: String,
    /// The catalog that goes onto the system made: its JSON and where it came from.
    catalog: Option<(std::path::PathBuf, String)>,
}

static TARGET: OnceLock<Target> = OnceLock::new();

/// `x86_64-linux`, `aarch64-linux`, ...: this computer's, unless `enable` named another.
pub fn system() -> &'static str {
    TARGET.get().map(|t| t.system).unwrap_or(crate::index::SYSTEM)
}

pub fn arm() -> bool {
    system().starts_with("aarch64-")
}

/// UEFI's name for the kind: BOOTX64.EFI, systemd-bootaa64.efi.
pub fn efi() -> &'static str {
    if arm() { "aa64" } else { "x64" }
}

/// systemd-boot in systemd's package.
pub fn systemd_boot() -> String {
    format!("lib/systemd/boot/efi/systemd-boot{}.efi", efi())
}

/// Where firmware looks for a disk's loader: EFI/BOOT/BOOTX64.EFI, EFI/BOOT/BOOTAA64.EFI.
pub fn fallback_loader() -> String {
    format!("EFI/BOOT/BOOT{}.EFI", efi().to_uppercase())
}

/// The root partition's GPT type for this kind (the Discoverable Partitions'): systemd-repart
/// grows only its own kind's, and would look for room for another root next to a PC's.
pub fn root_partition_type() -> &'static str {
    if arm() { "B921B045-1DF0-41C3-AF44-4C6F280D3FAE" } else { "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709" }
}

/// The kernel's file in nixpkgs' kernel package.
pub fn kernel_file() -> &'static str {
    if arm() { "Image" } else { "bzImage" }
}

/// glibc's loader, where programs built for other distributions ask for it.
pub fn loader() -> &'static str {
    if arm() { "/lib/ld-linux-aarch64.so.1" } else { "/lib64/ld-linux-x86-64.so.2" }
}

/// This computer's bubblewrap, when making another kind's system.
pub fn bwrap() -> Option<&'static str> {
    TARGET.get().map(|t| t.bwrap.as_str())
}

/// The target's catalog (its JSON file, and its address), for the system made.
pub fn catalog() -> Option<(&'static Path, &'static str)> {
    TARGET.get().and_then(|t| t.catalog.as_ref()).map(|(p, u)| (p.as_path(), u.as_str()))
}

/// `arch` (x86_64 or aarch64) as a system name, checked.
pub fn system_of(arch: &str) -> Result<&'static str> {
    match arch {
        "x86_64" | "x86-64" | "amd64" => Ok("x86_64-linux"),
        "aarch64" | "arm64" => Ok("aarch64-linux"),
        _ => bail!("--arch {arch}: namiOS is made for x86_64 or aarch64"),
    }
}

/// Packages for `system` from here on: its catalog (`catalog`, beside this computer's `host`),
/// and its programs run by QEMU when they must run.
pub fn enable(store: &crate::store::Store, host: &crate::index::Index, system: &'static str, catalog: (std::path::PathBuf, String)) -> Result<()> {
    if system == crate::index::SYSTEM {
        return Ok(());
    }
    ensure!(system == "aarch64-linux" && crate::index::SYSTEM == "x86_64-linux", "making {system} on {} isn't supported", crate::index::SYSTEM);
    register(&emulator(store)?)?;
    let bwrap = host.get("bubblewrap")?.outputs.get("out").cloned().flatten().context("the catalog's bubblewrap has no files")?;
    store.realise(std::slice::from_ref(&bwrap))?;
    TARGET.set(Target { system, bwrap, catalog: Some(catalog) }).map_err(|_| anyhow::anyhow!("the target is set already"))
}

/// Debian 13's qemu-user (its programs static since), fetched once: the first address that answers.
const QEMU_DEB: &[&str] = &[
    "https://deb.debian.org/debian/pool/main/q/qemu/qemu-user_10.0.13+ds-0+deb13u1+b1_amd64.deb",
    "https://snapshot.debian.org/archive/debian/20261129T103815Z/pool/main/q/qemu/qemu-user_10.0.13+ds-0+deb13u1+b1_amd64.deb",
];
const QEMU_SHA256: &str = "cefc7dcd60f40603cce1bc5b94e8b931eea34f0e07b7e61fec450ed62e2641ba";

/// qemu-aarch64, static, in nami's cache.
fn emulator(store: &crate::store::Store) -> Result<std::path::PathBuf> {
    use sha2::Digest;
    use std::io::Read;
    let file = crate::layout::cache(&store.var_dir()).join("emulator").join(format!("qemu-aarch64-{}", &QEMU_SHA256[..16]));
    if file.is_file() {
        return Ok(file);
    }
    let mut last = anyhow::anyhow!("no address for QEMU");
    for url in QEMU_DEB {
        crate::say!("fetching QEMU, to run ARM's programs where making the system runs them: {url}");
        let mut deb = Vec::new();
        match store.http().get(url).call() {
            Ok(r) => r.into_reader().read_to_end(&mut deb).with_context(|| format!("downloading {url}"))?,
            Err(e) => {
                last = anyhow::anyhow!("fetching {url}: {e}");
                continue;
            }
        };
        let have: String = sha2::Sha256::digest(&deb).iter().map(|b| format!("{b:02x}")).collect();
        ensure!(have == QEMU_SHA256, "{url}: its sha256 is {have}, not {QEMU_SHA256}");
        let program = crate::deb::file(&deb, "usr/bin/qemu-aarch64")?;
        std::fs::create_dir_all(file.parent().unwrap())?;
        crate::store::write_atomic_mode(&file, &program, 0o755)?;
        return Ok(file);
    }
    Err(last)
}

/// aarch64's ELF header, as QEMU's qemu-binfmt-conf.sh matches it.
const MAGIC: &str = r"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\xb7\x00";
const MASK: &str = r"\xff\xff\xff\xff\xff\xff\xff\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff";

/// aarch64 programs started by `emulator`, in this user namespace and the ones under it (builds'
/// sandboxes) only: never the computer's own binfmt_misc. F: the emulator is opened now, so it
/// needn't be inside a sandbox; P: programs see their own name.
fn register(emulator: &Path) -> Result<()> {
    let dir = Path::new("/proc/sys/fs/binfmt_misc");
    let ours = !std::fs::read_to_string("/proc/self/uid_map").unwrap_or_default().split_whitespace().eq(["0", "0", "4294967295"]);
    ensure!(ours, "making a system for another kind of computer runs its programs with QEMU, registered in a user namespace of nami's own: run nami as yourself, in one (`unshare -rm`, as packaging/namios-image.sh does), not as root");
    // A namespace's own binfmt_misc starts empty: one with ours is ours.
    if dir.join("nami-aarch64").exists() {
        return Ok(());
    }
    // (Linux's alone: enable() asks for an x86_64 Linux computer.)
    #[cfg(target_os = "linux")]
    {
        let fs = std::ffi::CString::new("binfmt_misc")?;
        let at = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())?;
        let r = unsafe { libc::mount(fs.as_ptr(), at.as_ptr(), fs.as_ptr(), 0, std::ptr::null()) };
        ensure!(r == 0, "mounting binfmt_misc in nami's user namespace: {} (Linux 6.7 or newer has one for each)", std::io::Error::last_os_error());
    }
    let line = format!(":nami-aarch64:M::{MAGIC}:{MASK}:{}:FP", emulator.display());
    std::fs::write(dir.join("register"), line).context("registering QEMU for aarch64 programs in binfmt_misc")
}
