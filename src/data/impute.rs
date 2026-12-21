use crate::data::decimal::{Exact, Sum, break_tie, number_cell, widen_type};
use crate::data::transform::fill::{fill_down, fill_up};
use crate::data::{CellValue, DataTable, column_type_from_cells, is_numeric_data_type};

#[derive(Debug, Clone, PartialEq)]
pub enum ImputeStrategy {
    Mean,
    Median,
    Mode,
    Constant(String),
    ForwardFill,
    BackwardFill,
}

fn is_missing(v: Option<&CellValue>) -> bool {
    matches!(v, None | Some(CellValue::Null))
        || matches!(v, Some(CellValue::String(s)) if s.is_empty())
}

/// A cell as a number, or `None` when it is not one. `NaN` and the infinities
/// are treated as missing (see the same helper in
/// [`outliers`](crate::data::outliers)): they are how R and pandas spell a
/// missing number in a CSV, and averaging or sorting them is meaningless.
fn numeric(v: &CellValue) -> Option<f64> {
    let n = match v {
        CellValue::Int(i) => *i as f64,
        CellValue::Float(f) => *f,
        CellValue::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

/// A number cell's exact value, its text read trimmed as [`numeric`] reads it.
fn exact(v: &CellValue) -> Option<Exact> {
    match v {
        CellValue::String(s) => Exact::parse(s.trim()),
        other => Exact::of_cell(other),
    }
}

fn is_whole_type(data_type: &str) -> bool {
    data_type.starts_with("Int") || data_type.starts_with("UInt")
}

/// Fill `col` in place, each filled cell an undoable edit, and widen a number column
/// whose type has no place for the fill: the mean of 1 and 2 is 1.5, which a save as
/// `Int64` would leave out. Every surface fills through this.
pub fn fill_column(
    table: &mut DataTable,
    col: usize,
    strategy: &ImputeStrategy,
) -> anyhow::Result<()> {
    let values = impute_column(table, col, strategy)?;
    let mut data_type = table.columns[col].data_type.clone();
    if !is_whole_type(&data_type) {
        widen_type(&mut data_type, &values);
    } else if values
        .iter()
        .any(|v| numeric(v).is_some_and(|n| n.fract() != 0.0))
    {
        // Text someone filled in (`unknown`) leaves the type alone: the save names it.
        data_type = Some(column_type_from_cells(&values))
            .filter(|t| is_numeric_data_type(t))
            .unwrap_or(data_type);
    }
    for (row, value) in values.into_iter().enumerate() {
        if table.get(row, col) != Some(&value) {
            table.set(row, col, value);
        }
    }
    table.convert_column(col, &data_type);
    Ok(())
}

/// Return `col`'s values with missing cells (null / empty string) filled per strategy.
pub fn impute_column(
    table: &DataTable,
    col: usize,
    strategy: &ImputeStrategy,
) -> anyhow::Result<Vec<CellValue>> {
    let n = table.row_count();
    let cur: Vec<CellValue> = (0..n)
        .map(|r| table.get(r, col).cloned().unwrap_or(CellValue::Null))
        .collect();
    match strategy {
        ImputeStrategy::ForwardFill => return Ok(fill_down(table, col)),
        ImputeStrategy::BackwardFill => return Ok(fill_up(table, col)),
        _ => {}
    }
    let fill: CellValue = match strategy {
        ImputeStrategy::Mean | ImputeStrategy::Median => {
            let mut nums: Vec<(f64, &CellValue)> = cur
                .iter()
                .filter(|v| !is_missing(Some(v)))
                .filter_map(|v| Some((numeric(v)?, v)))
                .collect();
            if nums.is_empty() {
                anyhow::bail!("no numeric values to compute {:?}", strategy);
            }
            let whole = is_whole_type(&table.columns[col].data_type);
            // Worked out on the digits, as a sum is: the mean of 10.10, 0.20, 5
            // and 7.5 is 5.7, where floats made it 5.699999999999999 and a
            // decimal column widened to hold all fifteen places.
            let number = |exact: Option<Exact>, value: f64| match exact.map(Exact::to_cell) {
                Some(CellValue::Int(n)) if !whole => {
                    number_cell(&n.to_string()).unwrap_or(CellValue::Int(n))
                }
                Some(cell) => cell,
                // Past 2^53 a float no longer says which whole number it was.
                None if whole && value.fract() == 0.0 && value.abs() < 9e15 => {
                    CellValue::Int(value as i64)
                }
                None => CellValue::Float(value),
            };
            if matches!(strategy, ImputeStrategy::Mean) {
                let mut sum = Sum::default();
                for (n, v) in &nums {
                    sum.add(exact(v), *n);
                }
                number(
                    sum.exact().and_then(|e| e.div_count(nums.len())),
                    sum.mean(),
                )
            } else {
                nums.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| break_tie(a.1, b.1)));
                let m = nums.len() / 2;
                match (nums[m - usize::from(nums.len().is_multiple_of(2))], nums[m]) {
                    ((_, low), (_, high)) if low == high => high.clone(),
                    ((_, CellValue::Int(low)), (_, CellValue::Int(high)))
                        if low.wrapping_add(*high) % 2 == 0 =>
                    {
                        CellValue::Int(low.midpoint(*high))
                    }
                    ((low, a), (high, b)) => number(
                        exact(a)
                            .zip(exact(b))
                            .and_then(|(a, b)| a.checked_add(b)?.div_count(2)),
                        (low + high) / 2.0,
                    ),
                }
            }
        }
        ImputeStrategy::Mode => {
            use std::cmp::Reverse;
            use std::collections::HashMap;
            // How often each value stands, and the row it stands in first: of two
            // equally common values the earlier one wins, the same on every run.
            let mut counts: HashMap<String, (usize, Reverse<usize>)> = HashMap::new();
            for (row, v) in cur.iter().enumerate().filter(|(_, v)| !is_missing(Some(v))) {
                let seen = counts.entry(v.to_string()).or_insert((0, Reverse(row)));
                seen.0 += 1;
            }
            let (_, Reverse(first)) = counts
                .into_values()
                .max()
                .ok_or_else(|| anyhow::anyhow!("no values to compute mode"))?;
            cur[first].clone()
        }
        // A time column reads the value as its own type, as a number column
        // reads a number.
        ImputeStrategy::Constant(s) => {
            let data_type = table.columns[col].data_type.as_str();
            match crate::data::times::typed_cell(data_type, s) {
                Some(cell) => cell,
                // A text column takes the text as typed, as pandas' fillna and
                // a spreadsheet do: `7` in a column of names is the text 7.
                None if matches!(data_type, "Utf8" | "LargeUtf8" | "Utf8View") => {
                    CellValue::String(s.clone())
                }
                // `00000` is a code, never the number 0.
                None if crate::data::num_parse::loses_leading_zero(s) => {
                    CellValue::String(s.clone())
                }
                None => match s.parse::<i64>() {
                    Ok(i) => CellValue::Int(i),
                    Err(_) => match s.parse::<f64>() {
                        Ok(f) => CellValue::Float(f),
                        Err(_) => CellValue::String(s.clone()),
                    },
                },
            }
        }
        ImputeStrategy::ForwardFill | ImputeStrategy::BackwardFill => unreachable!(),
    };
    Ok(cur
        .into_iter()
        .map(|v| {
            if is_missing(Some(&v)) {
                fill.clone()
            } else {
                v
            }
        })
        .collect())
}

#[cfg(test)]
#[path = "impute_tests.rs"]
mod tests;
