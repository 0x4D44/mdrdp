//! Colours, strokes, corners, margins and the numbers widgets share.

use super::geom::{Rect, Vec2, pos2, vec2};
use super::text::FontId;

/// sRGB with the colour already multiplied by the alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color32([u8; 4]);

impl Color32 {
    pub const TRANSPARENT: Color32 = Color32([0; 4]);
    pub const WHITE: Color32 = Color32([255; 4]);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Color32 {
        Color32([r, g, b, 255])
    }
    pub const fn from_rgba_premultiplied(r: u8, g: u8, b: u8, a: u8) -> Color32 {
        Color32([r, g, b, a])
    }
    pub const fn r(self) -> u8 {
        self.0[0]
    }
    pub const fn g(self) -> u8 {
        self.0[1]
    }
    pub const fn b(self) -> u8 {
        self.0[2]
    }
    pub const fn a(self) -> u8 {
        self.0[3]
    }
    /// Faded: every channel times `factor`.
    pub fn gamma_multiply(self, factor: f32) -> Color32 {
        Color32(self.0.map(|v| (f32::from(v) * factor + 0.5) as u8))
    }
}

/// Corner radii in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CornerRadius {
    pub nw: u8,
    pub ne: u8,
    pub sw: u8,
    pub se: u8,
}

impl CornerRadius {
    pub const ZERO: CornerRadius = CornerRadius::same(0);

    pub const fn same(r: u8) -> CornerRadius {
        CornerRadius {
            nw: r,
            ne: r,
            sw: r,
            se: r,
        }
    }
}

impl From<u8> for CornerRadius {
    fn from(r: u8) -> CornerRadius {
        CornerRadius::same(r)
    }
}
impl From<f32> for CornerRadius {
    fn from(r: f32) -> CornerRadius {
        CornerRadius::same(r.round() as u8)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color32,
}

impl Stroke {
    pub const NONE: Stroke = Stroke {
        width: 0.0,
        color: Color32::TRANSPARENT,
    };

    pub const fn new(width: f32, color: Color32) -> Stroke {
        Stroke { width, color }
    }
    pub(super) fn is_empty(self) -> bool {
        self.width <= 0.0 || self.color.a() == 0
    }
}

/// Which side of a rectangle's edge its outline is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeKind {
    Inside,
    Outside,
}

/// Space inside a frame, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margin {
    pub left: i8,
    pub right: i8,
    pub top: i8,
    pub bottom: i8,
}

impl Margin {
    pub const ZERO: Margin = Margin::same(0);

    pub const fn same(m: i8) -> Margin {
        Margin::symmetric(m, m)
    }
    pub const fn symmetric(x: i8, y: i8) -> Margin {
        Margin {
            left: x,
            right: x,
            top: y,
            bottom: y,
        }
    }
    pub(super) fn sum(self) -> Vec2 {
        vec2(
            f32::from(self.left) + f32::from(self.right),
            f32::from(self.top) + f32::from(self.bottom),
        )
    }
    /// `r` with this much added round it, plus `extra` on every side.
    pub(super) fn outset(self, r: Rect, extra: f32) -> Rect {
        Rect::from_min_max(
            pos2(
                r.min.x - f32::from(self.left) - extra,
                r.min.y - f32::from(self.top) - extra,
            ),
            pos2(
                r.max.x + f32::from(self.right) + extra,
                r.max.y + f32::from(self.bottom) + extra,
            ),
        )
    }
    /// `r` with this much taken off, plus `extra` on every side; never inside out.
    pub(super) fn inset(self, r: Rect, extra: f32) -> Rect {
        let min = pos2(
            r.min.x + f32::from(self.left) + extra,
            r.min.y + f32::from(self.top) + extra,
        );
        let max = pos2(
            (r.max.x - f32::from(self.right) - extra).max(min.x),
            (r.max.y - f32::from(self.bottom) - extra).max(min.y),
        );
        Rect::from_min_max(min, max)
    }
}

/// Gaps between things.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub item_spacing: Vec2,
}

impl Default for Spacing {
    fn default() -> Spacing {
        Spacing {
            item_spacing: vec2(8.0, 3.0),
        }
    }
}

/// The least height of a row of controls.
pub(super) const INTERACT_HEIGHT: f32 = 18.0;
/// Space round the words of a stock button.
pub(super) const BUTTON_PADDING: Vec2 = vec2(4.0, 1.0);
/// How far a collapsing section sets its body in, and the box its arrow sits in.
pub(super) const INDENT: f32 = 18.0;
pub(super) const ICON: f32 = 14.0;
pub(super) const ICON_GAP: f32 = 4.0;

/// The colours of the stock widgets; screens paint everything else themselves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: Color32,
    /// A control at rest, under the pointer, and pressed: its fill and its text.
    pub rest: (Color32, Color32),
    pub hovered: (Color32, Color32),
    pub pressed: (Color32, Color32),
    pub selected: (Color32, Color32),
    /// The ground of a text field.
    pub field: Color32,
    pub hover_edge: Color32,
    /// The line beside what a collapsing section shows.
    pub rule: Color32,
    pub caret: Color32,
    /// The font of a stock widget given none.
    pub font: FontId,
}
