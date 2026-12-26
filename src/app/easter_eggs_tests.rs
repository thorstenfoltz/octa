use super::*;

#[test]
fn the_greeting_starts_on_first_use_and_then_expires() {
    // An unset deadline means "this session has not shown it yet": the
    // first call starts the clock and paints.
    let mut deadline = None;
    assert!(festive_intro_running(&mut deadline));
    assert!(deadline.is_some(), "the first call must arm the deadline");

    // Still inside the window a moment later: the same deadline is
    // reused, never pushed forward, or the greeting would never end.
    let armed = deadline;
    assert!(festive_intro_running(&mut deadline));
    assert_eq!(deadline, armed);

    // Past it, the caller returns before painting and before asking for
    // another frame, which is what lets the app go idle again.
    let mut spent = Some(Instant::now() - Duration::from_secs(1));
    assert!(!festive_intro_running(&mut spent));
}

#[test]
fn the_two_holidays_keep_separate_deadlines() {
    // A session running from Dec 26 into Dec 31 must still get the
    // fireworks: spending the Christmas clock cannot spend this one.
    let mut christmas = Some(Instant::now() - Duration::from_secs(1));
    let mut new_year = None;
    assert!(!festive_intro_running(&mut christmas));
    assert!(festive_intro_running(&mut new_year));
}

/// The parts of the window the octopus lives in, drawn in the app's order.
struct Window {
    app: OctaApp,
    ctx: egui::Context,
    time: f64,
}

impl Window {
    fn open(theme: ThemeMode, icon: IconVariant) -> Self {
        let mut app = OctaApp::new(vec![], Default::default(), icon);
        app.theme_mode = theme;
        // A machine without a file dialog (CI) starts with a message about it,
        // which asks for the frame that takes it away again.
        app.status_message = None;
        let ctx = egui::Context::default();
        let font = FontSettings {
            size: 13.0,
            body: app.settings.body_font,
            custom_path: None,
        };
        apply_theme(&ctx, theme, font);
        let mut window = Self {
            app,
            ctx,
            time: 0.0,
        };
        window.wait(0.5, 5);
        window
    }

    fn draw(&mut self, after: f64, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += after;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            app.update_easter_egg_inputs(&ctx);
            app.render_toolbar(ui);
            app.render_tab_bar(ui);
            app.render_command_search(&ctx);
            app.render_central_panel(ui);
            app.render_ink(&ctx);
        });
        out.textures_delta.clear(); // nobody uploads them, which egui checks
        out
    }

    /// Nothing happens for `seconds`, drawn in `frames` frames.
    fn wait(&mut self, seconds: f64, frames: usize) -> egui::FullOutput {
        for _ in 1..frames {
            self.draw(seconds / frames as f64, vec![]);
        }
        self.draw(seconds / frames as f64, vec![])
    }

    fn mouse(&mut self, pressed: bool) {
        // The middle of the welcome logo.
        let pos = egui::pos2(640.0, 400.0);
        let button = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.draw(0.05, vec![egui::Event::PointerMoved(pos), button]);
    }

    fn search(&mut self, word: &str) -> egui::FullOutput {
        let ctx = self.ctx.clone();
        self.app.open_command_search(&ctx);
        self.wait(0.2, 3);
        self.draw(0.05, vec![egui::Event::Text(word.into())]);
        self.draw(0.05, vec![])
    }

    fn enter(&mut self) {
        let key = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.draw(0.05, vec![key]);
    }

    fn tabs(&mut self, count: usize) {
        self.app.tabs.truncate(count);
        while self.app.tabs.len() < count {
            let mut tab = crate::app::state::TabState::new(Default::default());
            tab.view_mode = octa::data::ViewMode::Raw;
            tab.raw_content = Some("text".into());
            self.app.tabs.push(tab);
        }
        self.app.active_tab = 0;
        self.app.tabs[0].view_mode = octa::data::ViewMode::Raw;
        self.app.tabs[0].raw_content = Some("text".into());
    }
}

/// Every text drawn in the frame.
fn texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(shape: &egui::Shape, into: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => into.push(t.galley.text().to_string()),
            egui::Shape::Vec(all) => all.iter().for_each(|s| walk(s, into)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut all));
    all
}

fn snores(out: &egui::FullOutput) -> usize {
    texts(out).iter().filter(|t| *t == "z").count()
}

fn next_frame(out: &egui::FullOutput) -> Duration {
    out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

#[test]
fn a_held_logo_changes_colour_and_three_clicks_still_make_snow() {
    let mut window = Window::open(ThemeMode::Dark, IconVariant::Rose);
    for _ in 0..WELCOME_LOGO_CLICK_TARGET {
        window.mouse(true);
        window.mouse(false);
    }
    assert!(window.app.snowfall_until.is_some());
    assert_eq!(window.app.eggs.look, Look::default());

    window.mouse(true);
    window.wait(2.5, 5);
    window.mouse(false);
    window.wait(3.0, 5);
    assert_eq!(window.app.eggs.look, Look::default(), "let go too early");

    window.mouse(true);
    window.wait(3.2, 5);
    window.wait(1.0, 5);
    let between = window.app.eggs.look.skin.expect("it changes colour");
    window.wait(3.0, 5);
    window.mouse(false);
    let accent = |theme| ThemeColors::for_mode(theme).accent;
    let skin = |window: &Window| window.app.eggs.look.skin.unwrap()[0];
    assert_ne!(between[0], accent(ThemeMode::Dark));
    assert_eq!(skin(&window), accent(ThemeMode::Dark));
    assert!(next_frame(&window.wait(5.0, 5)) > Duration::from_secs(1));

    window.app.theme_mode = ThemeMode::Light;
    window.wait(0.2, 3);
    assert_eq!(skin(&window), accent(ThemeMode::Light));
}

#[test]
fn the_octopus_sleeps_until_somebody_moves_the_mouse() {
    let mut window = Window::open(ThemeMode::Light, IconVariant::Rose);
    window.draw(
        0.05,
        vec![egui::Event::PointerMoved(egui::pos2(9.0, 700.0))],
    );
    let out = window.wait(118.0, 8);
    assert!(!window.app.eggs.look.asleep && snores(&out) == 0);
    assert!(next_frame(&out) < Duration::from_secs(3), "it wakes itself");

    window.wait(3.0, 3);
    assert!(window.app.eggs.look.asleep);
    let mut most = 0;
    for _ in 0..8 {
        most = most.max(snores(&window.draw(0.8, vec![])));
    }
    assert_eq!(most, 3);

    let out = window.wait(40.0, 5);
    assert_eq!(snores(&out), 3);
    assert_eq!(next_frame(&out), Duration::MAX, "the machine can idle");

    window.draw(
        0.05,
        vec![egui::Event::PointerMoved(egui::pos2(9.0, 600.0))],
    );
    let out = window.draw(0.05, vec![]);
    assert!(!window.app.eggs.look.asleep && snores(&out) == 0);
}

#[test]
fn ink_runs_for_five_seconds_and_the_answer_is_one_line() {
    let mut window = Window::open(ThemeMode::Dark, IconVariant::Rose);
    window.search("Ink");
    assert!(window.app.eggs.ink.is_none(), "not before Enter");
    window.enter();
    assert!(window.app.command_search.is_none());
    window.wait(4.8, 10);
    assert!(window.app.eggs.ink.is_some());
    window.wait(0.4, 2);
    assert!(window.app.eggs.ink.is_none());

    let answer = "Correct. Now find the question.".to_string();
    assert!(texts(&window.search("42")).contains(&answer));
    window.app.command_search = None;
    assert!(!texts(&window.search("421")).contains(&answer));
}

#[test]
fn the_eighth_tab_brings_up_the_arms_for_two_seconds() {
    let mut window = Window::open(ThemeMode::Dark, IconVariant::Rose);
    window.tabs(7);
    window.wait(0.2, 2);
    assert!(window.app.eggs.arms.is_none());
    for _ in 0..2 {
        window.tabs(8);
        window.wait(1.8, 9);
        assert!(window.app.eggs.arms.is_some());
        window.wait(0.4, 2);
        assert!(window.app.eggs.arms.is_none());
        window.tabs(9);
        window.wait(0.2, 2);
        assert!(window.app.eggs.arms.is_none(), "a ninth tab has no arm");
        window.tabs(7);
        window.wait(0.2, 2);
    }
}

/// The drawing is changed as text, so a logo drawn otherwise would keep its
/// colours or its open eyes.
#[test]
fn every_logo_changes_colour_and_closes_its_eyes() {
    let options = resvg::usvg::Options::default();
    let rainbow = include_str!("../../assets/octa-random.svg");
    let skin = Some([Color32::from_rgb(1, 2, 3), Color32::from_rgb(4, 5, 6)]);
    for svg in IconVariant::ALL
        .iter()
        .map(|i| i.svg_source())
        .chain([rainbow])
    {
        assert_eq!(Look::default().dress(svg), svg);
        for skin in [None, skin] {
            let asleep = Look { skin, asleep: true }.dress(svg);
            assert!(!asleep.contains("<ellipse"), "an eye is open: {asleep}");
            resvg::usvg::Tree::from_str(&asleep, &options).unwrap();
        }
        let look = Look {
            skin,
            asleep: false,
        };
        let dressed = look.dress(svg);
        assert!(dressed.contains("#010203") && dressed.contains("#040506"));
        assert!(dressed.contains("<ellipse"));
    }
}
