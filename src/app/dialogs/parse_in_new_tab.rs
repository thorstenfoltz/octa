//! "Parse in new tab" modal.
//!
//! Triggered from Edit -> "Parse in new tab" or the cell right-click
//! context menu. Lets the user pick a parser format and (for CSV/TSV) a
//! delimiter, then opens the parsed result in a new tab via the existing
//! reader infrastructure. The whole flow runs through a temporary file
//! so it touches the same code path as a normal file open - no parallel
//! "in-memory reader" universe to maintain.

use std::io::Write;

use eframe::egui;

use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};
use octa::ui::toolbar::ParseScope;

use super::super::state::{OctaApp, TabState};

/// Each entry is `(human-readable name, primary file extension)`. The
/// name is what the user picks in the dropdown; the extension is what
/// we name the tempfile so `FormatRegistry::reader_for_path` picks the
/// right reader. Order is the order the dropdown shows them in.
///
/// Limited to text-style formats - parsing arbitrary cell content as
/// Parquet/Excel/HDF5/etc. would need binary bytes and produce noise.
const PARSE_FORMATS: &[(&str, &str)] = &[
    ("JSON", "json"),
    ("JSON Lines", "jsonl"),
    ("YAML", "yaml"),
    ("TOML", "toml"),
    ("XML", "xml"),
    ("CSV", "csv"),
    ("TSV", "tsv"),
    ("Markdown", "md"),
    ("Plain Text", "txt"),
];

/// The format's name as shown: format names stay, plain text is words.
fn format_label(name: &str) -> String {
    if name == "Plain Text" {
        octa::i18n::t("gui.plain_text")
    } else {
        name.to_string()
    }
}

/// Modal state held on `OctaApp.pending_parse_modal`. Captures the source
/// scope as raw strings up front so the dialog doesn't need to re-walk
/// the live table every frame (which would also let edits to the source
/// table sneak into the in-flight parse).
pub(crate) struct ParseModalState {
    /// Original scope picked by the user. Drives the label and table-mode
    /// serialization choice.
    pub scope: ParseScope,
    /// Display label, e.g. `"Cell R5:C2"` or `"Column 'addr'"`. Computed
    /// when the modal opens.
    pub source_label: String,
    /// Cell strings captured at modal-open time. `None` for Table scope -
    /// those go through a format-writer instead of cell concatenation.
    pub cells: Option<Vec<String>>,
    /// Source-column headers captured at modal-open time, used to keep
    /// the new tab's column names aligned with the source table instead
    /// of letting the format reader treat the first cell value as the
    /// header. For Row scope this is the full column list (length ==
    /// `cells.len()`); for Column and Cell scopes it's a single-element
    /// vec carrying just the affected column's name. Empty for Table
    /// scope (whole-table serialization preserves headers anyway).
    pub headers: Vec<String>,
    /// Index into [`PARSE_FORMATS`].
    pub format_idx: usize,
    /// Delimiter the user picked for CSV / TSV (ignored for other formats).
    pub csv_delimiter: String,
}

impl ParseModalState {
    pub(crate) fn new(
        scope: ParseScope,
        source_label: String,
        cells: Option<Vec<String>>,
        headers: Vec<String>,
    ) -> Self {
        Self {
            scope,
            source_label,
            cells,
            headers,
            // Default to JSON - the original motivation for this feature
            // was un-flattening JSON-shaped cell payloads.
            format_idx: 0,
            csv_delimiter: ",".to_string(),
        }
    }
}

/// Render the modal each frame. No-op when `pending_parse_modal` is None.
pub(crate) fn render_parse_in_new_tab_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.pending_parse_modal.is_none() {
        return;
    }

    let mut should_open = false;
    let mut should_cancel = false;

    let dialog_id = egui::Id::new("octa_parse_in_new_tab_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(420.0, 360.0));
    let window = egui::Window::new("octa_parse_in_new_tab")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(420.0)
            .min_width(320.0)
            .min_height(200.0)
            .default_pos(center)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "parse_in_new_tab_header",
            egui::RichText::new(octa::i18n::t("edit_menu.parse_in_new_tab")),
            &mut size,
        ) {
            should_cancel = true;
        }

        if minimized {
            return;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            let Some(state) = app.pending_parse_modal.as_mut() else {
                return;
            };

            ui.label(egui::RichText::new(&state.source_label).strong());
            ui.add_space(6.0);

            octa::ui::control_row::control_line(ui, |ui| {
                ui.label(octa::i18n::t("dialog.pnt_parse_as"));
                egui::ComboBox::from_id_salt("parse_format_combo")
                    .selected_text(format_label(PARSE_FORMATS[state.format_idx].0))
                    .show_ui(ui, |ui| {
                        for (i, (name, _)) in PARSE_FORMATS.iter().enumerate() {
                            ui.selectable_value(&mut state.format_idx, i, format_label(name));
                        }
                    });
            });

            // CSV / TSV delimiter sub-option. Hide for other formats so
            // the dialog stays compact.
            let ext = PARSE_FORMATS[state.format_idx].1;
            if ext == "csv" || ext == "tsv" {
                octa::ui::control_row::control_line(ui, |ui| {
                    ui.label(octa::i18n::t("dialog.pnt_delimiter"));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.csv_delimiter).desired_width(48.0),
                    );
                });
                // Pre-fill TSV with a tab if the user just switched.
                if ext == "tsv" && state.csv_delimiter == "," {
                    state.csv_delimiter = "\t".to_string();
                }
                if ext == "csv" && state.csv_delimiter == "\t" {
                    state.csv_delimiter = ",".to_string();
                }
            }

            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(scope_hint(&state.scope))
                    .size(10.0)
                    .color(ui.visuals().weak_text_color()),
            );

            ui.add_space(8.0);
            octa::ui::control_row::control_line(ui, |ui| {
                if ui
                    .button(octa::i18n::t("dialog.pnt_open_in_new_tab"))
                    .clicked()
                {
                    should_open = true;
                }
                if ui.button(octa::i18n::t("common.cancel")).clicked() {
                    should_cancel = true;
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
            if should_cancel || should_open {
                DialogSize::Normal
            } else {
                size
            },
        )
    });

    if should_open {
        if let Some(state) = app.pending_parse_modal.take() {
            execute_parse(app, state);
        }
    } else if should_cancel {
        app.pending_parse_modal = None;
    }
}

/// One-line hint under the format chooser explaining how the chosen
/// scope's contents are combined. Helps the user predict what the new
/// tab will look like before they click Open.
fn scope_hint(scope: &ParseScope) -> String {
    octa::i18n::t(match scope {
        ParseScope::Cell { .. } => "dialog.pnt_hint_cell",
        ParseScope::Row { .. } => "dialog.pnt_hint_row",
        ParseScope::Column { .. } => "dialog.pnt_hint_column",
        ParseScope::Table => "dialog.pnt_hint_table",
    })
}

/// Build the input text for the parser based on scope + format, write it
/// to a temp file, and route the temp file through `OctaApp::load_file`.
/// The new tab's source_path is then cleared so the user doesn't
/// accidentally save back to /tmp.
fn execute_parse(app: &mut OctaApp, state: ParseModalState) {
    let (format_name, ext) = PARSE_FORMATS[state.format_idx];

    // Render the bytes to write to the tempfile.
    let body: Vec<u8> = match &state.scope {
        ParseScope::Table => match serialize_active_table(app, ext) {
            Ok(b) => b,
            Err(e) => {
                app.status_message = Some((
                    format!("{}: {}", octa::i18n::t("edit_menu.parse_in_new_tab"), e),
                    std::time::Instant::now(),
                ));
                return;
            }
        },
        _ => {
            // For cell / row / column the cells field is always Some.
            let cells: &[String] = state
                .cells
                .as_deref()
                .expect("non-Table scope must carry cell strings");
            // Plain Text has no schema, so synthesising a 1-col table
            // would just inject a synthetic header line into the output.
            // Pass the cell text through verbatim and let the TextReader
            // render it as raw lines. One column parsed as Markdown is its
            // text too: the Markdown writer puts a data column in a table.
            if ext == "txt" || (ext == "md" && state.headers.len() <= 1) {
                // Plain Text has no schema; emit one line per row. For a
                // multi-column scope, tab-join the cells in each row so the
                // columns stay aligned in the raw output.
                let width = state.headers.len().max(1);
                cells
                    .chunks(width)
                    .map(|row| row.join("\t"))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes()
            } else {
                match build_synthetic_payload(cells, &state.headers, ext) {
                    Ok(b) => b,
                    Err(e) => {
                        app.status_message = Some((
                            octa::i18n::t("gui.action_failed")
                                .replace("{action}", &octa::i18n::t("edit_menu.parse_in_new_tab"))
                                .replace("{error}", &e.to_string()),
                            std::time::Instant::now(),
                        ));
                        return;
                    }
                }
            }
        }
    };

    // Create a NamedTempFile with the right extension so the registry
    // picks the right reader.
    let suffix = format!(".{}", ext);
    let tmp = tempfile::Builder::new()
        .prefix("octa-parse-")
        .suffix(&suffix)
        .tempfile();
    let mut tmp = match tmp {
        Ok(t) => t,
        Err(e) => {
            app.status_message = Some((
                octa::i18n::t("gui.action_failed")
                    .replace("{action}", &octa::i18n::t("edit_menu.parse_in_new_tab"))
                    .replace("{error}", &e.to_string()),
                std::time::Instant::now(),
            ));
            return;
        }
    };
    if let Err(e) = tmp.write_all(&body) {
        app.status_message = Some((
            octa::i18n::t("gui.action_failed")
                .replace("{action}", &octa::i18n::t("edit_menu.parse_in_new_tab"))
                .replace("{error}", &e.to_string()),
            std::time::Instant::now(),
        ));
        return;
    }
    let path = tmp.path().to_path_buf();
    // Hold the temp file alive past load by leaking the handle - the
    // reader may stream from disk, and dropping the handle before the
    // read finishes would delete the file out from under it. The OS
    // cleans `/tmp` on reboot.
    let _ = tmp.keep();

    app.load_file(path);

    // Strip the tempfile path so the new tab acts like an unsaved
    // scratch buffer. Without this, "Save" would silently overwrite a
    // /tmp file the user never asked to keep.
    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        tab.table.source_path = None;
        let label = scope_friendly_name(&state.scope, &state.source_label);
        // Stash a friendly display name. The tab bar's tooltip uses
        // `source_path`, which we just cleared, so this matters less,
        // but the format-line stays informative.
        let parsed = octa::i18n::t("dialog.pnt_parsed_from");
        if let Some(fmt) = tab.table.format_name.as_mut() {
            *fmt = format!("{} ({} {})", format_name, parsed, label);
        } else {
            tab.table.format_name = Some(format!("{} ({} {})", format_name, parsed, label));
        }
    }
}

fn scope_friendly_name(scope: &ParseScope, _fallback: &str) -> String {
    match scope {
        ParseScope::Cell { row, col } => format!("R{}:C{}", row + 1, col + 1),
        ParseScope::Row { row } => {
            octa::i18n::t("gui.scope_row").replace("{n}", &(row + 1).to_string())
        }
        ParseScope::Column { col } => {
            octa::i18n::t("gui.scope_col").replace("{n}", &(col + 1).to_string())
        }
        ParseScope::Table => octa::i18n::t("gui.scope_table"),
    }
}

/// Build the parsed-payload bytes for a Cell / Row / Column scope by
/// constructing a small synthetic `DataTable` and running it through
/// the format-registry writer. This is the same code path Whole-Table
/// scope uses, so headers are preserved consistently across all
/// formats (CSV / TSV: written as the first data row; JSON / JSONL /
/// YAML / TOML / Markdown: written as the object keys / table
/// columns). Plain Text is short-circuited by the caller - it has no
/// schema concept.
///
/// Shapes (all derived by chunking `cells` row-major into rows of
/// `headers.len()` columns):
/// * Cell scope: 1 row × 1 column, header from the source column.
/// * Row scope: 1 row × N columns, headers from the source columns.
/// * Column scope (single): N rows × 1 column.
/// * Column scope (multi): N rows × M columns, headers from the selected columns.
fn build_synthetic_payload(
    cells: &[String],
    headers: &[String],
    ext: &str,
) -> Result<Vec<u8>, String> {
    let width = headers.len().max(1);
    let rows: Vec<Vec<String>> = cells.chunks(width).map(|c| c.to_vec()).collect();
    let table = synthetic_table(headers, rows);
    serialize_table_bytes(&table, ext)
}

/// Build a `DataTable` with the given headers and string-typed rows.
/// All cells go in as `CellValue::String`; the format writers we route
/// through (CSV / TSV / JSON / JSONL / YAML / TOML / Markdown / XML)
/// serialize string cells without complaint.
fn synthetic_table(headers: &[String], rows: Vec<Vec<String>>) -> octa::data::DataTable {
    let columns = headers
        .iter()
        .map(|h| octa::data::ColumnInfo {
            name: h.clone(),
            data_type: "Utf8".to_string(),
        })
        .collect();
    let cell_rows: Vec<Vec<octa::data::CellValue>> = rows
        .into_iter()
        .map(|row| row.into_iter().map(octa::data::CellValue::String).collect())
        .collect();
    octa::data::DataTable {
        columns,
        rows: cell_rows,
        ..octa::data::DataTable::empty()
    }
}

/// Round-trip a `DataTable` to bytes via the format registry's writer.
/// Shared by `build_synthetic_payload` (Cell / Row / Column) and
/// `serialize_active_table` (Table).
fn serialize_table_bytes(table: &octa::data::DataTable, ext: &str) -> Result<Vec<u8>, String> {
    let tmp = tempfile::Builder::new()
        .prefix("octa-parse-src-")
        .suffix(&format!(".{}", ext))
        .tempfile()
        .map_err(|e| e.to_string())?;
    let tmp_path = tmp.path().to_path_buf();
    let registry = octa::formats::FormatRegistry::new();
    let Some(reader) = registry.reader_for_path(&tmp_path) else {
        return Err(octa::i18n::t("gui.no_writer_ext").replace("{ext}", ext));
    };
    if !reader.supports_write() {
        return Err(octa::i18n::t("msg.write_unsupported").replace("{format}", reader.name()));
    }
    reader
        .write_file(&tmp_path, table)
        .map_err(|e| format!("{e:#}"))?;
    std::fs::read(&tmp_path).map_err(|e| e.to_string())
}

/// Serialize the currently active tab's table to bytes in the chosen
/// format. Drives the Table-scope code path. Uses the format registry's
/// writer so this stays in sync with "Save As" semantics.
fn serialize_active_table(app: &mut OctaApp, ext: &str) -> Result<Vec<u8>, String> {
    let tab_idx = app.active_tab;
    let Some(tab) = app.tabs.get_mut(tab_idx) else {
        return Err(octa::i18n::t("errs.no_active_tab"));
    };
    // Apply pending edits so the serialized table matches what the user
    // sees on screen.
    tab.table.apply_edits();
    let table_clone: octa::data::DataTable = tab.table.clone();
    serialize_table_bytes(&table_clone, ext)
}

/// Helper: given a [`ParseScope`] picked from a menu, build the
/// [`ParseModalState`] by extracting the relevant cells out of the
/// active tab. Returns `None` if the scope's coordinates are out of
/// bounds (defensive - shouldn't happen in practice).
pub(crate) fn build_modal_state(tab: &TabState, scope: ParseScope) -> Option<ParseModalState> {
    let table = &tab.table;
    let bdm = octa::data::BinaryDisplayMode::default();
    match scope {
        ParseScope::Cell { row, col } => {
            // If the user has marked several cells (Ctrl+click) and the
            // targeted cell is part of that set, parse the whole block: the
            // bounding grid of selected rows x selected columns, with cells
            // outside the selection left blank. Otherwise fall back to the
            // single targeted cell.
            let selected = &tab.table_state.selected_cells;
            if selected.len() > 1 && selected.contains(&(row, col)) {
                let mut rows: Vec<usize> = selected
                    .iter()
                    .map(|(r, _)| *r)
                    .filter(|r| *r < table.row_count())
                    .collect();
                rows.sort_unstable();
                rows.dedup();
                let mut cols: Vec<usize> = selected
                    .iter()
                    .map(|(_, c)| *c)
                    .filter(|c| *c < table.col_count())
                    .collect();
                cols.sort_unstable();
                cols.dedup();

                let headers: Vec<String> = cols
                    .iter()
                    .map(|c| table.columns[*c].name.clone())
                    .collect();
                let mut cells: Vec<String> = Vec::with_capacity(rows.len() * cols.len());
                for r in &rows {
                    for c in &cols {
                        let text = if selected.contains(&(*r, *c)) {
                            table
                                .get(*r, *c)
                                .map(|v| v.display_with_binary_mode(bdm))
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                        cells.push(text);
                    }
                }
                let label = octa::i18n::t("gui.src_cells")
                    .replace("{n}", &selected.len().to_string())
                    .replace("{rows}", &rows.len().to_string())
                    .replace("{cols}", &cols.len().to_string());
                return Some(ParseModalState::new(scope, label, Some(cells), headers));
            }

            let value = table.get(row, col)?;
            let text = value.display_with_binary_mode(bdm);
            let col_name = table
                .columns
                .get(col)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "value".to_string());
            let label = octa::i18n::t("gui.src_cell")
                .replace("{row}", &(row + 1).to_string())
                .replace("{col}", &(col + 1).to_string())
                .replace("{column}", &col_name);
            Some(ParseModalState::new(
                scope,
                label,
                Some(vec![text]),
                vec![col_name],
            ))
        }
        ParseScope::Row { row } => {
            if row >= table.row_count() {
                return None;
            }
            let cells: Vec<String> = (0..table.col_count())
                .filter_map(|c| table.get(row, c))
                .map(|v| v.display_with_binary_mode(bdm))
                .collect();
            let headers: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
            let label = octa::i18n::t("gui.src_row")
                .replace("{n}", &(row + 1).to_string())
                .replace("{cells}", &cells.len().to_string());
            Some(ParseModalState::new(scope, label, Some(cells), headers))
        }
        ParseScope::Column { col } => {
            if col >= table.col_count() {
                return None;
            }
            // If the user has a multi-column selection that includes the
            // targeted column, parse every selected column instead of just
            // the one. Right-clicking a header outside the selection still
            // parses only that column.
            let selected = &tab.table_state.selected_cols;
            let cols: Vec<usize> = if selected.len() > 1 && selected.contains(&col) {
                let mut cs: Vec<usize> = selected
                    .iter()
                    .copied()
                    .filter(|c| *c < table.col_count())
                    .collect();
                cs.sort_unstable();
                cs
            } else {
                vec![col]
            };

            let headers: Vec<String> = cols
                .iter()
                .map(|c| table.columns[*c].name.clone())
                .collect();
            // Cells captured row-major so `build_synthetic_payload` can
            // chunk them back into N rows x M columns.
            let row_count = table.row_count();
            let mut cells: Vec<String> = Vec::with_capacity(row_count * cols.len());
            for r in 0..row_count {
                for c in &cols {
                    let text = table
                        .get(r, *c)
                        .map(|v| v.display_with_binary_mode(bdm))
                        .unwrap_or_default();
                    cells.push(text);
                }
            }

            let label = if cols.len() == 1 {
                octa::i18n::t("gui.src_column")
                    .replace("{name}", &headers[0])
                    .replace("{cells}", &row_count.to_string())
            } else {
                octa::i18n::t("gui.src_columns")
                    .replace(
                        "{names}",
                        &headers
                            .iter()
                            .map(|h| format!("'{h}'"))
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                    .replace("{rows}", &row_count.to_string())
                    .replace("{cols}", &cols.len().to_string())
            };
            Some(ParseModalState::new(scope, label, Some(cells), headers))
        }
        ParseScope::Table => {
            let label = octa::i18n::t("gui.src_table")
                .replace("{rows}", &table.row_count().to_string())
                .replace("{cols}", &table.col_count().to_string());
            Some(ParseModalState::new(scope, label, None, Vec::new()))
        }
    }
}
