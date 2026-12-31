//! Windows.

use super::SystemGlyph;
use std::ffi::c_void;
use std::ptr::null_mut;

type Handle = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Size {
    cx: i32,
    cy: i32,
}
/// BITMAPINFOHEADER.
#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_bytes: u32,
    x_per_metre: i32,
    y_per_metre: i32,
    colours: u32,
    important: u32,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn DeleteDC(dc: Handle) -> i32;
    fn DeleteObject(object: Handle) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    fn GetTextExtentPoint32W(dc: Handle, text: *const u16, count: i32, size: *mut Size) -> i32;
    fn SetTextAlign(dc: Handle, align: u32) -> u32;
    fn SetTextColor(dc: Handle, colour: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn TextOutW(dc: Handle, x: i32, y: i32, text: *const u16, count: i32) -> i32;
    fn GdiFlush() -> i32;
}

/// A device context with what is selected into it, let go of in the order GDI wants.
struct Canvas {
    dc: Handle,
    objects: Vec<(Handle, Handle)>,
}

impl Canvas {
    fn new() -> Option<Canvas> {
        // SAFETY: a null context asks for one like the screen's.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        (!dc.is_null()).then_some(Canvas {
            dc,
            objects: Vec::new(),
        })
    }
    /// Selects an object this now owns. None when it is null.
    fn select(&mut self, object: Handle) -> Option<()> {
        if object.is_null() {
            return None;
        }
        // SAFETY: both handles are live, and the old object goes back before this one goes.
        let old = unsafe { SelectObject(self.dc, object) };
        self.objects.push((object, old));
        Some(())
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: each object is put back out of the context before it is deleted, and
        // the context goes last.
        unsafe {
            for (object, old) in self.objects.drain(..).rev() {
                SelectObject(self.dc, old);
                DeleteObject(object);
            }
            DeleteDC(self.dc);
        }
    }
}

const NORMAL: i32 = 400;
const DEFAULT_CHARSET: u32 = 1;
const ANTIALIASED: u32 = 4;
const BASELINE: u32 = 24;
const TRANSPARENT: i32 = 1;

pub(super) fn glyph(c: char, px: f32) -> Option<SystemGlyph> {
    let mut units = [0; 2];
    let units: &[u16] = c.encode_utf16(&mut units);
    let count = units.len() as i32;
    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    let mut canvas = Canvas::new()?;
    let mut size = Size::default();
    // SAFETY: the text and the face name are live, and the name ends in a zero.
    unsafe {
        canvas.select(CreateFontW(
            -(px.round() as i32),
            0,
            0,
            0,
            NORMAL,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            ANTIALIASED,
            0,
            face.as_ptr(),
        ))?;
        if GetTextExtentPoint32W(canvas.dc, units.as_ptr(), count, &raw mut size) == 0 {
            return None;
        }
    }
    // Room for what leans out of its box, on every side.
    let pad = (px / 2.0).ceil() as i32;
    let width = size.cx.clamp(1, 1024) + pad * 2;
    let height = size.cy.clamp(1, 1024) + pad * 2;
    let baseline = pad + px.ceil() as i32;
    let info = BitmapInfo {
        size: size_of::<BitmapInfo>() as u32,
        width,
        // Top row first.
        height: -height,
        planes: 1,
        bits: 32,
        compression: 0,
        image_bytes: 0,
        x_per_metre: 0,
        y_per_metre: 0,
        colours: 0,
        important: 0,
    };
    let mut bits = null_mut();
    // SAFETY: the section holds width * height pixels of four bytes, starts as zeros, and
    // lives until `canvas` drops; GdiFlush finishes the drawing before they are read.
    let coverage = unsafe {
        let bitmap = CreateDIBSection(canvas.dc, &raw const info, 0, &raw mut bits, null_mut(), 0);
        canvas.select(bitmap)?;
        SetBkMode(canvas.dc, TRANSPARENT);
        SetTextColor(canvas.dc, 0x00FF_FFFF);
        SetTextAlign(canvas.dc, BASELINE);
        TextOutW(canvas.dc, pad, baseline, units.as_ptr(), count);
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize);
        pixels.iter().map(|p| (p >> 8) as u8).collect()
    };
    Some(SystemGlyph {
        advance: size.cx as f32,
        left: -pad,
        top: -baseline,
        width: width as usize,
        coverage,
    })
}
