//! What the cloud and the database copy window share: the summary shown
//! before a large or overwriting copy starts, and stopping one: with Stop, by
//! closing its window, or by quitting Octa. No copy runs on unseen, and one
//! that has run for a while is stopped only after a second question.

use std::time::{Duration, Instant};

use eframe::egui;
use egui::RichText;

use crate::app::state::OctaApp;
use octa::cloud::ops::TransferPlan;
use octa::db::pushdown::row_estimate::RowCount;
use octa::i18n::t;
use octa::ui::settings::{
    AppSettings, DialogSize, center_on_first_show, dialog_header, remember_dialog_rect,
    size_dialog_window,
};
use octa::ui::status_bar::{format_number, human_size};

/// One line of a summary, and whether it is a warning.
pub(crate) type Line = (String, bool);

const GB: u64 = 1 << 30;

fn large(bytes: u64, settings: &AppSettings) -> bool {
    bytes > (settings.ask_copy_gb as u64).saturating_mul(GB) || settings.ask_copy_gb == 0
}

/// Whether a cloud copy or move waits for a yes.
pub(crate) fn asks_files(plan: &TransferPlan, settings: &AppSettings) -> bool {
    plan.replaced > 0 || plan.unchecked || large(plan.bytes, settings)
}

pub(crate) fn file_lines(plan: &TransferPlan) -> Vec<Line> {
    let count = |key: &str, n: usize| t(key).replace("{n}", &format_number(n));
    let mut lines = vec![(
        count("big_copy.files", plan.objects).replace("{size}", &human_size(plan.bytes)),
        false,
    )];
    if plan.skipped > 0 {
        lines.push((count("big_copy.skipped", plan.skipped), false));
    }
    lines.push(match plan.streamed {
        true => (t("big_copy.by_computer"), false),
        false => (t("big_copy.by_provider"), false),
    });
    if plan.replaced > 0 {
        lines.push((count("big_copy.replaced", plan.replaced), true));
    }
    if plan.unchecked {
        lines.push((t("big_copy.unchecked"), true));
    }
    lines
}

/// What a copy into a database table would do, looked up before it starts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TablePlan {
    pub(crate) size: SourceSize,
    /// The table Replace deletes, when it is there or could not be looked up.
    pub(crate) replaces: Option<String>,
    /// The source's server bills for reading.
    pub(crate) billed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SourceSize {
    /// `None` when the server keeps no figure; counting could cost money.
    Rows(Option<RowCount>),
    /// A cloud file, by its size.
    File(Option<u64>),
}

/// Whether a copy into a table waits for a yes.
pub(crate) fn asks_table(plan: &TablePlan, settings: &AppSettings) -> bool {
    plan.replaces.is_some()
        || match plan.size {
            SourceSize::Rows(Some(n)) => {
                n.rows > settings.ask_copy_rows || settings.ask_copy_rows == 0
            }
            SourceSize::File(Some(bytes)) => large(bytes, settings),
            SourceSize::Rows(None) | SourceSize::File(None) => true,
        }
}

pub(crate) fn table_lines(plan: &TablePlan) -> Vec<Line> {
    let mut lines = match plan.size {
        SourceSize::Rows(Some(n)) => {
            let key = match n.estimate {
                true => "big_copy.rows_about",
                false => "big_copy.rows",
            };
            vec![(t(key).replace("{n}", &format_number(n.rows)), false)]
        }
        SourceSize::Rows(None) => vec![(t("big_copy.rows_unknown"), true)],
        SourceSize::File(size) => size
            .map(|b| {
                let size = human_size(b);
                (t("big_copy.file_size").replace("{size}", &size), false)
            })
            .into_iter()
            .collect(),
    };
    if plan.billed {
        lines.push((t("pushdown.keys_cost_money"), true));
    }
    if let Some(name) = &plan.replaces {
        lines.push((t("big_copy.table_replaced").replace("{name}", name), true));
    }
    lines
}

/// The setting that decides for cloud files, by name and with its value.
pub(crate) fn files_limit(settings: &AppSettings) -> String {
    let n = format_number(settings.ask_copy_gb);
    format!("{}: {n}", t("settings.ask_copy_gb"))
}

/// The one that decides for this copy into a table.
pub(crate) fn table_limit(plan: &TablePlan, settings: &AppSettings) -> String {
    match plan.size {
        SourceSize::File(_) => files_limit(settings),
        SourceSize::Rows(_) => {
            let n = format_number(settings.ask_copy_rows);
            format!("{}: {n}", t("settings.ask_copy_rows"))
        }
    }
}

/// A summary, why it is there and the setting (`limit`) that decides.
pub(crate) fn draw_summary(ui: &mut egui::Ui, lines: &[Line], limit: &str) {
    for (text, warning) in lines {
        let text = RichText::new(text);
        ui.label(match warning {
            true => text.color(ui.visuals().warn_fg_color).strong(),
            false => text,
        });
    }
    ui.add_space(4.0);
    let why = t("big_copy.why").replace("{section}", &t("settings.sec_performance"));
    ui.label(RichText::new(why).weak().size(11.0));
    ui.label(RichText::new(limit).weak().size(11.0));
    ui.add_space(4.0);
}

/// `h:mm:ss` since `start`.
pub(crate) fn time_so_far(start: Instant) -> String {
    let s = start.elapsed().as_secs();
    let time = format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    t("big_copy.time").replace("{time}", &time)
}

/// The Stop button of a running copy.
pub(crate) fn stop_button(ui: &mut egui::Ui, stopping: bool, hint: &str) -> bool {
    let label = match stopping {
        true => t("big_copy.stopping"),
        false => t("dialog.dbx_stop"),
    };
    ui.add_enabled(!stopping, egui::Button::new(label))
        .on_hover_text(t(hint))
        .on_disabled_hover_text(t(hint))
        .clicked()
}

/// How long a quit waits for stopped copies. Most stop within a second. A
/// server that takes longer (one huge file the provider copies itself)
/// finishes or drops its request without Octa.
const EXIT_WAIT: Duration = Duration::from_secs(10);

/// Work that has run this long is not thrown away on one click.
const LONG: Duration = Duration::from_secs(60);

pub(crate) fn ran_long(started: Instant) -> bool {
    started.elapsed() >= LONG
}

/// What the "Stop the work?" question is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StopAsk {
    /// The cloud window, which `close` also puts away.
    Files { close: bool },
    /// The same for the database window.
    Rows { close: bool },
    /// Octa itself is closing.
    Quit,
}

impl OctaApp {
    /// When the long-running cloud and database work started, if any runs.
    pub(crate) fn long_copies(&self) -> (Option<Instant>, Option<Instant>) {
        let files = self.cloud_transfer_dialog.as_ref();
        let rows = self.db_copy_dialog.as_ref();
        (
            files.and_then(|st| st.job.as_ref()?.long_since()),
            rows.and_then(|st| st.job.as_ref()?.long_since()),
        )
    }

    /// Is any copy running or on its way to an end? Quitting has to end it.
    pub(crate) fn copies_run(&self) -> bool {
        (self.cloud_transfer_dialog.as_ref()).is_some_and(|st| st.job.is_some())
            || (self.db_copy_dialog.as_ref()).is_some_and(|st| st.job.is_some())
            || !self.closed_transfers.is_empty()
            || !self.closed_db_copies.is_empty()
    }

    fn answer_stop(&mut self, ask: StopAsk, ctx: &egui::Context) {
        match ask {
            StopAsk::Files { close } => {
                if let Some(st) = self.cloud_transfer_dialog.take() {
                    self.end_transfer(st, close);
                }
            }
            StopAsk::Rows { close } => {
                if let Some(st) = self.db_copy_dialog.take() {
                    self.end_db_copy(st, close);
                }
            }
            StopAsk::Quit => {
                self.stop_copies();
                self.next_exit_tab(ctx);
            }
        }
    }

    fn render_stop_question(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.stop_ask else {
            return;
        };
        let (files, rows) = self.long_copies();
        let (files, rows) = match ask {
            StopAsk::Files { .. } => (files, None),
            StopAsk::Rows { .. } => (None, rows),
            StopAsk::Quit => (files, rows),
        };
        // The oldest one says how much time is at stake.
        let Some(since) = files.into_iter().chain(rows).min() else {
            // It ended by itself; its window shows the outcome.
            self.stop_ask = None;
            if ask == StopAsk::Quit {
                self.dismiss_close_prompt();
            }
            return;
        };
        let (mut stop, mut keep) = (false, false);
        let dialog_id = egui::Id::new("octa_stop_copy_dialog");
        let size_key = dialog_id.with("octa_dlg_size");
        let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
        let minimized = size == DialogSize::Minimized;
        let center = center_on_first_show(ctx, egui::vec2(460.0, 220.0));
        let window = egui::Window::new("octa_stop_copy")
            .id(dialog_id)
            .title_bar(false)
            .collapsible(false);
        let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
            w.resizable(true)
                .default_width(460.0)
                .default_height(220.0)
                .min_width(340.0)
                .min_height(160.0)
                .default_pos(center)
        });
        let inner = window.show(ctx, |ui| {
            let title = RichText::new(t("big_copy.ask_title"));
            keep = dialog_header(ui, "stop_copy_header", title, &mut size);
            if minimized {
                return;
            }
            egui::Panel::bottom("stop_copy_footer")
                .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
                .show(ui, |ui| {
                    octa::ui::control_row::control_row(ui, |ui| {
                        let (label, hint) = match ask {
                            StopAsk::Quit => ("big_copy.stop_quit", "big_copy.stop_quit_hint"),
                            StopAsk::Files { .. } => {
                                ("dialog.dbx_stop", "big_copy.stop_files_hint")
                            }
                            StopAsk::Rows { .. } => ("dialog.dbx_stop", "big_copy.stop_rows_hint"),
                        };
                        keep |= ui
                            .button(t("big_copy.keep"))
                            .on_hover_text(t("big_copy.keep_hint"))
                            .clicked();
                        stop = ui.button(t(label)).on_hover_text(t(hint)).clicked();
                    });
                });
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.strong(time_so_far(since));
                        if files.is_some() {
                            ui.label(t("big_copy.ask_files"));
                        }
                        if rows.is_some() {
                            let warn = ui.visuals().warn_fg_color;
                            ui.colored_label(warn, t("big_copy.ask_rows"));
                        }
                    });
            });
        });
        if let Some(inner) = inner {
            remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
        }
        let done = stop || keep;
        ctx.data_mut(|d| d.insert_temp(size_key, if done { DialogSize::Normal } else { size }));
        ctx.request_repaint_after(Duration::from_millis(500));
        if done {
            self.stop_ask = None;
        }
        if stop {
            self.answer_stop(ask, ctx);
        } else if keep && ask == StopAsk::Quit {
            self.dismiss_close_prompt();
        }
    }

    /// Stop every running copy because Octa is closing. Whether one still
    /// has to come to its end.
    pub(crate) fn stop_copies(&mut self) -> bool {
        if let Some(st) = self.cloud_transfer_dialog.take() {
            self.cancel_transfer(st);
        }
        if let Some(st) = self.db_copy_dialog.take() {
            self.cancel_db_copy(st);
        }
        !self.closed_transfers.is_empty() || !self.closed_db_copies.is_empty()
    }

    /// Each frame: the question before a long copy is stopped, the outcome of
    /// cancelled ones, and the quit that waits for them.
    pub(crate) fn poll_cancelled_copies(&mut self, ctx: &egui::Context) {
        self.render_stop_question(ctx);
        self.poll_closed_transfers(ctx);
        self.poll_closed_db_copies();
        let Some(since) = self.exit_after_copies else {
            return;
        };
        if since.elapsed() > EXIT_WAIT {
            self.closed_transfers.clear();
            self.closed_db_copies.clear();
        }
        if self.closed_transfers.is_empty() && self.closed_db_copies.is_empty() {
            self.next_exit_tab(ctx);
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
#[path = "big_copy_tests.rs"]
pub(crate) mod tests;
