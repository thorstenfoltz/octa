use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use crate::formats::charset::{EncodingWriter, Fitter};
use crate::formats::damage::Damage;
use anyhow::{Context, Result};
use std::path::Path;

pub struct CsvReader;

impl FormatReader for CsvReader {
    fn name(&self) -> &str {
        "CSV"
    }

    fn extensions(&self) -> &[&str] {
        &["csv"]
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        read_delimited_auto(path, None, "CSV", None)
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        write_delimited(path, b',', table)
    }

    fn write_file_with_options(
        &self,
        path: &Path,
        table: &DataTable,
        opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<()> {
        write_delimited_with(path, table, &opts.csv, b',')
    }
}

pub struct TsvReader;

impl FormatReader for TsvReader {
    fn name(&self) -> &str {
        "TSV"
    }

    fn extensions(&self) -> &[&str] {
        &["tsv", "tab"]
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        read_delimited_auto(path, Some(b'\t'), "TSV", None)
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        write_delimited(path, b'\t', table)
    }

    fn write_file_with_options(
        &self,
        path: &Path,
        table: &DataTable,
        opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<()> {
        write_delimited_with(path, table, &opts.csv, b'\t')
    }
}

/// Auto-detect the delimiter of a CSV file from its first lines. Reads at
/// most 1 MB, so a multi-gigabyte file costs what a small one does.
pub fn detect_delimiter(path: &Path) -> Option<u8> {
    use crate::data::encoding::SNIFF_BYTES;
    let raw = read_prefix(path, SNIFF_BYTES)?;
    // A UTF-16 file has a NUL beside every delimiter: decode it first.
    let enc = crate::data::encoding::sniff(&raw);
    let mut text = if enc == encoding_rs::UTF_8 {
        String::from_utf8_lossy(&raw).into_owned()
    } else {
        enc.decode(&raw).0.into_owned()
    };
    // A full buffer most likely cut the last line short, and a short line
    // would break the consistency check below: leave it out.
    let cut = raw.len() == SNIFF_BYTES;
    if cut && let Some(at) = text.rfind('\n') {
        text.truncate(at);
    }
    detect_in(&text, cut)
}

/// The delimiter the first 20 records agree on.
///
/// Per candidate, `C` is its most common non-zero count per record. From
/// the first record holding `C` on, every record must hold `C` or none;
/// records **before** it may hold fewer, which is what a title block above
/// the real header looks like (`Report generated 03.10.2026`). At least two
/// records must hold `C` (a lone title line with a comma is not a table),
/// unless the text is a single line, and more than half of the records from
/// the first one on: a one-column list where two values hold `a|b` has no
/// separator (Python's `csv.Sniffer` refuses it too). Among the candidates
/// that pass, the one whose run starts earliest wins: the header is the
/// first structured record, while decimal commas only start in the data
/// below it. Then the one more records agree on (a `;` file whose header
/// names `x,y`), then the larger `C`, then the order `,;|\t`.
///
/// Records are parsed, so a quoted cell holding line breaks (and the
/// delimiter) stays one record. When no candidate passes that way, the
/// count runs per physical line instead: a title line opening a quote it
/// never closes makes the parser swallow everything below it.
pub fn detect_delimiter_in(content: &str) -> Option<u8> {
    detect_in(content, false)
}

/// [`detect_delimiter_in`] for a sample that may have been `cut` short, so
/// its last record can be a quoted cell missing its end.
fn detect_in(content: &str, cut: bool) -> Option<u8> {
    let multiple_lines = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .nth(1)
        .is_some();
    pick_delimiter(multiple_lines, |d| record_counts(content, d, cut))
        .or_else(|| pick_delimiter(multiple_lines, |d| line_counts(content, d)))
}

/// Delimiters per parsed record, first 20 records.
fn record_counts(content: &str, delim: u8, cut: bool) -> Vec<usize> {
    const RECORDS: usize = 20;
    let mut counts: Vec<usize> = csv::ReaderBuilder::new()
        .delimiter(delim)
        .has_headers(false)
        .flexible(true)
        .from_reader(content.as_bytes())
        .records()
        .map_while(Result::ok)
        .take(RECORDS + 1)
        .map(|r| r.len().saturating_sub(1))
        .collect();
    // The parser reached the end of a cut sample: its last record may be
    // short.
    if cut && counts.len() <= RECORDS {
        counts.pop();
    }
    counts.truncate(RECORDS);
    counts
}

/// Delimiters per physical line, first 20 lines.
fn line_counts(content: &str, delim: u8) -> Vec<usize> {
    content
        .lines()
        .take(20)
        .map(|l| l.matches(delim as char).count())
        .collect()
}

/// The rule of [`detect_delimiter_in`] over counts per record or per line.
fn pick_delimiter(multiple_lines: bool, counts_for: impl Fn(u8) -> Vec<usize>) -> Option<u8> {
    // (first record of the run, records agreeing, count per record, delimiter)
    let mut best: Option<(usize, usize, usize, u8)> = None;
    for &delim in b",;|\t" {
        let counts = counts_for(delim);
        let Some(c) = most_common_nonzero(&counts) else {
            continue;
        };
        let Some(start) = counts.iter().position(|&n| n == c) else {
            continue;
        };
        let consistent = counts[..start].iter().all(|&n| n < c)
            && counts[start..].iter().all(|&n| n == c || n == 0);
        let agreeing = counts.iter().filter(|&&n| n == c).count();
        let most = agreeing * 2 > counts.len() - start;
        if !consistent || !most || (agreeing < 2 && multiple_lines) {
            continue;
        }
        let better = match best {
            None => true,
            Some((s, ba, bc, _)) => start < s || (start == s && (agreeing, c) > (ba, bc)),
        };
        if better {
            best = Some((start, agreeing, c, delim));
        }
    }
    best.map(|(_, _, _, d)| d)
}

/// The most frequent non-zero value in `counts`; a tie goes to the larger.
fn most_common_nonzero(counts: &[usize]) -> Option<usize> {
    let mut freq: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for &n in counts.iter().filter(|&&n| n > 0) {
        *freq.entry(n).or_default() += 1;
    }
    freq.into_iter()
        .max_by_key(|&(n, f)| (f, n))
        .map(|(n, _)| n)
}

/// Types each text column of a table read from untyped markup (HTML, PDF,
/// XML, fixed width, Word, Writer) the way this reader types a CSV column:
/// every cell through [`infer_cell_value`], trimmed, the column through
/// `column_type_from_cells`. A column that would mix numbers, dates or true
/// and false keeps its text untouched. Needed because the number pass after
/// every read skips whole numbers, trusting the reader to have typed them.
pub(crate) fn type_text_columns(table: &mut DataTable) {
    'columns: for c in 0..table.columns.len() {
        if table.columns[c].data_type != "Utf8" {
            continue;
        }
        let mut typed = Vec::with_capacity(table.rows.len());
        let mut seen = 0;
        for row in &table.rows {
            let cell = match row.get(c) {
                Some(CellValue::String(s)) => infer_cell_value(s.trim()),
                Some(CellValue::Null) | None => CellValue::Null,
                Some(_) => continue 'columns,
            };
            match (seen, kind(&cell)) {
                (_, 0) => {}
                (0, k) => seen = k,
                (s, k) if s != k => continue 'columns,
                _ => {}
            }
            typed.push(cell);
        }
        let data_type = crate::data::column_type_from_cells(&typed);
        if data_type == "Utf8" {
            continue;
        }
        for (row, cell) in table.rows.iter_mut().zip(typed) {
            if let Some(slot) = row.get_mut(c) {
                *slot = cell;
            }
        }
        table.columns[c].data_type = data_type;
    }
}

/// Which of numbers (text with them), dates and true or false a cell is, 0
/// for an empty one.
fn kind(v: &CellValue) -> u8 {
    match v {
        CellValue::Null => 0,
        CellValue::Date(_) | CellValue::DateTime(_) => 2,
        CellValue::Bool(_) => 3,
        _ => 1,
    }
}

/// Whether a column holds two of numbers, dates and true or false, which no
/// one type holds: `column_type_from_cells` alone calls such a column after
/// one of them (dates and numbers `Date32`, true and 1 `Int64`).
fn kinds_mix<'a>(cells: impl IntoIterator<Item = &'a CellValue>) -> bool {
    let mut seen = 0;
    for k in cells.into_iter().map(kind).filter(|&k| k != 0) {
        if seen == 0 {
            seen = k;
        } else if seen != k {
            return true;
        }
    }
    false
}

/// Puts back the fields of `columns` as the file spells them, for columns
/// that turned out text: `TRUE`, `1.50` and `1e3` stay that, as pandas and
/// DuckDB keep them, rather than `true`, `1.5` and `1000.0`, so a CSV opened
/// and saved keeps its values. A date holds its text already; a number or
/// true/false is read again from the file by `open`, in the same order.
fn keep_as_written<R: std::io::Read>(
    open: impl Fn() -> csv::Result<csv::Reader<R>>,
    rows: &mut [Vec<CellValue>],
    columns: &[usize],
) -> Result<()> {
    let mut read_again = false;
    for row in rows.iter_mut() {
        for &c in columns {
            match row.get_mut(c) {
                Some(cell @ (CellValue::Date(_) | CellValue::DateTime(_))) => {
                    if let CellValue::Date(s) | CellValue::DateTime(s) = cell {
                        let text = std::mem::take(s);
                        *cell = CellValue::String(text);
                    }
                }
                Some(CellValue::Bool(_) | CellValue::Int(_) | CellValue::Float(_)) => {
                    read_again = true;
                }
                _ => {}
            }
        }
    }
    if !read_again {
        return Ok(());
    }
    // ponytail: a second parse of the rows read, paid only by a file with such
    // a column; keep each field's text during the first read if it ever shows.
    let mut rdr = open()?;
    let mut record = csv::StringRecord::new();
    for row in rows.iter_mut() {
        if !rdr.read_record(&mut record)? {
            break;
        }
        for &c in columns {
            if let Some(cell @ (CellValue::Bool(_) | CellValue::Int(_) | CellValue::Float(_))) =
                row.get_mut(c)
                && let Some(text) = record.get(c)
            {
                *cell = CellValue::String(text.to_string());
            }
        }
    }
    Ok(())
}

pub fn infer_cell_value(s: &str) -> CellValue {
    if s.is_empty() {
        return CellValue::Null;
    }
    if s.eq_ignore_ascii_case("true") {
        return CellValue::Bool(true);
    }
    if s.eq_ignore_ascii_case("false") {
        return CellValue::Bool(false);
    }
    if crate::data::num_parse::is_zero_padded(s) {
        // `01067` is a postcode: as a number it would be saved as 1067.
        return CellValue::String(s.to_string());
    }
    if let Ok(i) = s.parse::<i64>() {
        return CellValue::Int(i);
    }
    // A plain decimal keeps every digit: past about 15 a float rounds it, so
    // `12345678901234567890.12` stays the text it was (the column is typed an
    // exact decimal, see `column_type_from_cells`).
    if let Some(number) = crate::data::decimal::number_cell(s) {
        return number;
    }
    if let Ok(f) = s.parse::<f64>() {
        return CellValue::Float(f);
    }
    // Every date and timestamp layout below holds a hyphen; most text does
    // not, and skips ten parse attempts.
    if !s.contains('-') {
        return CellValue::String(s.to_string());
    }
    if chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() {
        return CellValue::Date(s.to_string());
    }
    if chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").is_ok()
        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
    {
        return CellValue::DateTime(s.to_string());
    }
    // Timezone-aware timestamps (RFC3339, ISO8601 with offset)
    if chrono::DateTime::parse_from_rfc3339(s).is_ok()
        || chrono::DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%z").is_ok()
        || chrono::DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f%z").is_ok()
        || chrono::DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z").is_ok()
        || chrono::DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z").is_ok()
    {
        return CellValue::DateTime(s.to_string());
    }
    CellValue::String(s.to_string())
}

/// Options for the repair-aware read path ([`read_delimited_opts`]). All
/// fields default to "do nothing", so the default options reproduce the
/// standard read (modulo decoding the file into memory).
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    /// Force a specific delimiter. `None` uses the caller's default.
    pub delimiter: Option<u8>,
    /// Strip a leading UTF-8 BOM and stray control characters (everything
    /// except tab / CR / LF) before parsing.
    pub strip_bom_controls: bool,
}

/// A diagnosis of why a delimited file looks malformed, plus the
/// [`ReadOptions`] that would repair it. Produced by [`analyze_delimited`].
#[derive(Debug, Clone)]
pub struct RepairPlan {
    /// Human-readable issues to show the user (ASCII only for egui glyphs).
    pub issues: Vec<String>,
    /// Suggested options that address the detected issues.
    pub options: ReadOptions,
}

fn read_delimited(path: &Path, delimiter: u8, format_name: &str) -> Result<DataTable> {
    let open = || {
        csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(true)
            .flexible(true)
            .from_path(path)
    };
    build_table_from_reader(
        open,
        path,
        format_name,
        delimiter,
        super::initial_load_rows(),
        |at| {
            use std::io::{Read, Seek};
            let mut file = std::fs::File::open(path)?;
            file.seek(std::io::SeekFrom::Start(at))?;
            let mut rest = Vec::new();
            file.read_to_end(&mut rest)?;
            Ok(rest)
        },
    )
}

/// Whether the file starts with the UTF-8 byte order mark.
pub fn starts_with_bom(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 3];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head == *b"\xEF\xBB\xBF"
}

/// Read a CSV or TSV in whatever character set it is in, or in `forced`.
/// `delimiter` `None` detects it. UTF-8 streams row by row, as it always
/// has. Any other character set is transcoded into a UTF-8 temp copy first,
/// which then streams the same way (row cap and "more rows" sentinel kept).
///
/// The app (`encoding::check_whole_file` on) checks the whole file first,
/// since it loads the rest later and saves all of it. The CLI and MCP check
/// the head, read, and check the whole file only when the read hits a bad
/// byte, so a capped read that never reaches one stays plain UTF-8.
///
/// ponytail: the ceiling is one extra pass over the file for the app's UTF-8
/// check and, for a legacy file, one transcode pass plus a temp copy of the
/// file's size. The copy is gone when this returns; the background chunks
/// make their own (see [`load_csv_rows_chunk`]).
pub fn read_delimited_auto(
    path: &Path,
    delimiter: Option<u8>,
    format_name: &str,
    forced: Option<&'static encoding_rs::Encoding>,
) -> Result<DataTable> {
    use crate::data::encoding::{SNIFF_BYTES, check_whole_file, legacy_charset};
    let utf8 = encoding_rs::UTF_8;
    let first_look = if check_whole_file() {
        u64::MAX
    } else {
        SNIFF_BYTES as u64
    };
    let copy_from = match forced {
        Some(enc) if enc != utf8 => Some(enc),
        // UTF-8 forced on a file that is not: only its bad bytes become
        // U+FFFD, read through a copy like any other character set.
        Some(_) => legacy_charset(path, first_look)?.map(|_| utf8),
        None => legacy_charset(path, first_look)?,
    };
    let enc = match copy_from {
        Some(enc) => enc,
        None => {
            let delim = delimiter.unwrap_or_else(|| detect_delimiter(path).unwrap_or(b','));
            match read_delimited(path, delim, format_name) {
                // A bad byte past what was checked (or the file changed
                // since): now the whole file decides. Forced UTF-8 stays.
                Err(e) if is_utf8_error(&e) => match forced {
                    Some(_) => utf8,
                    None => legacy_charset(path, u64::MAX)?.unwrap_or(utf8),
                },
                other => return other,
            }
        }
    };
    let copy = utf8_copy(path, enc)?;
    let delim = delimiter.unwrap_or_else(|| detect_delimiter(&copy).unwrap_or(b','));
    let mut table = read_delimited(&copy, delim, format_name)?;
    table.source_path = Some(path.to_string_lossy().to_string());
    table.source_charset = Some(enc.name());
    // Only a damaged UTF-8 file is read through a copy in UTF-8.
    if enc == utf8 {
        table.damage.push(Damage::BadBytes);
    }
    if let Some(layout) = &mut table.source_layout {
        layout.bom = starts_with_bom(path);
    }
    Ok(table)
}

/// `path`, written in `enc`, transcoded into a UTF-8 temp file with the
/// same ending. Deleted when the returned handle drops.
fn utf8_copy(path: &Path, enc: &'static encoding_rs::Encoding) -> Result<tempfile::TempPath> {
    let suffix = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let copy = tempfile::Builder::new()
        .suffix(&suffix)
        .tempfile()
        .context("creating a temp file for a UTF-8 copy")?
        .into_temp_path();
    crate::data::encoding::transcode_to_utf8(path, &copy, enc).with_context(|| {
        format!(
            "transcoding {} from {} into a UTF-8 copy",
            path.display(),
            enc.name()
        )
    })?;
    Ok(copy)
}

/// The csv crate's "this is not UTF-8" error, anywhere in the chain.
fn is_utf8_error(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<csv::Error>()
            .is_some_and(|c| matches!(c.kind(), csv::ErrorKind::Utf8 { .. }))
    })
}

/// Strip a leading UTF-8 BOM and any control characters other than the
/// whitespace that delimited text legitimately uses (tab, CR, LF).
fn strip_bom_and_controls(s: &str) -> String {
    let s = s.strip_prefix('\u{feff}').unwrap_or(s);
    s.chars()
        .filter(|&c| !c.is_control() || c == '\t' || c == '\n' || c == '\r')
        .collect()
}

/// Repair-aware delimited read. Reads the whole file into memory (so it can
/// re-decode / clean it), applies `opts`, and parses. Used only by the
/// opt-in malformed-file repair flow - the normal path stays on the streaming
/// [`read_delimited`] so large healthy files don't balloon memory.
pub fn read_delimited_opts(
    path: &Path,
    default_delimiter: u8,
    format_name: &str,
    opts: &ReadOptions,
) -> Result<DataTable> {
    // The whole-file check whatever the switch says: only the app gets here.
    let legacy = crate::data::encoding::legacy_charset(path, u64::MAX)?;
    let raw = std::fs::read(path)?;
    let (mut content, used) =
        crate::data::encoding::decode_with(&raw, Some(legacy.unwrap_or(encoding_rs::UTF_8)));
    if opts.strip_bom_controls {
        content = strip_bom_and_controls(&content);
    }
    let delimiter = opts.delimiter.unwrap_or(default_delimiter);
    let open = || {
        Ok(csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(true)
            .flexible(true)
            .from_reader(content.as_bytes()))
    };
    let mut table = build_table_from_reader(
        open,
        path,
        format_name,
        delimiter,
        super::initial_load_rows(),
        |at| {
            Ok(content
                .as_bytes()
                .get(at as usize..)
                .unwrap_or_default()
                .to_vec())
        },
    )?;
    // Any answer is a copy, damaged UTF-8 included, as `read_delimited_auto`.
    table.source_charset = legacy.map(|_| used.name());
    Ok(table)
}

/// How many records the width check looks at.
const BODY_SAMPLE: usize = 50;

/// The table width: the header's, unless most sampled records have more
/// fields (a title line sat where the header should be); then the most
/// common record width. A few long rows keep the header width, as before.
fn body_width(header: usize, record_lens: &[usize]) -> usize {
    let wider = record_lens.iter().filter(|&&n| n > header).count();
    if wider * 2 > record_lens.len() {
        header.max(most_common_nonzero(record_lens).unwrap_or(0))
    } else {
        header
    }
}

/// A record's cells, every field kept: past the file's `fields` up to the
/// last one holding a value, so a trailing separator adds nothing.
fn record_to_row(
    record: &csv::StringRecord,
    fields: usize,
    notes: &mut NumberNotes,
) -> Vec<CellValue> {
    let mut row: Vec<CellValue> = (0..fields.max(record.len()))
        .map(|i| field_cell(record.get(i), i, notes))
        .collect();
    while row.len() > fields && row.last() == Some(&CellValue::Null) {
        row.pop();
    }
    row
}

/// The banner for a table whose rows held more fields than its header names,
/// `None` otherwise. Excel and LibreOffice put such values in columns of their
/// own, so does Octa (2026-12-19; until then they were dropped without a word).
pub fn longer_rows_note(table: &DataTable) -> Option<String> {
    let layout = table.source_layout.filter(|l| l.longer_rows > 0)?;
    let added: Vec<&str> = table
        .columns
        .get(layout.fields..)?
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    Some(
        crate::i18n::t("csvread.longer_rows")
            .replace("{rows}", &layout.longer_rows.to_string())
            .replace("{columns}", &added.join(", ")),
    )
}

/// Rows a background chunk read after the first part: one longer than the
/// table gets columns added for it, as the first read does, and is counted in
/// the layout. Every row is made as wide as the table. Returns whether
/// columns were added.
pub fn widen_for_longer_rows(table: &mut DataTable, rows: &mut [Vec<CellValue>]) -> bool {
    let Some(layout) = &mut table.source_layout else {
        return false;
    };
    let fields = layout.fields;
    layout.longer_rows += rows.iter().filter(|r| r.len() > fields).count();
    let cols = table.columns.len();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0).max(cols);
    for c in cols..width {
        let data_type = crate::data::column_type_from_cells(rows.iter().filter_map(|r| r.get(c)));
        let name = overflow_column_name(&table.columns, c);
        table.columns.push(ColumnInfo { name, data_type });
    }
    if width > cols {
        for row in &mut table.rows {
            row.resize(width, CellValue::Null);
        }
    }
    for row in rows {
        row.resize(width, CellValue::Null);
    }
    width > cols
}

/// What the text of each column's numbers said that their cells cannot: an
/// exponent (`1.5e3`, scientific data, the column stays a float).
#[derive(Default)]
struct NumberNotes {
    exponent: Vec<bool>,
}

impl NumberNotes {
    fn note(&mut self, col: usize, text: &str) {
        if self.exponent.len() <= col {
            self.exponent.resize(col + 1, false);
        }
        if text.bytes().any(|b| b | 0x20 == b'e') {
            self.exponent[col] = true;
        }
    }

    fn add(&mut self, more: &NumberNotes) {
        let width = self.exponent.len().max(more.exponent.len());
        self.exponent.resize(width, false);
        for (mine, theirs) in self.exponent.iter_mut().zip(&more.exponent) {
            *mine |= theirs;
        }
    }

    /// The column's type as the cells gave it, corrected by the text.
    fn settle(&self, col: usize, data_type: String) -> String {
        if crate::data::decimal::decimal_parts(&data_type).is_some()
            && self.exponent.get(col) == Some(&true)
        {
            return "Float64".to_string();
        }
        data_type
    }
}

/// One field's cell, its number noted in `notes`.
fn field_cell(field: Option<&str>, col: usize, notes: &mut NumberNotes) -> CellValue {
    let Some(text) = field else {
        return CellValue::Null;
    };
    let cell = infer_cell_value(text);
    let number = match &cell {
        CellValue::Float(_) => true,
        CellValue::String(s) => crate::data::decimal::Exact::parse(s).is_some(),
        _ => false,
    };
    if number {
        notes.note(col, text);
    }
    cell
}

/// Build a [`DataTable`] from any CSV reader. Shared by the streaming
/// ([`read_delimited`]) and repair ([`read_delimited_opts`]) paths so the
/// header / row / type-refinement logic lives in one place.
fn build_table_from_reader<R: std::io::Read>(
    open: impl Fn() -> csv::Result<csv::Reader<R>>,
    path: &Path,
    format_name: &str,
    delimiter: u8,
    max_rows: usize,
    rest_from: impl Fn(u64) -> std::io::Result<Vec<u8>>,
) -> Result<DataTable> {
    let mut rdr = open()?;
    let headers: Vec<String> = rdr.headers()?.iter().map(|h| h.to_string()).collect();
    let header_count = headers.len();

    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    let mut notes = NumberNotes::default();
    // Peek at the first records: a title line above the real header makes
    // the header narrower than the data, and sizing rows to it would cut
    // every later field off.
    let mut records = rdr.records();
    let mut head: Vec<csv::StringRecord> = Vec::new();
    for result in records.by_ref().take(BODY_SAMPLE) {
        head.push(result?);
    }
    let lens: Vec<usize> = head.iter().map(|r| r.len()).collect();
    let fields = body_width(header_count, &lens);
    // A row with more fields keeps them in columns added after the file's
    // own, as Excel and LibreOffice keep them.
    let mut col_count = fields;
    let mut longer_rows = 0;
    let mut shorter_rows = 0;
    let mut last = None;
    let mut truncated = head.len() > max_rows;
    head.truncate(max_rows);
    // The parser finds the records one after the other; what their fields hold
    // is worked out on every core.
    const ROUND: usize = 65_536;
    const PART: usize = 2_048;
    let mut round = head;
    while !round.is_empty() {
        let parts: Vec<&[csv::StringRecord]> = round.chunks(PART).collect();
        let read = crate::data::on_every_core(&parts, |records| {
            let mut notes = NumberNotes::default();
            let row = |record| record_to_row(record, fields, &mut notes);
            let rows: Vec<Vec<CellValue>> = records.iter().map(row).collect();
            (rows, notes)
        });
        shorter_rows += round.iter().filter(|r| r.len() < fields).count();
        last = round.pop().or(last);
        for (part, more) in read {
            notes.add(&more);
            for row in part {
                longer_rows += usize::from(row.len() > fields);
                col_count = col_count.max(row.len());
                rows.push(row);
            }
        }
        let left = max_rows - rows.len();
        round = records
            .by_ref()
            .take(left.min(ROUND))
            .collect::<csv::Result<_>>()?;
        if left == 0 {
            truncated = truncated || records.next().is_some();
        }
    }
    for row in &mut rows {
        row.resize(col_count, CellValue::Null);
    }
    // ponytail: only a file read to its end in one go. The rest of one past
    // the row cap comes in chunks, whose end nobody looks at.
    let mut damage = Vec::new();
    if !truncated
        && let Some(last) = &last
        && let Some(at) = last.position()
    {
        damage.extend(end_of_file(last, &rest_from(at.byte())?, shorter_rows == 1));
    }

    // Build columns, adding synthetic names for any overflow beyond the header.
    let mut columns: Vec<ColumnInfo> = headers
        .iter()
        .map(|h| ColumnInfo {
            name: h.clone(),
            data_type: "Utf8".to_string(),
        })
        .collect();
    while columns.len() < col_count {
        let name = overflow_column_name(&columns, columns.len());
        columns.push(ColumnInfo {
            name,
            data_type: "Utf8".to_string(),
        });
    }
    // Overflow columns empty in every row are a trailing delimiter on each
    // data line (`1;2;3;`), not data: drop them so such files read as before.
    while columns.len() > header_count
        && rows
            .iter()
            .all(|r| matches!(r.last(), None | Some(CellValue::Null)))
    {
        columns.pop();
        for row in &mut rows {
            row.pop();
        }
    }

    // If truncated, signal that more rows are available without reading the rest
    let total_rows = if truncated {
        Some(usize::MAX) // sentinel: unknown total, more rows available
    } else {
        None
    };

    // Refine column types based on actual data
    let mut refined_columns = columns;
    let mut as_written = Vec::new();
    let each: Vec<usize> = (0..refined_columns.len()).collect();
    let types = crate::data::on_every_core(&each, |&col| {
        let cells = || rows.iter().filter_map(|r| r.get(col));
        let found = notes.settle(col, crate::data::column_type_from_cells(cells()));
        (found != "Utf8" && !kinds_mix(cells())).then_some(found)
    });
    for (col, found) in types.into_iter().enumerate() {
        if found.is_none() {
            as_written.push(col);
        }
        refined_columns[col].data_type = found.unwrap_or_else(|| "Utf8".to_string());
    }
    keep_as_written(open, &mut rows, &as_written)?;

    Ok(DataTable {
        source_layout: Some(crate::data::TextLayout {
            delimiter,
            decimal_comma: false,
            bom: starts_with_bom(path),
            fields: fields.min(refined_columns.len()),
            longer_rows,
        }),
        columns: refined_columns,
        rows,
        source_path: Some(path.to_string_lossy().to_string()),
        format_name: Some(format_name.to_string()),
        total_rows,
        damage,
        ..DataTable::empty()
    })
}

/// What the last record says about the end of the file. `raw` is the file from
/// where the record starts, `only_short` that no other row has fewer fields.
fn end_of_file(last: &csv::StringRecord, raw: &[u8], only_short: bool) -> Option<Damage> {
    let field = last.iter().next_back()?;
    let count = |bytes: &[u8], b: u8| bytes.iter().filter(|&&x| x == b).count();
    // The parser takes a quote without an end for a field that goes on to the
    // end of the file.
    let open = format!("\"{}", field.replace('"', "\"\""));
    if count(raw, b'"') % 2 == 1 && raw.ends_with(open.as_bytes()) {
        if !field.contains('\n') {
            return Some(Damage::CutShort);
        }
        let before = count(raw, b'\n') - count(field.as_bytes(), b'\n');
        let line = last.position()?.line() + before as u64;
        return Some(Damage::OpenQuote { line });
    }
    let ended = matches!(raw.last(), Some(b'\n' | b'\r'));
    let text = raw.iter().any(|b| !b.is_ascii_control() && *b != b' ');
    (only_short && !ended && text).then_some(Damage::ShortLastRow)
}

/// Inspect a delimited file for signs of malformation and, if any are found,
/// return a [`RepairPlan`] describing the issues and the [`ReadOptions`] that
/// would fix them. Returns `None` when the file looks healthy.
///
/// `default_delimiter` is the delimiter the normal reader would use (for CSV
/// that is the auto-detected one, for TSV it is the tab). Only a bounded
/// prefix is sampled so the check stays cheap even on large files.
pub fn analyze_delimited(path: &Path, default_delimiter: u8) -> Option<RepairPlan> {
    let raw = read_prefix(path, crate::data::encoding::SNIFF_BYTES)?;
    if raw.is_empty() {
        return None;
    }

    let mut issues: Vec<String> = Vec::new();
    let mut options = ReadOptions {
        delimiter: Some(default_delimiter),
        ..Default::default()
    };

    // A character set other than UTF-8 is not a defect either: the readers
    // decode it, so the checks below look at the text decoded the way the
    // reader decodes it (damaged UTF-8 as UTF-8).
    let enc =
        crate::data::encoding::legacy_charset(path, crate::data::encoding::SNIFF_BYTES as u64)
            .ok()
            .flatten()
            .unwrap_or(encoding_rs::UTF_8);
    let (text, _, _) = enc.decode(&raw);

    // A leading UTF-8 byte order mark is NOT a defect: spreadsheet programs
    // want it, Octa itself writes it on request, and the reader drops it from
    // the first header. Flagging it had every such file, Octa's own output
    // included, ask for a repair on every open.

    // Stray control characters (anything other than tab / CR / LF).
    if text
        .chars()
        .any(|c| c.is_control() && c != '\t' && c != '\n' && c != '\r')
    {
        issues.push("Stray control characters".to_string());
        options.strip_bom_controls = true;
    }

    // Delimiter mismatch: a different, consistent delimiter fits better than
    // the one the reader would use (mainly relevant to TSV).
    if let Some(detected) = detect_delimiter(path)
        && detected != default_delimiter
    {
        issues.push(format!(
            "Delimiter looks like '{}', not '{}'",
            describe_delim(detected),
            describe_delim(default_delimiter)
        ));
        options.delimiter = Some(detected);
    }

    // Rows of other lengths are no defect: every read keeps a longer row's
    // extra values in added columns and pads a short one.

    if issues.is_empty() {
        None
    } else {
        Some(RepairPlan { issues, options })
    }
}

/// Read up to `max` bytes from the start of a file (best effort).
fn read_prefix(path: &Path, max: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(max as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Pick a name for an overflow column at `idx` (0-based) that does not collide
/// with any already-present column. Base name is 1-based ("column_4" for the
/// fourth column); a numeric suffix is appended on collision.
fn overflow_column_name(existing: &[ColumnInfo], idx: usize) -> String {
    let taken = |name: &str| existing.iter().any(|c| c.name == name);
    crate::data::unique_name(&format!("column_{}", idx + 1), taken)
}

/// Human label for a delimiter byte (ASCII only).
fn describe_delim(d: u8) -> String {
    match d {
        b'\t' => "tab".to_string(),
        b' ' => "space".to_string(),
        other => (other as char).to_string(),
    }
}

/// Load a chunk of CSV/TSV rows in the background.
/// Skips `skip_rows` data records, then reads up to `max_rows` records.
/// Pushes rows into `buffer` in batches. Sets `done` to true when finished.
/// Which slice of the file a chunk load should read.
///
/// Three bare `usize`s in a row is the shape where a call site can transpose
/// two and still compile: `skip_rows` and `max_rows` swapped would silently
/// read the wrong window of the file, and `num_cols` in the wrong slot would
/// reshape every row. Naming them at the call site is the point.
pub struct ChunkSpec {
    pub skip_rows: usize,
    pub max_rows: usize,
    pub num_cols: usize,
    /// The file's character set (`DataTable.source_charset`), `None` = UTF-8.
    pub charset: Option<&'static str>,
    /// One per column, true where the table's column is text: its fields are
    /// kept as written, as the first read keeps them. Shorter = typed.
    pub as_written: Vec<bool>,
}

/// Where a background chunk load reports to. Always created and moved
/// together, so it travels as one argument.
pub struct ChunkSink {
    pub buffer: std::sync::Arc<std::sync::Mutex<Vec<Vec<CellValue>>>>,
    pub done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub exhausted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Where the last chunk stopped: records read, and the byte position of
    /// the next one. A chunk starting at that record count seeks there
    /// instead of parsing the file from the start again, which made every
    /// chunk slower than the one before. Kept per tab, across chunks.
    pub resume: ChunkResume,
}

/// See [`ChunkSink::resume`].
pub type ChunkResume = std::sync::Arc<std::sync::Mutex<ChunkResumeState>>;

/// What one tab's chunk loads carry from one to the next.
#[derive(Default)]
pub struct ChunkResumeState {
    /// Records read, and the byte position of the next one. In the UTF-8
    /// copy whenever there is one.
    pub at: Option<(usize, csv::Position)>,
    /// A file in another character set, transcoded once by the first chunk
    /// and read by every chunk after it. Deleted when the state is reset.
    pub utf8_copy: Option<tempfile::TempPath>,
}

pub fn load_csv_rows_chunk(
    path: &Path,
    delimiter: u8,
    spec: ChunkSpec,
    sink: ChunkSink,
) -> Result<()> {
    let ChunkSpec {
        skip_rows,
        max_rows,
        num_cols,
        charset,
        as_written,
    } = spec;
    let ChunkSink {
        buffer,
        done,
        exhausted,
        resume,
    } = sink;
    // Any charset at all means "read a UTF-8 copy" (`Some("UTF-8")` is a
    // damaged UTF-8 file); a copy once made is followed by every chunk after.
    // ponytail: the first chunk after a legacy read transcodes the file a
    // second time, the read's own copy is gone by then. Hand that copy over
    // only if the pass ever matters.
    let source = {
        let mut state = resume
            .lock()
            .map_err(|_| anyhow::anyhow!("chunk state poisoned"))?;
        if state.utf8_copy.is_none()
            && let Some(enc) =
                charset.and_then(|name| encoding_rs::Encoding::for_label(name.as_bytes()))
        {
            state.utf8_copy = Some(utf8_copy(path, enc)?);
        }
        state.utf8_copy.as_deref().map(Path::to_path_buf)
    };
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(true)
        .flexible(true)
        .from_path(source.as_deref().unwrap_or(path))?;

    let mut record = csv::StringRecord::new();
    let resume_at = resume
        .lock()
        .ok()
        .and_then(|r| r.at.clone())
        .filter(|(records, _)| skip_rows > 0 && *records == skip_rows);
    if let Some((_, position)) = resume_at {
        rdr.seek(position)?;
    } else {
        // A reused record, so skipping allocates nothing per row.
        for _ in 0..skip_rows {
            if !rdr.read_record(&mut record)? {
                break;
            }
        }
    }

    let flush_threshold = 50_000;
    let mut batch_buf = Vec::with_capacity(flush_threshold);
    let mut loaded = 0usize;

    // The limit is checked before reading, so the position after the loop is
    // the start of the first record this chunk did not take.
    while loaded < max_rows && rdr.read_record(&mut record)? {
        // Longer than the table: the drain adds columns for it
        // (`widen_for_longer_rows`).
        let mut row: Vec<CellValue> = (0..num_cols.max(record.len()))
            .map(|i| match record.get(i) {
                Some(text) if !text.is_empty() && as_written.get(i) == Some(&true) => {
                    CellValue::String(text.to_string())
                }
                field => field.map(infer_cell_value).unwrap_or(CellValue::Null),
            })
            .collect();
        while row.len() > num_cols && row.last() == Some(&CellValue::Null) {
            row.pop();
        }
        batch_buf.push(row);
        loaded += 1;

        if batch_buf.len() >= flush_threshold {
            if let Ok(mut buf) = buffer.lock() {
                buf.append(&mut batch_buf);
            }
            batch_buf = Vec::with_capacity(flush_threshold);
        }
    }

    // Flush remaining
    if !batch_buf.is_empty()
        && let Ok(mut buf) = buffer.lock()
    {
        buf.append(&mut batch_buf);
    }

    if let Ok(mut r) = resume.lock() {
        r.at = Some((skip_rows + loaded, rdr.position().clone()));
    }
    if loaded < max_rows {
        exhausted.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

pub fn write_delimited(path: &Path, delimiter: u8, table: &DataTable) -> Result<()> {
    let opts = crate::formats::write_options::CsvOptions {
        delimiter,
        ..Default::default()
    };
    write_delimited_with(path, table, &opts, delimiter)
}

/// Options-aware delimited writer. `write_delimited` delegates here with the
/// defaults, so the two cannot drift.
///
/// `format_delimiter` is the separator the format itself implies (a tab for
/// TSV, the tab's own delimiter for CSV). It wins in two cases: whenever
/// `opts.delimiter` is still the default comma, and *always* for a TSV, whose
/// definition is the tab. Without that second rule a saved delimiter of `;`
/// wrote semicolons into a file named `.tsv`, which no TSV reader will parse
/// as the user intended. Someone wanting `;` wants a `.csv`.
pub fn write_delimited_with(
    path: &Path,
    table: &DataTable,
    opts: &crate::formats::write_options::CsvOptions,
    format_delimiter: u8,
) -> Result<()> {
    // Through a sibling temp + rename: a half-written CSV must not replace the
    // user's file (see `formats::write_atomically`).
    crate::formats::write_slices(
        path,
        &crate::formats::SliceFormat::Delimited {
            opts: opts.clone(),
            delimiter: format_delimiter,
        },
        &table.columns,
        [Ok(table)],
    )
}

/// The delimited half of [`write_slices`](crate::formats::write_slices): the
/// header, then the rows of each slice, straight into `path` (the caller owns
/// the temp and the rename).
pub(crate) fn write_delimited_slices<T: std::borrow::Borrow<DataTable>>(
    path: &Path,
    columns: &[ColumnInfo],
    slices: impl IntoIterator<Item = Result<T>>,
    opts: &crate::formats::write_options::CsvOptions,
    format_delimiter: u8,
) -> Result<()> {
    let delimiter = if format_delimiter == b'\t' || opts.delimiter == b',' {
        format_delimiter
    } else {
        opts.delimiter
    };
    let mut fitter = Fitter::new(opts.target()?, opts.replace_unstorable);
    let mut wtr = delimited_writer(std::fs::File::create(path)?, opts, delimiter)?;
    if opts.write_header {
        write_delimited_header(&mut wtr, columns, &mut fitter)?;
    }
    let mut next_row = 1;
    for slice in slices {
        let slice = slice?;
        let table = slice.borrow();
        write_delimited_rows(&mut wtr, table, opts.decimal_comma, &mut fitter, next_row)?;
        next_row += table.row_count();
    }
    wtr.flush()?;
    // After every row, so the refusal lists them all; the caller's
    // `write_atomically` then leaves the target untouched.
    fitter.finish()?;
    Ok(())
}

/// The header and the first `rows` rows of `table` as `opts` would write them,
/// for the Save As dialog's preview. The byte order mark and the character
/// set are left out: the preview shows the values, not the bytes.
pub fn preview_delimited(
    table: &DataTable,
    opts: &crate::formats::write_options::CsvOptions,
    rows: usize,
) -> String {
    let head = table.clone_with_rows(&(0..rows.min(table.row_count())).collect::<Vec<_>>());
    let opts = crate::formats::write_options::CsvOptions {
        bom: false,
        encoding: "utf-8".into(),
        ..opts.clone()
    };
    let mut out = Vec::new();
    let mut fitter = Fitter::new(crate::formats::charset::Target::utf8(), false);
    let written = (|| -> Result<()> {
        let mut wtr = delimited_writer(&mut out, &opts, opts.delimiter)?;
        if opts.write_header {
            write_delimited_header(&mut wtr, &head.columns, &mut fitter)?;
        }
        write_delimited_rows(&mut wtr, &head, opts.decimal_comma, &mut fitter, 1)?;
        wtr.flush()?;
        Ok(())
    })();
    match written {
        Ok(()) => String::from_utf8_lossy(&out).into_owned(),
        Err(e) => format!("{e:#}"),
    }
}

/// A CSV writer over `out` with `opts` applied, writing `opts`' character
/// set with its byte order mark (if any) already written. Shared with the
/// streaming database export, which writes one batch at a time into the
/// same writer.
pub(crate) fn delimited_writer<W: std::io::Write>(
    out: W,
    opts: &crate::formats::write_options::CsvOptions,
    delimiter: u8,
) -> Result<csv::Writer<EncodingWriter<W>>> {
    use crate::formats::write_options::QuoteStyle;

    let out = EncodingWriter::new(out, opts.target()?)?;
    Ok(csv::WriterBuilder::new()
        .delimiter(delimiter)
        .quote_style(match opts.quote_style {
            QuoteStyle::Necessary => csv::QuoteStyle::Necessary,
            QuoteStyle::Always => csv::QuoteStyle::Always,
            QuoteStyle::Never => csv::QuoteStyle::Never,
        })
        .terminator(if opts.crlf {
            csv::Terminator::CRLF
        } else {
            csv::Terminator::Any(b'\n')
        })
        .from_writer(out))
}

/// The header row: one field per column name, each past `fitter`.
pub(crate) fn write_delimited_header<W: std::io::Write>(
    wtr: &mut csv::Writer<W>,
    columns: &[ColumnInfo],
    fitter: &mut Fitter,
) -> Result<()> {
    let names: Vec<String> = columns
        .iter()
        .map(|c| fitter.fit(&c.name, None, Some(&c.name)).into_owned())
        .collect();
    wtr.write_record(&names)?;
    Ok(())
}

/// Every row of `table`, in order, each value past `fitter`. `first_row` is
/// the written row number of its first row (1 = the first data row of the
/// file), for the list of characters that do not fit.
pub(crate) fn write_delimited_rows<W: std::io::Write>(
    wtr: &mut csv::Writer<W>,
    table: &DataTable,
    decimal_comma: bool,
    fitter: &mut Fitter,
    first_row: usize,
) -> Result<()> {
    let decimal: Vec<bool> = table
        .columns
        .iter()
        .map(|c| crate::data::decimal::decimal_parts(&c.data_type).is_some())
        .collect();
    for row_idx in 0..table.row_count() {
        let record: Vec<String> = (0..table.col_count())
            .map(|col_idx| {
                let text = table
                    .get(row_idx, col_idx)
                    .map(|v| cell_text(v, decimal[col_idx], decimal_comma))
                    .unwrap_or_default();
                fitter
                    .fit(
                        &text,
                        Some(first_row + row_idx),
                        Some(&table.columns[col_idx].name),
                    )
                    .into_owned()
            })
            .collect();
        wtr.write_record(&record)?;
    }
    Ok(())
}

/// One cell as CSV text. With `decimal_comma` a decimal number is written with
/// a comma (`1234,56`), the way a German or French spreadsheet program reads
/// it. Only real numbers change: a float, or the digits of a decimal column
/// (a number with more digits than a float holds). Text that merely looks like
/// a number is the user's own text and is written exactly as it is.
pub(crate) fn cell_text(cell: &CellValue, decimal_column: bool, decimal_comma: bool) -> String {
    match cell {
        CellValue::Float(_) if decimal_comma => cell.to_string().replacen('.', ",", 1),
        CellValue::String(s)
            if decimal_comma
                && decimal_column
                && crate::data::decimal::Exact::parse(s).is_some() =>
        {
            s.replacen('.', ",", 1)
        }
        _ => cell.to_string(),
    }
}

#[cfg(test)]
#[path = "csv_reader_tests.rs"]
mod tests;
