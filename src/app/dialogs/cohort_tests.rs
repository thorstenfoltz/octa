use super::*;
use octa::data::{CellValue, ColumnInfo};

/// The dialog over three visits, and what it takes to draw and click it.
struct Dialog {
    app: OctaApp,
    ctx: egui::Context,
    /// The labels of the buttons in the last frame and where they are.
    buttons: Vec<(String, egui::Pos2)>,
}

impl Dialog {
    fn open() -> Self {
        let mut app = OctaApp::new(
            vec![],
            octa::ui::settings::AppSettings::default(),
            octa::ui::settings::IconVariant::Rose,
        );
        let table = &mut app.tabs[0].table;
        table.columns = [("who", "Utf8"), ("when", "Date32")]
            .map(|(n, d)| ColumnInfo {
                name: n.into(),
                data_type: d.into(),
            })
            .to_vec();
        table.rows = [
            ("a", "2024-01-05"),
            ("a", "2024-02-10"),
            ("b", "2024-01-20"),
        ]
        .map(|(w, d)| vec![CellValue::String(w.into()), CellValue::Date(d.into())])
        .to_vec();
        app.open_cohorts();
        app.cohort_dialog.as_mut().unwrap().who = Some(0);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut dialog = Self {
            app,
            ctx,
            buttons: Vec::new(),
        };
        dialog.draw(vec![]);
        dialog.draw(vec![]);
        dialog
    }

    fn draw(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = self
            .ctx
            .run_ui(input, |ui| render_cohort_dialog(&mut self.app, ui.ctx()));
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        self.buttons = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == egui::accesskit::Role::Button)
            .filter_map(|(_, node)| {
                let b = node.bounds()?;
                let middle = egui::pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
                Some((node.label()?.to_string(), middle))
            })
            .collect();
    }

    fn has(&self, key: &str) -> bool {
        self.buttons.iter().any(|(label, _)| *label == t(key))
    }

    fn click(&mut self, key: &str) {
        let at = self.buttons.iter().find(|(label, _)| *label == t(key));
        let pos = at
            .unwrap_or_else(|| panic!("no {key} in {:?}", self.buttons))
            .1;
        for pressed in [true, false] {
            self.draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        self.draw(vec![]);
    }

    /// Draw until the worker has made the table and the dialog is gone.
    fn wait(&mut self) {
        for _ in 0..1000 {
            if self.app.cohort_dialog.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.draw(vec![]);
        }
        panic!("the table was never made");
    }

    /// Put the question of a large table over these few cells.
    fn ask(&mut self) {
        let spec = CohortSpec {
            who: 0,
            when: 1,
            ..CohortSpec::default()
        };
        let cells = cohort::collect(&self.app.tabs[0].table, &spec).unwrap();
        let drill = self.app.drill_source(
            DrillSpec::Cohort {
                who: "who".into(),
                when: "when".into(),
                period: Period::Month,
                cohorts: Vec::new(),
            },
            None,
        );
        let st = self.app.cohort_dialog.as_mut().unwrap();
        st.ask = Some(((cells, drill, None), "Large".into()));
        self.draw(vec![]);
        self.draw(vec![]);
    }
}

#[test]
fn an_ordinary_table_is_made_without_a_question() {
    let mut dialog = Dialog::open();
    dialog.click("cohort.run");
    dialog.wait();
    assert_eq!(dialog.app.tabs.len(), 3, "the table and its heatmap");
    assert_eq!(dialog.app.tabs[1].table.col_count(), 4);
}

#[test]
fn a_large_table_is_made_only_on_make_it_anyway() {
    let mut dialog = Dialog::open();
    dialog.ask();
    assert!(!dialog.has("cohort.run"), "the question has the dialog");
    dialog.click("common.cancel");
    assert!(dialog.has("cohort.run"), "back at the choices");
    assert_eq!(dialog.app.tabs.len(), 1, "nothing was made");

    dialog.ask();
    dialog.click("cohort.make_anyway");
    dialog.wait();
    assert_eq!(dialog.app.tabs[1].table.row_count(), 1);
}

/// A heatmap past the chart's limit opened as a tab with an error in it.
#[test]
fn a_heatmap_no_chart_can_show_is_left_out_and_named() {
    let mut dialog = Dialog::open();
    dialog.app.settings.chart_max_categories = 1;
    dialog.click("cohort.run");
    dialog.wait();
    assert_eq!(dialog.app.tabs.len(), 2);
    let said = &dialog.app.status_message.as_ref().unwrap().0;
    let left_out = t("cohort.no_heatmap").replace("{n}", "1");
    assert!(said.contains(&left_out), "{said}");
}
