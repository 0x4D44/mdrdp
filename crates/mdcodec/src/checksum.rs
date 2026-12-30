//! CRC-32 (gzip, PNG) and Adler-32 (zlib).

const fn crc_tables() -> [[u32; 256]; 16] {
    let mut tables = [[0u32; 256]; 16];
    let mut byte = 0;
    while byte < 256 {
        let mut crc = byte as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            bit += 1;
        }
        tables[0][byte] = crc;
        byte += 1;
    }
    let mut table = 1;
    while table < 16 {
        let mut byte = 0;
        while byte < 256 {
            let previous = tables[table - 1][byte];
            tables[table][byte] = (previous >> 8) ^ tables[0][(previous & 0xff) as usize];
            byte += 1;
        }
        table += 1;
    }
    tables
}

static CRC_TABLES: [[u32; 256]; 16] = crc_tables();

#[derive(Clone, Copy, Debug)]
pub(crate) struct Crc32(u32);

impl Crc32 {
    pub(crate) fn new() -> Self {
        Self(!0)
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        let t = &CRC_TABLES;
        let mut crc = self.0;
        let (blocks, tail) = bytes.as_chunks::<16>();
        for block in blocks {
            let word = |at: usize| {
                u32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]])
            };
            let fold = |table: usize, word: u32| {
                t[table + 3][(word & 0xff) as usize]
                    ^ t[table + 2][(word >> 8 & 0xff) as usize]
                    ^ t[table + 1][(word >> 16 & 0xff) as usize]
                    ^ t[table][(word >> 24) as usize]
            };
            crc = fold(12, word(0) ^ crc) ^ fold(8, word(4)) ^ fold(4, word(8)) ^ fold(0, word(12));
        }
        for &byte in tail {
            crc = (crc >> 8) ^ t[0][((crc ^ u32::from(byte)) & 0xff) as usize];
        }
        self.0 = crc;
    }

    pub(crate) fn finish(self) -> u32 {
        !self.0
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Adler32 {
    a: u32,
    b: u32,
}

impl Adler32 {
    const MODULUS: u32 = 65521;

    pub(crate) fn new() -> Self {
        Self { a: 1, b: 0 }
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        // The most bytes for which `b` cannot overflow a u32, in whole blocks.
        for run in bytes.chunks(5536) {
            let (blocks, tail) = run.as_chunks::<16>();
            // Sixteen interleaved sums, which the compiler vectorizes.
            let mut sums = [0u32; 16];
            let mut prefixes = [0u32; 16];
            for block in blocks {
                for i in 0..16 {
                    prefixes[i] += sums[i];
                    sums[i] += u32::from(block[i]);
                }
            }
            self.b += self.a * (blocks.len() as u32 * 16);
            for i in 0..16 {
                self.b += prefixes[i] * 16 + sums[i] * (16 - i as u32);
                self.a += sums[i];
            }
            for &byte in tail {
                self.a += u32::from(byte);
                self.b += self.a;
            }
            self.a %= Self::MODULUS;
            self.b %= Self::MODULUS;
        }
    }

    pub(crate) fn finish(self) -> u32 {
        self.b << 16 | self.a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_values() {
        let mut crc = Crc32::new();
        crc.update(b"123456789");
        assert_eq!(crc.finish(), 0xcbf4_3926);
        let mut adler = Adler32::new();
        adler.update(b"Wikipedia");
        assert_eq!(adler.finish(), 0x11e6_0398);
    }

    #[test]
    fn block_paths_agree_with_the_bytewise_definition() {
        for (len, fill) in [(5552 * 3 + 7, 0xffu8), (70_000, 0x5a), (31, 9), (0, 0)] {
            let data: Vec<u8> = (0..len)
                .map(|i| {
                    if fill == 0xff {
                        fill
                    } else {
                        (i * 7) as u8 ^ fill
                    }
                })
                .collect();
            let (mut a, mut b, mut crc) = (1u32, 0u32, !0u32);
            for &byte in &data {
                a = (a + u32::from(byte)) % 65521;
                b = (b + a) % 65521;
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
                }
            }
            for split in [0, len / 3, len] {
                let mut adler = Adler32::new();
                let mut fast = Crc32::new();
                adler.update(&data[..split]);
                adler.update(&data[split..]);
                fast.update(&data[..split]);
                fast.update(&data[split..]);
                assert_eq!(adler.finish(), b << 16 | a);
                assert_eq!(fast.finish(), !crc);
            }
        }
    }
}
