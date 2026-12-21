//! Fixed-width text: every value padded to its column's width, one row per
//! line. Widths count characters, as `fwf_reader` does.
//!
//! ponytail: a wide East Asian character counts as one column; a layout
//! sheet that counts display columns would need `unicode-width` here.

use crate::data::DataTable;
use crate::formats::charset::{EncodingWriter, Fitter};
use crate::formats::write_options::CsvOptions;
use std::io::Write;
use std::path::Path;

/// One column's place in the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FwfColumn {
    pub width: usize,
    /// Right-aligned (numbers start this way), else left.
    pub right: bool,
    /// Fill with zeros instead of spaces; right-aligned columns only.
    pub zeros: bool,
}

/// How a fixed-width file is laid out. Never saved in Settings: each save
/// decides (Save As asks, CLI and MCP take flags).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FwfOptions {
    /// One per table column; any other count means automatic widths.
    pub columns: Vec<FwfColumn>,
    /// Write the column names as the first line.
    pub header: bool,
    /// One space between columns, so the file reads back by its gaps.
    pub gap: bool,
    /// Cut values longer than their column instead of refusing the write.
    pub cut_to_fit: bool,
    /// `columns` carry only widths (the command line, MCP): each column is
    /// aligned by its type, as automatic widths are.
    pub align_from_types: bool,
}

impl FwfOptions {
    /// The layout the command line and MCP name: `widths` one per column
    /// (each aligned by its column's type), or automatic when `None`.
    pub fn from_flags(widths: Option<&[usize]>, header: bool, gap: bool, cut: bool) -> Self {
        Self {
            columns: widths
                .unwrap_or_default()
                .iter()
                .map(|&w| FwfColumn {
                    width: w.max(1),
                    right: false,
                    zeros: false,
                })
                .collect(),
            header,
            gap,
            cut_to_fit: cut,
            align_from_types: widths.is_some(),
        }
    }
}

impl Default for FwfOptions {
    fn default() -> Self {
        Self {
            columns: Vec::new(),
            header: true,
            gap: true,
            cut_to_fit: false,
            align_from_types: false,
        }
    }
}

/// The text each cell of `row` is written as: the CSV writer's own, on one
/// line.
fn texts(table: &DataTable, row: usize, decimal: &[bool], decimal_comma: bool) -> Vec<String> {
    (0..table.col_count())
        .map(|c| {
            table
                .get(row, c)
                .map(|v| {
                    one_line(crate::formats::csv_reader::cell_text(
                        v,
                        decimal[c],
                        decimal_comma,
                    ))
                })
                .unwrap_or_default()
        })
        .collect()
}

/// The column names as the header line writes them.
fn header_names(table: &DataTable) -> Vec<String> {
    table
        .columns
        .iter()
        .map(|c| one_line(c.name.clone()))
        .collect()
}

/// A line break would start a new record and shift every line after it, so
/// it is written as a space (CRLF as one). The user's choice over refusing.
fn one_line(text: String) -> String {
    if !text.contains(['\r', '\n']) {
        return text;
    }
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

fn decimal_columns(table: &DataTable) -> Vec<bool> {
    table
        .columns
        .iter()
        .map(|c| crate::data::decimal::decimal_parts(&c.data_type).is_some())
        .collect()
}

/// Widths from the longest value of each column (its name too with
/// `header`), at least 1; number columns right-aligned.
pub fn auto_columns(table: &DataTable, header: bool, decimal_comma: bool) -> Vec<FwfColumn> {
    let decimal = decimal_columns(table);
    let mut widths: Vec<usize> = header_names(table)
        .iter()
        .map(|n| if header { n.chars().count() } else { 0 })
        .collect();
    for row in 0..table.row_count() {
        for (c, text) in texts(table, row, &decimal, decimal_comma)
            .iter()
            .enumerate()
        {
            widths[c] = widths[c].max(text.chars().count());
        }
    }
    table
        .columns
        .iter()
        .zip(widths)
        .map(|(c, w)| FwfColumn {
            width: w.max(1),
            right: crate::data::is_numeric_data_type(&c.data_type),
            zeros: false,
        })
        .collect()
}

/// The characters one line takes.
pub fn line_width(cols: &[FwfColumn], gap: bool) -> usize {
    cols.iter().map(|c| c.width).sum::<usize>() + if gap { cols.len().saturating_sub(1) } else { 0 }
}

/// Append `text` padded to `col`; `false` when it is longer than the column
/// (written whole unless `cut`).
fn pad(text: &str, col: &FwfColumn, cut: bool, out: &mut String) -> bool {
    let len = text.chars().count();
    if len > col.width {
        if cut {
            out.extend(text.chars().take(col.width));
            return true;
        }
        out.push_str(text);
        return false;
    }
    let fill = col.width - len;
    if !col.right {
        out.push_str(text);
        out.extend(std::iter::repeat_n(' ', fill));
    } else if col.zeros && !text.is_empty() {
        // The sign stays in front: -0042, not 00-42.
        let (sign, digits) = match text.strip_prefix('-') {
            Some(rest) => ("-", rest),
            None => ("", text),
        };
        out.push_str(sign);
        out.extend(std::iter::repeat_n('0', fill));
        out.push_str(digits);
    } else {
        out.extend(std::iter::repeat_n(' ', fill));
        out.push_str(text);
    }
    true
}

/// One line, and the indices of the values longer than their column (left
/// whole unless `cut`).
pub fn format_line(
    values: &[&str],
    cols: &[FwfColumn],
    gap: bool,
    cut: bool,
) -> (String, Vec<usize>) {
    let mut line = String::with_capacity(line_width(cols, gap));
    let mut long = Vec::new();
    for (i, (text, col)) in values.iter().zip(cols).enumerate() {
        if gap && i > 0 {
            line.push(' ');
        }
        if !pad(text, col, cut, &mut line) {
            long.push(i);
        }
    }
    (line, long)
}

/// A position ruler as wide as a line: `1...5....10...15`.
pub fn ruler(width: usize) -> String {
    let mut out = String::with_capacity(width);
    let mut pos = 1;
    while pos <= width {
        let label = if pos == 1 || pos % 5 == 0 {
            pos.to_string()
        } else {
            String::new()
        };
        if !label.is_empty() && pos + label.len() - 1 <= width {
            out.push_str(&label);
            pos += label.len();
        } else {
            out.push('.');
            pos += 1;
        }
    }
    out
}

/// The layout a write of `table` uses: `opts.columns` when there is one per
/// column, else automatic widths.
pub fn columns_for(table: &DataTable, opts: &FwfOptions, decimal_comma: bool) -> Vec<FwfColumn> {
    let auto = auto_columns(table, opts.header, decimal_comma);
    if opts.columns.len() != table.col_count() {
        return auto;
    }
    let mut cols = opts.columns.clone();
    if opts.align_from_types {
        for (c, a) in cols.iter_mut().zip(auto) {
            c.right = a.right;
        }
    }
    cols
}

/// The first `lines` lines the writer would write (header included), too
/// long values left whole so the misalignment shows. Built by `format_line`,
/// like the file.
pub fn preview(
    table: &DataTable,
    opts: &FwfOptions,
    decimal_comma: bool,
    lines: usize,
) -> Vec<String> {
    let cols = columns_for(table, opts, decimal_comma);
    let mut out = Vec::new();
    if opts.header && lines > 0 {
        let names = header_names(table);
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        out.push(format_line(&refs, &cols, opts.gap, false).0);
    }
    let decimal = decimal_columns(table);
    for row in 0..table.row_count().min(lines.saturating_sub(out.len())) {
        let texts = texts(table, row, &decimal, decimal_comma);
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        out.push(format_line(&refs, &cols, opts.gap, false).0);
    }
    out
}

/// One value longer than its column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LongValue {
    /// Written row (1 = first data row), `None` = the header line.
    pub row: Option<usize>,
    pub column: String,
    pub value: String,
    pub width: usize,
}

/// The values a fixed-width write found too long. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooLong {
    pub total: usize,
    pub shown: Vec<LongValue>,
}

impl TooLong {
    fn note(&mut self, row: Option<usize>, column: &str, value: &str, width: usize) {
        self.total += 1;
        if self.shown.len() < crate::formats::charset::SHOWN {
            self.shown.push(LongValue {
                row,
                column: column.to_string(),
                value: value.to_string(),
                width,
            });
        }
    }
}

impl std::fmt::Display for TooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} value(s) are longer than their column:", self.total)?;
        for v in self.shown.iter().take(10) {
            let len = v.value.chars().count();
            match v.row {
                Some(r) => write!(f, " row {r}, {} ({len} > {});", v.column, v.width)?,
                None => write!(f, " the name of {} ({len} > {});", v.column, v.width)?,
            }
        }
        write!(
            f,
            " nothing was written (--fwf-cut or fwf_cut cuts them to fit)"
        )
    }
}

impl std::error::Error for TooLong {}

/// What every line of one write shares, and the values found too long.
struct Lines<'a> {
    names: &'a [&'a str],
    cols: &'a [FwfColumn],
    fwf: &'a FwfOptions,
    eol: &'a str,
    long: TooLong,
}

impl Lines<'_> {
    /// One line through `out`, noting the values too long for their column.
    fn write(
        &mut self,
        out: &mut impl Write,
        values: &[String],
        row: Option<usize>,
    ) -> std::io::Result<()> {
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        let (line, too_long) = format_line(&refs, self.cols, self.fwf.gap, self.fwf.cut_to_fit);
        for i in too_long {
            self.long
                .note(row, self.names[i], &values[i], self.cols[i].width);
        }
        out.write_all(line.as_bytes())?;
        out.write_all(self.eol.as_bytes())
    }
}

/// Write `table` to `path` as fixed-width text, through a temp file: a
/// character the character set lacks or a value too long for its column
/// refuses the write and leaves the old file.
pub fn write_fwf(
    path: &Path,
    table: &DataTable,
    fwf: &FwfOptions,
    csv: &CsvOptions,
) -> anyhow::Result<()> {
    if !fwf.columns.is_empty() && fwf.columns.len() != table.col_count() {
        anyhow::bail!(
            "{} widths given for {} columns: give one width per column",
            fwf.columns.len(),
            table.col_count()
        );
    }
    let cols = columns_for(table, fwf, csv.decimal_comma);
    let header = header_names(table);
    let names: Vec<&str> = header.iter().map(String::as_str).collect();
    let target = csv.target()?;
    crate::formats::write_atomically(path, |tmp| {
        let file = std::io::BufWriter::new(std::fs::File::create(tmp)?);
        let mut out = EncodingWriter::new(file, target)?;
        let mut fitter = Fitter::new(target, csv.replace_unstorable);
        let mut lines = Lines {
            names: &names,
            cols: &cols,
            fwf,
            eol: if csv.crlf { "\r\n" } else { "\n" },
            long: TooLong {
                total: 0,
                shown: Vec::new(),
            },
        };
        // Values are fitted to the character set BEFORE padding: the
        // closest plain form can be longer (an ellipsis becomes `...`).
        if fwf.header {
            let header: Vec<String> = names
                .iter()
                .map(|n| fitter.fit(n, None, Some(n)).into_owned())
                .collect();
            lines.write(&mut out, &header, None)?;
        }
        let decimal = decimal_columns(table);
        for row in 0..table.row_count() {
            let values: Vec<String> = texts(table, row, &decimal, csv.decimal_comma)
                .iter()
                .enumerate()
                .map(|(c, v)| fitter.fit(v, Some(row + 1), Some(names[c])).into_owned())
                .collect();
            lines.write(&mut out, &values, Some(row + 1))?;
        }
        out.flush()?;
        fitter.finish()?;
        if lines.long.total > 0 {
            return Err(lines.long.into());
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "fwf_writer_tests.rs"]
mod tests;
