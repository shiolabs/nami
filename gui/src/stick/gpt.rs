//! Finds the NAMIOS drive in namiOS's ISO: the small FAT partition after it, as namiOS makes it,
//! a Microsoft basic data partition in its GPT, which Windows and macOS show as a drive once the
//! ISO's on a USB drive. Your files go there for the install (seed.rs's `add`).

/// Microsoft's basic data (FAT, NTFS).
pub const DATA_TYPE: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub start: u64,
    pub size: u64,
}

/// Reads the GPT from the ISO's first chunk: its last basic data partition.
pub fn drive(head: &[u8]) -> Result<Region, String> {
    let bad = || "The namiOS download has an unexpected partition table. Try again.".to_string();
    let u32_at = |o: usize| head.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(bad);
    let u64_at = |o: usize| head.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).ok_or_else(bad);
    if head.get(512..520) != Some(b"EFI PART") {
        return Err(bad());
    }
    let (at, count, each) = (u64_at(512 + 72)? as usize * 512, u32_at(512 + 80)? as usize, u32_at(512 + 84)? as usize);
    if each < 128 {
        return Err(bad());
    }
    let mut found = None;
    for i in 0..count.min(256) {
        let e = at + i * each;
        let Some(kind) = head.get(e..e + 16) else { break };
        let (first, last) = (u64_at(e + 32)?, u64_at(e + 40)?);
        if guid(kind) == DATA_TYPE && last >= first {
            found = Some(Region { start: first * 512, size: (last + 1 - first) * 512 });
        }
    }
    found.ok_or_else(bad)
}

/// A GUID as GPT stores it (its first three parts little-endian).
fn guid(b: &[u8]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A GPT as xorriso writes the ISO's (`-appended_part_as_gpt`): the ISO, its boot partition,
    /// then the NAMIOS drive, in 248 entries.
    pub fn iso_head(drive_at: u64, drive_size: u64) -> Vec<u8> {
        let mut d = vec![0u8; 32 << 10];
        d[512..520].copy_from_slice(b"EFI PART");
        d[512 + 72..512 + 80].copy_from_slice(&2u64.to_le_bytes());
        d[512 + 80..512 + 84].copy_from_slice(&248u32.to_le_bytes());
        d[512 + 84..512 + 88].copy_from_slice(&128u32.to_le_bytes());
        let linux = [0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4];
        let esp = [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];
        let data = [0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7];
        for (i, (kind, start, end)) in [(linux, 32 << 10, drive_at / 2), (esp, drive_at / 2, drive_at), (data, drive_at, drive_at + drive_size)].into_iter().enumerate() {
            let e = 1024 + i * 128;
            d[e..e + 16].copy_from_slice(&kind);
            d[e + 32..e + 40].copy_from_slice(&(start / 512).to_le_bytes());
            d[e + 40..e + 48].copy_from_slice(&(end / 512 - 1).to_le_bytes());
        }
        d
    }

    #[test]
    fn the_namios_drive_in_the_isos_gpt() {
        // (namiOS 0.19.0's ISO, as sfdisk lists it: the drive at sector 5605136, 32768 sectors.)
        let head = iso_head(5605136 * 512, 32768 * 512);
        assert_eq!(guid(&head[1024 + 256..1024 + 272]), DATA_TYPE);
        assert_eq!(drive(&head).unwrap(), Region { start: 5605136 * 512, size: 16 << 20 });
        assert!(drive(&head[..1024]).is_err());
        let mut none = head.clone();
        none[1024 + 256..1024 + 384].fill(0);
        assert!(drive(&none).is_err());
        assert!(drive(&[0u8; 4096]).is_err());
    }
}
