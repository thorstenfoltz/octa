//! The [`CellValue`] type - the single cell of a [`DataTable`](super::DataTable) -
//! plus the type-name helpers and value conversion/comparison free functions that
//! operate on it. Split out of `data/mod.rs` to keep the core table model focused.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::data::decimal::decimal_parts;
use crate::data::sort_key::SortKey;

/// Convert a wildcard pattern to a regex string.
/// `*` matches any sequence of characters, `?` matches a single character.
/// Use `\*` for a literal `*` and `\?` for a literal `?`.
pub fn wildcard_to_regex(pattern: &str) -> String {
    let mut regex = String::from("(?i)");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() && (chars[i + 1] == '*' || chars[i + 1] == '?') {
            // Escaped wildcard -> literal
            regex.push_str(&regex::escape(&chars[i + 1].to_string()));
            i += 2;
        } else if chars[i] == '*' {
            regex.push_str(".*");
            i += 1;
        } else if chars[i] == '?' {
            regex.push('.');
            i += 1;
        } else {
            regex.push_str(&regex::escape(&chars[i].to_string()));
            i += 1;
        }
    }
    regex
}

/// Represents a single cell value in the data table.
/// Supports structured (typed columns) and semi-structured (mixed types) data.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Date(String),
    DateTime(String),
    /// A clock reading without a date: nanoseconds since midnight.
    Time(i64),
    /// An amount of time: signed nanoseconds, may exceed a day.
    Duration(i64),
    Binary(Vec<u8>),
    /// For semi-structured nested data (JSON objects, arrays, etc.)
    Nested(String),
}

impl CellValue {
    /// The text [`Display`](fmt::Display) writes, not copied where the cell
    /// holds it.
    pub fn shown(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::String(s) | Self::Date(s) | Self::DateTime(s) | Self::Nested(s) => s.into(),
            other => other.to_string().into(),
        }
    }
}

impl fmt::Display for CellValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CellValue::Null => write!(f, ""),
            CellValue::Bool(b) => write!(f, "{}", b),
            CellValue::Int(i) => write!(f, "{}", i),
            CellValue::Float(v) => {
                if v.fract() == 0.0 && v.abs() < 1e15 {
                    write!(f, "{:.1}", v)
                } else {
                    write!(f, "{}", v)
                }
            }
            CellValue::String(s) => write!(f, "{}", s),
            CellValue::Date(s) => write!(f, "{}", s),
            CellValue::DateTime(s) => write!(f, "{}", s),
            CellValue::Time(ns) => f.write_str(&crate::data::times::format_time(*ns)),
            CellValue::Duration(ns) => f.write_str(&crate::data::times::format_duration(
                *ns,
                crate::data::times::duration_style(),
            )),
            CellValue::Binary(b) => {
                // Default Display uses hex; for mode-aware display use display_binary()
                for (i, byte) in b.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{:02x}", byte)?;
                }
                Ok(())
            }
            CellValue::Nested(s) => write!(f, "{}", s),
        }
    }
}

/// Turn a number column whose every value is whole (and exact in a float) into
/// integers, for readers of formats with one number type (Excel, ODS, SAS
/// transport): `3` is a whole number there, not `3.0`. Returns whether it did;
/// a column with no value at all is left alone.
pub fn whole_numbers(rows: &mut [Vec<CellValue>], col: usize) -> bool {
    let whole = |c: Option<&CellValue>| match c {
        Some(CellValue::Float(f)) => f.fract() == 0.0 && f.abs() < 9e15,
        _ => true,
    };
    let empty = |c: Option<&CellValue>| matches!(c, None | Some(CellValue::Null));
    if !rows.iter().all(|r| whole(r.get(col))) || rows.iter().all(|r| empty(r.get(col))) {
        return false;
    }
    whole_cells(rows, col);
    true
}

/// Turn the whole numbers of a column into integers, whatever else it holds:
/// for a text column of a workbook, where the number `4711` beside `A12` read
/// as the text `4711.0`.
pub fn whole_cells(rows: &mut [Vec<CellValue>], col: usize) {
    for r in rows {
        if let Some(c) = r.get_mut(col)
            && let CellValue::Float(f) = *c
            && f.fract() == 0.0
            && f.abs() < 9e15
        {
            *c = CellValue::Int(f as i64);
        }
    }
}

/// Whether a float holds exactly this whole number. Past 2^53 it does not, and
/// a format whose numbers are all floats (Excel, ODS, dBASE, SPSS) keeps such
/// a number only as its digits in text.
pub fn float_holds(i: i64) -> bool {
    i.unsigned_abs() <= 1 << 53
}

/// A 32-bit float as the number written into it: its shortest text read back,
/// so `0.1f32` is 0.1 and not 0.10000000149011612, as DuckDB, pandas and Rust
/// itself show it. Narrowed again by a save it is the same `f32`.
// ponytail: text round trip per cell; a float32 column of millions pays ~100 ns a cell.
pub fn f32_number(f: f32) -> f64 {
    f.to_string().parse().unwrap_or(f.into())
}

/// The type the delimited reader gives a column from its cells: any text
/// makes it `Utf8`; otherwise the first of DateTime, Date, decimal, Int, Bool
/// that is present; a column with no values at all is `Utf8`. Shared with
/// the header-row re-detection, so the two cannot drift.
///
/// Numbers with a fraction are an exact `Decimal128(p, s)`, as narrow as the
/// column's widest value, never `Float64`: the file wrote digits, and a float
/// would round past about 15 of them and add 0.1 + 0.2 to 0.30000000000000004.
/// Text holding such digits (what `number_cell` keeps when a float would round)
/// counts as a number. A column no decimal holds (NaN, more than 38 digits)
/// stays `Float64`, or `Utf8` when it holds digits only text keeps exactly.
pub fn column_type_from_cells<'a>(cells: impl IntoIterator<Item = &'a CellValue>) -> String {
    let (mut int, mut float, mut boolean) = (false, false, false);
    let (mut date, mut datetime, mut text, mut number_text) = (false, false, false, false);
    let mut shape = crate::data::decimal::DecimalShape::default();
    for cell in cells {
        match cell {
            CellValue::Int(_) => {
                int = true;
                shape.add(cell);
            }
            CellValue::Float(_) => {
                float = true;
                shape.add(cell);
            }
            CellValue::Bool(_) => boolean = true,
            CellValue::Date(_) => date = true,
            CellValue::DateTime(_) => datetime = true,
            CellValue::String(s) if crate::data::num_parse::is_zero_padded(s) => text = true,
            CellValue::String(_) if shape.add(cell) => number_text = true,
            CellValue::String(_) => text = true,
            _ => {}
        }
    }
    if text {
        "Utf8".into()
    } else if datetime {
        "Timestamp(Microsecond, None)".into()
    } else if date {
        "Date32".into()
    } else if float || number_text {
        shape
            .type_name()
            .unwrap_or_else(|| if number_text { "Utf8" } else { "Float64" }.into())
    } else if int {
        "Int64".into()
    } else if boolean {
        "Boolean".into()
    } else {
        "Utf8".into()
    }
}

impl CellValue {
    /// Format this value for display, using `mode` when the value is Binary.
    /// Non-binary values use their normal `Display` representation.
    pub fn display_with_binary_mode(&self, mode: BinaryDisplayMode) -> String {
        match self {
            CellValue::Binary(b) => match mode {
                BinaryDisplayMode::Binary => b
                    .iter()
                    .map(|byte| format!("{:08b}", byte))
                    .collect::<Vec<_>>()
                    .join(" "),
                BinaryDisplayMode::Hex => b
                    .iter()
                    .map(|byte| format!("{:02x}", byte))
                    .collect::<Vec<_>>()
                    .join(" "),
                BinaryDisplayMode::Text => {
                    if let Ok(s) = std::str::from_utf8(b)
                        && !s.is_empty()
                        && s.chars()
                            .all(|c| !c.is_control() || c == '\n' || c == '\r' || c == '\t')
                    {
                        return s.to_string();
                    }
                    // Fall back to hex for non-printable / invalid UTF-8
                    b.iter()
                        .map(|byte| format!("{:02x}", byte))
                        .collect::<Vec<_>>()
                        .join(" ")
                }
            },
            other => other.to_string(),
        }
    }

    /// Parse a display string back into a Binary CellValue, respecting the display mode
    /// that was used to show it.
    pub fn parse_binary(text: &str, mode: BinaryDisplayMode) -> CellValue {
        if text.is_empty() {
            return CellValue::Null;
        }
        match mode {
            BinaryDisplayMode::Binary => {
                let bytes: Result<Vec<u8>, _> = text
                    .split_whitespace()
                    .map(|chunk| u8::from_str_radix(chunk, 2))
                    .collect();
                match bytes {
                    Ok(b) => CellValue::Binary(b),
                    Err(_) => CellValue::Binary(text.as_bytes().to_vec()),
                }
            }
            BinaryDisplayMode::Hex => {
                let bytes: Result<Vec<u8>, _> = text
                    .split_whitespace()
                    .map(|chunk| u8::from_str_radix(chunk, 16))
                    .collect();
                match bytes {
                    Ok(b) => CellValue::Binary(b),
                    Err(_) => CellValue::Binary(text.as_bytes().to_vec()),
                }
            }
            BinaryDisplayMode::Text => CellValue::Binary(text.as_bytes().to_vec()),
        }
    }

    /// Try to parse a display string back into a CellValue, keeping the same variant
    /// as the `hint` when possible.
    pub fn parse_like(hint: &CellValue, text: &str) -> CellValue {
        if text.is_empty() {
            return CellValue::Null;
        }
        match hint {
            CellValue::Bool(_) => match text.to_lowercase().as_str() {
                "true" | "1" | "yes" => CellValue::Bool(true),
                "false" | "0" | "no" => CellValue::Bool(false),
                _ => CellValue::String(text.to_string()),
            },
            CellValue::Int(_) => text
                .parse::<i64>()
                .map(CellValue::Int)
                .unwrap_or_else(|_| CellValue::String(text.to_string())),
            // Exact like the readers: digits a float would round stay text.
            CellValue::Float(_) => crate::data::decimal::number_cell(text).unwrap_or_else(|| {
                text.parse::<f64>()
                    .map(CellValue::Float)
                    .unwrap_or_else(|_| CellValue::String(text.to_string()))
            }),
            CellValue::Date(_) => CellValue::Date(text.to_string()),
            CellValue::DateTime(_) => CellValue::DateTime(text.to_string()),
            CellValue::Binary(_) => Self::parse_binary(text, BinaryDisplayMode::Hex),
            CellValue::Time(_) => crate::data::times::parse_time(text)
                .map(CellValue::Time)
                .unwrap_or_else(|| CellValue::String(text.to_string())),
            CellValue::Duration(_) => crate::data::times::parse_duration(text)
                .map(CellValue::Duration)
                .unwrap_or_else(|| CellValue::String(text.to_string())),
            _ => CellValue::String(text.to_string()),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            CellValue::Null => "null",
            CellValue::Bool(_) => "bool",
            CellValue::Int(_) => "int",
            CellValue::Float(_) => "float",
            CellValue::String(_) => "string",
            CellValue::Date(_) => "date",
            CellValue::DateTime(_) => "datetime",
            CellValue::Time(_) => "time",
            CellValue::Duration(_) => "duration",
            CellValue::Binary(_) => "binary",
            CellValue::Nested(_) => "nested",
        }
    }
}

/// How to display binary (`Vec<u8>`) cell values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BinaryDisplayMode {
    /// Raw binary digits grouped per byte (e.g., `01000001 01000010`).
    #[default]
    Binary,
    /// Hexadecimal (e.g., `41 42`).
    Hex,
    /// Decode as UTF-8 text; fall back to hex for invalid sequences.
    Text,
}

impl BinaryDisplayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Binary => "Binary",
            Self::Hex => "Hex",
            Self::Text => "Text (UTF-8)",
        }
    }

    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Binary => "enum.bin_binary",
            Self::Hex => "enum.bin_hex",
            Self::Text => "enum.bin_text",
        })
    }
}

/// Whether an Arrow-style column type string is numeric.
///
/// Used to decide cell text alignment: numeric columns right-align every cell,
/// non-numeric columns left-align - independent of an individual cell's runtime
/// `CellValue` variant. This way a stray number stored in a `Utf8` column still
/// reads as text.
pub fn is_numeric_data_type(s: &str) -> bool {
    matches!(
        s,
        "Int8"
            | "Int16"
            | "Int32"
            | "Int64"
            | "UInt8"
            | "UInt16"
            | "UInt32"
            | "UInt64"
            | "Float16"
            | "Float32"
            | "Float64"
    ) || s.starts_with("Decimal128(")
        || s.starts_with("Decimal256(")
}

/// Whether DuckDB's type `ty` is a `VARIANT` or holds one (`VARIANT[]`): every
/// value carries its own type. Octa has only its text, which says nothing about
/// that type, so such a column is shown and never written. A quoted field name
/// (`STRUCT("VARIANT" INTEGER)`) does not count.
pub fn is_variant_type(ty: &str) -> bool {
    names_duckdb_type(ty, "VARIANT")
}

/// Whether DuckDB's type `ty` is `name` or holds it: whole words, outside a quoted
/// field name.
pub fn names_duckdb_type(ty: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    ty.split('"').step_by(2).any(|unquoted| {
        unquoted.match_indices(name).any(|(at, _)| {
            !unquoted[..at].ends_with(word) && !unquoted[at + name.len()..].starts_with(word)
        })
    })
}

/// Whether cells of this column type sit right-aligned: numbers, and the
/// clock and duration types, which read as quantities.
pub fn is_right_aligned_type(s: &str) -> bool {
    is_numeric_data_type(s) || crate::data::times::TimeKind::of_type(s).is_some()
}

/// `s` as a whole number, digit for digit. Anything but plain digits goes
/// through a float, which holds whole numbers up to 2^53 only; a longer one is
/// no number here rather than a rounded one.
fn whole_number(s: &str) -> Option<i64> {
    s.trim().parse().ok().or_else(|| {
        crate::data::num_parse::parse_number_relaxed(s)
            .filter(|v| v.fract() == 0.0 && v.abs() < (1_i64 << 53) as f64)
            .map(|v| v as i64)
    })
}

/// Check if a single CellValue can be converted to the target data type.
pub fn can_convert_value(val: &CellValue, target_type: &str) -> bool {
    let target_type = one_datetime_type(target_type);
    if let Some(kind) = crate::data::times::TimeKind::of_type(target_type) {
        use crate::data::times::{NANOS_PER_DAY, TimeKind};
        return match (val, kind) {
            (CellValue::Null, _) => true,
            (CellValue::String(s), _) => s.trim().is_empty() || kind.parse(s).is_some(),
            (CellValue::DateTime(s), TimeKind::Time) => clock_of_datetime(s).is_some(),
            (CellValue::Time(_), _) => true,
            (CellValue::Duration(_), TimeKind::Duration) => true,
            (CellValue::Duration(ns), TimeKind::Time) => (0..NANOS_PER_DAY).contains(ns),
            _ => false,
        };
    }
    if decimal_parts(target_type).is_some() {
        return match val {
            CellValue::Null => true,
            CellValue::String(s) if s.is_empty() => true,
            CellValue::String(s) if crate::data::num_parse::loses_leading_zero(s) => false,
            number => crate::data::decimal::holds(target_type, number),
        };
    }
    match val {
        CellValue::Null => true, // Null converts to anything
        CellValue::Bool(_) => matches!(
            target_type,
            "String" | "Utf8" | "Boolean" | "Int64" | "Float64"
        ),
        CellValue::Int(_) => matches!(
            target_type,
            "String" | "Utf8" | "Int64" | "Float64" | "Boolean"
        ),
        CellValue::Float(f) => match target_type {
            "String" | "Utf8" | "Float64" => true,
            "Int64" => f.fract() == 0.0 && f.abs() < i64::MAX as f64,
            _ => false,
        },
        CellValue::String(s) => {
            if s.is_empty() {
                return true;
            }
            match target_type {
                "String" | "Utf8" => true,
                // A number has no place for the zero `01067` starts with.
                "Int64" | "Float64" if crate::data::num_parse::loses_leading_zero(s) => false,
                // `parse_number_relaxed` tries the plain English form first, so
                // existing behaviour is unchanged, then the European reading,
                // so "1.234,56" and "3,25" stop being refused.
                "Int64" => whole_number(s).is_some(),
                "Float64" => crate::data::num_parse::parse_number_relaxed(s).is_some(),
                "Boolean" => matches!(
                    s.to_lowercase().as_str(),
                    "true" | "false" | "1" | "0" | "yes" | "no"
                ),
                "Date32" => chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok(),
                "Timestamp(Microsecond, None)" => {
                    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").is_ok()
                        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").is_ok()
                        || chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.3f").is_ok()
                }
                _ => false,
            }
        }
        CellValue::Date(_) => matches!(
            target_type,
            "String" | "Utf8" | "Date32" | "Timestamp(Microsecond, None)"
        ),
        CellValue::DateTime(_) => match target_type {
            "String" | "Utf8" | "Timestamp(Microsecond, None)" => true,
            "Date32" => true, // truncate time portion
            _ => false,
        },
        CellValue::Time(_) | CellValue::Duration(_) => matches!(target_type, "String" | "Utf8"),
        CellValue::Binary(_) => matches!(target_type, "String" | "Utf8"),
        CellValue::Nested(_) => matches!(target_type, "String" | "Utf8"),
    }
}

/// Every date-and-time type as the one spelling the conversions match: a
/// zoned column's cells hold the clock in its zone, so they convert alike.
fn one_datetime_type(target_type: &str) -> &str {
    use crate::data::date_infer::{DATETIME_TYPE, is_datetime_type};
    if is_datetime_type(target_type) {
        DATETIME_TYPE
    } else {
        target_type
    }
}

/// The timezone named by a column type string, if it names one.
///
/// Octa's column types are Arrow type names, and a timestamp arrives spelled
/// three different ways depending on which reader produced it: Arrow's `Debug`
/// (`Timestamp(Microsecond, Some("Europe/Brussels"))`), Arrow's `Display`
/// (`Timestamp(\u{b5}s, "Europe/Brussels")`, which omits the `None` entirely) and
/// ORC's bare `Timestamp`. Asking "is there a zone in here" works on all three;
/// testing for the literal `None` only worked on the first, and quietly called
/// the other two zoned.
///
/// Lives here rather than beside a reader because both the readers and the
/// schema exporters need the same answer, and `data` is the layer they share.
pub fn timestamp_timezone(type_name: &str) -> Option<&str> {
    if !type_name.starts_with("Timestamp") {
        return None;
    }
    let start = type_name.find('"')? + 1;
    let rest = &type_name[start..];
    let end = rest.find('"')?;
    let tz = &rest[..end];
    (!tz.is_empty()).then_some(tz)
}

/// Whether a date-and-time type counts nanoseconds, in either spelling
/// (`Timestamp(Nanosecond, None)`, Arrow's `Timestamp(ns)`).
pub fn counts_nanoseconds(type_name: &str) -> bool {
    type_name
        .strip_prefix("Timestamp(")
        .is_some_and(|rest| rest.starts_with("Nanosecond") || rest.starts_with("ns"))
}

/// A column type as the user is shown it. A timestamp shows only its zone,
/// when it has one: `Timestamp(UTC)`, `Timestamp`. The type name itself
/// (`Timestamp(Microsecond, Some("UTC"))`, Arrow's `Timestamp(µs, "UTC")`)
/// stays as it is, since the writers read it.
pub fn type_label(type_name: &str) -> std::borrow::Cow<'_, str> {
    if !type_name.starts_with("Timestamp(") {
        return type_name.into();
    }
    timestamp_timezone(type_name).map_or("Timestamp".into(), |z| format!("Timestamp({z})").into())
}

/// The text a `DateTime` cell holds: `YYYY-MM-DD HH:MM:SS` plus the fraction
/// if there is one, the one spelling every writer parses. ISO text (`T`
/// separator, trailing `Z`) is rewritten, because Parquet and the SQL
/// workspace wrote it as NULL; text that is not a datetime comes back as is.
pub fn canonical_datetime(s: &str) -> String {
    let t = s.trim();
    crate::data::test_data::parse_datetime(t.strip_suffix('Z').unwrap_or(t)).map_or_else(
        || s.to_string(),
        |dt| dt.format("%Y-%m-%d %H:%M:%S%.f").to_string(),
    )
}

/// A cell as text to compare it with a cell of another table: what it shows, a date
/// and time in its one spelling. Parquet shows `09:00:00.000` for what a CSV or a
/// server has as `09:00:00`, and that is no difference.
pub fn value_text(cell: &CellValue) -> String {
    match cell {
        CellValue::DateTime(s) => canonical_datetime(s),
        other => other.to_string(),
    }
}

/// [`value_text`] of a cell in columns compared with each other. With `numbers`
/// ([`all_numbers`]) a number counts by its value, so `10` and `10.0` are the same.
pub fn compare_text(cell: &CellValue, numbers: bool) -> String {
    numbers
        .then(|| crate::data::decimal::value_key(cell))
        .flatten()
        .unwrap_or_else(|| value_text(cell))
}

/// Whether [`compare_text`] of the two is the same, told without writing it for
/// the cells that settle it by themselves.
pub fn same_value(a: &CellValue, b: &CellValue, numbers: bool) -> bool {
    match (a, b) {
        (CellValue::Int(a), CellValue::Int(b)) => a == b,
        (CellValue::Bool(a), CellValue::Bool(b)) => a == b,
        (CellValue::String(a), CellValue::String(b)) if a == b || !numbers => a == b,
        (CellValue::DateTime(a), CellValue::DateTime(b)) if a == b => true,
        (CellValue::Float(a), CellValue::Float(b)) if a.to_bits() == b.to_bits() => true,
        _ => compare_text(a, numbers) == compare_text(b, numbers),
    }
}

/// Whether all the columns compared with each other hold numbers. Beside a text
/// column a number stays the text it shows, or `10.0` there and here would differ.
pub fn all_numbers<'a>(columns: impl IntoIterator<Item = &'a crate::data::ColumnInfo>) -> bool {
    columns
        .into_iter()
        .all(|c| is_numeric_data_type(&c.data_type))
}

/// The clock part of a datetime cell, in nanoseconds since midnight.
fn clock_of_datetime(s: &str) -> Option<i64> {
    use chrono::Timelike;
    let t = s.trim();
    let dt = crate::data::test_data::parse_datetime(t.strip_suffix('Z').unwrap_or(t))
        .or_else(|| crate::data::date_infer::own_clock(t))?;
    Some(
        i64::from(dt.num_seconds_from_midnight()) * crate::data::times::NANOS_PER_SEC
            + i64::from(dt.nanosecond() % 1_000_000_000),
    )
}

/// Convert a CellValue to a target data type. A text `can_convert_value`
/// refuses stays the text it is, never a made-up 0 or `false`.
pub fn convert_value(val: &CellValue, target_type: &str) -> CellValue {
    let target_type = one_datetime_type(target_type);
    if matches!(val, CellValue::String(_)) && !can_convert_value(val, target_type) {
        return val.clone();
    }
    if let Some(kind) = crate::data::times::TimeKind::of_type(target_type) {
        return match val {
            CellValue::String(s) => {
                crate::data::times::text_to_cell(kind, s).unwrap_or(CellValue::Null)
            }
            CellValue::DateTime(s) => clock_of_datetime(s).map_or(CellValue::Null, CellValue::Time),
            CellValue::Time(ns) | CellValue::Duration(ns) => kind.cell(*ns),
            _ => val.clone(),
        };
    }
    match val {
        CellValue::Null => CellValue::Null,
        CellValue::Bool(b) => match target_type {
            "Boolean" => val.clone(),
            "Int64" => CellValue::Int(if *b { 1 } else { 0 }),
            "Float64" => CellValue::Float(if *b { 1.0 } else { 0.0 }),
            "String" | "Utf8" => CellValue::String(b.to_string()),
            _ => val.clone(),
        },
        CellValue::Int(n) => match target_type {
            "Int64" => val.clone(),
            "Float64" => CellValue::Float(*n as f64),
            "Boolean" => CellValue::Bool(*n != 0),
            "String" | "Utf8" => CellValue::String(n.to_string()),
            _ => val.clone(),
        },
        CellValue::Float(f) => match target_type {
            "Float64" => val.clone(),
            "Int64" => CellValue::Int(*f as i64),
            "String" | "Utf8" => CellValue::String(f.to_string()),
            _ => val.clone(),
        },
        CellValue::String(s) => {
            if s.is_empty() {
                return CellValue::Null;
            }
            match target_type {
                "String" | "Utf8" => val.clone(),
                // Same parser as `can_convert_value`, so the pair cannot
                // disagree about what converts.
                "Int64" => whole_number(s).map_or_else(|| val.clone(), CellValue::Int),
                "Float64" => {
                    CellValue::Float(crate::data::num_parse::parse_number_relaxed(s).unwrap_or(0.0))
                }
                "Boolean" => {
                    let lower = s.to_lowercase();
                    CellValue::Bool(matches!(lower.as_str(), "true" | "1" | "yes"))
                }
                "Date32" => CellValue::Date(s.clone()),
                "Timestamp(Microsecond, None)" => CellValue::DateTime(canonical_datetime(s)),
                t if decimal_parts(t).is_some() => {
                    crate::data::decimal::number_cell(s.trim()).unwrap_or_else(|| val.clone())
                }
                _ => val.clone(),
            }
        }
        CellValue::Date(s) => match target_type {
            "Date32" => val.clone(),
            "String" | "Utf8" => CellValue::String(s.clone()),
            "Timestamp(Microsecond, None)" => CellValue::DateTime(format!("{s} 00:00:00")),
            _ => val.clone(),
        },
        CellValue::DateTime(s) => match target_type {
            "Timestamp(Microsecond, None)" => val.clone(),
            "String" | "Utf8" => CellValue::String(s.clone()),
            "Date32" => CellValue::Date(s.chars().take(10).collect()),
            _ => val.clone(),
        },
        CellValue::Time(_) | CellValue::Duration(_) => match target_type {
            "String" | "Utf8" => CellValue::String(val.to_string()),
            _ => val.clone(),
        },
        CellValue::Binary(b) => match target_type {
            "String" | "Utf8" => CellValue::String(format!("{b:?}")),
            _ => val.clone(),
        },
        CellValue::Nested(s) => match target_type {
            "String" | "Utf8" => CellValue::String(s.clone()),
            _ => val.clone(),
        },
    }
}

/// How text is ordered when sorting: letter by letter (the default), or
/// naturally, with numbers inside text read as numbers (`file2` before
/// `file10`). Numbers, dates and booleans sort the same either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextOrder {
    #[default]
    Letters,
    Natural,
}

impl TextOrder {
    pub fn from_natural(natural: bool) -> Self {
        if natural {
            TextOrder::Natural
        } else {
            TextOrder::Letters
        }
    }
}

/// Compare two CellValues, text letter by letter.
/// Ordering: Null < Bool < Int/Float (numeric) < Time < Duration <
/// String/Date/DateTime < Binary < Nested
pub fn cmp_cell_values(a: &CellValue, b: &CellValue) -> std::cmp::Ordering {
    cmp_cell_values_in(a, b, TextOrder::Letters)
}

/// [`cmp_cell_values`] with the text order chosen. For two cells on their own;
/// a sort needs [`super::sort_key::sort_keys`], which settles for the whole
/// column how dates with and without an offset compare.
pub fn cmp_cell_values_in(a: &CellValue, b: &CellValue, order: TextOrder) -> std::cmp::Ordering {
    if let (CellValue::DateTime(a), CellValue::DateTime(b)) = (a, b) {
        // Two that name their offset go by the moment: the two 02:30s of an
        // autumn night, or a CSV's `+02:00` beside its `+00:00`.
        let moment = |s| crate::data::date_infer::zoned_moment(s).map(|m| m.0);
        return match (moment(a), moment(b)) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
            _ => a.cmp(b),
        };
    }
    SortKey::of(a, false).cmp(&SortKey::of(b, false), order)
}

pub(crate) fn cmp_text(a: &str, b: &str, order: TextOrder) -> std::cmp::Ordering {
    match order {
        TextOrder::Letters => cmp_lowercase(a, b),
        TextOrder::Natural => crate::data::natural_sort::cmp_natural(a, b),
    }
}

/// `a.to_lowercase().cmp(&b.to_lowercase())`, without the two copies as long as
/// plain letters decide.
fn cmp_lowercase(a: &str, b: &str) -> std::cmp::Ordering {
    for (x, y) in a.bytes().zip(b.bytes()) {
        if !x.is_ascii() || !y.is_ascii() {
            return a.to_lowercase().cmp(&b.to_lowercase());
        }
        let by_letter = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
        if by_letter.is_ne() {
            return by_letter;
        }
    }
    a.len().cmp(&b.len())
}

/// Decode an even-length ASCII hex string into bytes. Returns `None` on any
/// non-hex character or odd length. Shared by the MCP binary-cell input and
/// the Postgres `bytea` reader.
pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in bytes.chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

#[cfg(test)]
#[path = "cell_value_tests.rs"]
mod tests;
