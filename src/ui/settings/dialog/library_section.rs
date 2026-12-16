//! Settings -> Libraries: the saved names for databases, schemas, tables,
//! folders, files and cloud objects that every SQL editor can query.
//!
//! The list + form + Test skeleton of [`super::api_section`]. Every door into
//! a library (the SQL workspace's **+ New library...**, **Add as library...**
//! in the sidebar trees, the menu entry) opens this form, prefilled. Only
//! **Test connection** connects: picking a part of a connection reads the
//! sidebar's listings, which the app starts when a level is opened.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::i18n::t;
use crate::sql::library::{Library, LibraryEnv, LibrarySource, Subfolders, check_name};
use crate::ui::db_drill::{DrillMenu, DrillOut, DrillPick, drill_menu};

use super::SettingsDialog;

/// What a library form maps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryFormKind {
    #[default]
    Database,
    Local,
    Cloud,
}

impl LibraryFormKind {
    const ALL: [Self; 3] = [Self::Database, Self::Local, Self::Cloud];

    fn key(self) -> &'static str {
        match self {
            Self::Database => "library.source_db",
            Self::Local => "library.source_local",
            Self::Cloud => "library.source_cloud",
        }
    }
}

/// The library form's fields.
#[derive(Debug, Clone, Default)]
pub struct LibraryForm {
    /// The library being edited; empty for a new one.
    pub id: String,
    pub name: String,
    pub kind: LibraryFormKind,
    pub db_connection: String,
    pub pick: DrillPick,
    pub path: String,
    /// One table of a file that holds several; empty for all of them.
    pub table: String,
    pub cloud_connection: String,
    pub key: String,
    pub fetch_all: bool,
    pub subfolders: Subfolders,
}

impl LibraryForm {
    /// A form showing `lib`, for Edit and for the doors that prefill one.
    pub fn of(lib: &Library) -> Self {
        let mut form = LibraryForm {
            id: lib.id.clone(),
            name: lib.name.clone(),
            fetch_all: lib.fetch_all,
            subfolders: lib.subfolders,
            ..Default::default()
        };
        match &lib.source {
            LibrarySource::Db {
                connection,
                catalog,
                schema,
                table,
            } => {
                form.kind = LibraryFormKind::Database;
                form.db_connection = connection.clone();
                form.pick = DrillPick {
                    catalog: catalog.clone(),
                    schema: schema.clone(),
                    table: table.clone(),
                };
            }
            LibrarySource::Local { path, table } => {
                form.kind = LibraryFormKind::Local;
                form.path = path.display().to_string();
                form.table = table.clone().unwrap_or_default();
            }
            LibrarySource::Cloud { connection, key } => {
                form.kind = LibraryFormKind::Cloud;
                form.cloud_connection = connection.clone();
                form.key = key.clone();
            }
        }
        form
    }

    /// The library the form describes, or `None` while its source is not
    /// filled in.
    pub fn library(&self) -> Option<Library> {
        let source = match self.kind {
            LibraryFormKind::Database if !self.db_connection.is_empty() => LibrarySource::Db {
                connection: self.db_connection.clone(),
                catalog: self.pick.catalog.clone(),
                schema: self.pick.schema.clone(),
                table: self.pick.table.clone(),
            },
            LibraryFormKind::Local if !self.path.trim().is_empty() => LibrarySource::Local {
                path: crate::ssh::expand_home(self.path.trim()),
                table: Some(self.table.trim().to_string()).filter(|t| !t.is_empty()),
            },
            LibraryFormKind::Cloud if !self.cloud_connection.is_empty() => LibrarySource::Cloud {
                connection: self.cloud_connection.clone(),
                key: self.key.trim().to_string(),
            },
            _ => return None,
        };
        let mut lib = Library::new(self.name.trim(), source);
        if !self.id.is_empty() {
            lib.id = self.id.clone();
        }
        lib.fetch_all = self.fetch_all;
        // Only a folder has subfolders; anything else saves without a mode.
        lib.subfolders = if self.is_folder() {
            self.subfolders
        } else {
            Subfolders::Off
        };
        Some(lib)
    }

    /// Whether the source is a folder: a local one that exists, or a cloud
    /// key that is empty or ends in `/`.
    pub fn is_folder(&self) -> bool {
        match self.kind {
            LibraryFormKind::Database => false,
            LibraryFormKind::Local => {
                !self.path.trim().is_empty() && crate::ssh::expand_home(self.path.trim()).is_dir()
            }
            LibraryFormKind::Cloud => {
                let key = self.key.trim();
                key.is_empty() || key.ends_with('/')
            }
        }
    }

    fn started(&self) -> bool {
        !self.id.is_empty() || !self.name.trim().is_empty()
    }
}

/// A running Test connection: the message it ends with, good or bad.
pub(crate) type LibraryTestSlot = Arc<Mutex<Option<Result<String, String>>>>;

/// What the library section needs from the app each frame, and asks of it.
#[derive(Default)]
pub struct LibraryDrills {
    /// Per database connection id, its listings so far (the sidebar's).
    pub menus: HashMap<String, DrillMenu>,
    /// Levels opened in the picker that have no listing yet:
    /// `(connection id, path below its root)`. The app starts them.
    pub list: Vec<(String, Vec<String>)>,
}

impl SettingsDialog {
    /// Open the dialog on Libraries, with `form` in the form (a blank one
    /// for a new library).
    pub fn open_library_form(
        &mut self,
        settings: &crate::ui::settings::AppSettings,
        form: LibraryForm,
    ) {
        self.open(settings);
        self.focus_library_section = true;
        self.library_form = form;
    }

    pub(super) fn library_section_body(&mut self, ui: &mut egui::Ui) {
        self.drain_library_test();
        ui.label(t("library.intro"));
        ui.add_space(4.0);
        self.library_list(ui);
        ui.separator();
        self.library_form_ui(ui);
    }

    fn library_list(&mut self, ui: &mut egui::Ui) {
        if self.draft.libraries.is_empty() {
            ui.label(t("library.none_yet"));
            return;
        }
        let listing = crate::sql::library::env::listing(&self.draft);
        let mut edit: Option<usize> = None;
        let mut remove: Option<usize> = None;
        let mut moved: Option<(usize, usize)> = None;
        let len = listing.len();
        let lead = crate::ui::reorder::controls_width(ui);
        let (edit_text, remove_text) = (t("library.edit"), t("library.remove"));
        crate::ui::control_row::button_list_grid(
            ui,
            "library_list",
            lead,
            &[&edit_text, &remove_text],
        )
        .show(ui, |ui| {
            for (i, info) in listing.iter().enumerate() {
                let controls = crate::ui::reorder::RowControls::show(
                    ui,
                    crate::ui::reorder::ReorderList::Library,
                    i,
                    len,
                );
                crate::ui::control_row::control_row(ui, |ui| {
                    ui.label(egui::RichText::new(&info.name).strong());
                    ui.label(egui::RichText::new(&info.source).weak());
                    match (&info.problem, &info.write_as) {
                        (Some(p), _) => {
                            ui.colored_label(ui.visuals().error_fg_color, t("library.state_error"))
                                .on_hover_text(p);
                        }
                        (None, Some(w)) => {
                            ui.label(egui::RichText::new(w).monospace().weak().small())
                                .on_hover_text(t("library.write_as_hint"));
                        }
                        (None, None) => {}
                    }
                });
                if ui
                    .button(&edit_text)
                    .on_hover_text(t("library.edit_hint"))
                    .clicked()
                {
                    edit = Some(i);
                }
                let last = ui
                    .button(&remove_text)
                    .on_hover_text(t("library.remove_hint"));
                if last.clicked() {
                    remove = Some(i);
                }
                moved = moved.or(controls.end(ui, &last));
                ui.end_row();
            }
        });
        if let Some((from, to)) = moved {
            crate::ui::reorder::move_item(&mut self.draft.libraries, from, to);
        }
        if let Some(i) = edit
            && let Some(lib) = self.draft.libraries.get(i)
        {
            self.library_form = LibraryForm::of(lib);
            self.library_test_msg = None;
            self.scroll_to_form = true;
        }
        if let Some(i) = remove {
            let lib = self.draft.libraries.remove(i);
            if self.library_form.id == lib.id {
                self.library_form = LibraryForm::default();
            }
        }
    }

    fn library_form_ui(&mut self, ui: &mut egui::Ui) {
        let editing = !self.library_form.id.is_empty();
        let heading = ui
            .label(egui::RichText::new(if editing {
                t("library.form_edit")
            } else {
                t("library.form_new")
            }))
            .on_hover_text(t("library.form_hint"));
        self.bring_form_into_view(&heading);

        let db: Vec<(String, String)> = self
            .draft
            .db_connections
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        let cloud: Vec<(String, String)> = self
            .draft
            .cloud_connections
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        let name_of = |list: &[(String, String)], id: &str| {
            list.iter()
                .find(|(i, _)| i == id)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| t("library.pick_connection"))
        };
        let mut drill_out = DrillOut::default();
        let mut pick_file = false;
        let mut pick_folder = false;

        crate::ui::control_row::wrapping_grid(ui, "library_form_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                crate::ui::control_row::pin_control_height(ui);
                let form = &mut self.library_form;

                ui.label(t("library.name"))
                    .on_hover_text(t("library.name_hint"));
                crate::ui::control_row::control_text_edit(
                    ui,
                    220.0,
                    egui::TextEdit::singleline(&mut form.name).hint_text("sales"),
                )
                .on_hover_text(t("library.name_hint"));
                ui.end_row();

                ui.label(t("library.source"))
                    .on_hover_text(t("library.source_hint"));
                egui::ComboBox::from_id_salt("library_form_kind")
                    .selected_text(t(form.kind.key()))
                    .show_ui(ui, |ui| {
                        for k in LibraryFormKind::ALL {
                            ui.selectable_value(&mut form.kind, k, t(k.key()));
                        }
                    })
                    .response
                    .on_hover_text(t("library.source_hint"));
                ui.end_row();

                match form.kind {
                    LibraryFormKind::Database => {
                        ui.label(t("library.connection"))
                            .on_hover_text(t("library.connection_hint"));
                        let before = form.db_connection.clone();
                        egui::ComboBox::from_id_salt("library_form_db")
                            .selected_text(name_of(&db, &form.db_connection))
                            .show_ui(ui, |ui| {
                                for (id, name) in &db {
                                    ui.selectable_value(&mut form.db_connection, id.clone(), name);
                                }
                            })
                            .response
                            .on_hover_text(t("library.connection_hint"));
                        if before != form.db_connection {
                            form.pick = DrillPick::default();
                        }
                        ui.end_row();

                        ui.label(t("library.part"))
                            .on_hover_text(t("library.part_hint"));
                        crate::ui::control_row::control_line(ui, |ui| {
                            let shown = [&form.pick.catalog, &form.pick.schema, &form.pick.table]
                                .into_iter()
                                .flatten()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(".");
                            // A picked name is code, "Whole connection" is words.
                            let shown = if shown.is_empty() {
                                egui::RichText::new(t("library.part_whole"))
                            } else {
                                egui::RichText::new(shown).monospace()
                            };
                            ui.label(shown).on_hover_text(t("library.part_hint"));
                            let why = form
                                .db_connection
                                .is_empty()
                                .then(|| t("greyed.library_pick_connection"));
                            let drill = self.library_drills.menus.get(&form.db_connection);
                            ui.add_enabled_ui(why.is_none() && drill.is_some(), |ui| {
                                ui.menu_button(t("library.part_pick"), |ui| {
                                    if let Some(drill) = drill {
                                        drill_menu(ui, drill, &mut Vec::new(), &mut drill_out);
                                    }
                                })
                                .response
                                .on_hover_text(t("library.part_pick_hint"))
                                .on_disabled_hover_text(
                                    crate::ui::menu_entry::disabled_tip(
                                        &t("library.part_pick_hint"),
                                        &why.clone().unwrap_or_default(),
                                    ),
                                );
                            });
                            if ui
                                .add_enabled(
                                    form.pick != DrillPick::default(),
                                    egui::Button::new(t("library.part_whole")),
                                )
                                .on_hover_text(t("library.part_whole_hint"))
                                .on_disabled_hover_text(crate::ui::menu_entry::disabled_tip(
                                    &t("library.part_whole_hint"),
                                    &t("greyed.library_whole_already"),
                                ))
                                .clicked()
                            {
                                form.pick = DrillPick::default();
                            }
                        });
                        ui.end_row();
                    }
                    LibraryFormKind::Local => {
                        ui.label(t("library.path"))
                            .on_hover_text(t("library.path_hint"));
                        crate::ui::control_row::control_line(ui, |ui| {
                            crate::ui::control_row::control_text_edit(
                                ui,
                                260.0,
                                egui::TextEdit::singleline(&mut form.path),
                            )
                            .on_hover_text(t("library.path_hint"));
                            pick_file = ui
                                .button(t("library.pick_file"))
                                .on_hover_text(t("library.pick_file_hint"))
                                .clicked();
                            pick_folder = ui
                                .button(t("library.pick_folder"))
                                .on_hover_text(t("library.pick_folder_hint"))
                                .clicked();
                        });
                        ui.end_row();
                        ui.label(t("library.file_table"))
                            .on_hover_text(t("library.file_table_hint"));
                        crate::ui::control_row::control_text_edit(
                            ui,
                            220.0,
                            egui::TextEdit::singleline(&mut form.table),
                        )
                        .on_hover_text(t("library.file_table_hint"));
                        ui.end_row();
                    }
                    LibraryFormKind::Cloud => {
                        ui.label(t("library.connection"))
                            .on_hover_text(t("library.cloud_connection_hint"));
                        egui::ComboBox::from_id_salt("library_form_cloud")
                            .selected_text(name_of(&cloud, &form.cloud_connection))
                            .show_ui(ui, |ui| {
                                for (id, name) in &cloud {
                                    ui.selectable_value(
                                        &mut form.cloud_connection,
                                        id.clone(),
                                        name,
                                    );
                                }
                            })
                            .response
                            .on_hover_text(t("library.cloud_connection_hint"));
                        ui.end_row();
                        ui.label(t("library.key"))
                            .on_hover_text(t("library.key_hint"));
                        crate::ui::control_row::control_text_edit(
                            ui,
                            260.0,
                            egui::TextEdit::singleline(&mut form.key).hint_text("raw/2026/"),
                        )
                        .on_hover_text(t("library.key_hint"));
                        ui.end_row();
                    }
                }

                ui.label(t("library.subfolders"))
                    .on_hover_text(t("library.subfolders_hint"));
                let folder = form.is_folder();
                ui.add_enabled_ui(folder, |ui| {
                    egui::ComboBox::from_id_salt("library_form_subfolders")
                        .selected_text(t(form.subfolders.key()))
                        .show_ui(ui, |ui| {
                            for mode in Subfolders::ALL {
                                ui.selectable_value(&mut form.subfolders, mode, t(mode.key()))
                                    .on_hover_text(t(&format!("{}_hint", mode.key())));
                            }
                        })
                        .response
                        .on_hover_text(t("library.subfolders_hint"))
                        .on_disabled_hover_text(crate::ui::menu_entry::disabled_tip(
                            &t("library.subfolders_hint"),
                            &t("greyed.library_not_folder"),
                        ));
                });
                ui.end_row();

                ui.label(t("library.fetch_all"))
                    .on_hover_text(t("library.fetch_all_hint"));
                ui.checkbox(&mut form.fetch_all, "")
                    .on_hover_text(t("library.fetch_all_hint"));
                ui.end_row();
            });

        if let Some(pick) = drill_out.picked {
            self.library_form.pick = pick;
        }
        if let Some(path) = drill_out.list {
            self.library_drills
                .list
                .push((self.library_form.db_connection.clone(), path));
        }
        if pick_file && let Some(p) = rfd::FileDialog::new().pick_file() {
            self.library_form.path = p.display().to_string();
        }
        if pick_folder && let Some(p) = rfd::FileDialog::new().pick_folder() {
            self.library_form.path = p.display().to_string();
        }

        // The name check, and how a query writes it, live as the form changes.
        let lib = self.library_form.library();
        let problem = match &lib {
            None => Some(t("library.source_missing")),
            Some(lib) => check_name(&lib.name, &lib.id, &self.draft.libraries)
                .err()
                .map(|p| t(p.key()))
                .or_else(|| {
                    LibraryEnv::for_library(&self.draft, lib, true)
                        .shape(lib)
                        .is_none()
                        .then(|| t("library.cannot_be_written"))
                }),
        };
        match (&lib, &problem) {
            (_, Some(p)) if self.library_form.started() => {
                ui.colored_label(ui.visuals().error_fg_color, p);
            }
            (Some(lib), None) => {
                let shape = LibraryEnv::for_library(&self.draft, lib, true).shape(lib);
                if let Some(shape) = shape {
                    crate::ui::control_row::control_line(ui, |ui| {
                        ui.label(t("library.write_as"))
                            .on_hover_text(t("library.write_as_hint"));
                        ui.label(
                            egui::RichText::new(lib.example(shape, "<schema>", "<table>"))
                                .monospace(),
                        )
                        .on_hover_text(t("library.write_as_hint"));
                    });
                }
            }
            _ => {}
        }
        self.library_form_buttons(ui, editing, lib, problem);
    }

    fn library_form_buttons(
        &mut self,
        ui: &mut egui::Ui,
        editing: bool,
        lib: Option<Library>,
        problem: Option<String>,
    ) {
        let testing = self.library_test.is_some();
        let why = problem.clone().unwrap_or_default();
        crate::ui::control_row::control_line(ui, |ui| {
            let save = ui
                .add_enabled(problem.is_none(), egui::Button::new(t("library.save")))
                .on_hover_text(t("library.save_hint"))
                .on_disabled_hover_text(crate::ui::menu_entry::disabled_tip(
                    &t("library.save_hint"),
                    &why,
                ));
            if save.clicked() {
                self.save_library_form();
            }
            let test_why = if testing {
                t("library.test_running")
            } else {
                why.clone()
            };
            let test = ui
                .add_enabled(
                    problem.is_none() && !testing,
                    egui::Button::new(t("library.test")),
                )
                .on_hover_text(t("library.test_hint"))
                .on_disabled_hover_text(crate::ui::menu_entry::disabled_tip(
                    &t("library.test_hint"),
                    &test_why,
                ));
            if test.clicked()
                && let Some(lib) = &lib
            {
                self.start_library_test(ui.ctx().clone(), lib.clone());
            }
            if testing {
                ui.add(egui::Spinner::new().size(14.0));
            }
            if ui
                .add_enabled(editing, egui::Button::new(t("library.new")))
                .on_hover_text(t("library.new_hint"))
                .on_disabled_hover_text(crate::ui::menu_entry::disabled_tip(
                    &t("library.new_hint"),
                    &t("greyed.need_saved_entry"),
                ))
                .clicked()
            {
                self.library_form = LibraryForm::default();
                self.library_test_msg = None;
            }
        });
        if let Some((ok, msg)) = &self.library_test_msg {
            let color = if *ok {
                egui::Color32::from_rgb(0x30, 0x90, 0x50)
            } else {
                ui.visuals().error_fg_color
            };
            // Selectable, so an error can be copied.
            crate::ui::message::selectable_message(ui, color, msg);
        }
    }

    /// Save the form into the draft; `false` when its name or source is not
    /// usable yet (the form shows why).
    pub(super) fn save_library_form(&mut self) -> bool {
        let Some(lib) = self.library_form.library() else {
            return false;
        };
        if check_name(&lib.name, &lib.id, &self.draft.libraries).is_err()
            || LibraryEnv::for_library(&self.draft, &lib, true)
                .shape(&lib)
                .is_none()
        {
            return false;
        }
        match self.draft.libraries.iter_mut().find(|l| l.id == lib.id) {
            Some(slot) => *slot = lib.clone(),
            None => self.draft.libraries.push(lib.clone()),
        }
        self.library_form.id = lib.id;
        self.library_test_msg = Some((true, t("library.saved")));
        true
    }

    /// Apply's turn: a library still in the form is saved as Save would.
    pub(super) fn save_pending_library_form(&mut self) -> bool {
        if !self.library_form.started() {
            return true;
        }
        let saved = self.save_library_form();
        if saved {
            self.library_form = LibraryForm::default();
        } else {
            self.focus_library_section = true;
        }
        saved
    }

    /// Reach the library's source on a worker, with its own throwaway
    /// connection: the one thing besides a query that connects.
    fn start_library_test(&mut self, ctx: egui::Context, lib: Library) {
        let env = LibraryEnv::for_library(&self.draft, &lib, true);
        let slot: LibraryTestSlot = Arc::new(Mutex::new(None));
        self.library_test = Some(slot.clone());
        self.library_test_msg = None;
        std::thread::spawn(move || {
            let outcome = crate::sql::library::reach::reach(&lib, &env)
                .map(|r| r.message(&lib.name, false))
                .map_err(|e| format!("{e:#}"));
            if let Ok(mut s) = slot.lock() {
                *s = Some(outcome);
            }
            ctx.request_repaint();
        });
    }

    fn drain_library_test(&mut self) {
        let Some(slot) = self.library_test.clone() else {
            return;
        };
        let taken = slot.lock().ok().and_then(|mut s| s.take());
        let Some(result) = taken else { return };
        self.library_test = None;
        self.library_test_msg = Some(match result {
            Ok(msg) => (true, msg),
            Err(msg) => (false, msg),
        });
    }
}

#[cfg(test)]
#[path = "library_section_tests.rs"]
mod tests;
