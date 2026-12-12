//! Your files, handed to namiOS: the folder `namios` on the drive, as anyone puts theirs there
//! by hand, with `system.nami.yaml`, `user.nami.yaml` (the first person's) or
//! `source` (a git address). Move to namiOS writes it to the NAMIOS drive of the ISO it wrote
//! (gpt.rs), once the ISO is checked (`add`, as write.rs's `then`), then reads it back. The ISO's
//! session takes it as it starts, and Install namiOS installs that computer: the files are
//! kept for the installed computer's first start, which sets it up from them (in namiOS's own part:
//! its live session and installer). The window hands the writer the same files in a folder (`--seed <folder>`).

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const DIR: &str = "namios";
const FILES: [&str; 3] = ["system.nami.yaml", "user.nami.yaml", "source"];
/// Their names before, still read, and removed when writing: system.nami.yaml was system.nami,
/// and computer.nami until 0.19; user.nami.yaml was user.nami. (.nami.yml is YAML's other ending.)
const OLD_SYSTEM_FILES: [&str; 3] = ["system.nami.yml", "system.nami", "computer.nami"];
const OLD_USER_FILES: [&str; 2] = ["user.nami.yml", "user.nami"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seed {
    pub system: Option<String>,
    pub user: Option<String>,
    /// e.g. `github:you/config/laptop`.
    pub source: Option<String>,
}

impl Seed {
    pub fn is_empty(&self) -> bool {
        self.system.is_none() && self.user.is_none() && self.source.is_none()
    }

    fn files(&self) -> Vec<(&'static str, String)> {
        let source = self.source.as_ref().map(|s| format!("{}\n", s.trim()));
        FILES.into_iter().zip([self.system.clone(), self.user.clone(), source]).filter_map(|(n, t)| Some((n, t?))).collect()
    }

    fn from_files(mut get: impl FnMut(&str) -> Option<String>) -> Seed {
        let system = get(FILES[0]).or_else(|| OLD_SYSTEM_FILES.iter().find_map(|n| get(n)));
        let user = get(FILES[1]).or_else(|| OLD_USER_FILES.iter().find_map(|n| get(n)));
        Seed { system, user, source: get(FILES[2]).map(|s| s.trim().to_string()) }
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        for n in FILES.iter().chain(OLD_SYSTEM_FILES.iter()).chain(OLD_USER_FILES.iter()) {
            let _ = std::fs::remove_file(dir.join(n));
        }
        for (n, t) in self.files() {
            std::fs::write(dir.join(n), t)?;
        }
        Ok(())
    }

    pub fn load(dir: &Path) -> Result<Seed, String> {
        let s = Seed::from_files(|n| std::fs::read(dir.join(n)).ok().map(|b| String::from_utf8_lossy(&b).into_owned()));
        if s.is_empty() {
            return Err(format!("No files to add in {}.", dir.display()));
        }
        Ok(s)
    }
}

/// Raw disks on Windows and macOS only take whole, aligned blocks.
const BLOCK: u64 = 64 << 10;

/// A partition inside `inner`, read and written a whole block at a time.
pub struct Part<D: Read + Write + Seek> {
    inner: D,
    base: u64,
    size: u64,
    pos: u64,
    /// (index, data, dirty)
    block: Option<(u64, Vec<u8>, bool)>,
}

impl<D: Read + Write + Seek> Part<D> {
    pub fn new(inner: D, base: u64, size: u64) -> Self {
        Part { inner, base, size, pos: 0, block: None }
    }

    fn write_back(&mut self) -> std::io::Result<()> {
        if let Some((b, data, dirty)) = &mut self.block {
            if *dirty {
                self.inner.seek(SeekFrom::Start(self.base + *b * BLOCK))?;
                self.inner.write_all(data)?;
                *dirty = false;
            }
        }
        Ok(())
    }

    fn load(&mut self, b: u64) -> std::io::Result<()> {
        if self.block.as_ref().is_some_and(|(at, _, _)| *at == b) {
            return Ok(());
        }
        self.write_back()?;
        let mut data = vec![0u8; BLOCK.min(self.size - b * BLOCK) as usize];
        self.inner.seek(SeekFrom::Start(self.base + b * BLOCK))?;
        self.inner.read_exact(&mut data)?;
        self.block = Some((b, data, false));
        Ok(())
    }

    pub fn into_inner(mut self) -> std::io::Result<D> {
        self.write_back()?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<D: Read + Write + Seek> Read for Part<D> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let b = self.pos / BLOCK;
        self.load(b)?;
        let (_, data, _) = self.block.as_ref().unwrap();
        let off = (self.pos - b * BLOCK) as usize;
        let n = buf.len().min(data.len() - off);
        buf[..n].copy_from_slice(&data[off..off + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<D: Read + Write + Seek> Write for Part<D> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.pos >= self.size {
            return Err(std::io::Error::other("past the partition's end"));
        }
        let b = self.pos / BLOCK;
        self.load(b)?;
        let (_, data, dirty) = self.block.as_mut().unwrap();
        let off = (self.pos - b * BLOCK) as usize;
        let n = buf.len().min(data.len() - off);
        data[off..off + n].copy_from_slice(&buf[..n]);
        *dirty = true;
        self.pos += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.write_back()?;
        self.inner.flush()
    }
}

impl<D: Read + Write + Seek> Seek for Part<D> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let p = match to {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
            SeekFrom::End(d) => self.size as i128 + d as i128,
        };
        if p < 0 {
            return Err(std::io::Error::other("seek before the start"));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}

/// Replaces whatever was in `namios/` on the FAT partition.
pub fn put<D: Read + Write + Seek>(disk: D, base: u64, size: u64, seed: &Seed) -> Result<D, String> {
    let bad = |e: std::io::Error| format!("Couldn't add your files to the USB drive: {e}");
    let mut part = Part::new(disk, base, size);
    {
        let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).map_err(bad)?;
        {
            let root = fs.root_dir();
            let dir = match root.open_dir(DIR) {
                Ok(d) => d,
                Err(_) => root.create_dir(DIR).map_err(bad)?,
            };
            for n in FILES.iter().chain(OLD_SYSTEM_FILES.iter()).chain(OLD_USER_FILES.iter()) {
                let _ = dir.remove(n);
            }
            for (n, t) in seed.files() {
                let mut f = dir.create_file(n).map_err(bad)?;
                f.truncate().map_err(bad)?;
                f.write_all(t.as_bytes()).map_err(bad)?;
                f.flush().map_err(bad)?;
            }
        }
        fs.unmount().map_err(bad)?;
    }
    part.into_inner().map_err(bad)
}

pub fn read<D: Read + Write + Seek>(disk: D, base: u64, size: u64) -> Result<Seed, String> {
    let bad = |e: std::io::Error| format!("Couldn't read your files back from the USB drive: {e}");
    let mut part = Part::new(disk, base, size);
    let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).map_err(bad)?;
    let dir = fs.root_dir().open_dir(DIR).map_err(bad)?;
    Ok(Seed::from_files(|n| {
        let mut f = dir.open_file(n).ok()?;
        let mut v = Vec::new();
        f.read_to_end(&mut v).ok()?;
        String::from_utf8(v).ok()
    }))
}

pub fn put_checked<D: Read + Write + Seek>(disk: D, base: u64, size: u64, seed: &Seed) -> Result<D, String> {
    let mut disk = put(disk, base, size, seed)?;
    let back = read(&mut disk, base, size)?;
    if back != *seed {
        return Err("Your files read back from the USB drive didn't match what was written. Try a different USB drive.".into());
    }
    Ok(disk)
}

/// Once the ISO is written and checked (write.rs's `then`): written into its NAMIOS drive, then
/// read back from the drive itself.
pub fn add(raw: &str, first: &[u8], seed: &Seed, progress: &Path) -> Result<(), String> {
    crate::write::say(progress, serde_json::json!({ "step": "seed" }));
    let drive = crate::gpt::drive(first)?;
    let dev = crate::write::open(raw, true).map_err(|e| format!("Couldn't add your files to the USB drive: {e}"))?;
    let dev = put(dev, drive.start, drive.size, seed)?;
    dev.sync_all().map_err(|e| format!("Couldn't add your files to the USB drive: {e}"))?;
    drop(dev);
    let mut dev = crate::write::open(raw, false).map_err(|e| format!("Couldn't verify the USB drive: {e}"))?;
    crate::write::forget_cache(&dev);
    let back = read(ReadOnly(&mut dev), drive.start, drive.size)?;
    if back != *seed {
        return Err("Verification failed. Your files read back didn't match what was written. Try a different USB drive.".into());
    }
    Ok(())
}

/// For APIs that want Read + Write + Seek when only reading.
struct ReadOnly<'a>(&'a mut std::fs::File);

impl Read for ReadOnly<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(b)
    }
}
impl Write for ReadOnly<'_> {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("read-only"))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Seek for ReadOnly<'_> {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const MIB: u64 = 1 << 20;

    /// A folder with the files by their names before (system.nami, user.nami): read, and
    /// written again by the names nami writes, the old ones gone.
    #[test]
    fn a_folder_with_the_names_before() {
        let d = std::env::temp_dir().join(format!("nami-gui-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("system.nami"), "hostname: old\n").unwrap();
        std::fs::write(d.join("user.nami"), "packages: [jq]\n").unwrap();
        let s = Seed::load(&d).unwrap();
        assert_eq!((s.system.as_deref(), s.user.as_deref()), (Some("hostname: old\n"), Some("packages: [jq]\n")));
        s.save(&d).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["system.nami.yaml", "user.nami.yaml"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A FAT32 partition of 40 MiB at 1 MiB, holding one of the image's files.
    fn disk() -> Vec<u8> {
        let mut part = Cursor::new(vec![0u8; 40 * MIB as usize]);
        fatfs::format_volume(&mut part, fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat32).volume_label(*b"ESP        ")).unwrap();
        {
            let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).unwrap();
            fs.root_dir().create_dir("EFI").unwrap().create_dir("BOOT").unwrap().create_file("BOOTX64.EFI").unwrap().write_all(b"shim").unwrap();
        }
        let mut d = vec![0x5au8; MIB as usize];
        d.extend(part.into_inner());
        d.extend(vec![0xa5u8; MIB as usize]);
        d
    }

    #[test]
    fn the_seed_goes_on_the_boot_partition() {
        let before = disk();
        let system = "# mine\nhostname: laptop\npackages:\n  - namios\n  - vlc\nunfree: true\n".to_string();
        let seed = Seed { system: Some(system.clone()), user: Some("packages: [ripgrep]\n".into()), source: None };
        let after = put_checked(Cursor::new(before.clone()), MIB, 40 * MIB, &seed).unwrap().into_inner();
        assert_eq!(after.len(), before.len());
        assert_eq!(after[..MIB as usize], before[..MIB as usize]);
        assert_eq!(after[41 * MIB as usize..], before[41 * MIB as usize..]);
        let mut part = Cursor::new(after[MIB as usize..41 * MIB as usize].to_vec());
        let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).unwrap();
        let mut shim = String::new();
        fs.root_dir().open_file("EFI/BOOT/BOOTX64.EFI").unwrap().read_to_string(&mut shim).unwrap();
        assert_eq!(shim, "shim");
        let mut got = String::new();
        fs.root_dir().open_file("namios/system.nami.yaml").unwrap().read_to_string(&mut got).unwrap();
        assert_eq!(got, system);
        let names: Vec<String> = fs.root_dir().open_dir("namios").unwrap().iter().map(|e| e.unwrap().file_name()).filter(|n| !n.starts_with('.')).collect();
        assert_eq!(names, ["system.nami.yaml", "user.nami.yaml"]);
    }

    #[test]
    fn a_git_address_alone_and_written_again() {
        let d = put_checked(Cursor::new(disk()), MIB, 40 * MIB, &Seed { system: Some("x: 1\n".into()), ..Default::default() }).unwrap();
        // Written again with only a git address: system.nami.yaml goes.
        let seed = Seed { source: Some("github:you/config/laptop".into()), ..Default::default() };
        let mut d = put_checked(d, MIB, 40 * MIB, &seed).unwrap();
        assert_eq!(read(&mut d, MIB, 40 * MIB).unwrap(), seed);
        let mut part = Cursor::new(d.into_inner()[MIB as usize..41 * MIB as usize].to_vec());
        let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).unwrap();
        let mut line = String::new();
        fs.root_dir().open_file("namios/source").unwrap().read_to_string(&mut line).unwrap();
        assert_eq!(line, "github:you/config/laptop\n");
        assert!(fs.root_dir().open_file("namios/system.nami.yaml").is_err());
    }

    #[test]
    fn handed_over_in_a_folder() {
        let dir = std::env::temp_dir().join(format!("namios-seed-test-{}", std::process::id()));
        let seed = Seed { system: Some("hostname: a\n".into()), user: None, source: Some(" github:a/b ".into()) };
        seed.save(&dir).unwrap();
        let back = Seed::load(&dir).unwrap();
        assert_eq!(back, Seed { source: Some("github:a/b".into()), ..seed });
        Seed::default().save(&dir).unwrap();
        assert!(Seed::load(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn written_in_whole_blocks() {
        /// Like a raw disk: only whole blocks at block boundaries.
        struct Raw(Cursor<Vec<u8>>);
        impl Read for Raw {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                assert!(self.0.position() % 4096 == 0 && b.len() % 4096 == 0, "read {} at {}", b.len(), self.0.position());
                self.0.read(b)
            }
        }
        impl Write for Raw {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                assert!(self.0.position() % 4096 == 0 && b.len() % 4096 == 0, "write {} at {}", b.len(), self.0.position());
                self.0.write(b)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl Seek for Raw {
            fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
                self.0.seek(p)
            }
        }
        let seed = Seed { system: Some("hostname: raw\n".into()), ..Default::default() };
        put_checked(Raw(Cursor::new(disk())), MIB, 40 * MIB, &seed).unwrap();
    }

    /// Directories fatfs makes must start as fsck.fat and chkdsk expect: "." then "..", short names
    /// only, ".." naming the root as cluster 0 (see vendor/fatfs, "namiOS:").
    #[test]
    fn a_directory_as_fat_has_them() {
        let seed = Seed { system: Some("hostname: x\n".into()), ..Default::default() };
        let d = put(Cursor::new(disk()), MIB, 40 * MIB, &seed).unwrap().into_inner();
        let dot = d.windows(12).position(|w| w == b".          \x10").expect("a \".\" entry");
        assert_eq!(dot % 512, 0, "\".\" is the directory's first entry");
        assert_eq!(&d[dot + 32..dot + 44], b"..         \x10", "\"..\" its second");
        assert_eq!(&d[dot + 32 + 20..dot + 32 + 22], [0, 0]);
        assert_eq!(&d[dot + 32 + 26..dot + 32 + 28], [0, 0], "\"..\" names the root as cluster 0");
    }

    /// An ISO as namiOS's is laid out (iso.rs): its GPT, and the NAMIOS drive (FAT16, 16 MiB, with
    /// namios/README.txt in it, as iso.rs makes it) at 8 MiB.
    #[test]
    fn found_on_the_isos_namios_drive() {
        let (at, size) = (8 * MIB, 16 * MIB);
        let mut d = vec![0x5au8; (at + size + MIB) as usize];
        let head = crate::gpt::tests::iso_head(at, size);
        d[..head.len()].copy_from_slice(&head);
        let mut part = Cursor::new(vec![0u8; size as usize]);
        fatfs::format_volume(&mut part, fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat16).volume_label(*b"NAMIOS     ")).unwrap();
        {
            let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).unwrap();
            fs.root_dir().create_dir("namios").unwrap().create_file("README.txt").unwrap().write_all(b"Put your system.nami.yaml in this folder").unwrap();
        }
        d[at as usize..(at + size) as usize].copy_from_slice(&part.into_inner());
        let drive = crate::gpt::drive(&d[..MIB as usize]).unwrap();
        assert_eq!((drive.start, drive.size), (at, size));
        let seed = Seed { system: Some("hostname: iso\n".into()), user: Some("packages: [ripgrep]\n".into()), source: None };
        let before = d.clone();
        let mut c = put_checked(Cursor::new(d), drive.start, drive.size, &seed).unwrap();
        assert_eq!(read(&mut c, drive.start, drive.size).unwrap(), seed);
        let after = c.into_inner();
        // Only the drive changes; its README stays.
        assert_eq!(after[..at as usize], before[..at as usize]);
        assert_eq!(after[(at + size) as usize..], before[(at + size) as usize..]);
        let mut part = Cursor::new(after[at as usize..(at + size) as usize].to_vec());
        let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).unwrap();
        let names: Vec<String> = fs.root_dir().open_dir("namios").unwrap().iter().map(|e| e.unwrap().file_name()).filter(|n| !n.starts_with('.')).collect();
        assert_eq!(names, ["README.txt", "system.nami.yaml", "user.nami.yaml"]);
    }
}
