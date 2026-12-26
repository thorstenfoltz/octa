use crate::data::date_infer::{
    DATE_TYPE, DATETIME_TYPE, datetime_type, is_datetime_type, moved_to_zone,
};
use crate::data::decimal::{decimal_cell, decimal_parts};
use crate::data::times::{TimeKind, same_type, text_to_cell, type_from_name, type_unit};
use crate::data::zone_save::zoned_text;
use crate::data::{
    CellValue, ColumnInfo, DataTable, can_convert_value, convert_value, timestamp_timezone,
};

#[derive(Debug, Clone, PartialEq)]
pub struct UnionColumnPlan {
    pub name: String,
    pub include: bool,
    pub target_type: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnionPlan {
    pub columns: Vec<UnionColumnPlan>,
    /// How the plan matched column names. Carried on the plan rather than
    /// passed separately to [`union_tables`], so the matching cannot diverge
    /// from the grouping: a folded plan looking up `Amount` case-sensitively
    /// would find nothing in the source spelling it `amount`, and the whole
    /// column would come back null.
    pub ignore_case: bool,
}

/// Why these columns cannot be told apart once capitals are ignored: one output
/// column has room for only one of the two.
pub(crate) fn twins<'a>(mut columns: impl Iterator<Item = &'a ColumnInfo>) -> Option<String> {
    let mut seen = std::collections::HashMap::new();
    columns.find_map(|c| {
        seen.insert(fold_name(&c.name, true), &c.name).map(|first| {
            format!(
                "columns {first} and {} are the same when capitals are ignored",
                c.name
            )
        })
    })
}

/// Fold a column name for comparison, per the plan's matching rule.
fn fold_name(name: &str, ignore_case: bool) -> String {
    if ignore_case {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

fn is_int(ty: &str) -> bool {
    matches!(
        ty,
        "Int8" | "Int16" | "Int32" | "Int64" | "UInt8" | "UInt16" | "UInt32" | "UInt64"
    )
}

fn is_float(ty: &str) -> bool {
    matches!(ty, "Float16" | "Float32" | "Float64")
}

/// Whole digits an integer type can need, so a decimal widened with it holds
/// every value. `None` for any other type.
fn int_digits(ty: &str) -> Option<u32> {
    Some(match ty {
        "Int8" | "UInt8" => 3,
        "Int16" | "UInt16" => 5,
        "Int32" | "UInt32" => 10,
        "Int64" => 19,
        "UInt64" => 20,
        _ => return None,
    })
}

/// `(whole digits, scale)` of an integer or `Decimal128` type.
fn exact_shape(ty: &str) -> Option<(u32, u32)> {
    if let Some(whole) = int_digits(ty) {
        return Some((whole, 0));
    }
    let (precision, scale) = decimal_parts(ty)?;
    let scale = u32::try_from(scale).ok()?;
    Some((u32::from(precision).saturating_sub(scale), scale))
}

/// Widen two Arrow type-name strings: all-int -> Int64; int or decimal with a
/// decimal -> the decimal holding both; any float with a number -> Float64; two dates
/// and times -> one, in UTC when their zones differ; otherwise Utf8.
pub(crate) fn widen(a: &str, b: &str) -> String {
    if a == b {
        return a.to_string();
    }
    // One time type in two units: the finer unit keeps every value.
    if same_type(a, b) {
        let finer = type_unit(b).nanos() < type_unit(a).nanos();
        return if finer { b } else { a }.to_string();
    }
    if is_datetime_type(a) && is_datetime_type(b) {
        let nanos = |t: &&str| crate::data::counts_nanoseconds(t);
        return match (timestamp_timezone(a), timestamp_timezone(b)) {
            (x, y) if x == y => [a, b]
                .into_iter()
                .find(nanos)
                .map_or_else(|| datetime_type(x), str::to_string),
            (Some(_), Some(_)) => datetime_type(Some("UTC")),
            // Nobody says which zone the other one's clocks are in, so both stand
            // as text, the zoned ones with their zone.
            _ => "Utf8".to_string(),
        };
    }
    if is_int(a) && is_int(b) {
        return "Int64".to_string();
    }
    let number = |t: &str| is_int(t) || is_float(t) || decimal_parts(t).is_some();
    if !(number(a) && number(b)) {
        return "Utf8".to_string();
    }
    if let (Some((a_whole, a_scale)), Some((b_whole, b_scale))) = (exact_shape(a), exact_shape(b)) {
        let (whole, scale) = (a_whole.max(b_whole), a_scale.max(b_scale));
        // Past 38 digits no decimal holds both. Text keeps every digit, a
        // float would round them.
        return if whole + scale <= 38 {
            format!("Decimal128({}, {scale})", whole + scale)
        } else {
            "Utf8".to_string()
        };
    }
    "Float64".to_string()
}

/// Smart-merge default plan: union of all columns (first-seen order), each typed
/// to the widened common type across sources that carry it, everything included.
///
/// `ignore_case` folds column-name case, so `Amount` and `amount` become one
/// column. The **first spelling encountered wins** as the output name, so a
/// plan names a column the way a real source spells it rather than inventing a
/// canonical form.
pub fn plan_union(schemas: &[&[ColumnInfo]], ignore_case: bool) -> UnionPlan {
    let mut order: Vec<String> = Vec::new();
    let mut types: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for schema in schemas {
        for col in *schema {
            let key = fold_name(&col.name, ignore_case);
            match types.get(&key) {
                None => {
                    order.push(col.name.clone());
                    types.insert(key, col.data_type.clone());
                }
                Some(existing) => {
                    let merged = widen(existing, &col.data_type);
                    types.insert(key, merged);
                }
            }
        }
    }
    UnionPlan {
        ignore_case,
        columns: order
            .into_iter()
            .map(|name| {
                let target_type = types
                    .get(&fold_name(&name, ignore_case))
                    .cloned()
                    .unwrap_or_else(|| "Utf8".to_string());
                UnionColumnPlan {
                    name,
                    include: true,
                    target_type,
                }
            })
            .collect(),
    }
}

/// The `format_name` every input table shares, or `None` when they disagree
/// (or any input has none).
///
/// A union of 40 JSON parts is still JSON as far as the user is concerned, so
/// the result tab keeps the format and Save As can default back to it. Mixed
/// inputs have no single answer, so they get `None` and the plain picker.
pub fn shared_format_name(tables: &[&DataTable]) -> Option<String> {
    let first = tables.first()?.format_name.clone()?;
    tables
        .iter()
        .all(|t| t.format_name.as_deref() == Some(first.as_str()))
        .then_some(first)
}

/// The column type a plan names: an Arrow name as it is, or one of the words
/// `date`, `timestamp`, `bool`, `time` and `duration`.
fn target_type(name: &str) -> String {
    match name.trim().to_ascii_lowercase().as_str() {
        "date" => DATE_TYPE.to_string(),
        "datetime" | "timestamp" => DATETIME_TYPE.to_string(),
        "bool" => "Boolean".to_string(),
        _ => type_from_name(name).unwrap_or(name).to_string(),
    }
}

/// `value` of a `source` column as a cell of a `target` column, or `None` when it
/// does not read as one.
fn coerce(value: &CellValue, source: &str, target: &str) -> Option<CellValue> {
    if *value == CellValue::Null {
        return Some(CellValue::Null);
    }
    // A time target reads any other value's text in a spelling Octa knows.
    if let Some(kind) = TimeKind::of_type(target) {
        return match value {
            CellValue::Time(_) if kind == TimeKind::Time => Some(value.clone()),
            CellValue::Duration(_) if kind == TimeKind::Duration => Some(value.clone()),
            other => text_to_cell(kind, &other.to_string()),
        };
    }
    let asked = match target {
        t if is_int(t) => "Int64",
        t if is_float(t) => "Float64",
        t => t,
    };
    if matches!(asked, "Int64" | "Float64" | "Boolean" | DATE_TYPE) || is_datetime_type(asked) {
        return can_convert_value(value, asked).then(|| {
            let cell = convert_value(value, asked);
            moved_to_zone(&cell, source, asked).unwrap_or(cell)
        });
    }
    if let Some(text) = zoned_text(value, source) {
        return Some(text);
    }
    Some(match value {
        // A decimal column holds a whole number the way its reader would.
        CellValue::Int(i) if decimal_parts(target).is_some() => decimal_cell(i128::from(*i), 0),
        CellValue::String(_)
        | CellValue::Date(_)
        | CellValue::DateTime(_)
        | CellValue::Nested(_) => value.clone(),
        other if target == "Utf8" => CellValue::String(other.to_string()),
        other => other.clone(),
    })
}

/// Stacks all input tables row-by-row according to `plan`.
///
/// Columns marked `include = false` are omitted from the output.
/// Columns present in the plan but absent from a particular source table
/// are filled with `CellValue::Null`. Values are coerced to the plan's
/// `target_type` (e.g. `Int64` widened to `Float64`); a column with a value that
/// does not read as its type is text, since a typed file would drop that value.
pub fn union_tables(tables: &[&DataTable], plan: &UnionPlan) -> anyhow::Result<DataTable> {
    let kept: Vec<&UnionColumnPlan> = plan.columns.iter().filter(|c| c.include).collect();
    let targets: Vec<String> = kept.iter().map(|c| target_type(&c.target_type)).collect();
    let mut out = DataTable::empty();
    out.columns = kept
        .iter()
        .zip(&targets)
        .map(|(c, t)| ColumnInfo {
            name: c.name.clone(),
            data_type: t.clone(),
        })
        .collect();
    for table in tables {
        let used = |c: &&ColumnInfo| {
            kept.iter()
                .any(|k| fold_name(&k.name, true) == fold_name(&c.name, true))
        };
        if plan.ignore_case
            && let Some(why) = twins(table.columns.iter().filter(used))
        {
            anyhow::bail!(why);
        }
        let src_idx: Vec<Option<usize>> = kept
            .iter()
            .map(|c| {
                let want = fold_name(&c.name, plan.ignore_case);
                table
                    .columns
                    .iter()
                    .position(|sc| fold_name(&sc.name, plan.ignore_case) == want)
            })
            .collect();
        for row in 0..table.row_count() {
            let new_row: Vec<CellValue> = src_idx
                .iter()
                .zip(&targets)
                .zip(&mut out.columns)
                .map(|((idx, target), column)| {
                    let Some((i, value)) = idx.and_then(|i| Some((i, table.get(row, i)?))) else {
                        return CellValue::Null;
                    };
                    coerce(value, &table.columns[i].data_type, target).unwrap_or_else(|| {
                        column.data_type = "Utf8".to_string();
                        value.clone()
                    })
                })
                .collect();
            out.rows.push(new_row);
        }
    }
    // A date column one value turned into text keeps its zone there.
    for (col, target) in targets.iter().enumerate() {
        if out.columns[col].data_type == "Utf8" {
            for row in &mut out.rows {
                if let Some(text) = zoned_text(&row[col], target) {
                    row[col] = text;
                }
            }
        }
    }
    out.structural_changes = true;
    Ok(out)
}

#[cfg(test)]
#[path = "union_tests.rs"]
mod tests;
