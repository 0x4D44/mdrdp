//! SHA-256's compression function (FIPS 180-4 section 6.2.2).
//!
//! The x86-64 and `AArch64` routes come from the first-party `observation.rs` of
//! `mddec-vaxstation4000m60`, reworked to take many blocks and to be chosen at run time.

pub const INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const ROUND: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[inline]
pub fn compress(state: &mut [u32; 8], blocks: &[[u8; 64]]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sha")
        && std::arch::is_x86_feature_detected!("ssse3")
        && std::arch::is_x86_feature_detected!("sse4.1")
    {
        // SAFETY: the CPU features were just checked.
        unsafe { compress_x86(state, blocks) };
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("bmi1") && std::arch::is_x86_feature_detected!("bmi2") {
        // SAFETY: the CPU features were just checked.
        unsafe { compress_bmi(state, blocks) };
        return;
    }
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    if std::arch::is_aarch64_feature_detected!("sha2") {
        // SAFETY: the CPU feature was just checked.
        unsafe { compress_arm(state, blocks) };
        return;
    }
    compress_portable(state, blocks);
}

/// The portable code again; three-operand rotates and `ANDN` make it faster on the Intel
/// CPUs that came before the SHA instructions.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi1,bmi2")]
fn compress_bmi(state: &mut [u32; 8], blocks: &[[u8; 64]]) {
    compress_portable(state, blocks);
}

#[inline(always)]
fn compress_portable(state: &mut [u32; 8], blocks: &[[u8; 64]]) {
    // Renaming the variables instead of moving them saves seven copies a round.
    macro_rules! round {
        ($a:ident $b:ident $c:ident $d:ident $e:ident $f:ident $g:ident $h:ident, $wk:expr) => {
            let first = $h
                .wrapping_add($e.rotate_right(6) ^ $e.rotate_right(11) ^ $e.rotate_right(25))
                .wrapping_add($g ^ ($e & ($f ^ $g)))
                .wrapping_add($wk);
            $d = $d.wrapping_add(first);
            $h = first
                .wrapping_add($a.rotate_right(2) ^ $a.rotate_right(13) ^ $a.rotate_right(22))
                .wrapping_add(($a & $b) | ($c & ($a | $b)));
        };
    }
    for block in blocks {
        let mut w = [0_u32; 16];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (group, k) in ROUND.as_chunks::<16>().0.iter().enumerate() {
            // The next schedule word replaces the oldest one just before its round.
            macro_rules! word {
                ($i:expr) => {{
                    const I: usize = $i;
                    if group != 0 {
                        let near = w[(I + 1) % 16];
                        let far = w[(I + 14) % 16];
                        let s0 = near.rotate_right(7) ^ near.rotate_right(18) ^ (near >> 3);
                        let s1 = far.rotate_right(17) ^ far.rotate_right(19) ^ (far >> 10);
                        w[I] = w[I]
                            .wrapping_add(s0)
                            .wrapping_add(w[(I + 9) % 16])
                            .wrapping_add(s1);
                    }
                    w[I].wrapping_add(k[I])
                }};
            }
            macro_rules! eight_rounds {
                ($i:literal) => {
                round!(a b c d e f g h, word!($i));
                round!(h a b c d e f g, word!($i + 1));
                round!(g h a b c d e f, word!($i + 2));
                round!(f g h a b c d e, word!($i + 3));
                round!(e f g h a b c d, word!($i + 4));
                round!(d e f g h a b c, word!($i + 5));
                round!(c d e f g h a b, word!($i + 6));
                round!(b c d e f g h a, word!($i + 7));
                };
            }
            eight_rounds!(0);
            eight_rounds!(8);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sha,ssse3,sse4.1")]
fn compress_x86(state: &mut [u32; 8], blocks: &[[u8; 64]]) {
    use std::arch::x86_64::{
        _mm_add_epi32, _mm_alignr_epi8, _mm_blend_epi16, _mm_loadu_si128, _mm_set_epi64x,
        _mm_setzero_si128, _mm_sha256msg1_epu32, _mm_sha256msg2_epu32, _mm_sha256rnds2_epu32,
        _mm_shuffle_epi8, _mm_shuffle_epi32, _mm_storeu_si128,
    };

    let big_endian = _mm_set_epi64x(0x0c0d_0e0f_0809_0a0b, 0x0405_0607_0001_0203);
    let (low, high) = state.split_at_mut(4);
    // SAFETY: each half of the state is 16 bytes; the loads are unaligned.
    let (dcba, hgfe) = unsafe {
        (
            _mm_loadu_si128(low.as_ptr().cast()),
            _mm_loadu_si128(high.as_ptr().cast()),
        )
    };
    // The round instruction wants the state as ABEF and CDGH.
    let cdab = _mm_shuffle_epi32::<0xb1>(dcba);
    let efgh = _mm_shuffle_epi32::<0x1b>(hgfe);
    let mut abef = _mm_alignr_epi8::<8>(cdab, efgh);
    let mut cdgh = _mm_blend_epi16::<0xf0>(efgh, cdab);

    for block in blocks {
        let (abef_start, cdgh_start) = (abef, cdgh);
        let mut w = [_mm_setzero_si128(); 4];
        for (slot, chunk) in w.iter_mut().zip(block.as_chunks::<16>().0) {
            // SAFETY: `chunk` is 16 bytes; the load is unaligned.
            let words = unsafe { _mm_loadu_si128(chunk.as_ptr().cast()) };
            *slot = _mm_shuffle_epi8(words, big_endian);
        }
        for (group, k) in ROUND.as_chunks::<4>().0.iter().enumerate() {
            let [w0, w1, w2, w3] = w;
            // SAFETY: `k` is 16 bytes; the load is unaligned.
            let wk = _mm_add_epi32(w0, unsafe { _mm_loadu_si128(k.as_ptr().cast()) });
            cdgh = _mm_sha256rnds2_epu32(cdgh, abef, wk);
            abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32::<0x0e>(wk));
            let next = if group < 12 {
                let partial =
                    _mm_add_epi32(_mm_sha256msg1_epu32(w0, w1), _mm_alignr_epi8::<4>(w3, w2));
                _mm_sha256msg2_epu32(partial, w3)
            } else {
                w0
            };
            w = [w1, w2, w3, next];
        }
        abef = _mm_add_epi32(abef, abef_start);
        cdgh = _mm_add_epi32(cdgh, cdgh_start);
    }

    let feba = _mm_shuffle_epi32::<0x1b>(abef);
    let dchg = _mm_shuffle_epi32::<0xb1>(cdgh);
    // SAFETY: each half of the state is 16 bytes; the stores are unaligned.
    unsafe {
        _mm_storeu_si128(low.as_mut_ptr().cast(), _mm_blend_epi16::<0xf0>(feba, dchg));
        _mm_storeu_si128(high.as_mut_ptr().cast(), _mm_alignr_epi8::<8>(dchg, feba));
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
#[target_feature(enable = "neon,sha2")]
fn compress_arm(state: &mut [u32; 8], blocks: &[[u8; 64]]) {
    use std::arch::aarch64::{
        vaddq_u32, vdupq_n_u32, vld1q_u8, vld1q_u32, vreinterpretq_u32_u8, vrev32q_u8,
        vsha256h2q_u32, vsha256hq_u32, vsha256su0q_u32, vsha256su1q_u32, vst1q_u32,
    };

    let (low, high) = state.split_at_mut(4);
    // SAFETY: each half of the state is four words.
    let (mut abcd, mut efgh) = unsafe { (vld1q_u32(low.as_ptr()), vld1q_u32(high.as_ptr())) };
    for block in blocks {
        let (abcd_start, efgh_start) = (abcd, efgh);
        let mut w = [vdupq_n_u32(0); 4];
        for (slot, chunk) in w.iter_mut().zip(block.as_chunks::<16>().0) {
            // SAFETY: `chunk` is 16 bytes.
            let bytes = unsafe { vld1q_u8(chunk.as_ptr()) };
            *slot = vreinterpretq_u32_u8(vrev32q_u8(bytes));
        }
        for (group, k) in ROUND.as_chunks::<4>().0.iter().enumerate() {
            let [w0, w1, w2, w3] = w;
            // SAFETY: `k` is four words.
            let wk = vaddq_u32(w0, unsafe { vld1q_u32(k.as_ptr()) });
            let previous = abcd;
            abcd = vsha256hq_u32(abcd, efgh, wk);
            efgh = vsha256h2q_u32(efgh, previous, wk);
            let next = if group < 12 {
                vsha256su1q_u32(vsha256su0q_u32(w0, w1), w2, w3)
            } else {
                w0
            };
            w = [w1, w2, w3, next];
        }
        abcd = vaddq_u32(abcd, abcd_start);
        efgh = vaddq_u32(efgh, efgh_start);
    }
    // SAFETY: each half of the state is four words.
    unsafe {
        vst1q_u32(low.as_mut_ptr(), abcd);
        vst1q_u32(high.as_mut_ptr(), efgh);
    }
}

#[cfg(test)]
mod tests {
    use super::{INITIAL, compress, compress_portable};

    #[test]
    fn every_route_matches_the_portable_one() {
        let mut blocks = [[0_u8; 64]; 5];
        for (i, byte) in blocks.as_flattened_mut().iter_mut().enumerate() {
            *byte = (i * 167 + (i >> 5)) as u8;
        }
        for count in 0..=blocks.len() {
            let (mut hardware, mut portable) = (INITIAL, INITIAL);
            compress(&mut hardware, &blocks[..count]);
            compress_portable(&mut portable, &blocks[..count]);
            assert_eq!(hardware, portable, "{count} blocks");

            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("bmi1") && is_x86_feature_detected!("bmi2") {
                let mut bmi = INITIAL;
                // SAFETY: the CPU features were just checked.
                unsafe { super::compress_bmi(&mut bmi, &blocks[..count]) };
                assert_eq!(bmi, portable, "{count} blocks");
            }
        }
    }
}
