//! Fixed-width file (FWF) reader. Read-only, best-effort.
//!
//! Fixed-width files have no delimiter: each field occupies a fixed range of
//! character columns, padded with spaces. There is no in-band schema, so this
//! reader **infers** the column boundaries by scanning a sample of lines for
//! character positions that are blank in (nearly) every line - those positions
//! are the gaps between fields. The first line is treated as the header.
//!
//! This is a heuristic and works best on cleanly aligned reports (typical
//! mainframe / spreadsheet `.prn` exports). Writing goes through `fwf_writer`,
//! with widths from the longest value unless the save names them.

use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::{FormatReader, initial_load_rows};
use anyhow::Result;
use std::path::Path;

pub struct FwfReader;

/// Number of leading non-empty lines sampled to infer column boundaries.
const SAMPLE_LINES: usize = 1000;

impl FormatReader for FwfReader {
    fn name(&self) -> &str {
        "Fixed-Width"
    }

    fn extensions(&self) -> &[&str] {
        &["fwf", "prn"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        read_file_as(path, None)
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        self.write_file_with_options(path, table, &Default::default())
    }

    fn write_file_with_options(
        &self,
        path: &Path,
        table: &DataTable,
        opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<()> {
        crate::formats::fwf_writer::write_fwf(path, table, &opts.fwf, &opts.csv)
    }
}

/// Read `path` in `forced`, or in the character set it is in.
pub fn read_file_as(
    path: &Path,
    forced: Option<&'static encoding_rs::Encoding>,
) -> Result<DataTable> {
    let bytes = std::fs::read(path)?;
    crate::data::encoding::refuse_utf32(&bytes)?;
    let (content, used) = crate::data::encoding::decode_with(&bytes, forced);
    let mut table = read_fwf(&content, path)?;
    table.source_charset = (used != encoding_rs::UTF_8).then(|| used.name());
    table
        .damage
        .extend(crate::formats::damage::bad_bytes(&bytes, used));
    Ok(table)
}

/// Parse fixed-width `content`. Pure (no IO) so it is unit-testable.
fn read_fwf(content: &str, path: &Path) -> Result<DataTable> {
    // Keep only non-empty lines; blank lines carry no field data and would
    // otherwise blank out every position during gap detection.
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();

    if lines.is_empty() {
        let mut table = DataTable::empty();
        table.source_path = Some(path.to_string_lossy().to_string());
        table.format_name = Some("Fixed-Width".to_string());
        return Ok(table);
    }

    // Work in char positions (FWF is usually ASCII, but stay UTF-8 safe).
    let rows_chars: Vec<Vec<char>> = lines.iter().map(|l| l.chars().collect()).collect();
    // First line is the header; fall back to col_N for blank field names.
    let header = &rows_chars[0];
    let ranges = join_split(infer_field_ranges(&rows_chars), &rows_chars);
    let columns: Vec<ColumnInfo> = ranges
        .iter()
        .enumerate()
        .map(|(i, &(start, end))| {
            let name = slice_trimmed(header, start, end);
            let name = if name.is_empty() {
                format!("col_{}", i + 1)
            } else {
                name
            };
            ColumnInfo {
                name,
                data_type: "Utf8".to_string(),
            }
        })
        .collect();

    let cap = initial_load_rows();
    let data_lines = &rows_chars[1..];
    let total_data = data_lines.len();
    let take = total_data.min(cap);

    let rows: Vec<Vec<CellValue>> = data_lines[..take]
        .iter()
        .map(|line| {
            ranges
                .iter()
                .map(|&(start, end)| CellValue::String(slice_trimmed(line, start, end)))
                .collect()
        })
        .collect();

    let mut table = DataTable::empty();
    table.columns = columns;
    table.rows = rows;
    table.source_path = Some(path.to_string_lossy().to_string());
    table.format_name = Some("Fixed-Width".to_string());
    if take < total_data {
        table.total_rows = Some(total_data);
    }
    crate::formats::csv_reader::type_text_columns(&mut table);
    Ok(table)
}

/// Infer field `(start, end)` char ranges (end exclusive) from sampled rows.
/// A position is a "gap" when it is blank in every sampled line; fields are the
/// maximal runs of non-gap positions. Returns a single full-width field when no
/// gaps are found (e.g. a single-column file).
fn infer_field_ranges(rows: &[Vec<char>]) -> Vec<(usize, usize)> {
    let sample = &rows[..rows.len().min(SAMPLE_LINES)];
    let width = sample.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return vec![(0, 0)];
    }

    // gap[p] == true when column p is blank (space or past end) in every line.
    let is_gap = |p: usize| {
        sample
            .iter()
            .all(|line| line.get(p).map(|c| *c == ' ').unwrap_or(true))
    };

    let mut ranges = Vec::new();
    let mut start: Option<usize> = None;
    for p in 0..width {
        if is_gap(p) {
            if let Some(s) = start.take() {
                ranges.push((s, p));
            }
        } else if start.is_none() {
            start = Some(p);
        }
    }
    if let Some(s) = start {
        ranges.push((s, width));
    }

    if ranges.is_empty() {
        ranges.push((0, width));
    }
    ranges
}

/// Two stretches one space apart that are one column, split because a short
/// file lines a space up on every line: a value holding one (`Zürich Łódź`,
/// `2024-01-05 10:00`) leaves a stretch with no name over it, a name holding
/// one (`Unit price`) a stretch with no value under it, its words touching
/// the gap on both sides (two names are further apart in the header).
///
/// ponytail: an entirely empty column one space from its neighbour joins it
/// too; the file alone cannot tell it from a name with a space.
fn join_split(ranges: Vec<(usize, usize)>, rows: &[Vec<char>]) -> Vec<(usize, usize)> {
    let header = &rows[0];
    let data = &rows[1..rows.len().min(SAMPLE_LINES)];
    let unnamed = |s, e| slice_trimmed(header, s, e).is_empty();
    let no_values =
        |s, e| !data.is_empty() && data.iter().all(|l| slice_trimmed(l, s, e).is_empty());
    let named_at = |p: usize| header.get(p).is_some_and(|c| *c != ' ');
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match out.last_mut() {
            Some(last)
                if last.1 + 1 == start
                    && (unnamed(start, end)
                        || (named_at(last.1 - 1)
                            && named_at(start)
                            && (no_values(last.0, last.1) || no_values(start, end)))) =>
            {
                last.1 = end;
            }
            _ => out.push((start, end)),
        }
    }
    out
}

/// Slice `line[start..end]` (clamped to the line length) and trim surrounding
/// whitespace.
fn slice_trimmed(line: &[char], start: usize, end: usize) -> String {
    let end = end.min(line.len());
    if start >= end {
        return String::new();
    }
    line[start..end]
        .iter()
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
#[path = "fwf_reader_tests.rs"]
mod tests;
