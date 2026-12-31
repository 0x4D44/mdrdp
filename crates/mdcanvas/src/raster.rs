//! The scan converter: turns outlines into exact area coverage, row by row.
//!
//! Every edge adds the signed area it covers to the cells it crosses, and a running
//! sum along the row gives each pixel's coverage exactly. Sums only add up like that
//! where contours do not overlap; those that may are first cut, row by row, into bands
//! with just the edges of their union in them. A bitmap of touched cells lets the long flat
//! stretches between edges go out as solid runs.

use crate::FillRule;
use crate::geom::{IRect, Transform};
use crate::path::{Path, Seg, end_of, flatten_curve, map_seg};
use crate::vec::*;
use std::ops::Range;

/// How far, in pixels, a flattened curve may stray from the true one.
pub const TOLERANCE: f32 = 0.01;

/// A line going down the sheet, in pixels relative to the region.
#[derive(Clone, Copy, Debug)]
struct Edge {
    x0: f32,
    y0: f32,
    y1: f32,
    /// x per row.
    slope: f32,
    /// +1 when the outline runs up here and -1 when it runs down, so that going round
    /// clockwise on the sheet counts as positive.
    dir: f32,
    /// Which knot of contours it belongs to; at first, which contour.
    knot: u32,
}

/// Coverage of a run of pixels, 0..=255.
#[derive(Clone, Copy, Debug)]
pub enum Cover<'a> {
    Flat(u8),
    Mask(&'a [u8]),
}

/// An outline cut to a region of the sheet and ready to scan.
pub struct Raster {
    /// Sorted by the row they start in.
    edges: Vec<Edge>,
    /// The rows and columns that can have any coverage, in sheet pixels.
    pub region: IRect,
    rule: FillRule,
    /// For each knot, whether contours in it that wind the same way may overlap.
    tangled: Vec<bool>,
}

/// Per-thread working memory of [Raster::scan].
#[derive(Default)]
struct Scratch {
    area: Vec<f32>,
    touched: Vec<u64>,
    active: Vec<Edge>,
    mask: Vec<u8>,
    /// The edges of tangled knots; where a row of one is cut; and the edges that cross
    /// one band by their position across.
    knots: Vec<Edge>,
    cuts: Vec<f32>,
    order: Vec<(f32, Edge)>,
}

struct Builder {
    edges: Vec<Edge>,
    origin: Vec2,
    size: Vec2,
    /// The contour being added, and those before it.
    contour: Contour,
    contours: Vec<Contour>,
}

/// The box round a contour, in the region's pixels, and twice its signed area.
#[derive(Clone, Copy)]
struct Contour {
    lo: Vec2,
    hi: Vec2,
    area: f32,
}

impl Contour {
    const NONE: Contour = Contour {
        lo: Vec2::splat(f32::INFINITY),
        hi: Vec2::splat(f32::NEG_INFINITY),
        area: 0.0,
    };
}

impl Builder {
    fn end_contour(&mut self) {
        self.contours
            .push(std::mem::replace(&mut self.contour, Contour::NONE));
    }
    /// Ties contours whose boxes overlap into knots, numbering every edge by its knot,
    /// and tells which knots have parts that wind the same way and may overlap.
    fn tie(&mut self) -> Vec<bool> {
        let mut knot: Vec<u32> = (0..self.contours.len() as u32).collect();
        fn root(knot: &mut [u32], mut i: u32) -> u32 {
            while knot[i as usize] != i {
                knot[i as usize] = knot[knot[i as usize] as usize];
                i = knot[i as usize];
            }
            i
        }
        // What shows nothing on the sheet cannot overlap there.
        let shows = |c: &Contour| {
            c.area != 0.0
                && c.lo.y < self.size.y
                && c.hi.y > 0.0
                && c.lo.x < self.size.x
                && c.hi.x > 0.0
        };
        let mut order: Vec<(u32, Contour)> = (0..)
            .zip(self.contours.iter().copied())
            .filter(|(_, c)| shows(c))
            .collect();
        order.sort_unstable_by(|a, b| a.1.lo.x.total_cmp(&b.1.lo.x));
        let mut same = Vec::new();
        for (i, (n, a)) in order.iter().enumerate() {
            for (m, b) in order[i + 1..]
                .iter()
                .take_while(|b| b.1.lo.x < a.hi.x + 1.0)
            {
                if a.hi.y.min(b.hi.y) - a.lo.y.max(b.lo.y) > -1.0 {
                    let (p, q) = (root(&mut knot, *n), root(&mut knot, *m));
                    knot[p as usize] = q;
                    if (a.area > 0.0) == (b.area > 0.0) {
                        same.push(*n);
                    }
                }
            }
        }
        let mut tangled = vec![false; knot.len()];
        for n in same {
            tangled[root(&mut knot, n) as usize] = true;
        }
        for e in &mut self.edges {
            e.knot = root(&mut knot, e.knot);
        }
        tangled
    }
    fn line(&mut self, a: Vec2, b: Vec2) {
        let (a, b) = (a - self.origin, b - self.origin);
        let c = &mut self.contour;
        (c.lo, c.hi, c.area) = (c.lo.min(a), c.hi.max(a), c.area + a.cross(b));
        if a.y == b.y || !(a.is_finite() && b.is_finite()) {
            return;
        }
        let (p, q, dir) = if a.y < b.y { (a, b, -1.0) } else { (b, a, 1.0) };
        if q.y <= 0.0 || p.y >= self.size.y || (p.x >= self.size.x && q.x >= self.size.x) {
            return;
        }
        let slope = (q.x - p.x) / (q.y - p.y);
        let y0 = p.y.max(0.0);
        let y1 = q.y.min(self.size.y);
        let x = |y: f32| p.x + (y - p.y) * slope;
        // What lies left of the region still covers everything to its right, so it is
        // kept as an upright edge on the border; what lies right of it is dropped.
        let mut cuts = [y0, y1, y1, y1];
        let mut n = 1;
        if slope != 0.0 {
            let mut at = [0.0, self.size.x].map(|b| p.y + (b - p.x) / slope);
            if at[0] > at[1] {
                at.swap(0, 1);
            }
            for c in at {
                if c > cuts[n - 1] && c < y1 {
                    cuts[n] = c;
                    n += 1;
                }
            }
        }
        cuts[n] = y1;
        for w in cuts[..=n].windows(2) {
            let mid = x((w[0] + w[1]) * 0.5);
            if w[1] <= w[0] || mid >= self.size.x {
                continue;
            }
            let (x0, slope) = if mid <= 0.0 {
                (0.0, 0.0)
            } else {
                (x(w[0]), slope)
            };
            self.edges.push(Edge {
                x0,
                y0: w[0],
                y1: w[1],
                slope,
                dir,
                knot: self.contours.len() as u32,
            });
        }
    }
}

impl Raster {
    /// Cuts `path` under `t` to `clip`. None when nothing of it can show.
    pub fn new(path: &Path, t: &Transform, clip: IRect, rule: FillRule) -> Option<Raster> {
        // The box of the control points is quick and never too small.
        let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        for s in &path.segs {
            map_seg(*s, |p| {
                let p = t.apply(p);
                lo = lo.min(p);
                hi = hi.max(p);
                p
            });
        }
        if !(lo.x <= hi.x && lo.y <= hi.y) {
            return None;
        }
        let region = clip.intersect(IRect::round_out(crate::Rect::from_corners(lo, hi)));
        if region.x1 <= region.x0 || region.y1 <= region.y0 {
            return None;
        }
        let mut b = Builder {
            edges: Vec::with_capacity(path.segs.len() * 4),
            origin: vec2(region.x0 as f32, region.y0 as f32),
            size: vec2(region.width() as f32, region.height() as f32),
            contour: Contour::NONE,
            contours: Vec::new(),
        };
        let (mut start, mut at) = (Vec2::ZERO, Vec2::ZERO);
        for s in &path.segs {
            match map_seg(*s, |p| t.apply(p)) {
                Seg::Move(p) => {
                    b.line(at, start);
                    b.end_contour();
                    (start, at) = (p, p);
                }
                Seg::Line(p) => {
                    b.line(at, p);
                    at = p;
                }
                Seg::Close => {
                    b.line(at, start);
                    at = start;
                }
                curve => {
                    let mut from = at;
                    flatten_curve(at, curve, TOLERANCE, &mut |p| {
                        b.line(from, p);
                        from = p;
                    });
                    at = end_of(&curve);
                }
            }
        }
        b.line(at, start);
        b.end_contour();
        if b.edges.is_empty() {
            return None;
        }
        b.edges.sort_unstable_by(|a, b| a.y0.total_cmp(&b.y0));
        let tangled = b.tie();
        Some(Raster {
            edges: b.edges,
            region,
            rule,
            tangled,
        })
    }

    /// Calls `emit(x, y, length, coverage)` for every run with any coverage in `rows`
    /// (sheet pixels), top row first, left to right.
    pub fn scan(&self, rows: Range<i32>, mut emit: impl FnMut(i32, i32, usize, Cover)) {
        let width = self.region.width() as usize;
        let mut s = Scratch {
            area: vec![0.0; width + 2],
            touched: vec![0; width / 64 + 1],
            mask: Vec::with_capacity(width + 1),
            ..Default::default()
        };
        let first = (rows.start.max(self.region.y0) - self.region.y0) as f32;
        // Edges that began above these rows and are still running.
        let mut next = self.edges.partition_point(|e| e.y0 < first);
        s.active
            .extend(self.edges[..next].iter().filter(|e| e.y1 > first));
        for y in rows.start.max(self.region.y0)..rows.end.min(self.region.y1) {
            let top = (y - self.region.y0) as f32;
            while next < self.edges.len() && self.edges[next].y0 < top + 1.0 {
                s.active.push(self.edges[next]);
                next += 1;
            }
            if s.active.is_empty() {
                continue;
            }
            for e in &s.active {
                if self.tangled[e.knot as usize] {
                    s.knots.push(*e);
                } else {
                    add_area(&mut s.area, &mut s.touched, width as f32, e, top);
                }
            }
            self.untangle(&mut s, width as f32, top);
            if self.crossed(&s) {
                // An outline goes over itself: do the row again with care for all of it.
                for (w, word) in s.touched.iter_mut().enumerate() {
                    let mut bits = std::mem::take(word);
                    while bits != 0 {
                        s.area[w * 64 + bits.trailing_zeros() as usize] = 0.0;
                        bits &= bits - 1;
                    }
                }
                s.knots.extend_from_slice(&s.active);
                self.untangle(&mut s, width as f32, top);
            }
            s.active.retain(|e| e.y1 > top + 1.0);
            self.runs(&mut s, width, |x, n, c| {
                emit(self.region.x0 + x as i32, y, n, c)
            });
        }
    }

    /// Whether the row that has just been added up has anything covered twice.
    fn crossed(&self, s: &Scratch) -> bool {
        let (mut sum, mut lo, mut hi) = (0.0f32, 0.0f32, 0.0f32);
        for (w, word) in s.touched.iter().enumerate() {
            let mut bits = *word;
            while bits != 0 {
                sum += s.area[w * 64 + bits.trailing_zeros() as usize];
                bits &= bits - 1;
                lo = lo.min(sum);
                hi = hi.max(sum);
            }
        }
        // All of it may run the wrong way round, but only the even rules allow that.
        hi > 1.002
            || lo
                < if self.rule == FillRule::Positive {
                    -0.002
                } else {
                    -1.002
                }
            || (self.rule != FillRule::Positive && hi > 0.002 && lo < -0.002)
    }

    /// Adds up the edges in `s.knots`, emptying it: knot by knot, only those stretches
    /// that the inside, by the fill rule, begins or ends at.
    fn untangle(&self, s: &mut Scratch, width: f32, top: f32) {
        let Scratch {
            area,
            touched,
            knots,
            cuts,
            order,
            ..
        } = s;
        knots.sort_unstable_by_key(|e| e.knot);
        for knot in knots.chunk_by(|a, b| a.knot == b.knot) {
            // No edge starts or ends within a band. The even cuts keep crossings, which
            // are not looked for, from mattering.
            cuts.clear();
            cuts.extend([0.25, 0.5, 0.75].map(|f| top + f));
            cuts.extend(
                knot.iter()
                    .flat_map(|e| [e.y0, e.y1])
                    .filter(|y| *y > top && *y < top + 1.0),
            );
            cuts.sort_unstable_by(f32::total_cmp);
            cuts.push(top + 1.0);
            let mut from = top;
            for (i, &to) in cuts.iter().enumerate() {
                if to - from < 1e-4 && i + 1 < cuts.len() {
                    continue;
                }
                let middle = (from + to) * 0.5;
                order.clear();
                order.extend(
                    knot.iter()
                        .filter(|e| e.y0 <= middle && e.y1 >= middle)
                        .map(|e| (e.x0 + (middle - e.y0) * e.slope, *e)),
                );
                order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                let (mut winding, mut inside) = (0, false);
                for (_, e) in order.iter() {
                    winding += e.dir as i32;
                    let now = match self.rule {
                        FillRule::NonZero => winding != 0,
                        FillRule::Positive => winding > 0,
                        FillRule::EvenOdd => winding % 2 != 0,
                    };
                    if now != inside {
                        inside = now;
                        let dir = if now { 1.0 } else { -1.0 };
                        add_area(
                            area,
                            touched,
                            width,
                            &Edge {
                                x0: e.x0 + (from - e.y0) * e.slope,
                                y0: from,
                                y1: to,
                                dir,
                                ..*e
                            },
                            top,
                        );
                    }
                }
                from = to;
            }
        }
        knots.clear();
    }

    /// Sums one row's cells into runs, clearing them for the next row.
    fn runs(&self, s: &mut Scratch, width: usize, mut emit: impl FnMut(usize, usize, Cover)) {
        let mut sum = 0.0f32;
        // Pixels before x are done; `mask` holds those of the current run up to x.
        let mut x = 0;
        s.mask.clear();
        for (w, word) in s.touched.iter_mut().enumerate() {
            let mut bits = std::mem::take(word);
            while bits != 0 {
                let i = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if i > x {
                    let c = self.rule.cover(sum);
                    if !s.mask.is_empty() && (i - x < 4 || i >= width) {
                        // Too short a gap to be worth a run of its own.
                        s.mask.resize(s.mask.len() + i.min(width) - x, c);
                    } else {
                        if !s.mask.is_empty() {
                            emit(x - s.mask.len(), s.mask.len(), Cover::Mask(&s.mask));
                            s.mask.clear();
                        }
                        if c > 0 {
                            emit(x, i.min(width) - x, Cover::Flat(c));
                        }
                    }
                }
                sum += std::mem::take(&mut s.area[i]);
                if i < width {
                    s.mask.push(self.rule.cover(sum));
                }
                x = i + 1;
            }
        }
        let x = x.min(width);
        if !s.mask.is_empty() {
            emit(x - s.mask.len(), s.mask.len(), Cover::Mask(&s.mask));
        }
        let c = self.rule.cover(sum);
        if x < width && c > 0 {
            emit(x, width - x, Cover::Flat(c));
        }
    }
}

/// Adds the part of `e` in the row starting at `top` to the row's cells. Each cell
/// holds the change in coverage from the pixel on its left.
#[inline]
fn add_area(area: &mut [f32], touched: &mut [u64], width: f32, e: &Edge, top: f32) {
    let (y0, y1) = (e.y0.max(top), e.y1.min(top + 1.0));
    if y1 <= y0 {
        return;
    }
    let d = (y1 - y0) * e.dir;
    let (a, b) = (e.x0 + (y0 - e.y0) * e.slope, e.x0 + (y1 - e.y0) * e.slope);
    let (a, b) = (a.min(b).clamp(0.0, width), a.max(b).clamp(0.0, width));
    let i = a as usize;
    let last = b as usize;
    if last == i {
        // The edge stays in one column: the pixel is covered to the right of its middle.
        let m = (a + b) * 0.5 - i as f32;
        area[i] += d * (1.0 - m);
        area[i + 1] += d * m;
        touched[i / 64] |= 1 << (i % 64);
        if i + 1 < area.len() - 1 {
            touched[(i + 1) / 64] |= 1 << ((i + 1) % 64);
        }
        return;
    }
    // Share of the height passed per column crossed.
    let s = 1.0 / (b - a);
    let mut before = 0.0;
    for c in i..=last.min(area.len() - 2) {
        // Of the height, `from` is passed before this column and `within` inside it.
        let left = (c as f32).max(a);
        let right = (c as f32 + 1.0).min(b);
        let (from, within) = ((left - a) * s, (right - left).max(0.0) * s);
        let covered = from + within * (c as f32 + 1.0 - (left + right) * 0.5);
        area[c] += d * (covered - before);
        before = covered;
        touched[c / 64] |= 1 << (c % 64);
    }
    let c = last + 1;
    if c < area.len() {
        area[c] += d * (1.0 - before);
        if c < area.len() - 1 {
            touched[c / 64] |= 1 << (c % 64);
        }
    }
}

impl FillRule {
    /// Winding area to coverage.
    #[inline]
    fn cover(self, sum: f32) -> u8 {
        let c = match self {
            FillRule::NonZero => sum.abs().min(1.0),
            FillRule::Positive => sum.clamp(0.0, 1.0),
            FillRule::EvenOdd => {
                let m = sum.abs() % 2.0;
                if m > 1.0 { 2.0 - m } else { m }
            }
        };
        (c * 255.0 + 0.5) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIP: IRect = IRect {
        x0: 0,
        y0: 0,
        x1: 64,
        y1: 48,
    };

    /// Coverage of every pixel of CLIP, checking that runs come in order and in bounds.
    fn draw(path: &Path, t: &Transform, clip: IRect, rule: FillRule, bands: i32) -> Vec<f32> {
        let mut out = vec![0.0; clip.area()];
        let Some(r) = Raster::new(path, t, clip, rule) else {
            return out;
        };
        let h = clip.height();
        for b in 0..bands {
            let mut last = (i32::MIN, 0);
            r.scan(
                clip.y0 + h * b / bands..clip.y0 + h * (b + 1) / bands,
                |x, y, n, c| {
                    assert!(
                        n > 0
                            && x >= clip.x0
                            && x + n as i32 <= clip.x1
                            && y >= clip.y0
                            && y < clip.y1
                    );
                    assert!((y, x) >= last, "runs out of order");
                    last = (y, x + n as i32);
                    for i in 0..n {
                        let v = match c {
                            Cover::Flat(v) => v,
                            Cover::Mask(m) => m[i],
                        };
                        let at = (y - clip.y0) as usize * clip.width() as usize
                            + (x - clip.x0) as usize
                            + i;
                        assert_eq!(out[at], 0.0, "pixel written twice");
                        out[at] = v as f32 / 255.0;
                    }
                },
            );
        }
        out
    }

    fn total(p: &Path) -> f32 {
        draw(p, &Transform::IDENTITY, CLIP, FillRule::NonZero, 1)
            .iter()
            .sum()
    }

    #[test]
    fn coverage_is_the_exact_area() {
        assert!((total(&Path::rect(3.25, 4.5, 10.5, 7.25)) - 76.125).abs() < 0.15);
        assert!(
            (total(&Path::circle(vec2(30.3, 20.7), 15.0)) - std::f32::consts::PI * 225.0).abs()
                < 0.7
        );
        let one = draw(
            &Path::rect(3.25, 4.5, 10.5, 7.25),
            &Transform::IDENTITY,
            CLIP,
            FillRule::NonZero,
            1,
        );
        let at = |x: usize, y: usize| one[y * 64 + x];
        assert!(
            (at(3, 4) - 0.375).abs() < 0.003
                && (at(3, 8) - 0.75).abs() < 0.003
                && at(8, 8) == 1.0
                && (at(13, 11) - 0.5625).abs() < 0.003
        );
        // A shallow edge crossing many columns in one row.
        let wedge = draw(
            &Path::polygon(&[vec2(0.0, 1.0), vec2(40.0, 1.0), vec2(40.0, 2.0)]),
            &Transform::IDENTITY,
            CLIP,
            FillRule::NonZero,
            1,
        );
        for x in 0..40 {
            assert!(
                (wedge[64 + x] - (x as f32 + 0.5) / 40.0).abs() < 0.003,
                "column {x}: {}",
                wedge[64 + x]
            );
        }
    }

    #[test]
    fn what_hangs_off_the_region_still_counts() {
        // Off every side: the visible part is what a bigger region would show there.
        let p = Path::svg("M-20 10L30 -15L90 20L40 70Z").unwrap();
        let big = IRect {
            x0: -40,
            y0: -40,
            x1: 120,
            y1: 90,
        };
        let whole = draw(&p, &Transform::IDENTITY, big, FillRule::NonZero, 1);
        let part = draw(&p, &Transform::IDENTITY, CLIP, FillRule::NonZero, 1);
        for y in 0..48 {
            for x in 0..64 {
                let (a, b) = (whole[(y + 40) * 160 + x + 40], part[y * 64 + x]);
                assert!((a - b).abs() < 0.006, "{x},{y}: {a} {b}");
            }
        }
        // Cut into bands it is the same.
        assert_eq!(
            part,
            draw(&p, &Transform::IDENTITY, CLIP, FillRule::NonZero, 5)
        );
    }

    #[test]
    fn rules_differ_where_contours_overlap() {
        let mut p = Path::rect(2.0, 2.0, 20.0, 20.0);
        p.append(&Path::rect(8.0, 8.0, 8.0, 8.0));
        let at =
            |rule, x: usize, y: usize| draw(&p, &Transform::IDENTITY, CLIP, rule, 1)[y * 64 + x];
        assert_eq!(at(FillRule::NonZero, 10, 10), 1.0);
        assert_eq!(at(FillRule::EvenOdd, 10, 10), 0.0);
        assert_eq!(at(FillRule::EvenOdd, 4, 4), 1.0);
        let r = p.reversed();
        assert!(
            draw(&r, &Transform::IDENTITY, CLIP, FillRule::Positive, 1)
                .iter()
                .all(|v| *v == 0.0)
        );
        assert_eq!(
            draw(&r, &Transform::IDENTITY, CLIP, FillRule::NonZero, 1),
            draw(&p, &Transform::IDENTITY, CLIP, FillRule::NonZero, 1)
        );
    }

    #[test]
    fn overlapping_parts_look_like_one_shape() {
        // Every edge falls between pixels, where sums of partial coverage go wrong.
        let mut parts = Path::rect(4.3, 5.4, 20.0, 9.3);
        parts
            .append(&Path::rect(12.7, 5.4, 25.1, 9.3))
            .append(&Path::rect(4.3, 5.4, 8.0, 30.2));
        let whole = Path::polygon(&[
            vec2(4.3, 5.4),
            vec2(37.8, 5.4),
            vec2(37.8, 14.7),
            vec2(12.3, 14.7),
            vec2(12.3, 35.6),
            vec2(4.3, 35.6),
        ]);
        for t in [
            Transform::IDENTITY,
            Transform::rotate_about(0.3, vec2(20.0, 20.0)),
            Transform::slant(0.2),
        ] {
            for rule in [FillRule::NonZero, FillRule::Positive] {
                let (a, b) = (
                    draw(&parts, &t, CLIP, rule, 1),
                    draw(&whole, &t, CLIP, rule, 1),
                );
                let worst = a
                    .iter()
                    .zip(&b)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f32::max);
                assert!(worst < 0.03, "{rule:?}: {worst}");
            }
        }
        // By the other rule the overlap is a hole, with the same edge from inside.
        let mut ring = Path::circle(vec2(30.2, 22.7), 17.3);
        ring.append(&Path::circle(vec2(30.2, 22.7), 9.1));
        let hole = draw(
            &Path::ring(vec2(30.2, 22.7), 17.3, 9.1),
            &Transform::IDENTITY,
            CLIP,
            FillRule::NonZero,
            1,
        );
        let odd = draw(&ring, &Transform::IDENTITY, CLIP, FillRule::EvenOdd, 1);
        assert!(odd.iter().zip(&hole).all(|(a, b)| (a - b).abs() < 0.01));
    }

    #[test]
    fn odd_input_does_no_harm() {
        for d in [
            "M1 1",
            "M1 1L1 1Z",
            "M5 5L5 40",
            "M0 0L64 0L64 48L0 48Z",
            "M-1e8 -1e8L1e8 -1e8L1e8 1e8L-1e8 1e8Z",
            "M63.9999 1L64 1L64 47.9999Z",
        ] {
            draw(
                &Path::svg(d).unwrap(),
                &Transform::IDENTITY,
                CLIP,
                FillRule::NonZero,
                3,
            );
        }
        let nan = Path::polygon(&[
            vec2(f32::NAN, 1.0),
            vec2(4.0, 4.0),
            vec2(1.0, f32::INFINITY),
        ]);
        draw(&nan, &Transform::IDENTITY, CLIP, FillRule::NonZero, 1);
        let full = draw(
            &Path::rect(-5.0, -5.0, 100.0, 100.0),
            &Transform::IDENTITY,
            CLIP,
            FillRule::NonZero,
            1,
        );
        assert!(full.iter().all(|v| *v == 1.0));
    }

    #[test]
    fn opposite_wound_abutting_contours_have_no_seam() {
        let mut p = Path::rect(8.25, 8.25, 10.5, 12.5);
        p.append(&Path::rect(18.75, 8.25, 10.5, 12.5).reversed());
        let pixels = draw(&p, &Transform::IDENTITY, CLIP, FillRule::NonZero, 1);

        for y in 9..20 {
            for x in 9..29 {
                assert!(pixels[y * 64 + x] > 0.99, "{x},{y}: {}", pixels[y * 64 + x]);
            }
        }
    }
}
