//! Sort by your own order: a column's values in the order the user arranged
//! them (`Low, Medium, High`, `Mon .. Sun`) instead of letter order.
//!
//! The order is a list of values, matched to cells by their shown text with
//! case and outer spaces ignored. A value not in the list comes after every
//! listed one, in the usual order, so a value that turns up later (a recipe
//! replayed on next month's file) still lands somewhere sensible. Descending
//! reverses the list, and the unlisted values stay after it.
//!
//! The lists are never typed: the Multi-sort dialog lists the column's own
//! values ([`values_of`]) and the user moves them, or [`arrange`] puts them
//! in weekday or month order from the short names the UI language already
//! has, English as well.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::sort_key::in_order;
use super::{CellValue, DataTable, TextOrder};

/// The dialog lists at most this many values; a column with more is no
/// list anybody arranges by hand.
pub const MAX_VALUES: usize = 1000;

/// One sort key: a column, its direction and, when not empty, its own order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SortSpec {
    pub col: usize,
    pub ascending: bool,
    /// The values in the wanted order. Empty = the usual order.
    pub order: Vec<String>,
}

impl SortSpec {
    pub fn new(col: usize, ascending: bool) -> Self {
        Self {
            col,
            ascending,
            order: Vec::new(),
        }
    }
}

/// How a cell's text and a listed value are compared.
pub fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Each row's place in `order` (None = not listed), read once per sort so
/// the comparison allocates nothing.
pub(crate) fn ranks(table: &DataTable, col: usize, order: &[String]) -> Vec<Option<usize>> {
    let mut place: HashMap<String, usize> = HashMap::new();
    for (i, v) in order.iter().enumerate() {
        let key = fold(v);
        if !key.is_empty() {
            place.entry(key).or_insert(i);
        }
    }
    table
        .rows
        .iter()
        .map(|r| match r.get(col) {
            None | Some(CellValue::Null) => None,
            Some(c) => place.get(&fold(&c.to_string())).copied(),
        })
        .collect()
}

/// Two rows by their places: listed before unlisted whatever the direction,
/// listed ones by place (reversed descending); `None` when both are
/// unlisted and the usual comparison decides.
pub(crate) fn cmp_ranks(a: Option<usize>, b: Option<usize>, ascending: bool) -> Option<Ordering> {
    match (a, b) {
        (Some(x), Some(y)) if ascending => Some(x.cmp(&y)),
        (Some(x), Some(y)) => Some(y.cmp(&x)),
        (Some(_), None) => Some(Ordering::Less),
        (None, Some(_)) => Some(Ordering::Greater),
        (None, None) => None,
    }
}

/// The column's distinct values as they are shown, in the usual ascending
/// order, at most [`MAX_VALUES`]; true when there were more. Spellings that
/// differ only in case are one value (the first seen is shown). Empty cells
/// are left out: they always sort with the unlisted values.
pub fn values_of(table: &DataTable, col: usize, text_order: TextOrder) -> (Vec<String>, bool) {
    let mut seen: HashMap<String, CellValue> = HashMap::new();
    for row in &table.rows {
        let Some(cell) = row.get(col) else { continue };
        let shown = cell.to_string();
        if matches!(cell, CellValue::Null) || shown.trim().is_empty() {
            continue;
        }
        seen.entry(fold(&shown)).or_insert_with(|| cell.clone());
    }
    let mut cells: Vec<CellValue> = seen.into_values().collect();
    // Equal ones by their text: a hash map gives them in any order.
    cells.sort_by_cached_key(CellValue::to_string);
    let cells: Vec<&CellValue> = cells.iter().collect();
    let sorted = in_order(&cells, text_order);
    let shown = sorted.iter().take(MAX_VALUES);
    (
        shown.map(|&i| cells[i].to_string()).collect(),
        sorted.len() > MAX_VALUES,
    )
}

/// Put `values` in weekday or month order. `names` holds the short-name
/// lists to recognise them by, each in calendar order (Monday first, or
/// January): a value is day or month k when it is one of the k-th names or
/// starts with it and goes on without digits (`Montag`, `Sept.`), so
/// `10月` is never read as `1月`; the longest name that fits decides.
/// Recognised values come first, in calendar order; the rest keep their
/// order behind them.
pub fn arrange(values: &mut [String], names: &[Vec<String>]) {
    let names: Vec<Vec<String>> = names
        .iter()
        .map(|list| list.iter().map(|n| fold(n.trim_end_matches('.'))).collect())
        .collect();
    let place = |v: &String| -> Option<usize> {
        let v = fold(v);
        let v = v.trim_end_matches('.');
        names
            .iter()
            .flat_map(|list| list.iter().enumerate())
            .filter(|(_, n)| {
                !n.is_empty()
                    && v.strip_prefix(n.as_str())
                        .is_some_and(|rest| !rest.chars().any(|c| c.is_ascii_digit()))
            })
            .max_by_key(|(_, n)| n.len())
            .map(|(k, _)| k)
    };
    // Stable: values of one day (`Mon`, `Monday`) and the rest keep their order.
    values.sort_by_key(|v| place(v).unwrap_or(usize::MAX));
}

#[cfg(test)]
#[path = "custom_order_tests.rs"]
mod tests;
