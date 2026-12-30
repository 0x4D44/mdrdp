use mdcodec::png::{
    BitDepth, ColorType, Compression, Decoder, DecodingError, Encoder, FilterType, Limits,
    OutputInfo, Transformations,
};

use crate::{Noise, Trickle, fnv, unhex, vectors};

fn decode(
    file: &[u8],
    transformations: Transformations,
) -> Result<(OutputInfo, Vec<u8>), DecodingError> {
    let mut decoder = Decoder::new(file);
    decoder.set_transformations(transformations);
    let mut reader = decoder.read_info()?;
    let mut buffer = vec![0xa5; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer)?;
    assert_eq!(info.buffer_size(), buffer.len());
    Ok((info, buffer))
}

#[test]
fn every_colour_type_depth_and_interlacing_decodes_as_png_0_17_did() {
    let both = Transformations::EXPAND | Transformations::STRIP_16;
    let mut cases = 0;
    for case in vectors(include_str!("vectors/png.txt")) {
        let file = unhex(case[1]);
        for (transformations, hash) in [
            Transformations::IDENTITY,
            Transformations::EXPAND,
            Transformations::STRIP_16,
            both,
        ]
        .into_iter()
        .zip(&case[2..])
        {
            let (info, pixels) = decode(&file, transformations).unwrap();
            let mut tagged = vec![info.color_type as u8, info.bit_depth as u8];
            tagged.extend(pixels);
            assert_eq!(
                format!("{:016x}", fnv(&tagged)),
                *hash,
                "{} {transformations:?}",
                case[0]
            );
            cases += 1;
        }
    }
    assert_eq!(cases, 416);
}

fn encode(
    color: ColorType,
    (width, height): (u32, u32),
    data: &[u8],
    configure: impl Fn(&mut Encoder<&mut Vec<u8>>),
) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = Encoder::new(&mut file, width, height);
    encoder.set_color(color);
    encoder.set_depth(BitDepth::Eight);
    configure(&mut encoder);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(data).unwrap();
    writer.finish().unwrap();
    file
}

#[test]
fn encoded_images_round_trip() {
    let mut noise = Noise(3);
    for color in [
        ColorType::Grayscale,
        ColorType::GrayscaleAlpha,
        ColorType::Rgb,
        ColorType::Rgba,
        ColorType::Indexed,
    ] {
        for compression in [Compression::Fast, Compression::Default, Compression::Best] {
            for filter in [
                FilterType::NoFilter,
                FilterType::Sub,
                FilterType::Up,
                FilterType::Avg,
                FilterType::Paeth,
            ] {
                let size = (1 + noise.below(50) as u32, 1 + noise.below(40) as u32);
                let data = noise.mixed((size.0 * size.1) as usize * color.samples());
                let file = encode(color, size, &data, |encoder| {
                    encoder.set_compression(compression);
                    encoder.set_filter(filter);
                    encoder.set_palette(vec![9; 768]);
                });
                let (info, pixels) = decode(&file, Transformations::IDENTITY).unwrap();
                assert_eq!((info.width, info.height), size);
                assert_eq!((info.color_type, info.bit_depth), (color, BitDepth::Eight));
                assert_eq!(pixels, data);
            }
        }
    }
}

#[test]
fn packed_depths_encode_too() {
    let mut file = Vec::new();
    let mut encoder = Encoder::new(&mut file, 5, 2);
    encoder.set_depth(BitDepth::One);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&[0b1010_1000, 0b0101_0000])
        .unwrap();
    // Dropped without `finish`, which must still end the file.
    drop(writer);
    assert!(file.ends_with(b"IEND\xae\x42\x60\x82"));
    let (_, pixels) = decode(&file, Transformations::EXPAND).unwrap();
    assert_eq!(pixels, [255, 0, 255, 0, 255, 0, 255, 0, 255, 0]);
}

/// Pins the encoder's bytes. A deliberate encoder change updates the hash.
#[test]
fn encoder_output_is_deterministic() {
    let data: Vec<u8> = (0..64 * 48 * 3).map(|i| (i / 40 * 3) as u8).collect();
    let file = encode(ColorType::Rgb, (64, 48), &data, |_| {});
    assert_eq!(file, encode(ColorType::Rgb, (64, 48), &data, |_| {}));
    assert_eq!(
        format!("{} {:016x}", file.len(), fnv(&file)),
        "571 6602afb9dcc2e7b3"
    );
}

#[test]
fn encoder_misuse_is_an_error() {
    let mut out = Vec::new();
    assert!(Encoder::new(&mut out, 0, 4).write_header().is_err());
    let mut indexed = Encoder::new(&mut out, 1, 1);
    indexed.set_color(ColorType::Indexed);
    assert!(indexed.write_header().is_err(), "no palette");
    let mut packed = Encoder::new(&mut out, 1, 1);
    packed.set_color(ColorType::Rgb);
    packed.set_depth(BitDepth::Four);
    assert!(packed.write_header().is_err());
    let mut writer = Encoder::new(&mut out, 2, 2).write_header().unwrap();
    assert!(writer.write_image_data(&[0; 3]).is_err());
    writer.write_image_data(&[0; 4]).unwrap();
    assert!(writer.write_image_data(&[0; 4]).is_err(), "second image");
    writer.finish().unwrap();
    let unwritten = Encoder::new(Vec::new(), 2, 2).write_header().unwrap();
    assert!(unwritten.finish().is_err());
}

/// The size of a chunk's framing: length, type and CRC.
const FRAME: usize = 12;

#[test]
fn a_forged_size_is_refused_before_the_caller_allocates() {
    let mut file = encode(ColorType::Rgba, (2, 2), &[7; 16], |_| {});
    let ihdr = 8..8 + FRAME + 13;
    // A valid CRC for 0x7fffffff squared, so that only the limit can object.
    let forged = [&[0x7f, 0xff, 0xff, 0xff][..]; 2].concat();
    file[16..24].copy_from_slice(&forged);
    let crc = crc32(&file[ihdr.start + 4..ihdr.end - 4]);
    file[ihdr.end - 4..ihdr.end].copy_from_slice(&crc.to_be_bytes());
    assert!(matches!(
        Decoder::new(&file[..]).read_info(),
        Err(DecodingError::LimitsExceeded)
    ));

    let small = encode(ColorType::Rgba, (2, 2), &[7; 16], |_| {});
    let read = |bytes| Decoder::new_with_limits(&small[..], Limits { bytes }).read_info();
    assert!(read(16).is_ok());
    assert!(matches!(read(15), Err(DecodingError::LimitsExceeded)));
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[test]
fn reader_misuse_is_an_error() {
    let file = encode(ColorType::Rgb, (3, 2), &[1; 18], |_| {});
    let mut reader = Decoder::new(Trickle(&file)).read_info().unwrap();
    assert_eq!((reader.info().width, reader.info().height), (3, 2));
    assert!(matches!(
        reader.next_frame(&mut [0; 17]),
        Err(DecodingError::Parameter(_))
    ));
    let mut buffer = [0; 20];
    assert_eq!(reader.next_frame(&mut buffer).unwrap().line_size, 9);
    assert_eq!(buffer[17..], [1, 0, 0]);
    assert!(reader.next_frame(&mut buffer).is_err());
}

/// The file with its only IDAT chunk's data replaced.
fn with_image_data(file: &[u8], change: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
    let at = file.windows(4).position(|w| w == b"IDAT").unwrap();
    let len = u32::from_be_bytes(file[at - 4..at].try_into().unwrap()) as usize;
    let mut data = file[at + 4..at + 4 + len].to_vec();
    change(&mut data);
    let mut out = file[..at - 4].to_vec();
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut chunk = b"IDAT".to_vec();
    chunk.append(&mut data);
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&crc32(&chunk).to_be_bytes());
    out.extend_from_slice(&file[at + 8 + len..]);
    out
}

/// As in png 0.17: the zlib checksum's value is not looked at, but image data
/// that ends before it is truncated.
#[test]
fn image_data_must_reach_its_checksum() {
    let file = encode(ColorType::Rgb, (9, 4), &[77; 9 * 4 * 3], |_| {});
    for cut in 1..=4 {
        let bad = with_image_data(&file, |data| data.truncate(data.len() - cut));
        let error = decode(&bad, Transformations::IDENTITY).unwrap_err();
        assert!(matches!(error, DecodingError::Format(_)), "{error:?}");
    }
    for same in [
        with_image_data(&file, |data| *data.last_mut().unwrap() ^= 1),
        with_image_data(&file, |data| data.extend([1, 2, 3])),
    ] {
        assert_eq!(
            decode(&same, Transformations::IDENTITY).unwrap().1,
            [77; 9 * 4 * 3]
        );
    }
}

#[test]
fn damaged_files_return() {
    let mut noise = Noise(11);
    for case in vectors(include_str!("vectors/png.txt")) {
        let file = unhex(case[1]);
        let end_of_data = file.len() - FRAME;
        for end in 0..file.len() {
            let result = decode(&file[..end], Transformations::EXPAND);
            // The type of the next chunk is what ends the image data.
            assert_eq!(result.is_ok(), end >= end_of_data + 8, "{} {end}", case[0]);
        }
        for _ in 0..200 {
            let mut bad = file.clone();
            let at = 8 + noise.below(bad.len() - 8);
            bad[at] ^= 1 << noise.below(8);
            // Repair the chunk CRCs so the damage gets past them.
            let mut chunk = 8;
            while let Some(header) = bad.get(chunk..chunk + 4) {
                let len = u32::from_be_bytes(header.try_into().unwrap()) as usize;
                let Some(body) = bad.get(chunk + 4..chunk + 8 + len) else {
                    break;
                };
                let crc = crc32(body).to_be_bytes();
                let Some(slot) = bad.get_mut(chunk + 8 + len..chunk + FRAME + len) else {
                    break;
                };
                slot.copy_from_slice(&crc);
                chunk += FRAME + len;
            }
            let limits = Limits { bytes: 1 << 20 };
            let mut decoder = Decoder::new_with_limits(&bad[..], limits);
            decoder.set_transformations(Transformations::EXPAND);
            if let Ok(mut reader) = decoder.read_info() {
                let mut buffer = vec![0; reader.output_buffer_size()];
                let _ = reader.next_frame(&mut buffer);
            }
        }
    }
}
