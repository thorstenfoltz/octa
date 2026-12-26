//! What a cell sorts by. Every cell of a column gets one key, and keys compare
//! by one rule: first their kind, then their value. Comparing the cells
//! themselves could go in circles (9 before 10 as numbers, `10` before `1z`
//! and `1z` before `9` as text), and on an order that contradicts itself the
//! standard library's sort panics.

use std::borrow::Cow;
use std::cmp::Ordering;

use super::cell_value::cmp_text;
use super::date_infer::{read_iso, zoned_moment};
use super::{CellValue, TextOrder, decimal, on_every_core};

/// A cell's place in its column: empty, yes and no, numbers, times, dates that
/// name their offset, text, bytes, nested values.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SortKey<'a> {
    Empty,
    Bool(bool),
    /// The cell too: two long numbers can be one float.
    Number(f64, &'a CellValue),
    Time(i64),
    Duration(i64),
    /// The hour its clock shows (0 when every cell names an offset), the
    /// moment in microseconds, and the text.
    Moment(i64, i64, &'a str),
    /// Dates too, which their ISO text puts in order.
    Text(Cow<'a, str>),
    Bytes(String),
    Nested(&'a str),
}

impl<'a> SortKey<'a> {
    /// `numbers`: text that reads as a number is one, in a number column.
    pub(crate) fn of(cell: &'a CellValue, numbers: bool) -> Self {
        match cell {
            CellValue::Null => Self::Empty,
            CellValue::Bool(b) => Self::Bool(*b),
            CellValue::Int(i) => Self::Number(*i as f64, cell),
            CellValue::Float(f) => Self::Number(*f, cell),
            CellValue::String(s) => match s.trim().parse() {
                Ok(number) if numbers => Self::Number(number, cell),
                _ => Self::Text(s.into()),
            },
            CellValue::Date(s) | CellValue::DateTime(s) => Self::Text(s.into()),
            CellValue::Time(ns) => Self::Time(*ns),
            CellValue::Duration(ns) => Self::Duration(*ns),
            CellValue::Binary(_) => Self::Bytes(cell.to_string()),
            CellValue::Nested(s) => Self::Nested(s),
        }
    }

    fn kind(&self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Bool(_) => 1,
            Self::Number(..) => 2,
            Self::Time(_) => 3,
            Self::Duration(_) => 4,
            Self::Moment(..) => 5,
            Self::Text(_) => 6,
            Self::Bytes(_) => 7,
            Self::Nested(_) => 8,
        }
    }

    pub(crate) fn cmp(&self, other: &Self, order: TextOrder) -> Ordering {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            // NaN after every number, as DuckDB and pandas put it.
            (Self::Number(a, x), Self::Number(b, y)) => match a.partial_cmp(b) {
                Some(Ordering::Equal) => decimal::break_tie(x, y),
                Some(unequal) => unequal,
                None => a.is_nan().cmp(&b.is_nan()),
            },
            (Self::Time(a), Self::Time(b)) | (Self::Duration(a), Self::Duration(b)) => a.cmp(b),
            (Self::Moment(h, a, s), Self::Moment(i, b, t)) => (h, a, s).cmp(&(i, b, t)),
            (Self::Text(a), Self::Text(b)) => cmp_text(a, b, order),
            (Self::Bytes(a), Self::Bytes(b)) => a.cmp(b),
            (Self::Nested(a), Self::Nested(b)) => cmp_text(a, b, order),
            _ => self.kind().cmp(&other.kind()),
        }
    }
}

/// The keys of one column's cells. Two dates that name their offset go by the
/// moment: the two 02:30s of an autumn night, or a CSV's `+02:00` beside its
/// `+00:00`.
pub(crate) fn sort_keys<'a>(cells: &[&'a CellValue], numbers: bool) -> Vec<SortKey<'a>> {
    let named = |c: &&CellValue| match c {
        CellValue::DateTime(s) => Some(zoned_moment(s).is_some()),
        _ => None,
    };
    let zoned = cells.iter().any(|c| named(c) == Some(true));
    // Cells that name no offset have no moment, only their clock. Such a
    // column goes by the hour its clocks show, and by the moment within one,
    // where the offsets tell the two halves of a repeated hour apart.
    let mixed = zoned && cells.iter().any(|c| named(c) == Some(false));
    let hour = |clock: chrono::NaiveDateTime| clock.and_utc().timestamp().div_euclid(3600) * 2;
    let moment = |s: &'a str| match zoned_moment(s) {
        Some((utc, offset)) => {
            let clock = utc.checked_add_offset(offset).unwrap_or(utc);
            let at = if mixed { hour(clock) + 1 } else { 0 };
            Some(SortKey::Moment(at, utc.and_utc().timestamp_micros(), s))
        }
        None => {
            let clock = read_iso(s)?.moment;
            let at = clock.and_utc().timestamp_micros();
            Some(SortKey::Moment(hour(clock), at, s))
        }
    };
    let parts: Vec<&[&CellValue]> = cells.chunks(16_384).collect();
    let keys = on_every_core(&parts, |part| {
        let key = |cell: &&'a CellValue| match *cell {
            CellValue::DateTime(s) if zoned => moment(s),
            _ => None,
        };
        (part.iter())
            .map(|cell| key(cell).unwrap_or_else(|| SortKey::of(cell, numbers)))
            .collect::<Vec<_>>()
    });
    keys.into_iter().flatten().collect()
}

/// A stable sort of row numbers on every core. Each core sorts a part, and the
/// sort over all of them finds those parts in order and only merges.
pub(crate) fn sort_rows(rows: &mut [usize], cmp: impl Fn(usize, usize) -> Ordering + Sync) {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    if rows.len() >= 16_384 && cores > 1 {
        let part = rows.len().div_ceil(cores);
        std::thread::scope(|s| {
            for part in rows.chunks_mut(part) {
                s.spawn(|| part.sort_by(|&a, &b| cmp(a, b)));
            }
        });
    }
    rows.sort_by(|&a, &b| cmp(a, b));
}

/// The places of `cells` in ascending order, equal ones as they stand.
pub(crate) fn in_order(cells: &[&CellValue], order: TextOrder) -> Vec<usize> {
    let keys = sort_keys(cells, false);
    let mut places: Vec<usize> = (0..cells.len()).collect();
    sort_rows(&mut places, |a, b| keys[a].cmp(&keys[b], order));
    places
}

#[cfg(test)]
#[path = "sort_key_tests.rs"]
mod tests;
