//! TrueType outlines, 2D paths and strokes, and an antialiasing scanline rasteriser.
//!
//! Angles are in radians, clockwise; y runs down. Edges are antialiased by exact pixel
//! area. The caller owns the pixels: [Raster::scan] hands out runs of coverage.
//!
//! Copied from `crates/canvas` and `crates/math` of the private `0x4D44/clachan`
//! repository at `10af26e4f` (same author; public here by Arthur's decision of 2026-12-30).
//! Local changes: only the font, geometry, path, stroke and raster modules and the 2D
//! vector were taken; trigonometry is std's; the raster module is public; the font reader
//! lost variable axes, optional features and redrawn glyphs, which IBM Plex and this
//! program have no use for, and its tests read IBM Plex instead of Clachan's fonts.

#![forbid(unsafe_code)]

mod font;
mod geom;
mod path;
mod raster;
mod stroke;
pub mod vec;

pub use font::{Font, FontError, ShapedGlyph};
pub use geom::{IRect, Rect, Transform, rect};
pub use path::{Path, Polyline, Seg, SvgError};
pub use raster::{Cover, Raster, TOLERANCE};
pub use stroke::{Cap, Join, Stroke};

/// Which points count as inside an outline that crosses or nests in itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    /// Everywhere the outline winds round, either way. A hole must run the other way
    /// from what it is cut in.
    #[default]
    NonZero,
    /// Every other nesting, whichever way contours run.
    EvenOdd,
    /// Only where it winds clockwise (on the sheet): anticlockwise contours cut away.
    Positive,
}
