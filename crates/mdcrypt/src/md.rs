//! MD4 (RFC 1320), MD5 (RFC 1321) and HMAC-MD5 (RFC 2104).

use crate::Wipe;

const INITIAL: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];

/// A message being hashed in 64-byte blocks. MD4 and MD5 differ only in the block function.
struct Hasher {
    state: [u32; 4],
    block: [u8; 64],
    filled: usize,
    total: u64,
    compress: fn(&mut [u32; 4], &[u32; 16]),
}

impl Hasher {
    fn new(compress: fn(&mut [u32; 4], &[u32; 16])) -> Self {
        Self {
            state: INITIAL,
            block: [0; 64],
            filled: 0,
            total: 0,
            compress,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        while !data.is_empty() {
            let taken = data.len().min(64 - self.filled);
            let (head, rest) = data.split_at(taken);
            self.block[self.filled..self.filled + taken].copy_from_slice(head);
            self.filled += taken;
            data = rest;
            if self.filled == 64 {
                self.run();
            }
        }
    }

    fn run(&mut self) {
        let mut words = [0; 16];
        for (word, bytes) in words.iter_mut().zip(self.block.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        (self.compress)(&mut self.state, &words);
        words.wipe();
        self.filled = 0;
    }

    fn finish(mut self) -> [u8; 16] {
        let bits = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        while self.filled != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_le_bytes());
        let mut digest = [0; 16];
        for (bytes, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *bytes = word.to_le_bytes();
        }
        digest
    }
}

/// What is hashed is often a password or a key.
impl Drop for Hasher {
    fn drop(&mut self) {
        self.block.wipe();
        self.state.wipe();
    }
}

fn compress_md4(state: &mut [u32; 4], x: &[u32; 16]) {
    const ORDER: [[usize; 16]; 3] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15],
        [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15],
    ];
    const SHIFT: [[u32; 4]; 3] = [[3, 7, 11, 19], [3, 5, 9, 13], [3, 9, 11, 15]];
    let [mut a, mut b, mut c, mut d] = *state;
    for round in 0..3 {
        for step in 0..16 {
            let mixed = match round {
                0 => (b & c) | (!b & d),
                1 => ((b & c) | (b & d) | (c & d)).wrapping_add(0x5a82_7999),
                _ => (b ^ c ^ d).wrapping_add(0x6ed9_eba1),
            };
            let next = a
                .wrapping_add(mixed)
                .wrapping_add(x[ORDER[round][step]])
                .rotate_left(SHIFT[round][step % 4]);
            (a, b, c, d) = (d, next, b, c);
        }
    }
    add(state, [a, b, c, d]);
}

fn compress_md5(state: &mut [u32; 4], x: &[u32; 16]) {
    const SHIFT: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    #[rustfmt::skip]
    const SINE: [u32; 64] = [
        0xd76a_a478, 0xe8c7_b756, 0x2420_70db, 0xc1bd_ceee, 0xf57c_0faf, 0x4787_c62a, 0xa830_4613, 0xfd46_9501,
        0x6980_98d8, 0x8b44_f7af, 0xffff_5bb1, 0x895c_d7be, 0x6b90_1122, 0xfd98_7193, 0xa679_438e, 0x49b4_0821,
        0xf61e_2562, 0xc040_b340, 0x265e_5a51, 0xe9b6_c7aa, 0xd62f_105d, 0x0244_1453, 0xd8a1_e681, 0xe7d3_fbc8,
        0x21e1_cde6, 0xc337_07d6, 0xf4d5_0d87, 0x455a_14ed, 0xa9e3_e905, 0xfcef_a3f8, 0x676f_02d9, 0x8d2a_4c8a,
        0xfffa_3942, 0x8771_f681, 0x6d9d_6122, 0xfde5_380c, 0xa4be_ea44, 0x4bde_cfa9, 0xf6bb_4b60, 0xbebf_bc70,
        0x289b_7ec6, 0xeaa1_27fa, 0xd4ef_3085, 0x0488_1d05, 0xd9d4_d039, 0xe6db_99e5, 0x1fa2_7cf8, 0xc4ac_5665,
        0xf429_2244, 0x432a_ff97, 0xab94_23a7, 0xfc93_a039, 0x655b_59c3, 0x8f0c_cc92, 0xffef_f47d, 0x8584_5dd1,
        0x6fa8_7e4f, 0xfe2c_e6e0, 0xa301_4314, 0x4e08_11a1, 0xf753_7e82, 0xbd3a_f235, 0x2ad7_d2bb, 0xeb86_d391,
    ];
    let [mut a, mut b, mut c, mut d] = *state;
    for step in 0..64 {
        let (mixed, word) = match step / 16 {
            0 => ((b & c) | (!b & d), step),
            1 => ((d & b) | (!d & c), (5 * step + 1) % 16),
            2 => (b ^ c ^ d, (3 * step + 5) % 16),
            _ => (c ^ (b | !d), 7 * step % 16),
        };
        let turned = a
            .wrapping_add(mixed)
            .wrapping_add(SINE[step])
            .wrapping_add(x[word])
            .rotate_left(SHIFT[step / 16][step % 4]);
        (a, b, c, d) = (d, b.wrapping_add(turned), b, c);
    }
    add(state, [a, b, c, d]);
}

fn add(state: &mut [u32; 4], words: [u32; 4]) {
    for (state, word) in state.iter_mut().zip(words) {
        *state = state.wrapping_add(word);
    }
}

/// The MD4 digest of `data`.
#[must_use]
pub fn md4(data: &[u8]) -> [u8; 16] {
    let mut hasher = Hasher::new(compress_md4);
    hasher.update(data);
    hasher.finish()
}

/// MD5 of a message given in pieces.
pub struct Md5(Hasher);

impl Md5 {
    #[must_use]
    pub fn new() -> Self {
        Self(Hasher::new(compress_md5))
    }

    /// Adds `data` to the message.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// The digest of the message.
    #[must_use]
    pub fn finish(self) -> [u8; 16] {
        self.0.finish()
    }
}

impl Default for Md5 {
    fn default() -> Self {
        Self::new()
    }
}

/// The MD5 digest of `parts`, joined.
#[must_use]
pub fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut hasher = Md5::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finish()
}

/// The HMAC-MD5 of `parts`, joined, under `key`.
#[must_use]
pub fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..16].copy_from_slice(&md5(&[key]));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    xor(&mut block, 0x36);
    let mut inner = Md5::new();
    inner.update(&block);
    for part in parts {
        inner.update(part);
    }
    xor(&mut block, 0x36 ^ 0x5c);
    let digest = md5(&[&block, &inner.finish()]);
    block.wipe();
    digest
}

/// In place, so that no second copy of the key is left behind.
fn xor(block: &mut [u8; 64], mask: u8) {
    for byte in block {
        *byte ^= mask;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

    #[test]
    fn rfc_1320_examples() {
        for (message, digest) in [
            (&b""[..], "31d6cfe0d16ae931b73c59d7e0c089c0"),
            (b"a", "bde52cb31de33e46245e05fbdbd6fb24"),
            (b"abc", "a448017aaf21d8525fc10ae87aa6729d"),
            (b"message digest", "d9130a8164549fe818874806e1c7014b"),
            (ALNUM, "043f8582f241db351ce627e153e7f0e4"),
        ] {
            assert_eq!(hex(&md4(message)), digest);
        }
    }

    #[test]
    fn rfc_1321_examples() {
        for (message, digest) in [
            (&b""[..], "d41d8cd98f00b204e9800998ecf8427e"),
            (b"a", "0cc175b9c0f1b6a831c399e269772661"),
            (b"abc", "900150983cd24fb0d6963f7d28e17f72"),
            (b"message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (ALNUM, "d174ab98d277d9f5a5611c2c9f419d9f"),
        ] {
            assert_eq!(hex(&md5(&[message])), digest);
        }
    }

    #[test]
    fn rfc_2202_examples() {
        for (key, message, digest) in [
            (
                &[0x0b; 16][..],
                &b"Hi There"[..],
                "9294727a3638bb1c13f48ef8158bfc9d",
            ),
            (
                b"Jefe",
                b"what do ya want for nothing?",
                "750c783e6ab0b503eaa86e310a5db738",
            ),
            (&[0xaa; 16], &[0xdd; 50], "56be34521d144c88dbb8c733f0e8b3f6"),
            (
                &[0xaa; 80],
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                "6b1ab7fe4bd7bf8f0b62e6ce61b9d0cd",
            ),
        ] {
            assert_eq!(hex(&hmac_md5(key, &[message])), digest);
        }
    }

    #[test]
    fn pieces_give_the_same_digest() {
        let data: Vec<u8> = (0..=250).cycle().take(200).collect();
        for first in 0..data.len() {
            let (a, b) = data.split_at(first);
            assert_eq!(md5(&[a, b]), md5(&[&data]));
            assert_eq!(hmac_md5(b"key", &[a, b]), hmac_md5(b"key", &[&data]));
        }
    }
}
