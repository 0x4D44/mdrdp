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
        // Ink on the right side of the baseline, and a fair amount of it.
        let inked = |row: &[u8]| row.iter().any(|c| *c > 128);
        let rows: Vec<_> = big.coverage.chunks(big.width).map(inked).collect();
        let first = big.top + rows.iter().position(|r| *r).unwrap() as i32;
        let last = big.top + rows.iter().rposition(|r| *r).unwrap() as i32;
        assert!((-48..-30).contains(&first), "{first}");
        assert!((-5..15).contains(&last), "{last}");
        let ink = big.coverage.iter().filter(|c| **c > 128).count();
        assert!((200..1200).contains(&ink), "{ink} dark pixels");
    }
}
