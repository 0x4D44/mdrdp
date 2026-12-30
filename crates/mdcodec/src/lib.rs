//! Deflate, zlib, gzip and PNG with no dependencies.
//!
//! Every decoder treats its input as hostile: malformed data is an error,
//! memory grows with the input or with an explicit output limit and never with
//! a length field alone, and nothing recurses.
//!
//! Copied from `crates/mdcodec` of the private `0x4D44/mddosem` repository at `f345f7b6f` (same author; public here by
//! Arthur's decision of 2026-12-30). Left out: base64, LZ4 and WAV.

#![forbid(unsafe_code)]

mod checksum;
mod deflate;
pub mod flate;
mod inflate;
pub mod png;
