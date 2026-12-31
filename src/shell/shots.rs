//! Every launcher and session-side screen, laid out headlessly from made-up data.
//!
//! `every_screen_draws` checks that each one lays out, that its buttons can be reached
//! by clicking on their words, and that its text stays inside the window. Set
//! `MDRDP_SHOTS=<dir>` (and `MDRDP_SCALE`, 2 unless given) and it also writes each screen there as a PNG plus the text it
//! placed, which is how a change to the toolkit is compared with the version before it.

use super::*;
use crate::disconnect::{LostSession, ServerFarewell};
use crate::ui::end_dialog::{self, EndInfo, EndOutcome};
use crate::ui::kit::{
    Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Sheet, Ui,
};

/// What the pretend user does before the picture is taken.
enum Do {
    /// Click the text that reads exactly this.
    Click(&'static str),
    Type(&'static str),
    Press(Key),
}
use Do::*;

fn favourites() -> Favourites {
    let mut out = Favourites::default();
    for (name, host, user, at) in [
        ("Quench", "quench", Some("ano"), Some(1)),
        (
            "Temper",
            "temper.lan.example",
            Some("alice@example.com"),
            None,
        ),
        ("Build box", "192.0.2.17", None, None),
    ] {
        let mut f = Favourite::new(name, host);
        f.username = user.map(str::to_owned);
        f.last_used = at;
        f.keychain_account = user.map(str::to_owned);
        out.add(f).unwrap();
    }
    out
}

fn app(favourites: Favourites) -> LauncherApp {
    LauncherApp::new(
        favourites,
        PathBuf::from("/etc/mdrdp/favourites.toml"),
        crate::settings::Settings::default(),
        None,
        menus::LauncherMenu::none(),
    )
}

/// The launcher with a connect under way, in the state `tweak` puts it in.
fn connecting(tweak: impl FnOnce(&mut ConnectFlow)) -> LauncherApp {
    let mut a = app(favourites());
    // The sender is leaked so the pipe never reads as closed.
    let (tx, rx) = std::sync::mpsc::channel();
    std::mem::forget(tx);
    let mut flow = ConnectFlow {
        name: "Quench".into(),
        host: "quench".into(),
        port: 3389,
        account: "ano".into(),
        child: None,
        child_stdin: None,
        rx,
        arrived: vec![
            ("tcp_connect".into(), 4, None),
            ("tls_handshake".into(), 23, Some("TLS 1.3".into())),
        ],
        started: Instant::now(),
        failure: None,
        cert_prompt: None,
        password_prompt: None,
        args: Vec::new(),
        reprompt: false,
        confirm_forget_pin: false,
    };
    tweak(&mut flow);
    a.connect_flow = Some(flow);
    a
}

fn failed(kind_text: &str) -> LauncherApp {
    let error = kind_text.to_owned();
    connecting(move |f| {
        f.failure = Some(dialogs::ConnectFailure {
            kind: dialogs::classify(&error),
            host: f.host.clone(),
            port: f.port,
            account: f.account.clone(),
            error,
        })
    })
}

type Draw = Box<dyn FnMut(&mut Ui)>;

fn launcher(mut a: LauncherApp) -> ([f32; 2], Draw) {
    (WINDOW_SIZE, Box::new(move |ui| a.draw(ui)))
}

fn end(outcome: EndOutcome) -> ([f32; 2], Draw) {
    let info = EndInfo {
        outcome,
        session_name: "Kiln".into(),
        duration_secs: 750,
        drift_ms: Some(1.4),
        cache_share: Some(0.62),
    };
    let mut open = false;
    let size = end_dialog::window_size(&info);
    (
        size,
        Box::new(move |ui| {
            end_dialog::draw(ui, &info, &mut open);
        }),
    )
}

/// A name, a size with what draws it, and what the user does.
type Scene = (&'static str, ([f32; 2], Draw), Vec<Do>);

fn scenes() -> Vec<Scene> {
    let pin = |c: &str| c.repeat(64);
    let changed = format!(
        "network error: certificate for quench:3389 has CHANGED.\n  pinned:    sha256:{}\n  presented: sha256:{}\nRefusing to connect.",
        pin("a"),
        pin("b")
    );
    let settings = |pane: &'static str| {
        let mut a = app(favourites());
        a.open_settings();
        (launcher(a), vec![Click(pane)])
    };
    let mut quitting = app(favourites());
    quitting.modal = Some(Modal::Quit);
    let mut about = app(favourites());
    about.modal = Some(Modal::About);
    let mut shortcuts = app(favourites());
    shortcuts.modal = Some(Modal::Shortcuts);
    let mut edit = app(favourites());
    edit.open_edit();
    let mut remove = app(favourites());
    remove.open_remove();
    let mut empty = app(Favourites::default());
    empty.wizard = None;
    let mut out = vec![
        (
            "list",
            launcher(app(favourites())),
            vec![Press(Key::ArrowDown)],
        ),
        ("empty", launcher(empty), vec![]),
        (
            "wizard-1",
            launcher(app(Favourites::default())),
            vec![Type("quench")],
        ),
        (
            "wizard-1-error",
            launcher(app(Favourites::default())),
            vec![Press(Key::Enter)],
        ),
        (
            "wizard-2",
            launcher(app(Favourites::default())),
            vec![Type("quench"), Press(Key::Enter)],
        ),
        (
            "wizard-3",
            launcher(app(Favourites::default())),
            vec![
                Type("quench"),
                Press(Key::Enter),
                Type("ano"),
                Press(Key::Enter),
            ],
        ),
        ("about", launcher(about), vec![]),
        ("shortcuts", launcher(shortcuts), vec![]),
        ("edit", launcher(edit), vec![]),
        ("remove", launcher(remove), vec![]),
        ("quit", launcher(quitting), vec![]),
        ("connecting", launcher(connecting(|_| ())), vec![]),
        ("cert-changed", launcher(failed(&changed)), vec![]),
        (
            "failed-auth",
            launcher(failed("CredSSP: logon failure (0xc000006d)")),
            vec![],
        ),
        (
            "failed-io",
            launcher(failed("network error: Connection refused (os error 61)")),
            vec![],
        ),
        (
            "cert-first",
            launcher(connecting(|f| {
                f.cert_prompt = Some(dialogs::CertPromptInfo {
                    host: "quench:3389".into(),
                    fingerprint: "0123456789abcdef".repeat(4),
                    store_path: "/etc/mdrdp/known_hosts".into(),
                })
            })),
            vec![],
        ),
        (
            "password",
            launcher(connecting(|f| {
                f.password_prompt = Some(dialogs::PasswordPromptState {
                    account: "ano".into(),
                    reason: "no password is stored for ano".into(),
                    entering: true,
                    input: mdcrypt::Wiping::new(String::new()),
                    save: true,
                })
            })),
            vec![Type("typed")],
        ),
        (
            "password-none",
            launcher(connecting(|f| {
                f.password_prompt = Some(dialogs::PasswordPromptState {
                    account: "ano".into(),
                    reason: "no password is stored for ano".into(),
                    entering: false,
                    input: mdcrypt::Wiping::new(String::new()),
                    save: false,
                })
            })),
            vec![],
        ),
        ("end", end(EndOutcome::Ended), vec![]),
        (
            "end-server",
            end(EndOutcome::ServerEnded(ServerFarewell {
                headline: "is restarting",
                detail: "The host is rebooting. It will take connections again once it is back."
                    .into(),
            })),
            vec![],
        ),
        (
            "end-lost",
            end(EndOutcome::Lost(LostSession {
                detail: "The connection dropped.".into(),
                technical: "network error: connection reset by peer (os error 54)".into(),
            })),
            vec![Click("Technical details")],
        ),
        (
            "help-about",
            (
                crate::ui::help::ABOUT_WINDOW,
                Box::new({
                    let mut icon = None;
                    move |ui: &mut Ui| {
                        crate::ui::help::about_window(ui, &mut icon);
                    }
                }),
            ),
            vec![],
        ),
        (
            "help-shortcuts",
            (
                crate::ui::help::SHORTCUTS_WINDOW,
                Box::new(|ui: &mut Ui| {
                    crate::ui::help::shortcuts_window(ui, &crate::ui::help::session_shortcuts());
                }),
            ),
            vec![],
        ),
        ("diag-latency", latency(), vec![]),
        ("diag-channels", channels(), vec![]),
        ("diag-cache", cache(), vec![]),
    ];
    for pane in settings_ui::Pane::ALL {
        let ((size, draw), clicks) = settings(pane.label());
        let name: &'static str = Box::leak(format!("settings-{}", pane.label()).into_boxed_str());
        out.push((name, (size, draw), clicks));
    }
    out
}

fn latency() -> ([f32; 2], Draw) {
    let mut stats = crate::stats::SessionStats::new();
    for i in 0..400u32 {
        // A saw with a rare spike: gives every percentile colour something to paint.
        let us = 6_000 + (i * 733) % 5_000 + if i % 37 == 0 { 25_000 } else { 0 };
        stats.latency.record(us);
    }
    let who = "alice@temper:3389 · pid 4821";
    (
        [900.0, 700.0],
        Box::new(move |ui| {
            crate::diag::latency::ui_with_session(ui, &stats, Some(("Temper", who)));
        }),
    )
}

fn channels() -> ([f32; 2], Draw) {
    use crate::diag::channels::{
        ChannelRow, ChannelState, ChannelsSnapshot, CodecBar, ProcessRows, TimelineEntry,
    };
    let row = |name, description: &str, state, counter: Option<&str>| ChannelRow {
        name,
        description: description.to_owned(),
        state,
        counter: counter.map(str::to_owned),
    };
    let bar = |label: &str, updates, mib: u64| CodecBar {
        label: label.to_owned(),
        updates,
        painted_bytes: mib << 20,
    };
    let stage = |stage: &str, elapsed_ms| TimelineEntry {
        stage: stage.to_owned(),
        elapsed_ms,
    };
    let snapshot = ChannelsSnapshot {
        channels: vec![
            row(
                "DRDYNVC",
                "joined · carries EGFX and audio",
                ChannelState::Joined,
                Some("2 DVCs open"),
            ),
            row(
                "RDPSND",
                "joined · 44.1 kHz stereo → 48 kHz mono",
                ChannelState::Joined,
                Some("222 packets"),
            ),
            row(
                "RDPDR",
                "joined · no redirection offered",
                ChannelState::JoinedIdle,
                Some("idle"),
            ),
            row(
                "AINPUT",
                "not requested · also ECHO, RAIL",
                ChannelState::NotRequested,
                None,
            ),
        ],
        codecs: vec![
            bar("ClearCodec", 1_284, 186),
            bar("RFX Progressive", 702, 98),
            bar("Uncompressed", 41, 12),
        ],
        timeline: vec![
            stage("tcp_connect", 3.0),
            stage("tls_handshake", 41.0),
            stage("Credssp", 118.0),
            stage("BasicSettingsExchangeWaitResponse", 12.0),
        ],
        total_to_first_frame_ms: Some(255.0),
        process: ProcessRows {
            cpu_average_percent: Some(0.57),
            peak_resident_bytes: Some(169 << 20),
            frames: 2_027,
            bytes_in: 296 << 20,
        },
        session: Some((
            "Temper".to_owned(),
            "alice@temper:3389 · pid 4821".to_owned(),
        )),
        ..Default::default()
    };
    (
        [900.0, 700.0],
        Box::new(move |ui| {
            crate::diag::channels::ui(ui, &snapshot);
        }),
    )
}

fn cache() -> ([f32; 2], Draw) {
    use std::time::Duration;
    let base = Instant::now();
    let mut slots = crate::stats::SlotStats::new();
    for i in 0..300u16 {
        let codec = ["ClearCodec", "RemoteFxProgressive", "Uncompressed"][usize::from(i % 3)];
        slots.fill(i * 2, 64, 32 + i, codec, 900 + u64::from(i) * 37);
        slots.hit_at(
            i * 2,
            u32::from(i % 23),
            base + Duration::from_secs(u64::from(i % 140)),
        );
    }
    let stats = crate::stats::CacheStats {
        hits: 5_120,
        misses: 730,
        entries: 300,
        evictions: 12,
        bytes_served: 41 << 20,
        bytes_stored: 9 << 20,
        bytes_from_wire: 27 << 20,
    };
    let now = base + Duration::from_secs(150);
    let mut window = crate::diag::cache::CacheWindow::new();
    let who = "alice@temper:3389 · pid 4821";
    (
        [900.0, 700.0],
        Box::new(move |ui| {
            window.ui(ui, &slots, &stats, Some(("Temper", who)), now);
        }),
    )
}

/// A pretend window.
struct Rig {
    ctx: Context,
    size: [f32; 2],
    scale: f32,
    time: f64,
    texts: Vec<crate::ui::kit::PlacedText>,
}

impl Rig {
    fn new(size: [f32; 2], scale: f32) -> Rig {
        let ctx = theme::context();
        ctx.set_pixels_per_point(scale);
        Rig {
            ctx,
            size,
            scale,
            time: 0.0,
            texts: Vec::new(),
        }
    }
    fn frame(&mut self, events: Vec<Event>, draw: &mut dyn FnMut(&mut Ui)) {
        self.time += 0.3;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size.into())),
            time: self.time,
            events,
            focused: true,
            ..Default::default()
        };
        self.texts = self.ctx.run_ui(input, draw).texts;
        self.texts
            .retain(|t| !t.text.trim().is_empty() && t.rect.intersect(t.clip).is_positive());
    }
    fn click(&mut self, at: Pos2, draw: &mut dyn FnMut(&mut Ui)) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at)], draw);
        self.frame(vec![button(true)], draw);
        self.frame(vec![button(false)], draw);
        self.frame(vec![Event::PointerGone], draw);
    }
    fn find(&self, text: &str) -> Option<Pos2> {
        let found = self.texts.iter().rev().find(|t| t.text == text);
        found.map(|t| t.rect.center())
    }
    fn image(&self) -> (u32, u32, Vec<u8>) {
        let [w, h] = self.size.map(|v| (v * self.scale) as usize);
        let mut pixels = vec![0; w * h];
        let mut sheet = Sheet {
            pixels: &mut pixels,
            width: w,
            height: h,
        };
        self.ctx.paint(theme::BG_WINDOW, &mut sheet, true);
        let rgba = pixels.iter().flat_map(|p| {
            let [_, r, g, b] = p.to_be_bytes();
            [r, g, b, 255]
        });
        (w as u32, h as u32, rgba.collect())
    }
}

#[test]
fn every_screen_draws() {
    let shots = std::env::var_os("MDRDP_SHOTS").map(PathBuf::from);
    for (name, (size, mut draw), steps) in scenes() {
        let scale = std::env::var("MDRDP_SCALE").map_or(2.0, |s| s.parse().unwrap());
        let mut rig = Rig::new(size, scale);
        // Centred areas and scroll areas settle on the second frame.
        rig.frame(vec![], &mut draw);
        rig.frame(vec![], &mut draw);
        for step in steps {
            match step {
                Click(text) => {
                    let at = rig
                        .find(text)
                        .unwrap_or_else(|| panic!("{name}: {text:?} is not on the screen"));
                    rig.click(at, &mut draw);
                }
                Type(text) => rig.frame(vec![Event::Text(text.to_owned())], &mut draw),
                Press(key) => {
                    let key = Event::Key {
                        key,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    };
                    rig.frame(vec![key], &mut draw);
                }
            }
        }
        for _ in 0..3 {
            rig.frame(vec![], &mut draw);
        }
        assert!(!rig.texts.is_empty(), "{name} drew no text");
        if let Some(dir) = &shots {
            std::fs::create_dir_all(dir).unwrap();
            let mut dump = String::new();
            for t in &rig.texts {
                use std::fmt::Write as _;
                let _ = writeln!(
                    dump,
                    "{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:02x}{:02x}{:02x}\t{:?}",
                    t.rect.min.x,
                    t.rect.min.y,
                    t.rect.max.x,
                    t.rect.max.y,
                    t.color.r(),
                    t.color.g(),
                    t.color.b(),
                    t.text
                );
            }
            std::fs::write(dir.join(format!("{name}.txt")), dump).unwrap();
            let (w, h, rgba) = rig.image();
            write_png(&dir.join(format!("{name}.png")), w, h, &rgba);
        }
    }
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) {
    use mdcodec::png;
    let file = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(file, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(rgba).unwrap();
}
