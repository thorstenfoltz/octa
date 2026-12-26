//! Hidden delights: Konami-code confetti, the secret Rainbow theme triggered
//! by clicking the toolbar logo seven times, the empty-file ASCII octopus
//! placeholder, and what the octopus itself is up to (`Eggs`). Each is intentionally small and self-contained so it can be
//! ripped out in seconds if it ever gets in the way.

use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Color32, Stroke};

use octa::ui::settings::IconVariant;
use octa::ui::theme::{FontSettings, ThemeColors, ThemeMode, apply_theme};

use super::state::OctaApp;

/// The Konami code. Egui's logical Key names diverge from the historical
/// "↑↑↓↓←->←->BA" - match by `Key`, not by character.
const KONAMI: &[egui::Key] = &[
    egui::Key::ArrowUp,
    egui::Key::ArrowUp,
    egui::Key::ArrowDown,
    egui::Key::ArrowDown,
    egui::Key::ArrowLeft,
    egui::Key::ArrowRight,
    egui::Key::ArrowLeft,
    egui::Key::ArrowRight,
    egui::Key::B,
    egui::Key::A,
];

/// How long the confetti overlay animates after a successful Konami input.
const CONFETTI_DURATION_S: f32 = 3.5;

/// Number of clicks on the toolbar logo required to enable the hidden
/// Rainbow theme.
pub(crate) const LOGO_CLICK_TARGET: u8 = 7;

/// Maximum gap between consecutive logo clicks for the streak to count.
pub(crate) const LOGO_CLICK_WINDOW: Duration = Duration::from_millis(1500);

/// Clicks on the *welcome-screen* logo required to start the snow easter egg.
/// Distinct from the toolbar logo's Rainbow trigger so the two animations
/// can coexist without stealing each other's input.
pub(crate) const WELCOME_LOGO_CLICK_TARGET: u8 = 3;

/// Maximum gap between consecutive welcome-logo clicks for the streak.
pub(crate) const WELCOME_LOGO_CLICK_WINDOW: Duration = Duration::from_millis(1500);

/// How long the snowfall overlay animates after the trigger. Long enough
/// for the snow drift at the bottom to visibly accumulate.
pub(crate) const SNOWFALL_DURATION_S: f32 = 7.0;

/// How long the passive holiday overlays play per session. They used to run
/// for the whole of Dec 24-26 / Dec 31 / Jan 1 with no way to stop them, and
/// each one asks for a repaint every frame it paints, so a window left open
/// on those days never let the machine idle. Thirty seconds of it at the
/// start of a session is the greeting; the rest of the day is work.
pub(crate) const FESTIVE_DURATION: Duration = Duration::from_secs(30);

impl OctaApp {
    /// Walk this frame's keyboard events and advance the Konami matcher.
    /// Triggers a confetti animation on full match. Safe to call every frame.
    pub(crate) fn update_easter_egg_inputs(&mut self, ctx: &egui::Context) {
        ctx.input(|i| {
            if !i.events.is_empty() {
                self.eggs.last_input = i.time;
            }
        });
        // Don't intercept arrow keys when a TextEdit is focused - the user is
        // navigating text, not entering a code.
        let text_focused = ctx
            .memory(|m| m.focused())
            .and_then(|id| egui::TextEdit::load_state(ctx, id).map(|_| ()))
            .is_some();
        if text_focused {
            self.konami_index = 0;
            return;
        }

        let mut matched = false;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = ev
                {
                    if KONAMI[self.konami_index as usize] == *key {
                        self.konami_index += 1;
                        if self.konami_index as usize == KONAMI.len() {
                            matched = true;
                            self.konami_index = 0;
                        }
                    } else if KONAMI[0] == *key {
                        self.konami_index = 1;
                    } else {
                        self.konami_index = 0;
                    }
                }
            }
        });
        if matched {
            self.confetti_until =
                Some(Instant::now() + Duration::from_millis((CONFETTI_DURATION_S * 1000.0) as u64));
            self.status_message = Some(("\u{1f389} Konami!".to_string(), Instant::now()));
        }
    }

    /// Paint the confetti overlay if currently active. No-op otherwise.
    pub(crate) fn render_confetti(&mut self, ctx: &egui::Context) {
        let Some(until) = self.confetti_until else {
            return;
        };
        if Instant::now() >= until {
            self.confetti_until = None;
            return;
        }
        ctx.request_repaint();
        let elapsed = CONFETTI_DURATION_S
            - until
                .saturating_duration_since(Instant::now())
                .as_secs_f32();
        let area = egui::Area::new(egui::Id::new("octa_confetti"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .interactable(false);
        area.show(ctx, |ui| {
            let screen = ctx.content_rect();
            let painter = ui.painter();
            paint_confetti(painter, screen, elapsed);
            paint_konami_banner(painter, screen, elapsed);
        });
    }

    /// Register a click on the toolbar logo. Returns whether this click just
    /// triggered the hidden Rainbow theme (the caller can decide whether to
    /// show a status message).
    pub(crate) fn register_logo_click(&mut self, ctx: &egui::Context) -> bool {
        let now = Instant::now();
        let in_window = self
            .logo_last_click
            .is_some_and(|t| now.saturating_duration_since(t) < LOGO_CLICK_WINDOW);
        self.logo_last_click = Some(now);
        if in_window {
            self.logo_click_count = self.logo_click_count.saturating_add(1);
        } else {
            self.logo_click_count = 1;
        }
        if self.logo_click_count >= LOGO_CLICK_TARGET && !self.rainbow_active {
            self.rainbow_active = true;
            self.theme_mode = ThemeMode::Rainbow;
            apply_theme(
                ctx,
                ThemeMode::Rainbow,
                FontSettings {
                    size: self.settings.font_size * self.zoom_percent as f32 / 100.0,
                    body: self.settings.body_font,
                    custom_path: Some(self.settings.custom_font_path.as_str()),
                },
            );
            // Invalidate the cached textures so `ensure_logo_textures` swaps
            // to the rainbow rosette (`assets/octa-random.svg`) on the next
            // frame. `resolved_icon` is left untouched so leaving Rainbow
            // restores the user's configured icon.
            self.logo_texture = None;
            self.welcome_logo_texture = None;
            self.logo_click_count = 0;
            self.status_message = Some((
                "\u{1f308} Rainbow mode unlocked".to_string(),
                Instant::now(),
            ));
            ctx.request_repaint();
            return true;
        }
        false
    }
}

/// Deterministic-but-cheap confetti animation: 80 particles falling from the
/// top of the screen, each with a fixed seed.
fn paint_confetti(painter: &egui::Painter, screen: egui::Rect, t: f32) {
    const N: usize = 80;
    let palette = [
        Color32::from_rgb(255, 87, 87),
        Color32::from_rgb(255, 191, 64),
        Color32::from_rgb(94, 232, 129),
        Color32::from_rgb(64, 156, 255),
        Color32::from_rgb(186, 104, 255),
        Color32::from_rgb(255, 109, 200),
    ];
    let life = CONFETTI_DURATION_S;
    let fade = ((life - t) / life).clamp(0.0, 1.0);
    for i in 0..N {
        let seed = (i as u32).wrapping_mul(2654435761) ^ 0xa3c1d2e4;
        let x_seed = ((seed >> 8) & 0xffff) as f32 / 65535.0;
        let phase = ((seed >> 3) & 0xff) as f32 / 255.0;
        let drift = (((seed >> 16) & 0xff) as f32 / 255.0 - 0.5) * 60.0;
        let speed = 240.0 + ((seed & 0xff) as f32);
        let y = -20.0 + speed * t + (t * 4.0 + phase * std::f32::consts::TAU).sin() * 8.0;
        let x = screen.left() + x_seed * screen.width() + drift * t;
        if y > screen.bottom() + 20.0 {
            continue;
        }
        let color = palette[i % palette.len()];
        let faded =
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (255.0 * fade) as u8);
        let size = 4.0 + ((seed >> 24) & 7) as f32;
        let rect = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(size, size * 0.6));
        painter.rect_filled(rect, egui::CornerRadius::same(1), faded);
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(1),
            Stroke::new(0.5_f32, faded),
            egui::StrokeKind::Outside,
        );
    }
}

/// Direction for [`paint_arrow`]. Up = points toward the top of the screen.
#[derive(Clone, Copy)]
enum ArrowDir {
    Up,
    Down,
    Left,
    Right,
}

/// Paint a small filled triangular arrow centered on `center`, pointing in
/// `dir`, with `size` controlling both width and height (≈ size × size).
fn paint_arrow(
    painter: &egui::Painter,
    center: egui::Pos2,
    dir: ArrowDir,
    size: f32,
    color: Color32,
) {
    let h = size * 0.5;
    let pts = match dir {
        ArrowDir::Up => vec![
            egui::pos2(center.x, center.y - h),
            egui::pos2(center.x - h, center.y + h),
            egui::pos2(center.x + h, center.y + h),
        ],
        ArrowDir::Down => vec![
            egui::pos2(center.x, center.y + h),
            egui::pos2(center.x - h, center.y - h),
            egui::pos2(center.x + h, center.y - h),
        ],
        ArrowDir::Left => vec![
            egui::pos2(center.x - h, center.y),
            egui::pos2(center.x + h, center.y - h),
            egui::pos2(center.x + h, center.y + h),
        ],
        ArrowDir::Right => vec![
            egui::pos2(center.x + h, center.y),
            egui::pos2(center.x - h, center.y - h),
            egui::pos2(center.x - h, center.y + h),
        ],
    };
    painter.add(egui::Shape::convex_polygon(
        pts,
        color,
        Stroke::new(1.0_f32, color),
    ));
}

/// Paint the "↑↑↓↓←->←->BA" banner inside the same overlay area as the confetti.
/// Uses vector triangles for the arrows so the glyphs always render, regardless
/// of the active font's coverage.
fn paint_konami_banner(painter: &egui::Painter, screen: egui::Rect, t: f32) {
    let life = CONFETTI_DURATION_S;
    let fade = ((life - t) / life).clamp(0.0, 1.0);
    let alpha = (255.0 * fade) as u8;
    let arrow_color = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
    let label_color = Color32::from_rgba_unmultiplied(255, 220, 120, alpha);
    let bg = Color32::from_rgba_unmultiplied(20, 20, 28, (alpha as f32 * 0.8) as u8);
    let border = Color32::from_rgba_unmultiplied(255, 220, 120, (alpha as f32 * 0.9) as u8);

    let arrow_size = 18.0;
    let gap = 6.0;
    let label_w = 56.0;
    let total_w = label_w + gap + 8.0 * (arrow_size + gap) + label_w;
    let banner_h = arrow_size + 24.0;
    let center_x = screen.center().x;
    let top_y = screen.top() + 32.0;
    let rect = egui::Rect::from_center_size(
        egui::pos2(center_x, top_y + banner_h * 0.5),
        egui::vec2(total_w + 24.0, banner_h),
    );
    painter.rect_filled(rect, egui::CornerRadius::same(6), bg);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(6),
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Outside,
    );

    let label_font = egui::FontId::proportional(16.0);
    let mut x = rect.left() + 12.0;
    let cy = rect.center().y;

    painter.text(
        egui::pos2(x, cy),
        egui::Align2::LEFT_CENTER,
        "KONAMI!",
        label_font.clone(),
        label_color,
    );
    x += label_w + gap;

    let dirs = [
        ArrowDir::Up,
        ArrowDir::Up,
        ArrowDir::Down,
        ArrowDir::Down,
        ArrowDir::Left,
        ArrowDir::Right,
        ArrowDir::Left,
        ArrowDir::Right,
    ];
    for d in dirs {
        paint_arrow(
            painter,
            egui::pos2(x + arrow_size * 0.5, cy),
            d,
            arrow_size,
            arrow_color,
        );
        x += arrow_size + gap;
    }
    painter.text(
        egui::pos2(x + 4.0, cy),
        egui::Align2::LEFT_CENTER,
        "B A",
        label_font,
        label_color,
    );
}

/// ASCII art shown on the central panel when an empty file is opened.
pub(crate) const EMPTY_FILE_ART: &str = r#"
        _---_
      /       \
     |  .   .  |
      \   ^   /
      /(. v .)\
     / / \_/ \ \
    | |  | |  | |
   /  /  | |  \  \
  /__/   |_|   \__\
"#;

/// Local date check: is today in the Dec 24-26 window? Used to enable the
/// passive Christmas overlay without any explicit trigger. Returns `false`
/// when the local clock can't be read (unlikely).
pub(crate) fn is_christmas_window() -> bool {
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    today.month() == 12 && (24..=26).contains(&today.day())
}

/// Local date check: is today New Year's Eve (Dec 31) or New Year's Day
/// (Jan 1)? Drives the passive fireworks overlay, mirroring the Christmas
/// window. Returns `false` if the local clock can't be read (unlikely).
pub(crate) fn is_new_year_window() -> bool {
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    (today.month() == 12 && today.day() == 31) || (today.month() == 1 && today.day() == 1)
}

/// Is the holiday greeting still playing this session?
///
/// The deadline starts on the first frame an overlay would actually paint,
/// not at launch: a slow start (a big file named on the command line) must
/// not eat the greeting, and an Octa left open across midnight into Dec 24
/// still gets its thirty seconds. Once the deadline passes the caller returns
/// before painting and before asking for the next frame, so the app goes back
/// to repainting only on demand. The last decorated frame is not left frozen
/// on screen: it had already requested the frame that this function ends, and
/// that frame redraws everything without the overlay.
///
/// Deliberately one deadline per holiday: they cannot overlap on the calendar,
/// but a session running from Dec 26 into Dec 31 would otherwise find the
/// clock already spent and skip the fireworks.
pub(crate) fn festive_intro_running(deadline: &mut Option<Instant>) -> bool {
    let until = *deadline.get_or_insert_with(|| Instant::now() + FESTIVE_DURATION);
    Instant::now() < until
}

impl OctaApp {
    /// Register a click on the welcome-screen logo. When three clicks land
    /// within `WELCOME_LOGO_CLICK_WINDOW`, kicks off a `SNOWFALL_DURATION_S`
    /// snowfall animation. No-op if a snowfall is already in flight (so the
    /// user can't pile clicks to extend it).
    pub(crate) fn register_welcome_logo_click(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let in_window = self
            .welcome_logo_last_click
            .is_some_and(|t| now.saturating_duration_since(t) < WELCOME_LOGO_CLICK_WINDOW);
        self.welcome_logo_last_click = Some(now);
        if in_window {
            self.welcome_logo_click_count = self.welcome_logo_click_count.saturating_add(1);
        } else {
            self.welcome_logo_click_count = 1;
        }
        if self.welcome_logo_click_count >= WELCOME_LOGO_CLICK_TARGET
            && self.snowfall_until.is_none()
        {
            self.welcome_logo_click_count = 0;
            self.snowfall_until =
                Some(Instant::now() + Duration::from_millis((SNOWFALL_DURATION_S * 1000.0) as u64));
            self.status_message = Some(("\u{2744} Let it snow!".to_string(), Instant::now()));
            ctx.request_repaint();
        }
    }

    /// Paint the snowfall overlay if currently active. No-op otherwise.
    /// Painted in the same `Foreground` Area pattern as the confetti so it
    /// floats on top of the table view without intercepting clicks.
    pub(crate) fn render_snowfall(&mut self, ctx: &egui::Context) {
        let Some(until) = self.snowfall_until else {
            return;
        };
        if Instant::now() >= until {
            self.snowfall_until = None;
            return;
        }
        ctx.request_repaint();
        let elapsed = SNOWFALL_DURATION_S
            - until
                .saturating_duration_since(Instant::now())
                .as_secs_f32();
        let is_dark = self.theme_mode.is_dark();
        let area = egui::Area::new(egui::Id::new("octa_snowfall"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .interactable(false);
        area.show(ctx, |ui| {
            let screen = ctx.content_rect();
            paint_snowfall(ui.painter(), screen, elapsed, is_dark);
        });
    }

    /// Paint the passive Christmas overlay if today is Dec 24-26.
    /// Renders large corner snowflakes plus a slow continuous low-density
    /// snowfall across the whole viewport - subtle, always on top, never
    /// blocks clicks. Independent of the click-triggered snowfall burst.
    pub(crate) fn render_christmas_overlay(&mut self, ctx: &egui::Context) {
        if !is_christmas_window() || !festive_intro_running(&mut self.christmas_until) {
            return;
        }
        let is_dark = self.theme_mode.is_dark();
        // Drive the drift from wall-clock so flakes keep moving across
        // frames regardless of when the user last interacted.
        let t = ctx.input(|i| i.time) as f32;
        let area = egui::Area::new(egui::Id::new("octa_christmas"))
            .order(egui::Order::Background)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .interactable(false);
        area.show(ctx, |ui| {
            let screen = ctx.content_rect();
            paint_christmas_decorations(ui.painter(), screen, is_dark, t);
        });
        // Animation only progresses if we keep asking for frames.
        ctx.request_repaint();
    }

    /// Paint the passive New Year fireworks overlay if today is Dec 31 or
    /// Jan 1. Several staggered shells rise and burst into fading radial
    /// sparks, driven by wall-clock time. Painted in a `Foreground` Area so
    /// the bursts float over the table without intercepting clicks.
    pub(crate) fn render_new_year_overlay(&mut self, ctx: &egui::Context) {
        if !is_new_year_window() || !festive_intro_running(&mut self.new_year_until) {
            return;
        }
        let is_dark = self.theme_mode.is_dark();
        let t = ctx.input(|i| i.time) as f32;
        let area = egui::Area::new(egui::Id::new("octa_new_year"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .interactable(false);
        area.show(ctx, |ui| {
            let screen = ctx.content_rect();
            paint_fireworks(ui.painter(), screen, is_dark, t);
        });
        ctx.request_repaint();
    }
}

/// Deterministic fireworks: a handful of shells, each on its own repeating
/// cycle, rise from the bottom edge and burst into a fading ring of radial
/// sparks that droop under gravity. Every shell and spark is seeded so the
/// show is reproducible across frames with no per-frame allocation. Driven by
/// wall-clock `t`.
fn paint_fireworks(painter: &egui::Painter, screen: egui::Rect, is_dark: bool, t: f32) {
    use std::f32::consts::TAU;

    const SHELLS: usize = 7; // concurrent shells
    const CYCLE: f32 = 3.4; // seconds for one launch+burst+rest cycle
    const RISE: f32 = 1.0; // seconds rising before the burst
    const BURST_LIFE: f32 = 1.9; // seconds the burst stays visible
    const PARTICLES: usize = 30; // sparks per burst
    const GRAVITY: f32 = 90.0; // downward droop (px over burst lifetime)

    // Bright festive palette; one base hue per shell.
    const PALETTE: [Color32; 6] = [
        Color32::from_rgb(255, 90, 90),   // red
        Color32::from_rgb(255, 200, 70),  // gold
        Color32::from_rgb(120, 200, 255), // sky
        Color32::from_rgb(170, 130, 255), // violet
        Color32::from_rgb(120, 255, 160), // green
        Color32::from_rgb(255, 130, 220), // pink
    ];
    // A faint white core reads better on light themes.
    let alpha_scale = if is_dark { 1.0 } else { 0.82 };

    for s in 0..SHELLS {
        let seed = (s as u32).wrapping_mul(2654435761) ^ 0xf1e2_0a7b;
        // Stagger each shell so they don't all fire together.
        let offset = (s as f32 / SHELLS as f32) * CYCLE + ((seed & 0xff) as f32 / 255.0) * 0.7;
        let local = (t + offset).rem_euclid(CYCLE);

        let x_seed = ((seed >> 8) & 0xffff) as f32 / 65535.0;
        let y_seed = ((seed >> 5) & 0xff) as f32 / 255.0;
        let burst_x = screen.left() + (0.1 + 0.8 * x_seed) * screen.width();
        let burst_y = screen.top() + (0.16 + 0.32 * y_seed) * screen.height();
        let base = PALETTE[(seed as usize >> 13) % PALETTE.len()];

        if local < RISE {
            // Rising rocket: a bright dot climbing from the bottom edge,
            // easing to a stop at the burst point, with a short fading trail.
            let p = local / RISE;
            let ease = 1.0 - (1.0 - p) * (1.0 - p); // ease-out
            let y = screen.bottom() + (burst_y - screen.bottom()) * ease;
            let a = (200.0 * alpha_scale) as u8;
            let head = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a);
            painter.line_segment(
                [egui::pos2(burst_x, y + 14.0), egui::pos2(burst_x, y)],
                Stroke::new(
                    1.6_f32,
                    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a / 3),
                ),
            );
            painter.circle_filled(egui::pos2(burst_x, y), 2.0, head);
        } else {
            let bt = local - RISE;
            if bt > BURST_LIFE {
                continue;
            }
            let prog = bt / BURST_LIFE;
            let fade = (1.0 - prog).clamp(0.0, 1.0);
            let ring = 14.0 + prog * 120.0; // sparks fly outward over time
            for pi in 0..PARTICLES {
                let pseed = (pi as u32).wrapping_mul(40503) ^ seed;
                let ang = (pi as f32 / PARTICLES as f32) * TAU
                    + ((pseed & 0xf) as f32 / 15.0 - 0.5) * 0.2;
                let jitter = 0.7 + ((pseed >> 4) & 0xff) as f32 / 255.0 * 0.6;
                let r = ring * jitter;
                let px = burst_x + ang.cos() * r;
                let py = burst_y + ang.sin() * r + GRAVITY * prog * prog;
                let a = (230.0 * fade * alpha_scale) as u8;
                if a == 0 {
                    continue;
                }
                let color = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a);
                painter.circle_filled(egui::pos2(px, py), 1.6 + fade * 1.4, color);
            }
            // A soft flash at the burst centre early on.
            if prog < 0.25 {
                let a = (180.0 * (1.0 - prog / 0.25) * alpha_scale) as u8;
                painter.circle_filled(
                    egui::pos2(burst_x, burst_y),
                    3.0,
                    Color32::from_rgba_unmultiplied(255, 255, 245, a),
                );
            }
        }
    }
}

/// Deterministic snowfall: a dense field of particles drifting from above
/// the viewport down, with a gentle horizontal sway, plus an accumulating
/// snow drift at the bottom edge that grows over the burst's lifetime.
/// Each particle has a fixed seed so the animation is reproducible without
/// per-frame allocation.
fn paint_snowfall(painter: &egui::Painter, screen: egui::Rect, t: f32, is_dark: bool) {
    const N: usize = 260;
    let life = SNOWFALL_DURATION_S;
    let fade = ((life - t) / life).clamp(0.0, 1.0);
    let alpha = (255.0 * fade) as u8;
    let flake_color = if is_dark {
        Color32::from_rgba_unmultiplied(245, 248, 255, alpha)
    } else {
        Color32::from_rgba_unmultiplied(110, 145, 200, alpha)
    };
    let flake_outline = if is_dark {
        None
    } else {
        Some(Stroke::new(
            0.8_f32,
            Color32::from_rgba_unmultiplied(60, 95, 150, (alpha as u16 * 180 / 255) as u8),
        ))
    };
    for i in 0..N {
        let seed = (i as u32).wrapping_mul(2654435761) ^ 0x5e1f_a771;
        let x_seed = ((seed >> 8) & 0xffff) as f32 / 65535.0;
        let phase = ((seed >> 3) & 0xff) as f32 / 255.0;
        let speed = 90.0 + ((seed & 0xff) as f32) * 0.6;
        let sway = (t * 2.0 + phase * std::f32::consts::TAU).sin() * 20.0;
        // Particles spawn at staggered start times so the sky isn't filled
        // instantly - looks like real snow gathering.
        let delay = phase * 0.8;
        let local_t = (t - delay).max(0.0);
        let y = -16.0 + speed * local_t;
        let x = screen.left() + x_seed * screen.width() + sway;
        if y > screen.bottom() + 16.0 {
            continue;
        }
        let radius = 1.6 + ((seed >> 24) & 7) as f32 * 0.35;
        let center = egui::pos2(x, y);
        painter.circle_filled(center, radius, flake_color);
        if let Some(stroke) = flake_outline {
            painter.circle_stroke(center, radius, stroke);
        }
    }
    // Drift goes last so it occludes flakes that have already passed below
    // the accumulating snow line.
    paint_snow_drift(painter, screen, t, is_dark, fade);
}

/// Paint a deterministic, irregular snow drift along the bottom edge of
/// the viewport. Height grows linearly with the burst's elapsed time so
/// the user sees the mound build up. 64 buckets across the screen give
/// natural unevenness without expensive smoothing.
fn paint_snow_drift(painter: &egui::Painter, screen: egui::Rect, t: f32, is_dark: bool, fade: f32) {
    const BUCKETS: usize = 64;
    const BASE_HEIGHT: f32 = 36.0;
    const MAX_HEIGHT: f32 = 56.0;

    let alpha_scale = fade;
    let scale_alpha = |a: u8| -> u8 { (a as f32 * alpha_scale) as u8 };

    let (fill, stroke_col, crust, sparkle) = if is_dark {
        (
            Color32::from_rgba_unmultiplied(235, 240, 250, scale_alpha(230)),
            Color32::from_rgba_unmultiplied(255, 255, 255, scale_alpha(200)),
            Color32::from_rgba_unmultiplied(240, 250, 255, scale_alpha(90)),
            Color32::from_rgba_unmultiplied(255, 255, 255, scale_alpha(230)),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(200, 220, 240, scale_alpha(230)),
            Color32::from_rgba_unmultiplied(100, 140, 190, scale_alpha(220)),
            Color32::from_rgba_unmultiplied(180, 210, 240, scale_alpha(140)),
            Color32::from_rgba_unmultiplied(245, 252, 255, scale_alpha(230)),
        )
    };

    let progress = (t / SNOWFALL_DURATION_S).clamp(0.0, 1.0);
    let bucket_w = screen.width() / BUCKETS as f32;

    // Precompute bucket heights so we can both fill the polygon and stroke
    // the top crust ribbon without doing the math twice.
    let mut top_pts: Vec<egui::Pos2> = Vec::with_capacity(BUCKETS + 1);
    for b in 0..=BUCKETS {
        let seed = (b as u32).wrapping_mul(2246822519) ^ 0xc0ff_ee42;
        let jitter = ((seed >> 8) & 0xff) as f32 / 255.0; // 0..1
        let h = (BASE_HEIGHT * progress * (0.55 + jitter * 0.9)).min(MAX_HEIGHT);
        let x = screen.left() + b as f32 * bucket_w;
        let y = screen.bottom() - h;
        top_pts.push(egui::pos2(x, y));
    }

    // Filled mound. Build the polygon manually (top edge + two bottom
    // corners). `Shape::convex_polygon` accepts non-strictly-convex shapes
    // for filling; the irregular top is fine.
    let mut poly_pts = top_pts.clone();
    poly_pts.push(egui::pos2(screen.right(), screen.bottom()));
    poly_pts.push(egui::pos2(screen.left(), screen.bottom()));
    painter.add(egui::Shape::convex_polygon(poly_pts, fill, Stroke::NONE));

    // Top crust ribbon: a thicker translucent stroke right on the curve,
    // selling the "icy crust on top of fresh snow" look.
    painter.add(egui::Shape::line(
        top_pts.clone(),
        Stroke::new(2.5_f32, crust),
    ));

    // Sharper outline for definition (especially important in light mode).
    painter.add(egui::Shape::line(
        top_pts.clone(),
        Stroke::new(1.0_f32, stroke_col),
    ));

    // Sparkle dots: a handful of bright pinpricks scattered on the drift
    // surface. Cheap, deterministic, and sells the ice effect.
    for (idx, p) in top_pts.iter().enumerate().step_by(7) {
        let seed = (idx as u32).wrapping_mul(0x9E37_79B1) ^ 0xfade_b00b;
        let offset = ((seed >> 4) & 0x1f) as f32 * 0.4; // 0..12 px
        let sparkle_r = 1.0 + ((seed >> 12) & 3) as f32 * 0.3;
        let center = egui::pos2(p.x, p.y + 3.0 + offset);
        if center.y < screen.bottom() {
            painter.circle_filled(center, sparkle_r, sparkle);
        }
    }
}

/// Decorations for the Christmas window: large corner snowflakes plus a
/// slow, low-density continuous snowfall drifting top-to-bottom. Painted
/// behind everything else so it never competes with content for attention.
fn paint_christmas_decorations(painter: &egui::Painter, screen: egui::Rect, is_dark: bool, t: f32) {
    // --- Corner snowflakes (the original passive decoration) ---
    let corner_color = if is_dark {
        Color32::from_rgba_unmultiplied(220, 230, 245, 70)
    } else {
        Color32::from_rgba_unmultiplied(140, 170, 210, 110)
    };
    let inset = 36.0;
    for p in [
        egui::pos2(screen.left() + inset, screen.top() + inset),
        egui::pos2(screen.right() - inset, screen.top() + inset),
        egui::pos2(screen.left() + inset, screen.bottom() - inset),
        egui::pos2(screen.right() - inset, screen.bottom() - inset),
    ] {
        paint_snowflake(painter, p, 18.0, corner_color);
    }

    // --- Continuous, low-density drifting snow ---
    //
    // Deterministic per-flake seed -> no per-frame allocation, and the
    // pattern is reproducible across runs. Density is intentionally low
    // (~40 flakes) so text on the welcome screen / table headers stays
    // perfectly readable. Each flake wraps from bottom back to top by
    // letting its y position depend on `(t * speed) mod (height + margin)`.
    const N: usize = 40;
    let flake_fill = if is_dark {
        Color32::from_rgba_unmultiplied(235, 240, 250, 70)
    } else {
        Color32::from_rgba_unmultiplied(120, 150, 200, 90)
    };
    let height = screen.height() + 32.0;
    for i in 0..N {
        let seed = (i as u32).wrapping_mul(2654435761) ^ 0xc1ee_ce11;
        let x_seed = ((seed >> 8) & 0xffff) as f32 / 65535.0;
        let phase = ((seed >> 3) & 0xff) as f32 / 255.0;
        // Range ~18-46 px/s - slow and snow-like, not a blizzard.
        let speed = 18.0 + ((seed & 0xff) as f32) * 0.11;
        let sway = (t * 0.6 + phase * std::f32::consts::TAU).sin() * 14.0;
        let raw_y = phase * height + t * speed;
        let y_off = (raw_y.rem_euclid(height)) - 16.0;
        let y = screen.top() + y_off;
        let x = screen.left() + x_seed * screen.width() + sway;
        let radius = 1.5 + ((seed >> 24) & 7) as f32 * 0.25;
        painter.circle_filled(egui::pos2(x, y), radius, flake_fill);
    }
}

/// Paint a six-armed snowflake glyph centered on `center`. Uses thin line
/// segments so it stays crisp at any size and never overlaps the underlying
/// content visibly.
fn paint_snowflake(painter: &egui::Painter, center: egui::Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    for arm in 0..6 {
        let angle = arm as f32 * std::f32::consts::TAU / 6.0;
        let (s, c) = angle.sin_cos();
        let tip = egui::pos2(center.x + c * radius, center.y + s * radius);
        painter.line_segment([center, tip], stroke);
        // Two small barbs near the tip for the classic snowflake silhouette.
        let barb_base = egui::pos2(center.x + c * radius * 0.6, center.y + s * radius * 0.6);
        let barb_angle1 = angle + std::f32::consts::FRAC_PI_4;
        let barb_angle2 = angle - std::f32::consts::FRAC_PI_4;
        let barb_len = radius * 0.35;
        painter.line_segment(
            [
                barb_base,
                egui::pos2(
                    barb_base.x + barb_angle1.cos() * barb_len,
                    barb_base.y + barb_angle1.sin() * barb_len,
                ),
            ],
            stroke,
        );
        painter.line_segment(
            [
                barb_base,
                egui::pos2(
                    barb_base.x + barb_angle2.cos() * barb_len,
                    barb_base.y + barb_angle2.sin() * barb_len,
                ),
            ],
            stroke,
        );
    }
}

/// Christmas-window overlay: paint a Santa hat sitting on the top-right
/// corner of the welcome-screen logo. Drawn in a foreground `Area` so it
/// floats above the centred image without intercepting clicks. Sized
/// proportionally to the logo so it scales naturally with window size and
/// the user's chosen logo dimensions.
pub(crate) fn paint_santa_hat_overlay(ctx: &egui::Context, logo_rect: egui::Rect) {
    let area = egui::Area::new(egui::Id::new("octa_santa_hat"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(0.0, 0.0))
        .interactable(false);
    area.show(ctx, |ui| {
        paint_santa_hat(ui.painter(), logo_rect);
    });
}

/// Draw a classic Santa hat - red triangular cone tilted slightly to the
/// right, white fluffy band at the base, white pompom dangling off the
/// tip - over the top-right portion of `logo_rect`. Drawn from primitives;
/// no SVG asset.
fn paint_santa_hat(painter: &egui::Painter, logo_rect: egui::Rect) {
    // Scale every dimension off the logo size so the hat looks proportional
    // whether the welcome icon is 128 px (small window) or 512 px (huge).
    let scale = logo_rect.width().min(logo_rect.height());
    // The hat sits at the top-right of the logo. Its base sweeps a slight
    // arc from roughly the logo's centre-top out past the right edge so it
    // reads as "perched on top" rather than "floating beside".
    let base_left = egui::pos2(
        logo_rect.left() + scale * 0.30,
        logo_rect.top() + scale * 0.12,
    );
    let base_right = egui::pos2(
        logo_rect.left() + scale * 0.92,
        logo_rect.top() + scale * 0.08,
    );
    // Tip: well above the logo and tilted to the right, suggesting weight
    // from the pompom pulling it sideways.
    let tip = egui::pos2(
        logo_rect.left() + scale * 1.05,
        logo_rect.top() - scale * 0.22,
    );

    // Colours: classic santa red + warm-white fluff. Slight desaturation
    // keeps it from clashing with the table view if the user opens a file
    // while the hat is on screen.
    let red = Color32::from_rgb(0xc1, 0x21, 0x2a);
    let red_shade = Color32::from_rgb(0x9c, 0x18, 0x1f);
    let white = Color32::from_rgb(0xf8, 0xfa, 0xfb);
    let white_shade = Color32::from_rgb(0xd8, 0xde, 0xe5);

    // --- Cone (red triangle) ---
    painter.add(egui::Shape::convex_polygon(
        vec![base_left, base_right, tip],
        red,
        Stroke::new(1.2_f32, red_shade),
    ));

    // --- Pompom (white circle at the tip) ---
    let pompom_r = scale * 0.075;
    painter.circle_filled(tip, pompom_r, white);
    painter.circle_stroke(tip, pompom_r, Stroke::new(1.0_f32, white_shade));

    // --- Fluffy white band along the base ---
    //
    // A series of overlapping circles along the base line gives the bumpy
    // "fluff" silhouette without needing curve primitives. The circles
    // straddle the base so the band overlaps both into the cone (hiding
    // the seam) and below it (sitting on the logo's hair-line).
    let band_count = 7;
    let band_r = scale * 0.055;
    for i in 0..band_count {
        let t = i as f32 / (band_count - 1) as f32;
        let cx = base_left.x + (base_right.x - base_left.x) * t;
        let cy = base_left.y + (base_right.y - base_left.y) * t;
        let c = egui::pos2(cx, cy);
        painter.circle_filled(c, band_r, white);
        painter.circle_stroke(c, band_r, Stroke::new(0.8_f32, white_shade));
    }
}

/// How long the ink runs down the window.
const INK_S: f32 = 5.0;
/// How long the welcome logo is held before it changes colour.
const CAMOUFLAGE_HOLD_S: f64 = 3.0;
const CAMOUFLAGE_S: f32 = 2.4;
/// How long nobody touches the welcome screen before the octopus falls asleep.
const ASLEEP_AFTER_S: f64 = 120.0;
/// One more `z` this often. The letters stand still after `SNORE_S`, so a
/// window left open does not keep the machine awake.
const SNORE_STEP_S: f64 = 0.8;
const SNORE_S: f64 = 30.0;
/// The arms hold this many tabs, one each, for this long.
const ARMS: usize = 8;
const ARMS_S: f32 = 2.0;

/// What the octopus is up to. Every time is egui's own clock (`InputState::time`).
#[derive(Default)]
pub(crate) struct Eggs {
    /// The last mouse move, key press or the like.
    last_input: f64,
    /// When the ink was squirted.
    pub(crate) ink: Option<f64>,
    /// When the welcome logo began to change colour. It keeps the theme's
    /// colours after that, until Octa closes.
    camouflage: Option<f64>,
    /// When the arms came up, and how many tabs there were a frame ago.
    arms: Option<f64>,
    tabs: usize,
    /// How the welcome logo is drawn right now.
    pub(crate) look: Look,
}

/// Every logo is the same drawing in two colours, so a change of colour or of
/// the eyes is a change of the SVG's text.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(crate) struct Look {
    skin: Option<[Color32; 2]>,
    asleep: bool,
}

impl Look {
    pub(crate) fn dress(self, svg: &str) -> String {
        let mut out = svg.to_string();
        if let Some([main, light]) = self.skin {
            let plain = IconVariant::Rose.svg_source();
            out = plain.to_string();
            if let Some([old_main, old_light]) = logo_colours(plain) {
                out = out
                    .replace(&hex(old_main), &hex(main))
                    .replace(&hex(old_light), &hex(light));
            }
        }
        if self.asleep
            && let Some(eyes) = out.find("<!-- Eyes -->")
            && let Some(len) = out[eyes..].find("<!-- Tentacles")
        {
            let dark = logo_colours(&out).is_some_and(|c| c[0].intensity() < 0.15);
            let line = if dark { "#ffffff" } else { "#1e1b4b" };
            let lids = format!(
                r##"<path d="M20,20 Q25,26 30,20 M34,20 Q39,26 44,20" fill="none" stroke="{line}" stroke-width="1.8" stroke-linecap="round"/>"##
            );
            out.replace_range(eyes..eyes + len, &lids);
        }
        out
    }
}

/// The head's colour and the lighter one, the first two fills of the drawing.
/// `None` for the rainbow logo.
fn logo_colours(svg: &str) -> Option<[Color32; 2]> {
    let mut fills = svg
        .split("fill=\"")
        .skip(1)
        .map(|rest| Color32::from_hex(rest.split('"').next().unwrap_or_default()).ok());
    Some([fills.next()??, fills.next()??])
}

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// The lighter partner of a colour, as every logo has one.
fn lighter(c: Color32) -> Color32 {
    c.lerp_to_gamma(Color32::WHITE, 0.35)
}

/// The octopus's colour `t` seconds into the change: from its own through a
/// few others to the theme's.
fn camouflage_at(own: Color32, theme: Color32, t: f32) -> [Color32; 2] {
    let stops = [
        own,
        Color32::from_rgb(0x0d, 0x94, 0x88),
        Color32::from_rgb(0xea, 0x58, 0x0c),
        Color32::from_rgb(0x7c, 0x3a, 0xed),
        Color32::from_rgb(0x65, 0xa3, 0x0d),
        theme,
    ];
    let last = stops.len() - 1;
    let at = (t / CAMOUFLAGE_S).clamp(0.0, 1.0) * last as f32;
    let i = (at as usize).min(last - 1);
    let main = stops[i].lerp_to_gamma(stops[i + 1], at - i as f32);
    [main, lighter(main)]
}

/// Between midnight and 5 in the morning.
pub(crate) fn is_night() -> bool {
    use chrono::Timelike;
    chrono::Local::now().hour() < 5
}

fn overlay(ctx: &egui::Context, name: &str) -> egui::Painter {
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new(name),
    ))
}

impl OctaApp {
    /// Redraw the welcome logo when its colours or its eyes changed.
    pub(crate) fn update_octopus_look(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let theme = ThemeColors::for_mode(self.theme_mode).accent;
        let look = Look {
            skin: self.eggs.camouflage.map(|start| {
                let t = (now - start) as f32;
                if t < CAMOUFLAGE_S {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
                let own = logo_colours(self.resolved_icon.svg_source());
                camouflage_at(own.map_or(theme, |c| c[0]), theme, t)
            }),
            asleep: now - self.eggs.last_input >= ASLEEP_AFTER_S,
        };
        if look != self.eggs.look {
            self.eggs.look = look;
            self.welcome_logo_texture = None;
        }
    }

    /// What the welcome logo does by itself: change colour when held, fall
    /// asleep when left alone, wear a nightcap.
    pub(crate) fn welcome_octopus(
        &mut self,
        ui: &egui::Ui,
        logo: egui::Rect,
        held: bool,
        nightcap: bool,
    ) {
        let ctx = ui.ctx();
        let (now, pressed) = ctx.input(|i| (i.time, i.pointer.press_start_time()));
        if held && let Some(pressed) = pressed {
            let left = CAMOUFLAGE_HOLD_S - (now - pressed);
            if left > 0.0 {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            } else if self.eggs.camouflage.is_none_or(|start| start < pressed) {
                self.eggs.camouflage = Some(now);
                ctx.request_repaint();
            }
        }
        if nightcap {
            paint_nightcap(ui.painter(), logo);
        }
        let asleep = now - self.eggs.last_input - ASLEEP_AFTER_S;
        if asleep < 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(-asleep));
            return;
        }
        let letters = if asleep < SNORE_S {
            ctx.request_repaint_after(Duration::from_secs_f64(SNORE_STEP_S));
            (asleep / SNORE_STEP_S) as usize % 4
        } else {
            3
        };
        let colour = ThemeColors::for_mode(self.theme_mode).text_secondary;
        for (x, y, size) in [(62.0, 1.0, 7.0), (68.0, -5.0, 9.0), (75.0, -12.0, 11.0)]
            .into_iter()
            .take(letters)
        {
            ui.painter().text(
                on_logo(logo, x, y),
                egui::Align2::CENTER_CENTER,
                "z",
                egui::FontId::proportional(size * logo.width() / 64.0),
                colour,
            );
        }
    }

    /// Paint the ink while it runs. It takes no clicks, like every overlay here.
    pub(crate) fn render_ink(&mut self, ctx: &egui::Context) {
        let Some(start) = self.eggs.ink else {
            return;
        };
        let t = (ctx.input(|i| i.time) - start) as f32;
        if t >= INK_S {
            self.eggs.ink = None;
            return;
        }
        ctx.request_repaint();
        let mut painter = overlay(ctx, "octa_ink");
        painter.set_opacity(((INK_S - t) / 0.4).min(1.0));
        paint_ink(&painter, ctx.content_rect(), t, self.theme_mode.is_dark());
    }

    /// The eighth tab brings up eight arms, one for each. `rects` are the tabs'.
    pub(crate) fn hold_tabs(&mut self, ctx: &egui::Context, rects: &[egui::Rect]) {
        let now = ctx.input(|i| i.time);
        if self.eggs.tabs < ARMS && rects.len() >= ARMS {
            self.eggs.arms = Some(now);
        }
        self.eggs.tabs = rects.len();
        let Some(start) = self.eggs.arms else {
            return;
        };
        let t = (now - start) as f32;
        if t >= ARMS_S {
            self.eggs.arms = None;
            return;
        }
        ctx.request_repaint();
        let skin = logo_colours(self.resolved_icon.svg_source())
            .or_else(|| logo_colours(IconVariant::Rose.svg_source()))
            .unwrap_or([Color32::LIGHT_RED; 2]);
        let painter = overlay(ctx, "octa_arms");
        for (i, tab) in rects.iter().take(ARMS).enumerate() {
            paint_arm(&painter, ctx.content_rect(), *tab, i, t, skin[i % 2]);
        }
    }
}

/// A place in the logo's drawing, which is 64 by 64.
fn on_logo(logo: egui::Rect, x: f32, y: f32) -> egui::Pos2 {
    logo.min + egui::vec2(x, y) / 64.0 * logo.size()
}

/// A blue cap hanging over to the right, with a white band and bobble.
fn paint_nightcap(painter: &egui::Painter, logo: egui::Rect) {
    let unit = logo.width() / 64.0;
    let cloth = Color32::from_rgb(0x3f, 0x5a, 0xa8);
    let fold = Color32::from_rgb(0x32, 0x48, 0x8a);
    let white = Color32::from_rgb(0xf8, 0xfa, 0xfb);
    let shape = |points: &[(f32, f32)], colour| {
        let points = points.iter().map(|&(x, y)| on_logo(logo, x, y)).collect();
        painter.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
    };
    shape(
        &[(38.0, -8.0), (51.0, -4.0), (57.0, 8.0), (44.0, 3.0)],
        fold,
    );
    shape(
        &[
            (17.0, 12.5),
            (20.0, 4.0),
            (29.0, -5.0),
            (40.0, -8.0),
            (46.0, -2.0),
            (44.0, 8.0),
        ],
        cloth,
    );
    for (x, y) in [(26.0, 4.0), (34.0, -2.0), (37.0, 5.0), (42.0, 0.0)] {
        painter.circle_filled(on_logo(logo, x, y), 1.1 * unit, white);
    }
    // The grey edge first, or white fur is gone on a white theme.
    let edge = Color32::from_rgb(0xc4, 0xcc, 0xd6);
    for (colour, wider) in [(edge, 0.35), (white, 0.0)] {
        for i in 0..=9 {
            let t = i as f32 / 9.0;
            let at = on_logo(logo, 17.0 + 27.0 * t, 12.5 - 4.5 * t);
            painter.circle_filled(at, (2.3 + wider) * unit, colour);
        }
        painter.circle_filled(on_logo(logo, 57.0, 9.0), (3.2 + wider) * unit, colour);
    }
}

/// Blots spreading from the toolbar's logo across the window, each with a
/// drop running down from it.
fn paint_ink(painter: &egui::Painter, screen: egui::Rect, t: f32, is_dark: bool) {
    // Black ink would not show on a dark theme.
    let colour = if is_dark {
        Color32::from_rgb(0x5b, 0x48, 0xa8)
    } else {
        Color32::from_rgb(0x1a, 0x16, 0x38)
    };
    let side = screen.width().min(screen.height());
    // It dries up at the end. Fading it out showed every circle it is made of.
    let wet = ((INK_S - t) / 1.6).min(1.0);
    for i in 0..70u32 {
        // Four numbers from 0 to 1 that are the same in every frame.
        let mut seed = i.wrapping_mul(2654435761) ^ 0x0c70_9055;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed & 0xffff) as f32 / 65535.0
        };
        let (x, y, size, turn) = (next(), next(), next(), next());
        let at = screen.min + egui::vec2(x, y) * screen.size();
        let age = t - 0.7 * (x + y) / 2.0;
        if age <= 0.0 {
            continue;
        }
        let radius = side * (0.025 + 0.06 * size) * (age / 0.18).min(1.0) * wet;
        painter.circle_filled(at, radius, colour);
        for k in 0..7 {
            let angle = (k as f32 / 7.0 + turn) * std::f32::consts::TAU;
            let (reach, dot) = [(1.05, 0.38), (1.35, 0.16), (0.95, 0.5)][(k + i as usize) % 3];
            let splash = at + egui::Vec2::angled(angle) * radius * reach;
            painter.circle_filled(splash, radius * dot, colour);
        }
        let run = side * (0.05 + 0.13 * turn) * (age - 0.2).max(0.0).powf(1.2);
        let width = radius * 0.22;
        let end = at + egui::vec2(radius * (size - 0.5), run + radius * 0.8);
        painter.line_segment(
            [egui::pos2(end.x, at.y), end],
            Stroke::new(width * 2.0, colour),
        );
        painter.circle_filled(end, width * 1.35, colour);
    }
}

/// One arm from the bottom of the window up to `tab`, its tip curled over the
/// tab's lower edge. Circles close together, thinner towards the tip.
fn paint_arm(
    painter: &egui::Painter,
    screen: egui::Rect,
    tab: egui::Rect,
    arm: usize,
    t: f32,
    colour: Color32,
) {
    // Up in 0.5 seconds, down again in the last 0.4.
    let up = (t / 0.5).min((ARMS_S - t) / 0.4).clamp(0.0, 1.0);
    let up = up * (2.0 - up);
    let side = arm as f32 - (ARMS as f32 - 1.0) / 2.0;
    let from = egui::pos2(screen.center().x + side * 34.0, screen.bottom() + 20.0);
    let hold = egui::pos2(
        tab.center().x.clamp(screen.left(), screen.right()),
        tab.bottom(),
    );
    let height = from.y - hold.y;
    let sway = (t * 5.0 + arm as f32).sin() * 10.0;
    let bend = [
        egui::pos2(from.x + side * 30.0 + sway, from.y - height * 0.45),
        egui::pos2(hold.x - sway, hold.y + height * 0.4),
    ];
    let curve = egui::epaint::CubicBezierShape::from_points_stroke(
        [from, bend[0], bend[1], hold],
        false,
        Color32::TRANSPARENT,
        Stroke::NONE,
    );
    let steps = (height / 4.0).max(1.0) as usize;
    let shown = (steps as f32 * up) as usize;
    let radius = |k: usize| 16.0 - 10.5 * k as f32 / steps as f32;
    for k in 0..=shown {
        painter.circle_filled(curve.sample(k as f32 / steps as f32), radius(k), colour);
    }
    let sucker = colour.lerp_to_gamma(Color32::WHITE, 0.45);
    for k in (0..=shown).step_by(6) {
        painter.circle_filled(
            curve.sample(k as f32 / steps as f32) + egui::vec2(radius(k) * 0.4, 0.0),
            radius(k) * 0.28,
            sucker,
        );
    }
    if up >= 1.0 {
        let middle = hold - egui::vec2(0.0, 9.0);
        for k in 0..=24 {
            let angle = std::f32::consts::FRAC_PI_2 - k as f32 / 24.0 * 4.6;
            let at = middle + egui::Vec2::angled(angle) * 9.0;
            painter.circle_filled(at, 5.0 - k as f32 * 0.1, colour);
        }
    }
}

#[cfg(test)]
#[path = "easter_eggs_tests.rs"]
mod tests;
