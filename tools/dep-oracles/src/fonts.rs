//! mdcanvas's font reader against skrifa and harfrust, which read fonts for egui.

use harfrust::{ShapeOptions, ShaperData, UnicodeBuffer};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider as _};

use super::Noise;

const FACES: [(&str, &[u8]); 6] = [
    ("sans", include_bytes!("../../../assets/fonts/IBMPlexSans-Regular.ttf")),
    ("sans medium", include_bytes!("../../../assets/fonts/IBMPlexSans-Medium.ttf")),
    ("sans semibold", include_bytes!("../../../assets/fonts/IBMPlexSans-SemiBold.ttf")),
    ("mono", include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf")),
    ("mono medium", include_bytes!("../../../assets/fonts/IBMPlexMono-Medium.ttf")),
    ("mono semibold", include_bytes!("../../../assets/fonts/IBMPlexMono-SemiBold.ttf")),
];

/// The corners of a path's bounds, control points and all: enough to tell outlines apart.
#[derive(Default, Debug)]
struct Corners(Option<[f32; 4]>, usize);

impl Corners {
    fn add(&mut self, x: f32, y: f32) {
        let b = self.0.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
}

impl OutlinePen for Corners {
    fn move_to(&mut self, x: f32, y: f32) {
        self.add(x, y);
        self.1 += 1;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.add(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.add(cx, cy);
        self.add(x, y);
    }
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
        unreachable!("TrueType has no cubics");
    }
    fn close(&mut self) {}
}

fn near(ours: f32, theirs: f32) -> bool {
    (ours - theirs).abs() < 0.0006
}

pub fn fonts(noise: &mut Noise) {
    let (mut glyphs, mut lines) = (0, 0);
    for (name, data) in FACES {
        let ours = mdcanvas::Font::parse(data).unwrap();
        let theirs = FontRef::new(data).unwrap();
        let em = LocationRef::default();
        let metrics = theirs.metrics(Size::new(1.0), em);
        assert!(near(ours.ascent(), metrics.ascent), "{name}");
        assert!(near(ours.descent(), -metrics.descent), "{name}");
        assert!(near(ours.line_gap(), metrics.leading), "{name}");

        let map = theirs.charmap();
        let widths = theirs.glyph_metrics(Size::new(1.0), em);
        let outlines = theirs.outline_glyphs();
        let mut letters = Vec::new();
        for c in (0..0x3000).filter_map(char::from_u32) {
            let id = map.map(c).filter(|g| g.to_u32() != 0);
            let glyph = ours.glyph(c);
            assert_eq!(glyph.map(u32::from), id.map(|g| g.to_u32()), "{name} {c:?}");
            let (Some(id), Some(glyph)) = (id, glyph) else {
                continue;
            };
            glyphs += 1;
            letters.push(c);
            let width = widths.advance_width(id).unwrap();
            assert!(near(ours.advance(glyph), width), "{name} {c:?}");
            let mut want = Corners::default();
            if let Some(outline) = outlines.get(id) {
                // At its own size: skrifa rounds to a 64th of a pixel.
                let size = Size::new(f32::from(metrics.units_per_em));
                outline
                    .draw(DrawSettings::unhinted(size, em), &mut want)
                    .unwrap();
            }
            let mut got = Corners::default();
            for s in &ours.outline(glyph).segs {
                match *s {
                    mdcanvas::Seg::Move(p) => got.move_to(p.x, -p.y),
                    mdcanvas::Seg::Line(p) => got.line_to(p.x, -p.y),
                    mdcanvas::Seg::Quad(c, p) => got.quad_to(c.x, -c.y, p.x, -p.y),
                    mdcanvas::Seg::Cubic(..) => unreachable!(),
                    mdcanvas::Seg::Close => {}
                }
            }
            assert_eq!(got.1, want.1, "{name} {c:?} contours");
            let want = want.0.unwrap_or_default().map(|v| v / f32::from(metrics.units_per_em));
            let got = got.0.unwrap_or_default();
            let same = got.iter().zip(&want).all(|(a, b)| near(*a, *b));
            assert!(same, "{name} {c:?}: {got:?} for {want:?}");
        }

        // Shaping, on lines of ordinary letters with the pairs that kern and join.
        let shaper_data = ShaperData::new(&theirs);
        let shaper = shaper_data.shaper(&theirs).build();
        let units = f32::from(metrics.units_per_em);
        letters.retain(|c| matches!(c, ' '..='~'));
        for _ in 0..5_000 {
            let mut line = String::new();
            for _ in 0..1 + noise.below(30) {
                match noise.below(8) {
                    0 => line.push_str(["fi", "fl", "ffi", "AV", "To", "->"][noise.below(6)]),
                    _ => line.push(letters[noise.below(letters.len())]),
                }
            }
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(&line);
            buffer.guess_segment_properties();
            let shaped = shaper.shape(buffer, ShapeOptions::default());
            let want: Vec<_> = shaped
                .glyph_infos()
                .iter()
                .zip(shaped.glyph_positions())
                .map(|(i, p)| (i.glyph_id, i.cluster as usize, p.x_advance as f32 / units))
                .collect();
            let got = ours.shape(&line, true, true);
            assert_eq!(got.len(), want.len(), "{name} {line:?}");
            for (g, w) in got.iter().zip(&want) {
                assert_eq!((u32::from(g.glyph), g.at), (w.0, w.1), "{name} {line:?}");
                assert!(near(g.advance, w.2), "{name} {line:?}: {} for {}", g.advance, w.2);
            }
            lines += 1;
        }
    }
    println!("fonts: {glyphs} glyphs and {lines} lines of the six faces agree");
}
