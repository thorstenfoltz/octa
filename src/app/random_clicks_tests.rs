//! Random clicks, keys and commands through the whole window: does it ever
//! crash, or stop answering?
//!
//! The same questions about every button there is, without a test per button.
//! It found the SQL panel that froze beside three or more tabs, a crash in
//! Generate test data and a failed assertion in the Relationship map.
//!
//! Each test here starts this program again for the real work, in an empty
//! environment and an empty folder: a random click may open a file picker, a
//! browser or a sign-in, and none of them may reach the desktop, the network,
//! the keyring or the settings of whoever runs the tests. The parent watches
//! the clock, since a frozen window cannot report itself.
//!
//! `OCTA_RANDOM_CLICKS=200 cargo test random_clicks` tries 200 sessions
//! instead of a few. A failure names the session and its last steps.
//!
//! Linux only: elsewhere a file picker opens whatever the environment says.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use eframe::App;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use octa::ui::shortcuts::{ShortcutAction, queue_command};
use octa::ui::theme::{FontSettings, ThemeMode, apply_theme};
use strum::IntoEnumIterator;

use super::OctaApp;

const STEPS: usize = 40;
/// Longest without a new line in the log before the window counts as frozen.
/// Generous: a slow machine runs many other tests beside this one.
const FROZEN: Duration = Duration::from_secs(60);

#[test]
fn random_clicks_never_crash_or_freeze_the_window() {
    let sessions = std::env::var("OCTA_RANDOM_CLICKS").unwrap_or_else(|_| "3".into());
    alone("random_sessions", &sessions);
}

/// Opening the SQL panel copied the other tabs into its database, and the
/// window waited for the copy while the copy waited for the window.
#[test]
fn the_sql_panel_opens_beside_many_tabs() {
    alone("sql_panel_sessions", "4");
}

/// Run `test` of this file alone in its own process and watch it.
fn alone(test: &str, sessions: &str) {
    let dir = tempfile::tempdir().unwrap();
    let nowhere = "http://127.0.0.1:9";
    let out = std::fs::File::create(dir.path().join("out.txt")).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "--nocapture"])
        .arg(format!("app::random_clicks_tests::{test}"))
        .current_dir(dir.path())
        .env_clear()
        .env("HOME", dir.path())
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("OCTA_CONFIG_DIR", dir.path().join("config"))
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env("ALL_PROXY", nowhere)
        .env("HTTP_PROXY", nowhere)
        .env("HTTPS_PROXY", nowhere)
        .env("SESSIONS", sessions)
        .stdin(Stdio::null())
        .stderr(out.try_clone().unwrap())
        .stdout(out)
        .spawn()
        .unwrap();
    let read = |name: &str| {
        let bytes = std::fs::read(dir.path().join(name)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let (mut lines, mut since) = (0, Instant::now());
    let problem = loop {
        if let Some(status) = child.try_wait().unwrap() {
            // Exits with 0 as well when no test has that name.
            let ran = read("out.txt").contains("1 passed");
            break (!status.success() || !ran).then_some("crashed");
        }
        let now = read("log.txt").lines().count();
        if now != lines {
            (lines, since) = (now, Instant::now());
        } else if since.elapsed() > FROZEN {
            child.kill().unwrap();
            child.wait().unwrap();
            break Some("stopped answering");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let Some(problem) = problem else { return };
    let log = read("log.txt");
    let last: Vec<&str> = log.lines().rev().take(12).collect();
    let last: Vec<&str> = last.into_iter().rev().collect();
    panic!(
        "the window {problem} after\n{}\n\n{}",
        last.join("\n"),
        read("out.txt")
    );
}

fn sessions() -> u64 {
    std::env::var("SESSIONS").unwrap().parse().unwrap()
}

/// One line per step, written at once: what is there after a crash counts.
fn log(line: &str) {
    use std::io::Write;
    let mut file = std::fs::File::options()
        .create(true)
        .append(true)
        .open("log.txt")
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

/// Files of a few kinds, made here: `samples/` is in Git LFS.
fn files() -> Vec<PathBuf> {
    let rows: String = (0..300)
        .map(|i| {
            let (month, day) = (1 + i % 12, 1 + i % 28);
            format!("{i},item {},{}.5,2024-{month:02}-{day:02},\n", i % 7, i * 3)
        })
        .collect();
    let csv = format!("id,name,price,sold on,empty\n{rows}");
    let json = r#"[{"a": 1, "b": {"c": [1, 2, {"d": null}]}}, {"a": "x", "b": {}}]"#;
    let made = [
        ("sales.csv", csv.as_str()),
        ("one.csv", "a\n1\n"),
        ("nested.json", json),
        ("settings.yaml", "a: 1\nb: [x, 'y']\nc: {d: true}\n"),
        ("notes.md", "# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"),
        ("query.sql", "select 1;\nselect * from data;\n"),
    ];
    made.map(|(name, text)| {
        std::fs::write(name, text).unwrap();
        std::fs::canonicalize(name).unwrap()
    })
    .into()
}

struct Window {
    app: OctaApp,
    ctx: egui::Context,
    frame: eframe::Frame,
    time: f64,
    size: egui::Vec2,
    /// Middle and name of everything that can be clicked in the last frame.
    targets: Vec<(Pos2, String)>,
}

impl Window {
    fn open(files: &[PathBuf], theme: ThemeMode) -> Self {
        let settings = octa::ui::settings::AppSettings {
            check_updates_on_start: false,
            ..Default::default()
        };
        let icon = octa::ui::settings::IconVariant::Rose;
        let mut app = OctaApp::new(vec![], settings, icon);
        app.enqueue_open_files(files.to_vec());
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let font = FontSettings {
            size: 13.0,
            body: app.settings.body_font,
            custom_path: None,
        };
        apply_theme(&ctx, theme, font);
        let mut window = Self {
            app,
            ctx,
            frame: eframe::Frame::_new_kittest(),
            time: 0.0,
            size: vec2(1280.0, 800.0),
            targets: Vec::new(),
        };
        for _ in 0..10 {
            window.draw(vec![], Modifiers::NONE);
            std::thread::sleep(Duration::from_millis(10));
        }
        window
    }

    fn draw(&mut self, mut events: Vec<Event>, held: Modifiers) {
        events.insert(0, Event::ModifiersChanged(held));
        self.time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let (app, frame) = (&mut self.app, &mut self.frame);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui, frame));
        out.textures_delta.clear(); // nobody uploads them, which egui checks
        let tree = out.platform_output.accesskit_update;
        let _ = self.ctx.tessellate(out.shapes, 1.0);
        self.targets = tree
            .iter()
            .flat_map(|tree| &tree.nodes)
            .filter_map(|(_, node)| {
                use egui::accesskit::Role;
                let role = node.role();
                let clickable = matches!(
                    role,
                    Role::Button
                        | Role::CheckBox
                        | Role::RadioButton
                        | Role::ComboBox
                        | Role::TextInput
                        | Role::MultilineTextInput
                );
                let b = node.bounds().filter(|_| clickable && !node.is_disabled())?;
                let middle = pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
                Some((
                    middle,
                    format!("{role:?} {}", node.label().unwrap_or_default()),
                ))
            })
            .collect();
    }

    fn click(&mut self, at: Pos2, button: PointerButton, held: Modifiers) {
        self.draw(vec![Event::PointerMoved(at)], held);
        for pressed in [true, false] {
            let event = Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: held,
            };
            self.draw(vec![event], held);
        }
    }
}

/// xorshift, so a session is its number.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn of<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

#[test]
#[ignore = "started by random_clicks_never_crash_or_freeze_the_window"]
fn random_sessions() {
    let files = files();
    let commands: Vec<_> = ShortcutAction::iter()
        .filter(|a| *a != ShortcutAction::QuitApp)
        .collect();
    for session in 1..=sessions() {
        let mut dice = Dice(session.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let theme = dice.of(ThemeMode::ALL);
        let open: Vec<_> = (0..3)
            .map(|_| files[dice.below(files.len())].clone())
            .collect();
        log(&format!("session {session}, {theme:?}, {open:?}"));
        let mut window = Window::open(&open, theme);
        for _ in 0..STEPS {
            step(&mut window, &mut dice, &commands);
        }
    }
}

fn step(window: &mut Window, dice: &mut Dice, commands: &[ShortcutAction]) {
    let held = dice.of(&[
        Modifiers::NONE,
        Modifiers::NONE,
        Modifiers::NONE,
        Modifiers::COMMAND | Modifiers::CTRL,
        Modifiers::SHIFT,
    ]);
    let anywhere = pos2(
        dice.below(window.size.x as usize) as f32,
        dice.below(window.size.y as usize) as f32,
    );
    match dice.below(10) {
        0..=2 => {
            let command = dice.of(commands);
            log(&format!("command {command:?}"));
            queue_command(command);
            window.draw(vec![], Modifiers::NONE);
        }
        3..=6 if !window.targets.is_empty() => {
            let (at, name) = window.targets[dice.below(window.targets.len())].clone();
            log(&format!("click {name:?} at {at:?}"));
            window.click(at, PointerButton::Primary, Modifiers::NONE);
        }
        7 => {
            let button = dice.of(&[PointerButton::Primary, PointerButton::Secondary]);
            log(&format!("click {button:?} at {anywhere:?} with {held:?}"));
            window.click(anywhere, button, held);
        }
        8 => {
            let texts = [
                "1",
                "-5",
                "99999999999999999999",
                "\u{fc}\u{20ac}",
                "=A1*2",
                "2024-02-30",
                "(",
                "\"",
                " ",
                "1e400",
                "12:61",
                "\u{1F600}",
                "select * from data",
                "%",
                "a\tb\n1\t2",
            ];
            let text = dice.of(&texts);
            log(&format!("text {text:?}"));
            let event = if dice.below(3) == 0 {
                Event::Paste(text.into())
            } else {
                Event::Text(text.into())
            };
            window.draw(vec![event], Modifiers::NONE);
        }
        _ => {
            use Key::*;
            let key = dice.of(&[
                Escape, Enter, Tab, ArrowDown, ArrowUp, ArrowLeft, ArrowRight, Delete, Backspace,
                Home, End, PageDown, PageUp, Z, A, F2, F4, Space,
            ]);
            log(&format!("key {key:?} with {held:?}"));
            for pressed in [true, false] {
                let event = Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: held,
                };
                window.draw(vec![event], held);
            }
        }
    }
    window.draw(vec![], Modifiers::NONE);
}

#[test]
#[ignore = "started by the_sql_panel_opens_beside_many_tabs"]
fn sql_panel_sessions() {
    let rows: String = (0..2000).map(|i| format!("{i},n{i},{i}.5\n")).collect();
    let paths: Vec<PathBuf> = (0..6)
        .map(|i| {
            let name = format!("t{i}.csv");
            std::fs::write(&name, format!("id,name,v\n{rows}")).unwrap();
            std::fs::canonicalize(name).unwrap()
        })
        .collect();
    for session in 1..=sessions() {
        let mut window = Window::open(&paths, ThemeMode::Light);
        assert_eq!(window.app.tabs.len(), paths.len());
        queue_command(ShortcutAction::ToggleSqlPanel);
        let (mut frames, mut ran) = (0, false);
        // The copy starts a frame or two later, and is over when it is gone.
        while frames < 10
            || window.app.tabs[window.app.active_tab]
                .sql_other_tabs
                .is_some()
        {
            frames += 1;
            log(&format!("session {session}, frame {frames}"));
            window.draw(vec![], Modifiers::NONE);
            let tab = window.app.active_tab;
            // Every other session presses Run while the copy goes on.
            if session % 2 == 0 && !ran && window.app.tabs[tab].sql_other_tabs.is_some() {
                window
                    .app
                    .start_sql_job(tab, Some("SELECT count(*) FROM data".into()));
                ran = true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
