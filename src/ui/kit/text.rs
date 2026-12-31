//! Text: fonts, line breaking, and glyph images.
//!
//! Metrics and rounding follow egui 0.36 (MIT OR Apache-2.0, Copyright (c) 2018-2021
//! Emil Ernerfeldt), so text keeps the size and place it had when the screens were
//! drawn with it.

use super::geom::{Align, Rect, Vec2, pos2, round_ui, vec2};
use super::style::Color32;
use mdcanvas::{Cover, FillRule, Font, IRect, Raster, Transform};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

/// One of the embedded faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Sans,
    SansMedium,
    SansSemibold,
    Mono,
    MonoMedium,
    MonoSemibold,
}

/// A face at a size in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontId {
    pub size: f32,
    pub face: Face,
}

impl FontId {
    pub const fn new(size: f32, face: Face) -> FontId {
        FontId { size, face }
    }
}

fn font(face: Face) -> &'static Font {
    static FONTS: OnceLock<[Font; 6]> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        crate::ui::theme::FACES
            .map(|data| Font::parse(data).expect("the embedded fonts are checked by a test"))
    });
    &fonts[face as usize]
}

/// How a stretch of text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFormat {
    pub font_id: FontId,
    pub color: Color32,
    /// Added between letters, in points.
    pub extra_letter_spacing: f32,
    pub line_height: Option<f32>,
}

impl Default for TextFormat {
    fn default() -> TextFormat {
        TextFormat {
            font_id: FontId::new(13.0, Face::Sans),
            color: Color32::TRANSPARENT,
            extra_letter_spacing: 0.0,
            line_height: None,
        }
    }
}

/// Where lines end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextWrapping {
    pub max_width: f32,
    pub max_rows: usize,
    /// Break between any two letters rather than at words.
    pub break_anywhere: bool,
}

impl Default for TextWrapping {
    fn default() -> TextWrapping {
        TextWrapping {
            max_width: f32::INFINITY,
            max_rows: usize::MAX,
            break_anywhere: false,
        }
    }
}

impl TextWrapping {
    /// One row, cut short with `…` when it is wider than this.
    pub fn truncate_at_width(max_width: f32) -> TextWrapping {
        TextWrapping {
            max_width,
            max_rows: 1,
            break_anywhere: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    /// Space before it, in points.
    leading_space: f32,
    end: usize,
    format: TextFormat,
}

/// Text to lay out: stretches of it, each with its own look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutJob {
    text: String,
    sections: Vec<Section>,
    pub wrap: TextWrapping,
    pub halign: Align,
    pub(super) first_row_min_height: f32,
    pub(super) one_line: bool,
}

impl LayoutJob {
    pub fn single(text: String, format: TextFormat, max_width: f32) -> LayoutJob {
        let mut job = LayoutJob::default();
        job.wrap.max_width = max_width;
        job.append(&text, 0.0, format);
        job
    }
    /// One line, whatever is in it.
    pub fn simple_singleline(text: String, font_id: FontId, color: Color32) -> LayoutJob {
        let format = TextFormat {
            font_id,
            color,
            ..Default::default()
        };
        LayoutJob {
            one_line: true,
            ..LayoutJob::single(text, format, f32::INFINITY)
        }
    }
    pub fn append(&mut self, text: &str, leading_space: f32, format: TextFormat) {
        self.text.push_str(text);
        self.sections.push(Section {
            leading_space,
            end: self.text.len(),
            format,
        });
    }
    pub(super) fn indent_first_row(&mut self, by: f32) {
        if let Some(s) = self.sections.first_mut() {
            s.leading_space = by;
        }
    }
}

// Only for the layout cache: every number in a job is one the program wrote, so two
// jobs that compare equal have equal bits, bar a zero's sign, which costs a miss.
impl Eq for LayoutJob {}
impl Hash for LayoutJob {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.text.hash(h);
        for s in &self.sections {
            s.end.hash(h);
            let f = &s.format;
            (f.font_id.face, f.font_id.size.to_bits(), f.color).hash(h);
            f.extra_letter_spacing.to_bits().hash(h);
        }
        self.wrap.max_width.to_bits().hash(h);
    }
}

/// Which picture a glyph is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Source {
    Face(Face, u16),
    /// The embedded face has no such letter, so the system draws it.
    System(char),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Glyph {
    pub ch: char,
    /// Left edge in the row, in points, on a pixel.
    pub x: f32,
    /// Baseline below the row's top.
    y: f32,
    advance: f32,
    line_height: f32,
    font_ascent: f32,
    section: u32,
    source: Option<Source>,
    /// Size in pixels, and quarters of a pixel to move right by.
    px: f32,
    bin: u8,
}

impl Glyph {
    pub fn max_x(&self) -> f32 {
        self.x + self.advance
    }
    /// Where its pen starts, in whole pixels from the row's corner.
    pub fn pen(&self, ppp: f32) -> (f32, f32) {
        ((self.x * ppp).round(), (self.y * ppp).round())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub min: super::Pos2,
    pub size: Vec2,
    pub glyphs: Vec<Glyph>,
}

impl Row {
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(self.min, self.size)
    }
}

/// Text laid out and ready to paint.
#[derive(Clone, Debug, PartialEq)]
pub struct Galley {
    pub(super) job: LayoutJob,
    pub(super) rows: Vec<Row>,
    pub(super) rect: Rect,
}

impl Galley {
    pub fn size(&self) -> Vec2 {
        self.rect.size()
    }
    pub fn text(&self) -> &str {
        &self.job.text
    }
    pub(super) fn color(&self, g: &Glyph) -> Color32 {
        self.job.sections[g.section as usize].format.color
    }
    /// The colour the text starts in.
    pub(super) fn first_color(&self) -> Color32 {
        self.job
            .sections
            .first()
            .map_or(Color32::TRANSPARENT, |s| s.format.color)
    }
    /// How many letters there are, not counting line ends.
    pub(super) fn letters(&self) -> usize {
        self.rows.iter().map(|r| r.glyphs.len()).sum()
    }
    /// The gap between letters nearest `p`, which is from the galley's origin.
    pub(super) fn letter_at(&self, p: super::Pos2) -> usize {
        let mut before = 0;
        for (i, row) in self.rows.iter().enumerate() {
            if p.y < row.rect().max.y || i + 1 == self.rows.len() {
                let past = |g: &&Glyph| (g.x + g.max_x()) / 2.0 + row.min.x < p.x;
                return before + row.glyphs.iter().take_while(past).count();
            }
            before += row.glyphs.len();
        }
        before
    }
    /// The text between two gaps.
    pub(super) fn letters_between(&self, from: usize, to: usize) -> String {
        // Line ends are in the text but have no glyph.
        let end = |c: &char| *c == '\n';
        let mut out = String::new();
        let mut i = 0;
        for c in self.job.text.chars() {
            if i > from && i < to || i == from && !end(&c) && i < to {
                out.push(c);
            }
            i += usize::from(!end(&c));
        }
        out
    }
    /// The boxes round the letters between two gaps, one for each row.
    pub(super) fn marks(&self, from: usize, to: usize) -> Vec<Rect> {
        let mut before = 0;
        let mut out = Vec::new();
        for row in &self.rows {
            let n = row.glyphs.len();
            let (a, b) = (from.max(before) - before, to.min(before + n));
            if b > before + a {
                let mut r = row.rect();
                r.max.x = row.min.x + row.glyphs[b - before - 1].max_x();
                r.min.x = row.min.x + row.glyphs[a].x;
                out.push(r);
            }
            before += n;
        }
        out
    }
    /// How far along a one-line galley the caret before letter `i` stands.
    pub(super) fn caret_x(&self, i: usize) -> f32 {
        let glyphs = self.rows.first().map_or(&[][..], |r| &r.glyphs);
        match glyphs.get(i) {
            Some(g) => g.x,
            None => glyphs.last().map_or(0.0, Glyph::max_x),
        }
    }
    /// The caret position nearest `x` in a one-line galley, in letters.
    pub(super) fn caret_at(&self, x: f32) -> usize {
        let n = self.rows.first().map_or(0, |r| r.glyphs.len());
        (0..=n)
            .min_by(|a, b| {
                let d = |i: usize| (self.caret_x(i) - x).abs();
                d(*a).total_cmp(&d(*b))
            })
            .unwrap_or(0)
    }
}

/// Coverage of one glyph, and where it lies from the pen.
#[derive(Debug, Default)]
pub(super) struct GlyphImage {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub coverage: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey(Source, u32, u8);

/// Glyph images are dropped, all at once, when they pass this many bytes.
const GLYPH_CACHE_BYTES: usize = 4 << 20;

/// Lays text out and draws glyphs, remembering both.
pub struct Fonts {
    ppp: f32,
    frame: u64,
    galleys: HashMap<Arc<LayoutJob>, (Arc<Galley>, u64)>,
    glyphs: HashMap<GlyphKey, Arc<GlyphImage>>,
    glyph_bytes: usize,
    system_advances: HashMap<(char, u32), f32>,
}

struct Metrics {
    ascent: f32,
    row_height: f32,
}

fn metrics(id: FontId) -> Metrics {
    let f = font(id.face);
    let ascent = round_ui(f.ascent() * id.size);
    Metrics {
        ascent,
        row_height: ascent + round_ui(f.descent() * id.size) + round_ui(f.line_gap() * id.size),
    }
}

impl Fonts {
    pub(super) fn new(ppp: f32) -> Fonts {
        Fonts {
            ppp,
            frame: 0,
            galleys: HashMap::new(),
            glyphs: HashMap::new(),
            glyph_bytes: 0,
            system_advances: HashMap::new(),
        }
    }

    /// Forget layouts the last frame did not use, and all of them on a new scale.
    pub(super) fn begin_frame(&mut self, ppp: f32) {
        if ppp != self.ppp {
            *self = Fonts::new(ppp);
        }
        let frame = self.frame;
        self.galleys.retain(|_, (_, used)| *used == frame);
        self.frame += 1;
    }

    pub fn row_height(&self, font: &FontId) -> f32 {
        metrics(*font).row_height
    }

    pub fn layout_no_wrap(&mut self, text: String, font: FontId, color: Color32) -> Arc<Galley> {
        let format = TextFormat {
            font_id: font,
            color,
            ..Default::default()
        };
        self.layout_job(LayoutJob::single(text, format, f32::INFINITY))
    }

    pub fn layout_job(&mut self, job: LayoutJob) -> Arc<Galley> {
        if let Some((galley, used)) = self.galleys.get_mut(&job) {
            *used = self.frame;
            return galley.clone();
        }
        let galley = Arc::new(self.layout(job));
        self.galleys
            .insert(Arc::new(galley.job.clone()), (galley.clone(), self.frame));
        galley
    }

    fn round(&self, v: f32) -> f32 {
        (v * self.ppp).round() / self.ppp
    }

    fn layout(&mut self, mut job: LayoutJob) -> Galley {
        // The half point forgives rounding when the width came from this very text.
        let wrap_width = if job.wrap.max_width.is_finite() {
            job.wrap.max_width + 0.5
        } else {
            f32::INFINITY
        };
        let mut rows: Vec<Row> = Vec::new();
        let mut elided = false;
        let paragraphs = self.paragraphs(&job);
        for (glyphs, width, empty_height) in paragraphs {
            if rows.len() >= job.wrap.max_rows {
                elided = true;
                break;
            }
            if glyphs.is_empty() || width <= wrap_width {
                rows.push(Row {
                    min: pos2(0.0, 0.0),
                    size: vec2(width, if glyphs.is_empty() { empty_height } else { 0.0 }),
                    glyphs,
                });
            } else {
                elided |= break_lines(&glyphs, &job.wrap, wrap_width, &mut rows);
            }
        }
        if elided && let Some(row) = rows.last_mut() {
            self.end_with_ellipsis(&job, wrap_width, row);
        }
        if job.halign != Align::Min {
            for row in &mut rows {
                self.align_row(row, job.halign);
            }
        }

        let mut y = 0.0;
        let mut rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(0.0, 0.0));
        let mut least = job.first_row_min_height;
        for row in &mut rows {
            let height = row
                .glyphs
                .iter()
                .map(|g| g.line_height)
                .fold(row.size.y.max(least), f32::max);
            least = 0.0;
            row.min.y = y;
            row.size.y = self.round(height);
            // Smaller text beside bigger, and text in a taller line, sit at the bottom.
            for g in &mut row.glyphs {
                g.y = self.round(g.font_ascent + (row.size.y - g.line_height));
            }
            y = self.round(y + row.size.y);
            rect = rect.union(row.rect());
        }
        let overflowed = rect.width() > job.wrap.max_width + 1.0;
        rect = rect.round_ui();
        if !overflowed && job.wrap.max_width.is_finite() {
            let edge = rect.max.x.min(rect.min.x + job.wrap.max_width);
            rect.max.x = (edge * 32.0).floor() / 32.0;
        }
        job.text.shrink_to_fit();
        Galley { job, rows, rect }
    }

    /// Each line of the text as glyphs from x 0, with its width and its height if empty.
    fn paragraphs(&mut self, job: &LayoutJob) -> Vec<(Vec<Glyph>, f32, f32)> {
        let mut out = vec![(Vec::new(), 0.0, 0.0)];
        // The pen, in pixels.
        let mut pen = 0.0;
        let mut from = 0;
        for (section, s) in job.sections.iter().enumerate() {
            let text = &job.text[from..s.end];
            from = s.end;
            let m = metrics(s.format.font_id);
            let line_height = s.format.line_height.unwrap_or(m.row_height);
            let spacing = s.format.extra_letter_spacing * self.ppp;
            pen += s.leading_space * self.ppp;
            let px = s.format.font_id.size * self.ppp;
            let last = out.last_mut().expect("starts with one");
            if last.0.is_empty() {
                last.2 = line_height;
            }
            // The gap goes between letters, so not before the first of a line.
            let mut first = last.0.is_empty();
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    if job.one_line {
                        first = false;
                    } else {
                        out.last_mut().expect("starts with one").1 = pen / self.ppp;
                        out.push((Vec::new(), 0.0, line_height));
                        pen = 0.0;
                        first = true;
                    }
                }
                for run in self.shape(line, s.format.font_id.face, px) {
                    if !first {
                        pen += spacing;
                    }
                    first = false;
                    let (at, bin) = quarter_pixel(pen);
                    let mut glyph = Glyph {
                        ch: run.0,
                        x: at as f32 / self.ppp,
                        y: 0.0,
                        advance: run.2 / self.ppp,
                        line_height,
                        font_ascent: m.ascent,
                        section: section as u32,
                        source: run.1,
                        px,
                        bin,
                    };
                    let glyphs = &mut out.last_mut().expect("starts with one").0;
                    glyphs.push(glyph);
                    pen += run.2;
                    // The other letters of a ligature: nothing to draw, but places a
                    // caret can stand.
                    glyph.source = None;
                    glyph.advance = 0.0;
                    glyph.x = quarter_pixel(pen).0 as f32 / self.ppp;
                    for ch in run.3.chars() {
                        glyphs.push(Glyph { ch, ..glyph });
                    }
                }
            }
            out.last_mut().expect("starts with one").1 = pen / self.ppp;
        }
        out
    }

    /// The glyphs of a line: letter, picture, advance in pixels, and the rest of the
    /// letters it stands for.
    fn shape<'t>(
        &mut self,
        line: &'t str,
        face: Face,
        px: f32,
    ) -> Vec<(char, Option<Source>, f32, &'t str)> {
        let f = font(face);
        let mut out = Vec::new();
        let known = |c: char| f.glyph(c).is_some() || matches!(c, '\u{a0}' | '\t' | '\u{2011}');
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            if known(c) {
                let end = rest.find(|c| !known(c)).unwrap_or(rest.len());
                let (run, after) = rest.split_at(end);
                rest = after;
                let glyphs = f.shape(run, true, true);
                for (i, g) in glyphs.iter().enumerate() {
                    let to = glyphs.get(i + 1).map_or(run.len(), |n| n.at);
                    let mut chars = run[g.at..to].chars();
                    let ch = chars.next().unwrap_or(' ');
                    let mut advance = g.advance * px;
                    if ch == '\t' {
                        advance *= 4.0;
                    }
                    let source = Some(Source::Face(face, g.glyph));
                    out.push((ch, source, advance, chars.as_str()));
                }
            } else {
                rest = &rest[c.len_utf8()..];
                let advance = if c.is_control() || is_invisible(c) {
                    0.0
                } else {
                    *self
                        .system_advances
                        .entry((c, px.to_bits()))
                        .or_insert_with(|| {
                            crate::platform::glyph(c, px).map_or(px * 0.6, |g| g.advance)
                        })
                };
                let source = (advance > 0.0).then_some(Source::System(c));
                out.push((c, source, advance, ""));
            }
        }
        out
    }

    fn end_with_ellipsis(&mut self, job: &LayoutJob, wrap_width: f32, row: &mut Row) {
        loop {
            let last = row.glyphs.last().copied();
            let section = last.map_or(0, |g| g.section);
            let format = &job.sections[section as usize].format;
            let px = format.font_id.size * self.ppp;
            let (ch, source, advance, _) = self.shape("…", format.font_id.face, px)[0];
            let x = last.map_or(0.0, |g| g.max_x() + format.extra_letter_spacing);
            let advance = advance / self.ppp;
            if x + advance <= wrap_width || row.glyphs.is_empty() {
                let m = metrics(format.font_id);
                let (at, bin) = quarter_pixel(x * self.ppp);
                row.glyphs.push(Glyph {
                    ch,
                    x: at as f32 / self.ppp,
                    y: 0.0,
                    advance,
                    line_height: format.line_height.unwrap_or(m.row_height),
                    font_ascent: m.ascent,
                    section,
                    source,
                    px,
                    bin,
                });
                row.size.x = at as f32 / self.ppp + advance;
                return;
            }
            row.glyphs.pop();
        }
    }

    /// Puts x 0 at the middle or the right of the row, leaving out spaces at its ends.
    fn align_row(&self, row: &mut Row, halign: Align) {
        let space = |g: &&Glyph| g.ch.is_whitespace();
        if row.glyphs.is_empty() {
            return;
        }
        let mut from = row.glyphs.iter().take_while(space).count();
        let mut to = row.glyphs.len() - row.glyphs.iter().rev().take_while(space).count();
        if from == row.glyphs.len() {
            (from, to) = (0, row.glyphs.len());
        }
        let left = row.glyphs[from].x;
        let width = row.glyphs[to - 1].max_x() - left;
        for g in &mut row.glyphs {
            g.x = self.round(g.x - left);
        }
        row.min.x = self.round(match halign {
            Align::Min => 0.0,
            Align::Center => -width / 2.0,
            Align::Max => -width,
        });
        row.size.x = width;
    }

    /// The picture of a glyph, or None when there is nothing to draw.
    pub(super) fn image(&mut self, g: &Glyph) -> Option<Arc<GlyphImage>> {
        let key = GlyphKey(g.source?, g.px.to_bits(), g.bin);
        if let Some(image) = self.glyphs.get(&key) {
            return Some(image.clone());
        }
        let image = Arc::new(match key.0 {
            Source::Face(face, glyph) => outline_image(face, glyph, g.px, g.bin),
            Source::System(c) => crate::platform::glyph(c, g.px)
                .map(|s| GlyphImage {
                    left: s.left,
                    top: s.top,
                    width: s.width,
                    coverage: s.coverage,
                })
                .unwrap_or_default(),
        });
        self.glyph_bytes += image.coverage.len() + 64;
        if self.glyph_bytes > GLYPH_CACHE_BYTES {
            self.glyphs.clear();
            self.glyph_bytes = image.coverage.len() + 64;
        }
        self.glyphs.insert(key, image.clone());
        Some(image)
    }
}

/// Joiners, direction marks and variation selectors: they shape what is beside them.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
}

/// The whole pixel and the quarter of one nearest to `x`.
fn quarter_pixel(x: f32) -> (i32, u8) {
    let quarters = (x * 4.0 + 0.5).floor() as i32;
    (quarters.div_euclid(4), quarters.rem_euclid(4) as u8)
}

fn outline_image(face: Face, glyph: u16, px: f32, bin: u8) -> GlyphImage {
    let outline = font(face).outline(glyph);
    let to_px = Transform::translate(f32::from(bin) / 4.0, 0.0) * Transform::scale(px, px);
    let b = to_px.apply_rect(outline.bounds());
    let clip = IRect::round_out(b);
    let Some(raster) = Raster::new(&outline, &to_px, clip, FillRule::NonZero) else {
        return GlyphImage::default();
    };
    let r = raster.region;
    let width = r.width() as usize;
    let mut coverage = vec![0; r.area()];
    raster.scan(r.y0..r.y1, |x, y, n, c| {
        let at = (y - r.y0) as usize * width + (x - r.x0) as usize;
        match c {
            Cover::Flat(v) => coverage[at..at + n].fill(v),
            Cover::Mask(m) => coverage[at..at + n].copy_from_slice(m),
        }
    });
    // Light text on dark looks thin when its edges are mixed by plain coverage.
    for c in &mut coverage {
        let v = f32::from(*c) / 255.0;
        *c = ((2.0 * v - v * v) * 255.0).round() as u8;
    }
    GlyphImage {
        left: r.x0,
        top: r.y0,
        width,
        coverage,
    }
}

/// Splits one long line into rows. True when it ran out of rows to use.
fn break_lines(glyphs: &[Glyph], wrap: &TextWrapping, width: f32, rows: &mut Vec<Row>) -> bool {
    let mut push = |glyphs: &[Glyph], from: f32| {
        rows.push(Row {
            min: pos2(0.0, 0.0),
            size: vec2(glyphs.last().map_or(0.0, |g| g.max_x() - from), 0.0),
            glyphs: glyphs
                .iter()
                .map(|g| Glyph {
                    x: g.x - from,
                    ..*g
                })
                .collect(),
        });
        rows.len()
    };
    let mut candidates = Candidates::default();
    // Text that continues a line another label began starts part way along.
    let mut indent = glyphs[0].x;
    let (mut start, mut start_x) = (0, 0.0);
    for (i, g) in glyphs.iter().enumerate() {
        if width < g.max_x() - start_x {
            let used = if indent > 0.0 && !candidates.good(wrap.break_anywhere) {
                // Not even a word fits beside it: leave that row and start below.
                start_x += indent;
                indent = 0.0;
                push(&[], 0.0)
            } else if let Some(last) = candidates.best(wrap.break_anywhere) {
                let n = push(&glyphs[start..=last], start_x);
                start = last + 1;
                start_x = glyphs[start].x;
                candidates.forget_before(start);
                n
            } else {
                0
            };
            if used >= wrap.max_rows {
                return true;
            }
        }
        candidates.add(i, g.ch, glyphs.get(i + 1).map(|g| g.ch));
    }
    if start < glyphs.len() {
        push(&glyphs[start..], start_x);
    }
    false
}

/// The latest places a row could end, by how good each would be.
#[derive(Default)]
struct Candidates {
    word: Option<usize>,
    dash: Option<usize>,
    punctuation: Option<usize>,
    any: Option<usize>,
}

impl Candidates {
    fn add(&mut self, i: usize, c: char, next: Option<char>) {
        if (c.is_whitespace() && c != '\u{a0}') || is_cjk(c) || next.is_some_and(is_cjk) {
            self.word = Some(i);
        } else if c == '-' {
            self.dash = Some(i);
        } else if c.is_ascii_punctuation() {
            self.punctuation = Some(i);
        }
        self.any = Some(i);
    }
    fn good(&self, anywhere: bool) -> bool {
        if anywhere { self.any } else { self.word }.is_some()
    }
    fn best(&self, anywhere: bool) -> Option<usize> {
        if anywhere {
            return self.any;
        }
        self.word.or(self.dash).or(self.punctuation).or(self.any)
    }
    fn forget_before(&mut self, i: usize) {
        for c in [
            &mut self.word,
            &mut self.dash,
            &mut self.punctuation,
            &mut self.any,
        ] {
            *c = c.filter(|c| *c >= i);
        }
    }
}

/// Scripts written without spaces between words.
fn is_cjk(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(text: &str, width: f32) -> Arc<Galley> {
        let format = TextFormat::default();
        Fonts::new(2.0).layout_job(LayoutJob::single(text.to_owned(), format, width))
    }
    fn rows(g: &Galley) -> Vec<String> {
        let row = |r: &Row| r.glyphs.iter().map(|g| g.ch).collect();
        g.rows.iter().map(row).collect()
    }

    #[test]
    fn long_text_breaks_at_words_and_long_words_break_anywhere() {
        let g = lay("one two three four", 50.0);
        assert_eq!(rows(&g), ["one two ", "three ", "four"]);
        assert!(g.size().x <= 50.0);
        let g = lay("incomprehensibilities", 40.0);
        assert!(g.rows.len() > 2 && rows(&g).concat() == "incomprehensibilities");
    }

    #[test]
    fn cut_text_ends_in_an_ellipsis_inside_its_width() {
        let mut job = LayoutJob::single("a rather long name".into(), TextFormat::default(), 0.0);
        job.wrap = TextWrapping::truncate_at_width(50.0);
        let g = Fonts::new(1.0).layout_job(job);
        let shown = rows(&g);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].starts_with("a ra") && shown[0].ends_with('…'));
        assert!(g.size().x <= 50.5, "{:?}", g.size());
        // The whole string is still what the text says it is.
        assert_eq!(g.text(), "a rather long name");
    }

    #[test]
    fn a_caret_can_stand_inside_a_ligature_and_at_both_ends() {
        let g = lay("office", f32::INFINITY);
        assert_eq!(g.rows[0].glyphs.len(), 6, "one per letter");
        assert_eq!(g.caret_x(0), 0.0);
        assert_eq!(g.caret_at(-5.0), 0);
        assert_eq!(g.caret_at(1e6), 6);
        assert!((0..6).all(|i| g.caret_x(i) <= g.caret_x(i + 1)));
    }

    #[test]
    fn text_the_embedded_fonts_lack_still_takes_up_room() {
        let g = lay("日本", f32::INFINITY);
        assert!(g.size().x > 15.0, "{:?}", g.size());
    }

    #[test]
    fn the_glyph_cache_stays_within_its_limit() {
        let mut f = Fonts::new(2.0);
        for size in 20..120 {
            let id = FontId::new(size as f32, Face::Sans);
            let g = f.layout_no_wrap("ABCDEFGHIJKLMNOPQRSTUVWXYZ".into(), id, Color32::default());
            for glyph in &g.rows[0].glyphs {
                f.image(glyph);
            }
            assert!(f.glyph_bytes <= GLYPH_CACHE_BYTES);
        }
        assert!(f.glyphs.len() < 100 * 26, "nothing was ever dropped");
    }
}
