//! Closing waits for an upload. A cloud tab's edits live in its downloaded
//! copy until they reach the object, and that copy is of no use to anyone once
//! the tab is gone: a tab closed right after Save lost them when the upload
//! then failed. So `OctaApp::close_tab` and the end of a quit
//! (`next_exit_tab`) hold back while an upload runs, and go on by themselves
//! when it ends. One that failed leaves the tab unsaved and asks about it.

use std::time::Duration;

use eframe::egui;
use octa::i18n::t;
use octa::ui::control_row::control_row;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use crate::app::cloud_browser::Upload;
use crate::app::state::{OctaApp, TabState};

/// An upload younger than this closes its tab without a word: most are over
/// before a window could be read.
const QUIET: Duration = Duration::from_millis(500);

impl Upload {
    /// Is this a save of `tab`, which still belongs to the object?
    fn saves(&self, tab: &TabState) -> bool {
        self.own_save.is_some_and(|(id, _)| id == tab.id)
            && (tab.cloud_origin.as_ref())
                .is_some_and(|o| o.conn_id == self.object.0 && o.key == self.object.1)
    }
}

impl OctaApp {
    /// Is a save of tab `idx` still on its way to its cloud object?
    pub(crate) fn tab_uploading(&self, idx: usize) -> bool {
        (self.tabs.get(idx))
            .is_some_and(|tab| self.cloud_browser.uploads.iter().any(|u| u.saves(tab)))
    }

    /// `upload` ended: start the next one to its address and go on with
    /// whatever waited for this one, or ask about the tab whose changes did
    /// not arrive.
    pub(crate) fn upload_over(&mut self, upload: Upload, arrived: bool, ctx: &egui::Context) {
        self.cloud_browser.uploads.retain(|u| *u != upload);
        let queue = &mut self.cloud_browser.upload_queue;
        if let Some(i) = queue.iter().position(|j| j.upload.url == upload.url) {
            let next = queue.remove(i);
            self.run_upload(next);
        }
        // From the end, so closing one does not shift the next.
        for i in (0..self.tabs.len()).rev() {
            // A later save of the tab is on its way and carries everything this
            // one did, so that one decides.
            if !upload.saves(&self.tabs[i]) || self.tab_uploading(i) {
                continue;
            }
            let tab = &mut self.tabs[i];
            let close = std::mem::take(&mut tab.close_after_upload);
            let refresh = tab.refresh_after_upload.take();
            if !arrived {
                // Reading the object again would drop what did not get there.
                tab.keep_unsaved(upload.own_save.is_some_and(|(_, text)| text));
                let id = tab.id;
                if close {
                    self.close_queue.push(id);
                }
                if let Some(queue) = self.exit_queue.as_mut()
                    && !queue.contains(&id)
                {
                    queue.push(id);
                }
            } else if close {
                self.close_tab(i);
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                    self.tabs[self.active_tab].title_display(),
                ));
            } else if let Some(how) = refresh {
                self.refresh_tab_as(i, how, ctx);
            }
        }
        if self.exit_after_uploads {
            if !arrived && upload.own_save.is_none() {
                // A copy has no tab to ask about. Stay, so the status bar can
                // say that it is not there.
                self.dismiss_close_prompt();
            } else {
                self.next_exit_tab(ctx);
            }
        }
    }

    /// The uploads that closing waits for.
    fn awaited_uploads(&self) -> Vec<&Upload> {
        let waiting = |u: &Upload| {
            self.exit_after_uploads
                || (self.tabs.iter()).any(|t| t.close_after_upload && u.saves(t))
        };
        (self.cloud_browser.uploads.iter())
            .filter(|u| waiting(u))
            .collect()
    }

    /// The user would rather not wait.
    fn close_without_waiting(&mut self, ctx: &egui::Context) {
        if self.exit_after_uploads {
            self.finish_exit(ctx);
            return;
        }
        for i in (0..self.tabs.len()).rev() {
            if self.tabs[i].close_after_upload {
                self.remove_tab(i);
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
            self.tabs[self.active_tab].title_display(),
        ));
    }
}

pub(crate) fn render_upload_wait_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let awaited = app.awaited_uploads();
    let Some(oldest) = awaited.iter().map(|u| u.started).min() else {
        return;
    };
    if let Some(rest) = QUIET.checked_sub(oldest.elapsed()) {
        ctx.request_repaint_after(rest);
        return;
    }
    let mut names: Vec<String> = awaited
        .iter()
        .map(|u| {
            u.object
                .1
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    names.sort();
    names.dedup();

    let (mut now, mut stay) = (false, false);
    let dialog_id = egui::Id::new("octa_upload_wait_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let center = center_on_first_show(ctx, egui::vec2(460.0, 220.0));
    let window = egui::Window::new("octa_upload_wait")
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
        if dialog_header(
            ui,
            "upload_wait_header",
            egui::RichText::new(t("cloud.wait_title")),
            &mut size,
        ) {
            stay = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("upload_wait_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                control_row(ui, |ui| {
                    now = ui
                        .button(t("cloud.wait_close_now"))
                        .on_hover_text(t("cloud.wait_close_now_hint"))
                        .clicked();
                    stay |= ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("cloud.wait_stay_hint"))
                        .clicked();
                    ui.spinner();
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for name in &names {
                        ui.strong(name);
                    }
                    ui.label(t("cloud.wait_body"));
                });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    let closing = now || stay;
    ctx.data_mut(|d| d.insert_temp(size_key, if closing { DialogSize::Normal } else { size }));
    if now {
        app.close_without_waiting(ctx);
    } else if stay {
        app.dismiss_close_prompt();
    }
}

#[cfg(test)]
#[path = "upload_wait_tests.rs"]
mod tests;
