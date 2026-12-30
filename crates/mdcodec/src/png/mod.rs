//! PNG still images: every colour type, bit depth and interlacing on the way
//! in, non-interlaced on the way out. Animation chunks are ignored.

mod decode;
mod encode;
mod filter;

pub use decode::{Decoder, Info, Limits, OutputInfo, Reader, Transformations};
pub use encode::{Compression, Encoder, Writer};
pub use filter::FilterType;

use std::borrow::Cow;
use std::{fmt, io};

const SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ColorType {
    Grayscale = 0,
    Rgb = 2,
    Indexed = 3,
    GrayscaleAlpha = 4,
    Rgba = 6,
}

impl ColorType {
    fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Grayscale,
            2 => Self::Rgb,
            3 => Self::Indexed,
            4 => Self::GrayscaleAlpha,
            6 => Self::Rgba,
            _ => return None,
        })
    }

    /// Channels per pixel.
    pub fn samples(self) -> usize {
        match self {
            Self::Grayscale | Self::Indexed => 1,
            Self::GrayscaleAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

    fn allows(self, depth: BitDepth) -> bool {
        match self {
            Self::Grayscale => true,
            Self::Indexed => depth != BitDepth::Sixteen,
            _ => depth as u8 >= 8,
        }
    }

    /// Bytes per row without the filter byte.
    fn row_bytes(self, depth: BitDepth, width: u32) -> Option<usize> {
        let bits = u64::from(width) * (self.samples() * depth as usize) as u64;
        usize::try_from(bits.div_ceil(8)).ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BitDepth {
    One = 1,
    Two = 2,
    Four = 4,
    Eight = 8,
    Sixteen = 16,
}

impl BitDepth {
    fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            1 => Self::One,
            2 => Self::Two,
            4 => Self::Four,
            8 => Self::Eight,
            16 => Self::Sixteen,
            _ => return None,
        })
    }
}

macro_rules! error_type {
    ($name:ident) => {
        #[derive(Debug)]
        pub enum $name {
            IoError(io::Error),
            /// The image breaks the PNG format.
            Format(Cow<'static, str>),
            /// The caller asked for something impossible.
            Parameter(Cow<'static, str>),
            LimitsExceeded,
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    Self::IoError(error) => error.fmt(f),
                    Self::Format(what) | Self::Parameter(what) => f.write_str(what),
                    Self::LimitsExceeded => f.write_str("the image exceeds the size limit"),
                }
            }
        }

        impl std::error::Error for $name {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                match self {
                    Self::IoError(error) => Some(error),
                    _ => None,
                }
            }
        }

        impl From<io::Error> for $name {
            fn from(error: io::Error) -> Self {
                Self::IoError(error)
            }
        }

        impl From<$name> for io::Error {
            fn from(error: $name) -> Self {
                match error {
                    $name::IoError(error) => error,
                    other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
                }
            }
        }
    };
}

error_type!(DecodingError);
error_type!(EncodingError);
