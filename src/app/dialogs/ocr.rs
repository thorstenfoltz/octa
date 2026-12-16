//! Text recognition in the app: the question before a scanned PDF or a
//! picture opens without its models, the progress window while it is
//! recognised, and what happens when that job ends.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui::RichText;

use octa::data::DataTable;
use octa::formats::ocr::models::{self, Models, State};
use octa::formats::ocr::work::{self, Done};
use octa::formats::ocr::{self as ocr_lib};
use octa::i18n::t;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};
use octa::ui::status_bar::human_size;

use super::super::state::OctaApp;

/// The pending question about one file.
pub(crate) struct OcrPrompt {
    pub(crate) path: PathBuf,
    pub(crate) pages: usize,
    pub(crate) picture: bool,
    /// The models are there but cut short or do not load.
    pub(crate) damaged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OcrAnswer {
    Download,
    NotNow,
    /// The window's close button: the open is called off.
    Close,
}

impl OctaApp {
    /// For a PDF or a picture about to open. True when the open is taken
    /// over: the question is on screen, or recognition runs and opens the
    /// file when it is done.
    pub(crate) fn intercept_scanned(&mut self, path: &Path) -> bool {
        if self.ocr_declined.contains(path) {
            return false;
        }
        let Some(pages) = ocr_lib::needs(path) else {
            return false;
        };
        match models::state() {
            State::Ready => self.start_ocr(path, false),
            state => {
                self.pending_ocr_prompt = Some(OcrPrompt {
                    path: path.to_path_buf(),
                    pages,
                    picture: ocr_lib::is_picture(path),
                    damaged: state == State::Damaged,
                })
            }
        }
        true
    }

    fn start_ocr(&mut self, path: &Path, download: bool) {
        let Some(models) = Models::real() else {
            self.reference_errors.push(t("ocr.needs_models"));
            return;
        };
        if !self
            .ocr_work
            .start(models, download, Some(path.to_path_buf()))
        {
            self.status_message = Some((t("ocr.busy"), Instant::now()));
            return;
        }
        self.open_order.recognising = Some(self.begin_open(&path.to_string_lossy()));
    }

    pub(crate) fn answer_ocr_prompt(&mut self, answer: OcrAnswer) {
        let Some(prompt) = self.pending_ocr_prompt.take() else {
            return;
        };
        match answer {
            OcrAnswer::Download => self.start_ocr(&prompt.path, true),
            OcrAnswer::NotNow => {
                self.ocr_declined.insert(prompt.path.clone());
                self.open_where_it_waits(prompt.path);
            }
            OcrAnswer::Close => self.forget_open(Some(prompt.path)),
        }
    }

    /// Open `path` in the tab that waits for it, be it a cloud file's or
    /// one being refreshed, else in a new one.
    fn open_where_it_waits(&mut self, path: PathBuf) {
        let source = path.to_string_lossy();
        let refreshed = self
            .reload_target
            .as_ref()
            .is_some_and(|t| t.source == source);
        match self.waiting_tab(&path) {
            Some(i) => {
                self.active_tab = i;
                self.load_file(path);
            }
            None if refreshed => self.load_file(path),
            None => self.load_file_in_new_tab(path),
        }
    }

    /// `path` will not be read after all: forget the refresh it was for, and
    /// the cloud object its empty tab stood for.
    fn forget_open(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else { return };
        self.fail_reload(&path.to_string_lossy());
        if let Some(i) = self.waiting_tab(&path) {
            let tab = &mut self.tabs[i];
            (tab.cloud_origin, tab.cloud_file, tab.custom_tab_label) = (None, None, None);
        }
    }

    /// Once a frame: act on the jobs that ended.
    pub(crate) fn drive_ocr(&mut self) {
        for done in self.ocr_work.take_done() {
            match done {
                Done::Recognised(path) => {
                    // Working models: what was put off can be asked about again.
                    self.ocr_declined.clear();
                    let asked = self.open_order.recognising.take();
                    let open = asked.unwrap_or_else(|| self.begin_open(&path.to_string_lossy()));
                    self.place_open(open, |app| app.open_where_it_waits(path));
                }
                Done::Downloaded => self.ocr_declined.clear(),
                Done::Stopped(path) => {
                    self.forget_open(path);
                    self.status_message = Some((t("ocr.stopped"), Instant::now()));
                }
                Done::Damaged(path) => {
                    self.pending_ocr_prompt = Some(OcrPrompt {
                        pages: ocr_lib::needs(&path).unwrap_or(1),
                        picture: ocr_lib::is_picture(&path),
                        path,
                        damaged: true,
                    })
                }
                Done::DownloadFailed(path, e) => {
                    self.forget_open(path);
                    self.reference_errors.push(e);
                }
                // Not through the reader again: it would recognise on this
                // thread and fail the same way.
                Done::ReadFailed(path, e) => {
                    if let Some(i) = self.waiting_tab(&path) {
                        self.active_tab = i;
                    }
                    self.apply_loaded_table(path, DataTable::empty());
                    self.tabs[self.active_tab].parse_error_banner = Some(e);
                }
            }
        }
    }
}

pub(crate) fn render_ocr_dialogs(app: &mut OctaApp, ctx: &egui::Context) {
    render_progress(app, ctx);
    render_prompt(app, ctx);
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn render_prompt(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(prompt) = app.pending_ocr_prompt.as_ref() else {
        return;
    };
    let name = file_name(&prompt.path);
    let question = if prompt.damaged {
        t("ocr.prompt_damaged")
    } else if prompt.picture {
        t("ocr.prompt_picture").replace("{name}", &name)
    } else {
        t("ocr.prompt_pages")
            .replace("{pages}", &prompt.pages.to_string())
            .replace("{name}", &name)
    };
    let mut answer = None;
    let dialog_id = egui::Id::new("octa_ocr_prompt_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let center = center_on_first_show(ctx, egui::vec2(480.0, 300.0));
    let window = egui::Window::new("octa_ocr_prompt")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(480.0)
            .default_height(300.0)
            .min_width(360.0)
            .min_height(200.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "ocr_prompt_header",
            RichText::new(t("ocr.prompt_title")),
            &mut size,
        ) {
            answer = Some(OcrAnswer::Close);
        }
        if minimized {
            return;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(question);
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    t("ocr.prompt_download").replace("{size}", &human_size(models::total_bytes())),
                )
                .size(11.0),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(t("ocr.prompt_limits"))
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
            );
            ui.add_space(8.0);
            octa::ui::control_row::control_line(ui, |ui| {
                if ui
                    .button(t("ocr.download_and_recognise"))
                    .on_hover_text(t("ocr.download_and_recognise_hint"))
                    .clicked()
                {
                    answer = Some(OcrAnswer::Download);
                }
                if ui
                    .button(t("ocr.not_now"))
                    .on_hover_text(t("ocr.not_now_hint"))
                    .clicked()
                {
                    answer = Some(OcrAnswer::NotNow);
                }
            });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    let keep = if answer.is_some() {
        DialogSize::Normal
    } else {
        size
    };
    ctx.data_mut(|d| d.insert_temp(size_key, keep));
    if let Some(a) = answer {
        app.answer_ocr_prompt(a);
    }
}

/// Shown while a job works on a file; a download alone (from Settings) is
/// shown there instead.
fn render_progress(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(path) = app.ocr_work.file() else {
        return;
    };
    let step = app.ocr_work.step();
    let mut stop = false;
    let dialog_id = egui::Id::new("octa_ocr_progress_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let center = center_on_first_show(ctx, egui::vec2(420.0, 170.0));
    let window = egui::Window::new("octa_ocr_progress")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(420.0)
            .default_height(170.0)
            .min_width(320.0)
            .min_height(140.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "ocr_progress_header",
            RichText::new(t("ocr.progress_title")),
            &mut size,
        ) {
            stop = true;
        }
        if minimized {
            return;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(RichText::new(file_name(&path)).strong());
            ui.label(work::describe(&step));
            match work::fraction(&step) {
                Some(f) => ui.add(egui::ProgressBar::new(f).show_percentage()),
                None => ui.spinner(),
            };
            ui.add_space(6.0);
            octa::ui::control_row::control_line(ui, |ui| {
                if ui
                    .button(t("common.cancel"))
                    .on_hover_text(t("ocr.stop_hint"))
                    .clicked()
                {
                    stop = true;
                }
            });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| d.insert_temp(size_key, if stop { DialogSize::Normal } else { size }));
    if stop {
        app.ocr_work.stop();
    }
}

#[cfg(test)]
#[path = "ocr_tests.rs"]
mod tests;
