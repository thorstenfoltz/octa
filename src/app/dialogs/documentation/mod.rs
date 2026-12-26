//! In-app documentation. Categorized into sections so the dialog can offer a
//! sidebar nav (left) + content pane (right), mirroring the structure of the
//! Settings dialog. The shortcut table is generated from the user's current
//! bindings each time the dialog opens, so it never drifts from behavior.

mod content;

use eframe::egui;

use octa::data::search::RowMatcher;
use octa::ui;
use octa::ui::settings::{DialogSize, draw_title_bar, remember_dialog_rect, size_dialog_window};

use content::*;

use super::super::state::OctaApp;
use crate::view_modes::markdown::render_pulldown;

const SIDEBAR_WIDTH: f32 = 180.0;

/// Build the Markdown shortcut table rendered in the Shortcuts section.
fn build_shortcut_doc_table(shortcuts: &ui::shortcuts::Shortcuts) -> String {
    use strum::IntoEnumIterator;
    let mut s = String::from("| Shortcut | Action |\n|----------|--------|\n");
    for action in ui::shortcuts::ShortcutAction::iter() {
        let combo = shortcuts.combo(action);
        s.push_str(&format!("| {} | {} |\n", combo.label(), action.label()));
    }
    s
}

/// Returns the ordered list of documentation sections. The Shortcuts section
/// embeds the live key-binding table; all other sections are static.
fn sections(shortcuts: &ui::shortcuts::Shortcuts) -> Vec<(&'static str, String)> {
    let shortcut_table = build_shortcut_doc_table(shortcuts);
    vec![
        ("Getting Started", GETTING_STARTED.to_string()),
        ("Online Documentation", ONLINE_DOCS.to_string()),
        ("Navigation & Selection", NAVIGATION.to_string()),
        ("Find a Command", FIND_A_COMMAND.to_string()),
        ("Editing & Undo/Redo", EDITING.to_string()),
        ("Edit Audit Trail", EDIT_AUDIT_TRAIL.to_string()),
        ("Formulas", FORMULAS.to_string()),
        ("Search & Replace", SEARCH.to_string()),
        ("Multi-search", MULTI_SEARCH.to_string()),
        ("Ask (plain language filter)", ASK_FILTER.to_string()),
        ("Column Filter", COLUMN_FILTER.to_string()),
        ("Filter by Value", FILTER_FACETS.to_string()),
        ("Value Shapes", VALUE_SHAPES.to_string()),
        ("Column Tools", COLUMN_TOOLS.to_string()),
        ("Column Navigator", COLUMN_NAVIGATOR.to_string()),
        ("Change Column Type", CHANGE_TYPE.to_string()),
        ("Parse in New Tab", PARSE_IN_NEW_TAB.to_string()),
        ("Value Frequency", VALUE_FREQUENCY.to_string()),
        ("Find Duplicates", FIND_DUPLICATES.to_string()),
        ("Find Near-Duplicates", FUZZY_DUPLICATES.to_string()),
        ("Fill Missing Values", IMPUTE.to_string()),
        ("Summary", SUMMARY.to_string()),
        ("Data Quality Report", DATA_QUALITY.to_string()),
        ("File Internals", FILE_INTERNALS.to_string()),
        ("Join Key Finder", JOIN_KEYS.to_string()),
        ("Join Diagnostics", JOIN_DIAG.to_string()),
        ("Schema Drift", SCHEMA_DRIFT.to_string()),
        ("Data Drift", DATA_DRIFT.to_string()),
        ("Merge Versions", MERGE_VERSIONS.to_string()),
        ("Cell History", CELL_HISTORY.to_string()),
        ("Recipes", RECIPES.to_string()),
        ("Test Data", TEST_DATA.to_string()),
        ("Tables from PDFs", PDF_TABLES.to_string()),
        ("Text recognition", TEXT_RECOGNITION.to_string()),
        ("Tables in Word and Writer files", WORD_TABLES.to_string()),
        ("E-invoices", E_INVOICES.to_string()),
        ("Log Files", LOG_FILES.to_string()),
        ("Relationship Map", REL_MAP.to_string()),
        ("Large Files", LARGE_FILES.to_string()),
        ("Load Whole Table", LOAD_WHOLE_TABLE.to_string()),
        ("Tab Memory", TAB_MEMORY.to_string()),
        ("Password-Protected Files", PROTECTED_FILES.to_string()),
        ("Damaged Files", DAMAGED_FILES.to_string()),
        ("Harmonise Schemas", HARMONISE.to_string()),
        ("Report", REPORT.to_string()),
        ("Fuzzy Join", FUZZY_JOIN.to_string()),
        ("Compare with Database", DB_COMPARE.to_string()),
        ("Compare Folders", FOLDER_COMPARE.to_string()),
        ("Clean-up Suggestions", CLEANUP.to_string()),
        ("Date/Time Calculation", DATE_TIME_CALC.to_string()),
        ("Times and Durations", TIMES_AND_DURATIONS.to_string()),
        ("Exact Numbers", EXACT_NUMBERS.to_string()),
        ("Time Series", TIME_SERIES.to_string()),
        ("Cohorts", COHORTS.to_string()),
        ("Funnel", FUNNEL.to_string()),
        ("Customer segments (RFM)", RFM.to_string()),
        ("Pivot / Unpivot", PIVOT.to_string()),
        ("Rows behind a number", ROWS_BEHIND.to_string()),
        ("Correlation", CORRELATION.to_string()),
        ("Find lookup tables", LOOKUP_TABLES.to_string()),
        ("Compare distributions", DIST_COMPARE.to_string()),
        ("Referential integrity", REFERENTIAL.to_string()),
        ("Schema Export", SCHEMA_EXPORT.to_string()),
        ("Archive Viewer", ARCHIVE_VIEWER.to_string()),
        ("Mail, Calendar and Contacts", MAIL_FILES.to_string()),
        ("Selection Stats", SELECTION_STATS.to_string()),
        ("Pinned Tabs", PINNED_TABS.to_string()),
        ("Tiles and Tab Groups", TILES_AND_GROUPS.to_string()),
        ("Color Marking", MARKING.to_string()),
        ("Conditional Formatting", CONDITIONAL_FORMAT.to_string()),
        ("Data Validation", VALIDATION.to_string()),
        ("Jump to Flagged Cells", PROBLEM_NAV.to_string()),
        ("Filter to Marked", FILTER_TO_MARKED.to_string()),
        ("Rename columns", RENAME_COLUMNS.to_string()),
        ("Header row", HEADER_ROW.to_string()),
        ("Bookmarks", BOOKMARKS.to_string()),
        ("Transform Column", TRANSFORMS.to_string()),
        ("Anonymise Columns", ANONYMIZE.to_string()),
        ("Pseudonymise Columns", PSEUDONYMISE.to_string()),
        ("Hash Columns", HASH_COLUMNS.to_string()),
        ("Calculated Columns", CALCULATED_COLUMNS.to_string()),
        ("Number Bands", NUMBER_BANDS.to_string()),
        ("Convert Units", CONVERT_UNITS.to_string()),
        ("Reference Data", REFERENCE_DATA.to_string()),
        ("Classify with Jev", CLASSIFY_WITH_JEV.to_string()),
        ("Detect Outliers", OUTLIERS.to_string()),
        ("Detect PII", PII.to_string()),
        ("Personal Data Map", PII_MAP.to_string()),
        ("Union Tables", UNION.to_string()),
        ("Join Tables", JOIN.to_string()),
        ("Spatial Join", SPATIAL_JOIN.to_string()),
        ("Split into Files", PARTITION.to_string()),
        ("Batch Convert", BATCH_CONVERT.to_string()),
        ("Table Tools", TABLE_TOOLS.to_string()),
        ("Clean Headers on Load", CLEAN_HEADERS.to_string()),
        ("Sorting", SORTING.to_string()),
        ("View Modes", VIEW_MODES.to_string()),
        ("Record view", RECORD_VIEW.to_string()),
        ("Binary cells", BINARY_CELLS.to_string()),
        ("Timeline", TIMELINE_VIEW.to_string()),
        ("Compare View", COMPARE_VIEW.to_string()),
        ("EPUB reader", EPUB_VIEW.to_string()),
        ("Map view", MAP_VIEW.to_string()),
        ("Chart", CHART_VIEW.to_string()),
        ("Trend, Forecast and Seasonality", FORECAST.to_string()),
        ("Tabs & Folder Sidebar", TABS.to_string()),
        ("Refresh a Tab", REFRESH_TAB.to_string()),
        ("Compressed Files", COMPRESSED_FILES.to_string()),
        ("Datasets (Folder of Parts)", DATASETS.to_string()),
        ("Cloud Storage", CLOUD_STORAGE.to_string()),
        ("Cloud Inventory", CLOUD_INVENTORY.to_string()),
        ("Database Connections", DATABASES.to_string()),
        ("Analyses on Live Databases", DB_ANALYSES.to_string()),
        ("Database Overview", DB_OVERVIEW.to_string()),
        ("Sidebar Search", SIDEBAR_SEARCH.to_string()),
        ("My IP Address", MY_ADDRESS.to_string()),
        ("API Endpoints", API_ENDPOINTS.to_string()),
        ("SQL View", SQL_VIEW.to_string()),
        ("Libraries", LIBRARIES.to_string()),
        ("Command-line & MCP", CLI_AND_MCP.to_string()),
        ("Assistant", ASSISTANT.to_string()),
        (
            "How the Assistant Understands Your Data",
            ASSISTANT_CONTEXT.to_string(),
        ),
        ("Saving", SAVING.to_string()),
        ("Earlier Versions", EARLIER_VERSIONS.to_string()),
        ("Export to PDF", PDF_EXPORT.to_string()),
        ("SEPA Transfer File", SEPA_TRANSFER.to_string()),
        ("Settings Reference", SETTINGS_REFERENCE.to_string()),
        ("Updates", UPDATES.to_string()),
        ("Notifications", NOTIFICATIONS.to_string()),
        ("Debug & Reports", DIAGNOSTICS.to_string()),
        (
            "Other Programs Octa Works With",
            EXTERNAL_PROGRAMS.to_string(),
        ),
        (
            "Shortcuts",
            format!("{}\n\n{}", SHORTCUTS_INTRO, shortcut_table),
        ),
    ]
}

pub(crate) fn render_documentation_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if !app.show_documentation_dialog {
        return;
    }
    let dialog_id = egui::Id::new("octa_documentation_dialog");
    let size = app.documentation_size;
    let window = egui::Window::new("Documentation")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true).default_size([900.0, 600.0])
    });
    let minimized = size == DialogSize::Minimized;
    let inner = window.show(ctx, |ui| {
        if draw_title_bar(
            ui,
            egui::RichText::new(octa::i18n::t("gui.documentation_title")),
            &mut app.documentation_size,
        ) {
            app.show_documentation_dialog = false;
        }
        ui.separator();

        if minimized {
            return;
        }

        let entries = sections(&app.settings.shortcuts);
        if app.docs_active_section >= entries.len() {
            app.docs_active_section = 0;
        }

        // Indices of sections matching the search box (title or body,
        // case-insensitive). With an empty query every section matches.
        let query = app.docs_search_query.trim().to_lowercase();
        let matches: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, (title, body))| {
                query.is_empty()
                    || title.to_lowercase().contains(&query)
                    || body.to_lowercase().contains(&query)
            })
            .map(|(idx, _)| idx)
            .collect();
        // Keep the active section valid: if it dropped out of the filtered set,
        // jump to the first match so the content pane always shows a hit.
        if !matches.is_empty() && !matches.contains(&app.docs_active_section) {
            app.docs_active_section = matches[0];
        }

        ui.horizontal_top(|ui| {
            // --- Sidebar nav ---
            ui.allocate_ui_with_layout(
                egui::vec2(SIDEBAR_WIDTH, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(SIDEBAR_WIDTH);
                    ui.add(
                        egui::TextEdit::singleline(&mut app.docs_search_query)
                            .desired_width(SIDEBAR_WIDTH)
                            .hint_text(octa::i18n::t("documentation.search")),
                    );
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("docs_sidebar_scroll")
                        .show(ui, |ui| {
                            if matches.is_empty() {
                                ui.weak(octa::i18n::t("documentation.no_matches"));
                            }
                            for &idx in &matches {
                                let title = entries[idx].0;
                                let is_active = idx == app.docs_active_section;
                                let resp = ui.selectable_label(is_active, title);
                                if resp.clicked() {
                                    app.docs_active_section = idx;
                                }
                            }
                        });
                },
            );
            ui.separator();
            // --- Content pane ---
            ui.vertical(|ui| {
                egui::ScrollArea::vertical()
                    .id_salt("docs_content_scroll")
                    .show(ui, |ui| {
                        let body = &entries[app.docs_active_section].1;
                        let cap = ui.available_width().clamp(200.0, 900.0);
                        ui.set_max_width(cap);
                        // Highlight occurrences of the search query in the
                        // rendered content pane (sidebar filtering above is
                        // unchanged). `query` is already trimmed + lowercased;
                        // RowMatcher's Plain mode matches case-insensitively.
                        let docs_hl: Option<(RowMatcher, egui::Color32)> = (!query.is_empty())
                            .then(|| {
                                (
                                    RowMatcher::new(&query, octa::data::SearchMode::Plain),
                                    egui::Color32::from_rgba_premultiplied(150, 130, 0, 110),
                                )
                            });
                        render_pulldown(ui, body, docs_hl.as_ref());
                    });
            });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
}
