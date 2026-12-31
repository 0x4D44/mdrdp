//! macOS.

use super::SystemGlyph;
use std::ffi::c_void;
use std::ptr::null;

type Ref = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    origin: Point,
    size: Point,
}
#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(it: Ref);
    fn CFStringCreateWithCharacters(allocator: Ref, units: *const u16, count: isize) -> Ref;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits: usize,
        stride: usize,
        colours: Ref,
        info: u32,
    ) -> Ref;
}
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: Ref) -> Ref;
    fn CTFontCreateForString(font: Ref, string: Ref, range: Range) -> Ref;
    fn CTFontGetGlyphsForCharacters(
        font: Ref,
        units: *const u16,
        glyphs: *mut u16,
        count: isize,
    ) -> bool;
    fn CTFontGetAdvancesForGlyphs(
        font: Ref,
        orientation: u32,
        glyphs: *const u16,
        advances: *mut Point,
        count: isize,
    ) -> f64;
    fn CTFontGetBoundingRectsForGlyphs(
        font: Ref,
        orientation: u32,
        glyphs: *const u16,
        rects: *mut Rect,
        count: isize,
    ) -> Rect;
    fn CTFontDrawGlyphs(
        font: Ref,
        glyphs: *const u16,
        positions: *const Point,
        count: usize,
        context: Ref,
    );
}

/// Something this file made and must let go of.
struct Owned(Ref);

impl Owned {
    fn new(it: Ref) -> Option<Owned> {
        (!it.is_null()).then_some(Owned(it))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: made by a Create function, never null, and let go of only here.
        unsafe { CFRelease(self.0) }
    }
}

const SYSTEM_FONT: u32 = 2;
const ALPHA_ONLY: u32 = 7;

pub(super) fn glyph(c: char, px: f32) -> Option<SystemGlyph> {
    let mut units = [0; 2];
    let units: &[u16] = c.encode_utf16(&mut units);
    let count = units.len() as isize;
    let mut glyphs = [0u16; 2];
    // SAFETY: every pointer is to a live local with room for `count` items, and every
    // object is checked for null and kept until the end by `Owned`.
    let (font, advance, bounds) = unsafe {
        let base = Owned::new(CTFontCreateUIFontForLanguage(
            SYSTEM_FONT,
            f64::from(px),
            null(),
        ))?;
        let string = Owned::new(CFStringCreateWithCharacters(null(), units.as_ptr(), count))?;
        let range = Range {
            location: 0,
            length: count,
        };
        let font = Owned::new(CTFontCreateForString(base.0, string.0, range))?;
        if !CTFontGetGlyphsForCharacters(font.0, units.as_ptr(), glyphs.as_mut_ptr(), count) {
            return None;
        }
        let mut advance = Point { x: 0.0, y: 0.0 };
        CTFontGetAdvancesForGlyphs(font.0, 0, glyphs.as_ptr(), &raw mut advance, 1);
        let mut bounds = Rect {
            origin: advance,
            size: advance,
        };
        CTFontGetBoundingRectsForGlyphs(font.0, 0, glyphs.as_ptr(), &raw mut bounds, 1);
        (font, advance.x as f32, bounds)
    };
    let left = bounds.origin.x.floor() - 1.0;
    let bottom = bounds.origin.y.floor() - 1.0;
    let size = |from: f64, origin: f64, size: f64| {
        ((origin + size).ceil() + 1.0 - from).clamp(1.0, 2048.0) as usize
    };
    let width = size(left, bounds.origin.x, bounds.size.x);
    let height = size(bottom, bounds.origin.y, bounds.size.y);
    let mut coverage = vec![0u8; width * height];
    // SAFETY: the context writes `height` rows of `width` bytes into `coverage`, which
    // outlives it.
    unsafe {
        let data = coverage.as_mut_ptr().cast();
        let context = Owned::new(CGBitmapContextCreate(
            data,
            width,
            height,
            8,
            width,
            null(),
            ALPHA_ONLY,
        ))?;
        let at = Point {
            x: -left,
            y: -bottom,
        };
        CTFontDrawGlyphs(font.0, glyphs.as_ptr(), &raw const at, 1, context.0);
    }
    Some(SystemGlyph {
        advance,
        left: left as i32,
        top: -(bottom as i32) - height as i32,
        width,
        coverage,
    })
}
