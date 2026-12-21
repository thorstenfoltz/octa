//! Values a typed file has no place for: text typed into a number column, or
//! `2.5` into a column of whole numbers. The writer leaves such a cell empty,
//! so whoever saves says so: the app asks before it writes
//! ([`super::FormatReader::emptied`]), everything else tells afterwards
//! ([`take`]). A format that writes such a column as text instead never comes
//! here.

use std::cell::RefCell;

use crate::data::times::TimeKind;
use crate::data::{CellValue, DataTable, timestamp_timezone};

/// How many columns one action remembers, and how much of a value it shows.
const MAX_REMEMBERED: usize = 100;
const MAX_VALUE_CHARS: usize = 40;

/// The values of one column that a file leaves empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emptied {
    /// Name of the written file, empty until there is one.
    pub file: String,
    pub column: String,
    pub data_type: String,
    pub count: usize,
    /// The first of the values, shortened.
    pub first: String,
}

impl std::fmt::Display for Emptied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {} value(s) in column {} do not fit its type {} and are empty in the file, the \
             first is {}",
            self.file, self.count, self.column, self.data_type, self.first
        )
    }
}

thread_local! {
    static NOTED: RefCell<Vec<Emptied>> = const { RefCell::new(Vec::new()) };
}

/// The values of column `col` that the writer holds nothing for. `is_null`
/// answers for the column as it was built.
pub(crate) fn of(
    table: &DataTable,
    col: usize,
    is_null: impl Fn(usize) -> bool,
) -> Option<Emptied> {
    let mut lost = (0..table.row_count())
        .filter(|&row| is_null(row))
        .filter_map(|row| table.get(row, col))
        .filter(|cell| !is_blank(cell));
    let first = lost.next()?.to_string();
    Some(Emptied {
        file: String::new(),
        column: table.columns[col].name.clone(),
        data_type: table.columns[col].data_type.clone(),
        count: 1 + lost.count(),
        first: match first.char_indices().nth(MAX_VALUE_CHARS) {
            Some((end, _)) => format!("{}...", &first[..end]),
            None => first,
        },
    })
}

/// [`of`] for every column, before anything is written. `built` gives a
/// column the way the writer builds it, `None` for a type that takes any value
/// as text. It is asked only about a column with a cell its type does not
/// plainly take, so an ordinary save costs one look at each cell.
pub(crate) fn before_writing<N: Fn(usize) -> bool>(
    table: &DataTable,
    built: impl Fn(usize) -> Option<N>,
) -> Vec<Emptied> {
    let plain: Vec<Plain> = table
        .columns
        .iter()
        .map(|c| Plain::of(&c.data_type))
        .collect();
    let mut doubtful = vec![false; plain.len()];
    for row in &table.rows {
        for ((cell, plain), doubtful) in row.iter().zip(&plain).zip(&mut doubtful) {
            *doubtful = *doubtful || !plain.takes(cell);
        }
    }
    for (&(_, col), cell) in &table.edits {
        if let (Some(plain), Some(doubtful)) = (plain.get(col), doubtful.get_mut(col)) {
            *doubtful = *doubtful || !plain.takes(cell);
        }
    }
    (0..plain.len())
        .filter(|&col| doubtful[col])
        .filter_map(|col| of(table, col, built(col)?))
        .collect()
}

/// The cells a column takes for sure, told by its type alone.
struct Plain {
    ints: std::ops::RangeInclusive<i64>,
    bools: bool,
    floats: bool,
    dates: bool,
    clocks: bool,
    times: Option<TimeKind>,
}

impl Plain {
    fn of(data_type: &str) -> Self {
        let floats = data_type.starts_with("Float");
        Self {
            ints: match data_type {
                "Int8" => i8::MIN.into()..=i8::MAX.into(),
                "Int16" => i16::MIN.into()..=i16::MAX.into(),
                "Int32" => i32::MIN.into()..=i32::MAX.into(),
                "UInt8" => 0..=u8::MAX.into(),
                "UInt16" => 0..=u16::MAX.into(),
                "UInt32" => 0..=u32::MAX.into(),
                "UInt64" => 0..=i64::MAX,
                "Int64" => i64::MIN..=i64::MAX,
                _ if floats => i64::MIN..=i64::MAX,
                _ => std::ops::RangeInclusive::new(1, 0),
            },
            bools: data_type == "Boolean",
            floats,
            dates: data_type == "Date32",
            // Not in a named zone: an hour the clocks skipped in spring is no
            // moment there. Nor counted in nanoseconds, which end in 2262.
            clocks: data_type.starts_with("Timestamp(")
                && !crate::data::counts_nanoseconds(data_type)
                && timestamp_timezone(data_type)
                    .is_none_or(|z| z == "UTC" || z.starts_with(['+', '-'])),
            times: TimeKind::of_type(data_type),
        }
    }

    fn takes(&self, cell: &CellValue) -> bool {
        match cell {
            CellValue::Null => true,
            CellValue::Int(i) => self.ints.contains(i),
            CellValue::Float(_) => self.floats,
            CellValue::Bool(_) => self.bools,
            CellValue::Date(_) => self.dates,
            CellValue::DateTime(_) => self.clocks,
            CellValue::Time(_) => self.times == Some(TimeKind::Time),
            CellValue::Duration(_) => self.times == Some(TimeKind::Duration),
            _ => false,
        }
    }
}

/// Nothing a reader of the file would miss.
fn is_blank(cell: &CellValue) -> bool {
    match cell {
        CellValue::Null => true,
        CellValue::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

/// A float as the whole number it is. A whole-number column has no place for
/// `2.5`, which was cut to 2.
pub(crate) fn whole(f: f64) -> Option<i64> {
    let range = i64::MIN as f64..i64::MAX as f64;
    (f.fract() == 0.0 && range.contains(&f)).then_some(f as i64)
}

/// Remember what a writer just left empty. A table written in slices comes
/// here once per slice.
pub(crate) fn note(lost: Emptied) {
    NOTED.with_borrow_mut(|noted| {
        let seen = noted.iter_mut().find(|n| {
            n.file == lost.file && n.column == lost.column && n.data_type == lost.data_type
        });
        if let Some(n) = seen {
            n.count += lost.count;
        } else if noted.len() < MAX_REMEMBERED {
            noted.push(lost);
        }
    });
}

/// Whole-file writes end here ([`super::write_atomically`]): what was
/// remembered since the last one belongs to `file`, or to nothing when the
/// write failed (`None`).
pub(crate) fn written(file: Option<&str>) {
    NOTED.with_borrow_mut(|noted| match file {
        Some(file) => noted
            .iter_mut()
            .filter(|n| n.file.is_empty())
            .for_each(|n| n.file = file.to_string()),
        None => noted.retain(|n| !n.file.is_empty()),
    });
}

/// What the files written on this thread since the last call left empty.
pub fn take() -> Vec<Emptied> {
    NOTED.take()
}

#[cfg(test)]
#[path = "emptied_tests.rs"]
mod tests;
