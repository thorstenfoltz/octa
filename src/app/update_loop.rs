//! Implements `eframe::App::update`. This is the top-level frame orchestrator:
//! it calls the individual render/handle methods in the same order the old
//! monolithic `update()` used.

use eframe::egui;

use super::state::{OctaApp, UpdateState};
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

impl eframe::App for OctaApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // `cfg!` rather than `#[cfg]`: the branch stays type-checked on the
        // Linux CI even though only Windows runs it.
        if cfg!(windows) && std::mem::take(&mut self.taskbar_icon_pending) {
            let icon = super::init::render_icon(self.resolved_icon.svg_source());
            octa::platform::set_taskbar_icon(&*frame, &icon.rgba, icon.width, icon.height);
        }
        // Load CLI-provided files on first frame. Multiple paths are queued so
        // the standard drain logic creates one tab per file. Pinned tabs from
        // a previous session enqueue alongside (de-duplicated against the
        // CLI args), and missing pinned paths are pruned from settings so
        // the list doesn't keep failing.
        if !self.initial_files.is_empty() || !self.startup_pin_load_done {
            let files = std::mem::take(&mut self.initial_files);
            let already: std::collections::HashSet<std::path::PathBuf> =
                files.iter().cloned().collect();
            let mut to_enqueue = files;
            let mut pruned = false;
            let mut surviving = Vec::with_capacity(self.settings.pinned_tabs.len());
            for path_str in std::mem::take(&mut self.settings.pinned_tabs) {
                let path = std::path::PathBuf::from(&path_str);
                if path.exists() {
                    if !already.contains(&path) {
                        to_enqueue.push(path);
                    }
                    surviving.push(path_str);
                } else if std::fs::read_dir(
                    // A bare file name has an empty parent, which means the
                    // working directory.
                    path.parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(std::path::Path::new(".")),
                )
                .is_ok()
                {
                    // The folder is there and readable, so the file really is
                    // gone.
                    pruned = true;
                } else {
                    // The folder is not reachable: an unmounted NAS, a volume
                    // still locked at login, a slow autofs mount. "Missing" is
                    // not the same as "deleted", and this prune is persisted
                    // on frame one with no undo.
                    surviving.push(path_str);
                }
            }
            self.settings.pinned_tabs = surviving;
            if pruned {
                self.settings.save();
            }
            // Last session's tabs join the queue after the command line and
            // the pinned ones; the same path is opened once.
            for path in self.restore_session(&ctx) {
                if !to_enqueue.contains(&path) {
                    to_enqueue.push(path);
                }
            }
            if !to_enqueue.is_empty() {
                self.enqueue_open_files(to_enqueue);
            }
            self.startup_pin_load_done = true;
        }

        // Re-sync `tab.pinned` against `settings.pinned_tabs`. Cheap and
        // idempotent; runs once per frame so freshly-loaded pinned files
        // pick up their flag without a dedicated callback.
        for tab in &mut self.tabs {
            let want_pinned = tab
                .table
                .source_path
                .as_ref()
                .map(|p| self.settings.pinned_tabs.iter().any(|q| q == p))
                .unwrap_or(false);
            if tab.pinned != want_pinned {
                tab.pinned = want_pinned;
            }
        }

        // One background request per launch, opt-out in Settings. Kicked off
        // from the first frame rather than `OctaApp::new` because it needs an
        // `egui::Context` to wake the UI when the answer arrives. A Store
        // (MSIX) copy runs it too: the Store installs updates on its own
        // schedule, days late at times, so the user wants to hear of a
        // release and go fetch it (user's call 2026-10-30).
        if !self.startup_update_started && self.settings.check_updates_on_start {
            self.startup_update_started = true;
            self.check_for_updates(&ctx);
        }
        self.drain_startup_update_check();
        // Reference data due a refresh: started once per launch, only for
        // the downloads switched on in Settings > Online data.
        if !self.reference_started {
            self.reference_started = true;
            self.reference_jobs.set_repaint(ctx.clone());
            self.settings_dialog.reference_jobs = Some(self.reference_jobs.clone());
            self.reference_jobs.start_due(&self.settings.reference);
        }
        self.reference_errors
            .extend(self.reference_jobs.take_errors());
        self.reference_jobs.take_finished();
        // Workers spawned from paths that carry no context (a cloud save-back
        // starts three calls below `save_tab`) borrow this one to wake the UI.
        if self.cloud_browser.repaint.is_none() {
            self.cloud_browser.repaint = Some(ctx.clone());
        }

        // Recording a binding takes the keyboard away from every shortcut for
        // that frame - see `ui::shortcuts::set_capture_mode`.
        octa::ui::shortcuts::set_capture_mode(self.settings_dialog.is_recording_shortcut());
        // A command picked in Find a command fires during this frame.
        octa::ui::shortcuts::begin_frame();
        crate::view_modes::multi_cursor::set_config(
            &ctx,
            crate::view_modes::multi_cursor::CaretConfig::new(
                &self.settings.shortcuts,
                self.settings.caret_click,
            ),
        );

        self.handle_shortcuts(&ctx);
        self.update_easter_egg_inputs(&ctx);
        self.drain_background_rows(&ctx);
        self.drive_pending_load(&ctx);
        self.poll_date_detection(&ctx);
        self.poll_column_casts(&ctx);
        self.drive_other_tab_copies(&ctx);
        self.drive_save_jobs(&ctx);
        self.poll_large_exports(&ctx);
        self.poll_large_open(&ctx);
        self.poll_large_fetches(&ctx);
        // Plain copies of protected opens that failed or were cancelled.
        self.release_unclaimed_protected_origins();
        self.drive_union_prep(&ctx);
        // The cloud union phases (listing, downloading) run on their own threads
        // and only notify when finished, so keep frames coming while any union
        // job is live - otherwise its spinner and counter sit frozen.
        if self.union_progress.is_some() {
            ctx.request_repaint();
        }
        self.drain_instance_handover(&ctx);
        self.drain_pending_open_queue();
        self.adopt_session_layout();
        self.adopt_session_editors();
        self.drain_pending_tab_edits();
        self.drain_cloud_pending_open(&ctx);
        self.drain_cloud_sign_ins(&ctx);
        self.drain_db_sign_ins(&ctx);
        self.drain_db_pending_open();
        self.drain_api_pending_open();
        self.drain_db_load_job();
        self.drain_sql_server_job();
        self.drain_pushdown_job();
        self.drive_sql_jobs(&ctx);
        self.drain_db_write_back_job();
        self.drain_batch_convert();
        self.drain_folder_compare();
        self.drain_partition();
        self.drain_open_url(&ctx);
        self.drain_schema_drift();
        self.drain_harmonise();
        self.drain_report();
        self.drain_fuzzy_join();
        self.drain_ask_filter();
        self.drain_full_scan();
        self.tick_git_marks(&ctx);
        self.drain_ask_sql();
        self.drive_live_tabs(&ctx);
        self.expire_sql_diff_highlights(&ctx);
        self.drive_auto_save(&ctx);
        self.watch_long_tasks(&ctx);

        // Columns may have been inserted, deleted or reordered since the last
        // frame; the filters and hidden columns are keyed by index and have to
        // follow. Runs before the filter recompute that consumes them.
        if self.tabs[self.active_tab].sync_column_keys() {
            self.tabs[self.active_tab].filter_dirty = true;
        }
        // After the write-back drain (a save that just landed is seen) and
        // the column-key sync (the filters name the right columns).
        self.sync_db_view(&ctx);
        self.sync_chart_server(&ctx);
        if self.tabs[self.active_tab].filter_dirty {
            self.recompute_filter();
        }
        for tab in &mut self.tabs {
            super::sql_panel::forget_stale_data(tab);
        }

        let search_active = !self.tabs[self.active_tab].search_text.is_empty();
        let filtered_count = self.tabs[self.active_tab].filtered_rows.len();

        self.render_toolbar(ui);
        self.render_tab_bar(ui);
        self.render_sidebar(ui);
        self.render_dialogs(&ctx);
        self.render_status_bar(ui, filtered_count, search_active);
        self.render_sql_panel(ui);
        self.render_multi_search_panel(ui);
        self.render_cleanup_panel(ui);
        self.render_chat_panel(ui);
        self.render_column_navigator(ui);
        self.render_edit_audit(ui);
        self.sync_hand_edits();
        self.render_recipe_panel(ui);
        self.render_christmas_overlay(&ctx);
        self.render_central_panel(ui);
        self.render_window_resize_handles(&ctx);
        self.render_confetti(&ctx);
        self.render_snowfall(&ctx);
        self.render_new_year_overlay(&ctx);
        self.render_crash_offer(&ctx);
        // Last, so the overlays it switches on describe the frame just built.
        if self.settings.debug_mode {
            octa::diagnostics::input_trace::trace(&ctx);
        }
    }

    /// Cleanup on shutdown: persist the live chat session and stop any Ollama
    /// server Octa started (a user-launched server is left running).
    ///
    /// The `glow::Context` parameter exists only on the glow renderer, for
    /// freeing GPU resources. Octa allocates none directly (egui owns its own
    /// textures), so it is ignored.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(listener) = &self.instance {
            listener.release();
        }
        self.persist_current_session();
        self.save_session();
        // Remove the plain copies of protected files now: eframe does not
        // promise to drop the app on every platform.
        for tab in &mut self.tabs {
            tab.protected_origin = None;
        }
        self.pending_protected_origins.clear();
        self.stop_save_jobs();
        // Fetched library tables: a run that keeps nothing removes its run
        // folder, a kept cache writes its index.
        octa::sql::library::cache::LibraryCache::global().shutdown();
        self.chat.ollama.stop_server();
        octa::diagnostics::crash::clear_running();
    }
}

impl OctaApp {
    /// Act on the startup check exactly once. An available version says so in
    /// the status bar - the check would otherwise be a silent no-op. "Up to
    /// date" and a failed request stay quiet: neither is worth interrupting a
    /// launch for. Release notes are not this function's business; they come
    /// from the binary at startup (see `dialogs::release_notes`).
    fn drain_startup_update_check(&mut self) {
        if self.startup_update_seen || !self.startup_update_started {
            return;
        }
        let state = self.update_state.lock().unwrap().clone();
        match state {
            UpdateState::Available { version } => {
                self.startup_update_seen = true;
                // A Store copy has no Check for updates entry to point to,
                // and the Store may not offer the version yet.
                let key = if octa::platform::is_store_packaged() {
                    "release.toast_store"
                } else {
                    "release.toast"
                };
                self.status_message = Some((
                    octa::i18n::t(key).replace("{version}", &version),
                    std::time::Instant::now(),
                ));
            }
            UpdateState::UpToDate => {
                self.startup_update_seen = true;
            }
            UpdateState::Error(e) => {
                // Quiet on screen, but in the debug log, or a check that
                // fails at every start leaves no trace of why.
                tracing::warn!("update check at start failed: {e}");
                self.startup_update_seen = true;
            }
            _ => {}
        }
    }

    /// One-shot dialog offering a debug report after an unclean prior exit.
    fn render_crash_offer(&mut self, ctx: &egui::Context) {
        if !self.pending_crash_offer {
            return;
        }
        let mut close = false;
        let dialog_id = egui::Id::new("octa_crash_offer_dialog");
        let size_key = dialog_id.with("octa_dlg_size");
        let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
        let minimized = size == DialogSize::Minimized;
        let mut chrome_close = false;

        let center = center_on_first_show(ctx, egui::vec2(460.0, 240.0));
        let window = egui::Window::new("octa_crash_offer")
            .id(dialog_id)
            .title_bar(false)
            .collapsible(false);
        let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
            w.resizable(true)
                .default_width(460.0)
                .default_height(240.0)
                .min_width(320.0)
                .min_height(150.0)
                .default_pos(center)
        });
        let inner = window.show(ctx, |ui| {
            if dialog_header(
                ui,
                "crash_offer_header",
                egui::RichText::new(octa::i18n::t("diagnostics.crash_title")),
                &mut size,
            ) {
                chrome_close = true;
            }
            if minimized {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.label(octa::i18n::t("diagnostics.crash_body"));
                ui.add_space(8.0);
                octa::ui::control_row::control_line(ui, |ui| {
                    if ui.button(octa::i18n::t("diagnostics.export")).clicked() {
                        self.export_debug_report_now();
                        close = true;
                    }
                    if ui.button(octa::i18n::t("diagnostics.dismiss")).clicked() {
                        // Discard the waiting crash file so this fires only once.
                        let _ = octa::diagnostics::crash::take_last_crash();
                        close = true;
                    }
                });
            });
        });
        if let Some(inner) = inner {
            remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
        }
        ctx.data_mut(|d| {
            d.insert_temp(
                size_key,
                if chrome_close {
                    DialogSize::Normal
                } else {
                    size
                },
            )
        });
        if chrome_close {
            let _ = octa::diagnostics::crash::take_last_crash();
            close = true;
        }
        if close {
            self.pending_crash_offer = false;
        }
    }
}
