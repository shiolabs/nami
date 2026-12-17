//! A PKGBUILD's checksums of its sources (makepkg's md5sums to b2sums), checked by reading
//! each file once, a block at a time: a source of several GB never sits in memory.

use std::io::Read;
use std::path::Path;

use anyhow::{bail, Result};
use sha2::Digest;

/// Hex digits of a sum of `algo`.
pub fn hex_len(algo: &str) -> usize {
    match algo {
        "md5" => 32,
        "sha1" => 40,
        "sha224" => 56,
        "sha256" => 64,
        "sha384" => 96,
        _ => 128, // sha512, b2
    }
}

enum Hasher {
    Md5(Md5),
    Sha1(crate::openpgp::Sha1),
    Sha224(sha2::Sha224),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    B2(super::blake2b::Blake2b),
}

impl Hasher {
    fn new(algo: &str) -> Result<Self> {
        Ok(match algo {
            "md5" => Hasher::Md5(Md5::default()),
            "sha1" => Hasher::Sha1(Default::default()),
            "sha224" => Hasher::Sha224(Default::default()),
            "sha256" => Hasher::Sha256(Default::default()),
            "sha384" => Hasher::Sha384(Default::default()),
            "sha512" => Hasher::Sha512(Default::default()),
            "b2" => Hasher::B2(Default::default()),
            _ => bail!("{algo}sums aren't a checksum nami knows"),
        })
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Md5(h) => h.update(data),
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha224(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha384(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
            Hasher::B2(h) => h.update(data),
        }
    }

    fn finish(self) -> String {
        match self {
            Hasher::Md5(h) => super::hex(&h.finish()),
            Hasher::Sha1(h) => super::hex(&h.finish()),
            Hasher::Sha224(h) => super::hex(&h.finalize()),
            Hasher::Sha256(h) => super::hex(&h.finalize()),
            Hasher::Sha384(h) => super::hex(&h.finalize()),
            Hasher::Sha512(h) => super::hex(&h.finalize()),
            Hasher::B2(h) => super::hex(&h.finish()),
        }
    }
}

/// Each of `algos`' sum of what `r` reads, in lowercase hex, read once.
pub fn sums_of(mut r: impl Read, algos: &[&str]) -> Result<Vec<String>> {
    let mut hashers = algos.iter().map(|a| Hasher::new(a)).collect::<Result<Vec<_>>>()?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for h in &mut hashers {
            h.update(&buf[..n]);
        }
    }
    Ok(hashers.into_iter().map(Hasher::finish).collect())
}

/// The first of `want` ((algorithm, hex) pairs) the file at `path` doesn't match, with the
/// sum it has; None when it matches them all.
pub fn mismatch(path: &Path, want: &[(&str, &str)]) -> Result<Option<(String, String)>> {
    if want.is_empty() {
        return Ok(None);
    }
    let algos: Vec<&str> = want.iter().map(|(a, _)| *a).collect();
    let got = sums_of(std::fs::File::open(path)?, &algos)?;
    Ok(want.iter().zip(got).find(|((_, w), g)| !w.eq_ignore_ascii_case(g)).map(|((a, _), g)| (a.to_string(), g)))
}

/// MD5 (RFC 1321), for makepkg's md5sums: a check that the download is the one meant, never
/// trust on its own.
pub struct Md5 {
    s: [u32; 4],
    buf: Vec<u8>,
    len: u64,
}

impl Default for Md5 {
    fn default() -> Self {
        Md5 { s: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476], buf: Vec::with_capacity(64), len: 0 }
    }
}

const K: [u32; 64] = {
    // floor(abs(sin(i + 1)) * 2^32), as RFC 1321 lists them.
    [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122,
        0xfd987193, 0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6,
        0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60,
        0xbebfbc70, 0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039,
        0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1, 0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ]
};

const R: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4,
    11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

impl Md5 {
    pub fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if !self.buf.is_empty() {
            let take = (64 - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == 64 {
                let block = std::mem::take(&mut self.buf);
                self.block(&block);
                self.buf = block;
                self.buf.clear();
            }
        }
        let mut chunks = data.chunks_exact(64);
        for c in &mut chunks {
            self.block(c);
        }
        self.buf.extend_from_slice(chunks.remainder());
    }

    fn block(&mut self, c: &[u8]) {
        let m: Vec<u32> = c.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let [mut a, mut b, mut cc, mut d] = self.s;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & cc) | (!b & d), i),
                1 => ((d & b) | (!d & cc), (5 * i + 1) % 16),
                2 => (b ^ cc ^ d, (3 * i + 5) % 16),
                _ => (cc ^ (b | !d), (7 * i) % 16),
            };
            let t = d;
            d = cc;
            cc = b;
            b = b.wrapping_add(a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]).rotate_left(R[i]));
            a = t;
        }
        for (s, v) in self.s.iter_mut().zip([a, b, cc, d]) {
            *s = s.wrapping_add(v);
        }
    }

    pub fn finish(mut self) -> [u8; 16] {
        let bits = self.len.wrapping_mul(8);
        let mut pad = vec![0x80u8];
        pad.resize((55usize.wrapping_sub(self.len as usize % 64)) % 64 + 1, 0);
        pad.extend_from_slice(&bits.to_le_bytes());
        let len = self.len;
        self.update(&pad);
        self.len = len;
        let mut out = [0u8; 16];
        for (o, s) in out.chunks_exact_mut(4).zip(self.s) {
            o.copy_from_slice(&s.to_le_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_is_md5() {
        let md5 = |d: &[u8]| {
            let mut h = Md5::default();
            h.update(d);
            super::super::hex(&h.finish())
        };
        // RFC 1321's test suite.
        assert_eq!(md5(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5(b"message digest"), "f96b697d7cb7938d525a2f31aaf161d0");
        assert_eq!(md5(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"), "57edf4a22be3c955ac49da2e2107b67a");
        // Fed in pieces that cross a block's edge.
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        let mut h = Md5::default();
        for c in data.chunks(37) {
            h.update(c);
        }
        assert_eq!(super::super::hex(&h.finish()), md5(&data));
        for n in [55, 56, 63, 64, 65, 119, 120] {
            assert_eq!(md5(&vec![b'a'; n]).len(), 32);
        }
        assert_eq!(md5(&[b'a'; 64]), "014842d480b571495a4a0363793f7367");
    }

    #[test]
    fn files_are_checked_a_block_at_a_time() {
        let dir = std::env::temp_dir().join(format!("nami-sums-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a");
        std::fs::write(&f, b"abc").unwrap();
        let got = sums_of(std::fs::File::open(&f).unwrap(), &["md5", "sha1", "sha256", "sha224", "sha384"]).unwrap();
        assert_eq!(got[0], "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(got[1], "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(got[2], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(got[3], "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7");
        assert_eq!(got[4].len(), 96);
        assert_eq!(mismatch(&f, &[("md5", "900150983CD24FB0D6963F7D28E17F72")]).unwrap(), None, "either case");
        let (algo, had) = mismatch(&f, &[("sha256", &got[2]), ("sha1", &"0".repeat(40))]).unwrap().unwrap();
        assert_eq!((algo.as_str(), had.as_str()), ("sha1", "a9993e364706816aba3e25717850c26c9cd0d89d"));
        let b2 = sums_of(&b""[..], &["b2"]).unwrap();
        assert_eq!(b2[0], "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
