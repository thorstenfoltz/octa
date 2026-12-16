//! What a save does with a time zone the file cannot hold.
//!
//! A zoned column keeps its zone in its type, its cells hold the clock
//! (`data::date_infer`). Parquet writes both; most formats have nowhere to put
//! the zone, so writing the clock alone loses it without a word. The user
//! picks what happens instead, each time or once in Settings.

use super::undo::UndoAction;
use super::{CellValue, ColumnInfo, DataTable, date_infer, timestamp_timezone};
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
/// something that cannot ask (a batch, the command line, an export). With no
/// answer given the clock is written alone, as it always was. Returns the
/// columns whose zone the file will not hold, by name, so the caller can say.
pub fn settle(table: &mut DataTable, keeps_time_zones: bool, opts: &ZoneOptions) -> Vec<String> {
    if keeps_time_zones {
        return Vec::new();
    }
    let cols = zoned_columns(&table.columns);
    if matches!(opts.save, ZoneSave::Ask | ZoneSave::Lose) {
        return cols
            .iter()
            .map(|&c| table.columns[c].name.clone())
            .collect();
    }
    ZoneFix::new(opts.save, cols, &table.columns, &opts.column_ending).apply(table);
    Vec::new()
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

/// What one save does with the zones of `cols`, settled.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneFix {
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
        Self { way, cols, names }
    }

    /// Do it to a copy that is about to be written. Nothing to undo.
    pub fn apply(&self, table: &mut DataTable) {
        for (i, &col) in self.cols.iter().enumerate() {
            let data_type = table.columns[col].data_type.clone();
            match self.way {
                ZoneSave::Ask => continue,
                ZoneSave::Lose => {}
                ZoneSave::Text => {
                    for row in &mut table.rows {
                        if let Some(text) = row.get(col).and_then(|c| zoned_text(c, &data_type)) {
                            row[col] = text;
                        }
                    }
                }
                ZoneSave::Column => {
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
        for (i, &col) in self.cols.iter().enumerate() {
            let old_type = table.columns[col].data_type.clone();
            let values: Vec<CellValue> = (0..table.row_count())
                .map(|r| table.get(r, col).cloned().unwrap_or(CellValue::Null))
                .collect();
            table.columns[col].data_type = self.new_type();
            table.structural_changes = true;
            table.undo_stack.push(UndoAction::ConvertColumn {
                col_idx: col,
                old_type: old_type.clone(),
                new_type: self.new_type(),
                old_values: values.clone(),
                new_values: values.clone(),
            });
            table.redo_stack.clear();
            if self.way == ZoneSave::Column {
                let zone = timestamp_timezone(&old_type).unwrap_or_default();
                let zones = values.iter().map(|v| zone_cell(Some(v), zone)).collect();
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
