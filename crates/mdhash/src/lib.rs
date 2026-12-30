//! SHA-1 and SHA-256, with no third-party code to build.
//!
//! Hardware paths are chosen at run time and give the same results as the portable one.
//! This is not meant to protect secrets: nothing is keyed or wiped, and comparisons are not
//! constant-time.
//!
//! Copied from `crates/mdhash` of the private `0x4D44/mddosem` repository at `f345f7b6f` (same author; public here by
//! Arthur's decision of 2026-12-30). Left out: SHA-512, BLAKE3, CRC-32 and the Fx hash.

// The algorithms are defined on wrapping 32-bit words, and the SIMD kernels only work when
// inlined into a function that has the CPU features.
#![allow(clippy::inline_always)]

mod sha;

pub use sha::{Digest, DigestBytes, Output, Sha1, Sha256};
