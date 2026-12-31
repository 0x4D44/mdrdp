//! Calls into the operating system, one file for each.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;

/// A letter drawn by the system in its own font.
#[derive(Debug, Default)]
pub struct SystemGlyph {
    /// How far the next letter is, in pixels.
    pub advance: f32,
    /// Where the picture's corner is from the pen, y down.
    pub left: i32,
    pub top: i32,
    pub width: usize,
    /// One byte of coverage a pixel, top row first.
    pub coverage: Vec<u8>,
}

/// Draws `c` at `px` pixels, for letters the embedded fonts do not have. None when the
/// system has none either.
pub fn glyph(c: char, px: f32) -> Option<SystemGlyph> {
    let px = px.clamp(1.0, 256.0);
    #[cfg(target_os = "macos")]
    return mac::glyph(c, px);
    #[cfg(windows)]
    return win::glyph(c, px);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (c, px);
        None
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
mod tests {
    use super::*;

    #[test]
    fn the_system_draws_letters_the_embedded_fonts_lack() {
        let small = glyph('日', 16.0).expect("both systems have Japanese");
        let big = glyph('日', 48.0).expect("both systems have Japanese");
        assert!((14.0..=20.0).contains(&small.advance), "{small:?}");
        assert!((42.0..=60.0).contains(&big.advance));
        // Ink on the right side of the baseline, and a fair share of the box.
        let rows = big.coverage.len() / big.width;
        assert!(big.top < -30 && big.top + rows as i32 <= 20, "{}", big.top);
        let ink = big.coverage.iter().filter(|c| **c > 128).count();
        assert!((200..1200).contains(&ink), "{ink} dark pixels");
    }
}
