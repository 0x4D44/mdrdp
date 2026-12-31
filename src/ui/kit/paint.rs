//! What a frame draws, and drawing it into pixels.

use super::geom::{Pos2, Rect, vec2};
use super::style::{Color32, CornerRadius, Stroke, StrokeKind};
use super::text::{Fonts, Galley};
use mdcanvas::{Cover, FillRule, IRect, Path, Raster, Transform, vec};
use std::sync::Arc;

/// A picture: straight RGBA, top row first.
#[derive(Debug, PartialEq, Eq)]
pub struct ColorImage {
    size: [usize; 2],
    rgba: Vec<u8>,
}

impl ColorImage {
    /// `rgba` must hold four bytes for every pixel.
    pub fn from_rgba_unmultiplied(size: [usize; 2], rgba: &[u8]) -> ColorImage {
        assert_eq!(
            size[0] * size[1] * 4,
            rgba.len(),
            "an image must match its size"
        );
        ColorImage {
            size,
            rgba: rgba.to_vec(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Shape {
    /// Holds a place for something only known once what goes over it is.
    Nothing,
    Rect {
        rect: Rect,
        radius: CornerRadius,
        fill: Color32,
        stroke: Stroke,
        kind: StrokeKind,
    },
    Circle {
        center: Pos2,
        radius: f32,
        fill: Color32,
        stroke: Stroke,
    },
    /// Straight across or straight down.
    Line {
        from: Pos2,
        to: Pos2,
        stroke: Stroke,
    },
    /// Joined points, filled as a shape or drawn along as a line.
    Points {
        points: Vec<Pos2>,
        fill: Color32,
        stroke: Stroke,
    },
    Text {
        pos: Pos2,
        galley: Arc<Galley>,
        /// How much of the galley's own colours shows: less in a disabled control.
        opacity: f32,
    },
    Image {
        rect: Rect,
        image: Arc<ColorImage>,
    },
}

impl PartialEq for Shape {
    fn eq(&self, other: &Shape) -> bool {
        use Shape::*;
        match (self, other) {
            (Nothing, Nothing) => true,
            (
                Rect {
                    rect,
                    radius,
                    fill,
                    stroke,
                    kind,
                },
                Rect {
                    rect: r,
                    radius: a,
                    fill: f,
                    stroke: s,
                    kind: k,
                },
            ) => (rect, radius, fill, stroke, kind) == (r, a, f, s, k),
            (
                Circle {
                    center,
                    radius,
                    fill,
                    stroke,
                },
                Circle {
                    center: c,
                    radius: r,
                    fill: f,
                    stroke: s,
                },
            ) => (center, radius, fill, stroke) == (c, r, f, s),
            (
                Line { from, to, stroke },
                Line {
                    from: f,
                    to: t,
                    stroke: s,
                },
            ) => (from, to, stroke) == (f, t, s),
            (
                Points {
                    points,
                    fill,
                    stroke,
                },
                Points {
                    points: p,
                    fill: f,
                    stroke: s,
                },
            ) => (points, fill, stroke) == (p, f, s),
            (
                Text {
                    pos,
                    galley,
                    opacity,
                },
                Text {
                    pos: p,
                    galley: g,
                    opacity: o,
                },
            ) => (pos, opacity) == (p, o) && (Arc::ptr_eq(galley, g) || galley == g),
            (Image { rect, image }, Image { rect: r, image: i }) => {
                rect == r && Arc::ptr_eq(image, i)
            }
            _ => false,
        }
    }
}

/// A shape and the rectangle it may show in.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Clipped {
    pub clip: Rect,
    pub shape: Shape,
}

impl Clipped {
    /// The box round everything it can mark.
    fn bounds(&self) -> Rect {
        let r = match &self.shape {
            Shape::Nothing => return Rect::NOTHING,
            Shape::Rect { rect, stroke, .. } => rect.expand(stroke.width),
            Shape::Circle {
                center,
                radius,
                stroke,
                ..
            } => Rect::from_center_size(*center, vec2(0.0, 0.0)).expand(radius + stroke.width),
            Shape::Line { from, to, stroke } => Rect::from_min_max(*from, *to).expand(stroke.width),
            Shape::Points { points, stroke, .. } => points
                .iter()
                .fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(*p, *p)))
                .expand(stroke.width * 2.0),
            // Letters lean out of their boxes a little.
            Shape::Text { pos, galley, .. } => galley.rect.translate(*pos - Pos2::ZERO).expand(8.0),
            Shape::Image { rect, .. } => *rect,
        };
        r.expand(1.0).intersect(self.clip)
    }
}

/// The part of the window that differs between two frames, in points. None: nothing does.
pub(super) fn damage(old: &[Clipped], new: &[Clipped]) -> Option<Rect> {
    let same = |(a, b): &(&Clipped, &Clipped)| a == b;
    let head = old.iter().zip(new).take_while(same).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(same)
        .count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    // Between them, pairs that still match in order have not changed either.
    let mut area = Rect::NOTHING;
    let paired = old.len() == new.len();
    for (i, s) in old.iter().enumerate() {
        if !(paired && *s == new[i]) {
            area = area.union(s.bounds());
        }
    }
    for (i, s) in new.iter().enumerate() {
        if !(paired && *s == old[i]) {
            area = area.union(s.bounds());
        }
    }
    area.is_positive().then_some(area)
}

/// A sheet of `0x00RRGGBB` pixels, as the presenter takes them.
pub struct Sheet<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
}

struct Brush<'a, 'b> {
    sheet: &'a mut Sheet<'b>,
    ppp: f32,
    clip: IRect,
}

/// Draws `shapes` over `ground` inside `area` (in points), leaving the rest alone.
pub(super) fn paint(
    shapes: &[Clipped],
    fonts: &mut Fonts,
    ppp: f32,
    ground: Color32,
    area: Rect,
    sheet: &mut Sheet<'_>,
) {
    let whole = IRect {
        x0: 0,
        y0: 0,
        x1: sheet.width as i32,
        y1: sheet.height as i32,
    };
    let area_px = mdcanvas::rect(
        area.min.x * ppp,
        area.min.y * ppp,
        area.width() * ppp,
        area.height() * ppp,
    );
    let area_px = IRect::round_out(area_px).intersect(whole);
    let mut brush = Brush {
        sheet,
        ppp,
        clip: area_px,
    };
    brush.fill(area_px, ground);
    for s in shapes {
        if s.clip.is_positive() {
            brush.clip = area_px.intersect(brush.pixels(s.clip));
            if brush.clip.area() > 0 {
                brush.shape(&s.shape, fonts);
            }
        }
    }
}

impl Brush<'_, '_> {
    fn round(&self, v: f32) -> f32 {
        (v * self.ppp).round().clamp(-1e6, 1e6)
    }
    /// The whole pixels nearest to a rectangle's edges.
    fn pixels(&self, r: Rect) -> IRect {
        IRect {
            x0: self.round(r.min.x) as i32,
            y0: self.round(r.min.y) as i32,
            x1: self.round(r.max.x) as i32,
            y1: self.round(r.max.y) as i32,
        }
    }
    /// A line's width in whole pixels; a hairline stays visible.
    fn line_width(&self, w: f32) -> f32 {
        (w * self.ppp).round().max(1.0)
    }

    fn shape(&mut self, shape: &Shape, fonts: &mut Fonts) {
        match shape {
            Shape::Nothing => {}
            Shape::Rect {
                rect,
                radius,
                fill,
                stroke,
                kind,
            } => self.rect(*rect, *radius, *fill, *stroke, *kind),
            Shape::Circle {
                center,
                radius,
                fill,
                stroke,
            } => {
                let c = vec::vec2(center.x * self.ppp, center.y * self.ppp);
                let r = radius * self.ppp;
                self.path(&Path::circle(c, r), *fill);
                if !stroke.is_empty() {
                    let half = stroke.width * self.ppp / 2.0;
                    self.path(&Path::ring(c, r + half, (r - half).max(0.0)), stroke.color);
                }
            }
            Shape::Line { from, to, stroke } => {
                let w = self.line_width(stroke.width);
                // Centred on the line, on whole pixels.
                let start = |v: f32| (v * self.ppp - w / 2.0 + 0.001).round();
                let (x, y) = (self.round(from.x), self.round(from.y));
                let r = if from.y == to.y {
                    let y = start(from.y);
                    [x, y, self.round(to.x), y + w]
                } else {
                    let x = start(from.x);
                    [x, y, x + w, self.round(to.y)]
                };
                let [x0, y0, x1, y1] = r.map(|v| v as i32);
                self.fill(IRect { x0, y0, x1, y1 }, stroke.color);
            }
            Shape::Points {
                points,
                fill,
                stroke,
            } => {
                let p: Vec<_> = points
                    .iter()
                    .map(|p| vec::vec2(p.x * self.ppp, p.y * self.ppp))
                    .collect();
                if fill.a() > 0 {
                    self.path(&Path::polygon(&p), *fill);
                }
                if !stroke.is_empty() {
                    let line = mdcanvas::Stroke::new(stroke.width * self.ppp);
                    self.path(&Path::polyline(&p).stroke(&line, 0.05), stroke.color);
                }
            }
            Shape::Text {
                pos,
                galley,
                opacity,
            } => self.text(*pos, galley, *opacity, fonts),
            Shape::Image { rect, image } => self.image(*rect, image),
        }
    }

    fn rect(
        &mut self,
        rect: Rect,
        radius: CornerRadius,
        fill: Color32,
        stroke: Stroke,
        kind: StrokeKind,
    ) {
        let mut r = self.pixels(rect);
        if r.area() == 0 {
            return;
        }
        let w = if stroke.is_empty() {
            0
        } else {
            self.line_width(stroke.width) as i32
        };
        let mut radii =
            [radius.nw, radius.ne, radius.se, radius.sw].map(|c| f32::from(c) * self.ppp);
        if kind == StrokeKind::Outside && w > 0 {
            r = r.grow(w);
            radii = radii.map(|c| if c > 0.0 { c + w as f32 } else { 0.0 });
        }
        let inner = r.grow(-w);
        if radii == [0.0; 4] {
            if w > 0 {
                let (x0, y0, x1, y1) = (r.x0, r.y0, r.x1, r.y1);
                let (iy0, iy1) = (inner.y0.min(y1), inner.y1.max(inner.y0.min(y1)));
                self.fill(
                    IRect {
                        x0,
                        y0,
                        x1,
                        y1: iy0,
                    },
                    stroke.color,
                );
                self.fill(
                    IRect {
                        x0,
                        y0: iy1,
                        x1,
                        y1,
                    },
                    stroke.color,
                );
                let (ix0, ix1) = (inner.x0.min(x1), inner.x1.max(inner.x0.min(x1)));
                self.fill(
                    IRect {
                        x0,
                        y0: iy0,
                        x1: ix0,
                        y1: iy1,
                    },
                    stroke.color,
                );
                self.fill(
                    IRect {
                        x0: ix1,
                        y0: iy0,
                        x1,
                        y1: iy1,
                    },
                    stroke.color,
                );
            }
            self.fill(inner, fill);
            return;
        }
        let outline = |r: IRect, radii| {
            let (x, y) = (r.x0 as f32, r.y0 as f32);
            Path::round_rect4(
                mdcanvas::rect(x, y, r.width() as f32, r.height() as f32),
                radii,
            )
        };
        let inner_radii = radii.map(|c| (c - w as f32).max(0.0));
        if w > 0 {
            let mut edge = outline(r, radii);
            // Under a solid fill the edge may run on beneath it, so that no seam shows
            // round the corners; otherwise cut the middle out.
            if fill.a() < 255 && inner.area() > 0 {
                edge.append(&outline(inner, inner_radii).reversed());
            }
            self.path(&edge, stroke.color);
        }
        if inner.area() > 0 {
            self.path(&outline(inner, inner_radii), fill);
        }
    }

    fn path(&mut self, path: &Path, color: Color32) {
        if color.a() == 0 {
            return;
        }
        let Some(raster) = Raster::new(path, &Transform::IDENTITY, self.clip, FillRule::NonZero)
        else {
            return;
        };
        let (pixels, width) = (&mut *self.sheet.pixels, self.sheet.width);
        raster.scan(raster.region.y0..raster.region.y1, |x, y, n, cover| {
            let at = y as usize * width + x as usize;
            let row = &mut pixels[at..at + n];
            match cover {
                Cover::Flat(255) if color.a() == 255 => row.fill(solid(color)),
                Cover::Flat(c) => row.iter_mut().for_each(|p| *p = mix(*p, color, c)),
                Cover::Mask(m) => {
                    for (p, c) in row.iter_mut().zip(m) {
                        *p = mix(*p, color, *c);
                    }
                }
            }
        });
    }

    fn fill(&mut self, r: IRect, color: Color32) {
        let r = r.intersect(self.clip);
        if r.area() == 0 || color.a() == 0 {
            return;
        }
        for y in r.y0..r.y1 {
            let at = y as usize * self.sheet.width;
            let row = &mut self.sheet.pixels[at + r.x0 as usize..at + r.x1 as usize];
            if color.a() == 255 {
                row.fill(solid(color));
            } else {
                row.iter_mut().for_each(|p| *p = mix(*p, color, 255));
            }
        }
    }

    fn text(&mut self, pos: Pos2, galley: &Galley, opacity: f32, fonts: &mut Fonts) {
        for row in &galley.rows {
            let x0 = self.round(pos.x) + self.round(row.min.x);
            let y0 = self.round(pos.y) + self.round(row.min.y);
            for g in &row.glyphs {
                let Some(image) = fonts.image(g) else {
                    continue;
                };
                if image.width == 0 {
                    continue;
                }
                let (dx, dy) = g.pen(self.ppp);
                let x = (x0 + dx) as i32 + image.left;
                let y = (y0 + dy) as i32 + image.top;
                let mut color = galley.color(g);
                if opacity < 1.0 {
                    color = color.gamma_multiply(opacity);
                }
                self.mask(x, y, image.width, &image.coverage, color);
            }
        }
    }

    fn mask(&mut self, x: i32, y: i32, width: usize, coverage: &[u8], color: Color32) {
        let c = self.clip;
        for (y, row) in (y..).zip(coverage.chunks_exact(width)) {
            if y < c.y0 || y >= c.y1 {
                continue;
            }
            let from = (c.x0 - x).clamp(0, width as i32);
            let to = (c.x1 - x).clamp(from, width as i32);
            let at = y as usize * self.sheet.width;
            for i in from..to {
                let cover = row[i as usize];
                if cover > 0 {
                    let p = &mut self.sheet.pixels[at + (x + i) as usize];
                    *p = mix(*p, color, cover);
                }
            }
        }
    }

    /// Each pixel is the average of the part of the picture it covers.
    fn image(&mut self, rect: Rect, image: &ColorImage) {
        let r = self.pixels(rect);
        let [w, h] = image.size;
        let (out_w, out_h) = (r.width() as usize, r.height() as usize);
        if w == 0 || h == 0 || out_w == 0 || out_h == 0 {
            return;
        }
        let span = |i: usize, n: usize, out: usize| {
            let from = i * n / out;
            from..((i + 1) * n).div_ceil(out).clamp(from + 1, n)
        };
        let seen = r.intersect(self.clip);
        for y in seen.y0..seen.y1 {
            for x in seen.x0..seen.x1 {
                let mut sum = [0u32; 4];
                let mut n = 0;
                for sy in span((y - r.y0) as usize, h, out_h) {
                    for sx in span((x - r.x0) as usize, w, out_w) {
                        let at = (sy * w + sx) * 4;
                        let p = &image.rgba[at..at + 4];
                        let a = u32::from(p[3]);
                        for (s, v) in sum.iter_mut().zip([p[0], p[1], p[2], 255]) {
                            *s += u32::from(v) * a;
                        }
                        n += 255;
                    }
                }
                let [r, g, b, a] = sum.map(|v| ((v + n / 2) / n) as u8);
                let p = &mut self.sheet.pixels[y as usize * self.sheet.width + x as usize];
                *p = mix(*p, Color32::from_rgba_premultiplied(r, g, b, a), 255);
            }
        }
    }
}

fn solid(c: Color32) -> u32 {
    u32::from_be_bytes([0, c.r(), c.g(), c.b()])
}

/// `color` laid over a pixel at `cover` of 255.
fn mix(under: u32, color: Color32, cover: u8) -> u32 {
    let cover = u32::from(cover);
    let keep = 255 * 255 - u32::from(color.a()) * cover;
    let [_, r, g, b] = under.to_be_bytes();
    let one = |over: u8, under: u8| {
        ((u32::from(over) * cover * 255 + u32::from(under) * keep + 255 * 255 / 2) / (255 * 255))
            .min(255) as u8
    };
    u32::from_be_bytes([0, one(color.r(), r), one(color.g(), g), one(color.b(), b)])
}

#[cfg(test)]
mod tests {
    use super::super::geom::pos2;
    use super::*;

    const RED: Color32 = Color32::from_rgb(200, 0, 0);
    const GROUND: Color32 = Color32::from_rgb(10, 20, 30);

    fn clipped(shape: Shape) -> Clipped {
        Clipped {
            clip: Rect::from_min_max(pos2(0.0, 0.0), pos2(32.0, 32.0)),
            shape,
        }
    }
    fn block(x: f32, fill: Color32) -> Clipped {
        clipped(Shape::Rect {
            rect: Rect::from_min_size(pos2(x, 4.0), vec2(8.0, 8.0)),
            radius: CornerRadius::same(2),
            fill,
            stroke: Stroke::new(1.0, Color32::from_rgb(0, 200, 0)),
            kind: StrokeKind::Inside,
        })
    }
    fn draw(shapes: &[Clipped], area: Option<Rect>, on: &mut Vec<u32>) {
        on.resize(64 * 64, 0x00FF_FFFF);
        let mut sheet = Sheet {
            pixels: on,
            width: 64,
            height: 64,
        };
        let area = area.unwrap_or(Rect::from_min_max(pos2(0.0, 0.0), pos2(32.0, 32.0)));
        paint(shapes, &mut Fonts::new(2.0), 2.0, GROUND, area, &mut sheet);
    }

    #[test]
    fn repainting_only_the_damage_gives_the_same_picture() {
        let circle = clipped(Shape::Circle {
            center: pos2(20.0, 20.0),
            radius: 6.0,
            fill: RED.gamma_multiply(0.5),
            stroke: Stroke::new(1.5, RED),
        });
        let old = [block(2.0, RED), circle.clone(), block(20.0, RED)];
        let new = [block(5.0, RED), circle, block(20.0, RED)];
        let area = damage(&old, &new).expect("one block moved");
        assert!(
            area.max.x < 16.0,
            "{area:?} takes in things that stayed put"
        );
        let (mut whole, mut patched) = (Vec::new(), Vec::new());
        draw(&new, None, &mut whole);
        draw(&old, None, &mut patched);
        assert_ne!(whole, patched);
        draw(&new, Some(area), &mut patched);
        assert_eq!(whole, patched);
        assert_eq!(damage(&new, &new.clone()), None);
    }

    #[test]
    fn half_covered_and_half_clear_mix_to_the_same_shade() {
        assert_eq!(mix(0, Color32::from_rgb(255, 255, 255), 255), 0x00FF_FFFF);
        assert_eq!(mix(0x0012_3456, RED, 0), 0x0012_3456);
        let faded = Color32::from_rgba_premultiplied(128, 128, 128, 128);
        assert_eq!(
            mix(0, faded, 255),
            mix(0, Color32::from_rgb(255, 255, 255), 128)
        );
    }

    #[test]
    fn a_picture_shrunk_is_averaged_and_clear_pixels_lend_no_colour() {
        // Two solid white pixels beside two clear ones that claim to be red.
        let rgba = [[255, 255, 255, 255], [255, 0, 0, 0]].repeat(2).concat();
        let image = Arc::new(ColorImage::from_rgba_unmultiplied([2, 2], &rgba));
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(0.5, 0.5));
        let mut on = Vec::new();
        draw(&[clipped(Shape::Image { rect, image })], None, &mut on);
        let [_, r, g, b] = on[0].to_be_bytes();
        assert_eq!(
            (r, g, b),
            (133, 138, 143),
            "halfway from the ground to white"
        );
    }

    #[test]
    fn a_hairline_is_one_crisp_row_of_pixels() {
        let line = clipped(Shape::Line {
            from: pos2(0.0, 5.0),
            to: pos2(10.0, 5.0),
            stroke: Stroke::new(0.2, RED),
        });
        let mut on = Vec::new();
        draw(&[line], None, &mut on);
        let marked: Vec<_> = (0..64)
            .filter(|y| on[y * 64 + 4] != solid(GROUND))
            .collect();
        assert_eq!(marked.len(), 1);
        assert_eq!(on[marked[0] * 64 + 4], solid(RED));
    }
}
