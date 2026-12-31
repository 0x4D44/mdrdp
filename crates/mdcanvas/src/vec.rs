//! A 2D vector with operators.

use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

macro_rules! binary {
    ($V:ident, $t:ty, $($f:tt),+) => {
        impl Add for $V { type Output = $V; #[inline] fn add(self, o: $V) -> $V { $V { $($f: self.$f + o.$f),+ } } }
        impl Sub for $V { type Output = $V; #[inline] fn sub(self, o: $V) -> $V { $V { $($f: self.$f - o.$f),+ } } }
        impl Mul for $V { type Output = $V; #[inline] fn mul(self, o: $V) -> $V { $V { $($f: self.$f * o.$f),+ } } }
        impl Div for $V { type Output = $V; #[inline] fn div(self, o: $V) -> $V { $V { $($f: self.$f / o.$f),+ } } }
        impl Mul<$t> for $V { type Output = $V; #[inline] fn mul(self, s: $t) -> $V { $V { $($f: self.$f * s),+ } } }
        impl Mul<$V> for $t { type Output = $V; #[inline] fn mul(self, v: $V) -> $V { v * self } }
        impl Div<$t> for $V { type Output = $V; #[inline] fn div(self, s: $t) -> $V { $V { $($f: self.$f / s),+ } } }
        impl Neg for $V { type Output = $V; #[inline] fn neg(self) -> $V { $V { $($f: -self.$f),+ } } }
        impl AddAssign for $V { #[inline] fn add_assign(&mut self, o: $V) { *self = *self + o; } }
        impl SubAssign for $V { #[inline] fn sub_assign(&mut self, o: $V) { *self = *self - o; } }
        impl MulAssign for $V { #[inline] fn mul_assign(&mut self, o: $V) { *self = *self * o; } }
        impl MulAssign<$t> for $V { #[inline] fn mul_assign(&mut self, s: $t) { *self = *self * s; } }
        impl DivAssign<$t> for $V { #[inline] fn div_assign(&mut self, s: $t) { *self = *self / s; } }
        impl std::iter::Sum for $V { fn sum<I: Iterator<Item = $V>>(it: I) -> $V { it.fold($V::ZERO, |a, b| a + b) } }
        impl $V {
            pub const ZERO: $V = $V { $($f: 0.0),+ };
            pub const ONE: $V = $V { $($f: 1.0),+ };
            #[inline] pub const fn splat(s: $t) -> $V { $V { $($f: s),+ } }
            #[inline] pub fn dot(self, o: $V) -> $t { 0.0 $(+ self.$f * o.$f)+ }
            #[inline] pub fn length_squared(self) -> $t { self.dot(self) }
            #[inline] pub fn length(self) -> $t { self.length_squared().sqrt() }
            #[inline] pub fn distance(self, o: $V) -> $t { (self - o).length() }
            #[inline] pub fn distance_squared(self, o: $V) -> $t { (self - o).length_squared() }
            /// The unit vector, or zero when the length is too small to divide by.
            #[inline] pub fn normalize(self) -> $V { self.normalize_or($V::ZERO) }
            #[inline] pub fn normalize_or(self, or: $V) -> $V {
                let l = self.length();
                if l > <$t>::MIN_POSITIVE && l.is_finite() {
                    return self / l;
                }
                if !self.is_finite() {
                    return or;
                }
                let m = self.abs().max_element();
                if m == 0.0 {
                    return or;
                }
                let s = self / m;
                s / s.length()
            }
            #[inline] pub fn lerp(self, o: $V, t: $t) -> $V { $V { $($f: self.$f + (o.$f - self.$f) * t),+ } }
            #[inline] pub fn min(self, o: $V) -> $V { $V { $($f: self.$f.min(o.$f)),+ } }
            #[inline] pub fn max(self, o: $V) -> $V { $V { $($f: self.$f.max(o.$f)),+ } }
            #[inline] pub fn clamp(self, lo: $V, hi: $V) -> $V { self.max(lo).min(hi) }
            #[inline] pub fn abs(self) -> $V { $V { $($f: self.$f.abs()),+ } }
            #[inline] pub fn floor(self) -> $V { $V { $($f: self.$f.floor()),+ } }
            #[inline] pub fn max_element(self) -> $t {
                let mut out = self.x;
                $( if self.$f.is_nan() { return <$t>::NAN; } out = out.max(self.$f); )+
                out
            }
            #[inline] pub fn min_element(self) -> $t {
                let mut out = self.x;
                $( if self.$f.is_nan() { return <$t>::NAN; } out = out.min(self.$f); )+
                out
            }
            #[inline] pub fn is_finite(self) -> bool { true $(&& self.$f.is_finite())+ }
            #[inline] pub fn mul_add(self, s: $V, a: $V) -> $V { self * s + a }
        }
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

#[inline]
pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

binary!(Vec2, f32, x, y);

impl std::ops::Index<usize> for Vec2 {
    type Output = f32;
    /// 0 is x and 1 is y.
    #[inline]
    fn index(&self, i: usize) -> &f32 {
        [&self.x, &self.y][i]
    }
}

impl Vec2 {
    pub const X: Vec2 = vec2(1.0, 0.0);
    pub const Y: Vec2 = vec2(0.0, 1.0);
    /// Turned a quarter, x towards y.
    #[inline]
    pub fn perp(self) -> Vec2 {
        vec2(-self.y, self.x)
    }
    /// The z of the 3D cross product: positive when `o` lies from x towards y of self.
    #[inline]
    pub fn cross(self, o: Vec2) -> f32 {
        self.x * o.y - self.y * o.x
    }
    /// The unit vector at `angle` radians from x towards y.
    #[inline]
    pub fn from_angle(angle: f32) -> Vec2 {
        let (s, c) = angle.sin_cos();
        vec2(c, s)
    }
    /// Rotated by `angle` radians from x towards y.
    #[inline]
    pub fn rotate(self, angle: f32) -> Vec2 {
        let (s, c) = angle.sin_cos();
        vec2(self.x * c - self.y * s, self.x * s + self.y * c)
    }
}
