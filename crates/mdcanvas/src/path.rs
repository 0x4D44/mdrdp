//! Paths: outlines made of lines, quadratic and cubic curves and arcs.

use crate::geom::{Rect, Transform};
use crate::vec::*;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::fmt;

/// One step of a [Path], drawn from wherever the last one ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// Starts a new contour.
    Move(Vec2),
    Line(Vec2),
    /// A quadratic curve: control point, end.
    Quad(Vec2, Vec2),
    /// A cubic curve: two control points, end.
    Cubic(Vec2, Vec2, Vec2),
    /// Back to the start of the contour in a straight line.
    Close,
}

/// An outline to fill, stroke or clip with. Contours that are not closed are closed
/// by a straight line when filled.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub segs: Vec<Seg>,
}

const MAX_ARC_SEGMENTS: usize = 8192;

fn arc_segments(span: f32) -> usize {
    if !span.is_finite() {
        return 1;
    }
    (span.abs() / FRAC_PI_4 - 1e-3)
        .ceil()
        .max(1.0)
        .min(MAX_ARC_SEGMENTS as f32) as usize
}

/// Why SVG path data could not be read: where, and what was wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgError {
    /// Byte offset into the text.
    pub at: usize,
    pub what: &'static str,
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "path data at byte {}: {}", self.at, self.what)
    }
}
impl std::error::Error for SvgError {}

/// A contour flattened to points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polyline {
    pub points: Vec<Vec2>,
    /// The last point joins the first (which is not repeated).
    pub closed: bool,
}

impl Path {
    pub fn new() -> Path {
        Path::default()
    }
    /// A path drawn by `f`, for use inside an expression.
    pub fn build(f: impl FnOnce(&mut Path)) -> Path {
        let mut p = Path::new();
        f(&mut p);
        p
    }
    /// Reads SVG path data (the `d` attribute): every command, absolute and relative.
    pub fn svg(d: &str) -> Result<Path, SvgError> {
        Svg {
            text: d.as_bytes(),
            at: 0,
        }
        .path()
    }

    // ---- shapes ----

    pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Path {
        Path::polygon(&[
            vec2(x, y),
            vec2(x + w, y),
            vec2(x + w, y + h),
            vec2(x, y + h),
        ])
    }
    /// A rectangle with all corners rounded to radius `r` (cut down to fit).
    pub fn round_rect(r: Rect, radius: f32) -> Path {
        Path::round_rect4(r, [radius; 4])
    }
    /// A rectangle with its own radius for each corner: top left, top right, bottom right, bottom left.
    pub fn round_rect4(r: Rect, radii: [f32; 4]) -> Path {
        let limit = r.w.min(r.h).max(0.0) * 0.5;
        let [a, b, c, d] = radii.map(|v| v.clamp(0.0, limit));
        Path::build(|p| {
            p.move_to(vec2(r.x + a, r.y))
                .line_to(vec2(r.right() - b, r.y));
            p.arc(vec2(r.right() - b, r.y + b), b, -FRAC_PI_2, 0.0);
            p.arc(vec2(r.right() - c, r.bottom() - c), c, 0.0, FRAC_PI_2);
            p.arc(vec2(r.x + d, r.bottom() - d), d, FRAC_PI_2, PI);
            p.arc(vec2(r.x + a, r.y + a), a, PI, PI + FRAC_PI_2).close();
        })
    }
    pub fn circle(c: Vec2, r: f32) -> Path {
        Path::ellipse(c, r, r)
    }
    pub fn ellipse(c: Vec2, rx: f32, ry: f32) -> Path {
        Path::build(|p| {
            p.arc(Vec2::ZERO, 1.0, 0.0, TAU).close();
        })
        .transform(&(Transform::translate(c.x, c.y) * Transform::scale(rx, ry)))
    }
    /// The band between two circles, wound so that every fill rule leaves the middle open.
    pub fn ring(c: Vec2, outer: f32, inner: f32) -> Path {
        let mut p = Path::circle(c, outer);
        p.append(&Path::circle(c, inner).reversed());
        p
    }
    /// A slice of a disc between two angles (radians, clockwise from +x).
    pub fn pie(c: Vec2, r: f32, from: f32, to: f32) -> Path {
        Path::build(|p| {
            p.move_to(c).arc(c, r, from, to).close();
        })
    }
    /// A slice of a ring between two angles (radians, clockwise from +x).
    pub fn ring_segment(c: Vec2, outer: f32, inner: f32, from: f32, to: f32) -> Path {
        Path::build(|p| {
            p.arc(c, outer, from, to).arc(c, inner, to, from).close();
        })
    }
    /// A closed shape through `points` in straight lines.
    pub fn polygon(points: &[Vec2]) -> Path {
        let mut p = Path::polyline(points);
        p.close();
        p
    }
    /// An open line through `points`.
    pub fn polyline(points: &[Vec2]) -> Path {
        Path {
            segs: points
                .iter()
                .enumerate()
                .map(|(i, &v)| if i == 0 { Seg::Move(v) } else { Seg::Line(v) })
                .collect(),
        }
    }
    pub fn line(a: Vec2, b: Vec2) -> Path {
        Path::polyline(&[a, b])
    }
    /// A regular polygon of `n` sides with its first corner straight up, turned by `turn` radians.
    pub fn regular(c: Vec2, r: f32, n: usize, turn: f32) -> Path {
        let corner = |i| c + Vec2::from_angle(-FRAC_PI_2 + turn + TAU * i as f32 / n as f32) * r;
        Path::polygon(&(0..n).map(corner).collect::<Vec<_>>())
    }
    /// A star of `n` points with its first point straight up, turned by `turn` radians.
    pub fn star(c: Vec2, outer: f32, inner: f32, n: usize, turn: f32) -> Path {
        let corner = |i| {
            c + Vec2::from_angle(-FRAC_PI_2 + turn + PI * i as f32 / n as f32)
                * if i % 2 == 0 { outer } else { inner }
        };
        Path::polygon(&(0..n * 2).map(corner).collect::<Vec<_>>())
    }
    /// A smooth curve through every point (centripetal in spirit: no overshoot between
    /// evenly spaced points). `tension` 0 is loose, 1 gives straight lines.
    pub fn smooth(points: &[Vec2], closed: bool, tension: f32) -> Path {
        let n = points.len();
        if n < 3 {
            return Path::polyline(points);
        }
        let at = |i: isize| {
            if closed {
                points[i.rem_euclid(n as isize) as usize]
            } else {
                points[i.clamp(0, n as isize - 1) as usize]
            }
        };
        let k = (1.0 - tension) / 6.0;
        Path::build(|p| {
            p.move_to(points[0]);
            for i in 0..if closed { n } else { n - 1 } as isize {
                let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
                // Handles no longer than a third of the chord keep uneven spacing from looping.
                let limit = b.distance(c) / 3.0;
                let hold = |v: Vec2| {
                    if v.length() > limit {
                        v.normalize() * limit
                    } else {
                        v
                    }
                };
                p.cubic_to(b + hold((c - a) * k), c - hold((d - b) * k), c);
            }
            if closed {
                p.close();
            }
        })
    }

    // ---- drawing step by step ----

    pub fn move_to(&mut self, p: Vec2) -> &mut Path {
        self.segs.push(Seg::Move(p));
        self
    }
    /// A straight line to `p`; starts the contour there when none is open.
    pub fn line_to(&mut self, p: Vec2) -> &mut Path {
        let s = if self.needs_start() {
            Seg::Move(p)
        } else {
            Seg::Line(p)
        };
        self.segs.push(s);
        self
    }
    pub fn quad_to(&mut self, c: Vec2, p: Vec2) -> &mut Path {
        self.start_at(c);
        self.segs.push(Seg::Quad(c, p));
        self
    }
    pub fn cubic_to(&mut self, c1: Vec2, c2: Vec2, p: Vec2) -> &mut Path {
        self.start_at(c1);
        self.segs.push(Seg::Cubic(c1, c2, p));
        self
    }
    /// Closes the contour with a straight line to its start.
    pub fn close(&mut self) -> &mut Path {
        if !self.needs_start() {
            self.segs.push(Seg::Close);
        }
        self
    }
    /// An arc of a circle from angle `from` to `to` (radians, from +x towards +y, so
    /// clockwise on the sheet), joined by a line from the current point if there is one.
    pub fn arc(&mut self, c: Vec2, r: f32, from: f32, to: f32) -> &mut Path {
        let span = to - from;
        if !c.is_finite()
            || !r.is_finite()
            || !from.is_finite()
            || !to.is_finite()
            || !span.is_finite()
        {
            return self;
        }
        // Eighths of a turn keep the cubic within 4e-6 of the true circle.
        let n = arc_segments(span);
        let step = span / n as f32;
        let k = 4.0 / 3.0 * f32::tan(step / 4.0) * r;
        let mut a = Vec2::from_angle(from);
        self.line_to(c + a * r);
        for i in 1..=n {
            let b = Vec2::from_angle(if i == n { to } else { from + step * i as f32 });
            self.cubic_to(
                c + a * r + a.perp() * k,
                c + b * r - b.perp() * k,
                c + b * r,
            );
            a = b;
        }
        self
    }
    /// The SVG elliptical arc: radii, their turn in radians, and which of the four arcs to take.
    pub fn arc_to(
        &mut self,
        radii: Vec2,
        turn: f32,
        large: bool,
        sweep: bool,
        to: Vec2,
    ) -> &mut Path {
        let Some(from) = self.current() else {
            return self.move_to(to);
        };
        let r = radii.abs();
        if from == to {
            return self;
        }
        if !(r.x > 0.0 && r.y > 0.0) {
            return self.line_to(to);
        }
        // Work in a frame where the ellipse is a unit circle.
        let frame = Transform::rotate(turn) * Transform::scale(r.x, r.y);
        let Some(inverse) = frame.inverse() else {
            return self.line_to(to);
        };
        let (a, b) = (inverse.apply(from), inverse.apply(to));
        let (mid, half) = ((a + b) * 0.5, (b - a) * 0.5);
        let h2 = half.length_squared();
        // Radii too small to reach are scaled up until they just do.
        let grow = h2.sqrt().max(1.0);
        let height = (1.0 / h2 * grow * grow - 1.0).max(0.0).sqrt();
        let centre = mid + half.perp() * if large == sweep { -height } else { height };
        let (u, v) = (a - centre, b - centre);
        let from_angle = f32::atan2(u.y, u.x);
        let mut span = f32::atan2(v.y, v.x) - from_angle;
        if sweep && span < 0.0 {
            span += TAU;
        } else if !sweep && span > 0.0 {
            span -= TAU;
        }
        let mut unit = Path::new();
        unit.arc(centre, u.length(), from_angle, from_angle + span);
        let n = unit.segs.len();
        for (i, s) in unit.segs.into_iter().enumerate().skip(1) {
            match map_seg(s, |p| frame.apply(p)) {
                Seg::Cubic(c1, c2, p) => self.cubic_to(c1, c2, if i == n - 1 { to } else { p }),
                _ => self,
            };
        }
        self
    }

    fn needs_start(&self) -> bool {
        matches!(self.segs.last(), None | Some(Seg::Close))
    }
    fn start_at(&mut self, p: Vec2) {
        if self.needs_start() {
            let p = if self.segs.is_empty() {
                p
            } else {
                self.current().unwrap_or(p)
            };
            self.segs.push(Seg::Move(p));
        }
    }
    /// Where the next segment starts.
    pub fn current(&self) -> Option<Vec2> {
        match *self.segs.last()? {
            Seg::Move(p) | Seg::Line(p) | Seg::Quad(_, p) | Seg::Cubic(_, _, p) => Some(p),
            Seg::Close => self
                .segs
                .iter()
                .rev()
                .find_map(|s| if let Seg::Move(p) = s { Some(*p) } else { None }),
        }
    }

    // ---- whole paths ----

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }
    /// Adds every contour of `other`.
    pub fn append(&mut self, other: &Path) -> &mut Path {
        self.segs.extend_from_slice(&other.segs);
        self
    }
    /// Adds every contour of `other` after `t`.
    pub fn append_at(&mut self, other: &Path, t: &Transform) -> &mut Path {
        self.segs
            .extend(other.segs.iter().map(|s| map_seg(*s, |p| t.apply(p))));
        self
    }
    pub fn transform(&self, t: &Transform) -> Path {
        self.map(|p| t.apply(p))
    }
    pub fn translate(&self, x: f32, y: f32) -> Path {
        self.map(|p| p + vec2(x, y))
    }
    /// Every point, control points included, put through `f`. For bends and waves;
    /// curves stay curves, so flatten first if `f` is far from affine.
    pub fn map(&self, f: impl Fn(Vec2) -> Vec2) -> Path {
        Path {
            segs: self.segs.iter().map(|s| map_seg(*s, &f)).collect(),
        }
    }
    /// The same outline drawn the other way round.
    pub fn reversed(&self) -> Path {
        let mut out = Path::new();
        for (segs, closed) in self.contours() {
            let mut ends: Vec<Vec2> = Vec::with_capacity(segs.len());
            for s in segs {
                ends.push(end_of(s));
            }
            out.segs.push(Seg::Move(ends[ends.len() - 1]));
            for i in (1..segs.len()).rev() {
                let to = ends[i - 1];
                out.segs.push(match segs[i] {
                    Seg::Quad(c, _) => Seg::Quad(c, to),
                    Seg::Cubic(a, b, _) => Seg::Cubic(b, a, to),
                    _ => Seg::Line(to),
                });
            }
            if closed {
                out.segs.push(Seg::Close);
            }
        }
        out
    }
    /// Each contour's segments, starting with its `Move`, without the `Close`; and whether it was closed.
    fn contours(&self) -> impl Iterator<Item = (&[Seg], bool)> {
        self.segs
            .split_inclusive(|s| matches!(s, Seg::Close))
            .flat_map(|run| {
                let closed = matches!(run.last(), Some(Seg::Close));
                let body = &run[..run.len() - closed as usize];
                let mut starts: Vec<usize> = (0..body.len())
                    .filter(|&i| matches!(body[i], Seg::Move(_)))
                    .collect();
                starts.push(body.len());
                let last = starts.len().saturating_sub(2);
                starts
                    .windows(2)
                    .map(|w| (w[0], w[1]))
                    .enumerate()
                    .map(|(i, (a, b))| (&body[a..b], closed && i == last))
                    .collect::<Vec<_>>()
            })
    }
    /// The exact box round the outline; an empty rectangle at the origin for an empty path.
    pub fn bounds(&self) -> Rect {
        let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        let mut add = |p: Vec2| {
            lo = lo.min(p);
            hi = hi.max(p);
        };
        let mut at = Vec2::ZERO;
        for s in &self.segs {
            match *s {
                Seg::Close => continue,
                Seg::Move(p) | Seg::Line(p) => add(p),
                Seg::Quad(c, p) => {
                    add(p);
                    for k in 0..2 {
                        let d = at[k] - 2.0 * c[k] + p[k];
                        let t = (at[k] - c[k]) / d;
                        if t > 0.0 && t < 1.0 {
                            add(quad_at(at, c, p, t));
                        }
                    }
                }
                Seg::Cubic(c1, c2, p) => {
                    add(p);
                    for k in 0..2 {
                        let (a, b, c) = (
                            p[k] - 3.0 * c2[k] + 3.0 * c1[k] - at[k],
                            2.0 * (c2[k] - 2.0 * c1[k] + at[k]),
                            c1[k] - at[k],
                        );
                        let disc = b * b - 4.0 * a * c;
                        if disc < 0.0 {
                            continue;
                        }
                        // The form that keeps its digits when a is near zero.
                        let q = -0.5 * (b + disc.sqrt().copysign(b));
                        for t in [q / a, c / q] {
                            if t > 0.0 && t < 1.0 {
                                add(cubic_at(at, c1, c2, p, t));
                            }
                        }
                    }
                }
            }
            at = end_of(s);
        }
        if lo.x > hi.x {
            Rect::default()
        } else {
            Rect::from_corners(lo, hi)
        }
    }
    /// The outline as points no further than `tolerance` from the true curves.
    pub fn flatten(&self, tolerance: f32) -> Vec<Polyline> {
        let mut out = Vec::new();
        for (segs, closed) in self.contours() {
            let mut points = Vec::with_capacity(segs.len() * 2);
            let mut at = Vec2::ZERO;
            for s in segs {
                match *s {
                    Seg::Move(p) | Seg::Line(p) => points.push(p),
                    _ => flatten_curve(at, *s, tolerance, &mut |p| points.push(p)),
                }
                at = end_of(s);
            }
            if closed && points.len() > 1 && points[0] == points[points.len() - 1] {
                points.pop();
            }
            out.push(Polyline { points, closed });
        }
        out
    }
    /// The length of the outline (to about one part in a thousand).
    pub fn length(&self) -> f32 {
        let b = self.bounds();
        self.flatten((b.w + b.h) * 2e-4 + 1e-6)
            .iter()
            .map(Polyline::length)
            .sum()
    }
    /// Every contour kept from `from` to `to` along the whole path's length: a part-drawn line.
    pub fn trim(&self, from: f32, to: f32) -> Path {
        let b = self.bounds();
        let mut out = Path::new();
        let mut at = 0.0;
        for line in self.flatten((b.w + b.h) * 1e-4 + 1e-6) {
            let n = line.points.len();
            let mut drawing = false;
            for i in 0..if line.closed { n } else { n.saturating_sub(1) } {
                let (p, q) = (line.points[i], line.points[(i + 1) % n]);
                let l = p.distance(q);
                let (a, b) = (((from - at) / l).max(0.0), ((to - at) / l).min(1.0));
                if l > 0.0 && a < b {
                    if !drawing {
                        out.move_to(p.lerp(q, a));
                    }
                    out.line_to(p.lerp(q, b));
                }
                drawing = l > 0.0 && a < b && b >= 1.0;
                at += l;
            }
        }
        out
    }
}

impl Polyline {
    pub fn length(&self) -> f32 {
        let open: f32 = self.points.windows(2).map(|w| w[0].distance(w[1])).sum();
        match (self.closed, self.points.first(), self.points.last()) {
            (true, Some(a), Some(b)) => open + a.distance(*b),
            _ => open,
        }
    }
    /// The point `s` along the line and the unit direction there; past either end the
    /// line runs straight on.
    pub fn at(&self, s: f32) -> (Vec2, Vec2) {
        let n = self.points.len();
        if n < 2 {
            return (
                self.points.first().copied().unwrap_or_default() + Vec2::X * s,
                Vec2::X,
            );
        }
        let mut left = s;
        let count = if self.closed { n } else { n - 1 };
        let mut last = (self.points[0], Vec2::X, 0.0);
        for i in 0..count {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let l = a.distance(b);
            if l <= 0.0 {
                continue;
            }
            last = (a, (b - a) / l, left);
            if left < l {
                break;
            }
            left -= l;
        }
        (last.0 + last.1 * last.2, last.1)
    }
}

pub(crate) fn end_of(s: &Seg) -> Vec2 {
    match *s {
        Seg::Move(p) | Seg::Line(p) | Seg::Quad(_, p) | Seg::Cubic(_, _, p) => p,
        Seg::Close => Vec2::ZERO,
    }
}

pub(crate) fn map_seg(s: Seg, mut f: impl FnMut(Vec2) -> Vec2) -> Seg {
    match s {
        Seg::Move(p) => Seg::Move(f(p)),
        Seg::Line(p) => Seg::Line(f(p)),
        Seg::Quad(c, p) => Seg::Quad(f(c), f(p)),
        Seg::Cubic(a, b, p) => Seg::Cubic(f(a), f(b), f(p)),
        Seg::Close => Seg::Close,
    }
}

pub(crate) fn quad_at(a: Vec2, c: Vec2, b: Vec2, t: f32) -> Vec2 {
    let u = 1.0 - t;
    a * (u * u) + c * (2.0 * u * t) + b * (t * t)
}

pub(crate) fn cubic_at(a: Vec2, c1: Vec2, c2: Vec2, b: Vec2, t: f32) -> Vec2 {
    let u = 1.0 - t;
    a * (u * u * u) + c1 * (3.0 * u * u * t) + c2 * (3.0 * u * t * t) + b * (t * t * t)
}

/// How many equal steps keep the chords of a curve within `tolerance`: a chord over a
/// step h strays at most h² |f''| / 8.
pub(crate) fn curve_steps(from: Vec2, s: &Seg, tolerance: f32) -> usize {
    let bend = match *s {
        Seg::Quad(c, p) => (from - c * 2.0 + p).length() * 0.25,
        Seg::Cubic(a, b, p) => {
            (from - a * 2.0 + b)
                .length()
                .max((a - b * 2.0 + p).length())
                * 0.75
        }
        _ => return 1,
    };
    ((bend / tolerance).sqrt().ceil() as usize).clamp(1, 1024)
}

pub(crate) fn flatten_curve(from: Vec2, s: Seg, tolerance: f32, emit: &mut impl FnMut(Vec2)) {
    let n = curve_steps(from, &s, tolerance);
    for i in 1..n {
        let t = i as f32 / n as f32;
        emit(match s {
            Seg::Quad(c, p) => quad_at(from, c, p, t),
            Seg::Cubic(a, b, p) => cubic_at(from, a, b, p, t),
            _ => return,
        });
    }
    emit(end_of(&s));
}

/// Reader of SVG path data.
struct Svg<'a> {
    text: &'a [u8],
    at: usize,
}

impl Svg<'_> {
    fn error(&self, what: &'static str) -> SvgError {
        SvgError { at: self.at, what }
    }
    fn skip(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.at += 1;
        }
    }
    fn number(&mut self) -> Result<f32, SvgError> {
        self.skip();
        let start = self.at;
        let digits = |s: &mut Self| {
            let from = s.at;
            while s.text.get(s.at).is_some_and(u8::is_ascii_digit) {
                s.at += 1;
            }
            s.at - from
        };
        if matches!(self.text.get(self.at), Some(b'+' | b'-')) {
            self.at += 1;
        }
        let mut n = digits(self);
        if self.text.get(self.at) == Some(&b'.') {
            self.at += 1;
            n += digits(self);
        }
        if n > 0 && matches!(self.text.get(self.at), Some(b'e' | b'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.text.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if digits(self) == 0 {
                self.at = mark;
            }
        }
        let value = std::str::from_utf8(&self.text[start..self.at])
            .ok()
            .and_then(|t| t.parse::<f32>().ok());
        value.filter(|v| n > 0 && v.is_finite()).ok_or(SvgError {
            at: start,
            what: "expected a number",
        })
    }
    fn point(&mut self, base: Vec2) -> Result<Vec2, SvgError> {
        Ok(base + vec2(self.number()?, self.number()?))
    }
    /// Arc flags may run together with what follows, `a1 1 0 01.5.5`.
    fn flag(&mut self) -> Result<bool, SvgError> {
        self.skip();
        let v = match self.text.get(self.at) {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return Err(self.error("expected an arc flag, 0 or 1")),
        };
        self.at += 1;
        Ok(v)
    }
    fn path(mut self) -> Result<Path, SvgError> {
        let mut p = Path::new();
        let mut cmd = 0u8;
        // The last control point, for the smooth commands S and T.
        let mut handle: Option<(u8, Vec2)> = None;
        loop {
            self.skip();
            let Some(&c) = self.text.get(self.at) else {
                return Ok(p);
            };
            if c.is_ascii_alphabetic() {
                cmd = c;
                self.at += 1;
                if !b"MmZzLlHhVvCcSsQqTtAa".contains(&c) {
                    self.at -= 1;
                    return Err(self.error("unknown command"));
                }
            } else if cmd == 0 || matches!(cmd, b'Z' | b'z') {
                return Err(self.error("expected a command letter"));
            }
            if p.is_empty() && !matches!(cmd, b'M' | b'm') {
                return Err(self.error("path data starts with M"));
            }
            let at = p.current().unwrap_or(Vec2::ZERO);
            let base = if cmd.is_ascii_lowercase() {
                at
            } else {
                Vec2::ZERO
            };
            let mirrored = |kind: u8| {
                handle
                    .filter(|h| h.0 == kind)
                    .map_or(at, |h| at * 2.0 - h.1)
            };
            let mut next = None;
            match cmd.to_ascii_uppercase() {
                b'M' => {
                    let v = self.point(base)?;
                    p.move_to(v);
                    // Further pairs after a move are lines.
                    cmd = if cmd == b'm' { b'l' } else { b'L' };
                }
                b'Z' => {
                    p.close();
                }
                b'L' => {
                    let v = self.point(base)?;
                    p.start_at(at);
                    p.line_to(v);
                }
                b'H' => {
                    let v = vec2(self.number()? + base.x, at.y);
                    p.start_at(at);
                    p.line_to(v);
                }
                b'V' => {
                    let v = vec2(at.x, self.number()? + base.y);
                    p.start_at(at);
                    p.line_to(v);
                }
                b'C' => {
                    let (a, b, v) = (self.point(base)?, self.point(base)?, self.point(base)?);
                    p.cubic_to(a, b, v);
                    next = Some((b'C', b));
                }
                b'S' => {
                    let a = mirrored(b'C');
                    let (b, v) = (self.point(base)?, self.point(base)?);
                    p.cubic_to(a, b, v);
                    next = Some((b'C', b));
                }
                b'Q' => {
                    let (c, v) = (self.point(base)?, self.point(base)?);
                    p.quad_to(c, v);
                    next = Some((b'Q', c));
                }
                b'T' => {
                    let c = mirrored(b'Q');
                    let v = self.point(base)?;
                    p.quad_to(c, v);
                    next = Some((b'Q', c));
                }
                _ => {
                    let r = vec2(self.number()?, self.number()?);
                    let turn = self.number()?.to_radians();
                    let (large, sweep) = (self.flag()?, self.flag()?);
                    let v = self.point(base)?;
                    p.start_at(at);
                    p.arc_to(r, turn, large, sweep, v);
                }
            }
            handle = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(p: &Path) -> f32 {
        let one = |l: &Polyline| {
            (0..l.points.len())
                .map(|i| l.points[i].cross(l.points[(i + 1) % l.points.len()]))
                .sum::<f32>()
                * 0.5
        };
        p.flatten(0.001).iter().map(one).sum()
    }

    #[test]
    fn circles_are_round_and_rings_have_holes() {
        let c = Path::circle(vec2(5.0, 6.0), 100.0);
        assert!((area(&c) - PI * 1e4).abs() < 1.0, "{}", area(&c));
        assert!((c.length() - TAU * 100.0).abs() < 0.2);
        for l in c.flatten(0.01) {
            assert!(
                l.closed
                    && l.points
                        .iter()
                        .all(|p| (p.distance(vec2(5.0, 6.0)) - 100.0).abs() < 0.001)
            );
        }
        assert!((area(&Path::ring(Vec2::ZERO, 10.0, 5.0)) - PI * 75.0).abs() < 0.1);
        let b = c.bounds();
        assert!(
            (b.x + 95.0).abs() < 1e-3 && (b.w - 200.0).abs() < 1e-3 && (b.h - 200.0).abs() < 1e-3
        );
    }

    #[test]
    fn bounds_find_the_extremes_of_curves() {
        let p = Path::svg("M0 0Q5 10 10 0").unwrap();
        assert_eq!(
            p.bounds(),
            Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 5.0
            }
        );
        let p = Path::svg("M0 0C0 10 10 10 10 0").unwrap();
        assert!((p.bounds().h - 7.5).abs() < 1e-5);
        assert_eq!(Path::new().bounds(), Rect::default());
    }

    #[test]
    fn svg_reads_every_command() {
        let p = Path::svg(
            "m1,1 2,0h1v1H0V0Z L5 5 c1 0 1 1 2 1s1-1 2-1 q1 1 2 0 t2 0 a1 1 0 01.5.5zM1e1-.5",
        )
        .unwrap();
        assert_eq!(p.segs[0], Seg::Move(vec2(1.0, 1.0)));
        assert_eq!(p.segs[1], Seg::Line(vec2(3.0, 1.0)));
        assert_eq!(p.segs[5], Seg::Line(vec2(0.0, 0.0)));
        // Drawing on after a close starts from the start of the closed contour.
        assert_eq!(p.segs[7], Seg::Move(vec2(1.0, 1.0)));
        // `s` starts from the mirrored handle of the curve before it.
        assert_eq!(
            p.segs[10],
            Seg::Cubic(vec2(8.0, 6.0), vec2(8.0, 5.0), vec2(9.0, 5.0))
        );
        assert_eq!(*p.segs.last().unwrap(), Seg::Move(vec2(10.0, -0.5)));
        for bad in [
            "5 5",
            "M",
            "M1",
            "Mx",
            "M0 0 Z 5",
            "M0 0 L1 1 k",
            "M0 0A1 1 0 2 0 1 1",
            "L1 1",
        ] {
            assert!(Path::svg(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn svg_arcs_take_the_right_way_round() {
        // A half circle of radius 1 from (0,0) to (2,0): sweep goes over the top (y down, so up is negative).
        let up = Path::svg("M0 0A1 1 0 0 1 2 0").unwrap().bounds();
        let down = Path::svg("M0 0A1 1 0 0 0 2 0").unwrap().bounds();
        assert!((up.y + 1.0).abs() < 1e-4 && (down.bottom() - 1.0).abs() < 1e-4);
        // Quarter circle, small and large.
        let small = Path::svg("M1 0A1 1 0 0 1 0 1").unwrap();
        let large = Path::svg("M1 0A1 1 0 1 1 0 1").unwrap();
        assert!(
            (small.length() - PI / 2.0).abs() < 2e-3,
            "{}",
            small.length()
        );
        assert!(
            (large.length() - PI * 1.5).abs() < 5e-3,
            "{}",
            large.length()
        );
        // Radii too small are scaled up.
        let b = Path::svg("M0 0A1 1 0 0 1 10 0").unwrap();
        assert!((b.length() - PI * 5.0).abs() < 0.02);
        assert_eq!(b.current(), Some(vec2(10.0, 0.0)));
    }

    #[test]
    fn arc_segment_count_is_bounded_for_nonfinite_spans() {
        assert!(arc_segments(f32::INFINITY) <= MAX_ARC_SEGMENTS);
    }

    #[test]
    fn arc_ignores_nonfinite_arguments() {
        let mut path = Path::new();
        path.arc(Vec2::ZERO, 1.0, f32::INFINITY, f32::INFINITY);
        assert!(path.segs.is_empty());
    }

    #[test]
    fn reversing_negates_area_and_keeps_shape() {
        let p = Path::svg("M0 0L10 0Q12 5 10 10C5 12 5 12 0 10Z M20 0L30 0L30 10Z").unwrap();
        let r = p.reversed();
        assert!((area(&p) + area(&r)).abs() < 1e-3 && area(&p) > 0.0);
        assert_eq!(p.bounds(), r.bounds());
        assert_eq!(r.reversed().flatten(0.1).len(), 2);
    }

    #[test]
    fn trim_and_at_measure_along_the_line() {
        let p = Path::svg("M0 0H10V10").unwrap();
        assert_eq!(
            p.trim(5.0, 15.0).segs,
            vec![
                Seg::Move(vec2(5.0, 0.0)),
                Seg::Line(vec2(10.0, 0.0)),
                Seg::Line(vec2(10.0, 5.0))
            ]
        );
        let l = &p.flatten(0.1)[0];
        assert_eq!(l.at(12.0), (vec2(10.0, 2.0), Vec2::Y));
        assert_eq!(l.at(25.0), (vec2(10.0, 15.0), Vec2::Y));
    }

    #[test]
    fn smooth_passes_through_its_points() {
        let pts = [
            vec2(0.0, 0.0),
            vec2(10.0, 5.0),
            vec2(20.0, 0.0),
            vec2(10.0, -5.0),
        ];
        let p = Path::smooth(&pts, true, 0.0);
        let ends: Vec<Vec2> = p
            .segs
            .iter()
            .filter_map(|s| {
                if let Seg::Cubic(_, _, e) = s {
                    Some(*e)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(ends, vec![pts[1], pts[2], pts[3], pts[0]]);
    }
}
