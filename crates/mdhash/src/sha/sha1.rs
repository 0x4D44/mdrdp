//! SHA-1's compression function (FIPS 180-4 section 6.1.2).
//!
//! The `AArch64` route comes from the first-party `hash.rs` of `mdsony-psp`, reworked to
//! take many blocks.

pub const INITIAL: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];

#[inline]
pub fn compress(state: &mut [u32; 5], blocks: &[[u8; 64]]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sha")
        && std::arch::is_x86_feature_detected!("ssse3")
        && std::arch::is_x86_feature_detected!("sse4.1")
    {
        // SAFETY: the CPU features were just checked.
        unsafe { compress_x86(state, blocks) };
        return;
    }
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    if std::arch::is_aarch64_feature_detected!("sha2") {
        // SAFETY: the CPU feature was just checked; `sha2` covers the SHA-1 instructions too.
        unsafe { compress_arm(state, blocks) };
        return;
    }
    compress_portable(state, blocks);
}

fn compress_portable(state: &mut [u32; 5], blocks: &[[u8; 64]]) {
    // Renaming the variables instead of moving them saves four copies a round.
    macro_rules! round {
        ($a:ident $b:ident $c:ident $d:ident $e:ident, $mix:expr, $wk:expr) => {
            $e = $e
                .wrapping_add($a.rotate_left(5))
                .wrapping_add($mix($b, $c, $d))
                .wrapping_add($wk);
            $b = $b.rotate_left(30);
        };
    }
    let choose = |b: u32, c: u32, d: u32| d ^ (b & (c ^ d));
    let parity = |b: u32, c: u32, d: u32| b ^ c ^ d;
    let majority = |b: u32, c: u32, d: u32| (b & c) | (d & (b | c));

    for block in blocks {
        let mut w = [0_u32; 80];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        macro_rules! twenty_rounds {
            ($words:expr, $k:literal, $mix:expr) => {
                for w in $words.as_chunks::<5>().0 {
                    round!(a b c d e, $mix, w[0].wrapping_add($k));
                    round!(e a b c d, $mix, w[1].wrapping_add($k));
                    round!(d e a b c, $mix, w[2].wrapping_add($k));
                    round!(c d e a b, $mix, w[3].wrapping_add($k));
                    round!(b c d e a, $mix, w[4].wrapping_add($k));
                }
            };
        }
        twenty_rounds!(w[..20], 0x5a827999_u32, choose);
        twenty_rounds!(w[20..40], 0x6ed9eba1_u32, parity);
        twenty_rounds!(w[40..60], 0x8f1bbcdc_u32, majority);
        twenty_rounds!(w[60..], 0xca62c1d6_u32, parity);
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(value);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sha,ssse3,sse4.1")]
fn compress_x86(state: &mut [u32; 5], blocks: &[[u8; 64]]) {
    use std::arch::x86_64::{
        _mm_add_epi32, _mm_extract_epi32, _mm_loadu_si128, _mm_set_epi32, _mm_set_epi64x,
        _mm_setzero_si128, _mm_sha1msg1_epu32, _mm_sha1msg2_epu32, _mm_sha1nexte_epu32,
        _mm_sha1rnds4_epu32, _mm_shuffle_epi8, _mm_shuffle_epi32, _mm_storeu_si128, _mm_xor_si128,
    };

    // The instructions keep the earliest word in the top lane.
    let reverse = _mm_set_epi64x(0x0001_0203_0405_0607, 0x0809_0a0b_0c0d_0e0f);
    // SAFETY: the state is 20 bytes; the load is unaligned.
    let dcba = unsafe { _mm_loadu_si128(state.as_ptr().cast()) };
    let mut abcd = _mm_shuffle_epi32::<0x1b>(dcba);
    let mut e = _mm_set_epi32(state[4].cast_signed(), 0, 0, 0);

    for block in blocks {
        let (abcd_start, e_start) = (abcd, e);
        let mut w = [_mm_setzero_si128(); 4];
        for (slot, chunk) in w.iter_mut().zip(block.as_chunks::<16>().0) {
            // SAFETY: `chunk` is 16 bytes; the load is unaligned.
            *slot = _mm_shuffle_epi8(unsafe { _mm_loadu_si128(chunk.as_ptr().cast()) }, reverse);
        }
        // Four rounds. Outside the first group, E is A from four rounds back, rotated.
        let mut previous = abcd;
        macro_rules! group {
            ($i:expr, $function:literal) => {{
                let [w0, w1, w2, w3] = w;
                let ew = if $i == 0 {
                    _mm_add_epi32(e, w0)
                } else {
                    _mm_sha1nexte_epu32(previous, w0)
                };
                previous = abcd;
                abcd = _mm_sha1rnds4_epu32::<$function>(abcd, ew);
                let mixed = _mm_xor_si128(_mm_sha1msg1_epu32(w0, w1), w2);
                w = [w1, w2, w3, _mm_sha1msg2_epu32(mixed, w3)];
            }};
        }
        for i in 0..5 {
            group!(i, 0);
        }
        for _ in 0..5 {
            group!(1, 1);
        }
        for _ in 0..5 {
            group!(1, 2);
        }
        for _ in 0..5 {
            group!(1, 3);
        }
        e = _mm_sha1nexte_epu32(previous, e_start);
        abcd = _mm_add_epi32(abcd, abcd_start);
    }

    // SAFETY: the state is 20 bytes; the store is unaligned.
    unsafe { _mm_storeu_si128(state.as_mut_ptr().cast(), _mm_shuffle_epi32::<0x1b>(abcd)) };
    state[4] = _mm_extract_epi32::<3>(e).cast_unsigned();
}

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
#[target_feature(enable = "neon,sha2")]
fn compress_arm(state: &mut [u32; 5], blocks: &[[u8; 64]]) {
    use std::arch::aarch64::{
        vaddq_u32, vdupq_n_u32, vgetq_lane_u32, vld1q_u8, vld1q_u32, vreinterpretq_u32_u8,
        vrev32q_u8, vsha1cq_u32, vsha1h_u32, vsha1mq_u32, vsha1pq_u32, vsha1su0q_u32,
        vsha1su1q_u32, vst1q_u32,
    };

    // SAFETY: the state is at least four words.
    let mut abcd = unsafe { vld1q_u32(state.as_ptr()) };
    let mut e = state[4];
    for block in blocks {
        let (abcd_start, e_start) = (abcd, e);
        let mut w = [vdupq_n_u32(0); 4];
        for (slot, chunk) in w.iter_mut().zip(block.as_chunks::<16>().0) {
            // SAFETY: `chunk` is 16 bytes.
            let bytes = unsafe { vld1q_u8(chunk.as_ptr()) };
            *slot = vreinterpretq_u32_u8(vrev32q_u8(bytes));
        }
        for group in 0..20 {
            let [w0, w1, w2, w3] = w;
            let next_e = vsha1h_u32(vgetq_lane_u32::<0>(abcd));
            abcd = match group / 5 {
                0 => vsha1cq_u32(abcd, e, vaddq_u32(w0, vdupq_n_u32(0x5a827999))),
                1 => vsha1pq_u32(abcd, e, vaddq_u32(w0, vdupq_n_u32(0x6ed9eba1))),
                2 => vsha1mq_u32(abcd, e, vaddq_u32(w0, vdupq_n_u32(0x8f1bbcdc))),
                _ => vsha1pq_u32(abcd, e, vaddq_u32(w0, vdupq_n_u32(0xca62c1d6))),
            };
            e = next_e;
            w = [w1, w2, w3, vsha1su1q_u32(vsha1su0q_u32(w0, w1, w2), w3)];
        }
        abcd = vaddq_u32(abcd, abcd_start);
        e = e.wrapping_add(e_start);
    }
    // SAFETY: the state is at least four words.
    unsafe { vst1q_u32(state.as_mut_ptr(), abcd) };
    state[4] = e;
}

#[cfg(test)]
mod tests {
    use super::{INITIAL, compress, compress_portable};

    #[test]
    fn the_hardware_route_matches_the_portable_one() {
        let mut blocks = [[0_u8; 64]; 5];
        for (i, byte) in blocks.as_flattened_mut().iter_mut().enumerate() {
            *byte = (i * 167 + (i >> 5)) as u8;
        }
        for count in 0..=blocks.len() {
            let (mut hardware, mut portable) = (INITIAL, INITIAL);
            compress(&mut hardware, &blocks[..count]);
            compress_portable(&mut portable, &blocks[..count]);
            assert_eq!(hardware, portable, "{count} blocks");
        }
    }
}
