//! Drives a list drawn with [`super::RowControls`] through real pointer
//! events, for the Settings section tests. The arrows are found by their
//! painted triangles, the handles by their `::` text.

use eframe::egui;

pub(crate) struct Harness {
    ctx: egui::Context,
}

impl Harness {
    pub(crate) fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
        }
    }

    fn frame<S>(
        &self,
        state: &mut S,
        draw: fn(&mut S, &mut egui::Ui),
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| draw(state, ui));
        out.textures_delta.clear();
        out.shapes
    }

    fn settled<S>(
        &self,
        state: &mut S,
        draw: fn(&mut S, &mut egui::Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = self.frame(state, draw, Vec::new());
        }
        shapes
    }

    /// The centre of every painted arrow pointing `up` (or down), top first.
    pub(crate) fn arrows<S>(
        &self,
        state: &mut S,
        draw: fn(&mut S, &mut egui::Ui),
        up: bool,
    ) -> Vec<egui::Pos2> {
        let mut found: Vec<egui::Pos2> = self
            .settled(state, draw)
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Path(p) if p.closed && p.points.len() == 3 => {
                    let [tip, a, b] = [p.points[0], p.points[1], p.points[2]];
                    let points_up = tip.y < a.y;
                    (points_up == up)
                        .then(|| egui::pos2((tip.x + a.x + b.x) / 3.0, (tip.y + a.y + b.y) / 3.0))
                }
                _ => None,
            })
            .collect();
        found.sort_by(|a, b| a.y.total_cmp(&b.y));
        found
    }

    /// The centre of every `::` handle, top first.
    pub(crate) fn handles<S>(
        &self,
        state: &mut S,
        draw: fn(&mut S, &mut egui::Ui),
    ) -> Vec<egui::Pos2> {
        let mut found: Vec<egui::Pos2> = self
            .settled(state, draw)
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "::" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect();
        found.sort_by(|a, b| a.y.total_cmp(&b.y));
        found
    }

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    pub(crate) fn click<S>(&self, state: &mut S, draw: fn(&mut S, &mut egui::Ui), at: egui::Pos2) {
        self.frame(state, draw, vec![egui::Event::PointerMoved(at)]);
        self.frame(state, draw, vec![Self::press(at, true)]);
        self.frame(state, draw, vec![Self::press(at, false)]);
        self.frame(state, draw, Vec::new());
    }

    /// Press at `from`, move past egui's drag threshold, move to `to`, release.
    pub(crate) fn drag<S>(
        &self,
        state: &mut S,
        draw: fn(&mut S, &mut egui::Ui),
        from: egui::Pos2,
        to: egui::Pos2,
    ) {
        self.frame(state, draw, vec![egui::Event::PointerMoved(from)]);
        self.frame(state, draw, vec![Self::press(from, true)]);
        self.frame(
            state,
            draw,
            vec![egui::Event::PointerMoved(from + egui::vec2(0.0, 12.0))],
        );
        self.frame(state, draw, vec![egui::Event::PointerMoved(to)]);
        self.frame(state, draw, vec![egui::Event::PointerMoved(to)]);
        self.frame(state, draw, vec![Self::press(to, false)]);
        self.frame(state, draw, Vec::new());
    }
}
