//! UI building blocks shared by the launcher shell and the session process.
//!
//! - [`font`] — the 8×16 bitmap font, still rendering the Ctrl+Alt+S overlay and
//!   the transient toasts straight into the softbuffer frame;
//! - [`theme`] — the handoff's design tokens and fonts;
//! - [`kit`] — the immediate-mode toolkit those surfaces are written for;
//! - [`host`] — windows showing them, alone or beside a session's;
//! - [`end_dialog`] — the Session-ended/lost epilogue dialogs;
//! - [`help`] — the About facts and shortcut tables both Help menus draw from.

pub mod end_dialog;
pub mod font;
pub mod help;
pub mod host;
pub mod kit;
pub mod theme;
