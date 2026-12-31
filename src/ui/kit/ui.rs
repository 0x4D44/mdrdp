//! Placing things in a frame, and painting straight onto it.

use super::context::{Context, Id, InputState, Role, Touch};
use super::geom::{Align, Align2, Direction, Layout, Placer, Pos2, Rangef, Rect, Vec2, pos2, vec2};
use super::paint::{Clipped, Shape};
use super::style::{Color32, CornerRadius, INTERACT_HEIGHT, Spacing, Stroke, StrokeKind};
use super::text::{FontId, Fonts, Galley, LayoutJob, TextFormat};
use super::widgets::{Label, RichText, Widget};
use std::sync::Arc;

/// Whether a widget takes clicks or only notices the pointer over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    Hover,
    Click,
}

impl Sense {
    pub const fn hover() -> Sense {
        Sense::Hover
    }
    pub const fn click() -> Sense {
        Sense::Click
    }
}

/// Where a widget went and what the pointer did to it.
#[derive(Clone)]
pub struct Response {
    ctx: Context,
    pub id: Id,
    pub rect: Rect,
    pub(super) touch: Touch,
}

impl Response {
    pub fn clicked(&self) -> bool {
        self.touch.clicks > 0
    }
    pub fn double_clicked(&self) -> bool {
        self.touch.clicks == 2
    }
    pub fn hovered(&self) -> bool {
        self.touch.hovered
    }
    pub fn hover_pos(&self) -> Option<Pos2> {
        self.pointer().filter(|_| self.touch.hovered)
    }
    /// Where the pointer is while it clicks or holds this.
    pub fn interact_pointer_pos(&self) -> Option<Pos2> {
        self.pointer()
            .filter(|_| self.touch.held || self.touch.clicks > 0)
    }
    fn pointer(&self) -> Option<Pos2> {
        self.ctx.state().input.pointer
    }
    /// Gives this the keyboard.
    pub fn request_focus(&self) {
        self.ctx.state().memory.focus_on(self.id);
    }
    pub(super) fn merge(self, other: &Response) -> Response {
        Response {
            rect: self.rect.union(other.rect),
            ..self
        }
    }
}

/// What a container's contents returned, with the container's own response.
pub struct InnerResponse<R> {
    pub inner: R,
    pub response: Response,
}

/// Draws on one sheet of the frame, inside a clip.
#[derive(Clone)]
pub struct Painter {
    ctx: Context,
    pub(super) sheet: usize,
    pub(super) clip: Rect,
    opacity: f32,
}

impl Painter {
    /// Returns the shape's index, for [`Painter::set`].
    pub(super) fn add(&self, shape: Shape) -> usize {
        let shape = self.faded(shape);
        let shapes = &mut self.ctx.state().sheets[self.sheet].shapes;
        shapes.push(Clipped {
            clip: self.clip,
            shape,
        });
        shapes.len() - 1
    }
    /// Replaces a shape added earlier, under everything added since.
    pub(super) fn set(&self, index: usize, shape: Shape) {
        let shape = self.faded(shape);
        self.ctx.state().sheets[self.sheet].shapes[index].shape = shape;
    }

    fn faded(&self, mut shape: Shape) -> Shape {
        if self.opacity < 1.0 {
            match &mut shape {
                Shape::Rect { fill, stroke, .. }
                | Shape::Circle { fill, stroke, .. }
                | Shape::Points { fill, stroke, .. } => {
                    *fill = fill.gamma_multiply(self.opacity);
                    stroke.color = stroke.color.gamma_multiply(self.opacity);
                }
                Shape::Line { stroke, .. } => {
                    stroke.color = stroke.color.gamma_multiply(self.opacity);
                }
                Shape::Text { opacity, .. } => *opacity *= self.opacity,
                Shape::Nothing | Shape::Image { .. } => {}
            }
        }
        shape
    }

    /// Writes `text` with the named corner, edge or middle at `pos`, and says where it went.
    pub fn text(
        &self,
        pos: Pos2,
        anchor: Align2,
        text: impl ToString,
        font: FontId,
        color: Color32,
    ) -> Rect {
        let galley = self.layout(text.to_string(), font, color, f32::INFINITY);
        let rect = anchor.anchor_size(pos, galley.size());
        self.galley(rect.min, galley);
        rect
    }
    pub fn layout(&self, text: String, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
        let format = TextFormat {
            font_id: font,
            color,
            ..Default::default()
        };
        self.layout_job(LayoutJob::single(text, format, width))
    }
    pub fn layout_job(&self, job: LayoutJob) -> Arc<Galley> {
        self.ctx.state().fonts.layout_job(job)
    }
    pub fn galley(&self, pos: Pos2, galley: Arc<Galley>) {
        if !galley.text().is_empty() {
            self.add(Shape::Text {
                pos,
                galley,
                opacity: 1.0,
            });
        }
    }
    pub fn rect(
        &self,
        rect: Rect,
        radius: impl Into<CornerRadius>,
        fill: Color32,
        stroke: Stroke,
        kind: StrokeKind,
    ) {
        self.add(Shape::Rect {
            rect,
            radius: radius.into(),
            fill,
            stroke,
            kind,
        });
    }
    pub fn rect_filled(&self, rect: Rect, radius: impl Into<CornerRadius>, fill: Color32) {
        self.rect(rect, radius, fill, Stroke::NONE, StrokeKind::Inside);
    }
    pub fn rect_stroke(
        &self,
        rect: Rect,
        radius: impl Into<CornerRadius>,
        stroke: Stroke,
        kind: StrokeKind,
    ) {
        self.rect(rect, radius, Color32::TRANSPARENT, stroke, kind);
    }
    pub fn hline(&self, x: impl Into<Rangef>, y: f32, stroke: Stroke) {
        let x = x.into();
        self.add(Shape::Line {
            from: pos2(x.min, y),
            to: pos2(x.max, y),
            stroke,
        });
    }
    pub fn vline(&self, x: f32, y: impl Into<Rangef>, stroke: Stroke) {
        let y = y.into();
        self.add(Shape::Line {
            from: pos2(x, y.min),
            to: pos2(x, y.max),
            stroke,
        });
    }
    pub fn circle(&self, center: Pos2, radius: f32, fill: Color32, stroke: Stroke) {
        self.add(Shape::Circle {
            center,
            radius,
            fill,
            stroke,
        });
    }
    pub fn circle_filled(&self, center: Pos2, radius: f32, fill: Color32) {
        self.circle(center, radius, fill, Stroke::NONE);
    }
    pub fn circle_stroke(&self, center: Pos2, radius: f32, stroke: Stroke) {
        self.circle(center, radius, Color32::TRANSPARENT, stroke);
    }
    /// Joins `points` with a line.
    pub fn line(&self, points: Vec<Pos2>, stroke: Stroke) {
        self.add(Shape::Points {
            points,
            fill: Color32::TRANSPARENT,
            stroke,
        });
    }
}

/// How a child [`Ui`] differs from its parent.
#[derive(Clone, Copy, Default)]
pub struct UiBuilder {
    max_rect: Option<Rect>,
    layout: Option<Layout>,
}

impl UiBuilder {
    pub fn new() -> UiBuilder {
        UiBuilder::default()
    }
    pub fn max_rect(self, r: Rect) -> UiBuilder {
        UiBuilder {
            max_rect: Some(r),
            ..self
        }
    }
    pub fn layout(self, l: Layout) -> UiBuilder {
        UiBuilder {
            layout: Some(l),
            ..self
        }
    }
}

/// A region being filled, one thing after another.
pub struct Ui {
    pub(super) placer: Placer,
    painter: Painter,
    id: Id,
    next_id: u64,
    spacing: Spacing,
    enabled: bool,
    /// Only finding out how big the contents are, so nothing spreads to fill the height.
    measuring: bool,
}

impl Ui {
    pub(super) fn root(ctx: Context, rect: Rect, layout: Layout) -> Ui {
        Ui::on_sheet(ctx, 0, Id::new("window"), rect, layout)
    }
    pub(super) fn on_sheet(ctx: Context, sheet: usize, id: Id, rect: Rect, layout: Layout) -> Ui {
        let clip = ctx.content_rect();
        Ui {
            placer: Placer::new(rect, layout),
            painter: Painter {
                ctx,
                sheet,
                clip,
                opacity: 1.0,
            },
            id,
            next_id: 0,
            spacing: Spacing::default(),
            enabled: true,
            measuring: false,
        }
    }
    /// Lays out its contents as small as they go.
    pub(super) fn measuring(self, measuring: bool) -> Ui {
        Ui { measuring, ..self }
    }

    pub fn new_child(&mut self, how: UiBuilder) -> Ui {
        let rect = how.max_rect.unwrap_or_else(|| self.available());
        let id = self.auto_id();
        let mut layout = how.layout.unwrap_or(self.placer.layout);
        if self.measuring {
            layout = layout.packed();
        }
        Ui {
            placer: Placer::new(rect, layout),
            painter: self.painter.clone(),
            id,
            next_id: 0,
            spacing: self.spacing,
            enabled: self.enabled,
            measuring: self.measuring,
        }
    }
    pub(super) fn auto_id(&mut self) -> Id {
        self.next_id += 1;
        self.id.with(self.next_id)
    }

    pub fn ctx(&self) -> &Context {
        &self.painter.ctx
    }
    pub fn painter(&self) -> &Painter {
        &self.painter
    }
    pub fn id(&self) -> Id {
        self.id
    }
    pub fn input<R>(&self, read: impl FnOnce(&InputState) -> R) -> R {
        self.ctx().input(read)
    }
    pub fn fonts_mut<R>(&self, f: impl FnOnce(&mut Fonts) -> R) -> R {
        f(&mut self.ctx().state().fonts)
    }
    pub fn spacing_mut(&mut self) -> &mut Spacing {
        &mut self.spacing
    }
    pub fn spacing(&self) -> &Spacing {
        &self.spacing
    }
    pub(super) fn clip_to(&mut self, r: Rect) {
        self.painter.clip = r;
    }

    /// What has been covered so far.
    pub fn min_rect(&self) -> Rect {
        self.placer.min_rect
    }
    /// What there is to fill.
    pub fn max_rect(&self) -> Rect {
        self.placer.max_rect
    }
    pub(super) fn available(&self) -> Rect {
        self.placer.available_before_wrap().round_ui()
    }
    pub fn available_width(&self) -> f32 {
        self.placer.available_size().x
    }
    pub fn available_height(&self) -> f32 {
        self.placer.available_size().y
    }
    /// Exactly this wide, whatever goes in it.
    pub fn set_width(&mut self, w: f32) {
        self.placer.set_min_width(w);
        self.placer.set_max_width(w);
    }

    /// Room for `size` where the layout puts it.
    pub(super) fn allocate(&mut self, size: Vec2) -> Rect {
        let slot = self.placer.next_space(size, self.spacing.item_spacing);
        let rect = self.placer.justify_and_align(slot, size);
        self.placer
            .advance_after(slot, rect, self.spacing.item_spacing);
        rect
    }
    pub fn allocate_exact_size(&mut self, size: Vec2, sense: Sense) -> (Rect, Response) {
        let rect = self.allocate(size);
        let id = self.auto_id();
        let response = self.interact(rect, id, sense);
        (self.placer.align_within(size, rect), response)
    }
    /// Takes `rect` out of the space left, wherever it is.
    pub fn allocate_rect(&mut self, rect: Rect, sense: Sense) -> Response {
        let rect = self.take(rect);
        let id = self.auto_id();
        self.interact(rect, id, sense)
    }
    pub(super) fn take(&mut self, rect: Rect) -> Rect {
        let rect = rect.round_ui();
        self.placer
            .advance_after(rect, rect, self.spacing.item_spacing);
        rect
    }
    pub(super) fn allocate_field(&mut self, size: Vec2, id: Id) -> Response {
        let rect = self.allocate(size);
        self.touch(rect, id, Role::Field)
    }
    pub fn add_space(&mut self, amount: f32) {
        self.placer.advance(super::geom::round_ui(amount));
    }

    /// Listens for the pointer over `rect` without taking any space.
    pub fn interact(&self, rect: Rect, id: Id, sense: Sense) -> Response {
        if sense == Sense::Click {
            return self.touch(rect, id, Role::Button);
        }
        let over = self.ctx().state().sheet_has_pointer(self.painter.sheet);
        let seen = rect.intersect(self.painter.clip);
        Response {
            ctx: self.ctx().clone(),
            id,
            rect,
            touch: Touch {
                hovered: self.enabled && over.is_some_and(|p| seen.contains(p)),
                ..Touch::default()
            },
        }
    }
    pub(super) fn touch(&self, rect: Rect, id: Id, role: Role) -> Response {
        let seen = rect.intersect(self.painter.clip);
        let touch = if self.enabled {
            let mut state = self.ctx().state();
            state.touch(self.painter.sheet, id, seen, role)
        } else {
            Touch::default()
        };
        Response {
            ctx: self.ctx().clone(),
            id,
            rect,
            touch,
        }
    }

    fn scope<R>(&mut self, how: UiBuilder, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let mut child = self.new_child(how);
        let inner = add(&mut child);
        let response = self.allocate_rect(child.min_rect(), Sense::hover());
        InnerResponse { inner, response }
    }
    pub fn allocate_ui_with_layout<R>(
        &mut self,
        size: Vec2,
        layout: Layout,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<R> {
        let slot = self.placer.next_space(size, self.spacing.item_spacing);
        let rect = self.placer.justify_and_align(slot, size);
        self.scope(UiBuilder::new().max_rect(rect).layout(layout), add)
    }
    pub fn with_layout<R>(
        &mut self,
        layout: Layout,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<R> {
        self.scope(UiBuilder::new().layout(layout), add)
    }
    pub fn vertical<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        self.with_layout(Layout::top_down(Align::Min), add)
    }
    pub fn vertical_centered<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        self.with_layout(Layout::top_down(Align::Center), add)
    }

    /// A row, running from the right inside something that does.
    fn row(&self, across: Align) -> Layout {
        if self.placer.layout.prefer_right_to_left() {
            Layout::right_to_left(across)
        } else {
            Layout::left_to_right(across)
        }
    }
    /// A row as tall as a control, growing with what goes in it.
    pub fn horizontal<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let size = vec2(self.available().width(), INTERACT_HEIGHT);
        self.allocate_ui_with_layout(size, self.row(Align::Center), add)
    }
    /// A row that starts another when it is full.
    pub fn horizontal_wrapped<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let size = vec2(self.available().width(), INTERACT_HEIGHT);
        self.allocate_ui_with_layout(size, self.row(Align::Center).wrapping(), add)
    }
    /// A row centred in all the height there is.
    pub fn horizontal_centered<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        self.allocate_ui_with_layout(self.available().size(), self.row(Align::Center), add)
    }
    /// A row with everything against its top.
    pub fn horizontal_top<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        self.allocate_ui_with_layout(self.available().size(), self.row(Align::Min), add)
    }

    pub fn add(&mut self, widget: impl Widget) -> Response {
        widget.ui(self)
    }
    /// Gives `widget` exactly this much room.
    pub fn add_sized(&mut self, size: impl Into<Vec2>, widget: impl Widget) -> Response {
        let layout = Layout::centered_and_justified(self.placer.layout.main_dir);
        self.allocate_ui_with_layout(size.into(), layout, |ui| ui.add(widget))
            .inner
    }
    /// Puts `widget` in `rect` without taking any space.
    pub fn place(&mut self, rect: Rect, widget: impl Widget) -> Response {
        let layout = Layout::centered_and_justified(Direction::TopDown);
        self.new_child(UiBuilder::new().max_rect(rect).layout(layout))
            .add(widget)
    }
    /// Contents that are faint and deaf unless `enabled`.
    pub fn add_enabled_ui<R>(
        &mut self,
        enabled: bool,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<R> {
        self.scope(UiBuilder::new(), |ui| {
            if !enabled {
                ui.enabled = false;
                ui.painter.opacity *= 0.5;
            }
            add(ui)
        })
    }
    pub fn label(&mut self, text: impl Into<RichText>) -> Response {
        self.add(Label::new(text))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Event, Key, Modifiers, PointerButton, RawInput};
    use super::*;
    use crate::ui::theme;

    fn input(events: Vec<Event>) -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 100.0))),
            events,
            ..Default::default()
        }
    }
    fn button(at: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    fn press(key: Key) -> Event {
        Event::Key {
            key,
            pressed: true,
            modifiers: Modifiers::NONE,
        }
    }

    /// Two buttons side by side, and on request a scrim with one button over them.
    /// Returns which were clicked.
    fn frame(ctx: &Context, scrim: bool, events: Vec<Event>) -> [bool; 3] {
        let mut hit = [false; 3];
        ctx.run_ui(input(events), |ui| {
            ui.horizontal(|ui| {
                for hit in &mut hit[..2] {
                    let (_, r) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                    *hit |= r.clicked();
                }
            });
            if scrim {
                super::super::Area::new(Id::new("scrim"))
                    .fixed_pos(Pos2::ZERO)
                    .show(ui.ctx(), |ui| {
                        ui.allocate_rect(ui.ctx().content_rect(), Sense::click());
                        let r = Rect::from_min_size(pos2(100.0, 0.0), vec2(20.0, 20.0));
                        hit[2] |= ui.interact(r, Id::new("top"), Sense::click()).clicked();
                    });
            }
        });
        hit
    }

    #[test]
    fn a_click_is_a_press_and_a_release_on_the_same_thing() {
        let ctx = theme::context();
        let (a, b) = (pos2(20.0, 20.0), pos2(70.0, 20.0));
        frame(&ctx, false, vec![]);
        assert_eq!(frame(&ctx, false, vec![button(a, true)]), [false; 3]);
        assert_eq!(
            frame(&ctx, false, vec![button(a, false)])[..2],
            [true, false]
        );
        // Both in one frame, as a quick tap arrives.
        let tap = vec![button(b, true), button(b, false)];
        assert_eq!(frame(&ctx, false, tap)[..2], [false, true]);
        // Slid off before letting go.
        let slide = vec![button(a, true), button(b, false)];
        assert_eq!(frame(&ctx, false, slide), [false; 3]);
    }

    #[test]
    fn what_floats_on_top_takes_the_click() {
        let ctx = theme::context();
        frame(&ctx, true, vec![]);
        let tap = |at| vec![button(at, true), button(at, false)];
        assert_eq!(frame(&ctx, true, tap(pos2(20.0, 20.0))), [false; 3]);
        assert_eq!(
            frame(&ctx, true, tap(pos2(110.0, 10.0))),
            [false, false, true]
        );
    }

    #[test]
    fn tab_walks_the_buttons_on_top_and_enter_presses_one() {
        let ctx = theme::context();
        frame(&ctx, false, vec![]);
        assert_eq!(frame(&ctx, false, vec![press(Key::Enter)]), [false; 3]);
        frame(&ctx, false, vec![press(Key::Tab)]);
        frame(&ctx, false, vec![press(Key::Tab)]);
        assert_eq!(
            frame(&ctx, false, vec![press(Key::Enter)])[..2],
            [false, true]
        );
        frame(&ctx, false, vec![press(Key::Escape)]);
        assert_eq!(frame(&ctx, false, vec![press(Key::Enter)]), [false; 3]);
        // With a dialog up the buttons under it are out of reach.
        frame(&ctx, true, vec![]);
        for _ in 0..4 {
            frame(&ctx, true, vec![press(Key::Tab)]);
            assert_eq!(
                frame(&ctx, true, vec![press(Key::Space)])[..2],
                [false, false]
            );
        }
    }
}
