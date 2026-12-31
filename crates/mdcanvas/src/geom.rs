//! Rectangles and 2D affine transforms. y runs down, as in the image.

use crate::vec::*;
use std::ops::Mul;

/// A rectangle by its top left corner and size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A rectangle at (`x`, `y`) of size `w` by `h`.
#[inline]
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    /// The rectangle with these two opposite corners, in any order.
    pub fn from_corners(a: Vec2, b: Vec2) -> Rect {
        let (lo, hi) = (a.min(b), a.max(b));
        rect(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y)
    }
    /// A `w` by `h` rectangle centred on `c`.
    pub fn centred(c: Vec2, w: f32, h: f32) -> Rect {
        rect(c.x - w * 0.5, c.y - h * 0.5, w, h)
    }
    #[inline]
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    #[inline]
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    /// The top left corner.
    #[inline]
    pub fn min(&self) -> Vec2 {
        vec2(self.x, self.y)
    }
    /// The bottom right corner.
    #[inline]
    pub fn max(&self) -> Vec2 {
        vec2(self.x + self.w, self.y + self.h)
    }
    #[inline]
    pub fn size(&self) -> Vec2 {
        vec2(self.w, self.h)
    }
    #[inline]
    pub fn centre(&self) -> Vec2 {
        vec2(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
    /// The point `u` of the way across and `v` of the way down.
    #[inline]
    pub fn at(&self, u: f32, v: f32) -> Vec2 {
        vec2(self.x + self.w * u, self.y + self.h * v)
    }
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }
    /// Shrunk by `d` on every side (grown when negative).
    pub fn inset(&self, d: f32) -> Rect {
        self.inset_xy(d, d)
    }
    /// Shrunk by `dx` at the left and right and `dy` at the top and bottom.
    pub fn inset_xy(&self, dx: f32, dy: f32) -> Rect {
        rect(
            self.x + dx,
            self.y + dy,
            self.w - 2.0 * dx,
            self.h - 2.0 * dy,
        )
    }
    /// Moved by (`dx`, `dy`).
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        rect(self.x + dx, self.y + dy, self.w, self.h)
    }
    /// The smallest rectangle round both.
    pub fn union(&self, o: Rect) -> Rect {
        Rect::from_corners(self.min().min(o.min()), self.max().max(o.max()))
    }
    /// The part in both; empty (zero size) when they do not meet.
    pub fn intersect(&self, o: Rect) -> Rect {
        let (lo, hi) = (self.min().max(o.min()), self.max().min(o.max()));
        rect(lo.x, lo.y, (hi.x - lo.x).max(0.0), (hi.y - lo.y).max(0.0))
    }
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    /// Column `i` of `n` equal ones with `gap` between them.
    pub fn column(&self, i: usize, n: usize, gap: f32) -> Rect {
        let w = (self.w - gap * (n as f32 - 1.0)) / n as f32;
        rect(self.x + i as f32 * (w + gap), self.y, w, self.h)
    }
    /// Row `i` of `n` equal ones with `gap` between them.
    pub fn row(&self, i: usize, n: usize, gap: f32) -> Rect {
        let h = (self.h - gap * (n as f32 - 1.0)) / n as f32;
        rect(self.x, self.y + i as f32 * (h + gap), self.w, h)
    }
}

/// A 2D affine map: `p -> x * p.x + y * p.y + t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub x: Vec2,
    pub y: Vec2,
    pub t: Vec2,
}

impl Default for Transform {
    fn default() -> Transform {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        x: Vec2::X,
        y: Vec2::Y,
        t: Vec2::ZERO,
    };
    pub const fn translate(x: f32, y: f32) -> Transform {
        Transform {
            t: vec2(x, y),
            ..Transform::IDENTITY
        }
    }
    pub const fn scale(x: f32, y: f32) -> Transform {
        Transform {
            x: vec2(x, 0.0),
            y: vec2(0.0, y),
            t: Vec2::ZERO,
        }
    }
    /// A turn of `angle` radians, clockwise on the sheet (x towards y, y down).
    pub fn rotate(angle: f32) -> Transform {
        let x = Vec2::from_angle(angle);
        Transform {
            x,
            y: x.perp(),
            t: Vec2::ZERO,
        }
    }
    /// A turn of `angle` radians about `c`.
    pub fn rotate_about(angle: f32, c: Vec2) -> Transform {
        Transform::translate(c.x, c.y) * Transform::rotate(angle) * Transform::translate(-c.x, -c.y)
    }
    /// Leans upright strokes to the right by `s` units across per unit of height, as italics do.
    pub const fn slant(s: f32) -> Transform {
        Transform {
            x: Vec2::X,
            y: vec2(-s, 1.0),
            t: Vec2::ZERO,
        }
    }
    /// Takes `from` onto `to`, corner to corner.
    pub fn fit(from: Rect, to: Rect) -> Transform {
        let s = vec2(to.w / from.w, to.h / from.h);
        Transform {
            x: vec2(s.x, 0.0),
            y: vec2(0.0, s.y),
            t: to.min() - from.min() * s,
        }
    }
    /// Takes `from` into the middle of `to`, as large as fits without distortion.
    pub fn fit_inside(from: Rect, to: Rect) -> Transform {
        let s = (to.w / from.w).min(to.h / from.h);
        Transform {
            x: vec2(s, 0.0),
            y: vec2(0.0, s),
            t: to.centre() - from.centre() * s,
        }
    }
    #[inline]
    pub fn apply(&self, p: Vec2) -> Vec2 {
        vec2(
            self.x.x * p.x + self.y.x * p.y + self.t.x,
            self.x.y * p.x + self.y.y * p.y + self.t.y,
        )
    }
    /// Transforms a direction (no translation).
    #[inline]
    pub fn apply_vector(&self, v: Vec2) -> Vec2 {
        self.x * v.x + self.y * v.y
    }
    pub fn determinant(&self) -> f32 {
        self.x.cross(self.y)
    }
    /// The inverse, or None when the map flattens the plane.
    pub fn inverse(&self) -> Option<Transform> {
        let d = self.determinant();
        if !d.is_finite() || d.abs() <= 1e-20 {
            return None;
        }
        let (x, y) = (vec2(self.y.y, -self.x.y) / d, vec2(-self.y.x, self.x.x) / d);
        Some(Transform {
            x,
            y,
            t: -(x * self.t.x + y * self.t.y),
        })
    }
    /// The most the map stretches any direction.
    pub fn max_scale(&self) -> f32 {
        // The larger singular value of the 2x2 part.
        let (a, b) = (
            self.x.length_squared() + self.y.length_squared(),
            self.determinant(),
        );
        ((a + (a * a - 4.0 * b * b).max(0.0).sqrt()) * 0.5).sqrt()
    }
    /// The square root of the area scale: how much bigger things get on average.
    pub fn mean_scale(&self) -> f32 {
        self.determinant().abs().sqrt()
    }
    /// The box round `r` after the map.
    pub fn apply_rect(&self, r: Rect) -> Rect {
        let c = [
            r.min(),
            vec2(r.right(), r.y),
            r.max(),
            vec2(r.x, r.bottom()),
        ]
        .map(|p| self.apply(p));
        Rect::from_corners(
            c[0].min(c[1]).min(c[2]).min(c[3]),
            c[0].max(c[1]).max(c[2]).max(c[3]),
        )
    }
}

/// `a * b` applies `b` first.
impl Mul for Transform {
    type Output = Transform;
    fn mul(self, o: Transform) -> Transform {
        Transform {
            x: self.apply_vector(o.x),
            y: self.apply_vector(o.y),
            t: self.apply(o.t),
        }
    }
}

/// A rectangle of whole pixels, `x0..x1` by `y0..y1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl IRect {
    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }
    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }
    pub fn area(&self) -> usize {
        self.width() as usize * self.height() as usize
    }
    pub fn intersect(&self, o: IRect) -> IRect {
        IRect {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }
    pub fn grow(&self, d: i32) -> IRect {
        IRect {
            x0: self.x0 - d,
            y0: self.y0 - d,
            x1: self.x1 + d,
            y1: self.y1 + d,
        }
    }
    /// The whole pixels that `r` touches.
    pub fn round_out(r: Rect) -> IRect {
        let lim = |v: f32| v.clamp(-1e9, 1e9) as i32;
        IRect {
            x0: lim(r.x.floor()),
            y0: lim(r.y.floor()),
            x1: lim(r.right().ceil()),
            y1: lim(r.bottom().ceil()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn products_apply_the_right_factor_first_and_inverses_undo() {
        let m = Transform::translate(3.0, 4.0)
            * Transform::rotate(0.7)
            * Transform::scale(2.0, 0.5)
            * Transform::slant(0.2);
        let p = vec2(1.5, -2.0);
        assert!(near(
            (Transform::translate(1.0, 0.0) * Transform::scale(2.0, 2.0)).apply(p),
            vec2(4.0, -4.0)
        ));
        assert!(near(m.inverse().unwrap().apply(m.apply(p)), p));
        assert!(Transform::scale(0.0, 1.0).inverse().is_none());
        assert!((Transform::rotate(1.0) * Transform::scale(3.0, 0.5)).max_scale() - 3.0 < 1e-4);
    }

    #[test]
    fn fits_keep_corners_and_proportion() {
        let (a, b) = (rect(1.0, 2.0, 4.0, 2.0), rect(10.0, 10.0, 8.0, 8.0));
        assert!(near(Transform::fit(a, b).apply(a.max()), b.max()));
        let t = Transform::fit_inside(a, b);
        assert!(
            near(t.apply(a.centre()), b.centre())
                && (t.x.x - 2.0).abs() < 1e-6
                && (t.y.y - 2.0).abs() < 1e-6
        );
    }

    #[test]
    fn rects_split_into_columns_and_rows() {
        let r = rect(0.0, 0.0, 100.0, 50.0);
        assert_eq!(r.column(1, 3, 5.0), rect(35.0, 0.0, 30.0, 50.0));
        assert_eq!(r.row(1, 2, 10.0), rect(0.0, 30.0, 100.0, 20.0));
        assert!(r.intersect(rect(200.0, 0.0, 5.0, 5.0)).is_empty());
    }
}
