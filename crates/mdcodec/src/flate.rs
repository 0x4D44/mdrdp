//! Raw deflate, zlib (RFC 1950) and gzip (RFC 1952) streams.
//!
//! The one-shot decoders take an output limit. The [`read`] decoders produce
//! output only as it is asked for, so their caller sets the limit.

use std::io::{self, BufRead, ErrorKind};

use crate::checksum::{Adler32, Crc32};
use crate::deflate::Deflate;
use crate::inflate::{self, Inflate, Status, WINDOW};

/// How hard to look for matches: 0 stores, 9 searches longest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compression(u32);

impl Compression {
    /// Levels above 9 count as 9.
    pub const fn new(level: u32) -> Self {
        Self(if level > 9 { 9 } else { level })
    }

    pub const fn none() -> Self {
        Self(0)
    }

    pub const fn fast() -> Self {
        Self(1)
    }

    pub const fn best() -> Self {
        Self(9)
    }

    pub const fn level(self) -> u32 {
        self.0
    }
}

impl Default for Compression {
    fn default() -> Self {
        Self(6)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Raw,
    Zlib,
    Gzip,
}

#[derive(Clone, Copy)]
enum Check {
    None,
    Adler(Adler32),
    Crc(Crc32, u32),
}

impl Check {
    fn new(format: Format) -> Self {
        match format {
            Format::Raw => Self::None,
            Format::Zlib => Self::Adler(Adler32::new()),
            Format::Gzip => Self::Crc(Crc32::new(), 0),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::None => {}
            Self::Adler(adler) => adler.update(bytes),
            Self::Crc(crc, len) => {
                crc.update(bytes);
                *len = len.wrapping_add(bytes.len() as u32);
            }
        }
    }

    fn write_trailer(self, out: &mut Vec<u8>) {
        match self {
            Self::None => {}
            Self::Adler(adler) => out.extend_from_slice(&adler.finish().to_be_bytes()),
            Self::Crc(crc, len) => {
                out.extend_from_slice(&crc.finish().to_le_bytes());
                out.extend_from_slice(&len.to_le_bytes());
            }
        }
    }

    fn verify_trailer(self, source: &mut impl BufRead) -> io::Result<()> {
        let mut expected = Vec::new();
        self.write_trailer(&mut expected);
        let mut actual = [0u8; 8];
        let actual = &mut actual[..expected.len()];
        source.read_exact(actual)?;
        if *actual == *expected {
            Ok(())
        } else {
            Err(invalid("checksum mismatch"))
        }
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what)
}

fn read_header(format: Format, source: &mut impl BufRead) -> io::Result<()> {
    match format {
        Format::Raw => Ok(()),
        Format::Zlib => {
            let mut header = [0u8; 2];
            source.read_exact(&mut header)?;
            let [method, flags] = header;
            if method & 15 != 8 || method >> 4 > 7 || !u16::from_be_bytes(header).is_multiple_of(31)
            {
                return Err(invalid("not a zlib stream"));
            }
            if flags & 0x20 != 0 {
                return Err(invalid("zlib stream needs a preset dictionary"));
            }
            Ok(())
        }
        Format::Gzip => read_gzip_header(source),
    }
}

fn read_gzip_header(source: &mut impl BufRead) -> io::Result<()> {
    let mut crc = Crc32::new();
    let mut fixed = [0u8; 10];
    source.read_exact(&mut fixed)?;
    crc.update(&fixed);
    let flags = fixed[3];
    if fixed[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
        return Err(invalid("not a gzip stream"));
    }
    if flags & 4 != 0 {
        let mut len = [0u8; 2];
        source.read_exact(&mut len)?;
        crc.update(&len);
        let mut extra = vec![0u8; usize::from(u16::from_le_bytes(len))];
        source.read_exact(&mut extra)?;
        crc.update(&extra);
    }
    // The file name, then the comment.
    for flag in [8, 16] {
        let mut byte = [u8::from(flags & flag != 0)];
        while byte != [0] {
            source.read_exact(&mut byte)?;
            crc.update(&byte);
        }
    }
    if flags & 2 != 0 {
        let mut expected = [0u8; 2];
        source.read_exact(&mut expected)?;
        if u16::from_le_bytes(expected) != crc.finish() as u16 {
            return Err(invalid("gzip header checksum mismatch"));
        }
    }
    Ok(())
}

fn decompress(format: Format, mut data: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    let source = &mut data;
    read_header(format, source)?;
    let mut inflate = Inflate::new();
    let mut out = Vec::new();
    let mut filled = 0;
    let mut size = source.len().saturating_mul(4).clamp(1024, 1 << 24);
    loop {
        size = size.min(limit);
        out.try_reserve_exact(size - filled)?;
        out.resize(size, 0);
        match inflate.run(source, &mut out, &mut filled)? {
            Status::Done => break,
            Status::Full if size == limit => {
                return Err(invalid("decompressed data exceeds the limit"));
            }
            Status::Full => size = size.saturating_mul(2),
        }
    }
    out.truncate(filled);
    let mut check = Check::new(format);
    check.update(&out);
    check.verify_trailer(source)?;
    Ok(out)
}

/// Decodes raw deflate data of at most `limit` bytes, ignoring what follows it.
pub fn inflate(data: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    decompress(Format::Raw, data, limit)
}

/// Decodes a zlib stream of at most `limit` bytes, ignoring what follows it.
pub fn inflate_zlib(data: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    decompress(Format::Zlib, data, limit)
}

/// Decodes the first gzip member, of at most `limit` bytes.
pub fn inflate_gzip(data: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    decompress(Format::Gzip, data, limit)
}

fn compress(format: Format, data: &[u8], level: Compression) -> Vec<u8> {
    let mut encoder = Encoder::new(format, level);
    encoder.write(data);
    encoder.finish();
    std::mem::take(encoder.output())
}

pub fn deflate(data: &[u8], level: Compression) -> Vec<u8> {
    compress(Format::Raw, data, level)
}

pub fn deflate_zlib(data: &[u8], level: Compression) -> Vec<u8> {
    compress(Format::Zlib, data, level)
}

pub fn deflate_gzip(data: &[u8], level: Compression) -> Vec<u8> {
    compress(Format::Gzip, data, level)
}

/// Decoded output behind a sliding window.
pub(crate) struct Window {
    inflate: Inflate,
    bytes: Vec<u8>,
    read: usize,
    filled: usize,
    done: bool,
    /// An error that waits until the output before it has been read.
    failed: Option<inflate::Error>,
}

impl Window {
    const SIZE: usize = 4 * WINDOW;

    pub(crate) fn new() -> Self {
        Self {
            inflate: Inflate::new(),
            bytes: vec![0; Self::SIZE],
            read: 0,
            filled: 0,
            done: false,
            failed: None,
        }
    }

    /// The next output, empty only at the end of the deflate data.
    pub(crate) fn fill(&mut self, source: &mut impl BufRead) -> Result<&[u8], inflate::Error> {
        if self.read == self.filled {
            if let Some(error) = self.failed.take() {
                return Err(error);
            }
            if !self.done {
                if self.filled == Self::SIZE {
                    self.bytes.copy_within(Self::SIZE - WINDOW.., 0);
                    self.filled = WINDOW;
                    self.read = WINDOW;
                }
                match self.inflate.run(source, &mut self.bytes, &mut self.filled) {
                    Ok(status) => self.done = status == Status::Done,
                    Err(error) if self.read == self.filled => return Err(error),
                    Err(error) => self.failed = Some(error),
                }
            }
        }
        Ok(&self.bytes[self.read..self.filled])
    }

    pub(crate) fn consume(&mut self, n: usize) {
        self.read += n;
    }
}

enum Stage {
    Header,
    Body,
    Done,
    Failed,
}

struct Decoder<R> {
    source: io::BufReader<R>,
    format: Format,
    stage: Stage,
    check: Check,
    window: Window,
}

impl<R: io::Read> Decoder<R> {
    fn new(format: Format, inner: R) -> Self {
        Self {
            source: io::BufReader::with_capacity(WINDOW, inner),
            format,
            stage: Stage::Header,
            check: Check::new(format),
            window: Window::new(),
        }
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let result = self.advance(buffer);
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    fn advance(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.stage {
            Stage::Header => {
                read_header(self.format, &mut self.source)?;
                self.stage = Stage::Body;
            }
            Stage::Body => {}
            Stage::Done => return Ok(0),
            // Never let a retry look like a clean end of data.
            Stage::Failed => return Err(invalid("the stream already failed")),
        }
        let ready = self.window.fill(&mut self.source)?;
        if ready.is_empty() {
            self.check.verify_trailer(&mut self.source)?;
            self.stage = Stage::Done;
            return Ok(0);
        }
        let n = ready.len().min(buffer.len());
        buffer[..n].copy_from_slice(&ready[..n]);
        self.check.update(&ready[..n]);
        self.window.consume(n);
        Ok(n)
    }
}

/// Framed compression into a buffer the caller drains.
pub(crate) struct Encoder {
    deflate: Deflate,
    check: Check,
}

impl Encoder {
    fn new(format: Format, level: Compression) -> Self {
        let mut deflate = Deflate::new(level.0);
        let level_hint = match level.0 {
            0 | 1 => 0,
            2..=5 => 1,
            6 => 2,
            _ => 3u8,
        };
        match format {
            Format::Raw => {}
            Format::Zlib => {
                let flags = level_hint << 6;
                let check = 31 - (0x7800 | u16::from(flags)) % 31;
                deflate.output().extend([0x78, flags | check as u8]);
            }
            Format::Gzip => {
                let extra = match level.0 {
                    9 => 2,
                    0 | 1 => 4,
                    _ => 0,
                };
                // No timestamp and an unknown system, so the output depends on
                // the input alone.
                deflate
                    .output()
                    .extend([0x1f, 0x8b, 8, 0, 0, 0, 0, 0, extra, 255]);
            }
        }
        Self {
            deflate,
            check: Check::new(format),
        }
    }

    pub(crate) fn zlib(level: Compression) -> Self {
        Self::new(Format::Zlib, level)
    }

    pub(crate) fn write(&mut self, data: &[u8]) {
        self.check.update(data);
        self.deflate.write(data);
    }

    pub(crate) fn finish(&mut self) {
        self.deflate.finish();
        self.check.write_trailer(self.deflate.output());
    }

    pub(crate) fn output(&mut self) -> &mut Vec<u8> {
        self.deflate.output()
    }
}

/// Decoders that wrap a reader. A stream that ends early, or fails its
/// checksum, is an error once the data before it has been read.
pub mod read {
    use super::{Decoder, Format, io};

    macro_rules! decoder {
        ($(#[$doc:meta])* $name:ident, $format:ident) => {
            $(#[$doc])*
            pub struct $name<R>(Decoder<R>);

            impl<R: io::Read> $name<R> {
                pub fn new(inner: R) -> Self {
                    Self(Decoder::new(Format::$format, inner))
                }
            }

            impl<R: io::Read> io::Read for $name<R> {
                fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                    self.0.read(buffer)
                }
            }
        };
    }

    decoder!(
        /// Raw deflate data.
        DeflateDecoder,
        Raw
    );
    decoder!(
        /// One zlib stream.
        ZlibDecoder,
        Zlib
    );
    decoder!(
        /// The first member of a gzip file; later members are not read.
        GzDecoder,
        Gzip
    );
}

/// Encoders that wrap a writer. Call `finish` to see write errors; dropping
/// an encoder finishes it and ignores them.
pub mod write {
    use super::{Compression, Encoder, Format, io};

    struct Writer<W: io::Write> {
        inner: Option<W>,
        encoder: Encoder,
    }

    impl<W: io::Write> Writer<W> {
        fn drain(&mut self) -> io::Result<()> {
            let output = self.encoder.output();
            let Some(inner) = &mut self.inner else {
                return Err(io::Error::other("an earlier write failed"));
            };
            let result = inner.write_all(output);
            output.clear();
            if result.is_err() {
                // The stream now has a hole, so nothing may complete it.
                self.inner = None;
            }
            result
        }

        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            // Without a writer there is nothing to compress for.
            if self.inner.is_some() {
                self.encoder.write(data);
            }
            self.drain()?;
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.encoder.deflate.sync();
            self.drain()?;
            self.inner.as_mut().map_or(Ok(()), io::Write::flush)
        }

        fn finish(mut self) -> io::Result<W> {
            self.encoder.finish();
            self.drain()?;
            self.inner
                .take()
                .ok_or_else(|| io::Error::other("the encoder is already finished"))
        }
    }

    impl<W: io::Write> Drop for Writer<W> {
        fn drop(&mut self) {
            if self.inner.is_some() && !std::thread::panicking() {
                self.encoder.finish();
                let _ = self.drain();
            }
        }
    }

    macro_rules! encoder {
        ($(#[$doc:meta])* $name:ident, $format:ident) => {
            $(#[$doc])*
            pub struct $name<W: io::Write>(Writer<W>);

            impl<W: io::Write> $name<W> {
                pub fn new(inner: W, level: Compression) -> Self {
                    Self(Writer {
                        inner: Some(inner),
                        encoder: Encoder::new(Format::$format, level),
                    })
                }

                /// Ends the stream and returns the writer.
                pub fn finish(self) -> io::Result<W> {
                    self.0.finish()
                }
            }

            impl<W: io::Write> io::Write for $name<W> {
                fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                    self.0.write(data)
                }

                fn flush(&mut self) -> io::Result<()> {
                    self.0.flush()
                }
            }
        };
    }

    encoder!(
        /// Raw deflate data.
        DeflateEncoder,
        Raw
    );
    encoder!(
        /// A zlib stream.
        ZlibEncoder,
        Zlib
    );
    encoder!(
        /// A gzip file with one member.
        GzEncoder,
        Gzip
    );
}
