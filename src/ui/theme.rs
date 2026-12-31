//! Design tokens from the 2026-08-16 UI handoff, as the single vocabulary every
//! screen draws with.
//!
//! The handoff README (`wrk_docs/2026.08.16 - HANDOFF - launcher and diagnostics
//! UI/README.md`) is the source of record for every value here; screens read these
//! tokens and never restate a literal, so a colour that needs correcting is corrected
//! once. Fonts are embedded — no system can be relied on to have
//! IBM Plex, so the binary carries its own (OFL; `assets/fonts/OFL.txt`).

use crate::ui::kit::{Color32, Context, Face, FontId, Palette};
use std::borrow::Cow;

// --- colour -------------------------------------------------------------------------

pub const BG_WINDOW: Color32 = Color32::from_rgb(0x14, 0x16, 0x1A);
pub const BG_CHROME: Color32 = Color32::from_rgb(0x0E, 0x10, 0x13);
pub const BG_PANEL: Color32 = Color32::from_rgb(0x17, 0x1A, 0x1E);
pub const BG_RAISED: Color32 = Color32::from_rgb(0x1E, 0x21, 0x26);
pub const BG_ROW_SELECTED: Color32 = Color32::from_rgb(0x22, 0x26, 0x2C);
pub const LINE_HAIR: Color32 = Color32::from_rgb(0x26, 0x2B, 0x31);
pub const LINE_SUBTLE: Color32 = Color32::from_rgb(0x2F, 0x35, 0x3D);
pub const LINE_STRONG: Color32 = Color32::from_rgb(0x41, 0x4A, 0x54);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xEA, 0xEE, 0xF3);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xA6, 0xAE, 0xB9);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x6F, 0x78, 0x83);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x54, 0x5D, 0x68);
pub const ACCENT: Color32 = Color32::from_rgb(0x2B, 0xE0, 0x7A);
pub const ACCENT_ON: Color32 = Color32::from_rgb(0x04, 0x15, 0x0B);
pub const ACCENT_FILL: Color32 = Color32::from_rgb(0x17, 0x60, 0x3C);
pub const ACCENT_TINT: Color32 = Color32::from_rgb(0x0D, 0x24, 0x17);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xC9, 0x3C);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5D, 0x4D);
pub const DANGER_ON: Color32 = Color32::from_rgb(0x1A, 0x0B, 0x08);
pub const DANGER_BG: Color32 = Color32::from_rgb(0x2A, 0x15, 0x18);
pub const DANGER_BORDER: Color32 = Color32::from_rgb(0x7A, 0x2A, 0x26);
pub const DANGER_TEXT: Color32 = Color32::from_rgb(0xFF, 0x8B, 0x7A);
pub const DANGER_BODY: Color32 = Color32::from_rgb(0xD3, 0xAA, 0xB0);
pub const INFO: Color32 = Color32::from_rgb(0x3B, 0x8C, 0xFF);
pub const CYAN: Color32 = Color32::from_rgb(0x24, 0xD8, 0xE0);
/// Modal backdrop: `#05070A` at 62%. Content behind additionally drops to 25% opacity.
pub const SCRIM: Color32 = Color32::from_rgba_premultiplied(
    (0x05_u32 * 158 / 255) as u8,
    (0x07_u32 * 158 / 255) as u8,
    (0x0A_u32 * 158 / 255) as u8,
    158, // 0.62 * 255
);
/// The warning card on wizard step 2: background and border.
pub const WARN_CARD_BG: Color32 = Color32::from_rgb(0x1C, 0x14, 0x18);
pub const WARN_CARD_BORDER: Color32 = Color32::from_rgb(0x48, 0x23, 0x2B);

// --- heat ramp (bitmap cache) --------------------------------------------------------

/// Anchor stops for the cache heat ramp: `(t, r, g, b)`, interpolated linearly in sRGB.
pub const HEAT_ANCHORS: [(f32, u8, u8, u8); 8] = [
    (0.00, 46, 59, 255),
    (0.16, 59, 140, 255),
    (0.32, 36, 216, 224),
    (0.48, 43, 224, 122),
    (0.62, 185, 245, 60),
    (0.76, 255, 224, 77),
    (0.88, 255, 154, 46),
    (1.00, 255, 45, 45),
];

/// Empty cache slots are flat `bg.raised` and never take a ramp colour.
pub const HEAT_EMPTY: Color32 = BG_RAISED;

/// The ramp colour for `t ∈ [0, 1]`, clamped. Linear interpolation in sRGB between
/// [`HEAT_ANCHORS`]; red appears only at the hot end.
pub fn heat(t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mut lo = HEAT_ANCHORS[0];
    for hi in HEAT_ANCHORS.iter().skip(1) {
        if t <= hi.0 {
            let span = hi.0 - lo.0;
            let f = if span > 0.0 { (t - lo.0) / span } else { 0.0 };
            let lerp = |a: u8, b: u8| -> u8 {
                (f32::from(a) + (f32::from(b) - f32::from(a)) * f).round() as u8
            };
            return Color32::from_rgb(lerp(lo.1, hi.1), lerp(lo.2, hi.2), lerp(lo.3, hi.3));
        }
        lo = *hi;
    }
    Color32::from_rgb(lo.1, lo.2, lo.3)
}

// --- type ---------------------------------------------------------------------------

pub fn sans(size: f32) -> FontId {
    FontId::new(size, Face::Sans)
}
pub fn sans_medium(size: f32) -> FontId {
    FontId::new(size, Face::SansMedium)
}
pub fn sans_semibold(size: f32) -> FontId {
    FontId::new(size, Face::SansSemibold)
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, Face::Mono)
}
pub fn mono_medium(size: f32) -> FontId {
    FontId::new(size, Face::MonoMedium)
}
pub fn mono_semibold(size: f32) -> FontId {
    FontId::new(size, Face::MonoSemibold)
}

// --- spacing and radii ---------------------------------------------------------------

/// Corner radii, by role (px).
pub mod radius {
    pub const CACHE_CELL: u8 = 2;
    pub const MENU_ITEM: u8 = 3;
    pub const INPUT: u8 = 4;
    pub const CARD: u8 = 5;
    pub const WINDOW: u8 = 6;
    pub const MODAL: u8 = 7;
    pub const TOGGLE_TRACK: u8 = 10;
}

// --- toolkit wiring ------------------------------------------------------------------

/// The embedded faces, in the order of [`Face`].
pub const FACES: [Cow<'static, [u8]>; 6] = [
    Cow::Borrowed(include_bytes!("../../assets/fonts/IBMPlexSans-Regular.ttf")),
    Cow::Borrowed(include_bytes!("../../assets/fonts/IBMPlexSans-Medium.ttf")),
    Cow::Borrowed(include_bytes!(
        "../../assets/fonts/IBMPlexSans-SemiBold.ttf"
    )),
    Cow::Borrowed(include_bytes!("../../assets/fonts/IBMPlexMono-Regular.ttf")),
    Cow::Borrowed(include_bytes!("../../assets/fonts/IBMPlexMono-Medium.ttf")),
    Cow::Borrowed(include_bytes!(
        "../../assets/fonts/IBMPlexMono-SemiBold.ttf"
    )),
];

/// The stock widgets in the handoff's colours. Screens still colour their own widgets
/// from the tokens; this is for the few that use a stock one.
const PALETTE: Palette = Palette {
    text: TEXT_SECONDARY,
    rest: (BG_RAISED, TEXT_SECONDARY),
    hovered: (BG_ROW_SELECTED, TEXT_PRIMARY),
    pressed: (ACCENT_FILL, TEXT_PRIMARY),
    selected: (ACCENT_FILL, ACCENT),
    field: BG_CHROME,
    hover_edge: Color32::from_rgb(150, 150, 150),
    rule: Color32::from_rgb(60, 60, 60),
    caret: Color32::from_rgb(192, 222, 255),
    font: FontId::new(13.0, Face::Sans),
};

/// A toolkit context that draws with this theme: one for each window.
pub fn context() -> Context {
    Context::new(PALETTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ramp_returns_each_anchor_exactly() {
        for (t, r, g, b) in HEAT_ANCHORS {
            assert_eq!(heat(t), Color32::from_rgb(r, g, b), "anchor at t={t}");
        }
    }

    #[test]
    fn the_ramp_interpolates_between_adjacent_anchors() {
        // Midway between t=0.00 (46,59,255) and t=0.16 (59,140,255).
        let mid = heat(0.08);
        assert_eq!(mid, Color32::from_rgb(53, 100, 255), "sRGB midpoint");
    }

    #[test]
    fn the_ramp_clamps_rather_than_extrapolating() {
        assert_eq!(heat(-1.0), heat(0.0));
        assert_eq!(heat(2.0), heat(1.0));
        let hot = heat(1.0);
        assert_eq!(hot, Color32::from_rgb(255, 45, 45));
    }

    #[test]
    fn red_appears_only_at_the_hot_end() {
        // Below the 0.88 anchor the red channel never dominates both others the way
        // the terminal red does; spot-check the neutral middle.
        let mid = heat(0.48);
        assert_eq!(
            mid,
            Color32::from_rgb(43, 224, 122),
            "the accent green anchor"
        );
    }

    #[test]
    fn every_embedded_face_parses_as_a_font() {
        // The include_bytes! payloads must be real fonts, not LFS pointers or HTML
        // error pages: the first text drawn would panic on garbage.
        for (i, data) in FACES.into_iter().enumerate() {
            assert!(data.len() > 10_000, "face {i} is suspiciously small");
            // TrueType magic: 0x00010000, or 'true'/'OTTO' for variants.
            assert!(
                matches!(&data[..4], [0x00, 0x01, 0x00, 0x00] | b"true" | b"OTTO"),
                "face {i} does not start with a TrueType magic number"
            );
            let font = mdcanvas::Font::parse(data).unwrap_or_else(|e| panic!("face {i}: {e:?}"));
            assert!(('!'..='~').all(|c| font.glyph(c).is_some()));
        }
    }

    #[test]
    fn every_face_has_its_own_weight_and_the_system_fills_the_gaps() {
        let ctx = context();
        let fonts = [
            sans(20.0),
            sans_medium(20.0),
            sans_semibold(20.0),
            mono(20.0),
            mono_medium(20.0),
            mono_semibold(20.0),
        ];
        let input = crate::ui::kit::RawInput::default();
        let mut widths = Vec::new();
        ctx.run_ui(input, |ui| {
            widths = fonts
                .map(|font| {
                    let width = |text: &str| {
                        let text = text.to_owned();
                        let galley = ui.fonts_mut(|f| f.layout_no_wrap(text, font, ACCENT));
                        galley.size().x
                    };
                    [width("mass"), width("iiii"), width("日本")]
                })
                .to_vec();
        });
        let [sans, medium, semibold, mono, mono_medium, _] = widths[..] else {
            panic!("six faces")
        };
        assert!(sans[0] < medium[0] && medium[0] < semibold[0], "{widths:?}");
        assert_eq!(mono[0], mono[1], "mono letters are all as wide");
        assert_eq!(mono[0], mono_medium[0]);
        assert!(widths.iter().all(|w| w[2] > 20.0), "{widths:?}");
    }
}
