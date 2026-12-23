//! A bottle's files say where Homebrew's prefix is with placeholders (`@@HOMEBREW_PREFIX@@`,
//! `@@HOMEBREW_CELLAR@@`, ...), which pouring it replaces with this Mac's places: in text files
//! wherever they are, and in a Mach-O program's or library's load commands (the libraries it
//! loads, its own name, its rpaths). Nowhere else in a binary: Homebrew makes a bottle with
//! the prefix built into a binary's data a bottle for one prefix (its `cellar`), and nami pours
//! those only at that prefix.
//!
//! A load command that gets longer grows into the room the linker leaves after the load
//! commands, before the first section; one that can't is an error, never a cut path. (A Linux
//! bottle's ELF files are linux.rs's.) A changed
//! Mach-O file's signature no longer holds: it's signed again (`codesign --sign -`) by the caller.

use anyhow::{bail, ensure, Result};

pub const PLACEHOLDER: &str = "@@HOMEBREW_";

/// The placeholders and what they become here.
pub fn placeholders(prefix: &str, repository: &str, linux: bool) -> Vec<(&'static str, String)> {
    vec![
        ("@@HOMEBREW_PREFIX@@", prefix.to_string()),
        ("@@HOMEBREW_CELLAR@@", format!("{prefix}/Cellar")),
        ("@@HOMEBREW_REPOSITORY@@", repository.to_string()),
        ("@@HOMEBREW_LIBRARY@@", format!("{repository}/Library")),
        ("@@HOMEBREW_PERL@@", "/usr/bin/perl".to_string()),
        ("@@HOMEBREW_JAVA@@", format!("{prefix}/opt/openjdk/libexec{}", if linux { "" } else { "/openjdk.jdk/Contents/Home" })),
    ]
}

pub fn replace_all(s: &str, map: &[(&str, String)]) -> String {
    let mut out = s.to_string();
    for (from, to) in map {
        if out.contains(from) {
            out = out.replace(from, to);
        }
    }
    out
}

/// A text file's placeholders replaced; None when it has none (or isn't text: a NUL byte).
pub fn text(data: &[u8], map: &[(&str, String)]) -> Option<Vec<u8>> {
    if data.contains(&0) || !data.windows(PLACEHOLDER.len()).any(|w| w == PLACEHOLDER.as_bytes()) {
        return None;
    }
    let s = std::str::from_utf8(data).ok()?;
    let out = replace_all(s, map);
    (out != s).then(|| out.into_bytes())
}

const MH_MAGIC: u32 = 0xfeed_face;
const MH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;

const LC_SEGMENT: u32 = 0x1;
const LC_SEGMENT_64: u32 = 0x19;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_ID_DYLIB: u32 = 0xd;
const LC_LOAD_WEAK_DYLIB: u32 = 0x8000_0018;
const LC_RPATH: u32 = 0x8000_001c;
const LC_REEXPORT_DYLIB: u32 = 0x8000_001f;
const LC_LAZY_LOAD_DYLIB: u32 = 0x20;
const LC_LOAD_UPWARD_DYLIB: u32 = 0x8000_0023;
const LC_DYLD_ENVIRONMENT: u32 = 0x27;

/// The load commands that name a path, and where in them its offset is.
fn path_command(cmd: u32) -> bool {
    matches!(cmd, LC_LOAD_DYLIB | LC_ID_DYLIB | LC_LOAD_WEAK_DYLIB | LC_RPATH | LC_REEXPORT_DYLIB | LC_LAZY_LOAD_DYLIB | LC_LOAD_UPWARD_DYLIB | LC_DYLD_ENVIRONMENT)
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// A compiled Java class starts with a universal file's four bytes too; where that says how
/// many parts it has, a class has its version, 45 or more.
pub fn is_macho(data: &[u8]) -> bool {
    matches!(le32(data, 0), Some(MH_MAGIC | MH_MAGIC_64)) || (matches!(be32(data, 0), Some(FAT_MAGIC | FAT_MAGIC_64)) && be32(data, 4).is_some_and(|parts| parts <= 32))
}

/// The placeholders in a Mach-O file's load commands replaced, in place; whether it changed.
/// A universal file's every slice.
pub fn macho(data: &mut [u8], map: &[(&str, String)]) -> Result<bool> {
    match be32(data, 0) {
        Some(m @ (FAT_MAGIC | FAT_MAGIC_64)) => {
            let n = be32(data, 4).unwrap_or(0) as usize;
            ensure!(n <= 32, "a universal file with {n} parts");
            let size = if m == FAT_MAGIC { 20 } else { 32 };
            let mut changed = false;
            for i in 0..n {
                let at = 8 + i * size;
                let (off, len) = if m == FAT_MAGIC {
                    (be32(data, at + 8).map(u64::from), be32(data, at + 12).map(u64::from))
                } else {
                    (be64(data, at + 8), be64(data, at + 16))
                };
                let (Some(off), Some(len)) = (off, len) else { bail!("a universal file cut short") };
                let (off, len) = (off as usize, len as usize);
                ensure!(off.checked_add(len).is_some_and(|e| e <= data.len()), "a universal file's part goes past its end");
                changed |= thin(&mut data[off..off + len], map)?;
            }
            Ok(changed)
        }
        _ => thin(data, map),
    }
}

fn thin(s: &mut [u8], map: &[(&str, String)]) -> Result<bool> {
    let (header, align) = match le32(s, 0) {
        Some(MH_MAGIC_64) => (32usize, 8usize),
        Some(MH_MAGIC) => (28, 4),
        // A slice of another kind (a big-endian one, an archive): nothing of it is read.
        _ => return Ok(false),
    };
    let (Some(ncmds), Some(sizeofcmds)) = (le32(s, 16), le32(s, 20)) else { bail!("a Mach-O file cut short") };
    let (ncmds, sizeofcmds) = (ncmds as usize, sizeofcmds as usize);
    ensure!(header + sizeofcmds <= s.len(), "a Mach-O file's load commands go past its end");
    let mut cmds: Vec<Vec<u8>> = Vec::with_capacity(ncmds);
    let mut at = header;
    let mut first_section = s.len();
    let mut changed = false;
    for _ in 0..ncmds {
        let (Some(cmd), Some(size)) = (le32(s, at), le32(s, at + 4)) else { bail!("a Mach-O file's load commands cut short") };
        let size = size as usize;
        ensure!(size >= 8 && at + size <= header + sizeofcmds, "a Mach-O load command that goes past the others");
        let bytes = &s[at..at + size];
        if cmd == LC_SEGMENT_64 || cmd == LC_SEGMENT {
            let (first, each, off_at, size_at, wide) = if cmd == LC_SEGMENT_64 { (72, 80, 48, 40, true) } else { (56, 68, 40, 36, false) };
            let n = le32(bytes, if wide { 64 } else { 48 }).unwrap_or(0) as usize;
            for k in 0..n {
                let base = first + k * each;
                let off = le32(bytes, base + off_at).unwrap_or(0) as usize;
                let len = if wide { u64::from_le_bytes(bytes.get(base + size_at..base + size_at + 8).and_then(|b| b.try_into().ok()).unwrap_or([0; 8])) } else { u64::from(le32(bytes, base + size_at).unwrap_or(0)) };
                let kind = le32(bytes, base + off_at + 16).unwrap_or(0) & 0xff;
                let zerofill = matches!(kind, 0x1 | 0xc | 0x12);
                if off > 0 && len > 0 && !zerofill {
                    first_section = first_section.min(off);
                }
            }
        }
        if path_command(cmd) {
            let str_at = le32(bytes, 8).unwrap_or(0) as usize;
            ensure!((12..size).contains(&str_at), "a Mach-O load command whose path is outside it");
            let raw = &bytes[str_at..];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            let path = String::from_utf8_lossy(&raw[..end]).into_owned();
            let new = replace_all(&path, map);
            if new != path {
                let mut c = bytes[..str_at].to_vec();
                c.extend_from_slice(new.as_bytes());
                c.push(0);
                let padded = if c.len() <= size { size } else { c.len().div_ceil(align) * align };
                c.resize(padded, 0);
                c[4..8].copy_from_slice(&(padded as u32).to_le_bytes());
                cmds.push(c);
                changed = true;
                at += size;
                continue;
            }
        }
        cmds.push(bytes.to_vec());
        at += size;
    }
    if !changed {
        return Ok(false);
    }
    let total: usize = cmds.iter().map(Vec::len).sum();
    ensure!(header + total <= first_section, "its load commands don't fit before its first section ({} bytes of room, {} needed)", first_section.saturating_sub(header + sizeofcmds), total - sizeofcmds);
    let end = header + sizeofcmds.max(total);
    let mut out = Vec::with_capacity(end - header);
    for c in &cmds {
        out.extend_from_slice(c);
    }
    out.resize(end - header, 0);
    s[header..end].copy_from_slice(&out);
    s[20..24].copy_from_slice(&(total as u32).to_le_bytes());
    Ok(true)
}

/// The paths a Mach-O file's load commands name (its libraries, its id, rpaths): to check.
pub fn paths(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let header = match le32(data, 0) {
        Some(MH_MAGIC_64) => 32,
        Some(MH_MAGIC) => 28,
        _ => return out,
    };
    let ncmds = le32(data, 16).unwrap_or(0) as usize;
    let mut at = header;
    for _ in 0..ncmds.min(4096) {
        let (Some(cmd), Some(size)) = (le32(data, at), le32(data, at + 4)) else { break };
        let size = size as usize;
        if size < 8 || at + size > data.len() {
            break;
        }
        if path_command(cmd) {
            let off = le32(data, at + 8).unwrap_or(0) as usize;
            if off < size {
                let raw = &data[at + off..at + size];
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                out.push(String::from_utf8_lossy(&raw[..end]).into_owned());
            }
        }
        at += size;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm() -> Vec<(&'static str, String)> {
        placeholders("/opt/homebrew", "/opt/homebrew", false)
    }

    /// jq 1.8.2's bottle for arm64_sequoia (its program's first 4400 bytes: the header and load
    /// commands, up to its first section): its own library by the Cellar's placeholder, with one
    /// byte to spare for "/opt/homebrew/Cellar" (a byte longer), oniguruma's by the prefix's.
    /// gettext's javaversion.class: Java's, not a Mac's universal program.
    #[test]
    fn a_java_class_isnt_a_macs_program() {
        assert!(!is_macho(b"\xca\xfe\xba\xbe\x00\x03\x00\x2d\x00\x1c\x07\x00"));
        assert!(!is_macho(b"\xca\xfe\xba\xbe\x00\x00\x00\x41"));
        assert!(is_macho(b"\xca\xfe\xba\xbe\x00\x00\x00\x02\x01\x00\x00\x07"));
        assert!(!is_macho(b"\xca\xfe\xba\xbe"));
    }

    #[test]
    fn jq_from_its_bottle_is_relocated() {
        let mut data = include_bytes!("../../tests/fixtures/formulae/jq-bin-head.macho").to_vec();
        assert!(is_macho(&data));
        assert_eq!(paths(&data), ["@@HOMEBREW_CELLAR@@/jq/1.8.2/lib/libjq.1.dylib", "/usr/lib/libSystem.B.dylib", "@@HOMEBREW_PREFIX@@/opt/oniguruma/lib/libonig.5.dylib"]);
        let len = data.len();
        assert!(macho(&mut data, &arm()).unwrap());
        assert_eq!(data.len(), len);
        assert_eq!(paths(&data), ["/opt/homebrew/Cellar/jq/1.8.2/lib/libjq.1.dylib", "/usr/lib/libSystem.B.dylib", "/opt/homebrew/opt/oniguruma/lib/libonig.5.dylib"]);
        // Again: nothing left to change.
        assert!(!macho(&mut data, &arm()).unwrap());
        // Intel's prefix, /usr/local: shorter still.
        let mut data = include_bytes!("../../tests/fixtures/formulae/jq-bin-head.macho").to_vec();
        assert!(macho(&mut data, &placeholders("/usr/local", "/usr/local/Homebrew", false)).unwrap());
        assert_eq!(paths(&data)[0], "/usr/local/Cellar/jq/1.8.2/lib/libjq.1.dylib");
    }

    /// A small 64-bit Mach-O: one segment whose section starts at `first`, and the commands given.
    fn made(cmds: &[(u32, &str)], first: u32) -> Vec<u8> {
        let mut lc = Vec::new();
        let mut seg = vec![0u8; 72 + 80];
        seg[0..4].copy_from_slice(&LC_SEGMENT_64.to_le_bytes());
        seg[4..8].copy_from_slice(&(152u32).to_le_bytes());
        seg[64..68].copy_from_slice(&1u32.to_le_bytes());
        seg[72 + 40..72 + 48].copy_from_slice(&100u64.to_le_bytes());
        seg[72 + 48..72 + 52].copy_from_slice(&first.to_le_bytes());
        lc.extend(seg);
        for (cmd, path) in cmds {
            let off = if *cmd == LC_RPATH { 12 } else { 24 };
            let mut c = vec![0u8; off];
            c[0..4].copy_from_slice(&cmd.to_le_bytes());
            c[8..12].copy_from_slice(&(off as u32).to_le_bytes());
            c.extend(path.as_bytes());
            c.push(0);
            c.resize(c.len().div_ceil(8) * 8, 0);
            let n = c.len() as u32;
            c[4..8].copy_from_slice(&n.to_le_bytes());
            lc.extend(c);
        }
        let mut f = vec![0u8; 32];
        f[0..4].copy_from_slice(&MH_MAGIC_64.to_le_bytes());
        f[16..20].copy_from_slice(&((cmds.len() + 1) as u32).to_le_bytes());
        f[20..24].copy_from_slice(&(lc.len() as u32).to_le_bytes());
        f.extend(lc);
        f.resize(first as usize + 100, 0xaa);
        f
    }

    /// A path that gets longer than its command grows into the room before the first section,
    /// the commands after it moved along; the section's bytes stay where they were.
    #[test]
    fn a_longer_path_grows_into_the_room_there_is() {
        // After the command's 24 bytes, the path (39 bytes) and its NUL fill it to 64: no spare byte.
        let mut f = made(&[(LC_ID_DYLIB, "@@HOMEBREW_CELLAR@@/x/1.0/lib/libxy.dyl"), (LC_RPATH, "@@HOMEBREW_PREFIX@@/lib"), (LC_LOAD_DYLIB, "/usr/lib/libSystem.B.dylib")], 4096);
        let section = f[4096..].to_vec();
        assert!(macho(&mut f, &arm()).unwrap());
        assert_eq!(paths(&f), ["/opt/homebrew/Cellar/x/1.0/lib/libxy.dyl", "/opt/homebrew/lib", "/usr/lib/libSystem.B.dylib"]);
        assert_eq!(&f[4096..], &section[..]);
        let sizeofcmds = le32(&f, 20).unwrap() as usize;
        assert_eq!(sizeofcmds % 8, 0);
        // With no room, an error, and nothing cut.
        let mut tight = made(&[(LC_ID_DYLIB, "@@HOMEBREW_CELLAR@@/x/1.0/lib/libxy.dyl")], 32 + 152 + 64);
        let was = tight.clone();
        assert!(macho(&mut tight, &arm()).unwrap_err().to_string().contains("don't fit before its first section"));
        assert_eq!(tight, was);
    }

    #[test]
    fn a_universal_file_has_each_part_relocated() {
        let one = made(&[(LC_LOAD_DYLIB, "@@HOMEBREW_PREFIX@@/opt/a/lib/liba.dylib")], 1024);
        let mut fat = vec![0u8; 8 + 2 * 20];
        fat[0..4].copy_from_slice(&FAT_MAGIC.to_be_bytes());
        fat[4..8].copy_from_slice(&2u32.to_be_bytes());
        let mut at = 4096usize;
        for i in 0..2 {
            let e = 8 + i * 20;
            fat[e + 8..e + 12].copy_from_slice(&(at as u32).to_be_bytes());
            fat[e + 12..e + 16].copy_from_slice(&(one.len() as u32).to_be_bytes());
            at += one.len().div_ceil(4096) * 4096;
        }
        fat.resize(4096, 0);
        fat.extend(&one);
        fat.resize(4096 + one.len().div_ceil(4096) * 4096, 0);
        fat.extend(&one);
        assert!(macho(&mut fat, &arm()).unwrap());
        assert_eq!(paths(&fat[4096..]), ["/opt/homebrew/opt/a/lib/liba.dylib"]);
        let second = 4096 + one.len().div_ceil(4096) * 4096;
        assert_eq!(paths(&fat[second..]), ["/opt/homebrew/opt/a/lib/liba.dylib"]);
    }

    #[test]
    fn text_files_have_every_placeholder_replaced() {
        let pc = b"prefix=@@HOMEBREW_CELLAR@@/jq/1.8.2\nlibdir=${prefix}/lib\nRequires.private: @@HOMEBREW_PREFIX@@/opt/oniguruma\n";
        let out = String::from_utf8(text(pc, &arm()).unwrap()).unwrap();
        assert_eq!(out, "prefix=/opt/homebrew/Cellar/jq/1.8.2\nlibdir=${prefix}/lib\nRequires.private: /opt/homebrew/opt/oniguruma\n");
        assert!(text(b"#!/bin/sh\necho hi\n", &arm()).is_none());
        // Binary data isn't text, placeholders or not.
        assert!(text(b"\0@@HOMEBREW_PREFIX@@", &arm()).is_none());
        assert!(text(b"#!@@HOMEBREW_PERL@@ -w\n", &arm()).is_some_and(|o| o == b"#!/usr/bin/perl -w\n"));
    }

    #[test]
    fn other_files_are_not_macho() {
        assert!(!is_macho(b"#!/bin/sh"));
        let mut not = b"\x7fELF....".to_vec();
        assert!(!macho(&mut not, &arm()).unwrap());
    }
}
