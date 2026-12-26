//! What a save does with a time zone the file cannot hold.
//!
//! A zoned column keeps its zone in its type, its cells hold the clock
//! (`data::date_infer`). Parquet writes both; most formats have nowhere to put
//! the zone, so writing the clock alone loses it without a word. The user
//! picks what happens instead, each time or once in Settings.
//!
//! A column read from a text file can still hold the file's own text, offset
//! and all. [`OffsetFix`] settles those first, for a format that types dates.

use super::undo::UndoAction;
use super::{CellValue, ColumnInfo, DataTable, date_infer, times, timestamp_timezone};
use crate::formats::FormatReader;
use serde::{Deserialize, Serialize};

/// What happens to the zone of a date-and-time column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneSave {
    /// Ask at every save that would lose one.
    #[default]
    Ask,
    /// A plain timestamp, the zone gone.
    Lose,
    /// Text with the zone in it: `2020-07-01 07:35:48 UTC`.
    Text,
    /// A plain timestamp, and the zone in a column of its own.
    Column,
}

impl ZoneSave {
    /// The three ways to write, in the order they are offered.
    pub const WAYS: [ZoneSave; 3] = [ZoneSave::Lose, ZoneSave::Text, ZoneSave::Column];

    /// The word the command line and the MCP tools take for it.
    pub fn parse(word: &str) -> Option<ZoneSave> {
        match word.trim().to_ascii_lowercase().as_str() {
            "lose" => Some(ZoneSave::Lose),
            "text" => Some(ZoneSave::Text),
            "column" => Some(ZoneSave::Column),
            _ => None,
        }
    }

    /// i18n key of the name in Settings and the question.
    pub fn i18n_key(self) -> &'static str {
        match self {
            ZoneSave::Ask => "settings.save_as_ask",
            ZoneSave::Lose => "zonesave.lose",
            ZoneSave::Text => "zonesave.text",
            ZoneSave::Column => "zonesave.column",
        }
    }

    /// i18n key of the sentence that explains it.
    pub fn hint_key(self) -> &'static str {
        match self {
            ZoneSave::Ask => "zonesave.ask_hint",
            ZoneSave::Lose => "zonesave.lose_hint",
            ZoneSave::Text => "zonesave.text_hint",
            ZoneSave::Column => "zonesave.column_hint",
        }
    }
}

/// How the name of an added zone column ends unless Settings says otherwise.
pub const ZONE_ENDING: &str = "_zone";

/// The user's standing answer, kept with the other write options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneOptions {
    pub save: ZoneSave,
    /// What an added column's name ends in, after the name of its column.
    pub column_ending: String,
}

impl Default for ZoneOptions {
    fn default() -> Self {
        Self {
            save: ZoneSave::Ask,
            column_ending: ZONE_ENDING.to_string(),
        }
    }
}

/// Carry the standing answer out on `table`, a copy about to be written by
/// something that cannot ask (a batch, the command line, an export), in the
/// format `writer` (`None` = as text). With no answer given the clock is
/// written alone, as it always was. Returns the columns whose zone the file
/// will not hold, by name, so the caller can say.
pub fn settle(
    table: &mut DataTable,
    writer: Option<&dyn FormatReader>,
    opts: &ZoneOptions,
) -> Vec<String> {
    if writer.is_some_and(|w| w.types_dates()) {
        OffsetFix::of(table).apply(table);
    }
    if writer.is_some_and(|w| w.keeps_time_zones()) {
        return Vec::new();
    }
    let cols = zoned_columns(&table.columns);
    if matches!(opts.save, ZoneSave::Ask | ZoneSave::Lose) {
        cols.iter().for_each(|&c| to_clocks(table, c));
        return cols
            .iter()
            .map(|&c| table.columns[c].name.clone())
            .collect();
    }
    ZoneFix::new(opts.save, cols, &table.columns, &opts.column_ending).apply(table);
    Vec::new()
}

/// `cell` of a column in `zone` that names its own offset, as the clock
/// alone. In the hour a clock change repeats a cell carries one, and a writer
/// without zones then took the moment in UTC for the clock. `None` when it
/// stays.
fn clock_cell(cell: &CellValue, zone: &str) -> Option<CellValue> {
    let CellValue::DateTime(s) = cell else {
        return None;
    };
    let (utc, _) = date_infer::zoned_moment(s)?;
    let clock = date_infer::clock_in(utc, zone);
    // Its own spelling, as its neighbours are written.
    let own =
        clock_of(s).filter(|own| date_infer::read_iso(own).is_some_and(|r| r.moment == clock));
    Some(CellValue::DateTime(
        own.unwrap_or_else(|| date_infer::format_moment(clock)),
    ))
}

/// Every cell of the zoned column `col`, pending edits too, as [`clock_cell`]
/// leaves it.
fn to_clocks(table: &mut DataTable, col: usize) {
    let Some(zone) = timestamp_timezone(&table.columns[col].data_type).map(str::to_string) else {
        return;
    };
    let rows = table.rows.iter_mut().filter_map(|row| row.get_mut(col));
    let edits = table.edits.iter_mut();
    let edits = edits.filter_map(|((_, c), cell)| (*c == col).then_some(cell));
    for cell in rows.chain(edits) {
        if let Some(clock) = clock_cell(cell, &zone) {
            *cell = clock;
        }
    }
}

/// The columns that name a time zone, by index.
pub fn zoned_columns(columns: &[ColumnInfo]) -> Vec<usize> {
    (0..columns.len())
        .filter(|&c| timestamp_timezone(&columns[c].data_type).is_some())
        .collect()
}

/// A date and time `cell` of a column typed `data_type` as text with its zone,
/// in a spelling Octa reads back: `.. UTC`, or the offset (`..+02:00`), which
/// also says which side of a clock change a `Europe/Berlin` clock is on.
/// `None` for a column without a zone and a cell that is no date and time.
pub fn zoned_text(cell: &CellValue, data_type: &str) -> Option<CellValue> {
    let CellValue::DateTime(clock) = cell else {
        return None;
    };
    let zone = timestamp_timezone(data_type)?;
    if date_infer::zoned_moment(clock).is_some() {
        return Some(CellValue::String(clock.clone()));
    }
    let parse = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").ok();
    let offset = parse(clock.trim())
        .and_then(|local| Some((local, date_infer::utc_of(local, zone)?)))
        .and_then(|(local, utc)| {
            let seconds = i32::try_from((local - utc).num_seconds()).ok()?;
            chrono::FixedOffset::east_opt(seconds)
        });
    let text = match offset.map(date_infer::zone_name) {
        Some(name) if name == "UTC" => format!("{clock} UTC"),
        Some(offset) => format!("{clock}{offset}"),
        None => format!("{clock} {zone}"),
    };
    Some(CellValue::String(text))
}

/// Whether the cells of `col` can hold the text of a file with its offset: a
/// date and time column that names no zone, read from a text format. A column
/// a database or Parquet typed keeps its type whatever is put into one cell;
/// the writers read that cell by its own offset.
fn may_hold_offsets(table: &DataTable, col: usize) -> bool {
    let data_type = &table.columns[col].data_type;
    times::is_text_format(table)
        && date_infer::is_datetime_type(data_type)
        && timestamp_timezone(data_type).is_none()
}

/// The columns whose first date and time names its own zone, for a dialog
/// that asks every frame what is at stake.
// ponytail: one value speaks for the column, so a column whose zones differ
// further down is listed too although it stays text.
pub fn offset_columns(table: &DataTable) -> Vec<usize> {
    (0..table.columns.len())
        .filter(|&col| {
            may_hold_offsets(table, col)
                && (0..table.row_count())
                    .find_map(|row| match table.get(row, col) {
                        Some(CellValue::DateTime(s)) => Some(date_infer::zoned_moment(s).is_some()),
                        _ => None,
                    })
                    .unwrap_or(false)
        })
        .collect()
}

/// What becomes of columns whose values carry their own offset in a file that
/// types dates. Values that share one become clocks in it and the column names
/// it; where they differ, or some have none, the column is text and every
/// value stays as it was written.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OffsetFix {
    /// Column index and the zone its values share, `None` = text.
    cols: Vec<(usize, Option<String>)>,
}

impl OffsetFix {
    pub fn of(table: &DataTable) -> Self {
        let cols = (0..table.columns.len())
            .filter(|&col| may_hold_offsets(table, col))
            .filter_map(|col| {
                // A column repeats a few endings, so each is read once: this
                // runs on the window thread, and reading every value took
                // about a second per million rows.
                let mut endings = std::collections::HashMap::new();
                for row in 0..table.row_count() {
                    let (Some(CellValue::DateTime(s)) | Some(CellValue::Date(s))) =
                        table.get(row, col)
                    else {
                        continue;
                    };
                    endings
                        .entry(split_zone(s).1)
                        .or_insert_with(|| date_infer::zoned_moment(s).map(|(_, zone)| zone));
                }
                let zones: std::collections::HashSet<_> = endings.into_values().collect();
                if zones.iter().all(Option::is_none) {
                    return None;
                }
                let one = (zones.len() == 1)
                    .then(|| zones.into_iter().next().flatten())
                    .flatten();
                Some((col, one.map(date_infer::zone_name)))
            })
            .collect();
        Self { cols }
    }

    pub fn is_empty(&self) -> bool {
        self.cols.is_empty()
    }

    /// Give `columns` the types [`Self::apply`] leaves.
    pub fn set_types(&self, columns: &mut [ColumnInfo]) {
        for (col, zone) in &self.cols {
            columns[*col].data_type = zone.as_ref().map_or_else(
                || "Utf8".into(),
                |z| date_infer::datetime_type(Some(z.as_str())),
            );
        }
    }

    /// Do it to a copy that is about to be written, or a slice of one.
    pub fn apply(&self, table: &mut DataTable) {
        self.set_types(&mut table.columns);
        for (col, zone) in &self.cols {
            for row in &mut table.rows {
                if let Some(cell) = row.get_mut(*col)
                    && let Some(new) = offset_cell(cell, zone.as_deref())
                {
                    *cell = new;
                }
            }
        }
    }

    /// Do it to the tab's own table. The caller folds the undo steps.
    fn apply_undoable(&self, table: &mut DataTable) {
        let values = |table: &DataTable, col: usize| -> Vec<CellValue> {
            (0..table.row_count())
                .map(|r| table.get(r, col).cloned().unwrap_or(CellValue::Null))
                .collect()
        };
        let before: Vec<_> = self
            .cols
            .iter()
            .map(|(col, _)| (values(table, *col), table.columns[*col].data_type.clone()))
            .collect();
        self.apply(table);
        // Pending edits from their own values, so dropping one later does not
        // bring back an offset the column no longer has.
        for ((_, col), cell) in &mut table.edits {
            if let Some((_, zone)) = self.cols.iter().find(|(c, _)| c == col)
                && let Some(new) = offset_cell(cell, zone.as_deref())
            {
                *cell = new;
            }
        }
        for ((col_idx, _), (old_values, old_type)) in self.cols.iter().zip(before) {
            let new_values = values(table, *col_idx);
            table.structural_changes = true;
            table.undo_stack.push(UndoAction::ConvertColumn {
                col_idx: *col_idx,
                old_type,
                new_type: table.columns[*col_idx].data_type.clone(),
                old_values,
                new_values,
            });
            table.redo_stack.clear();
        }
    }
}

/// A date and time cut where its zone starts: `2020-07-01T09:35:48` and
/// `+02:00`. The zone is empty when the text names none.
fn split_zone(s: &str) -> (&str, &str) {
    let s = s.trim();
    let end = s
        .get(11..)
        .and_then(|t| t.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.')))
        .map_or(s.len(), |i| i + 11);
    s.split_at(end)
}

/// The clock in a text that names its own zone, as a `DateTime` cell spells
/// it. `None` for text that is written in another way, such as no seconds.
fn clock_of(s: &str) -> Option<String> {
    let (clock, zone) = split_zone(s);
    let b = clock.as_bytes();
    let usual = b.len() >= 19
        && matches!(b[10], b'T' | b' ')
        && [(4, b'-'), (7, b'-'), (13, b':'), (16, b':')]
            .iter()
            .all(|&(i, c)| b[i] == c);
    (usual && !zone.is_empty()).then(|| format!("{} {}", &clock[..10], &clock[11..]))
}

/// `cell` as [`OffsetFix`] leaves it, `None` when it stays.
fn offset_cell(cell: &CellValue, zone: Option<&str>) -> Option<CellValue> {
    match (cell, zone) {
        // Every value is in `zone`, so its clock is the text before the zone.
        (CellValue::DateTime(s), Some(zone)) => clock_of(s)
            .or_else(|| {
                let (utc, _) = date_infer::zoned_moment(s)?;
                Some(date_infer::format_moment(date_infer::clock_in(utc, zone)))
            })
            .map(CellValue::DateTime),
        (CellValue::DateTime(s) | CellValue::Date(s), None) => Some(CellValue::String(s.clone())),
        _ => None,
    }
}

/// What one save does with the zones of `cols`, settled.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneFix {
    /// Done first, so `cols` can name a column that gets its zone here.
    pub offsets: OffsetFix,
    /// Never [`ZoneSave::Ask`]: that is the question, not an answer.
    pub way: ZoneSave,
    /// The zoned columns, by index.
    pub cols: Vec<usize>,
    /// For [`ZoneSave::Column`], the name of each one's new column.
    pub names: Vec<String>,
}

impl ZoneFix {
    /// `way` for `cols`, new columns named after theirs plus `ending`.
    pub fn new(way: ZoneSave, cols: Vec<usize>, columns: &[ColumnInfo], ending: &str) -> Self {
        let names = suggested_names(columns, &cols, ending);
        Self {
            offsets: OffsetFix::default(),
            way,
            cols,
            names,
        }
    }

    /// Do it to a copy that is about to be written. Nothing to undo.
    pub fn apply(&self, table: &mut DataTable) {
        self.offsets.apply(table);
        for (i, &col) in self.cols.iter().enumerate() {
            let data_type = table.columns[col].data_type.clone();
            match self.way {
                ZoneSave::Ask => continue,
                ZoneSave::Lose => to_clocks(table, col),
                ZoneSave::Text => {
                    for row in &mut table.rows {
                        if let Some(text) = row.get(col).and_then(|c| zoned_text(c, &data_type)) {
                            row[col] = text;
                        }
                    }
                }
                ZoneSave::Column => {
                    to_clocks(table, col);
                    let zone = timestamp_timezone(&data_type).unwrap_or_default();
                    for row in &mut table.rows {
                        let cell = zone_cell(row.get(col), zone);
                        row.push(cell);
                    }
                    table.columns.push(ColumnInfo {
                        name: self.names[i].clone(),
                        data_type: "Utf8".into(),
                    });
                }
            }
            table.columns[col].data_type = self.new_type();
        }
    }

    /// Do it to the tab's own table, as one step the user can undo. Only for
    /// the two ways that leave a plain timestamp: as text the column stays a
    /// date and time on screen and only the file holds text.
    pub fn apply_undoable(&self, table: &mut DataTable) {
        if !matches!(self.way, ZoneSave::Lose | ZoneSave::Column) {
            return;
        }
        let start = table.undo_stack.len();
        self.offsets.apply_undoable(table);
        let values = |table: &DataTable, col: usize| -> Vec<CellValue> {
            (0..table.row_count())
                .map(|r| table.get(r, col).cloned().unwrap_or(CellValue::Null))
                .collect()
        };
        for (i, &col) in self.cols.iter().enumerate() {
            let old_type = table.columns[col].data_type.clone();
            let old_values = values(table, col);
            to_clocks(table, col);
            let new_values = values(table, col);
            table.columns[col].data_type = self.new_type();
            table.structural_changes = true;
            table.undo_stack.push(UndoAction::ConvertColumn {
                col_idx: col,
                old_type: old_type.clone(),
                new_type: self.new_type(),
                old_values,
                new_values: new_values.clone(),
            });
            table.redo_stack.clear();
            if self.way == ZoneSave::Column {
                let zone = timestamp_timezone(&old_type).unwrap_or_default();
                let zones = new_values
                    .iter()
                    .map(|v| zone_cell(Some(v), zone))
                    .collect();
                let end = table.columns.len();
                table.insert_text_column(end, self.names[i].clone(), zones);
            }
        }
        table.coalesce_undo_since(start);
    }

    /// The columns [`Self::apply`] leaves, for a writer told them up front.
    pub fn columns(&self, columns: &[ColumnInfo]) -> Vec<ColumnInfo> {
        let mut table = DataTable {
            columns: columns.to_vec(),
            ..DataTable::empty()
        };
        self.apply(&mut table);
        table.columns
    }

    fn new_type(&self) -> String {
        match self.way {
            ZoneSave::Text => "Utf8".to_string(),
            _ => date_infer::datetime_type(None),
        }
    }
}

/// The zone beside `cell`: empty where there is no date and time.
fn zone_cell(cell: Option<&CellValue>, zone: &str) -> CellValue {
    match cell {
        Some(CellValue::DateTime(_)) => CellValue::String(zone.to_string()),
        _ => CellValue::Null,
    }
}

/// A free name for the zone column of each of `cols`: its own plus `ending`.
pub fn suggested_names(columns: &[ColumnInfo], cols: &[usize], ending: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for &c in cols {
        let base = format!("{}{ending}", columns[c].name);
        let name = super::unique_name(&base, |n| name_taken(n, columns, &names));
        names.push(name);
    }
    names
}

/// Whether a column is called `name` already, capitals aside: a database and
/// Excel's own tables hold `Zone` and `zone` for one name.
fn name_taken(name: &str, columns: &[ColumnInfo], others: &[String]) -> bool {
    let name = name.trim().to_lowercase();
    columns
        .iter()
        .map(|c| &c.name)
        .chain(others)
        .any(|n| n.trim().to_lowercase() == name)
}

/// Why `names` cannot name the new columns, as an i18n key.
pub fn names_problem(names: &[String], columns: &[ColumnInfo]) -> Option<&'static str> {
    if names.iter().any(|n| n.trim().is_empty()) {
        return Some("zonesave.name_empty");
    }
    (0..names.len())
        .any(|i| name_taken(&names[i], columns, &names[..i]))
        .then_some("zonesave.name_taken")
}

#[cfg(test)]
#[path = "zone_save_tests.rs"]
mod tests;
