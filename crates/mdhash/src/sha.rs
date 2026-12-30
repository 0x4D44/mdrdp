//! SHA-1 and SHA-256 (FIPS 180-4).

mod sha1;
mod sha256;

use std::fmt;
use std::io;
use std::ops::Deref;

/// What the SHA hashes have in common.
pub trait Digest: Sized {
    /// The digest: [`DigestBytes`] of the hash's length.
    type Output;

    /// A hasher that has seen no data.
    #[must_use]
    fn new() -> Self;

    /// Adds `data` to the message.
    fn update(&mut self, data: impl AsRef<[u8]>);

    /// The digest of the message.
    #[must_use]
    fn finalize(self) -> Self::Output;

    /// [`update`](Self::update), for building a hash in one expression.
    #[must_use]
    fn chain_update(mut self, data: impl AsRef<[u8]>) -> Self {
        self.update(data);
        self
    }

    /// The digest of `data` in one call.
    #[must_use]
    fn digest(data: impl AsRef<[u8]>) -> Self::Output {
        Self::new().chain_update(data).finalize()
    }
}

/// The digest type of the hash `D`.
pub type Output<D> = <D as Digest>::Output;

/// A finished digest. Reads as a byte slice, and formats as hex with `{:x}` or `{:X}`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DigestBytes<const N: usize>([u8; N]);

impl<const N: usize> DigestBytes<N> {
    /// The digest as a byte slice.
    #[must_use]
    pub const fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl<const N: usize> Deref for DigestBytes<N> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl<const N: usize> AsRef<[u8]> for DigestBytes<N> {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl<const N: usize> From<[u8; N]> for DigestBytes<N> {
    fn from(bytes: [u8; N]) -> Self {
        Self(bytes)
    }
}

impl<const N: usize> From<DigestBytes<N>> for [u8; N] {
    fn from(digest: DigestBytes<N>) -> Self {
        digest.0
    }
}

impl<const N: usize> IntoIterator for DigestBytes<N> {
    type Item = u8;
    type IntoIter = std::array::IntoIter<u8, N>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, const N: usize> IntoIterator for &'a DigestBytes<N> {
    type Item = &'a u8;
    type IntoIter = std::slice::Iter<'a, u8>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<const N: usize> fmt::Debug for DigestBytes<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Like the crates replaced, `{:.8x}` writes the first eight digits; width and `#` do nothing.
impl<const N: usize> fmt::LowerHex for DigestBytes<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_digits(&self.0, *b"0123456789abcdef", f)
    }
}

impl<const N: usize> fmt::UpperHex for DigestBytes<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_digits(&self.0, *b"0123456789ABCDEF", f)
    }
}

fn write_digits(bytes: &[u8], digits: [u8; 16], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    use fmt::Write as _;
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .take(f.precision().unwrap_or(usize::MAX))
        .try_for_each(|digit| f.write_char(char::from(digits[usize::from(digit)])))
}

/// The unfinished block of a Merkle–Damgård hash with `B`-byte blocks.
#[derive(Clone, Debug)]
struct Pending<const B: usize> {
    block: [u8; B],
    len: usize,
    /// Message bytes so far. SHA-1 and SHA-256 are only defined below 2^61 of them.
    total: u64,
}

impl<const B: usize> Pending<B> {
    const fn new() -> Self {
        Self {
            block: [0; B],
            len: 0,
            total: 0,
        }
    }

    #[inline]
    fn update(&mut self, mut data: &[u8], mut compress: impl FnMut(&[[u8; B]])) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.len != 0 {
            let taken = data.len().min(B - self.len);
            let (head, rest) = data.split_at(taken);
            self.block[self.len..self.len + taken].copy_from_slice(head);
            self.len += taken;
            data = rest;
            if self.len < B {
                return;
            }
            compress(std::slice::from_ref(&self.block));
        }
        let (blocks, tail) = data.as_chunks::<B>();
        if !blocks.is_empty() {
            compress(blocks);
        }
        self.block[..tail.len()].copy_from_slice(tail);
        self.len = tail.len();
    }

    /// Appends the padding: a one bit, zeroes, and the message's bit length, which fills the
    /// last `length_field` bytes of a block.
    #[inline]
    fn finish(mut self, length_field: usize, mut compress: impl FnMut(&[[u8; B]])) {
        self.block[self.len] = 0x80;
        self.block[self.len + 1..].fill(0);
        if self.len + 1 + length_field > B {
            compress(std::slice::from_ref(&self.block));
            self.block.fill(0);
        }
        let bits = (u128::from(self.total) << 3).to_be_bytes();
        self.block[B - length_field..].copy_from_slice(&bits[16 - length_field..]);
        compress(std::slice::from_ref(&self.block));
    }
}

macro_rules! sha {
    ($(#[$doc:meta])* $name:ident, $module:ident, $word:ty, $words:literal,
     block $block:literal, length $length:literal, output $output:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug)]
        pub struct $name {
            state: [$word; $words],
            pending: Pending<$block>,
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    state: $module::INITIAL,
                    pending: Pending::new(),
                }
            }
        }

        impl Digest for $name {
            type Output = DigestBytes<$output>;

            fn new() -> Self {
                Self::default()
            }

            #[inline]
            fn update(&mut self, data: impl AsRef<[u8]>) {
                let state = &mut self.state;
                self.pending
                    .update(data.as_ref(), |blocks| $module::compress(state, blocks));
            }

            fn finalize(self) -> Self::Output {
                let mut state = self.state;
                self.pending
                    .finish($length, |blocks| $module::compress(&mut state, blocks));
                let mut digest = [0; $output];
                for (bytes, word) in digest
                    .as_chunks_mut::<{ size_of::<$word>() }>()
                    .0
                    .iter_mut()
                    .zip(state)
                {
                    *bytes = word.to_be_bytes();
                }
                DigestBytes(digest)
            }
        }

        /// Lets `std::io::copy` hash a reader; writing never fails.
        impl io::Write for $name {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.update(data);
                Ok(data.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
    };
}

sha!(
    /// SHA-1. Broken against forgery: for matching known files and formats that require it.
    Sha1, sha1, u32, 5, block 64, length 8, output 20
);
sha!(
    /// SHA-256.
    Sha256, sha256, u32, 8, block 64, length 8, output 32
);

#[cfg(test)]
mod tests {
    use super::{Digest, DigestBytes, Output, Sha1, Sha256};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..=250).cycle().take(len).collect()
    }

    /// Computed by sha1 0.10.7 and sha2 0.10.9 over `pattern`, either side of every length
    /// where the padding changes shape.
    const FROZEN: &[(usize, &str, &str)] = &[
        (
            0,
            "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            1,
            "5ba93c9db0cff93f52b521d7420e43f6eda2784f",
            "6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d",
        ),
        (
            55,
            "8ae2d46729cfe68ff927af5eec9c7d1b66d65ac2",
            "463eb28e72f82e0a96c0a4cc53690c571281131f672aa229e0d45ae59b598b59",
        ),
        (
            56,
            "636e2ec698dac903498e648bd2f3af641d3c88cb",
            "da2ae4d6b36748f2a318f23e7ab1dfdf45acdc9d049bd80e59de82a60895f562",
        ),
        (
            63,
            "6d942da0c4392b123528f2905c713a3ce28364bd",
            "29af2686fd53374a36b0846694cc342177e428d1647515f078784d69cdb9e488",
        ),
        (
            64,
            "c6138d514ffa2135bfce0ed0b8fac65669917ec7",
            "fdeab9acf3710362bd2658cdc9a29e8f9c757fcf9811603a8c447cd1d9151108",
        ),
        (
            65,
            "69bd728ad6e13cd76ff19751fde427b00e395746",
            "4bfd2c8b6f1eec7a2afeb48b934ee4b2694182027e6d0fc075074f2fabb31781",
        ),
        (
            111,
            "bc544e24573d592290fdaff8ecf3f7f2b00cd483",
            "60780e9451bdc43cf4530ffc95cbb0c4eb24dae2c39f55f334d679e076c08065",
        ),
        (
            112,
            "e4ce142d09a84a8645338dd6535cbfaaf800d320",
            "09373f127d34e61dbbaa8bc4499c87074f2ddb10e1b465f506d7d70a15011979",
        ),
        (
            127,
            "89d7312a903f65cd2b3e34a975e55dbea9033353",
            "92ca0fa6651ee2f97b884b7246a562fa71250fedefe5ebf270d31c546bfea976",
        ),
        (
            128,
            "e6434bc401f98603d7eda504790c98c67385d535",
            "471fb943aa23c511f6f72f8d1652d9c880cfa392ad80503120547703e56a2be5",
        ),
        (
            129,
            "3352e41cc30b40ae80108970492b21014049e625",
            "5099c6a56203f9687f7d33f4bfdf576d31dc91f6b695ecea38b2770c87631135",
        ),
        (
            1000,
            "c9c960a0b925474fab83942cc27d504fc24ac37b",
            "4e4c294b331f7a2099a379bec34b9f9fc03dc46ab465d998f4d683da53487e6d",
        ),
    ];

    #[test]
    fn fips_180_4_examples() {
        assert_eq!(
            format!("{:x}", Sha1::digest("abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            format!("{:x}", Sha256::digest("abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn frozen_digests() {
        let data = pattern(1000);
        for &(len, sha1, sha256) in FROZEN {
            assert_eq!(hex(&Sha1::digest(&data[..len])), sha1, "{len}");
            assert_eq!(hex(&Sha256::digest(&data[..len])), sha256, "{len}");
        }
    }

    /// Each constant is the SHA-256 of a thousand digests from the crates replaced, sha1
    /// and sha2.
    #[test]
    fn every_length_to_a_thousand() {
        let data = pattern(1010);
        let mut all = [(); 2].map(|()| Sha256::new());
        for len in 0..1000 {
            let data = &data[len % 7..][..len];
            all[0].update(Sha1::digest(data));
            all[1].update(Sha256::digest(data));
        }
        assert_eq!(
            all.map(|hasher| hex(&hasher.finalize())),
            [
                "71afc12eeb10b4da0e7598ee22240536d4f01f0c0feaa28a15c5b9cc9b1b028a",
                "7911598d0f6f18c9c0ef294b3e24c3986f96465a722d9fbe6d27a4e41beb8b72",
            ]
        );
    }

    #[test]
    fn pieces_give_the_same_digest() {
        fn check<D: Digest<Output = DigestBytes<N>> + Clone, const N: usize>(data: &[u8]) {
            let whole = D::digest(data);
            for first in 0..data.len() {
                let mut hasher = D::new();
                hasher.update(&data[..first]);
                hasher.update([]);
                let copy = hasher.clone();
                for piece in data[first..].chunks(first + 1) {
                    hasher.update(piece);
                }
                assert_eq!(hasher.finalize(), whole, "{first}");
                assert_eq!(copy.chain_update(&data[first..]).finalize(), whole);
            }
        }
        let data = pattern(400);
        check::<Sha1, 20>(&data);
        check::<Sha256, 32>(&data);
    }

    #[test]
    fn a_digest_reads_as_bytes_and_formats_as_hex() {
        let digest: Output<Sha1> = Sha1::digest(b"abc");
        assert_eq!(
            format!("{digest:X}"),
            "A9993E364706816ABA3E25717850C26C9CD0D89D"
        );
        assert_eq!(format!("{digest:.7x}"), "a9993e3");
        assert_eq!(format!("{digest:.4X}|{digest:.0x}"), "A999|");
        assert_eq!(format!("{digest:#50x}"), format!("{digest:x}"));
        assert_eq!(format!("{digest:.99x}"), format!("{digest:x}"));
        assert_eq!(digest[..2], [0xa9, 0x99]);
        assert_eq!(digest.iter().copied().collect::<Vec<_>>(), digest.to_vec());
        let bytes: [u8; 20] = digest.into();
        assert_eq!(Output::<Sha1>::from(bytes), digest);
        assert_eq!(digest.as_slice(), bytes);

        let mut hasher = Sha256::new();
        std::io::copy(&mut &b"abc"[..], &mut hasher).unwrap();
        assert_eq!(hasher.finalize(), Sha256::digest(b"abc"));
    }
}
