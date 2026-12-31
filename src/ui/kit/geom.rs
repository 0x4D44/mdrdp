//! Points, sizes, rectangles, alignment, and the cursor rules a layout places things by.
//!
//! Sizes are in points. The placement rules follow egui 0.36 (MIT OR Apache-2.0,
//! Copyright (c) 2018-2021 Emil Ernerfeldt), so screens written against it keep their
//! positions to the point.

use std::ops::{Add, AddAssign, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub const ZERO: Vec2 = vec2(0.0, 0.0);

    pub fn splat(v: f32) -> Vec2 {
        vec2(v, v)
    }
    pub fn max(self, o: Vec2) -> Vec2 {
        vec2(self.x.max(o.x), self.y.max(o.y))
    }
}

impl From<[f32; 2]> for Vec2 {
    fn from([x, y]: [f32; 2]) -> Vec2 {
        vec2(x, y)
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        vec2(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        vec2(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, s: f32) -> Vec2 {
        vec2(self.x * s, self.y * s)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pos2 {
    pub x: f32,
    pub y: f32,
}

pub const fn pos2(x: f32, y: f32) -> Pos2 {
    Pos2 { x, y }
}

impl Pos2 {
    pub const ZERO: Pos2 = pos2(0.0, 0.0);

    pub fn distance(self, o: Pos2) -> f32 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

impl Add<Vec2> for Pos2 {
    type Output = Pos2;
    fn add(self, v: Vec2) -> Pos2 {
        pos2(self.x + v.x, self.y + v.y)
    }
}
impl AddAssign<Vec2> for Pos2 {
    fn add_assign(&mut self, v: Vec2) {
        *self = *self + v;
    }
}
impl Sub<Vec2> for Pos2 {
    type Output = Pos2;
    fn sub(self, v: Vec2) -> Pos2 {
        pos2(self.x - v.x, self.y - v.y)
    }
}
impl Sub for Pos2 {
    type Output = Vec2;
    fn sub(self, o: Pos2) -> Vec2 {
        vec2(self.x - o.x, self.y - o.y)
    }
}

/// A span along one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rangef {
    pub min: f32,
    pub max: f32,
}

impl Rangef {
    pub const fn new(min: f32, max: f32) -> Rangef {
        Rangef { min, max }
    }
    /// Longer by `by` at both ends.
    pub fn expand(self, by: f32) -> Rangef {
        Rangef::new(self.min - by, self.max + by)
    }
}

impl From<std::ops::RangeInclusive<f32>> for Rangef {
    fn from(r: std::ops::RangeInclusive<f32>) -> Rangef {
        Rangef::new(*r.start(), *r.end())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Pos2,
    pub max: Pos2,
}

impl Rect {
    /// Contains nothing; the starting point for a union.
    pub const NOTHING: Rect = Rect {
        min: pos2(f32::INFINITY, f32::INFINITY),
        max: pos2(f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    pub const fn from_min_max(min: Pos2, max: Pos2) -> Rect {
        Rect { min, max }
    }
    pub fn from_min_size(min: Pos2, size: Vec2) -> Rect {
        Rect {
            min,
            max: min + size,
        }
    }
    pub fn from_center_size(center: Pos2, size: Vec2) -> Rect {
        Rect {
            min: center - size * 0.5,
            max: center + size * 0.5,
        }
    }
    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }
    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }
    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }
    pub fn center(&self) -> Pos2 {
        pos2(
            (self.min.x + self.max.x) / 2.0,
            (self.min.y + self.max.y) / 2.0,
        )
    }
    pub fn left(&self) -> f32 {
        self.min.x
    }
    pub fn right(&self) -> f32 {
        self.max.x
    }
    pub fn top(&self) -> f32 {
        self.min.y
    }
    pub fn bottom(&self) -> f32 {
        self.max.y
    }
    pub fn left_top(&self) -> Pos2 {
        self.min
    }
    pub fn left_center(&self) -> Pos2 {
        pos2(self.min.x, self.center().y)
    }
    pub fn left_bottom(&self) -> Pos2 {
        pos2(self.min.x, self.max.y)
    }
    pub fn right_top(&self) -> Pos2 {
        pos2(self.max.x, self.min.y)
    }
    pub fn right_center(&self) -> Pos2 {
        pos2(self.max.x, self.center().y)
    }
    pub fn right_bottom(&self) -> Pos2 {
        self.max
    }
    pub fn x_range(&self) -> Rangef {
        Rangef::new(self.min.x, self.max.x)
    }
    pub fn y_range(&self) -> Rangef {
        Rangef::new(self.min.y, self.max.y)
    }
    /// Keeps the left edge.
    pub fn set_width(&mut self, w: f32) {
        self.max.x = self.min.x + w;
    }
    /// Keeps the top edge.
    pub fn set_height(&mut self, h: f32) {
        self.max.y = self.min.y + h;
    }
    pub fn expand(self, by: f32) -> Rect {
        self.expand2(Vec2::splat(by))
    }
    pub fn expand2(self, by: Vec2) -> Rect {
        Rect::from_min_max(self.min - by, self.max + by)
    }
    pub fn shrink(self, by: f32) -> Rect {
        self.expand(-by)
    }
    pub fn shrink2(self, by: Vec2) -> Rect {
        self.expand2(by * -1.0)
    }
    pub fn translate(self, by: Vec2) -> Rect {
        Rect::from_min_max(self.min + by, self.max + by)
    }
    /// The part in both; not positive when they do not meet.
    pub fn intersect(self, o: Rect) -> Rect {
        Rect::from_min_max(
            pos2(self.min.x.max(o.min.x), self.min.y.max(o.min.y)),
            pos2(self.max.x.min(o.max.x), self.max.y.min(o.max.y)),
        )
    }
    /// The smallest rectangle round both.
    pub fn union(self, o: Rect) -> Rect {
        Rect::from_min_max(
            pos2(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            pos2(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        )
    }
    pub fn intersects(self, o: Rect) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
    }
    /// Has an area.
    pub fn is_positive(&self) -> bool {
        self.min.x < self.max.x && self.min.y < self.max.y
    }
    pub fn contains(&self, p: Pos2) -> bool {
        self.min.x <= p.x && p.x <= self.max.x && self.min.y <= p.y && p.y <= self.max.y
    }
    pub fn contains_rect(&self, o: Rect) -> bool {
        self.contains(o.min) && self.contains(o.max)
    }
    /// Snapped to the 1/32 point grid every placed rectangle sits on, so sums of
    /// fractions cannot drift apart.
    pub(super) fn round_ui(self) -> Rect {
        Rect::from_min_max(
            pos2(round_ui(self.min.x), round_ui(self.min.y)),
            pos2(round_ui(self.max.x), round_ui(self.max.y)),
        )
    }
    fn include_x(&mut self, x: f32) {
        self.min.x = self.min.x.min(x);
        self.max.x = self.max.x.max(x);
    }
    fn include_y(&mut self, y: f32) {
        self.min.y = self.min.y.min(y);
        self.max.y = self.max.y.max(y);
    }
}

pub(super) fn round_ui(v: f32) -> f32 {
    (v * 32.0).round() / 32.0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    /// Left or top.
    #[default]
    Min,
    Center,
    /// Right or bottom.
    Max,
}

impl Align {
    pub const LEFT: Align = Align::Min;
    pub const RIGHT: Align = Align::Max;

    /// Where a span of `size` starts inside `min..max`.
    pub(super) fn place(self, size: f32, min: f32, max: f32) -> f32 {
        match self {
            Align::Min => min,
            Align::Center => (min + max) / 2.0 - size / 2.0,
            Align::Max => max - size,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Align2(pub [Align; 2]);

impl Align2 {
    pub const LEFT_TOP: Align2 = Align2([Align::Min, Align::Min]);
    pub const LEFT_CENTER: Align2 = Align2([Align::Min, Align::Center]);
    pub const LEFT_BOTTOM: Align2 = Align2([Align::Min, Align::Max]);
    pub const CENTER_CENTER: Align2 = Align2([Align::Center, Align::Center]);
    pub const RIGHT_TOP: Align2 = Align2([Align::Max, Align::Min]);
    pub const RIGHT_CENTER: Align2 = Align2([Align::Max, Align::Center]);

    pub(super) fn align_size_within_rect(self, size: Vec2, frame: Rect) -> Rect {
        let min = pos2(
            self.0[0].place(size.x, frame.min.x, frame.max.x),
            self.0[1].place(size.y, frame.min.y, frame.max.y),
        );
        Rect::from_min_size(min, size)
    }
    /// A `size` rectangle whose own corner, edge or centre is at `pos`.
    pub(super) fn anchor_size(self, pos: Pos2, size: Vec2) -> Rect {
        self.align_size_within_rect(size, Rect::from_min_max(pos, pos))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    LeftToRight,
    RightToLeft,
    TopDown,
}

/// Which way things are added, and how each sits across that direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub(super) main_dir: Direction,
    pub(super) wrap: bool,
    cross_align: Align,
    /// Fill the space both ways: how one widget takes a whole rectangle.
    pub(super) justify: bool,
}

impl Layout {
    const fn new(main_dir: Direction, cross_align: Align) -> Layout {
        Layout {
            main_dir,
            wrap: false,
            cross_align,
            justify: false,
        }
    }
    pub const fn left_to_right(valign: Align) -> Layout {
        Layout::new(Direction::LeftToRight, valign)
    }
    pub const fn right_to_left(valign: Align) -> Layout {
        Layout::new(Direction::RightToLeft, valign)
    }
    pub const fn top_down(halign: Align) -> Layout {
        Layout::new(Direction::TopDown, halign)
    }
    pub(super) fn centered_and_justified(main_dir: Direction) -> Layout {
        Layout {
            justify: true,
            ..Layout::new(main_dir, Align::Center)
        }
    }
    /// The same, but taking no more height or width than the contents need.
    pub(super) fn packed(self) -> Layout {
        let cross_align = match self.cross_align {
            Align::Center => Align::Min,
            other => other,
        };
        Layout {
            cross_align,
            justify: false,
            ..self
        }
    }
    pub(super) fn wrapping(self) -> Layout {
        Layout { wrap: true, ..self }
    }

    pub(super) fn wraps(&self) -> bool {
        self.wrap
    }
    pub(super) fn is_horizontal(&self) -> bool {
        self.main_dir != Direction::TopDown
    }
    pub(super) fn prefer_right_to_left(&self) -> bool {
        self.main_dir == Direction::RightToLeft
            || !self.is_horizontal() && self.cross_align == Align::Max
    }
    /// How the lines of a label line up.
    pub(super) fn horizontal_placement(&self) -> Align {
        match self.main_dir {
            Direction::LeftToRight => Align::Min,
            Direction::RightToLeft => Align::Max,
            Direction::TopDown => self.cross_align,
        }
    }
    fn align2(&self) -> Align2 {
        if self.is_horizontal() {
            Align2([Align::Center, self.cross_align])
        } else {
            Align2([self.cross_align, Align::Center])
        }
    }
}

/// Where the next thing goes, and what has been covered so far.
#[derive(Clone, Copy, Debug)]
pub(super) struct Placer {
    pub layout: Layout,
    /// What the contents cover; grows.
    pub min_rect: Rect,
    /// What the contents were offered; grows only when they overflow it.
    pub max_rect: Rect,
    pub cursor: Rect,
}

impl Placer {
    pub fn new(max_rect: Rect, layout: Layout) -> Placer {
        let mut cursor = max_rect;
        match layout.main_dir {
            Direction::LeftToRight => cursor.max.x = f32::INFINITY,
            Direction::RightToLeft => cursor.min.x = f32::NEG_INFINITY,
            Direction::TopDown => cursor.max.y = f32::INFINITY,
        }
        let mut p = Placer {
            layout,
            min_rect: Rect::NOTHING,
            max_rect,
            cursor,
        };
        let seed = p.space_ignoring_wrap(Vec2::ZERO).center();
        p.min_rect = Rect::from_min_max(seed, seed);
        p
    }

    pub fn available_before_wrap(&self) -> Rect {
        let (c, mut a) = (self.cursor, self.max_rect);
        match self.layout.main_dir {
            Direction::LeftToRight => {
                a.min.x = c.min.x;
                a.max.x = a.max.x.max(c.min.x);
                a.max.y = a.max.y.max(a.min.y);
            }
            Direction::RightToLeft => {
                a.max.x = c.max.x;
                a.min.x = a.min.x.min(c.max.x);
                a.max.y = a.max.y.max(a.min.y);
            }
            Direction::TopDown => {
                a.min.y = c.min.y;
                a.max.y = a.max.y.max(c.min.y);
                a.max.x = a.max.x.max(a.min.x);
            }
        }
        a = a.intersect(c);
        if a.max.x < a.min.x {
            let x = (a.min.x + a.max.x) / 2.0;
            (a.min.x, a.max.x) = (x, x);
        }
        if a.max.y < a.min.y {
            let y = (a.min.y + a.max.y) / 2.0;
            (a.min.y, a.max.y) = (y, y);
        }
        a
    }

    pub fn available_size(&self) -> Vec2 {
        if self.layout.wrap {
            vec2(self.max_rect.width(), self.cursor.height())
        } else {
            self.available_before_wrap().size()
        }
    }

    /// The slot for a child of `size`, on a new row when a wrapping layout is full.
    pub fn next_space(&self, size: Vec2, spacing: Vec2) -> Rect {
        let mut at = *self;
        // Only rows that run left to right wrap; nothing here wraps any other way.
        if self.layout.wrap
            && self.available_before_wrap().width() < size.x
            && self.max_rect.min.x < self.cursor.min.x
        {
            let top = self.min_rect.max.y + spacing.y;
            let height = self.cursor.height().max(size.y);
            at.cursor = Rect::from_min_max(
                pos2(self.max_rect.min.x, top),
                pos2(f32::INFINITY, top + height),
            );
            at.max_rect.max.y = at.max_rect.max.y.max(at.cursor.max.y);
        }
        at.space_ignoring_wrap(size)
    }

    fn space_ignoring_wrap(&self, size: Vec2) -> Rect {
        let available = self.available_before_wrap();
        let room = if self.layout.wrap {
            self.cursor.size()
        } else {
            available.size()
        };
        let horizontal = self.layout.is_horizontal();
        let centred = self.layout.cross_align == Align::Center;
        let mut frame = size;
        if (!horizontal && centred) || self.layout.justify {
            frame.x = frame.x.max(room.x);
        }
        if (horizontal && centred) || self.layout.justify {
            frame.y = frame.y.max(room.y);
        }
        let align = match self.layout.main_dir {
            Direction::LeftToRight => Align2([Align::Min, self.layout.cross_align]),
            Direction::RightToLeft => Align2([Align::Max, self.layout.cross_align]),
            Direction::TopDown => Align2([self.layout.cross_align, Align::Min]),
        };
        let mut rect = align.align_size_within_rect(frame, available);
        if horizontal && rect.min.y < self.cursor.min.y {
            // Too tall for the row: grow down, not up over what is above.
            rect = rect.translate(vec2(0.0, self.cursor.min.y - rect.min.y));
        }
        rect.round_ui()
    }

    /// Where in its slot a child of `size` sits.
    pub fn justify_and_align(&self, slot: Rect, mut size: Vec2) -> Rect {
        if self.layout.justify {
            size = size.max(slot.size());
        }
        self.align_within(size, slot)
    }

    pub fn align_within(&self, size: Vec2, slot: Rect) -> Rect {
        self.layout
            .align2()
            .align_size_within_rect(size, slot)
            .round_ui()
    }

    pub fn advance_after(&mut self, slot: Rect, widget: Rect, spacing: Vec2) {
        let c = &mut self.cursor;
        if self.layout.wrap {
            if c.intersects(slot.shrink(1.0)) {
                *c = c.union(slot);
            } else {
                // The child opened a new row; the cursor follows it there.
                *c = Rect::from_min_max(slot.min, pos2(f32::INFINITY, slot.max.y));
            }
        } else if self.layout.is_horizontal() {
            c.min.y = c.min.y.min(slot.min.y);
            c.max.y = c.max.y.max(slot.max.y);
        } else {
            c.min.x = c.min.x.min(slot.min.x);
            c.max.x = c.max.x.max(slot.max.x);
        }
        match self.layout.main_dir {
            Direction::LeftToRight => c.min.x = widget.max.x + spacing.x,
            Direction::RightToLeft => c.max.x = widget.min.x - spacing.x,
            Direction::TopDown => c.min.y = widget.max.y + spacing.y,
        }
        self.include(slot);
    }

    /// Leave a gap.
    pub fn advance(&mut self, amount: f32) {
        match self.layout.main_dir {
            Direction::LeftToRight => {
                self.cursor.min.x += amount;
                self.include_x(self.cursor.min.x);
            }
            Direction::RightToLeft => {
                self.cursor.max.x -= amount;
                self.include_x(self.cursor.max.x);
            }
            Direction::TopDown => {
                self.cursor.min.y += amount;
                self.include_y(self.cursor.min.y);
            }
        }
    }

    pub fn include(&mut self, r: Rect) {
        self.min_rect = self.min_rect.union(r);
        self.max_rect = self.max_rect.union(r);
    }
    fn include_x(&mut self, x: f32) {
        self.min_rect.include_x(x);
        self.max_rect.include_x(x);
        self.cursor.include_x(x);
    }
    fn include_y(&mut self, y: f32) {
        self.min_rect.include_y(y);
        self.max_rect.include_y(y);
        self.cursor.include_y(y);
    }

    pub fn set_min_width(&mut self, width: f32) {
        let r = self.probe(vec2(width, 0.0));
        self.include_x(r.min.x);
        self.include_x(r.max.x);
    }
    pub fn set_max_width(&mut self, width: f32) {
        let r = self.probe(vec2(width, 0.0));
        self.max_rect.min.x = r.min.x.min(self.min_rect.min.x);
        self.max_rect.max.x = r.max.x.max(self.min_rect.max.x);
        self.max_rect = self.max_rect.union(self.min_rect);
        self.cursor.min.x = self.max_rect.min.x;
        self.cursor.max.x = self.max_rect.max.x;
    }
    fn probe(&self, size: Vec2) -> Rect {
        self.align_within(size, self.space_ignoring_wrap(size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 220.0));
    const GAP: Vec2 = vec2(8.0, 3.0);

    fn add(p: &mut Placer, size: Vec2) -> Rect {
        let slot = p.next_space(size, GAP);
        let rect = p.justify_and_align(slot, size);
        p.advance_after(slot, rect, GAP);
        rect
    }

    #[test]
    fn a_column_stacks_down_and_centres_across() {
        let mut p = Placer::new(ROOM, Layout::top_down(Align::Center));
        assert_eq!(add(&mut p, vec2(40.0, 10.0)).min, pos2(40.0, 20.0));
        assert_eq!(add(&mut p, vec2(20.0, 10.0)).min, pos2(50.0, 33.0));
        // A centred column claims its whole width, not just what its widest child took.
        assert_eq!(p.min_rect.width(), 100.0);
    }

    #[test]
    fn a_row_from_the_right_leaves_the_left_free() {
        let mut p = Placer::new(ROOM, Layout::right_to_left(Align::Min));
        assert_eq!(add(&mut p, vec2(30.0, 10.0)).min, pos2(80.0, 20.0));
        assert_eq!(add(&mut p, vec2(30.0, 10.0)).min, pos2(42.0, 20.0));
        assert_eq!(p.available_before_wrap().width(), 24.0);
    }

    #[test]
    fn a_wrapping_row_starts_again_below_when_it_is_full() {
        let line = Rect::from_min_size(ROOM.min, vec2(ROOM.width(), 10.0));
        let mut p = Placer::new(line, Layout::left_to_right(Align::Center).wrapping());
        assert_eq!(add(&mut p, vec2(60.0, 10.0)).min, pos2(10.0, 20.0));
        assert_eq!(add(&mut p, vec2(60.0, 10.0)).min, pos2(10.0, 33.0));
        assert_eq!(add(&mut p, vec2(20.0, 10.0)).min, pos2(78.0, 33.0));
    }

    #[test]
    fn a_justified_layout_gives_one_child_everything() {
        let mut p = Placer::new(ROOM, Layout::centered_and_justified(Direction::TopDown));
        assert_eq!(add(&mut p, vec2(5.0, 5.0)), ROOM);
    }
}
