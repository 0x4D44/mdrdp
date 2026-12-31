//! A line of text the user can type in.

use super::context::{Event, Id, Key, Modifiers};
use super::geom::{Pos2, Rect, pos2, vec2};
use super::style::{Color32, Margin, Stroke, StrokeKind};
use super::text::{FontId, Fonts, LayoutJob};
use super::ui::{Response, Ui};
use super::widgets::{Frame, RichText, Widget};
use std::time::Duration;

/// What a field remembers between frames. Never the text of a password.
#[derive(Default)]
pub(super) struct FieldState {
    /// The caret, and the end of the selection that stays put; in letters.
    caret: usize,
    anchor: usize,
    /// How far the text has slid left to keep the caret in view.
    slid: f32,
    /// When the caret last did something: it blinks from then.
    touched: f64,
    composing: String,
    had_focus: bool,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// The last change was a letter typed at this time, so the next joins its undo.
    typed_at: Option<f64>,
}

/// Undo steps kept for one field.
const UNDO_STEPS: usize = 100;
/// Letters typed closer together than this are undone together.
const TYPING_GAP: f64 = 1.0;
/// The caret shows for this long, then hides for as long.
const BLINK: f64 = 0.5;

/// A one-line text field.
pub struct TextEdit<'t> {
    text: &'t mut String,
    id: Option<Id>,
    font: Option<FontId>,
    color: Option<Color32>,
    margin: Margin,
    frame: Option<Frame>,
    width: f32,
    hint: Option<RichText>,
    password: bool,
}

impl<'t> TextEdit<'t> {
    pub fn singleline(text: &'t mut String) -> TextEdit<'t> {
        TextEdit {
            text,
            id: None,
            font: None,
            color: None,
            margin: Margin::symmetric(4, 2),
            frame: None,
            width: 280.0,
            hint: None,
            password: false,
        }
    }
    pub fn id(self, id: Id) -> Self {
        TextEdit {
            id: Some(id),
            ..self
        }
    }
    pub fn font(self, font: FontId) -> Self {
        TextEdit {
            font: Some(font),
            ..self
        }
    }
    pub fn text_color(self, color: Color32) -> Self {
        TextEdit {
            color: Some(color),
            ..self
        }
    }
    pub fn margin(self, margin: Margin) -> Self {
        TextEdit { margin, ..self }
    }
    /// A ground of the caller's own in place of the stock one.
    pub fn frame(self, frame: Frame) -> Self {
        TextEdit {
            frame: Some(frame),
            ..self
        }
    }
    pub fn desired_width(self, width: f32) -> Self {
        TextEdit { width, ..self }
    }
    /// Shown while the field is empty.
    pub fn hint_text(self, hint: RichText) -> Self {
        TextEdit {
            hint: Some(hint),
            ..self
        }
    }
    /// Shows dots for letters, and lets nothing out by copying.
    pub fn password(self, password: bool) -> Self {
        TextEdit { password, ..self }
    }
}

impl Widget for TextEdit<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let palette = ui.ctx().state().palette;
        let font = self.font.unwrap_or(palette.font);
        let color = self.color.unwrap_or(palette.text);
        let row = ui.fonts_mut(|f| f.row_height(&font));
        let margin = self.margin.sum();
        let width = self.width.min(ui.available_width().max(24.0));
        let id = self.id.unwrap_or_else(|| ui.auto_id());
        let response = ui.allocate_field(vec2(width, row + margin.y), id);
        let rect = response.rect;
        let inner = self.margin.inset(rect, 0.0);
        let layout = |fonts: &mut Fonts, text: String| {
            fonts.layout_job(LayoutJob::simple_singleline(text, font, color))
        };
        // Dots only, so that no layout ever holds a password's letters.
        let shown = |text: &str| {
            if self.password {
                "•".repeat(text.chars().count())
            } else {
                text.to_owned()
            }
        };

        let mut guard = ui.ctx().state();
        let state = &mut *guard;
        let mut field = state.fields.remove(&id).unwrap_or_default();
        if self.password {
            // Nothing kept from while its letters were shown.
            field.undo.clear();
            field.redo.clear();
        }
        let letters = self.text.chars().count();
        field.caret = field.caret.min(letters);
        field.anchor = field.anchor.min(letters);
        let now = state.input.time;
        if response.touch.hovered {
            state.over_text = true;
        }
        if response.touch.pressed || response.touch.held || response.touch.clicks > 0 {
            state.memory.focus_on(id);
            let galley = layout(&mut state.fonts, shown(self.text));
            let at = |p: Pos2| galley.caret_at(p.x - inner.min.x + field.slid);
            if let Some(p) = response.touch.pressed_at {
                field.caret = at(p);
                if !state.input.modifiers.shift {
                    field.anchor = field.caret;
                }
                field.touched = now;
            }
            if response.touch.held
                && let Some(p) = state.input.pointer
            {
                field.caret = at(p);
            }
            match response.touch.clicks {
                0 | 1 => {}
                // All of a password: where its words end is nobody's business.
                2 if !self.password => {
                    let near = field.caret;
                    field.anchor = word_start(self.text, near);
                    field.caret = word_end(self.text, near.max(field.anchor));
                }
                _ => (field.anchor, field.caret) = (0, letters),
            }
        }
        let mut focused = state.memory.has_focus(id);
        if focused && !field.had_focus && !response.touch.pressed {
            // Tab, or the program, brought the keyboard here.
            field.caret = letters;
            field.anchor = letters;
            field.touched = now;
        }
        if !focused {
            field.composing.clear();
        } else {
            let events = std::mem::take(&mut state.input.events);
            let mut edit = Editor {
                text: self.text,
                field: &mut field,
                now,
                password: self.password,
                copied: None,
            };
            for e in &events {
                if !edit.take(e) {
                    state.memory.drop_focus();
                    focused = false;
                    break;
                }
            }
            if edit.copied.is_some() {
                state.copied = edit.copied;
            }
            state.input.events = events;
        }
        field.had_focus = focused;

        // The letters being composed show at the caret, though they are not in the text.
        let mut text = shown(self.text);
        let composed = field.composing.chars().count();
        if composed > 0 {
            text.insert_str(byte_at(&text, field.caret), &shown(&field.composing));
        }
        let galley = layout(&mut state.fonts, text);
        let caret_x = galley.caret_x(field.caret + composed);
        if focused {
            field.slid = field.slid.min(caret_x).max(caret_x - inner.width());
        }
        field.slid = field.slid.min(galley.size().x - inner.width()).max(0.0);
        let from = pos2(inner.min.x - field.slid, inner.min.y);
        let across = |a: usize, b: usize| {
            Rect::from_min_max(
                pos2(from.x + galley.caret_x(a), from.y),
                pos2(from.x + galley.caret_x(b), from.y + row),
            )
        };
        let (a, b) = field.selected();
        let marked = across(a, b);
        let underlined = across(field.caret, field.caret + composed);
        let caret = across(field.caret + composed, field.caret + composed);
        let mut caret_shown = false;
        if focused {
            state.caret = Some(caret);
            if state.input.focused {
                let phase = (now - field.touched).max(0.0) % (2.0 * BLINK);
                caret_shown = phase < BLINK;
                let wait = if caret_shown { BLINK } else { 2.0 * BLINK } - phase;
                state.repaint_after(Duration::from_secs_f64(wait.max(0.01)));
            }
        }
        state.fields.insert(id, field);
        drop(guard);

        if self.frame.is_none() {
            let edge = if focused {
                Stroke::new(1.0, palette.selected.1)
            } else if response.hovered() {
                Stroke::new(1.0, palette.hover_edge)
            } else {
                Stroke::NONE
            };
            ui.painter()
                .rect(rect, 2.0, palette.field, edge, StrokeKind::Inside);
        }
        if galley.text().is_empty()
            && let Some(hint) = self.hint
        {
            let job = hint.job(ui, f32::INFINITY);
            let galley = ui.painter().layout_job(job);
            ui.painter().galley(inner.min, galley);
        }
        let mut p = ui.painter().clone();
        p.clip = p.clip.intersect(inner.expand(1.0));
        if focused && a != b {
            p.rect_filled(marked, 0.0, palette.selected.0);
        }
        p.galley(from, galley);
        if composed > 0 {
            p.hline(
                underlined.x_range(),
                underlined.max.y - 1.0,
                Stroke::new(1.0, color),
            );
        }
        if caret_shown {
            let bar = Rect::from_center_size(caret.center(), vec2(2.0, row));
            p.rect_filled(bar, 0.0, palette.caret);
        }
        response
    }
}

impl FieldState {
    /// The selection's ends in order.
    fn selected(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

/// Applies what the user did to the text.
struct Editor<'a> {
    text: &'a mut String,
    field: &'a mut FieldState,
    now: f64,
    password: bool,
    copied: Option<String>,
}

impl Editor<'_> {
    /// False when the field should give up the keyboard.
    fn take(&mut self, event: &Event) -> bool {
        match event {
            Event::Copy => self.copy(),
            Event::Cut => {
                if self.copy() {
                    self.replace("", false);
                }
                true
            }
            Event::Paste(text) => {
                // One line stays one line.
                let line: String = text.replace(['\r', '\n'], " ");
                self.replace(line.trim_end(), false);
                true
            }
            Event::Text(text) => {
                self.field.composing.clear();
                let typed: String = text.chars().filter(|c| !c.is_control()).collect();
                if !typed.is_empty() {
                    self.replace(&typed, true);
                }
                true
            }
            Event::Composing(text) => {
                if self.field.caret != self.field.anchor && !text.is_empty() {
                    self.replace("", false);
                }
                self.field.composing.clone_from(text);
                self.field.touched = self.now;
                true
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
            } if self.field.composing.is_empty() => return self.key(*key, *modifiers),
            _ => true,
        };
        true
    }

    /// False when there was nothing it may copy.
    fn copy(&mut self) -> bool {
        let (a, b) = self.field.selected();
        if a == b || self.password {
            return false;
        }
        self.copied = Some(self.text.chars().skip(a).take(b - a).collect());
        true
    }

    fn key(&mut self, key: Key, m: Modifiers) -> bool {
        let caret = self.field.caret;
        let end = self.text.chars().count();
        let (a, b) = self.field.selected();
        // A Mac moves by words with Option and to the ends with Command; Windows moves by
        // words with Ctrl. Ctrl on a Mac is for the old terminal keys.
        let mac = cfg!(target_os = "macos");
        let by_word = if mac { m.alt } else { m.ctrl };
        let to_edge = mac && m.command;
        let terminal = mac && m.ctrl && !m.command;
        // Words of a password are not given away by where the caret stops.
        let back = || match (to_edge, by_word) {
            (true, _) => 0,
            (_, true) if self.password => 0,
            (_, true) => word_start_before(self.text, caret),
            _ => caret.saturating_sub(1),
        };
        let forward = || match (to_edge, by_word) {
            (true, _) => end,
            (_, true) if self.password => end,
            (_, true) => word_end_after(self.text, caret),
            _ => (caret + 1).min(end),
        };
        match key {
            Key::Enter => return false,
            Key::ArrowLeft if a != b && !m.shift && !by_word && !to_edge => self.go(a, false),
            Key::ArrowRight if a != b && !m.shift && !by_word && !to_edge => self.go(b, false),
            Key::ArrowLeft => self.go(back(), m.shift),
            Key::ArrowRight => self.go(forward(), m.shift),
            Key::Home | Key::ArrowUp => self.go(0, m.shift),
            Key::End | Key::ArrowDown => self.go(end, m.shift),
            Key::Backspace => {
                let to = back();
                self.delete(to);
            }
            Key::Delete => {
                let to = forward();
                self.delete(to);
            }
            Key::A if m.command => (self.field.anchor, self.field.caret) = (0, end),
            Key::Z if m.command => self.step(m.shift),
            Key::Y if m.command => self.step(true),
            Key::A if terminal => self.go(0, false),
            Key::E if terminal => self.go(end, false),
            Key::B if terminal => self.go(caret.saturating_sub(1), false),
            Key::F if terminal => self.go((caret + 1).min(end), false),
            Key::H if terminal => self.delete(caret.saturating_sub(1)),
            Key::K if terminal => self.delete(end),
            Key::U if terminal => self.delete(0),
            _ => {}
        }
        true
    }

    fn go(&mut self, to: usize, selecting: bool) {
        self.field.caret = to;
        if !selecting {
            self.field.anchor = to;
        }
        self.field.touched = self.now;
        self.field.typed_at = None;
    }

    /// Takes out the selection, or without one everything from the caret to `to`.
    fn delete(&mut self, to: usize) {
        if self.field.caret == self.field.anchor {
            self.field.anchor = to;
        }
        if self.field.caret != self.field.anchor {
            self.replace("", false);
        }
    }

    /// Puts `with` in place of the selection.
    fn replace(&mut self, with: &str, typing: bool) {
        let (a, b) = self.field.selected();
        if a == b && with.is_empty() {
            return;
        }
        let f = &mut *self.field;
        if !self.password {
            let joins = typing && a == b && f.typed_at.is_some_and(|t| self.now - t < TYPING_GAP);
            if !joins {
                f.undo.push((self.text.clone(), f.caret));
                if f.undo.len() > UNDO_STEPS {
                    f.undo.remove(0);
                }
            }
            f.redo.clear();
            f.typed_at = typing.then_some(self.now);
        }
        let (from, to) = (byte_at(self.text, a), byte_at(self.text, b));
        self.text.replace_range(from..to, with);
        f.caret = a + with.chars().count();
        f.anchor = f.caret;
        f.touched = self.now;
    }

    /// Undoes a change, or does it again.
    fn step(&mut self, again: bool) {
        let f = &mut *self.field;
        let (from, to) = if again {
            (&mut f.redo, &mut f.undo)
        } else {
            (&mut f.undo, &mut f.redo)
        };
        if let Some((text, caret)) = from.pop() {
            to.push((std::mem::replace(self.text, text), f.caret));
            f.caret = caret.min(self.text.chars().count());
            f.anchor = f.caret;
            f.typed_at = None;
            f.touched = self.now;
        }
    }
}

fn byte_at(text: &str, letter: usize) -> usize {
    text.char_indices()
        .nth(letter)
        .map_or(text.len(), |(i, _)| i)
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The start of the run of like letters round `at`.
fn word_start(text: &str, at: usize) -> usize {
    let c: Vec<bool> = text.chars().map(in_word).collect();
    let Some(kind) = c.get(at).or(c.last()).copied() else {
        return 0;
    };
    let mut i = at.min(c.len() - 1);
    while i > 0 && c[i - 1] == kind {
        i -= 1;
    }
    i
}
fn word_end(text: &str, at: usize) -> usize {
    let c: Vec<bool> = text.chars().map(in_word).collect();
    let Some(kind) = c.get(at).copied() else {
        return c.len();
    };
    (at..c.len()).find(|i| c[*i] != kind).unwrap_or(c.len())
}
/// Back over what is between words, then over a word.
fn word_start_before(text: &str, at: usize) -> usize {
    let c: Vec<bool> = text.chars().map(in_word).collect();
    let mut i = at.min(c.len());
    while i > 0 && !c[i - 1] {
        i -= 1;
    }
    while i > 0 && c[i - 1] {
        i -= 1;
    }
    i
}
fn word_end_after(text: &str, at: usize) -> usize {
    let c: Vec<bool> = text.chars().map(in_word).collect();
    let mut i = at.min(c.len());
    while i < c.len() && !c[i] {
        i += 1;
    }
    while i < c.len() && c[i] {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::super::{Context, PointerButton, RawInput};
    use super::*;
    use crate::ui::theme;

    struct Rig {
        ctx: Context,
        text: String,
        password: bool,
        time: f64,
        shown: Vec<String>,
        copied: Option<String>,
    }

    impl Rig {
        fn new(text: &str, password: bool) -> Rig {
            let mut rig = Rig {
                ctx: theme::context(),
                text: text.to_owned(),
                password,
                time: 0.0,
                shown: Vec::new(),
                copied: None,
            };
            rig.frame(vec![]);
            rig.frame(vec![key(Key::Tab, Modifiers::NONE)]);
            rig
        }
        fn frame(&mut self, events: Vec<Event>) -> &mut Rig {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(300.0, 60.0))),
                time: self.time,
                events,
                focused: true,
                ..Default::default()
            };
            let out = self.ctx.run_ui(input, |ui| {
                ui.add(TextEdit::singleline(&mut self.text).password(self.password));
            });
            self.shown = out.texts.into_iter().map(|t| t.text).collect();
            self.copied = out.copied;
            self
        }
        fn typed(&mut self, text: &str) -> &mut Rig {
            self.frame(vec![Event::Text(text.to_owned())])
        }
        fn press(&mut self, k: Key, m: Modifiers) -> &mut Rig {
            self.frame(vec![key(k, m)])
        }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            pressed: true,
            modifiers,
        }
    }
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    /// What the host sends for Cmd on a Mac and for Ctrl elsewhere.
    fn command() -> Modifiers {
        Modifiers {
            command: true,
            ctrl: !cfg!(target_os = "macos"),
            ..Modifiers::NONE
        }
    }
    fn by_word() -> Modifiers {
        let mac = cfg!(target_os = "macos");
        Modifiers {
            alt: mac,
            ctrl: !mac,
            command: !mac,
            ..Modifiers::NONE
        }
    }

    #[test]
    fn typing_goes_in_at_the_caret_and_replaces_what_is_selected() {
        let mut r = Rig::new("héllo", false);
        r.typed("!").press(Key::Home, Modifiers::NONE).typed("¡");
        assert_eq!(r.text, "¡héllo!");
        r.press(Key::ArrowRight, SHIFT)
            .press(Key::ArrowRight, SHIFT);
        r.typed("H");
        assert_eq!(r.text, "¡Hllo!");
        r.press(Key::Backspace, Modifiers::NONE);
        r.press(Key::Delete, Modifiers::NONE);
        assert_eq!(r.text, "¡lo!");
        r.press(Key::A, command()).typed("x");
        assert_eq!(r.text, "x");
    }

    #[test]
    fn words_are_skipped_and_deleted_whole() {
        let mut r = Rig::new("one two.three", false);
        r.press(Key::Backspace, by_word());
        assert_eq!(r.text, "one two.");
        r.press(Key::ArrowLeft, by_word()).typed("a");
        assert_eq!(r.text, "one atwo.");
    }

    #[test]
    fn undo_takes_back_a_burst_of_typing_and_redo_returns_it() {
        let mut r = Rig::new("a", false);
        r.typed("b").typed("c");
        r.press(Key::Z, command());
        assert_eq!(r.text, "a");
        let again = Modifiers {
            shift: true,
            ..command()
        };
        r.press(Key::Z, again);
        assert_eq!(r.text, "abc");
    }

    #[test]
    fn plain_text_copies_and_a_paste_stays_on_one_line() {
        let mut r = Rig::new("secret", false);
        r.press(Key::A, command()).frame(vec![Event::Cut]);
        assert_eq!((r.text.as_str(), r.copied.as_deref()), ("", Some("secret")));
        r.frame(vec![Event::Paste("two\r\nlines\n".into())]);
        assert_eq!(r.text, "two  lines");
    }

    #[test]
    fn a_password_shows_dots_and_lets_nothing_out() {
        let mut r = Rig::new("two words", true);
        r.press(Key::A, command());
        for e in [Event::Copy, Event::Cut] {
            r.frame(vec![e]);
            assert_eq!(r.copied, None);
        }
        assert_eq!(r.text, "two words", "cut took what it could not copy");
        assert_eq!(r.shown, ["•••••••••"]);
        r.typed("x").press(Key::Z, command());
        assert_eq!(r.text, "x", "undo would mean the old password was kept");
        // Nor what was typed while it showed.
        r.password = false;
        r.typed("y");
        r.password = true;
        r.frame(vec![]);
        r.password = false;
        r.press(Key::Z, command());
        assert_eq!(r.text, "xy");
        r.password = true;
        r.text = "two words".into();
        r.press(Key::End, Modifiers::NONE);
        r.press(Key::Backspace, by_word());
        assert_eq!(r.text, "", "stopping at a word would tell where one begins");
    }

    #[test]
    fn letters_being_composed_show_but_are_not_entered() {
        let mut r = Rig::new("ab", false);
        r.press(Key::ArrowLeft, Modifiers::NONE);
        r.frame(vec![Event::Composing("ni".into())]);
        assert_eq!((r.text.as_str(), r.shown[0].as_str()), ("ab", "anib"));
        // Its keys belong to the input method.
        r.press(Key::Backspace, Modifiers::NONE);
        assert_eq!(r.text, "ab");
        r.frame(vec![
            Event::Composing(String::new()),
            Event::Text("に".into()),
        ]);
        assert_eq!((r.text.as_str(), r.shown[0].as_str()), ("aにb", "aにb"));
    }

    #[test]
    fn a_double_click_takes_a_word_and_enter_leaves_the_field() {
        let mut r = Rig::new("one two", false);
        let tap = |pressed| Event::PointerButton {
            pos: pos2(10.0, 10.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        r.frame(vec![tap(true), tap(false)]);
        r.frame(vec![tap(true), tap(false)]);
        r.typed("1");
        assert_eq!(r.text, "1 two");
        r.press(Key::Enter, Modifiers::NONE).typed("lost");
        assert_eq!(r.text, "1 two");
    }
}
