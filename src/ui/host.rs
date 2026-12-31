//! Windows that show a [`kit`](crate::ui::kit) screen.
//!
//! A [`UiWindow`] lives on whatever winit event loop is already running: the session
//! process opens its diagnostics, Help and end-of-session windows this way, routing
//! `WindowEvent`s to them by id. The launcher has nothing else to run, so [`run`] gives
//! it a loop of its own.
//!
//! Nothing here knows what the windows show. Content stays with the caller, so every
//! screen is testable without a window.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as WinitKey, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Icon, Window, WindowAttributes, WindowId};

use crate::present::{PresentStatus, Presenter};
use crate::ui::kit::{
    Context, Event, FullOutput, Key, Modifiers, PointerButton, RawInput, Rect, Sheet, Ui,
    ViewportCommand, pos2, vec2,
};
use crate::ui::theme;

/// A window showing one screen.
pub struct UiWindow {
    window: Arc<Window>,
    presenter: Presenter,
    ctx: Context,
    input: Input,
    /// The picture as last drawn. What the presenter lends out may hold an older one.
    picture: Vec<u32>,
    size: (u32, u32),
    /// The picture is newer than what the window shows.
    unshown: bool,
    /// The window has shown something, so it may be seen.
    visible: bool,
    text_cursor: bool,
    ime: bool,
    close_requested: bool,
}

impl UiWindow {
    /// Open a fixed-size window on the running loop.
    ///
    /// A diagnostics window that cannot open must never take the session down, so
    /// callers report the error and carry on.
    pub fn open(
        event_loop: &ActiveEventLoop,
        title: &str,
        size: [f32; 2],
    ) -> Result<UiWindow, String> {
        // Hidden until its first frame, or it flashes up empty. Not on Windows, which
        // never asks a hidden window to draw.
        let hidden = cfg!(target_os = "macos");
        UiWindow::open_with(event_loop, attributes(title, size).with_visible(!hidden))
    }

    fn open_with(
        event_loop: &ActiveEventLoop,
        attributes: WindowAttributes,
    ) -> Result<UiWindow, String> {
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| format!("window: {e}"))?;
        let window = Arc::new(window);
        let presenter = Presenter::new(window.clone())?;
        let ctx = theme::context();
        // Worker threads keep a context to ask for frames; they must not keep the window.
        let weak = Arc::downgrade(&window);
        ctx.set_waker(move || {
            if let Some(window) = weak.upgrade() {
                window.request_redraw();
            }
        });
        window.request_redraw();
        Ok(UiWindow {
            input: Input::new(window.scale_factor(), window.has_focus()),
            window,
            presenter,
            ctx,
            picture: Vec::new(),
            size: (0, 0),
            unshown: false,
            visible: false,
            text_cursor: false,
            ime: false,
            close_requested: false,
        })
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Ask for a new inner size, in points.
    ///
    /// `with_resizable(false)` stops the *user* dragging an edge; it does not stop the
    /// application asking, which is what lets a fixed dialog follow content the user
    /// expanded. The request is advisory — a window manager may answer with a
    /// different size, and the `Resized` event carries whatever it decided.
    pub fn resize_to(&self, size: [f32; 2]) {
        let _ = self
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(size[0], size[1]));
    }

    /// Take in a winit event for this window, and ask for a frame if it matters.
    pub fn on_window_event(&mut self, event: &WindowEvent) {
        if self.input.take(event) {
            self.window.request_redraw();
        }
    }

    /// Run one frame of `screen` and show what it drew.
    pub fn redraw(&mut self, screen: impl FnOnce(&mut Ui)) -> FullOutput {
        let size = self.window.inner_size();
        let area = NonZeroU32::new(size.width).zip(NonZeroU32::new(size.height));
        // A minimised window has no size, but its screen still runs: it may be asked to
        // close. It is laid out as it last was.
        let size = area.map_or(self.size, |(w, h)| (w.get(), h.get()));
        let scale = self.input.scale;
        self.ctx.set_pixels_per_point(scale);
        let events = std::mem::take(&mut self.input.events);
        // A screen draws before it acts on what was clicked, so the frame after an
        // event is the one that shows what it did.
        let settle = !events.is_empty() || self.close_requested;
        let points = vec2(size.0 as f32, size.1 as f32) * (1.0 / scale);
        let mut out = self.ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), points)),
                time: self.input.start.elapsed().as_secs_f64(),
                events,
                close_requested: std::mem::take(&mut self.close_requested),
                focused: self.input.focused,
                monitor_size: self.window.current_monitor().map(|m| {
                    let s = m.size().to_logical(m.scale_factor());
                    vec2(s.width, s.height)
                }),
            },
            screen,
        );
        self.follow(&mut out);
        let mut again = false;
        if let Some((width, height)) = area {
            match self.show(width, height) {
                Ok(()) => again = self.unshown,
                // The next event tries again; trying at once would only spin.
                Err(e) => tracing::warn!("a window could not be drawn: {e}"),
            }
        }
        if settle || again || out.repaint_after == Some(Duration::ZERO) {
            self.window.request_redraw();
        }
        out
    }

    /// Does what the frame asked of the system.
    fn follow(&mut self, out: &mut FullOutput) {
        if let Some(text) = out.copied.take()
            && let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set_text(text))
        {
            tracing::warn!("could not copy: {e}");
        }
        if out.over_text != self.text_cursor {
            self.text_cursor = out.over_text;
            self.window.set_cursor(if out.over_text {
                CursorIcon::Text
            } else {
                CursorIcon::Default
            });
        }
        if out.caret.is_some() != self.ime {
            self.ime = out.caret.is_some();
            self.window.set_ime_allowed(self.ime);
        }
        if let Some(caret) = out.caret {
            self.window.set_ime_cursor_area(
                winit::dpi::LogicalPosition::new(caret.min.x, caret.min.y),
                winit::dpi::LogicalSize::new(caret.width().max(1.0), caret.height()),
            );
        }
    }

    /// Brings the picture up to date and puts it in the window.
    fn show(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<(), String> {
        let size = (width.get(), height.get());
        let fresh = size != self.size;
        if fresh {
            self.presenter.resize(width, height)?;
            self.picture = vec![0; size.0 as usize * size.1 as usize];
            self.size = size;
        }
        let mut sheet = Sheet {
            pixels: &mut self.picture,
            width: size.0 as usize,
            height: size.1 as usize,
        };
        self.unshown |= self.ctx.paint(theme::BG_WINDOW, &mut sheet, fresh);
        // macOS keeps what a window shows. Windows may be asking because it did not.
        if !self.unshown && cfg!(target_os = "macos") {
            return Ok(());
        }
        // While the compositor holds every buffer, the frame this asks for tries again.
        self.unshown = true;
        if self.presenter.can_start_frame(width, height) {
            let mut frame = self.presenter.frame()?;
            if frame.len() == self.picture.len() {
                frame.copy_from_slice(&self.picture);
                self.unshown = frame.present()? == PresentStatus::Busy;
            }
        }
        if !self.visible && !self.unshown {
            self.visible = true;
            self.window.set_visible(true);
        }
        Ok(())
    }
}

/// A window of a fixed size in points.
fn attributes(title: &str, size: [f32; 2]) -> WindowAttributes {
    WindowAttributes::default()
        .with_title(title)
        .with_inner_size(winit::dpi::LogicalSize::new(size[0], size[1]))
        .with_resizable(false)
}

/// Turns winit's events into the toolkit's, and keeps them for the next frame.
struct Input {
    events: Vec<Event>,
    scale: f32,
    focused: bool,
    modifiers: ModifiersState,
    /// In points.
    pointer: crate::ui::kit::Pos2,
    /// The finger that stands for the pointer.
    finger: Option<u64>,
    start: Instant,
}

/// How far a notch of a wheel scrolls, in points.
const LINE: f32 = 40.0;

impl Input {
    fn new(scale: f64, focused: bool) -> Input {
        Input {
            events: Vec::new(),
            scale: scale as f32,
            focused,
            modifiers: ModifiersState::empty(),
            pointer: pos2(0.0, 0.0),
            finger: None,
            start: Instant::now(),
        }
    }

    fn modifiers(&self) -> Modifiers {
        let m = self.modifiers;
        Modifiers {
            alt: m.alt_key(),
            ctrl: m.control_key(),
            shift: m.shift_key(),
            command: if cfg!(target_os = "macos") {
                m.super_key()
            } else {
                m.control_key()
            },
        }
    }

    /// Whether the event calls for a frame.
    fn take(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::Resized(_) => {}
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = *scale_factor as f32;
            }
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                self.modifiers = ModifiersState::empty();
                self.events.push(Event::Composing(String::new()));
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                return false;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.cast::<f32>();
                self.pointer = pos2(at.x / self.scale, at.y / self.scale);
                self.events.push(Event::PointerMoved(self.pointer));
            }
            WindowEvent::CursorLeft { .. } => self.events.push(Event::PointerGone),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.press(*state == ElementState::Pressed),
            WindowEvent::MouseWheel { delta, .. } => {
                self.events.push(Event::Scroll(match delta {
                    MouseScrollDelta::LineDelta(x, y) => vec2(*x, *y) * LINE,
                    MouseScrollDelta::PixelDelta(by) => {
                        vec2(by.x as f32, by.y as f32) * (1.0 / self.scale)
                    }
                }));
            }
            WindowEvent::Touch(touch) => return self.touch(touch),
            WindowEvent::Ime(ime) => match ime {
                Ime::Preedit(text, _) => self.events.push(Event::Composing(text.clone())),
                Ime::Commit(text) => self.events.push(Event::Text(text.clone())),
                Ime::Enabled | Ime::Disabled => {
                    self.events.push(Event::Composing(String::new()));
                }
            },
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let pressed = event.state == ElementState::Pressed;
                let text = event.text.as_deref();
                self.key(&event.logical_key, event.physical_key, text, pressed);
            }
            _ => return false,
        }
        true
    }

    fn press(&mut self, pressed: bool) {
        self.events.push(Event::PointerButton {
            pos: self.pointer,
            button: PointerButton::Primary,
            pressed,
            modifiers: self.modifiers(),
        });
    }

    /// The first finger down acts as the mouse.
    fn touch(&mut self, touch: &winit::event::Touch) -> bool {
        if touch.phase == TouchPhase::Started && self.finger.is_none() {
            self.finger = Some(touch.id);
        }
        if self.finger != Some(touch.id) {
            return false;
        }
        let at = touch.location.cast::<f32>();
        self.pointer = pos2(at.x / self.scale, at.y / self.scale);
        self.events.push(Event::PointerMoved(self.pointer));
        match touch.phase {
            TouchPhase::Started => self.press(true),
            TouchPhase::Moved => {}
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.finger = None;
                if touch.phase == TouchPhase::Ended {
                    self.press(false);
                }
                self.events.push(Event::PointerGone);
            }
        }
        true
    }

    fn key(
        &mut self,
        logical: &WinitKey,
        physical: PhysicalKey,
        text: Option<&str>,
        pressed: bool,
    ) {
        let modifiers = self.modifiers();
        let typed = text.filter(|t| pressed && !t.chars().any(char::is_control));
        // Ctrl and Alt together stand in for AltGr on Windows. What types a letter that
        // way is no shortcut.
        let alt_gr = cfg!(windows) && modifiers.ctrl && modifiers.alt;
        if alt_gr
            && key_of(logical).is_none()
            && let Some(text) = typed
        {
            self.events.push(Event::Text(text.to_owned()));
            return;
        }
        let key = key_of(logical).or_else(|| key_at(logical, physical));
        if pressed && let Some(event) = clipboard_event(logical, physical, modifiers) {
            self.events.extend(event());
            return;
        }
        if let Some(key) = key {
            self.events.push(Event::Key {
                key,
                pressed,
                modifiers,
            });
        }
        if !(modifiers.ctrl || modifiers.command)
            && let Some(text) = typed
        {
            self.events.push(Event::Text(text.to_owned()));
        }
    }
}

/// The letter a key gives, or on a layout without Latin letters the one it would give on
/// a US keyboard: that is what a shortcut goes by.
fn letter(logical: &WinitKey, physical: PhysicalKey) -> Option<char> {
    if let WinitKey::Character(c) = logical
        && let Some(c) = c.chars().next().filter(char::is_ascii_alphabetic)
    {
        return Some(c.to_ascii_lowercase());
    }
    match physical {
        _ if is_latin(logical) => None,
        PhysicalKey::Code(KeyCode::KeyC) => Some('c'),
        PhysicalKey::Code(KeyCode::KeyV) => Some('v'),
        PhysicalKey::Code(KeyCode::KeyX) => Some('x'),
        _ => None,
    }
}

/// What a clipboard shortcut does; the clipboard is read only when it is a paste.
fn clipboard_event(
    logical: &WinitKey,
    physical: PhysicalKey,
    m: Modifiers,
) -> Option<fn() -> Option<Event>> {
    let letter = letter(logical, physical).filter(|_| m.command && !m.alt);
    let named = match logical {
        WinitKey::Named(n) if cfg!(windows) => Some((*n, m.ctrl, m.shift)),
        _ => None,
    };
    match (letter, named) {
        (Some('c'), _) | (_, Some((NamedKey::Insert, true, false))) => Some(|| Some(Event::Copy)),
        (Some('x'), _) | (_, Some((NamedKey::Delete, false, true))) => Some(|| Some(Event::Cut)),
        (Some('v'), _) | (_, Some((NamedKey::Insert, false, true))) => Some(|| {
            let text = arboard::Clipboard::new().and_then(|mut c| c.get_text());
            text.ok().map(Event::Paste)
        }),
        _ => None,
    }
}

fn key_of(key: &WinitKey) -> Option<Key> {
    Some(match key {
        WinitKey::Named(named) => match named {
            NamedKey::ArrowDown => Key::ArrowDown,
            NamedKey::ArrowLeft => Key::ArrowLeft,
            NamedKey::ArrowRight => Key::ArrowRight,
            NamedKey::ArrowUp => Key::ArrowUp,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::End => Key::End,
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Home => Key::Home,
            NamedKey::Space => Key::Space,
            NamedKey::Tab => Key::Tab,
            _ => return None,
        },
        WinitKey::Character(c) => match c.to_ascii_lowercase().as_str() {
            "a" => Key::A,
            "b" => Key::B,
            "e" => Key::E,
            "f" => Key::F,
            "h" => Key::H,
            "k" => Key::K,
            "n" => Key::N,
            "u" => Key::U,
            "w" => Key::W,
            "y" => Key::Y,
            "z" => Key::Z,
            _ => return None,
        },
        _ => return None,
    })
}

/// A key that types something from a US keyboard goes by that, wherever it is.
fn is_latin(key: &WinitKey) -> bool {
    matches!(key, WinitKey::Character(c) if c.is_ascii())
}

/// The keys that act by themselves, where they are on a US keyboard, for layouts whose
/// letters are not Latin.
fn key_at(logical: &WinitKey, physical: PhysicalKey) -> Option<Key> {
    Some(match physical {
        _ if is_latin(logical) => return None,
        PhysicalKey::Code(KeyCode::KeyA) => Key::A,
        PhysicalKey::Code(KeyCode::KeyN) => Key::N,
        PhysicalKey::Code(KeyCode::KeyW) => Key::W,
        PhysicalKey::Code(KeyCode::KeyZ) => Key::Z,
        _ => return None,
    })
}

/// Shows one window until it closes. `start` is given the window and its context and
/// returns the screen to draw in it.
pub fn run<S: FnMut(&mut Ui)>(
    title: &str,
    size: [f32; 2],
    icon: Option<crate::ui::help::Icon>,
    start: impl FnOnce(&Window, &Context) -> S,
) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let icon = icon.and_then(|i| Icon::from_rgba(i.rgba, i.width, i.height).ok());
    let mut attributes = attributes(title, size).with_window_icon(icon.clone());
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows as _;
        attributes = attributes.with_taskbar_icon(icon);
    }
    let fixed = winit::dpi::LogicalSize::new(size[0], size[1]);
    attributes = attributes
        .with_min_inner_size(fixed)
        .with_max_inner_size(fixed)
        .with_visible(false);
    let mut solo = Solo {
        attributes,
        start: Some(start),
        shown: None,
        due: None,
        failed: None,
    };
    event_loop.run_app(&mut solo).map_err(|e| e.to_string())?;
    solo.failed.map_or(Ok(()), Err)
}

struct Solo<F, S> {
    attributes: WindowAttributes,
    start: Option<F>,
    shown: Option<(UiWindow, S)>,
    /// When the screen asked for its next frame.
    due: Option<Instant>,
    failed: Option<String>,
}

impl<F, S: FnMut(&mut Ui)> Solo<F, S> {
    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        let Some((window, screen)) = &mut self.shown else {
            return;
        };
        let closing = window.close_requested;
        let out = window.redraw(&mut *screen);
        // The screen hears of a close first, and may call it off.
        if closing && out.commands.contains(&ViewportCommand::CancelClose) {
            // It has something to ask.
            window.window.set_minimized(false);
        } else if closing {
            event_loop.exit();
        } else if out.commands.contains(&ViewportCommand::Close) {
            window.close_requested = true;
            window.request_redraw();
        }
        self.due = out.repaint_after.map(|wait| Instant::now() + wait);
    }
}

impl<S: FnMut(&mut Ui), F: FnOnce(&Window, &Context) -> S> ApplicationHandler for Solo<F, S> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(start) = self.start.take() else {
            return;
        };
        match UiWindow::open_with(event_loop, self.attributes.clone()) {
            Ok(window) => {
                let screen = start(&window.window, &window.ctx);
                self.shown = Some((window, screen));
                // Windows never asks a hidden window to draw, so its first frame is not
                // waited for.
                self.draw(event_loop);
                if cfg!(windows)
                    && let Some((window, _)) = &mut self.shown
                {
                    window.visible = true;
                    window.window.set_visible(true);
                }
            }
            Err(e) => {
                self.failed = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some((window, _)) = &mut self.shown else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                window.close_requested = true;
                // At once, as Windows never asks a minimised window to draw either.
                self.draw(event_loop);
            }
            WindowEvent::RedrawRequested => self.draw(event_loop),
            other => window.on_window_event(&other),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some((window, _)) = &self.shown
            && self.due.is_some_and(|due| due <= Instant::now())
        {
            self.due = None;
            window.request_redraw();
        }
        event_loop.set_control_flow(self.due.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(input: &mut Input, c: &str, code: KeyCode) -> Vec<&'static str> {
        let key = WinitKey::Character(c.into());
        input.key(&key, PhysicalKey::Code(code), Some(c), true);
        let name = |e: Event| match e {
            Event::Text(_) => "text",
            Event::Key { .. } => "key",
            Event::Copy => "copy",
            Event::Cut => "cut",
            _ => "other",
        };
        input.events.drain(..).map(name).collect()
    }

    #[test]
    fn a_shortcut_types_nothing_and_goes_by_place_on_other_alphabets() {
        let mut input = Input::new(2.0, true);
        assert_eq!(typed(&mut input, "n", KeyCode::KeyN), ["key", "text"]);
        assert_eq!(typed(&mut input, "ж", KeyCode::Semicolon), ["text"]);
        input.modifiers = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        assert_eq!(typed(&mut input, "w", KeyCode::KeyW), ["key"]);
        assert_eq!(typed(&mut input, "c", KeyCode::KeyC), ["copy"]);
        assert_eq!(typed(&mut input, "ч", KeyCode::KeyX), ["cut"]);
        // Dvorak's comma is where a US keyboard has its W.
        assert!(typed(&mut input, ",", KeyCode::KeyW).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_letter_typed_with_ctrl_and_alt_is_no_shortcut() {
        let mut input = Input::new(1.0, true);
        input.modifiers = ModifiersState::CONTROL | ModifiersState::ALT;
        assert_eq!(typed(&mut input, "ą", KeyCode::KeyA), ["text"]);
        assert_eq!(typed(&mut input, "a", KeyCode::KeyA), ["key"]);
    }

    #[test]
    fn only_the_first_finger_is_the_pointer() {
        let mut input = Input::new(2.0, true);
        let device_id = winit::event::DeviceId::dummy();
        let touch = |id, phase, x| {
            WindowEvent::Touch(winit::event::Touch {
                device_id,
                phase,
                location: winit::dpi::PhysicalPosition::new(x, 20.0),
                force: None,
                id,
            })
        };
        assert!(input.take(&touch(1, TouchPhase::Started, 40.0)));
        assert!(!input.take(&touch(2, TouchPhase::Started, 90.0)));
        assert!(!input.take(&touch(2, TouchPhase::Ended, 90.0)));
        assert!(input.take(&touch(1, TouchPhase::Ended, 44.0)));
        let presses: Vec<_> = input
            .events
            .iter()
            .filter_map(|e| match e {
                Event::PointerButton { pos, pressed, .. } => Some((*pos, *pressed)),
                _ => None,
            })
            .collect();
        assert_eq!(
            presses,
            [(pos2(20.0, 10.0), true), (pos2(22.0, 10.0), false)]
        );
    }
}
