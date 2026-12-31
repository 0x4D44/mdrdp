//! Runs our replacement crates against the third-party crates they replaced, over seeded random
//! input, and times both. Exits non-zero at the first difference.
//!
//!     cargo run --release --manifest-path tools/dep-oracles/Cargo.toml

mod fonts;

use std::hint::black_box;
use std::time::Instant;

use hmac::Mac as _;
use mdhash::Digest as _;
use rc4::{KeyInit as _, StreamCipher as _};

struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn hashes(noise: &mut Noise) {
    for _ in 0..20_000 {
        let len = noise.below(400);
        let data = noise.bytes(len);
        let key_len = 1 + noise.below(100);
        let key = noise.bytes(key_len);
        let (a, b) = data.split_at(noise.below(len + 1));

        assert_eq!(
            mdhash::Sha1::digest(&data)[..],
            <sha1::Sha1 as sha1::Digest>::digest(&data)[..]
        );
        assert_eq!(
            mdhash::Sha256::digest(&data)[..],
            <sha2::Sha256 as sha2::Digest>::digest(&data)[..]
        );
        assert_eq!(
            mdcrypt::md4(&data)[..],
            <md4::Md4 as md4::Digest>::digest(&data)[..]
        );
        assert_eq!(
            mdcrypt::md5(&[a, b])[..],
            <md5::Md5 as md5::Digest>::digest(&data)[..]
        );

        let mut theirs = <hmac::Hmac<md5::Md5> as hmac::Mac>::new_from_slice(&key).unwrap();
        theirs.update(&data);
        assert_eq!(
            mdcrypt::hmac_md5(&key, &[a, b])[..],
            theirs.finalize().into_bytes()[..]
        );

        let key: [u8; 16] = noise.bytes(16).try_into().unwrap();
        let (mut ours, mut theirs) = (data.clone(), data.clone());
        mdcrypt::Rc4::new(&key).apply(&mut ours);
        rc4::Rc4::<rc4::consts::U16>::new(&key.into()).apply_keystream(&mut theirs);
        assert_eq!(ours, theirs);
    }
}

type Image = (u32, u32, u8, u8, Vec<u8>);

/// As `clipboard.rs` decodes: expanded, 8 bits, with a limit.
fn ours(file: &[u8]) -> Option<Image> {
    use mdcodec::png::{Decoder, Limits, Transformations};
    let mut decoder = Decoder::new_with_limits(file, Limits { bytes: 1 << 26 });
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let size = reader.output_buffer_size();
    if size > 1 << 26 {
        return None;
    }
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).ok()?;
    Some((
        info.width,
        info.height,
        info.color_type as u8,
        info.bit_depth as u8,
        pixels,
    ))
}

fn theirs(file: &[u8]) -> Option<Image> {
    use png::{Decoder, Limits, Transformations};
    let mut decoder =
        Decoder::new_with_limits(std::io::Cursor::new(file), Limits { bytes: 1 << 26 });
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let size = reader
        .output_buffer_size()
        .filter(|&size| size <= 1 << 26)?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).ok()?;
    Some((
        info.width,
        info.height,
        info.color_type as u8,
        info.bit_depth as u8,
        pixels,
    ))
}

fn encode(
    noise: &mut Noise,
    width: u32,
    height: u32,
    color: png::ColorType,
    depth: png::BitDepth,
) -> Vec<u8> {
    let row = (width as usize * color.samples() * depth as usize).div_ceil(8);
    // Rows that repeat, so that filters and matches are used.
    let base = noise.bytes(row);
    let pixels: Vec<u8> = (0..height)
        .flat_map(|y| {
            base.iter()
                .map(move |b| b.wrapping_add((y / 3) as u8))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    if color == png::ColorType::Indexed {
        encoder.set_palette(noise.bytes(768));
        encoder.set_trns(noise.bytes(100));
    }
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file
}

fn pngs(noise: &mut Noise) {
    use png::{BitDepth as D, ColorType as C};
    let kinds = [
        (C::Rgba, D::Eight),
        (C::Rgb, D::Eight),
        (C::Grayscale, D::Eight),
        (C::GrayscaleAlpha, D::Eight),
        (C::Rgba, D::Sixteen),
        (C::Rgb, D::Sixteen),
        (C::Grayscale, D::One),
        (C::Grayscale, D::Four),
        (C::Indexed, D::Eight),
        (C::Indexed, D::Two),
    ];
    let (mut good, mut both_refuse, mut only_ours, mut only_theirs) = (0, 0, 0, 0);
    for round in 0..4_000 {
        let (color, depth) = kinds[round % kinds.len()];
        let (width, height) = (1 + noise.below(70) as u32, 1 + noise.below(40) as u32);
        let file = encode(noise, width, height, color, depth);
        let expected = theirs(&file);
        assert!(expected.is_some());
        assert!(
            ours(&file) == expected,
            "{color:?} {depth:?} {width}x{height}"
        );
        good += 1;

        // Damage it. Where both still accept the file the pixels must agree.
        let mut bad = file.clone();
        for _ in 0..=noise.below(3) {
            let at = noise.below(bad.len());
            bad[at] ^= 1 << noise.below(8);
        }
        bad.truncate(bad.len() - noise.below(4) * noise.below(20));
        match (ours(&bad), theirs(&bad)) {
            (Some(a), Some(b)) => assert!(a == b, "damaged {color:?} {depth:?}"),
            (None, None) => both_refuse += 1,
            (Some(_), None) => only_ours += 1,
            (None, Some(_)) => only_theirs += 1,
        }
    }
    assert_eq!(only_ours, 0, "we accepted a damaged file they refuse");
    // We insist that the image data reaches its checksum, so we may refuse a little more.
    assert!(only_theirs <= 20 && both_refuse > 3000);
    println!(
        "png: {good} good files agree; damaged: both refuse {both_refuse}, only ours accepts {only_ours}, only theirs accepts {only_theirs}"
    );
}

/// Median of 30 runs, in milliseconds.
fn time(mut run: impl FnMut()) -> f64 {
    let mut runs: Vec<f64> = (0..30)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[15]
}

fn main() {
    let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
    hashes(&mut noise);
    println!("sha1, sha256, md4, md5, hmac-md5, rc4: 20000 random messages agree");
    pngs(&mut noise);
    fonts::fonts(&mut noise);

    let data = noise.bytes(16 << 20);
    let shot = encode(
        &mut noise,
        1920,
        1080,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
    );
    for (name, a, b) in [
        (
            "sha256 of 16 MiB",
            time(|| _ = black_box(mdhash::Sha256::digest(&data))),
            time(|| _ = black_box(<sha2::Sha256 as sha2::Digest>::digest(&data))),
        ),
        (
            "decode a 1920x1080 RGBA PNG",
            time(|| _ = black_box(ours(&shot))),
            time(|| _ = black_box(theirs(&shot))),
        ),
    ] {
        println!("{name}: ours {a:.2} ms, theirs {b:.2} ms (median of 30)");
    }
}
