//! What lives between frames, and what one frame takes in and gives out.

use super::field::FieldState;
use super::geom::{Align, Layout, Pos2, Rect, Vec2, pos2, vec2};
use super::paint::{Clipped, Shape, Sheet, damage, paint};
use super::style::{Color32, Palette};
use super::text::Fonts;
use super::ui::Ui;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Names a widget across frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(u64);

impl Id {
    pub fn new(name: impl Hash) -> Id {
        let mut h = std::hash::DefaultHasher::new();
        name.hash(&mut h);
        Id(h.finish())
    }
    pub fn with(self, name: impl Hash) -> Id {
        Id::new((self.0, Id::new(name).0))
    }
}

/// The keys the screens and text fields listen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    Backspace,
    Delete,
    End,
    Enter,
    Escape,
    Home,
    Space,
    Tab,
    A,
    B,
    E,
    F,
    H,
    K,
    N,
    U,
    W,
    Y,
    Z,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    /// Cmd on a Mac, Ctrl elsewhere.
    pub command: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        alt: false,
        ctrl: false,
        shift: false,
        command: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
}

/// Something the user did. Positions are in points from the window's top left.
// Not Debug: text and pastes can be passwords.
#[derive(Clone, PartialEq)]
pub enum Event {
    Copy,
    Cut,
    Paste(String),
    Text(String),
    /// Text an input method is still composing, shown but not entered.
    Composing(String),
    Key {
        key: Key,
        pressed: bool,
        modifiers: Modifiers,
    },
    PointerMoved(Pos2),
    PointerButton {
        pos: Pos2,
        button: PointerButton,
        pressed: bool,
        modifiers: Modifiers,
    },
    PointerGone,
    /// How far the contents should move, in points.
    Scroll(Vec2),
}

/// What a frame is given.
#[derive(Clone, Default)]
pub struct RawInput {
    pub screen_rect: Option<Rect>,
    /// Seconds since any fixed moment.
    pub time: f64,
    pub events: Vec<Event>,
    pub close_requested: bool,
    /// The window has the keyboard.
    pub focused: bool,
    pub monitor_size: Option<Vec2>,
}

/// This frame's input as a screen sees it.
#[derive(Default)]
pub struct InputState {
    pub events: Vec<Event>,
    pub modifiers: Modifiers,
    pub time: f64,
    pub close_requested: bool,
    pub monitor_size: Option<Vec2>,
    pub(super) focused: bool,
    pub(super) screen: Option<Rect>,
    pub(super) pointer: Option<Pos2>,
    pub(super) scroll: Vec2,
}

impl InputState {
    pub fn key_pressed(&self, wanted: Key) -> bool {
        self.key(wanted).is_some()
    }
    fn key(&self, wanted: Key) -> Option<Modifiers> {
        self.events.iter().find_map(|e| match e {
            Event::Key {
                key,
                pressed: true,
                modifiers,
            } if *key == wanted => Some(*modifiers),
            _ => None,
        })
    }
}

/// What a widget wants from the pointer and the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// Clicks, and Enter or Space when Tab has reached it.
    Button,
    /// Clicks, drags and typing.
    Field,
    /// Drags that select its words. Tab passes it by.
    Words,
}

#[derive(Clone, Copy)]
struct Target {
    id: Id,
    rect: Rect,
    role: Role,
}

/// A sheet of the frame: the window itself, or an area floating over it.
pub(super) struct Sheaf {
    id: Option<Id>,
    pub shapes: Vec<Clipped>,
    targets: Vec<Target>,
    /// What it covers, so that what is under it does not feel the pointer.
    pub rect: Rect,
}

impl Sheaf {
    /// Takes back everything drawn on it.
    pub fn clear(&mut self) {
        *self = Sheaf::new(self.id);
    }

    fn new(id: Option<Id>) -> Sheaf {
        Sheaf {
            id,
            shapes: Vec::new(),
            targets: Vec::new(),
            rect: Rect::NOTHING,
        }
    }
}

/// The part of the state a screen may ask about by id.
#[derive(Default)]
pub struct Memory {
    focus: Option<Id>,
}

impl Memory {
    pub(super) fn focus_on(&mut self, id: Id) {
        self.focus = Some(id);
    }
    pub(super) fn drop_focus(&mut self) {
        self.focus = None;
    }
    pub fn has_focus(&self, id: Id) -> bool {
        self.focus == Some(id)
    }
}

/// What a screen asks of the window it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportCommand {
    Close,
    /// Stay open though the user asked to close.
    CancelClose,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Press {
    pub id: Id,
    pub at: Pos2,
}

#[derive(Default)]
struct Pointer {
    /// What the button went down on and is still held on.
    held: Option<Press>,
    /// This frame's click, and how many quick ones it makes.
    clicked: Option<(Press, u32)>,
    last_click: Option<(Id, f64, u32)>,
    /// The button went down this frame.
    pressed: Option<Press>,
}

pub(super) struct State {
    pub fonts: Fonts,
    ppp: f32,
    pub input: InputState,
    pub memory: Memory,
    pointer: Pointer,
    /// This frame's sheets as they fill, and the last frame's whole ones.
    pub sheets: Vec<Sheaf>,
    last: Vec<Sheaf>,
    pub area_sizes: HashMap<Id, Vec2>,
    pub scroll: HashMap<Id, (f32, f32)>,
    pub fields: HashMap<Id, FieldState>,
    /// Words selected in a label: which one, from where, to where.
    pub selection: Option<(Id, usize, usize)>,
    pub palette: Palette,
    pub copied: Option<String>,
    commands: Vec<ViewportCommand>,
    /// Where an input method should put its window, while a field has the keyboard.
    pub caret: Option<Rect>,
    /// The pointer is over words that can be selected.
    pub over_text: bool,
    repaint_after: Option<Duration>,
    waker: Option<Arc<dyn Fn() + Send + Sync>>,
    painted: Vec<Clipped>,
}

/// A handle on one window's state. Clones share it, and may cross threads.
#[derive(Clone)]
pub struct Context(Arc<Mutex<State>>);

/// The words a frame put on screen: what tests look at.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedText {
    pub text: String,
    pub rect: Rect,
    pub clip: Rect,
    pub color: Color32,
}

/// What a frame leaves for its window to do.
#[derive(Default)]
pub struct FullOutput {
    pub texts: Vec<PlacedText>,
    /// Text for the clipboard.
    pub copied: Option<String>,
    pub commands: Vec<ViewportCommand>,
    /// Run another frame after this long.
    pub repaint_after: Option<Duration>,
    /// A text field has the keyboard, with its caret here.
    pub caret: Option<Rect>,
    /// The pointer should show that there are words under it.
    pub over_text: bool,
}

/// Two clicks this close in time are a double click.
const DOUBLE_CLICK_SECONDS: f64 = 0.3;

impl Context {
    pub fn new(palette: Palette) -> Context {
        Context(Arc::new(Mutex::new(State {
            fonts: Fonts::new(1.0),
            ppp: 1.0,
            input: InputState::default(),
            memory: Memory::default(),
            pointer: Pointer::default(),
            sheets: Vec::new(),
            last: Vec::new(),
            area_sizes: HashMap::new(),
            scroll: HashMap::new(),
            fields: HashMap::new(),
            selection: None,
            palette,
            copied: None,
            commands: Vec::new(),
            caret: None,
            over_text: false,
            repaint_after: None,
            waker: None,
            painted: Vec::new(),
        })))
    }

    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Pixels to a point.
    pub fn set_pixels_per_point(&self, ppp: f32) {
        self.state().ppp = ppp;
    }
    pub fn pixels_per_point(&self) -> f32 {
        self.state().ppp
    }
    /// Called, from any thread, when something asks for a frame now.
    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.state().waker = Some(Arc::new(wake));
    }

    /// Runs one frame of `screen`.
    pub fn run_ui(&self, input: RawInput, screen: impl FnOnce(&mut Ui)) -> FullOutput {
        self.state().begin(input);
        let whole = self.content_rect();
        let mut ui = Ui::root(self.clone(), whole, Layout::top_down(Align::Min));
        screen(&mut ui);
        let mut state = self.state();
        state.end();
        state.output()
    }

    /// Paints the last frame onto `sheet`, which still holds what the call before left
    /// unless `fresh`. Returns whether anything changed.
    pub fn paint(&self, ground: Color32, sheet: &mut Sheet<'_>, fresh: bool) -> bool {
        let state = &mut *self.state();
        let shapes: Vec<Clipped> = state
            .last
            .iter()
            .flat_map(|s| s.shapes.iter().cloned())
            .collect();
        let area = if fresh {
            let size = vec2(sheet.width as f32, sheet.height as f32) * (1.0 / state.ppp);
            Some(Rect::from_min_size(Pos2::ZERO, size))
        } else {
            damage(&state.painted, &shapes)
        };
        if let Some(area) = area {
            paint(&shapes, &mut state.fonts, state.ppp, ground, area, sheet);
        }
        state.painted = shapes;
        area.is_some()
    }

    pub fn content_rect(&self) -> Rect {
        let none = Rect::from_min_max(Pos2::ZERO, Pos2::ZERO);
        self.state().input.screen.unwrap_or(none)
    }
    pub fn input<R>(&self, read: impl FnOnce(&InputState) -> R) -> R {
        read(&self.state().input)
    }
    pub fn memory<R>(&self, read: impl FnOnce(&Memory) -> R) -> R {
        read(&self.state().memory)
    }
    pub fn copy_text(&self, text: String) {
        self.state().copied = Some(text);
    }
    pub fn send_viewport_cmd(&self, command: ViewportCommand) {
        self.state().commands.push(command);
    }
    pub fn request_repaint(&self) {
        self.request_repaint_after(Duration::ZERO);
        let waker = self.state().waker.clone();
        if let Some(wake) = waker {
            wake();
        }
    }
    /// Sooner requests win.
    pub fn request_repaint_after(&self, wait: Duration) {
        self.state().repaint_after(wait);
    }
}

impl State {
    pub fn scale(&self) -> f32 {
        self.ppp
    }
    pub fn repaint_after(&mut self, wait: Duration) {
        self.repaint_after = Some(self.repaint_after.map_or(wait, |w| w.min(wait)));
    }

    fn begin(&mut self, raw: RawInput) {
        self.fonts.begin_frame(self.ppp);
        self.caret = None;
        self.over_text = false;
        self.sheets = vec![Sheaf::new(None)];
        self.pointer.clicked = None;
        self.pointer.pressed = None;
        let i = &mut self.input;
        i.events = raw.events;
        i.time = raw.time;
        i.close_requested = raw.close_requested;
        i.focused = raw.focused;
        i.monitor_size = raw.monitor_size;
        i.screen = raw.screen_rect.or(i.screen);
        i.scroll = Vec2::ZERO;
        let events = std::mem::take(&mut self.input.events);
        for e in &events {
            match e {
                Event::PointerMoved(at) => self.input.pointer = Some(*at),
                Event::PointerGone => self.input.pointer = None,
                Event::Scroll(by) => self.input.scroll = self.input.scroll + *by,
                Event::Key { modifiers, .. } => self.input.modifiers = *modifiers,
                Event::PointerButton {
                    pos,
                    pressed,
                    modifiers,
                    button: PointerButton::Primary,
                } => {
                    self.input.pointer = Some(*pos);
                    self.input.modifiers = *modifiers;
                    self.button(*pos, *pressed);
                }
                _ => {}
            }
        }
        self.input.events = events;
        self.keys();
    }

    fn button(&mut self, at: Pos2, down: bool) {
        let over = self.target_at(at).map(|t| t.id);
        if down {
            self.pointer.held = over.map(|id| Press { id, at });
            self.pointer.pressed = self.pointer.held;
            if over != self.memory.focus {
                self.memory.focus = None;
            }
            if over != self.selection.map(|s| s.0) {
                self.selection = None;
            }
        } else if let Some(press) = self.pointer.held.take()
            && over == Some(press.id)
        {
            let now = self.input.time;
            let count = match self.pointer.last_click {
                Some((id, then, n)) if id == press.id && now - then <= DOUBLE_CLICK_SECONDS => {
                    n + 1
                }
                _ => 1,
            };
            self.pointer.last_click = Some((press.id, now, count));
            self.pointer.clicked = Some((Press { at, ..press }, count));
        }
    }

    /// Tab moves the focus, Escape drops it, Enter and Space press a focused button.
    fn keys(&mut self) {
        let front = self.last.iter().rev().find(|s| !s.targets.is_empty());
        let stops: Vec<Target> = front.map_or_else(Vec::new, |s| {
            let stop = |t: &&Target| t.role != Role::Words;
            s.targets.iter().filter(stop).copied().collect()
        });
        let now = stops.iter().position(|t| Some(t.id) == self.memory.focus);
        if let Some(modifiers) = self.input.key(Key::Tab)
            && !stops.is_empty()
        {
            let n = stops.len();
            let next = match (now, modifiers.shift) {
                (Some(i), false) => (i + 1) % n,
                (Some(i), true) => (i + n - 1) % n,
                (None, false) => 0,
                (None, true) => n - 1,
            };
            self.memory.focus = Some(stops[next].id);
        } else if self.input.key_pressed(Key::Escape) {
            self.memory.focus = None;
        } else if let Some(t) = now.map(|i| stops[i])
            && t.role == Role::Button
            && (self.input.key_pressed(Key::Enter) || self.input.key_pressed(Key::Space))
        {
            let at = t.rect.center();
            self.pointer.clicked = Some((Press { id: t.id, at }, 1));
        }
    }

    /// The topmost thing at `at` that wants the pointer, as the last frame lay.
    fn target_at(&self, at: Pos2) -> Option<Target> {
        for sheet in self.last.iter().rev() {
            let hit = |t: &&Target| t.rect.contains(at);
            if let Some(t) = sheet.targets.iter().rev().find(hit) {
                return Some(*t);
            }
            if sheet.id.is_some() && sheet.rect.contains(at) {
                return None;
            }
        }
        None
    }

    /// The pointer is on `sheet` and not on something floating over it.
    pub fn sheet_has_pointer(&self, sheet: usize) -> Option<Pos2> {
        let at = self.input.pointer?;
        let id = self.sheets[sheet].id;
        let above = self.last.iter().rev().take_while(|s| s.id != id);
        let covered = above.into_iter().any(|s| s.rect.contains(at));
        (!covered).then_some(at)
    }

    /// Puts a widget where the pointer can find it, and tells what the pointer did.
    pub fn touch(&mut self, sheet: usize, id: Id, rect: Rect, role: Role) -> Touch {
        self.sheets[sheet].targets.push(Target { id, rect, role });
        let over = self.input.pointer.and_then(|p| self.target_at(p));
        let clicks = self.pointer.clicked.filter(|c| c.0.id == id);
        Touch {
            hovered: over.is_some_and(|t| t.id == id),
            clicks: clicks.map_or(0, |c| c.1),
            pressed: self.pointer.pressed.is_some_and(|p| p.id == id),
            held: self.pointer.held.is_some_and(|p| p.id == id),
            pressed_at: self.pointer.pressed.filter(|p| p.id == id).map(|p| p.at),
        }
    }

    /// Opens a floating sheet over everything so far.
    pub fn open_sheet(&mut self, id: Id) -> usize {
        self.sheets.push(Sheaf::new(Some(id)));
        self.sheets.len() - 1
    }

    fn end(&mut self) {
        self.last = std::mem::take(&mut self.sheets);
        let here = |id: Id| {
            let named = |s: &Sheaf| s.targets.iter().any(|t| t.id == id);
            self.last.iter().any(named)
        };
        // Whatever was not drawn cannot hold the keyboard.
        self.memory.focus = self.memory.focus.filter(|id| here(*id));
        self.selection = self.selection.filter(|s| here(s.0));
        let shown: Vec<Id> = self.last.iter().filter_map(|s| s.id).collect();
        self.area_sizes.retain(|id, _| shown.contains(id));
        self.fields.retain(|id, _| {
            let named = |s: &Sheaf| s.targets.iter().any(|t| t.id == *id);
            self.last.iter().any(named)
        });
    }

    fn output(&mut self) -> FullOutput {
        let mut texts = Vec::new();
        for s in self.last.iter().flat_map(|s| &s.shapes) {
            if let Shape::Text { pos, galley, .. } = &s.shape {
                texts.push(PlacedText {
                    text: galley.text().to_owned(),
                    rect: galley.rect.translate(*pos - pos2(0.0, 0.0)),
                    clip: s.clip,
                    color: galley.first_color(),
                });
            }
        }
        FullOutput {
            texts,
            copied: self.copied.take(),
            commands: std::mem::take(&mut self.commands),
            repaint_after: self.repaint_after.take(),
            caret: self.caret,
            over_text: self.over_text,
        }
    }
}

/// What the pointer did to one widget this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Touch {
    pub hovered: bool,
    /// How many quick clicks this frame's click makes; 0 without one.
    pub clicks: u32,
    pub pressed: bool,
    pub held: bool,
    pub pressed_at: Option<Pos2>,
}
