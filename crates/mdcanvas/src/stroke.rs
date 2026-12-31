//! Lines with width: a stroked path as an outline to fill.

use crate::path::{Path, Seg, cubic_at, curve_steps, end_of, quad_at};
use crate::vec::*;
use std::f32::consts::{FRAC_PI_4, PI};

/// How two segments of a stroke meet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Join {
    /// A sharp corner, cut off when it would reach more than this many half-widths out.
    Miter(f32),
    Round,
    Bevel,
}

/// How an open stroke ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cap {
    /// Square, right at the end point.
    #[default]
    Butt,
    Round,
    /// Square, half a width past the end point.
    Square,
}

/// The shape of a drawn line.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub join: Join,
    pub cap: Cap,
    /// Lengths drawn and skipped in turn; empty for an unbroken line. An odd count is
    /// used twice over, as in SVG.
    pub dash: Vec<f32>,
    /// How far into the dash pattern the line starts.
    pub dash_offset: f32,
}

impl Stroke {
    /// An unbroken line `width` across with sharp corners and square ends.
    pub fn new(width: f32) -> Stroke {
        Stroke {
            width,
            join: Join::Miter(4.0),
            cap: Cap::Butt,
            dash: Vec::new(),
            dash_offset: 0.0,
        }
    }
    /// A line with round corners and ends.
    pub fn round(width: f32) -> Stroke {
        Stroke {
            join: Join::Round,
            cap: Cap::Round,
            ..Stroke::new(width)
        }
    }
    pub fn join(self, join: Join) -> Stroke {
        Stroke { join, ..self }
    }
    pub fn cap(self, cap: Cap) -> Stroke {
        Stroke { cap, ..self }
    }
    /// Broken into dashes: lengths drawn and skipped in turn, starting `offset` into the pattern.
    pub fn dash(self, pattern: &[f32], offset: f32) -> Stroke {
        Stroke {
            dash: pattern.to_vec(),
            dash_offset: offset,
            ..self
        }
    }
}

/// A flattened contour. `smooth[i]`: the corner at point i is part of a curve.
#[derive(Clone, Debug, Default)]
struct Line {
    points: Vec<Vec2>,
    smooth: Vec<bool>,
    closed: bool,
}

impl Line {
    fn push(&mut self, p: Vec2, smooth: bool) {
        if self.points.last() != Some(&p) {
            self.points.push(p);
            self.smooth.push(smooth);
        }
    }
}

impl Path {
    /// The outline of this path drawn with `stroke`, for filling with
    /// [crate::FillRule::NonZero]. `tolerance` is how far it may stray from the truth.
    pub fn stroke(&self, stroke: &Stroke, tolerance: f32) -> Path {
        let h = stroke.width * 0.5;
        let mut out = Path::new();
        if !h.is_finite() || h <= 0.0 {
            return out;
        }
        let pattern = pattern_of(&stroke.dash);
        for line in lines(self, h, tolerance) {
            match &pattern {
                Some(p) => dashes(&line, p, stroke.dash_offset)
                    .iter()
                    .for_each(|d| outline(d, stroke, h, &mut out)),
                None => outline(&line, stroke, h, &mut out),
            }
        }
        out
    }
    /// The outline grown by `d` on every side (thinned when negative) with corners kept
    /// sharp: how letters are made bolder or lighter. Outer contours must run clockwise
    /// on the sheet, as fonts' and this crate's own shapes do; fill with
    /// [crate::FillRule::Positive].
    pub fn embolden(&self, d: f32, tolerance: f32) -> Path {
        let mut out = self.clone();
        if d != 0.0 {
            // A pen that writes over the edge adds half its width outside; written
            // backwards it takes the same away inside.
            let edge = closed(self).stroke(
                &Stroke::new(d.abs() * 2.0).join(Join::Miter(3.0)),
                tolerance,
            );
            out.append(&if d > 0.0 { edge } else { edge.reversed() });
        }
        out
    }
}

/// The path with every contour closed.
fn closed(p: &Path) -> Path {
    let mut out = Path::new();
    for (i, s) in p.segs.iter().enumerate() {
        if matches!(s, Seg::Move(_)) && i > 0 && !matches!(p.segs[i - 1], Seg::Close) {
            out.segs.push(Seg::Close);
        }
        out.segs.push(*s);
    }
    out.close();
    out
}

/// The dash pattern when it breaks the line at all.
fn pattern_of(dash: &[f32]) -> Option<Vec<f32>> {
    let total: f32 = dash.iter().sum();
    if !total.is_finite() || total <= 0.0 || dash.iter().any(|d| *d < 0.0) {
        return None;
    }
    let mut p = dash.to_vec();
    if p.len() % 2 == 1 {
        p.extend_from_slice(dash);
    }
    Some(p)
}

/// Flattens `path` finely enough that a line `h` out from it is still smooth.
fn lines(path: &Path, h: f32, tolerance: f32) -> Vec<Line> {
    // The turn at which a chord `h` out strays by the tolerance.
    let turn = 2.0 * f32::acos((1.0 - tolerance / h.max(tolerance)).clamp(0.0, 1.0)).max(0.02);
    let mut out: Vec<Line> = Vec::new();
    let mut line = Line::default();
    let mut at = Vec2::ZERO;
    for s in &path.segs {
        match *s {
            Seg::Move(p) => {
                out.push(std::mem::take(&mut line));
                line.push(p, false);
            }
            Seg::Close => {
                line.closed = true;
                let start = line.points.first().copied().unwrap_or(at);
                if line.points.len() > 1 && line.points.last() == Some(&start) {
                    line.points.pop();
                    line.smooth.pop();
                }
                out.push(std::mem::take(&mut line));
                at = start;
                continue;
            }
            _ if line.points.is_empty() => {
                line.push(at, false);
                add_curve(&mut line, at, s, tolerance, turn);
            }
            _ => add_curve(&mut line, at, s, tolerance, turn),
        }
        at = end_of(s);
    }
    out.push(line);
    out.retain(|l| !l.points.is_empty());
    out
}

fn add_curve(line: &mut Line, at: Vec2, s: &Seg, tolerance: f32, turn: f32) {
    let legs: &[Vec2] = match *s {
        Seg::Quad(c, p) => &[c - at, p - c],
        Seg::Cubic(a, b, p) => &[a - at, b - a, p - b],
        _ => return line.push(end_of(s), false),
    };
    let legs: Vec<Vec2> = legs
        .iter()
        .filter(|l| l.length_squared() > 0.0)
        .copied()
        .collect();
    let bend: f32 = legs
        .windows(2)
        .map(|w| f32::atan2(w[0].cross(w[1]), w[0].dot(w[1])).abs())
        .sum();
    // Equal steps do not turn equally; half as many again covers the usual unevenness,
    // and a sharper corner than expected still gets a round join.
    let n = curve_steps(at, s, tolerance)
        .max((bend / turn * 1.5).ceil() as usize)
        .clamp(1, 2048);
    for i in 1..n {
        let t = i as f32 / n as f32;
        let p = match *s {
            Seg::Quad(c, p) => quad_at(at, c, p, t),
            Seg::Cubic(a, b, p) => cubic_at(at, a, b, p, t),
            _ => return,
        };
        line.push(p, true);
    }
    line.push(end_of(s), false);
}

/// Cuts a line into its dashes. The dash that crosses the start of a closed line is kept whole.
fn dashes(line: &Line, pattern: &[f32], offset: f32) -> Vec<Line> {
    let total: f32 = pattern.iter().sum();
    let mut left = offset.rem_euclid(total);
    let mut k = 0;
    while left >= pattern[k] {
        left -= pattern[k];
        k = (k + 1) % pattern.len();
    }
    let mut left = pattern[k] - left;
    let first_on = k % 2 == 0;
    let mut out = Vec::new();
    let mut dash = Line::default();
    if first_on {
        dash.push(line.points[0], false);
    }
    let n = line.points.len();
    let segments = if line.closed { n } else { n - 1 };
    for i in 0..segments {
        let (a, b) = (line.points[i], line.points[(i + 1) % n]);
        let l = a.distance(b);
        let mut s = 0.0;
        while l - s > left {
            s += left;
            let p = a.lerp(b, s / l);
            if k % 2 == 0 {
                dash.push(p, false);
                if dash.points.len() == 1 {
                    // A dash of no length still shows its caps, pointing along the line.
                    dash.points.push(p + (b - a) * 1e-5);
                    dash.smooth.push(false);
                }
                out.push(std::mem::take(&mut dash));
            } else {
                dash.push(p, false);
            }
            k = (k + 1) % pattern.len();
            left = pattern[k];
            if out.len() > 100_000 {
                return out;
            }
        }
        left -= l - s;
        if k % 2 == 0 {
            dash.push(b, line.smooth[(i + 1) % n]);
        }
    }
    if dash.points.len() > 1 {
        if line.closed && first_on {
            match out.first_mut() {
                // The last dash runs on into the first.
                Some(first) => {
                    dash.points.extend_from_slice(&first.points[1..]);
                    dash.smooth.extend_from_slice(&first.smooth[1..]);
                    *first = dash;
                }
                None => out.push(line.clone()),
            }
        } else {
            out.push(dash);
        }
    }
    out
}

/// Adds the outline of one line to `out`, clockwise on the sheet.
fn outline(line: &Line, stroke: &Stroke, h: f32, out: &mut Path) {
    let n = line.points.len();
    if n < 2 {
        // A point shows only through its caps.
        let p = line.points[0];
        match stroke.cap {
            Cap::Butt => {}
            Cap::Round => {
                out.append(&Path::circle(p, h));
            }
            Cap::Square => {
                out.append(&Path::rect(p.x - h, p.y - h, 2.0 * h, 2.0 * h));
            }
        }
        return;
    }
    let back = Line {
        points: line.points.iter().rev().copied().collect(),
        smooth: line.smooth.iter().rev().copied().collect(),
        closed: line.closed,
    };
    if line.closed && n > 2 {
        side(line, stroke, h, out);
        out.close();
        side(&back, stroke, h, out);
        out.close();
    } else {
        side(line, stroke, h, out);
        cap(line, stroke, h, out);
        side(&back, stroke, h, out);
        cap(&back, stroke, h, out);
        out.close();
    }
}

/// The unit direction of segment `i`.
fn direction(line: &Line, i: usize) -> Vec2 {
    let n = line.points.len();
    (line.points[(i + 1) % n] - line.points[i]).normalize_or(Vec2::X)
}

/// The edge on the left hand of someone walking along the line (y down).
fn side(line: &Line, stroke: &Stroke, h: f32, out: &mut Path) {
    let n = line.points.len();
    let closed = line.closed && n > 2;
    let normal = |d: Vec2| -d.perp() * h;
    let mut d0 = if closed {
        direction(line, n - 1)
    } else {
        direction(line, 0)
    };
    if !closed {
        out.line_to(line.points[0] + normal(d0));
    }
    for i in if closed { 0..n } else { 1..n - 1 } {
        let d1 = direction(line, i);
        let p = line.points[i];
        let (a, b) = (normal(d0), normal(d1));
        let (turn, along) = (d0.cross(d1), d0.dot(d1));
        // Where the two edges cross: beyond the corner on the outside, before it inside.
        let corner = (a + b) / (1.0 + along).max(1e-6);
        if turn.abs() < 1e-6 && along > 0.0 {
            out.line_to(p + a);
        } else if turn < 0.0 {
            // This side is the inside of the bend.
            let reach = h * ((1.0 - along) / (1.0 + along).max(1e-6)).max(0.0).sqrt();
            let before = p.distance(line.points[(i + n - 1) % n]);
            let after = p.distance(line.points[(i + 1) % n]);
            if reach <= before && reach <= after {
                out.line_to(p + corner);
            } else {
                // Too tight for the edges to meet: go round by the middle, which adds up
                // to the plain overlap of the two segments.
                out.line_to(p + a).line_to(p).line_to(p + b);
            }
        } else if line.smooth[i] && along > 0.95 {
            out.line_to(p + corner);
        } else {
            match stroke.join {
                // 1 / cos(half the turn), squared.
                Join::Miter(limit)
                    if !line.smooth[i] && 2.0 / (1.0 + along).max(1e-6) <= limit * limit =>
                {
                    out.line_to(p + corner);
                }
                Join::Miter(_) | Join::Bevel if !line.smooth[i] => {
                    out.line_to(p + a).line_to(p + b);
                }
                _ => arc(p, a, f32::atan2(turn, along).rem_euclid(2.0 * PI), out),
            }
        }
        d0 = d1;
    }
    if !closed {
        out.line_to(line.points[n - 1] + normal(d0));
    }
}

/// The end of an open line, from its left edge round to its right.
fn cap(line: &Line, stroke: &Stroke, h: f32, out: &mut Path) {
    let n = line.points.len();
    let d = direction(line, n - 2);
    let (p, a) = (line.points[n - 1], -d.perp() * h);
    match stroke.cap {
        Cap::Butt => {}
        Cap::Round => arc(p, a, PI, out),
        Cap::Square => {
            out.line_to(p + a + d * h).line_to(p - a + d * h);
        }
    }
}

/// An arc about `c` from `c + a`, turning `angle` clockwise on the sheet.
fn arc(c: Vec2, a: Vec2, angle: f32, out: &mut Path) {
    out.line_to(c + a);
    let n = (angle / FRAC_PI_4 - 1e-3).ceil().max(1.0);
    let step = angle / n;
    let k = 4.0 / 3.0 * f32::tan(step / 4.0);
    let mut from = a;
    for i in 1..=n as usize {
        let to = a.rotate(step * i as f32);
        out.cubic_to(c + from + from.perp() * k, c + to - to.perp() * k, c + to);
        from = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FillRule;
    use crate::geom::{IRect, Transform};
    use crate::raster::{Cover, Raster};

    /// The area a path covers, by the scan converter.
    fn covered(p: &Path, rule: FillRule) -> f32 {
        let clip = IRect {
            x0: -200,
            y0: -200,
            x1: 400,
            y1: 400,
        };
        let mut sum = 0.0;
        if let Some(r) = Raster::new(p, &Transform::IDENTITY, clip, rule) {
            r.scan(clip.y0..clip.y1, |_, _, n, c| {
                sum += match c {
                    Cover::Flat(v) => v as f32 * n as f32,
                    Cover::Mask(m) => m.iter().map(|v| *v as f32).sum(),
                } / 255.0
            });
        }
        sum
    }
    fn stroked(d: &str, s: Stroke) -> f32 {
        covered(&Path::svg(d).unwrap().stroke(&s, 0.01), FillRule::NonZero)
    }
    fn near(a: f32, b: f32, within: f32) {
        assert!((a - b).abs() < within, "{a} is not {b}");
    }

    #[test]
    fn caps_add_their_ends() {
        near(stroked("M0 0H50", Stroke::new(10.0)), 500.0, 0.5);
        near(
            stroked("M0 0H50", Stroke::new(10.0).cap(Cap::Square)),
            600.0,
            0.5,
        );
        near(
            stroked("M0 0L30 40", Stroke::new(10.0).cap(Cap::Round)),
            500.0 + PI * 25.0,
            1.0,
        );
        near(stroked("M5 5L5 5", Stroke::round(10.0)), PI * 25.0, 0.5);
        near(stroked("M5 5L5 5", Stroke::new(10.0)), 0.0, 1e-6);
    }

    #[test]
    fn joins_fill_the_corner() {
        let right_angle = |j| stroked("M0 0H50V50", Stroke::new(10.0).join(j));
        near(right_angle(Join::Miter(4.0)), 1000.0, 0.7);
        near(right_angle(Join::Bevel), 1000.0 - 12.5, 0.7);
        near(
            right_angle(Join::Round),
            1000.0 - 25.0 + PI * 25.0 / 4.0,
            0.7,
        );
        // Too sharp for the limit: falls back to a bevel.
        let sharp = |j| stroked("M0 0L50 2L0 4", Stroke::new(4.0).join(j));
        near(sharp(Join::Miter(4.0)), sharp(Join::Bevel), 0.01);
        assert!(sharp(Join::Miter(100.0)) > sharp(Join::Bevel) + 20.0);
    }

    #[test]
    fn closed_shapes_have_an_inside() {
        near(
            stroked("M0 0H100V100H0Z", Stroke::new(10.0)),
            110.0 * 110.0 - 90.0 * 90.0,
            1.0,
        );
        near(
            covered(
                &Path::circle(vec2(50.0, 50.0), 80.0).stroke(&Stroke::new(12.0), 0.01),
                FillRule::NonZero,
            ),
            PI * (86.0 * 86.0 - 74.0 * 74.0),
            3.0,
        );
        // Either way round.
        near(
            covered(
                &Path::circle(vec2(50.0, 50.0), 80.0)
                    .reversed()
                    .stroke(&Stroke::new(12.0), 0.01),
                FillRule::NonZero,
            ),
            PI * 1920.0,
            3.0,
        );
    }

    #[test]
    fn a_fat_pen_on_a_tight_curve_has_no_holes() {
        // The pen is wider than the curve is round: the middle must still be filled.
        let p = Path::svg("M0 0C0 20 20 20 20 0")
            .unwrap()
            .stroke(&Stroke::new(40.0), 0.01);
        let clip = IRect {
            x0: 0,
            y0: 1,
            x1: 20,
            y1: 10,
        };
        let mut n = 0;
        Raster::new(&p, &Transform::IDENTITY, clip, FillRule::NonZero)
            .unwrap()
            .scan(1..10, |_, _, k, c| {
                assert!(
                    matches!(c, Cover::Flat(255))
                        || matches!(c, Cover::Mask(m) if m.iter().all(|v| *v > 250))
                );
                n += k;
            });
        assert_eq!(n, 180);
    }

    #[test]
    fn dashes_cover_their_share() {
        near(
            stroked("M0 0H100", Stroke::new(4.0).dash(&[10.0, 10.0], 0.0)),
            200.0,
            0.5,
        );
        near(
            stroked("M0 0H100", Stroke::new(4.0).dash(&[10.0], 5.0)),
            200.0,
            0.5,
        );
        near(
            stroked("M0 0H60V60H0Z", Stroke::new(4.0).dash(&[15.0, 5.0], 7.0)),
            240.0 * 0.75 * 4.0,
            13.0,
        );
        // Dots.
        near(
            stroked("M0 0H100", Stroke::round(4.0).dash(&[0.0, 10.0], 5.0)),
            10.0 * PI * 4.0,
            1.0,
        );
        // Nonsense patterns draw an unbroken line.
        near(
            stroked("M0 0H100", Stroke::new(4.0).dash(&[0.0, 0.0], 0.0)),
            400.0,
            0.5,
        );
        near(
            stroked("M0 0H100", Stroke::new(4.0).dash(&[-3.0, 5.0], 0.0)),
            400.0,
            0.5,
        );
    }

    #[test]
    fn emboldening_grows_and_shrinks() {
        let mut p = Path::rect(0.0, 0.0, 100.0, 100.0);
        p.append(&Path::rect(30.0, 30.0, 40.0, 40.0).reversed());
        near(
            covered(&p.embolden(5.0, 0.01), FillRule::Positive),
            110.0 * 110.0 - 30.0 * 30.0,
            1.0,
        );
        near(
            covered(&p.embolden(-5.0, 0.01), FillRule::Positive),
            90.0 * 90.0 - 50.0 * 50.0,
            1.0,
        );
        assert_eq!(p.embolden(0.0, 0.01), p);
    }
}
