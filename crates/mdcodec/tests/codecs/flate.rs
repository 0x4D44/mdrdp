use std::io::{ErrorKind, Read, Write};

use mdcodec::flate::{self, Compression, read, write};

use crate::{Noise, Trickle, unhex, vectors};

type OneShot = fn(&[u8], usize) -> std::io::Result<Vec<u8>>;

fn read_all(mut reader: impl Read) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    reader.read_to_end(&mut out).map(|_| out)
}

fn stream(format: &str, data: &[u8]) -> std::io::Result<Vec<u8>> {
    match format {
        "raw" => read_all(read::DeflateDecoder::new(Trickle(data))),
        "zlib" => read_all(read::ZlibDecoder::new(Trickle(data))),
        _ => read_all(read::GzDecoder::new(Trickle(data))),
    }
}

fn one_shot(format: &str) -> OneShot {
    match format {
        "raw" => flate::inflate,
        "zlib" => flate::inflate_zlib,
        _ => flate::inflate_gzip,
    }
}

#[test]
fn reads_flate2_streams_and_refuses_every_truncation() {
    let mut cases = 0;
    for case in vectors(include_str!("vectors/flate.txt")) {
        let [format, level, len, packed] = case[..] else {
            panic!("bad vector {case:?}");
        };
        let len: usize = len.parse().unwrap();
        let expected: Vec<u8> = (0..len).map(|i| ((i / 7 * 31) ^ (i % 5)) as u8).collect();
        let packed = unhex(packed);
        let decode = one_shot(format);
        assert_eq!(decode(&packed, len).unwrap(), expected, "{format} {level}");
        assert_eq!(stream(format, &packed).unwrap(), expected);
        if len > 0 {
            assert!(decode(&packed, len - 1).is_err(), "the limit holds");
        }
        for end in 0..packed.len() {
            assert_eq!(
                decode(&packed[..end], len).unwrap_err().kind(),
                ErrorKind::UnexpectedEof
            );
            assert!(stream(format, &packed[..end]).is_err());
        }
        cases += 1;
    }
    assert_eq!(cases, 48);
}

#[test]
fn every_level_round_trips_whatever_the_write_sizes() {
    let mut noise = Noise(99);
    let mut inputs = vec![vec![], vec![5], vec![0; 700_000], noise.bytes(150_000)];
    for len in [3, 258, 5_000, 65_536, 420_000] {
        inputs.push(noise.mixed(len));
    }
    for data in &inputs {
        for level in [0, 1, 2, 3, 5, 6, 9] {
            let level = Compression::new(level);
            let whole = flate::deflate_gzip(data, level);
            assert_eq!(flate::inflate_gzip(&whole, data.len()).unwrap(), *data);
            let mut encoder = write::GzEncoder::new(Vec::new(), level);
            let mut rest = &data[..];
            while !rest.is_empty() {
                let (now, later) = rest.split_at((1 + noise.below(90_000)).min(rest.len()));
                encoder.write_all(now).unwrap();
                rest = later;
            }
            assert_eq!(encoder.finish().unwrap(), whole);
        }
    }
    let zeros = flate::deflate(&inputs[2], Compression::best());
    assert!(zeros.len() < 1_000, "{}", zeros.len());
}

#[test]
fn flushed_data_is_readable_before_the_stream_ends() {
    let mut out = Vec::new();
    {
        let mut encoder = write::DeflateEncoder::new(&mut out, Compression::default());
        encoder.write_all(b"first half, ").unwrap();
        encoder.flush().unwrap();
        encoder.write_all(b"second half").unwrap();
        // Dropped without `finish`, which must still end the stream.
    }
    assert_eq!(
        flate::inflate(&out, 100).unwrap(),
        b"first half, second half"
    );
    let cut = out.windows(4).position(|w| w == [0, 0, 255, 255]).unwrap() + 4;
    let mut decoder = read::DeflateDecoder::new(&out[..cut]);
    let mut half = [0u8; 12];
    decoder.read_exact(&mut half).unwrap();
    assert_eq!(&half, b"first half, ");
    for _ in 0..2 {
        assert!(decoder.read(&mut half).is_err(), "never a clean end");
    }
}

#[test]
fn a_failed_write_is_not_forgotten() {
    /// Refuses the first write, then accepts everything.
    struct Hiccup(bool, Vec<u8>);
    impl Write for Hiccup {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if std::mem::replace(&mut self.0, true) {
                self.1.write(data)
            } else {
                Err(ErrorKind::StorageFull.into())
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut encoder = write::GzEncoder::new(Hiccup(false, Vec::new()), Compression::fast());
    let error = encoder.write_all(b"lost").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::StorageFull);
    assert!(encoder.write_all(b"kept").is_err());
    assert!(encoder.flush().is_err());
    assert!(encoder.finish().is_err(), "a stream with a hole");
}

#[test]
fn trailing_bytes_are_left_alone() {
    let mut packed = flate::deflate_gzip(b"member", Compression::default());
    packed.extend_from_slice(b"directory entry");
    assert_eq!(flate::inflate_gzip(&packed, 6).unwrap(), b"member");
    assert_eq!(stream("gzip", &packed).unwrap(), b"member");
}

#[test]
fn a_bomb_stops_at_the_limit() {
    let bomb = flate::deflate_zlib(&vec![0; 8 << 20], Compression::best());
    assert!(bomb.len() < 9_000);
    let error = flate::inflate_zlib(&bomb, 1 << 20).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    let taken = read_all(read::ZlibDecoder::new(&bomb[..]).take(1 << 20)).unwrap();
    assert_eq!(taken.len(), 1 << 20);
}

#[test]
fn malformed_blocks_are_errors() {
    for (what, data) in [
        ("block type 3", &[0x07u8][..]),
        ("stored length check", &[0x01, 5, 0, 5, 0, 1, 2, 3, 4, 5]),
        // Fixed codes: a match with nothing before it.
        ("distance before the start", &[0x03, 0x02, 0x00, 0x00]),
        // Dynamic header with 32 distance codes.
        ("too many distances", &[0x05, 0x1f, 0, 0, 0, 0, 0, 0]),
        // All code-length codes absent.
        ("no code lengths", &[0x05, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ] {
        let error = flate::inflate(data, 1000).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData, "{what}");
    }
    for header in [
        &[0x79u8, 0x9c][..],
        &[0x78, 0x9d],
        &[0x78, 0xbb],
        &[0x88, 0x1c],
    ] {
        let mut data = header.to_vec();
        data.extend_from_slice(&[3, 0, 0, 0, 0, 1]);
        assert!(flate::inflate_zlib(&data, 10).is_err(), "{header:02x?}");
    }
}

#[test]
fn damaged_streams_return() {
    let mut noise = Noise(7);
    for _ in 0..30 {
        let data = noise.mixed(3000);
        let packed = flate::deflate_zlib(&data, Compression::default());
        for _ in 0..100 {
            let mut bad = packed.clone();
            let at = noise.below(bad.len());
            bad[at] ^= 1 << noise.below(8);
            if let Ok(out) = flate::inflate_zlib(&bad, 10_000) {
                assert_eq!(out, data, "the checksum let damage through");
            }
            let _ = flate::inflate(&bad[2..], 10_000);
            assert_eq!(
                stream("zlib", &bad).ok(),
                flate::inflate_zlib(&bad, usize::MAX >> 1).ok()
            );
        }
    }
    for _ in 0..20_000 {
        let len = noise.below(60);
        let _ = flate::inflate(&noise.bytes(len), 100_000);
    }
}
