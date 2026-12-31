//! The stock widgets and containers.

use super::context::{Context, Id, Role};
use super::geom::{Align, Align2, Layout, Pos2, Rect, Vec2, pos2, vec2};
use super::paint::{ColorImage, Shape};
use super::style::{
    BUTTON_PADDING, Color32, CornerRadius, ICON, ICON_GAP, INDENT, INTERACT_HEIGHT, Margin, Stroke,
    StrokeKind,
};
use super::text::{FontId, Galley, LayoutJob, TextFormat};
use super::ui::{InnerResponse, Response, Sense, Ui, UiBuilder};
use std::hash::Hash;
use std::sync::Arc;

pub trait Widget {
    fn ui(self, ui: &mut Ui) -> Response;
}

/// Words and how they look. What is not set follows the palette.
#[derive(Clone, Debug)]
pub struct RichText {
    text: String,
    font: Option<FontId>,
    color: Option<Color32>,
    line_height: Option<f32>,
    letter_spacing: f32,
}

impl RichText {
    pub fn new(text: impl Into<String>) -> RichText {
        RichText {
            text: text.into(),
            font: None,
            color: None,
            line_height: None,
            letter_spacing: 0.0,
        }
    }
    pub fn font(self, font: FontId) -> RichText {
        RichText {
            font: Some(font),
            ..self
        }
    }
    pub fn color(self, color: Color32) -> RichText {
        RichText {
            color: Some(color),
            ..self
        }
    }
    pub fn line_height(self, line_height: Option<f32>) -> RichText {
        RichText {
            line_height,
            ..self
        }
    }
    pub fn extra_letter_spacing(self, letter_spacing: f32) -> RichText {
        RichText {
            letter_spacing,
            ..self
        }
    }
    pub(super) fn job(self, ui: &Ui, width: f32) -> LayoutJob {
        let palette = ui.ctx().state().palette;
        let format = TextFormat {
            font_id: self.font.unwrap_or(palette.font),
            color: self.color.unwrap_or(palette.text),
            extra_letter_spacing: self.letter_spacing,
            line_height: self.line_height,
        };
        LayoutJob::single(self.text, format, width)
    }
}

impl<T: Into<String>> From<T> for RichText {
    fn from(text: T) -> RichText {
        RichText::new(text)
    }
}

/// Words that wrap to the width there is, and can be selected and copied.
pub struct Label(RichText);

impl Label {
    pub fn new(text: impl Into<RichText>) -> Label {
        Label(text.into())
    }
}

impl Widget for Label {
    fn ui(self, ui: &mut Ui) -> Response {
        let layout = ui.placer.layout;
        let (pos, galley, response) = if layout.wraps() {
            // Start where the row has got to, and carry on under it.
            let width = ui.available_width();
            let left = ui.max_rect().min.x;
            let cursor = ui.placer.cursor;
            let mut job = self.0.job(ui, width);
            job.indent_first_row(width - ui.available().width());
            job.first_row_min_height = cursor.height();
            let galley = ui.painter().layout_job(job);
            let pos = pos2(left, cursor.min.y);
            let id = ui.auto_id();
            let mut response: Option<Response> = None;
            for row in &galley.rows {
                let r = ui.allocate_words(row.rect().translate(pos - Pos2::ZERO), id);
                response = Some(match response {
                    Some(first) => first.merge(&r),
                    None => r,
                });
            }
            let response = response.expect("text always has a row");
            (pos, galley, response)
        } else {
            let width = if layout.is_horizontal() {
                f32::INFINITY
            } else {
                ui.available_width()
            };
            let mut job = self.0.job(ui, width);
            job.halign = layout.horizontal_placement();
            let halign = job.halign;
            let galley = ui.painter().layout_job(job);
            let (rect, response) = ui.allocate_words_sized(galley.size());
            let pos = match halign {
                Align::Min => rect.min,
                Align::Center => pos2(rect.center().x, rect.min.y),
                Align::Max => rect.right_top(),
            };
            (pos, galley, response)
        };
        select_words(ui, &response, pos, &galley);
        ui.painter().galley(pos, galley);
        response
    }
}

/// Lets the pointer drag over a label's words, and copies them.
fn select_words(ui: &Ui, response: &Response, pos: Pos2, galley: &Galley) {
    let mut state = ui.ctx().state();
    let id = response.id;
    if response.touch.hovered {
        state.over_text = true;
    }
    let at = |p: Pos2| galley.letter_at(p - (pos - Pos2::ZERO));
    if let Some(p) = response.touch.pressed_at {
        let i = at(p);
        state.selection = Some((id, i, i));
    }
    if response.touch.held
        && let Some(p) = state.input.pointer
        && let Some((_, from, _)) = state.selection.filter(|s| s.0 == id)
    {
        state.selection = Some((id, from, at(p)));
    }
    if response.touch.clicks == 2 {
        state.selection = Some((id, 0, galley.letters()));
    }
    let Some((_, a, b)) = state.selection.filter(|s| s.0 == id && s.1 != s.2) else {
        return;
    };
    let (from, to) = (a.min(b), a.max(b));
    if state.input.events.contains(&super::Event::Copy) {
        state.copied = Some(galley.letters_between(from, to));
    }
    let fill = state.palette.selected.0;
    drop(state);
    for r in galley.marks(from, to) {
        ui.painter()
            .rect_filled(r.translate(pos - Pos2::ZERO), 0.0, fill);
    }
}

/// A picture, stretched to the size given.
pub struct Image {
    image: Arc<ColorImage>,
    size: Vec2,
}

impl Image {
    pub fn new(image: &Arc<ColorImage>) -> Image {
        Image {
            image: image.clone(),
            size: Vec2::ZERO,
        }
    }
    pub fn fit_to_exact_size(self, size: Vec2) -> Image {
        Image { size, ..self }
    }
}

impl Widget for Image {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(self.size, Sense::hover());
        ui.painter().add(Shape::Image {
            rect,
            image: self.image,
        });
        response
    }
}

impl Ui {
    /// A box with a tick in it, or not, and words beside it.
    pub fn checkbox(&mut self, checked: &mut bool, text: impl Into<RichText>) -> Response {
        let job = text.into().job(self, f32::INFINITY);
        let galley = self.painter().layout_job(job);
        let size = vec2(
            ICON + ICON_GAP + galley.size().x,
            galley.size().y.max(ICON).max(INTERACT_HEIGHT),
        );
        let (rect, response) = self.allocate_exact_size(size, Sense::click());
        if response.clicked() {
            *checked = !*checked;
        }
        let (fill, ink, edge) = self.look(&response);
        let square = Rect::from_center_size(
            pos2(rect.min.x + ICON / 2.0, rect.center().y),
            Vec2::splat(ICON),
        );
        let p = self.painter();
        p.rect(square, 2.0, fill, edge, StrokeKind::Inside);
        if *checked {
            let r = Rect::from_center_size(square.center(), Vec2::splat(8.0));
            let tick = vec![
                r.left_center(),
                pos2(r.center().x, r.bottom()),
                r.right_top(),
            ];
            p.line(tick, Stroke::new(1.0, ink));
        }
        let y = rect.center().y - galley.size().y / 2.0;
        p.galley(pos2(square.max.x + ICON_GAP, y), galley);
        response
    }

    /// Words that light up while they are the choice made.
    pub fn selectable_label(&mut self, selected: bool, text: impl Into<RichText>) -> Response {
        let job = text.into().job(self, f32::INFINITY);
        let galley = self.painter().layout_job(job);
        let mut size = galley.size() + BUTTON_PADDING * 2.0;
        size.y = size.y.max(INTERACT_HEIGHT);
        let (rect, response) = self.allocate_exact_size(size, Sense::click());
        let (fill, _, edge) = self.look(&response);
        if selected || response.hovered() || response.touch.held {
            let fill = if selected {
                self.ctx().state().palette.selected.0
            } else {
                fill
            };
            self.painter()
                .rect(rect, 2.0, fill, edge, StrokeKind::Inside);
        }
        let at = Align2::CENTER_CENTER.anchor_size(rect.center(), galley.size());
        self.painter().galley(at.min, galley);
        response
    }

    /// The fill, ink and edge of a control, by what the pointer is doing to it.
    fn look(&self, response: &Response) -> (Color32, Color32, Stroke) {
        let state = self.ctx().state();
        let p = &state.palette;
        let focused = state.memory.has_focus(response.id);
        let (look, edge) = if response.touch.held {
            (p.pressed, Stroke::new(1.0, p.hover_edge))
        } else if response.hovered() || focused {
            (p.hovered, Stroke::new(1.0, p.hover_edge))
        } else {
            (p.rest, Stroke::NONE)
        };
        (look.0, look.1, edge)
    }

    fn allocate_words(&mut self, rect: Rect, id: Id) -> Response {
        self.take(rect);
        self.touch(rect, id, Role::Words)
    }
    fn allocate_words_sized(&mut self, size: Vec2) -> (Rect, Response) {
        let slot = self.allocate(size);
        let rect = self.placer.align_within(size, slot);
        let id = self.auto_id();
        (rect, self.touch(slot, id, Role::Words))
    }
}

/// Fill, edge and space round some contents.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    fill: Color32,
    stroke: Stroke,
    radius: CornerRadius,
    margin: Margin,
}

impl Frame {
    pub const NONE: Frame = Frame {
        fill: Color32::TRANSPARENT,
        stroke: Stroke::NONE,
        radius: CornerRadius::ZERO,
        margin: Margin::ZERO,
    };

    pub fn new() -> Frame {
        Frame::NONE
    }
    pub fn fill(self, fill: Color32) -> Frame {
        Frame { fill, ..self }
    }
    pub fn stroke(self, stroke: Stroke) -> Frame {
        Frame { stroke, ..self }
    }
    pub fn corner_radius(self, radius: impl Into<CornerRadius>) -> Frame {
        Frame {
            radius: radius.into(),
            ..self
        }
    }
    pub fn inner_margin(self, margin: impl Into<Margin>) -> Frame {
        Frame {
            margin: margin.into(),
            ..self
        }
    }

    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        // Its place is under the contents, which decide its size.
        let under = ui.painter().add(Shape::Nothing);
        let room = self.margin.inset(ui.available(), self.stroke.width);
        let mut child = ui.new_child(UiBuilder::new().max_rect(room));
        let inner = add(&mut child);
        let content = child.min_rect();
        let filled = self.margin.outset(content, 0.0);
        ui.painter().set(
            under,
            Shape::Rect {
                rect: filled,
                radius: self.radius,
                fill: self.fill,
                stroke: self.stroke,
                kind: StrokeKind::Outside,
            },
        );
        let outer = filled.expand(self.stroke.width);
        let response = ui.allocate_rect(outer, Sense::hover());
        InnerResponse { inner, response }
    }
}

/// A strip across the top or the bottom of what is left.
pub struct Panel {
    top: bool,
    height: f32,
    frame: Frame,
}

impl Panel {
    /// The names are only for the reader: nothing about a panel outlives its frame.
    pub fn top(_name: &str) -> Panel {
        Panel {
            top: true,
            height: 0.0,
            frame: Frame::NONE,
        }
    }
    pub fn bottom(name: &str) -> Panel {
        Panel {
            top: false,
            ..Panel::top(name)
        }
    }
    /// Its whole height, margins and all.
    pub fn exact_size(self, height: f32) -> Panel {
        Panel { height, ..self }
    }
    pub fn frame(self, frame: Frame) -> Panel {
        Panel { frame, ..self }
    }

    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let mut rect = ui.available();
        if self.top {
            rect.max.y = rect.min.y + self.height;
        } else {
            rect.min.y = rect.max.y - self.height;
        }
        let shown = fill_rect(ui, rect, self.frame, add);
        // What follows has the rest.
        if self.top {
            ui.placer.cursor.min.y = rect.max.y;
        } else {
            ui.placer.max_rect.max.y = rect.min.y;
            ui.placer.cursor.max.y = rect.min.y;
        }
        shown
    }
}

/// All that is left.
#[derive(Default)]
pub struct CentralPanel {
    frame: Frame,
}

impl CentralPanel {
    pub fn frame(self, frame: Frame) -> CentralPanel {
        CentralPanel { frame }
    }
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let mut rect = ui.available();
        rect.max = ui.max_rect().max;
        fill_rect(ui, rect, self.frame, add)
    }
}

/// Fills all of `rect` whatever the size of the contents, and clips them to it.
fn fill_rect<R>(
    ui: &mut Ui,
    rect: Rect,
    frame: Frame,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let layout = Layout::top_down(Align::Min);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.clip_to(ui.painter().clip.intersect(rect));
    let shown = frame.show(&mut child, |ui| {
        ui.placer.include(ui.max_rect());
        add(ui)
    });
    ui.placer.include(rect);
    shown
}

/// Contents floating over everything drawn so far.
pub struct Area {
    id: Id,
    at: Placement,
}

enum Placement {
    /// The top left corner.
    Fixed(Pos2),
    /// Lined up with the window.
    Anchored(Align2, Vec2),
}

impl Area {
    pub fn new(id: Id) -> Area {
        Area {
            id,
            at: Placement::Fixed(Pos2::ZERO),
        }
    }
    pub fn fixed_pos(self, at: Pos2) -> Area {
        Area {
            at: Placement::Fixed(at),
            ..self
        }
    }
    pub fn anchor(self, align: Align2, offset: Vec2) -> Area {
        Area {
            at: Placement::Anchored(align, offset),
            ..self
        }
    }

    pub fn show<R>(self, ctx: &Context, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let screen = ctx.content_rect();
        let mut state = ctx.state();
        let sheet = state.open_sheet(self.id);
        let known = state.area_sizes.get(&self.id).copied();
        let min = match self.at {
            Placement::Fixed(at) => at,
            Placement::Anchored(align, offset) => {
                let size = known.unwrap_or_default();
                align.align_size_within_rect(size, screen).min + offset
            }
        };
        let ppp = state.scale();
        drop(state);
        let min = pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
        let room = match known.filter(|_| matches!(self.at, Placement::Anchored(..))) {
            Some(size) => Rect::from_min_size(min, size),
            None => Rect::from_min_max(min, pos2(screen.max.x.max(min.x), screen.max.y.max(min.y))),
        };
        let measuring = known.is_none();
        let layout = Layout::top_down(Align::Min);
        let mut ui = Ui::on_sheet(ctx.clone(), sheet, self.id, room, layout).measuring(measuring);
        let inner = add(&mut ui);
        let rect = ui.min_rect();
        let response = ui.interact(rect, self.id, Sense::hover());
        let mut state = ctx.state();
        state.sheets[sheet].rect = rect;
        if known != Some(rect.size()) {
            state.area_sizes.insert(self.id, rect.size());
            if matches!(self.at, Placement::Anchored(..)) {
                // Only now is it known where it belongs: show it there next frame.
                state.repaint_after(std::time::Duration::ZERO);
                if known.is_none() {
                    state.sheets[sheet].clear();
                }
            }
        }
        InnerResponse { inner, response }
    }
}

/// Contents taller than their space, moved by the wheel and by a bar at the right.
pub struct ScrollArea {
    id: Option<Id>,
    max_height: f32,
    shrink: [bool; 2],
}

impl ScrollArea {
    pub fn vertical() -> ScrollArea {
        ScrollArea {
            id: None,
            max_height: f32::INFINITY,
            shrink: [true, true],
        }
    }
    /// Tells apart areas that take turns in one place, so that each keeps its offset.
    pub fn id_salt(self, name: impl Hash) -> ScrollArea {
        ScrollArea {
            id: Some(Id::new(name)),
            ..self
        }
    }
    pub fn max_height(self, max_height: f32) -> ScrollArea {
        ScrollArea { max_height, ..self }
    }
    /// Whether to be no wider, and no taller, than the contents.
    pub fn auto_shrink(self, shrink: [bool; 2]) -> ScrollArea {
        ScrollArea { shrink, ..self }
    }

    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        const BAR: f32 = 10.0;
        let id = self.id.unwrap_or_else(|| ui.auto_id());
        let mut view = ui.available();
        view.max.y = view.max.y.min(view.min.y + self.max_height);
        let room = view.height();
        let (mut offset, was) = ui
            .ctx()
            .state()
            .scroll
            .get(&id)
            .copied()
            .unwrap_or_default();
        let most = (was - room).max(0.0);
        let bar_id = id.with("bar");

        // Last frame's bar first, so that it goes with the pointer without a lag.
        let track = Rect::from_min_max(pos2(view.max.x - BAR, view.min.y), view.max);
        let mut bar_look = None;
        if most > 0.0 {
            let bar = ui.touch(track, bar_id, Role::Words);
            let length = (room * room / was).max(12.0);
            let state = &mut *ui.ctx().state();
            if let Some(p) = state.input.pointer.filter(|_| bar.touch.held) {
                offset = (p.y - track.min.y - length / 2.0) / (room - length) * most;
            } else if state
                .sheet_has_pointer(ui.painter().sheet)
                .is_some_and(|p| view.intersect(ui.painter().clip).contains(p))
            {
                offset -= state.input.scroll.y;
                // What this took, an area round it does not take as well.
                if (0.0..=most).contains(&offset) {
                    state.input.scroll.y = 0.0;
                }
            }
            offset = offset.clamp(0.0, most);
            if bar.touch.hovered || bar.touch.held {
                bar_look = Some(length);
            }
        } else {
            offset = 0.0;
        }

        let ppp = ui.ctx().pixels_per_point();
        let top = view.min.y - (offset * ppp).round() / ppp;
        let mut child = ui.new_child(
            UiBuilder::new().max_rect(Rect::from_min_size(pos2(view.min.x, top), view.size())),
        );
        child.clip_to(ui.painter().clip.intersect(view));
        let inner = add(&mut child);
        let content = child.min_rect().size();

        if most > 0.0 {
            // Again, to be on top of the contents when the pointer looks for it.
            ui.touch(track, bar_id, Role::Words);
        }
        if let Some(length) = bar_look {
            let y = track.min.y + offset / most * (room - length);
            let handle = Rect::from_min_size(pos2(track.min.x + 1.0, y), vec2(8.0, length));
            let fill = ui.ctx().state().palette.hover_edge;
            ui.painter().rect_filled(handle, 4.0, fill);
        }
        let height = content.y;
        ui.ctx().state().scroll.insert(id, (offset, height));
        if height != was && height > room {
            // The offset may have to change to fit.
            ui.ctx().state().repaint_after(std::time::Duration::ZERO);
        }
        let size = vec2(
            if self.shrink[0] {
                content.x
            } else {
                content.x.max(view.width())
            },
            if self.shrink[1] {
                content.y.min(room)
            } else {
                room
            },
        );
        let response = ui.allocate_rect(Rect::from_min_size(view.min, size), Sense::hover());
        InnerResponse { inner, response }
    }
}

/// A heading that hides what is under it until asked.
pub struct CollapsingHeader {
    text: RichText,
    open: bool,
}

pub struct CollapsingResponse {
    pub header_response: Response,
}

impl CollapsingHeader {
    pub fn new(text: impl Into<RichText>) -> CollapsingHeader {
        CollapsingHeader {
            text: text.into(),
            open: false,
        }
    }
    /// The caller keeps whether it is open, and changes that when the header is clicked.
    pub fn open(self, open: bool) -> CollapsingHeader {
        CollapsingHeader { open, ..self }
    }

    pub fn show(self, ui: &mut Ui, add: impl FnOnce(&mut Ui)) -> CollapsingResponse {
        let width = ui.available_width() - INDENT;
        let job = self.text.job(ui, width);
        let galley = ui.painter().layout_job(job);
        let size = vec2(
            (INDENT + galley.size().x + BUTTON_PADDING.x).max(40.0),
            (galley.size().y + BUTTON_PADDING.y * 2.0).max(INTERACT_HEIGHT),
        );
        let (rect, header_response) = ui.allocate_exact_size(size, Sense::click());
        let (_, ink, _) = ui.look(&header_response);
        let icon = Rect::from_center_size(
            pos2(rect.min.x + INDENT / 2.0, rect.center().y),
            Vec2::splat(ICON * 0.75),
        );
        let points = if self.open {
            vec![
                icon.left_top(),
                icon.right_top(),
                pos2(icon.center().x, icon.max.y),
            ]
        } else {
            vec![icon.left_top(), icon.right_center(), icon.left_bottom()]
        };
        ui.painter().add(Shape::Points {
            points,
            fill: ink,
            stroke: Stroke::NONE,
        });
        let y = rect.center().y - galley.size().y / 2.0;
        ui.painter().galley(pos2(rect.min.x + INDENT, y), galley);

        if self.open {
            let mut room = ui.available();
            room.min.x += INDENT;
            let mut child = ui.new_child(UiBuilder::new().max_rect(room));
            add(&mut child);
            let body = child.min_rect();
            let edge = ui.ctx().state().palette.rule;
            ui.painter().vline(
                room.min.x - INDENT / 2.0,
                room.min.y..=body.max.y - 2.0,
                Stroke::new(1.0, edge),
            );
            let from = pos2(room.min.x - INDENT, body.min.y);
            ui.allocate_rect(Rect::from_min_max(from, body.max), Sense::hover());
        }
        CollapsingResponse { header_response }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Event, RawInput};
    use super::*;
    use crate::ui::theme;

    fn frame(
        ctx: &Context,
        events: Vec<Event>,
        screen: impl FnOnce(&mut Ui),
    ) -> super::super::FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 100.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, screen)
    }

    #[test]
    fn the_wheel_moves_contents_no_further_than_their_end() {
        let ctx = theme::context();
        let show = |events| {
            let out = frame(&ctx, events, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    for i in 0..20 {
                        ui.label(format!("line {i}"));
                    }
                });
            });
            out.texts[19].rect
        };
        let start = show(vec![]);
        assert!(start.min.y > 100.0, "the last line starts out of sight");
        let over = Event::PointerMoved(pos2(20.0, 50.0));
        let moved = show(vec![over, Event::Scroll(vec2(0.0, -30.0))]);
        assert_eq!(moved.min.y, start.min.y - 30.0);
        let end = show(vec![Event::Scroll(vec2(0.0, -9999.0))]);
        assert!((end.max.y - 100.0).abs() < 1.0, "{end:?}");
        let back = show(vec![Event::Scroll(vec2(0.0, 9999.0))]);
        assert_eq!(back, start);
    }

    #[test]
    fn the_scroll_bar_can_be_dragged_over_rows_that_fill_the_width() {
        let ctx = theme::context();
        let mut clicked = false;
        let mut show = |events| {
            let mut top = 0.0;
            frame(&ctx, events, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    for i in 0..20 {
                        let row = vec2(ui.available_width(), 20.0);
                        let (rect, row) = ui.allocate_exact_size(row, Sense::click());
                        clicked |= row.clicked();
                        if i == 0 {
                            top = rect.min.y;
                        }
                    }
                });
            });
            top
        };
        let button = |y, pressed| Event::PointerButton {
            pos: pos2(296.0, y),
            button: super::super::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let start = show(vec![]);
        show(vec![Event::PointerMoved(pos2(296.0, 10.0))]);
        show(vec![button(10.0, true)]);
        show(vec![Event::PointerMoved(pos2(296.0, 99.0))]);
        let end = show(vec![button(99.0, false)]);
        assert!(end < start - 200.0, "{start} to {end}");
        assert!(!clicked);
    }

    #[test]
    fn a_dialog_with_buttons_at_the_right_is_no_taller_than_they_are() {
        let ctx = theme::context();
        let mut height = 0.0;
        for _ in 0..3 {
            frame(&ctx, vec![], |ui| {
                let shown = Area::new(Id::new("a"))
                    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ui.ctx(), |ui| {
                        ui.set_width(100.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.allocate_exact_size(vec2(20.0, 30.0), Sense::hover());
                        });
                    });
                height = shown.response.rect.height();
            });
            assert_eq!(height, 30.0);
        }
    }
    #[test]
    fn a_centred_dialog_never_shows_off_centre() {
        let ctx = theme::context();
        let screen = |ui: &mut Ui| {
            Area::new(Id::new("a"))
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ui.ctx(), |ui| ui.label("hello"));
        };
        // Its size is only known once it has been laid out.
        let out = frame(&ctx, vec![], screen);
        assert_eq!((out.texts.len(), out.repaint_after.is_some()), (0, true));
        let out = frame(&ctx, vec![], screen);
        assert_eq!(out.texts.len(), 1);
        let c = out.texts[0].rect.center();
        assert!(c.distance(pos2(150.0, 50.0)) < 1.0, "{c:?}");
    }

    #[test]
    fn dragging_over_words_selects_them_for_copying() {
        let ctx = theme::context();
        let screen = |ui: &mut Ui| {
            ui.label("first words");
        };
        let at = frame(&ctx, vec![], screen).texts[0].rect;
        let y = at.center().y;
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, y),
            button: super::super::PointerButton::Primary,
            pressed,
            modifiers: super::super::Modifiers::NONE,
        };
        frame(&ctx, vec![button(at.min.x, true)], screen);
        frame(&ctx, vec![Event::PointerMoved(pos2(400.0, y))], screen);
        frame(&ctx, vec![button(400.0, false)], screen);
        let copied = frame(&ctx, vec![Event::Copy], screen).copied;
        assert_eq!(copied.as_deref(), Some("first words"));
    }

    #[test]
    fn a_disabled_control_is_deaf() {
        let ctx = theme::context();
        let mut on = false;
        let mut at = Rect::NOTHING;
        frame(&ctx, vec![], |ui| at = ui.checkbox(&mut on, "x").rect);
        let tap = |pressed| Event::PointerButton {
            pos: at.center(),
            button: super::super::PointerButton::Primary,
            pressed,
            modifiers: super::super::Modifiers::NONE,
        };
        let taps = || vec![tap(true), tap(false)];
        frame(&ctx, taps(), |ui| {
            ui.checkbox(&mut on, "x");
        });
        assert!(on);
        for _ in 0..2 {
            frame(&ctx, taps(), |ui| {
                ui.add_enabled_ui(false, |ui| ui.checkbox(&mut on, "x"));
            });
        }
        assert!(on, "a click got through");
    }
}
