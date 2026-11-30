use crate::data::conditional_format::match_color;
use crate::data::{CellValue, ColumnInfo, DataTable, MarkColor, MarkKey};
use crate::formats::write_options::{TableStyle, WriteOptions, XlsxOptions};
use crate::formats::xlsx_style::{
    XlsxRule, XlsxValidation, map_rule, map_validation, mark_rgb, num_format_code,
};
use crate::formats::{FormatReader, TableInfo};
use anyhow::Result;
use calamine::{Data, Reader, Sheets, open_workbook_auto};
use rust_xlsxwriter::{
    Color, ConditionalFormatBlank, ConditionalFormatCell, ConditionalFormatCellRule,
    ConditionalFormatText, ConditionalFormatTextRule, DataValidation, DataValidationRule,
    ExcelDateTime, Format, Workbook, Worksheet,
};
use std::path::Path;

pub struct ExcelReader;

impl FormatReader for ExcelReader {
    fn name(&self) -> &str {
        "Excel"
    }

    fn extensions(&self) -> &[&str] {
        &["xlsx", "xls", "xlsm", "xlsb", "xlm"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let mut workbook = open_workbook_auto(path)?;
        let sheet_names = workbook.sheet_names().to_vec();
        let Some(first) = sheet_names.first() else {
            return Ok(DataTable::empty());
        };
        let first = first.clone();
        read_sheet(&mut workbook, &first, path)
    }

    /// Each worksheet is exposed as a "table" so the app can open multiple
    /// sheets (see [`FormatReader::opens_all_tables`]). Columns are reported
    /// from the header row only - a cheap, header-accurate listing without
    /// scanning every cell for type refinement.
    fn list_tables(&self, path: &Path) -> Result<Option<Vec<TableInfo>>> {
        let mut workbook = open_workbook_auto(path)?;
        let sheet_names = workbook.sheet_names().to_vec();
        if sheet_names.is_empty() {
            return Ok(None);
        }
        let mut tables = Vec::with_capacity(sheet_names.len());
        for name in &sheet_names {
            let (columns, row_count) = match workbook.worksheet_range(name) {
                Ok(range) => (
                    range.rows().next().map(header_columns).unwrap_or_default(),
                    range.height().saturating_sub(1),
                ),
                Err(_) => (Vec::new(), 0),
            };
            tables.push(TableInfo {
                name: name.clone(),
                schema: None,
                columns,
                row_count: Some(row_count),
            });
        }
        Ok(Some(tables))
    }

    fn read_table(&self, path: &Path, table: &str) -> Result<DataTable> {
        let mut workbook = open_workbook_auto(path)?;
        read_sheet(&mut workbook, table, path)
    }

    /// Just the sheet names, from the workbook's index: the listing above
    /// reads every sheet to its last row to count the rows.
    fn table_names(&self, path: &Path) -> Result<Option<Vec<String>>> {
        let names = open_workbook_auto(path)?.sheet_names();
        Ok((!names.is_empty()).then_some(names))
    }

    /// Every sheet from one open of the workbook. Each open reads the text
    /// all sheets share and the styles, which in a large workbook takes about
    /// as long as reading a sheet.
    fn read_tables(&self, path: &Path, names: &[String]) -> Vec<Result<DataTable>> {
        match open_workbook_auto(path) {
            Ok(mut workbook) => names
                .iter()
                .map(|name| read_sheet(&mut workbook, name, path))
                .collect(),
            Err(e) => {
                let e = anyhow::Error::from(e);
                names
                    .iter()
                    .map(|_| Err(anyhow::anyhow!("{e:#}")))
                    .collect()
            }
        }
    }

    fn opens_all_tables(&self) -> bool {
        true
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        write_excel_styled(path, table, None)
    }

    fn write_file_with_options(
        &self,
        path: &Path,
        table: &DataTable,
        opts: &WriteOptions,
    ) -> Result<()> {
        // Always hand the writer the view: `TableStyle::formatting` decides
        // whether the decoration comes with it, while column widths and
        // validation travel on every save. A caller that set the option but
        // built the style without the flag (the CLI, an older call site) still
        // gets what it asked for.
        let adjusted = opts.style.as_ref().map(|s| TableStyle {
            formatting: s.formatting || opts.xlsx.include_formatting,
            ..s.clone()
        });
        let style = adjusted.as_ref();
        write_workbook_with(path, &[("Sheet1".to_string(), table, style)], &opts.xlsx)
    }
}

/// Name a header cell, falling back to `Column{n}` for empty / non-text cells.
fn header_cell_name(cell: &Data, idx: usize) -> String {
    match cell {
        Data::String(s) => s.clone(),
        Data::Float(f) => format!("{}", f),
        Data::Int(i) => format!("{}", i),
        Data::Bool(b) => format!("{}", b),
        _ => format!("Column{}", idx + 1),
    }
}

/// Column names from a header row, `Column{n}` where a cell gives none.
fn header_columns(header: &[Data]) -> Vec<ColumnInfo> {
    header
        .iter()
        .enumerate()
        .map(|(i, cell)| ColumnInfo {
            name: header_cell_name(cell, i),
            data_type: "Utf8".to_string(),
        })
        .collect()
}

/// One spreadsheet cell as a table cell, taking its text rather than copying it.
fn cell_value(cell: Data) -> CellValue {
    match cell {
        Data::Empty => CellValue::Null,
        Data::String(s) => CellValue::String(s),
        Data::Float(f) => CellValue::Float(f),
        Data::Int(i) => CellValue::Int(i),
        Data::Bool(b) => CellValue::Bool(b),
        // Excel stores a double, so 14:30:00 comes back as 0.6041666...;
        // rounding the fraction of a day to the millisecond restores it.
        Data::DateTime(dt) if dt.is_duration() => {
            CellValue::Duration(day_fraction_to_nanos(dt.as_f64()))
        }
        // A time-only cell is a serial below 1 (the date part is
        // Excel's day zero); nobody stores a real 1899-12-30 datetime.
        Data::DateTime(dt) if (0.0..1.0).contains(&dt.as_f64()) => {
            CellValue::Time(day_fraction_to_nanos(dt.as_f64()))
        }
        Data::DateTime(dt) => CellValue::DateTime(format!("{}", dt)),
        Data::DateTimeIso(s) => CellValue::DateTime(s),
        Data::DurationIso(s) => crate::data::times::parse_duration(&s)
            .map_or_else(|| CellValue::String(s), CellValue::Duration),
        Data::Error(e) => CellValue::String(format!("#ERR: {:?}", e)),
    }
}

/// Formulas keyed by the table's own `(row, col)`.
type FormulaMap = std::collections::HashMap<(usize, usize), String>;

/// A sheet as the table needs it: the columns named by its first row that
/// holds a value, the rows below that one, and the formulas behind their
/// cells. `None` for a sheet without a single value.
type SheetCells = Option<(Vec<ColumnInfo>, Vec<Vec<CellValue>>, FormulaMap)>;

/// Read a single worksheet by name into a `DataTable`.
fn read_sheet(
    workbook: &mut Sheets<std::io::BufReader<std::fs::File>>,
    sheet: &str,
    path: &Path,
) -> Result<DataTable> {
    // An `.xlsx` or `.xlsm` keeps each formula beside its value in the
    // sheet's XML, so one pass reads both. Should that pass fail (a formula
    // calamine cannot expand stops it), the sheet is read again the way the
    // other formats are, where a formula never keeps the values from opening.
    let one_pass = match workbook {
        Sheets::Xlsx(book) => read_xlsx_cells(book, sheet).ok(),
        _ => None,
    };
    let cells = match one_pass {
        Some(cells) => cells,
        None => read_cells_twice(workbook, sheet)?,
    };
    let Some((columns, mut rows, formulas)) = cells else {
        return Ok(DataTable::empty());
    };

    // Refine column types based on data
    let mut final_columns = columns;
    for (col_idx, col) in final_columns.iter_mut().enumerate() {
        let mut has_int = false;
        let mut has_float = false;
        let mut has_bool = false;
        let mut has_datetime = false;
        let mut has_string = false;
        let mut has_time = false;
        let mut has_duration = false;

        for row in &rows {
            match row.get(col_idx) {
                Some(CellValue::Time(_)) => has_time = true,
                Some(CellValue::Duration(_)) => has_duration = true,
                Some(CellValue::Int(_)) => has_int = true,
                Some(CellValue::Float(_)) => has_float = true,
                Some(CellValue::Bool(_)) => has_bool = true,
                Some(CellValue::DateTime(_)) => has_datetime = true,
                Some(CellValue::String(_)) => has_string = true,
                _ => {}
            }
        }

        let only_times = (has_time || has_duration)
            && !(has_string || has_datetime || has_float || has_int || has_bool);
        // A column mixing clock times and durations is a Duration column.
        if only_times && has_time && has_duration {
            for row in &mut rows {
                if let Some(CellValue::Time(ns)) = row.get(col_idx).cloned() {
                    row[col_idx] = CellValue::Duration(ns);
                }
            }
        }

        col.data_type = if only_times {
            let kind = if has_duration {
                crate::data::times::TimeKind::Duration
            } else {
                crate::data::times::TimeKind::Time
            };
            let nanos = rows.iter().filter_map(|r| r.get(col_idx)).any(
                |c| matches!(c, CellValue::Time(n) | CellValue::Duration(n) if n % 1_000 != 0),
            );
            kind.data_type(nanos).to_string()
        } else if has_string {
            "Utf8".to_string()
        } else if has_datetime {
            "Timestamp(Microsecond, None)".to_string()
        } else if has_float {
            "Float64".to_string()
        } else if has_int {
            "Int64".to_string()
        } else if has_bool {
            "Boolean".to_string()
        } else {
            "Utf8".to_string()
        };
    }

    Ok(DataTable {
        columns: final_columns,
        rows,
        source_path: Some(path.to_string_lossy().to_string()),
        format_name: Some("Excel".to_string()),
        formulas,
        ..DataTable::empty()
    })
}

/// Values and formulas of an `.xlsx` sheet from one pass over its XML.
///
/// The formulas go straight into the map. The two-pass read below gets them
/// as a grid spanning every cell from the first formula to the last, so a
/// sheet with totals in column A and in column Z holds 26 strings a row for
/// two formulas. The values skip that grid too: they are placed in the rows
/// directly, where calamine would build its own grid of the sheet first.
fn read_xlsx_cells(
    book: &mut calamine::Xlsx<std::io::BufReader<std::fs::File>>,
    sheet: &str,
) -> Result<SheetCells> {
    let mut reader = book.worksheet_cells_reader(sheet)?;
    let mut values = Vec::new();
    let mut formulas = Vec::new();
    while let Some(cell) = reader.next_cell_with_formula()? {
        if let Some(text) = cell.formula.filter(|t| !t.is_empty()) {
            formulas.push((cell.pos, text));
        }
        // Empty cells are left out, as calamine's own value range leaves them
        // out: the first row holding a value is the header.
        if !matches!(cell.value, calamine::DataRef::Empty) {
            values.push((cell.pos, Data::from(cell.value)));
        }
    }
    if values.is_empty() {
        return Ok(None);
    }
    let (mut top, mut bottom, mut left, mut right) = (u32::MAX, 0, u32::MAX, 0);
    for &((row, col), _) in &values {
        top = top.min(row);
        bottom = bottom.max(row);
        left = left.min(col);
        right = right.max(col);
    }
    let width = (right - left) as usize + 1;
    let mut header = vec![Data::Empty; width];
    let mut rows = vec![vec![CellValue::Null; width]; (bottom - top) as usize];
    for ((row, col), value) in values {
        let col = (col - left) as usize;
        match (row - top).checked_sub(1) {
            None => header[col] = value,
            Some(row) => rows[row as usize][col] = cell_value(value),
        }
    }
    let formulas = place_formulas(
        formulas
            .iter()
            .map(|((row, col), text)| ((*row as usize, *col as usize), text.as_str())),
        (top as usize, left as usize),
        rows.len(),
        width,
    );
    Ok(Some((header_columns(&header), rows, formulas)))
}

/// Values, then formulas, in two reads of the sheet: all that `.xls`, `.xlsb`
/// and `.ods` offer, and the fallback for an `.xlsx`. The formulas are
/// best-effort: a sheet with none is the normal case, and the older `.xls`
/// path does not always carry them. A workbook must not fail to open because
/// its formulas could not be read.
fn read_cells_twice(
    workbook: &mut Sheets<std::io::BufReader<std::fs::File>>,
    sheet: &str,
) -> Result<SheetCells> {
    let mut range = workbook
        .worksheet_range(sheet)
        .map_err(|e| anyhow::anyhow!("Failed to read sheet: {}", e))?;
    let formula_range = workbook.worksheet_formula(sheet).ok();
    let (Some((top, left)), Some(header)) = (range.start(), range.rows().next()) else {
        return Ok(None);
    };
    let columns = header_columns(header);
    let rows: Vec<Vec<CellValue>> = (1..range.height())
        .map(|row| {
            range[row]
                .iter_mut()
                .map(|cell| cell_value(std::mem::take(cell)))
                .collect()
        })
        .collect();
    let formulas = match formula_range.as_ref().map(|f| (f, f.start())) {
        Some((f, Some((f_top, f_left)))) => place_formulas(
            f.used_cells().map(|(row, col, text)| {
                ((f_top as usize + row, f_left as usize + col), text.as_str())
            }),
            (top as usize, left as usize),
            rows.len(),
            columns.len(),
        ),
        _ => FormulaMap::new(),
    };
    Ok(Some((columns, rows, formulas)))
}

/// Key formulas, given at their sheet positions, by the table's own
/// `(row, col)`. `origin` is the sheet position of the header's first cell,
/// so the table's first row is the one below it. A formula outside the
/// table's `rows` x `cols` is dropped.
fn place_formulas<'a>(
    formulas: impl Iterator<Item = ((usize, usize), &'a str)>,
    origin: (usize, usize),
    rows: usize,
    cols: usize,
) -> FormulaMap {
    formulas
        .filter(|(_, text)| !text.is_empty())
        .filter_map(|((sheet_row, sheet_col), text)| {
            let row = sheet_row.checked_sub(origin.0 + 1)?;
            let col = sheet_col.checked_sub(origin.1)?;
            // Stored without one; shown and written back with one, the way a
            // spreadsheet spells it.
            (row < rows && col < cols).then(|| ((row, col), format!("={text}")))
        })
        .collect()
}

/// Resolve the background colour of one cell, in the same precedence the grid
/// uses: an explicit mark beats a conditional colour, and cell beats row beats
/// column. `match_color` is the single source of truth for what a rule means,
/// so a baked colour cannot drift from what the screen shows.
fn cell_fill(
    table: &DataTable,
    style: Option<&TableStyle>,
    baked: &[usize],
    row: usize,
    col: usize,
) -> Option<MarkColor> {
    // No style, or a style whose decoration is switched off: nothing from the
    // presentation layer travels, including manual marks. Checking marks
    // unconditionally here would let them leak into a plain save, which is
    // exactly the byte-for-byte-unchanged guarantee `write_excel_styled`
    // documents.
    let style = style.filter(|s| s.formatting)?;
    table
        .marks
        .get(&MarkKey::Cell(row, col))
        .or_else(|| table.marks.get(&MarkKey::Row(row)))
        .or_else(|| table.marks.get(&MarkKey::Column(col)))
        .copied()
        .or_else(|| {
            if baked.is_empty() {
                return None;
            }
            let text = table
                .get(row, col)
                .map(|c| c.to_string())
                .unwrap_or_default();
            let rules: Vec<_> = baked
                .iter()
                .map(|i| style.conditional[*i].clone())
                .collect();
            match_color(&rules, col, &text)
        })
}

/// Write a workbook, optionally carrying the tab's presentation.
///
/// `style: None` reproduces byte for byte what Octa wrote before this feature
/// existed, which is what `plain_save_is_unchanged_by_the_feature` pins.
/// Write one workbook, one worksheet per entry.
///
/// The single-table `write_file` path is a one-element call into this, so
/// there is one writer rather than two that can drift apart: everything the
/// styling export does (marks, conditional colours, frozen columns, number
/// formats) applies per sheet with no extra code.
pub fn write_workbook(
    path: &Path,
    sheets: &[(String, &DataTable, Option<&TableStyle>)],
) -> Result<()> {
    write_workbook_with(path, sheets, &XlsxOptions::default())
}

/// As [`write_workbook`], with the writer knobs the save path has in its hand:
/// formulas instead of values, document properties, and the Excel table object.
///
/// A separate entry rather than a parameter on the one above: only the save
/// path that has `WriteOptions` can answer those questions, and every other
/// caller (the CLI's workbook action, the MCP tool, the Workbook dialog) wants
/// today's behaviour, which is the defaults.
pub fn write_workbook_with(
    path: &Path,
    sheets: &[(String, &DataTable, Option<&TableStyle>)],
    opts: &XlsxOptions,
) -> Result<()> {
    if sheets.is_empty() {
        anyhow::bail!("a workbook needs at least one sheet");
    }
    let mut workbook = Workbook::new();
    if opts.document_properties {
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Octa export");
        workbook.set_properties(
            &rust_xlsxwriter::DocProperties::new()
                .set_title(title)
                .set_author("Octa"),
        );
    }
    let mut taken: Vec<String> = Vec::new();
    for (name, table, style) in sheets {
        let sheet_name = crate::formats::xlsx_style::sanitize_sheet_name(name, &mut taken);
        // A very large sheet is streamed to a temp file rather than held in
        // memory. Nothing the user can see changes; the writer already emits
        // rows in order and never revisits one, which is all the mode asks.
        let streamed = table.row_count() >= CONSTANT_MEMORY_ROWS;
        let worksheet = if streamed {
            workbook.add_worksheet_with_constant_memory()?
        } else {
            workbook.add_worksheet()
        };
        worksheet.set_name(&sheet_name)?;
        write_sheet(worksheet, table, *style, opts, streamed)?;
    }
    workbook.save(path)?;
    Ok(())
}

fn write_excel_styled(path: &Path, table: &DataTable, style: Option<&TableStyle>) -> Result<()> {
    write_workbook(path, &[("Sheet1".to_string(), table, style)])
}

/// Write one table into an already-created worksheet.
/// Row count past which a sheet is written in `rust_xlsxwriter`'s constant
/// memory mode. Excel's own ceiling is 1,048,576 rows, so this covers the top
/// half of what a workbook can hold at all.
const CONSTANT_MEMORY_ROWS: usize = 500_000;

fn write_sheet(
    worksheet: &mut Worksheet,
    table: &DataTable,
    style: Option<&TableStyle>,
    opts: &XlsxOptions,
    streamed: bool,
) -> Result<()> {
    let preserve_formulas = opts.preserve_formulas;
    // The first rule that cannot live natively in Excel decides a partition,
    // not just its own fate. In Excel a live conditional-format rule always
    // overrides a cell's direct fill, with no notion of Octa's list ordering
    // between the two mechanisms, so baking only the individually
    // unrepresentable rules would let a later live rule repaint a cell an
    // earlier baked rule was meant to win. Baking that rule and every rule
    // after it keeps the on-screen order and the exported file in agreement:
    // - a live rule ahead of every bake wins both on screen (it is earlier in
    //   the list) and in Excel (a live rule overrides the base fill);
    // - a baked rule can then only be overridden in Excel by a live rule that
    //   precedes it, which is the same rule that would have won on screen;
    // - a rule after the first bake must also bake, since staying live could
    //   let it override an earlier baked rule that should have won.
    // The common case, no rule needs baking at all, leaves `bake_from` `None`
    // and every rule below exports as a live Excel rule.
    let bake_from: Option<usize> = style.filter(|s| s.formatting).and_then(|s| {
        s.conditional
            .iter()
            .position(|r| map_rule(r) == XlsxRule::Bake)
    });
    let baked: Vec<usize> = match (style.filter(|s| s.formatting), bake_from) {
        (Some(s), Some(from)) => (from..s.conditional.len()).collect(),
        _ => Vec::new(),
    };

    // One Format per distinct (fill, number-format) pair. A 100k-row coloured
    // table must not allocate 100k formats.
    let mut cache: std::collections::HashMap<(Option<MarkColor>, String), Format> =
        std::collections::HashMap::new();

    // A bold header, column widths and an autofilter are what anyone opening
    // the file expects of a table, so they are written for every save rather
    // than hidden behind the formatting switch.
    let header_format = Format::new().set_bold();
    for (col_idx, col) in table.columns.iter().enumerate() {
        worksheet.write_string_with_format(0, col_idx as u16, &col.name, &header_format)?;
    }

    // How many hyperlinks this sheet has spent, against Excel's own ceiling.
    let mut links = 0usize;

    for row_idx in 0..table.row_count() {
        let xlsx_row = (row_idx + 1) as u32;
        for col_idx in 0..table.col_count() {
            let Some(cell) = table.get(row_idx, col_idx) else {
                continue;
            };
            let fill = cell_fill(table, style, &baked, row_idx, col_idx);
            let mut code = style
                .filter(|s| s.formatting)
                .and_then(|s| s.number_formats.get(&col_idx))
                .map(|f| num_format_code(f, true))
                .unwrap_or_default();
            if code.is_empty() {
                // A date with no column format of its own still needs one, or
                // the cell shows the serial number behind the date.
                code = implicit_date_format(cell).to_string();
            }

            let format = if fill.is_none() && code.is_empty() {
                None
            } else {
                Some(
                    cache
                        .entry((fill, code.clone()))
                        .or_insert_with(|| {
                            let mut f = Format::new();
                            if let Some(c) = fill {
                                f = f.set_background_color(Color::RGB(mark_rgb(c)));
                            }
                            if !code.is_empty() {
                                f = f.set_num_format(&code);
                            }
                            f
                        })
                        .clone(),
                )
            };

            // A formula, when the user asked for one and the cell still has
            // one to give. `DataTable::formula` is the gate: an edited cell and
            // a restructured table both answer `None`, so what lands here is
            // only ever a formula that still means what it says.
            match table
                .formula(row_idx, col_idx)
                .filter(|_| preserve_formulas)
            {
                Some(f) => {
                    // Carry the value Octa is showing as the formula's cached
                    // result. Without it the file says `0` until something
                    // recalculates it, and a tool that reads the workbook
                    // without evaluating formulas would see that zero.
                    let formula = rust_xlsxwriter::Formula::new(f).set_result(cell.to_string());
                    match format.as_ref() {
                        Some(fmt) => {
                            worksheet.write_formula_with_format(
                                xlsx_row,
                                col_idx as u16,
                                formula,
                                fmt,
                            )?;
                        }
                        None => {
                            worksheet.write_formula(xlsx_row, col_idx as u16, formula)?;
                        }
                    }
                }
                // A cell holding a bare web address is written as a link, so
                // it is clickable in Excel as it is in Octa. Past Excel's own
                // per-sheet ceiling the rest stay plain strings: over it Excel
                // refuses to open the file.
                None if is_web_url(cell) && links < MAX_HYPERLINKS => {
                    links += 1;
                    match format.as_ref() {
                        Some(fmt) => {
                            worksheet.write_url_with_format(
                                xlsx_row,
                                col_idx as u16,
                                cell.to_string().trim(),
                                fmt,
                            )?;
                        }
                        None => {
                            worksheet.write_url(
                                xlsx_row,
                                col_idx as u16,
                                cell.to_string().trim(),
                            )?;
                        }
                    }
                }
                None => write_cell(worksheet, xlsx_row, col_idx as u16, cell, format.as_ref())?,
            }
        }
    }

    apply_widths(worksheet, table, style, !streamed)?;
    if table.col_count() > 0 {
        let last_row = table.row_count() as u32;
        let last_col = (table.col_count() - 1) as u16;
        if opts.as_table {
            // An Excel table object brings its own filter row, so it replaces
            // the autofilter rather than sitting on top of it. Its header cells
            // come from the table's own column names.
            let columns: Vec<rust_xlsxwriter::TableColumn> = table
                .columns
                .iter()
                .map(|c| rust_xlsxwriter::TableColumn::new().set_header(&c.name))
                .collect();
            let excel_table = rust_xlsxwriter::Table::new().set_columns(&columns);
            worksheet.add_table(0, 0, last_row, last_col, &excel_table)?;
        } else {
            worksheet.autofilter(0, 0, last_row, last_col)?;
        }
    }

    if let Some(style) = style {
        if style.formatting {
            apply_freeze(worksheet, style)?;
            apply_conditional(worksheet, table, style, bake_from)?;
        }
        apply_validation(worksheet, table, style)?;
    }

    Ok(())
}

/// Excel number formats for a date column that carries no format of its own.
/// Without one the cell holds a serial number and Excel shows `45678`.
const DATE_FORMAT: &str = "yyyy-mm-dd";
const DATETIME_FORMAT: &str = "yyyy-mm-dd hh:mm:ss";
const TIME_FORMAT: &str = "hh:mm:ss";
const DURATION_FORMAT: &str = "[h]:mm:ss";

/// Fraction of a day (Excel's serial unit) to nanoseconds, rounded to the
/// millisecond because a double cannot hold finer than that reliably.
fn day_fraction_to_nanos(f: f64) -> i64 {
    ((f * 86_400_000.0).round() as i64) * 1_000_000
}

/// Excel's hard limit on hyperlinks in one worksheet. Past it Excel refuses to
/// open the file at all, so the writer falls back to plain strings.
// ponytail: a flat cap with a plain-text fallback. Splitting the overflow
// across sheets would be the upgrade, and nobody has asked for it.
const MAX_HYPERLINKS: usize = 65_530;

/// The number format a date cell needs when its column has none. Empty for
/// every other value, which leaves the existing format decision untouched.
fn implicit_date_format(cell: &CellValue) -> &'static str {
    match cell {
        CellValue::Date(_) => DATE_FORMAT,
        CellValue::DateTime(_) => DATETIME_FORMAT,
        CellValue::Time(_) => TIME_FORMAT,
        CellValue::Duration(ns) if *ns >= 0 => DURATION_FORMAT,
        _ => "",
    }
}

/// Whether a string cell should be written as a clickable link.
fn is_web_url(cell: &CellValue) -> bool {
    match cell {
        CellValue::String(s) => {
            let s = s.trim();
            (s.starts_with("http://") || s.starts_with("https://"))
                && !s.contains(char::is_whitespace)
        }
        _ => false,
    }
}

fn write_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &CellValue,
    format: Option<&Format>,
) -> Result<()> {
    match (cell, format) {
        (CellValue::Null, _) => {}
        // A date must reach Excel as a date, or it sorts and filters as text.
        // A value that does not parse falls back to a string rather than
        // failing the save: one junk value in a date column must not cost the
        // user the whole file.
        (CellValue::Date(s) | CellValue::DateTime(s), _) => {
            match (ExcelDateTime::parse_from_str(s), format) {
                (Ok(dt), Some(f)) => {
                    worksheet.write_datetime_with_format(row, col, &dt, f)?;
                }
                (Ok(dt), None) => {
                    worksheet.write_datetime(row, col, &dt)?;
                }
                (Err(_), Some(f)) => {
                    worksheet.write_string_with_format(row, col, s, f)?;
                }
                (Err(_), None) => {
                    worksheet.write_string(row, col, s)?;
                }
            }
        }
        // Excel's 1900 date system cannot show a negative time, so a
        // negative duration goes out as its text (documented).
        (CellValue::Duration(ns), f) if *ns < 0 => match f {
            Some(f) => worksheet
                .write_string_with_format(row, col, cell.to_string(), f)
                .map(|_| ())?,
            None => worksheet
                .write_string(row, col, cell.to_string())
                .map(|_| ())?,
        },
        (CellValue::Time(ns) | CellValue::Duration(ns), f) => {
            let days = *ns as f64 / crate::data::times::NANOS_PER_DAY as f64;
            match f {
                Some(f) => worksheet.write_number_with_format(row, col, days, f)?,
                None => worksheet.write_number(row, col, days)?,
            };
        }
        (CellValue::Int(i), Some(f)) => {
            worksheet.write_number_with_format(row, col, *i as f64, f)?;
        }
        (CellValue::Int(i), None) => {
            worksheet.write_number(row, col, *i as f64)?;
        }
        (CellValue::Float(v), Some(f)) => {
            worksheet.write_number_with_format(row, col, *v, f)?;
        }
        (CellValue::Float(v), None) => {
            worksheet.write_number(row, col, *v)?;
        }
        (CellValue::Bool(b), Some(f)) => {
            worksheet.write_boolean_with_format(row, col, *b, f)?;
        }
        (CellValue::Bool(b), None) => {
            worksheet.write_boolean(row, col, *b)?;
        }
        (other, Some(f)) => {
            worksheet.write_string_with_format(row, col, other.to_string(), f)?;
        }
        (other, None) => {
            worksheet.write_string(row, col, other.to_string())?;
        }
    }
    Ok(())
}

/// Export the tab's validation rules as real Excel data validation, so the
/// workbook rejects bad input instead of only colouring it red in Octa.
///
/// The mapping decisions live in `xlsx_style::map_validation`; a rule it
/// cannot express returns `None` and is skipped here.
fn apply_validation(
    worksheet: &mut Worksheet,
    table: &DataTable,
    style: &TableStyle,
) -> Result<()> {
    if table.row_count() == 0 || table.col_count() == 0 {
        return Ok(());
    }
    let last_row = table.row_count() as u32;
    for rule in &style.validation {
        let Some(mapped) = map_validation(rule) else {
            continue;
        };
        // A rule with no column named applies to all of them.
        let (first_col, last_col) = match rule.column {
            Some(c) if c < table.col_count() => (c as u16, c as u16),
            Some(_) => continue,
            None => (0, (table.col_count() - 1) as u16),
        };
        let validation = match mapped {
            XlsxValidation::Decimal { min, max } => {
                // Octa's bounds on a time column are seconds; Excel holds a
                // time or duration as a fraction of a day.
                let per = match rule.column {
                    Some(c)
                        if crate::data::times::TimeKind::of_type(&table.columns[c].data_type)
                            .is_some() =>
                    {
                        86_400.0
                    }
                    _ => 1.0,
                };
                let (min, max) = (min.map(|v| v / per), max.map(|v| v / per));
                let dv = DataValidation::new();
                match (min, max) {
                    (Some(lo), Some(hi)) => {
                        dv.allow_decimal_number(DataValidationRule::Between(lo, hi))
                    }
                    (Some(lo), None) => {
                        dv.allow_decimal_number(DataValidationRule::GreaterThanOrEqualTo(lo))
                    }
                    (None, Some(hi)) => {
                        dv.allow_decimal_number(DataValidationRule::LessThanOrEqualTo(hi))
                    }
                    // `map_validation` never returns this shape.
                    (None, None) => continue,
                }
            }
            XlsxValidation::MaxLength(n) => {
                DataValidation::new().allow_text_length(DataValidationRule::LessThanOrEqualTo(n))
            }
            // Length above zero with blanks no longer ignored is exactly
            // "must not be empty", and Excel checks LEN() on numbers too.
            XlsxValidation::NotBlank => DataValidation::new()
                .allow_text_length(DataValidationRule::GreaterThan(0))
                .ignore_blank(false),
        };
        // Row 0 is the header, so validation starts at the first data row.
        worksheet.add_data_validation(1, first_col, last_row, last_col, &validation)?;
    }
    Ok(())
}

/// Column widths: the ones the user set on screen when the save carries a
/// style, otherwise Excel's own autofit. Either way the columns are readable
/// on opening, which a default-width sheet of long strings is not.
fn apply_widths(
    worksheet: &mut Worksheet,
    table: &DataTable,
    style: Option<&TableStyle>,
    allow_autofit: bool,
) -> Result<()> {
    let widths = style.map(|s| s.col_widths.as_slice()).unwrap_or(&[]);
    if widths.is_empty() {
        // A streamed sheet no longer holds the cells autofit would measure -
        // it would size every column from the last row alone. Excel's default
        // width is the honest answer there, and it is what Octa wrote before
        // widths existed at all.
        if allow_autofit {
            worksheet.autofit();
        }
        return Ok(());
    }
    for col_idx in 0..table.col_count() {
        // A column the view never sized keeps Excel's default rather than
        // being squeezed to zero.
        if let Some(&w) = widths.get(col_idx)
            && w > 0.0
        {
            worksheet.set_column_width_pixels(col_idx as u16, w as u32)?;
        }
    }
    Ok(())
}

/// Freeze the header row, plus the frozen band when the view has one. A
/// spreadsheet whose header scrolls away is not what the user was looking at.
///
/// Guarded on `frozen_cols > 0`: a zero-column freeze split still freezes the
/// header row alone, which does not require this to run at all, and keeping
/// the guard means a table with no frozen columns emits no `<pane>` element
/// it does not need.
fn apply_freeze(worksheet: &mut Worksheet, style: &TableStyle) -> Result<()> {
    if style.frozen_cols > 0 {
        worksheet.set_freeze_panes(1, style.frozen_cols as u16)?;
    }
    Ok(())
}

fn apply_conditional(
    worksheet: &mut Worksheet,
    table: &DataTable,
    style: &TableStyle,
    bake_from: Option<usize>,
) -> Result<()> {
    let last_row = table.row_count() as u32; // header occupies row 0
    let last_col = table.col_count().saturating_sub(1) as u16;
    if last_row == 0 || table.col_count() == 0 {
        return Ok(());
    }

    for (i, rule) in style.conditional.iter().enumerate() {
        if bake_from.is_some_and(|from| i >= from) {
            // Baked instead: see the partition comment in write_excel_styled.
            continue;
        }
        let (first_col, final_col) = match rule.column {
            Some(c) if c < table.col_count() => (c as u16, c as u16),
            Some(_) => continue, // stale index, the column is gone
            None => (0, last_col),
        };
        let fmt = Format::new().set_background_color(Color::RGB(mark_rgb(rule.color)));

        match map_rule(rule) {
            // Unreachable: bake_from is the position of the first Bake rule,
            // so nothing before it maps to Bake. Kept so the match stays
            // exhaustive over XlsxRule.
            XlsxRule::Bake => continue,
            XlsxRule::Blank { inverted } => {
                let mut cf = ConditionalFormatBlank::new();
                if inverted {
                    cf = cf.invert();
                }
                worksheet.add_conditional_format(
                    1,
                    first_col,
                    last_row,
                    final_col,
                    &cf.set_format(fmt),
                )?;
            }
            XlsxRule::Text { contains, needle } => {
                let cf = ConditionalFormatText::new()
                    .set_rule(if contains {
                        ConditionalFormatTextRule::Contains(needle)
                    } else {
                        ConditionalFormatTextRule::DoesNotContain(needle)
                    })
                    .set_format(fmt);
                worksheet.add_conditional_format(1, first_col, last_row, final_col, &cf)?;
            }
            XlsxRule::Cell { op, numeric, text } => {
                let cf = match numeric {
                    Some(n) => ConditionalFormatCell::new().set_rule(numeric_rule(op, n)),
                    None => ConditionalFormatCell::new().set_rule(text_rule(op, text)),
                };
                worksheet.add_conditional_format(
                    1,
                    first_col,
                    last_row,
                    final_col,
                    &cf.set_format(fmt),
                )?;
            }
        }
    }
    Ok(())
}

fn numeric_rule(
    op: crate::data::conditional_format::CondOp,
    n: f64,
) -> ConditionalFormatCellRule<f64> {
    use crate::data::conditional_format::CondOp as O;
    match op {
        O::Eq => ConditionalFormatCellRule::EqualTo(n),
        O::Ne => ConditionalFormatCellRule::NotEqualTo(n),
        O::Gt => ConditionalFormatCellRule::GreaterThan(n),
        O::Ge => ConditionalFormatCellRule::GreaterThanOrEqualTo(n),
        O::Lt => ConditionalFormatCellRule::LessThan(n),
        O::Le => ConditionalFormatCellRule::LessThanOrEqualTo(n),
        // map_rule never routes these here.
        O::Contains | O::NotContains | O::Empty | O::NotEmpty => {
            ConditionalFormatCellRule::EqualTo(n)
        }
    }
}

fn text_rule(
    op: crate::data::conditional_format::CondOp,
    text: String,
) -> ConditionalFormatCellRule<String> {
    use crate::data::conditional_format::CondOp as O;
    match op {
        O::Ne => ConditionalFormatCellRule::NotEqualTo(text),
        // map_rule only routes Eq / Ne here.
        _ => ConditionalFormatCellRule::EqualTo(text),
    }
}

#[cfg(test)]
#[path = "excel_reader_tests.rs"]
mod tests;
