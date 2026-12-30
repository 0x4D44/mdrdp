//! PNG decoding, one row at a time over a sliding inflate window.

use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::ops::BitOr;

use super::filter::{FilterType, unfilter};
use super::{BitDepth, ColorType, DecodingError, SIGNATURE};
use crate::checksum::Crc32;
use crate::flate::Window;
use crate::inflate;

/// What to do to samples on the way out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transformations(u8);

impl Transformations {
    pub const IDENTITY: Self = Self(0);
    /// Keep the high byte of 16-bit samples.
    pub const STRIP_16: Self = Self(1);
    /// Expand palettes to colours, packed greys to eight bits, and `tRNS` to
    /// an alpha channel.
    pub const EXPAND: Self = Self(2);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Transformations {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The largest decoded image accepted, in output bytes. Callers allocate that
/// much before any pixel is checked, so it stops a forged header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        // An 8192x8192 RGBA8 image.
        Self { bytes: 256 << 20 }
    }
}

/// The image as the file describes it.
#[derive(Clone, Debug)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub bit_depth: BitDepth,
    pub color_type: ColorType,
    pub interlaced: bool,
    /// RGB triples.
    pub palette: Option<Vec<u8>>,
    /// The `tRNS` chunk: palette alphas, or the big-endian transparent colour.
    pub trns: Option<Vec<u8>>,
}

/// The image as [`Reader::next_frame`] delivers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputInfo {
    pub width: u32,
    pub height: u32,
    pub color_type: ColorType,
    pub bit_depth: BitDepth,
    /// Bytes per row.
    pub line_size: usize,
}

impl OutputInfo {
    pub fn buffer_size(&self) -> usize {
        self.line_size * self.height as usize
    }
}

pub struct Decoder<R: Read> {
    source: R,
    transformations: Transformations,
    limits: Limits,
}

impl<R: Read> Decoder<R> {
    pub fn new(source: R) -> Self {
        Self::new_with_limits(source, Limits::default())
    }

    pub fn new_with_limits(source: R, limits: Limits) -> Self {
        Self {
            source,
            transformations: Transformations::IDENTITY,
            limits,
        }
    }

    pub fn set_transformations(&mut self, transformations: Transformations) {
        self.transformations = transformations;
    }

    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Reads up to the image data.
    pub fn read_info(self) -> Result<Reader<R>, DecodingError> {
        let mut source = BufReader::new(self.source);
        let mut signature = [0u8; 8];
        source.read_exact(&mut signature)?;
        if signature != SIGNATURE {
            return Err(format("not a PNG file"));
        }
        let (len, kind) = read_chunk_header(&mut source)?;
        if kind != *b"IHDR" || len != 13 {
            return Err(format("the file does not start with a 13-byte IHDR"));
        }
        let mut info = parse_header(&read_chunk(&mut source, len, kind)?)?;
        let idat_len = loop {
            let (len, kind) = read_chunk_header(&mut source)?;
            match &kind {
                b"IDAT" => break len,
                b"IEND" => return Err(format("the file has no IDAT chunk")),
                b"IHDR" => return Err(format("second IHDR chunk")),
                b"PLTE" => {
                    if info.palette.is_some() {
                        return Err(format("second PLTE chunk"));
                    }
                    if !matches!(len, 3..=768) || len % 3 != 0 {
                        return Err(format("invalid PLTE size"));
                    }
                    info.palette = Some(read_chunk(&mut source, len, kind)?);
                }
                b"tRNS" => {
                    if info.trns.is_some() {
                        return Err(format("second tRNS chunk"));
                    }
                    let fits = match info.color_type {
                        ColorType::Grayscale => len == 2,
                        ColorType::Rgb => len == 6,
                        ColorType::Indexed => len <= 256 && info.palette.is_some(),
                        ColorType::GrayscaleAlpha | ColorType::Rgba => false,
                    };
                    if !fits {
                        return Err(format("invalid tRNS chunk"));
                    }
                    info.trns = Some(read_chunk(&mut source, len, kind)?);
                }
                [b'A'..=b'Z', ..] => return Err(format("unknown critical chunk")),
                // Nothing else changes the samples, so a bad checksum there
                // is not worth refusing the image for.
                _ => skip(&mut source, u64::from(len) + 4)?,
            }
        };
        if info.color_type == ColorType::Indexed && info.palette.is_none() {
            return Err(format("indexed image without a palette"));
        }

        let conversion = Conversion::new(&info, self.transformations);
        let (color_type, bit_depth) = conversion.output(&info);
        let line_size = color_type.row_bytes(bit_depth, info.width);
        let raw_line = info.color_type.row_bytes(info.bit_depth, info.width);
        let (Some(line_size), Some(raw_line)) = (line_size, raw_line) else {
            return Err(DecodingError::LimitsExceeded);
        };
        match line_size.checked_mul(info.height as usize) {
            // Stripping 16-bit samples halves a row, so rows need no own limit.
            Some(size) if size <= self.limits.bytes && raw_line / 2 <= self.limits.bytes => {}
            _ => return Err(DecodingError::LimitsExceeded),
        }
        let output = OutputInfo {
            width: info.width,
            height: info.height,
            color_type,
            bit_depth,
            line_size,
        };
        Ok(Reader {
            data: ImageData::new(source, idat_len),
            info,
            conversion,
            output,
            finished: false,
        })
    }
}

pub struct Reader<R: Read> {
    data: ImageData<R>,
    info: Info,
    conversion: Conversion,
    output: OutputInfo,
    finished: bool,
}

impl<R: Read> Reader<R> {
    pub fn info(&self) -> &Info {
        &self.info
    }

    pub fn output_color_type(&self) -> (ColorType, BitDepth) {
        (self.output.color_type, self.output.bit_depth)
    }

    /// The buffer [`Reader::next_frame`] needs, within the decoder's limits.
    pub fn output_buffer_size(&self) -> usize {
        self.output.buffer_size()
    }

    /// Decodes the image into the start of `buffer`.
    pub fn next_frame(&mut self, buffer: &mut [u8]) -> Result<OutputInfo, DecodingError> {
        if self.finished {
            return Err(DecodingError::Parameter("the image is already read".into()));
        }
        let size = self.output.buffer_size();
        let given = buffer.len();
        let Some(buffer) = buffer.get_mut(..size) else {
            return Err(DecodingError::Parameter(
                format!("the image needs {size} bytes, the buffer has {given}").into(),
            ));
        };
        self.finished = true;

        let line_size = self.output.line_size;
        let (width, height) = (self.info.width, self.info.height);
        if self.info.interlaced {
            let bits = self.output.color_type.samples() * self.output.bit_depth as usize;
            let mut line = vec![0u8; line_size];
            // Passes set only pixels, so clear the bits that pad packed rows.
            buffer.fill(0);
            for pass in &ADAM7 {
                let (columns, rows) = (pass.columns(width), pass.rows(height));
                if columns == 0 {
                    continue;
                }
                let mut lines = self.lines(columns);
                for row in 0..rows {
                    let raw = lines.next(&mut self.data)?;
                    let line = &mut line[..(columns as usize * bits).div_ceil(8)];
                    self.conversion.apply(raw, columns as usize, line);
                    let y = pass.y + row as usize * pass.dy;
                    let out = &mut buffer[y * line_size..][..line_size];
                    pass.scatter(line, columns as usize, out, bits);
                }
            }
        } else {
            let mut lines = self.lines(width);
            for out in buffer.chunks_exact_mut(line_size) {
                let raw = lines.next(&mut self.data)?;
                self.conversion.apply(raw, width as usize, out);
            }
        }
        self.data.finish()?;
        Ok(self.output)
    }

    fn lines(&self, width: u32) -> Lines {
        let bits = self.info.color_type.samples() * self.info.bit_depth as usize;
        let bytes = (width as usize * bits).div_ceil(8);
        Lines {
            pixel: bits.div_ceil(8),
            line: vec![0; bytes],
            above: vec![0; bytes],
        }
    }
}

/// Unfiltered rows of one image or interlacing pass.
struct Lines {
    pixel: usize,
    line: Vec<u8>,
    above: Vec<u8>,
}

impl Lines {
    fn next<R: Read>(&mut self, data: &mut ImageData<R>) -> Result<&[u8], DecodingError> {
        std::mem::swap(&mut self.line, &mut self.above);
        let mut filter = [0u8];
        data.read(&mut filter)?;
        let filter = FilterType::from_u8(filter[0]).ok_or_else(|| format("unknown row filter"))?;
        data.read(&mut self.line)?;
        unfilter(filter, self.pixel, &self.above, &mut self.line);
        Ok(&self.line)
    }
}

/// The inflated contents of the IDAT chunks.
struct ImageData<R> {
    chunks: DataChunks<R>,
    window: Window,
}

impl<R: Read> ImageData<R> {
    fn new(source: BufReader<R>, first_len: u32) -> Self {
        Self {
            chunks: DataChunks {
                source,
                left: first_len,
                crc: chunk_crc(*b"IDAT"),
                buffer: Vec::new(),
                at: 0,
                ended: false,
            },
            window: Window::new(),
        }
    }

    fn read(&mut self, mut out: &mut [u8]) -> Result<(), DecodingError> {
        if self.chunks_unstarted() {
            self.read_zlib_header()?;
        }
        while !out.is_empty() {
            let ready = match self.window.fill(&mut self.chunks) {
                Ok(ready) => ready,
                Err(error) => return Err(self.chunks.explain(error)),
            };
            if ready.is_empty() {
                return Err(format("not enough image data"));
            }
            let n = ready.len().min(out.len());
            let (now, later) = out.split_at_mut(n);
            now.copy_from_slice(&ready[..n]);
            self.window.consume(n);
            out = later;
        }
        Ok(())
    }

    fn chunks_unstarted(&self) -> bool {
        self.chunks.buffer.is_empty()
    }

    fn read_zlib_header(&mut self) -> Result<(), DecodingError> {
        let mut header = [0u8; 2];
        if let Err(error) = self.chunks.read_exact(&mut header) {
            return Err(self.chunks.explain(inflate::Error::Io(error)));
        }
        let [method, flags] = header;
        if method & 15 != 8
            || method >> 4 > 7
            || flags & 0x20 != 0
            || !u16::from_be_bytes(header).is_multiple_of(31)
        {
            return Err(format("the image data is not a zlib stream"));
        }
        Ok(())
    }

    /// Reads the rest of the data chunks, which checks their CRCs. Those cover
    /// every byte the Adler-32 does, so that one is not checked.
    fn finish(&mut self) -> Result<(), DecodingError> {
        // Look once past the last row for a damaged tail. Surplus data, which
        // other decoders tolerate too, is dropped without inflating it all.
        match self.window.fill(&mut self.chunks) {
            // The stream ended, so its checksum must at least be there.
            Ok([]) => {
                if let Err(error) = self.chunks.read_exact(&mut [0; 4]) {
                    return Err(self.chunks.explain(inflate::Error::Io(error)));
                }
            }
            Ok(_) => {}
            Err(error) => return Err(self.chunks.explain(error)),
        }
        loop {
            match self.chunks.fill_buf() {
                Ok([]) => return Ok(()),
                Ok(rest) => {
                    let n = rest.len();
                    self.chunks.consume(n);
                }
                Err(error) => return Err(self.chunks.explain(inflate::Error::Io(error))),
            }
        }
    }
}

/// The bytes of consecutive IDAT chunks, each chunk's CRC checked at its end.
struct DataChunks<R> {
    source: BufReader<R>,
    /// Bytes of the current chunk not yet in `buffer`.
    left: u32,
    crc: Crc32,
    buffer: Vec<u8>,
    at: usize,
    ended: bool,
}

const DATA_BUFFER: usize = 32 * 1024;

impl<R: Read> DataChunks<R> {
    fn explain(&self, error: inflate::Error) -> DecodingError {
        match error {
            inflate::Error::Corrupt(what) => {
                DecodingError::Format(format!("corrupt image data: {what}").into())
            }
            inflate::Error::Io(_) if self.ended => format("not enough image data"),
            inflate::Error::Io(error) if error.kind() == ErrorKind::InvalidData => {
                DecodingError::Format(error.to_string().into())
            }
            inflate::Error::Io(error) => DecodingError::IoError(error),
        }
    }
}

impl<R: Read> BufRead for DataChunks<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.at == self.buffer.len() && !self.ended {
            if self.left == 0 {
                check_crc(&mut self.source, self.crc)?;
                let (len, kind) = read_chunk_header(&mut self.source)?;
                self.ended = kind != *b"IDAT";
                self.left = len;
                self.crc = chunk_crc(kind);
                continue;
            }
            let n = (self.left as usize).min(DATA_BUFFER);
            self.at = 0;
            self.buffer.resize(n, 0);
            if let Err(error) = self.source.read_exact(&mut self.buffer) {
                self.buffer.clear();
                return Err(error);
            }
            self.crc.update(&self.buffer);
            self.left -= n as u32;
        }
        Ok(&self.buffer[self.at..])
    }

    fn consume(&mut self, n: usize) {
        self.at += n;
    }
}

impl<R: Read> Read for DataChunks<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let ready = self.fill_buf()?;
        let n = ready.len().min(out.len());
        out[..n].copy_from_slice(&ready[..n]);
        self.consume(n);
        Ok(n)
    }
}

fn format(what: &'static str) -> DecodingError {
    DecodingError::Format(what.into())
}

fn read_chunk_header(source: &mut impl Read) -> io::Result<(u32, [u8; 4])> {
    let mut len = [0u8; 4];
    let mut kind = [0u8; 4];
    source.read_exact(&mut len)?;
    source.read_exact(&mut kind)?;
    let len = u32::from_be_bytes(len);
    if len > i32::MAX as u32 {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "PNG chunk length exceeds 2 GiB",
        ));
    }
    Ok((len, kind))
}

fn chunk_crc(kind: [u8; 4]) -> Crc32 {
    let mut crc = Crc32::new();
    crc.update(&kind);
    crc
}

fn check_crc(source: &mut impl Read, crc: Crc32) -> io::Result<()> {
    let mut expected = [0u8; 4];
    source.read_exact(&mut expected)?;
    if u32::from_be_bytes(expected) == crc.finish() {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::InvalidData,
            "PNG chunk checksum mismatch",
        ))
    }
}

/// Reads a chunk whose size the caller has bounded.
fn read_chunk(source: &mut impl Read, len: u32, kind: [u8; 4]) -> io::Result<Vec<u8>> {
    let mut data = vec![0u8; len as usize];
    source.read_exact(&mut data)?;
    let mut crc = chunk_crc(kind);
    crc.update(&data);
    check_crc(source, crc)?;
    Ok(data)
}

fn skip(source: &mut impl Read, len: u64) -> io::Result<()> {
    if io::copy(&mut source.take(len), &mut io::sink())? == len {
        Ok(())
    } else {
        Err(ErrorKind::UnexpectedEof.into())
    }
}

fn parse_header(data: &[u8]) -> Result<Info, DecodingError> {
    let Some((&[w0, w1, w2, w3, h0, h1, h2, h3], &[depth, color, compression, filter, interlace])) =
        data.split_first_chunk::<8>()
    else {
        return Err(format("invalid IHDR size"));
    };
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    if [width, height]
        .iter()
        .any(|&side| side == 0 || side > i32::MAX as u32)
    {
        return Err(format("invalid image dimensions"));
    }
    let (Some(color_type), Some(bit_depth)) = (ColorType::from_u8(color), BitDepth::from_u8(depth))
    else {
        return Err(format("invalid colour type or bit depth"));
    };
    if !color_type.allows(bit_depth) {
        return Err(format("invalid colour type and bit depth combination"));
    }
    if compression != 0 || filter != 0 || interlace > 1 {
        return Err(format("unknown compression, filter or interlace method"));
    }
    Ok(Info {
        width,
        height,
        bit_depth,
        color_type,
        interlaced: interlace == 1,
        palette: None,
        trns: None,
    })
}

/// One of the seven interlacing passes: its first pixel and its strides.
struct Pass {
    x: usize,
    y: usize,
    dx: usize,
    dy: usize,
}

const fn pass(x: usize, y: usize, dx: usize, dy: usize) -> Pass {
    Pass { x, y, dx, dy }
}

const ADAM7: [Pass; 7] = [
    pass(0, 0, 8, 8),
    pass(4, 0, 8, 8),
    pass(0, 4, 4, 8),
    pass(2, 0, 4, 4),
    pass(0, 2, 2, 4),
    pass(1, 0, 2, 2),
    pass(0, 1, 1, 2),
];

impl Pass {
    fn columns(&self, width: u32) -> u32 {
        width.saturating_sub(self.x as u32).div_ceil(self.dx as u32)
    }

    fn rows(&self, height: u32) -> u32 {
        height
            .saturating_sub(self.y as u32)
            .div_ceil(self.dy as u32)
    }

    /// Spreads the pass's pixels, of `bits` each, over a full row.
    fn scatter(&self, line: &[u8], columns: usize, row: &mut [u8], bits: usize) {
        if bits >= 8 {
            let bytes = bits / 8;
            let targets = row[self.x * bytes..].chunks_mut(self.dx * bytes);
            for (pixel, target) in line.chunks_exact(bytes).zip(targets) {
                target[..bytes].copy_from_slice(pixel);
            }
            return;
        }
        let mask = (1u8 << bits) - 1;
        for column in 0..columns {
            let from = column * bits;
            let value = line[from / 8] >> (8 - bits - from % 8) & mask;
            let to = (self.x + column * self.dx) * bits;
            let shift = 8 - bits - to % 8;
            let byte = &mut row[to / 8];
            *byte = *byte & !(mask << shift) | value << shift;
        }
    }
}

/// How raw samples become output samples.
enum Conversion {
    Copy,
    Strip16,
    /// Packed greys to bytes, with the transparent raw value.
    Gray {
        depth: usize,
        clear: Option<u8>,
    },
    PaletteRgb {
        depth: usize,
        colors: Box<[[u8; 4]; 256]>,
    },
    PaletteRgba {
        depth: usize,
        colors: Box<[[u8; 4]; 256]>,
    },
    /// Adds alpha: transparent where a pixel equals `key`.
    Key {
        key: Vec<u8>,
        sample: usize,
        strip: bool,
    },
}

impl Conversion {
    fn new(info: &Info, transformations: Transformations) -> Self {
        let depth = info.bit_depth as usize;
        let strip = depth == 16 && transformations.contains(Transformations::STRIP_16);
        if transformations.contains(Transformations::EXPAND) {
            match (info.color_type, &info.trns) {
                (ColorType::Indexed, trns) => {
                    let colors = palette_colors(info);
                    return if trns.is_some() {
                        Self::PaletteRgba { depth, colors }
                    } else {
                        Self::PaletteRgb { depth, colors }
                    };
                }
                (ColorType::Grayscale, trns) if depth < 8 => {
                    let clear = trns.as_ref().and_then(|key| key.last().copied());
                    return Self::Gray { depth, clear };
                }
                (ColorType::Grayscale | ColorType::Rgb, Some(trns)) => {
                    let key = if depth == 16 {
                        trns.clone()
                    } else {
                        trns.iter().skip(1).step_by(2).copied().collect()
                    };
                    return Self::Key {
                        key,
                        sample: depth / 8,
                        strip,
                    };
                }
                _ => {}
            }
        }
        if strip { Self::Strip16 } else { Self::Copy }
    }

    fn output(&self, info: &Info) -> (ColorType, BitDepth) {
        let with_alpha = match info.color_type {
            ColorType::Grayscale => ColorType::GrayscaleAlpha,
            _ => ColorType::Rgba,
        };
        match self {
            Self::Copy => (info.color_type, info.bit_depth),
            Self::Strip16 => (info.color_type, BitDepth::Eight),
            Self::Gray { clear: None, .. } => (ColorType::Grayscale, BitDepth::Eight),
            Self::PaletteRgb { .. } => (ColorType::Rgb, BitDepth::Eight),
            Self::Gray { .. } | Self::PaletteRgba { .. } => (with_alpha, BitDepth::Eight),
            Self::Key {
                sample: 2,
                strip: false,
                ..
            } => (with_alpha, BitDepth::Sixteen),
            Self::Key { .. } => (with_alpha, BitDepth::Eight),
        }
    }

    /// Converts `width` pixels of `raw` into `out`.
    fn apply(&self, raw: &[u8], width: usize, out: &mut [u8]) {
        match self {
            Self::Copy => out.copy_from_slice(raw),
            Self::Strip16 => {
                for (out, sample) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
                    *out = sample[0];
                }
            }
            Self::Gray { depth, clear } => {
                let scale = 255 / ((1u16 << depth) - 1) as u8;
                let values = unpack(raw, *depth, width);
                if let Some(clear) = clear {
                    for (out, value) in out.as_chunks_mut::<2>().0.iter_mut().zip(values) {
                        *out = [value * scale, if value == *clear { 0 } else { 255 }];
                    }
                } else {
                    for (out, value) in out.iter_mut().zip(values) {
                        *out = value * scale;
                    }
                }
            }
            Self::PaletteRgb { depth, colors } => {
                let out = out.as_chunks_mut::<3>().0;
                for (out, value) in out.iter_mut().zip(unpack(raw, *depth, width)) {
                    let [r, g, b, _] = colors[usize::from(value)];
                    *out = [r, g, b];
                }
            }
            Self::PaletteRgba { depth, colors } => {
                let out = out.as_chunks_mut::<4>().0;
                for (out, value) in out.iter_mut().zip(unpack(raw, *depth, width)) {
                    *out = colors[usize::from(value)];
                }
            }
            Self::Key { key, sample, strip } => {
                let step = if *strip { 2 } else { 1 };
                let size = (key.len() + sample) / step;
                for (out, pixel) in out.chunks_exact_mut(size).zip(raw.chunks_exact(key.len())) {
                    let (color, alpha) = out.split_at_mut(key.len() / step);
                    for (out, &byte) in color.iter_mut().zip(pixel.iter().step_by(step)) {
                        *out = byte;
                    }
                    alpha.fill(if pixel == &key[..] { 0 } else { 255 });
                }
            }
        }
    }
}

/// `width` samples of `depth` bits, at most 8, high bits first.
fn unpack(raw: &[u8], depth: usize, width: usize) -> impl Iterator<Item = u8> + '_ {
    let mask = (0xffu16 >> (8 - depth)) as u8;
    raw.iter()
        .flat_map(move |&byte| (0..8 / depth).map(move |i| byte >> (8 - depth - i * depth) & mask))
        .take(width)
}

/// The palette with alpha, padded with opaque black for indices beyond it.
fn palette_colors(info: &Info) -> Box<[[u8; 4]; 256]> {
    let mut colors = Box::new([[0, 0, 0, 255]; 256]);
    let palette = info.palette.as_deref().unwrap_or_default();
    let entries = palette.as_chunks::<3>().0;
    for (color, &[r, g, b]) in colors.iter_mut().zip(entries) {
        *color = [r, g, b, 255];
    }
    // As libpng does, ignore a tRNS chunk longer than the palette.
    let alphas = info.trns.as_deref().unwrap_or_default();
    if alphas.len() <= entries.len() {
        for (color, &alpha) in colors.iter_mut().zip(alphas) {
            color[3] = alpha;
        }
    }
    colors
}
