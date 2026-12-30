//! PNG encoding. The output depends only on the image and the settings.

use std::io::{self, Write};

use super::{BitDepth, ColorType, EncodingError, FilterType, SIGNATURE, filter};
use crate::checksum::Crc32;
use crate::flate;

const MAX_CHUNK: usize = (1 << 31) - 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compression {
    Default,
    /// Several times faster than `Default`, for larger files. As in png 0.17
    /// this, not `Default`, is what an encoder starts with.
    #[default]
    Fast,
    Best,
}

pub struct Encoder<W: Write> {
    inner: W,
    width: u32,
    height: u32,
    color_type: ColorType,
    bit_depth: BitDepth,
    palette: Option<Vec<u8>>,
    compression: Compression,
    filter: FilterType,
}

impl<W: Write> Encoder<W> {
    /// An eight-bit greyscale image until told otherwise.
    pub fn new(inner: W, width: u32, height: u32) -> Self {
        Self {
            inner,
            width,
            height,
            color_type: ColorType::Grayscale,
            bit_depth: BitDepth::Eight,
            palette: None,
            compression: Compression::default(),
            filter: FilterType::Sub,
        }
    }

    pub fn set_color(&mut self, color_type: ColorType) {
        self.color_type = color_type;
    }

    pub fn set_depth(&mut self, bit_depth: BitDepth) {
        self.bit_depth = bit_depth;
    }

    /// The palette as RGB triples.
    pub fn set_palette<P: Into<Vec<u8>>>(&mut self, palette: P) {
        self.palette = Some(palette.into());
    }

    pub fn set_compression(&mut self, compression: Compression) {
        self.compression = compression;
    }

    /// The filter every row uses.
    pub fn set_filter(&mut self, filter: FilterType) {
        self.filter = filter;
    }

    pub fn write_header(mut self) -> Result<Writer<W>, EncodingError> {
        if [self.width, self.height]
            .iter()
            .any(|&side| side == 0 || side as usize > MAX_CHUNK)
        {
            return Err(EncodingError::Format("invalid image dimensions".into()));
        }
        if !self.color_type.allows(self.bit_depth) {
            return Err(EncodingError::Format(
                "invalid colour type and bit depth combination".into(),
            ));
        }
        match &self.palette {
            Some(palette) if !matches!(palette.len(), 3..=768) || palette.len() % 3 != 0 => {
                return Err(EncodingError::Format(
                    "the palette must hold 1 to 256 RGB triples".into(),
                ));
            }
            None if self.color_type == ColorType::Indexed => {
                return Err(EncodingError::Format(
                    "an indexed image needs a palette".into(),
                ));
            }
            _ => {}
        }
        let mut header = [0u8; 13];
        header[..4].copy_from_slice(&self.width.to_be_bytes());
        header[4..8].copy_from_slice(&self.height.to_be_bytes());
        header[8] = self.bit_depth as u8;
        header[9] = self.color_type as u8;
        self.inner.write_all(&SIGNATURE)?;
        write_chunk(&mut self.inner, *b"IHDR", &header)?;
        // PLTE is not allowed beside a greyscale image.
        if let (Some(palette), false) = (
            &self.palette,
            matches!(
                self.color_type,
                ColorType::Grayscale | ColorType::GrayscaleAlpha
            ),
        ) {
            write_chunk(&mut self.inner, *b"PLTE", palette)?;
        }
        Ok(Writer {
            settings: self,
            image_written: false,
            ended: false,
        })
    }
}

/// An open image. Dropping it ends the file and ignores write errors;
/// [`Writer::finish`] reports them.
pub struct Writer<W: Write> {
    settings: Encoder<W>,
    image_written: bool,
    ended: bool,
}

impl<W: Write> Writer<W> {
    /// Writes the whole image: packed rows, top first.
    pub fn write_image_data(&mut self, data: &[u8]) -> Result<(), EncodingError> {
        let image = &mut self.settings;
        if self.image_written {
            return Err(EncodingError::Parameter(
                "the image is already written".into(),
            ));
        }
        let expected = image
            .color_type
            .row_bytes(image.bit_depth, image.width)
            .and_then(|row| Some((row, row.checked_mul(image.height as usize)?)));
        let row_bytes = match expected {
            Some((row_bytes, size)) if size == data.len() => row_bytes,
            _ => {
                return Err(EncodingError::Parameter(
                    format!(
                        "{} bytes of image data do not fill {}x{}",
                        data.len(),
                        image.width,
                        image.height
                    )
                    .into(),
                ));
            }
        };

        let mut encoder = flate::Encoder::zlib(match image.compression {
            Compression::Default => flate::Compression::default(),
            Compression::Fast => flate::Compression::fast(),
            Compression::Best => flate::Compression::best(),
        });
        let pixel = (image.color_type.samples() * image.bit_depth as usize).div_ceil(8);
        let blank = vec![0u8; row_bytes];
        let mut filtered = vec![image.filter as u8; row_bytes + 1];
        let mut above = &blank[..];
        for row in data.chunks_exact(row_bytes) {
            filter::filter(image.filter, pixel, above, row, &mut filtered[1..]);
            encoder.write(&filtered);
            above = row;
        }
        encoder.finish();
        self.image_written = true;
        for chunk in encoder.output().chunks(MAX_CHUNK) {
            write_chunk(&mut image.inner, *b"IDAT", chunk)?;
        }
        Ok(())
    }

    /// Ends the file and flushes the writer.
    pub fn finish(mut self) -> Result<(), EncodingError> {
        self.end()?;
        if !self.image_written {
            return Err(EncodingError::Parameter("no image was written".into()));
        }
        self.settings.inner.flush()?;
        Ok(())
    }

    fn end(&mut self) -> io::Result<()> {
        if self.ended {
            return Ok(());
        }
        self.ended = true;
        write_chunk(&mut self.settings.inner, *b"IEND", &[])
    }
}

impl<W: Write> Drop for Writer<W> {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

fn write_chunk(inner: &mut impl Write, kind: [u8; 4], data: &[u8]) -> io::Result<()> {
    let mut crc = Crc32::new();
    crc.update(&kind);
    crc.update(data);
    inner.write_all(&(data.len() as u32).to_be_bytes())?;
    inner.write_all(&kind)?;
    inner.write_all(data)?;
    inner.write_all(&crc.finish().to_be_bytes())
}
