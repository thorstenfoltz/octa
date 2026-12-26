use crate::data::{CellValue, DataTable};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Where the partition files land.
///
/// Two independent questions - is there a folder per value, and is the file
/// named after the value or numbered - would be a two-by-two matrix to
/// explain. Presenting the four useful combinations as one list instead is
/// what makes the dialog readable: the user picks a shape, not two switches.
///
/// `Flat` is the original behaviour and stays the default. All four write the
/// same rows, and all four can be reopened as one table (the partition column
/// is written into every file), so the choice is only about the names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PartitionLayout {
    /// `new_york.csv` - one file per value, named after it.
    #[default]
    Flat,
    /// `New York/part-0001.csv` - a folder per value, numbered file inside.
    Folder,
    /// `city=New York/data.csv` - the lakehouse convention.
    Hive,
    /// `city=New York/part-0001.csv` - the lakehouse convention, with the
    /// part-file naming Spark and friends actually write.
    HiveParts,
}

impl PartitionLayout {
    /// Every layout, in the order the dialog lists them.
    pub const ALL: &'static [PartitionLayout] =
        &[Self::Flat, Self::Folder, Self::Hive, Self::HiveParts];

    /// The CLI / MCP word for this layout.
    pub fn id(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Folder => "folder",
            Self::Hive => "hive",
            Self::HiveParts => "hive-parts",
        }
    }

    /// i18n key for the radio label.
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Flat => "partition.layout_flat",
            Self::Folder => "partition.layout_folder",
            Self::Hive => "partition.layout_hive",
            Self::HiveParts => "partition.layout_hive_parts",
        }
    }

    /// i18n key for the tooltip.
    pub fn hint_key(self) -> &'static str {
        match self {
            Self::Flat => "partition.layout_flat_hint",
            Self::Folder => "partition.layout_folder_hint",
            Self::Hive => "partition.layout_hive_hint",
            Self::HiveParts => "partition.layout_hive_parts_hint",
        }
    }

    /// Parse the CLI / MCP word. `None` for anything else, so the caller can
    /// name the valid words in its error. `hive_parts` is accepted alongside
    /// `hive-parts` because both spellings are natural on a command line.
    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim().to_ascii_lowercase().replace('_', "-");
        Self::ALL.iter().copied().find(|l| l.id() == t)
    }
}

/// Longest value part of a file or folder name, in bytes. File systems stop at
/// 255 for a whole name, and a part number, the `_2` of a repeat and the
/// format's ending still follow.
const MAX_NAME: usize = 200;
/// Longest a whole folder name gets, `column=` included.
const MAX_FOLDER: usize = 255;

/// `s` cut to at most `max` bytes, never inside a character. A longer name is
/// refused by the file system, which ended a split half way through.
fn cut(s: &str, max: usize) -> &str {
    &s[..s.floor_char_boundary(max)]
}

/// Replace only what cannot appear in a path component.
///
/// Deliberately not `flat_stem`, which the flat layout uses for file stems:
/// a value that lands in a directory name has to survive being read back out
/// of it, so dots, dashes, spaces and case are kept as they are.
fn path_safe(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect()
}

/// A flat file's name: the tidy-up a SQL name gets (lower case, anything
/// but a letter or digit an underscore, `t_` before a leading digit, `table`
/// when nothing is left), but letters and digits of every alphabet stay, so
/// `Москва` is `москва.csv` and not `table.csv`.
fn flat_stem(value: &str) -> String {
    let folded: String = value
        .chars()
        .flat_map(|c| if c.is_alphanumeric() { c } else { '_' }.to_lowercase())
        .collect();
    let stem = cut(folded.trim_matches('_'), MAX_NAME).trim_end_matches('_');
    match stem.chars().next() {
        None => "table".to_string(),
        Some(c) if c.is_ascii_digit() => format!("t_{stem}"),
        Some(_) => stem.to_string(),
    }
}

/// `value` as a folder's own name. A name of nothing but dots and spaces is no
/// folder: `..` is the one above the output folder, and an empty one made the
/// path start at the top of the disk. Dots and spaces at the end go, on every
/// system: Windows makes the folder without them and then does not find the
/// name it was given, which ended the split.
fn folder_name(value: &str) -> String {
    let name = path_safe(value);
    let name = cut(&name, MAX_FOLDER);
    let kept = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        "__empty__".to_string()
    } else if kept.is_empty() {
        "_".repeat(name.chars().count())
    } else {
        kept.to_string()
    }
}

/// What Hive names the folder of rows without a value. Spark, DuckDB, Athena
/// and pandas read it as empty; `__null__` was a text to all of them.
const HIVE_NULL: &str = "__HIVE_DEFAULT_PARTITION__";

/// `<col>=<value>` for one Hive partition directory, percent-encoded the way
/// Hive itself does it, so a reader gets `a/b` back and not `a_b`.
pub fn hive_dir_name(col: &str, value: &str) -> String {
    let col = hive_escape(col, MAX_FOLDER / 2);
    if value == NULL_KEY {
        return format!("{col}={HIVE_NULL}");
    }
    let value = hive_escape(value, MAX_FOLDER - 1 - col.len());
    format!("{col}={value}")
}

/// `s` with the characters Hive escapes as `%2F` and the like, plus those
/// Windows refuses, at most `max` bytes long.
fn hive_escape(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        // Windows drops a dot or space at the end of a name.
        let last = chars.peek().is_none();
        let escape = c.is_ascii_control()
            || "\"#%'*/:<=>?\\{[]^|".contains(c)
            || (last && matches!(c, '.' | ' '));
        let piece = if escape {
            format!("%{:02X}", c as u32)
        } else {
            c.to_string()
        };
        if out.len() + piece.len() > max {
            break;
        }
        out += &piece;
    }
    // Only a cut leaves one here: the value's own last one is escaped above.
    out.truncate(out.trim_end_matches(['.', ' ']).len());
    out
}

/// The path one partition is written to, relative to the output folder, when
/// no row or size limit is set.
///
/// **The single source of truth for partition naming.** The writer joins this
/// onto the output directory and the dialog shows it as a preview, so what is
/// on screen before you press Apply is literally what lands on disk. The
/// numbered layouts count files per folder, so without a limit every folder
/// holds `part-0001`.
pub fn partition_path(layout: PartitionLayout, col_name: &str, value: &str, ext: &str) -> String {
    match layout {
        PartitionLayout::Flat => format!("{}.{ext}", flat_stem(value)),
        PartitionLayout::Folder => format!("{}/part-0001.{ext}", folder_name(value)),
        PartitionLayout::Hive => format!("{}/data.{ext}", hive_dir_name(col_name, value)),
        PartitionLayout::HiveParts => {
            format!("{}/part-0001.{ext}", hive_dir_name(col_name, value))
        }
    }
}

/// Part `part` (1-based) of the file `base_rel` names, once a row or size
/// limit splits it. Flat files keep their stem (`berlin_part_0001.csv`); the
/// folder layouts number the files inside their folder (`part-0002.csv`),
/// which also turns Hive's single `data.csv` into numbered parts. The `_2`
/// [`unique_rel`] gave a second value in one folder stays (`part-0001_2.csv`).
pub fn part_path(layout: PartitionLayout, base_rel: &str, ext: &str, part: usize) -> String {
    let stem = base_rel
        .strip_suffix(&format!(".{ext}"))
        .unwrap_or(base_rel);
    match layout {
        PartitionLayout::Flat => format!("{stem}_part_{part:04}.{ext}"),
        _ => {
            let (dir, file) = stem.rsplit_once('/').unwrap_or(("", stem));
            let again = file
                .strip_prefix("part-0001")
                .or_else(|| file.strip_prefix("data"))
                .unwrap_or_default();
            format!("{dir}/part-{part:04}{again}.{ext}")
        }
    }
}

/// `rel`, or with `_2`, `_3`, ... before its ending when another value of this
/// split already has that file.
///
/// Every layout needs it: `flat_stem` folds `New York` and `new-york` into
/// `new_york`, `a/b` and `a_b` are both the plain folder `a_b`, and two long
/// values can start alike. The later value once wrote over the earlier one. A
/// folder keeps its name and gets a second file, because the name is what a
/// reader of Hive folders takes the value from.
pub fn unique_rel(rel: &str, ext: &str, seen: &mut HashSet<String>) -> String {
    let ending = format!(".{ext}");
    let stem = rel.strip_suffix(&ending).unwrap_or(rel);
    crate::data::unique_file_name(stem, &ending, seen)
}

/// Row indices per distinct value of `col`, value-sorted; row order within a
/// group is preserved. Null groups under "__null__".
fn group_rows(table: &DataTable, col: usize) -> Vec<(String, Vec<usize>)> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for row in 0..table.row_count() {
        groups
            .entry(group_key(table.get(row, col)))
            .or_default()
            .push(row);
    }
    groups.into_iter().collect()
}

/// The group a null cell falls into.
const NULL_KEY: &str = "__null__";

/// The text a cell is grouped by: its display text, `NULL_KEY` for null.
fn group_key(cell: Option<&CellValue>) -> String {
    match cell {
        Some(CellValue::Null) | None => NULL_KEY.to_string(),
        Some(v) => v.to_string(),
    }
}

/// The rows at `idxs` as their own table (edits applied, columns kept).
fn take_rows(table: &DataTable, idxs: &[usize]) -> DataTable {
    let mut out = DataTable::empty();
    out.columns = table.columns.clone();
    out.rows = idxs
        .iter()
        .map(|&r| {
            (0..table.col_count())
                .map(|c| table.get(r, c).cloned().unwrap_or(CellValue::Null))
                .collect()
        })
        .collect();
    out.structural_changes = true;
    out
}

/// One table per distinct value of `col`, null cells under `__null__`. Row
/// order within a group is preserved; groups are returned value-sorted.
pub fn partition_table(table: &DataTable, col: usize) -> Vec<(String, DataTable)> {
    group_rows(table, col)
        .into_iter()
        .map(|(value, idxs)| (value, take_rows(table, &idxs)))
        .collect()
}

/// Data rows Excel holds on one sheet: 1,048,576 rows less the header.
pub const MAX_SHEET_ROWS: usize = crate::formats::xlsx_pivot::MAX_DATA_ROWS;

/// Rows per sheet: the user's limit, never more than Excel holds.
fn rows_per_sheet(max_rows: Option<usize>) -> usize {
    max_rows.unwrap_or(MAX_SHEET_ROWS).clamp(1, MAX_SHEET_ROWS)
}

/// The sheet name for a group's value, unique in `taken` ignoring case:
/// Excel's forbidden characters replaced, cut to 31 characters, `(empty)`
/// for an empty or null value, and " (2)", " (3)" after a name already
/// taken. A group spilling past the row limit asks again with the same
/// value, so its next sheet is `Name (2)` by the same numbering.
pub fn sheet_name(value: &str, taken: &mut Vec<String>) -> String {
    let base = if value == NULL_KEY || value.trim().is_empty() {
        "(empty)"
    } else {
        value
    };
    crate::formats::xlsx_style::sanitize_sheet_name_with(base, taken, |n| format!(" ({n})"))
}

/// `<source stem>_by_<column>.xlsx`: the one file a split into sheets writes.
pub fn workbook_name(source_stem: &str, col_name: &str) -> String {
    let (stem, col) = (path_safe(source_stem), path_safe(col_name));
    let (stem, col) = (cut(&stem, MAX_NAME / 2), cut(&col, MAX_NAME / 2));
    format!("{stem}_by_{col}.xlsx")
}

/// How many groups a split by `col` makes. The dialog's preview counts the
/// sheets with it; keyed exactly as [`group_rows`] keys them.
pub fn distinct_count(table: &DataTable, col: usize) -> usize {
    (0..table.row_count())
        .map(|row| group_key(table.get(row, col)))
        .collect::<std::collections::HashSet<_>>()
        .len()
}

/// One sheet of a split into one workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedSheet {
    /// The group's value; `None` for null cells.
    pub value: Option<String>,
    pub name: String,
    /// Row indices into the source table.
    pub rows: Vec<usize>,
}

/// One sheet a split into one workbook wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct WrittenSheet {
    pub value: Option<String>,
    pub name: String,
    pub rows: usize,
}

/// Every sheet of a split by `col` into one workbook, in the order the files
/// of a split are written (value order), each group cut into sheets of at
/// most `max_rows` rows and never more than Excel holds.
pub fn plan_sheets(table: &DataTable, col: usize, max_rows: Option<usize>) -> Vec<PlannedSheet> {
    let per_sheet = rows_per_sheet(max_rows);
    let mut taken = Vec::new();
    let mut out = Vec::new();
    for (value, idxs) in group_rows(table, col) {
        let shown = (value != NULL_KEY).then(|| value.clone());
        for chunk in idxs.chunks(per_sheet) {
            out.push(PlannedSheet {
                value: shown.clone(),
                name: sheet_name(&value, &mut taken),
                rows: chunk.to_vec(),
            });
        }
    }
    out
}

/// Split `table` by `col` into ONE workbook at `out`, a sheet per value.
///
/// The one code path behind the dialog's "All in one Excel workbook", CLI
/// `--partition-workbook` and the tool's `one_workbook`. The workbook is
/// written by `write_workbook`, the Export workbook writer, in one call, so
/// the cancel flag is honoured while the sheets are cut, not during the write.
///
/// ponytail: every sheet is built in memory before the write, about twice
/// the table at the peak. Streaming sheets through `write_workbook_inner`
/// would lift that if a split into sheets ever runs out of memory.
pub fn write_sheets(
    table: &DataTable,
    col: usize,
    max_rows: Option<usize>,
    out: &Path,
    cancel: &AtomicBool,
) -> anyhow::Result<SplitOutcome> {
    if col >= table.col_count() {
        anyhow::bail!("column {} is not in the table", col + 1);
    }
    if max_rows == Some(0) {
        anyhow::bail!("the row limit must be at least 1");
    }
    let plan = plan_sheets(table, col, max_rows);
    if plan.is_empty() {
        anyhow::bail!("the table has no rows to split");
    }
    let mut tables = Vec::with_capacity(plan.len());
    for sheet in &plan {
        if cancel.load(Ordering::Relaxed) {
            return Ok(SplitOutcome {
                cancelled: true,
                ..Default::default()
            });
        }
        tables.push(take_rows(table, &sheet.rows));
    }
    ensure_parent(out)?;
    let sheets: Vec<(
        String,
        &DataTable,
        Option<&crate::formats::write_options::TableStyle>,
    )> = plan
        .iter()
        .zip(&tables)
        .map(|(s, t)| (s.name.clone(), t, None))
        .collect();
    crate::formats::excel_reader::write_workbook(out, &sheets)?;
    Ok(SplitOutcome {
        parts: vec![WrittenPart {
            value: None,
            path: out.to_path_buf(),
            rows: table.row_count(),
        }],
        sheets: plan
            .into_iter()
            .map(|s| WrittenSheet {
                value: s.value,
                name: s.name,
                rows: s.rows.len(),
            })
            .collect(),
        cancelled: false,
    })
}

/// What to split by. At least one of the three limits is set
/// ([`SplitSpec::validate`]); they combine: by column, then each group
/// chunked by rows and/or size.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SplitSpec {
    /// Split by this column's distinct values first.
    pub column: Option<usize>,
    /// Naming when `column` is set; ignored without one.
    pub layout: PartitionLayout,
    /// At most this many rows per file.
    pub max_rows: Option<usize>,
    /// At most this many bytes per file. Parts land a little under it.
    pub max_bytes: Option<u64>,
}

impl SplitSpec {
    /// Whether files are chunked, which numbers every one of them.
    pub fn is_limited(&self) -> bool {
        self.max_rows.is_some() || self.max_bytes.is_some()
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.column.is_none() && !self.is_limited() {
            anyhow::bail!("choose a column, a row limit or a size limit to split by");
        }
        if self.max_rows == Some(0) {
            anyhow::bail!("the row limit must be at least 1");
        }
        if self.max_bytes == Some(0) {
            anyhow::bail!("the size limit must be more than 0 bytes");
        }
        Ok(())
    }
}

/// One file a split wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct WrittenPart {
    /// The column value of its group, `None` when not split by a column.
    pub value: Option<String>,
    pub path: PathBuf,
    pub rows: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SplitOutcome {
    pub parts: Vec<WrittenPart>,
    /// The sheets of a split into one workbook; empty for a split into files.
    pub sheets: Vec<WrittenSheet>,
    /// Stopped by the caller's cancel flag; `parts` holds what was written.
    pub cancelled: bool,
}

/// Rows written for the first size measurement of a group.
const TRIAL_ROWS: usize = 1_000;
/// Aim under the limit so the re-measure rarely has to rewrite.
const SIZE_MARGIN: f64 = 0.95;

/// The base name (no part number) of one group's output.
fn base_rel(
    spec: &SplitSpec,
    col_name: &str,
    value: Option<&str>,
    source_stem: &str,
    ext: &str,
    seen: &mut HashSet<String>,
) -> (PartitionLayout, String) {
    match value {
        Some(v) => {
            let rel = partition_path(spec.layout, col_name, v, ext);
            (spec.layout, unique_rel(&rel, ext, seen))
        }
        None => (
            PartitionLayout::Flat,
            format!("{}.{ext}", cut(&path_safe(source_stem), MAX_NAME)),
        ),
    }
}

/// What the dialog shows: the first file each of `values` would get (or the
/// whole table's first file without a column), named exactly as
/// [`write_split`] names them.
pub fn preview_paths(
    spec: &SplitSpec,
    col_name: &str,
    values: &[String],
    source_stem: &str,
    ext: &str,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let one = |value: Option<&str>, seen: &mut HashSet<String>| {
        let (layout, base) = base_rel(spec, col_name, value, source_stem, ext, seen);
        if spec.is_limited() {
            part_path(layout, &base, ext, 1)
        } else {
            base
        }
    };
    if spec.column.is_none() {
        return vec![one(None, &mut seen)];
    }
    values.iter().map(|v| one(Some(v), &mut seen)).collect()
}

fn ensure_parent(path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

fn rows_for(limit: u64, bytes_per_row: f64) -> usize {
    ((limit as f64 / bytes_per_row.max(1e-9)) * SIZE_MARGIN)
        .floor()
        .max(1.0) as usize
}

/// The caller's side of a split: how a file is written, how to stop, and
/// what to tell the user after each file. Bundled so `write_split` stays
/// under clippy's argument limit without silencing it.
pub struct SplitIo<'a> {
    pub write: &'a mut dyn FnMut(&DataTable, &Path) -> anyhow::Result<()>,
    pub cancel: &'a AtomicBool,
    pub progress: &'a mut dyn FnMut(usize, &Path),
}

/// Split `table` per `spec` into `out_dir`, writing each file with `io.write`.
///
/// The one code path behind the dialog, `--partition-by` / `--split-rows` /
/// `--split-size` and the `partition_table` tool. A size limit is met by
/// writing a part, measuring it, and rewriting it smaller when it came out
/// too big, which works for every format including compressed Parquet whose
/// size cannot be predicted.
///
/// ponytail: parts land near the limit, not packed to the byte; a binary
/// search over the row count would pack them if anyone ever needs that.
pub fn write_split(
    table: &DataTable,
    spec: &SplitSpec,
    out_dir: &Path,
    ext: &str,
    source_stem: &str,
    io: SplitIo<'_>,
) -> anyhow::Result<SplitOutcome> {
    spec.validate()?;
    // A size limit measures the written file, and a folder has no such size.
    if spec.max_bytes.is_some()
        && crate::formats::FormatRegistry::new()
            .reader_for_path(Path::new(&format!("part.{}", ext.trim_start_matches('.'))))
            .is_some_and(|r| r.writes_a_folder())
    {
        anyhow::bail!(
            "a size limit needs the parts to be files, and .{} writes each part as a folder. Use \
             a row limit instead.",
            ext.trim_start_matches('.')
        );
    }
    let SplitIo {
        write,
        cancel,
        progress,
    } = io;
    let col_name = spec
        .column
        .and_then(|c| table.columns.get(c))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    let groups: Vec<(Option<String>, Vec<usize>)> = match spec.column {
        Some(c) => group_rows(table, c)
            .into_iter()
            .map(|(v, idxs)| (Some(v), idxs))
            .collect(),
        None => vec![(None, (0..table.row_count()).collect())],
    };

    let mut seen = HashSet::new();
    let mut out = SplitOutcome::default();
    for (value, idxs) in groups {
        let (layout, base) = base_rel(
            spec,
            &col_name,
            value.as_deref(),
            source_stem,
            ext,
            &mut seen,
        );
        let mut part = 0usize;
        let mut start = 0usize;
        let mut bytes_per_row: Option<f64> = None;
        loop {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                return Ok(out);
            }
            part += 1;
            let rel = if spec.is_limited() {
                part_path(layout, &base, ext, part)
            } else {
                base.clone()
            };
            let path = out_dir.join(&rel);
            ensure_parent(&path)?;
            let remaining = idxs.len() - start;
            let mut n = remaining.min(spec.max_rows.unwrap_or(usize::MAX));
            match spec.max_bytes {
                None => write(&take_rows(table, &idxs[start..start + n]), &path)?,
                Some(limit) => {
                    if let Some(bpr) = bytes_per_row {
                        n = n.min(rows_for(limit, bpr));
                    } else if n > TRIAL_ROWS {
                        write(&take_rows(table, &idxs[start..start + TRIAL_ROWS]), &path)?;
                        let size = std::fs::metadata(&path)?.len();
                        n = n.min(rows_for(limit, size as f64 / TRIAL_ROWS as f64));
                    }
                    loop {
                        write(&take_rows(table, &idxs[start..start + n]), &path)?;
                        let size = std::fs::metadata(&path)?.len();
                        if size <= limit {
                            if n > 0 {
                                bytes_per_row = Some(size as f64 / n as f64);
                            }
                            break;
                        }
                        if n <= 1 {
                            let _ = std::fs::remove_file(&path);
                            if n == 0 {
                                anyhow::bail!(
                                    "an empty file is {size} bytes, over the size limit of {limit} bytes"
                                );
                            }
                            anyhow::bail!(
                                "the file holding only row {} is {size} bytes, over the size limit of {limit} bytes",
                                idxs[start] + 1
                            );
                        }
                        let shrunk = (n as f64 * (limit as f64 / size as f64) * SIZE_MARGIN).floor()
                            as usize;
                        n = shrunk.clamp(1, n - 1);
                    }
                }
            }
            out.parts.push(WrittenPart {
                value: value.clone(),
                path: path.clone(),
                rows: n,
            });
            progress(out.parts.len(), &path);
            start += n;
            if start >= idxs.len() {
                break;
            }
        }
    }
    Ok(out)
}

/// `25MB`, `500 KB`, `1.5GB`, `2MiB`, or plain bytes. KB/MB/GB are decimal
/// (1 MB = 1,000,000 bytes), the safe reading of an upload limit; KiB/MiB/GiB
/// are binary. Case and a space before the unit do not matter.
pub fn parse_size(s: &str) -> Result<u64, String> {
    let t = s.trim().to_ascii_lowercase();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let mult: f64 = match unit.trim() {
        "" | "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => return Err(format!("unknown size unit in {s:?}; use KB, MB or GB")),
    };
    let n: f64 = num
        .parse()
        .map_err(|_| format!("{s:?} is not a size like 25MB"))?;
    let bytes = (n * mult).round();
    if bytes < 1.0 {
        return Err(format!("{s:?} must be more than 0 bytes"));
    }
    Ok(bytes as u64)
}

#[cfg(test)]
#[path = "partition_tests.rs"]
mod tests;
