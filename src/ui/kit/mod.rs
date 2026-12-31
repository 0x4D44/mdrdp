//! A small immediate-mode toolkit: enough for the launcher, the dialogs and the
//! diagnostics windows, drawn into ordinary pixels.
//!
//! A screen is a function that runs every frame, places things from the top, and learns
//! from each what the pointer did to it. [`Context`] keeps what must outlive a frame:
//! focus, scroll offsets, carets, text layouts and glyph images. Nothing here opens a
//! window ([`super::host`] does), so a screen lays out the same in a test.
//!
//! The names and the placement rules are egui's, which these screens were first written
//! for; what they do not use is not here.

mod context;
mod field;
mod geom;
mod paint;
mod style;
mod text;
mod ui;
mod widgets;

pub use context::{
    Context, Event, FullOutput, Id, InputState, Key, Memory, Modifiers, PlacedText, PointerButton,
    RawInput, ViewportCommand,
};
pub use field::TextEdit;
pub use geom::{Align, Align2, Layout, Pos2, Rangef, Rect, Vec2, pos2, vec2};
pub use paint::{ColorImage, Sheet};
pub use style::{Color32, CornerRadius, Margin, Palette, Spacing, Stroke, StrokeKind};
pub use text::{Face, FontId, Fonts, Galley, LayoutJob, TextFormat, TextWrapping};
pub use ui::{InnerResponse, Painter, Response, Sense, Ui, UiBuilder};
pub use widgets::{
    Area, CentralPanel, CollapsingHeader, Frame, Image, Label, Panel, RichText, ScrollArea, Widget,
};
