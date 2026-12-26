use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::{Context, Result};
use std::path::Path;
use std::sync::Arc;

// `ambers` returns data as `arrow` v57 RecordBatch. We import that arrow
// version under an alias to coexist with the project's main arrow v54.
use arrow57::array::{
    Array, ArrayRef, BinaryViewArray, BooleanArray, Date32Array, DurationMicrosecondArray,
    Float64Array, Int64Array, RecordBatch, StringArray, StringViewArray, TimestampMicrosecondArray,
};
use arrow57::datatypes::{
    DataType as Arrow57DataType, Field as Arrow57Field, Schema as Arrow57Schema,
    TimeUnit as Arrow57TimeUnit,
};

pub struct SpssReader;

impl FormatReader for SpssReader {
    fn name(&self) -> &str {
        "SPSS"
    }

    fn extensions(&self) -> &[&str] {
        &["sav", "zsav"]
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn types_dates(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        write_sav(path, table)
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let (batch, meta) = ambers::read_sav(path)
            .with_context(|| format!("opening SPSS file {}", path.display()))?;

        let schema = batch.schema();
        let columns: Vec<ColumnInfo> = schema
            .fields()
            .iter()
            .map(|f| ColumnInfo {
                name: f.name().clone(),
                data_type: arrow57_type_string(f.data_type()).to_string(),
            })
            .collect();

        let num_rows = batch.num_rows();
        let num_cols = batch.num_columns();
        let mut rows: Vec<Vec<CellValue>> = Vec::with_capacity(num_rows);
        for row_idx in 0..num_rows {
            let mut row = Vec::with_capacity(num_cols);
            for col_idx in 0..num_cols {
                let array = batch.column(col_idx);
                row.push(arrow57_value_to_cell(array.as_ref(), row_idx));
            }
            rows.push(row);
        }

        // -1, or nothing, when the writer did not know how many there would be.
        let stated = meta.number_rows.and_then(|n| u64::try_from(n).ok());
        let mut table = DataTable {
            columns,
            damage: (stated.and_then(|n| crate::formats::damage::rows(n, rows.len())))
                .into_iter()
                .collect(),
            rows,
            source_path: Some(path.to_string_lossy().to_string()),
            format_name: Some("SPSS".to_string()),
            ..DataTable::empty()
        };
        // TIME is a clock reading; DTIME and MTIME are amounts of time.
        narrow_clock_columns(&mut table, |name| {
            meta.format(name).is_some_and(is_clock_format)
        });
        Ok(table)
    }
}

/// Whether an SPSS print format (`TIME8`, `TIME11.2`) is a plain clock time.
/// `DTIME` and `MTIME` are durations and do not match.
fn is_clock_format(format: &str) -> bool {
    format
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
        .eq_ignore_ascii_case("TIME")
}

/// Narrow the Duration columns `is_clock` names (by column name) to Time.
fn narrow_clock_columns(table: &mut DataTable, is_clock: impl Fn(&str) -> bool) {
    for col in 0..table.columns.len() {
        if crate::data::times::TimeKind::of_type(&table.columns[col].data_type)
            == Some(crate::data::times::TimeKind::Duration)
            && is_clock(&table.columns[col].name)
        {
            crate::data::times::narrow_to_time(table, col);
        }
    }
}

/// The arrow57 type a column is handed to `ambers` as. A type SPSS has no
/// place for, and a column with a value its type does not hold, is text, so
/// nothing is dropped.
fn arrow57_type_for_column(table: &DataTable, col: usize) -> Arrow57DataType {
    use crate::data::date_infer::StoredDate;
    let data_type = table.columns[col].data_type.as_str();
    // SPSS has no zones: a zoned column's cells are the clock in its zone,
    // written as they show.
    match crate::data::date_infer::stored_date(table, col) {
        Some(StoredDate::Date) => return Arrow57DataType::Date32,
        Some(StoredDate::DateTime { .. }) => {
            return Arrow57DataType::Timestamp(Arrow57TimeUnit::Microsecond, None);
        }
        None => {}
    }
    let number = crate::data::is_numeric_data_type(data_type);
    if !(number || data_type == "Boolean") || !crate::formats::fits_floats(table, col) {
        return Arrow57DataType::Utf8;
    }
    // SPSS stores every number as a double; the type only says how it shows.
    let every = |is: fn(&CellValue) -> bool| {
        (0..table.row_count()).all(|r| {
            table
                .get(r, col)
                .is_none_or(|c| is(c) || *c == CellValue::Null)
        })
    };
    if !number && every(|c| matches!(c, CellValue::Bool(_))) {
        Arrow57DataType::Boolean
    } else if data_type.contains("Int") && every(|c| matches!(c, CellValue::Int(_))) {
        Arrow57DataType::Int64
    } else {
        Arrow57DataType::Float64
    }
}

fn cell_as_f64(cell: &CellValue) -> Option<f64> {
    match cell {
        CellValue::Float(f) => Some(*f),
        CellValue::Int(i) => Some(*i as f64),
        CellValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        CellValue::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn cell_as_i64(cell: &CellValue) -> Option<i64> {
    match cell {
        CellValue::Int(i) => Some(*i),
        CellValue::Bool(b) => Some(if *b { 1 } else { 0 }),
        CellValue::Float(f) if f.is_finite() && f.fract() == 0.0 => Some(*f as i64),
        CellValue::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Convert a `CellValue::Date` string ("YYYY-MM-DD") to days since the
/// Unix epoch, matching the inverse of the read path.
fn date_string_to_days(s: &str) -> Option<i32> {
    use chrono::Datelike;
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .map(|d| d.num_days_from_ce() - 719_163)
}

/// Convert a `CellValue::DateTime` string to microseconds since the
/// Unix epoch. Accepts the same formats the read path produces.
fn datetime_string_to_micros(s: &str) -> Option<i64> {
    // A value with its own offset is its moment in UTC, as in Parquet.
    let reading = crate::data::date_infer::read_iso(s)?;
    Some(reading.moment.and_utc().timestamp_micros())
}

fn build_array(table: &DataTable, col_idx: usize, dt: &Arrow57DataType) -> ArrayRef {
    let n = table.row_count();
    let cell = |r: usize| table.get(r, col_idx).cloned().unwrap_or(CellValue::Null);
    match dt {
        Arrow57DataType::Boolean => {
            let v: Vec<Option<bool>> = (0..n)
                .map(|r| match cell(r) {
                    CellValue::Bool(b) => Some(b),
                    CellValue::Int(i) => Some(i != 0),
                    CellValue::Null => None,
                    other => cell_as_f64(&other).map(|f| f != 0.0),
                })
                .collect();
            Arc::new(BooleanArray::from(v)) as ArrayRef
        }
        Arrow57DataType::Int64 => {
            let v: Vec<Option<i64>> = (0..n).map(|r| cell_as_i64(&cell(r))).collect();
            Arc::new(Int64Array::from(v)) as ArrayRef
        }
        Arrow57DataType::Float64 => {
            let v: Vec<Option<f64>> = (0..n).map(|r| cell_as_f64(&cell(r))).collect();
            Arc::new(Float64Array::from(v)) as ArrayRef
        }
        Arrow57DataType::Date32 => {
            let v: Vec<Option<i32>> = (0..n)
                .map(|r| match cell(r) {
                    CellValue::Date(s) | CellValue::String(s) | CellValue::DateTime(s) => {
                        date_string_to_days(&s)
                    }
                    _ => None,
                })
                .collect();
            Arc::new(Date32Array::from(v)) as ArrayRef
        }
        Arrow57DataType::Timestamp(Arrow57TimeUnit::Microsecond, _) => {
            let v: Vec<Option<i64>> = (0..n)
                .map(|r| match cell(r) {
                    CellValue::DateTime(s) | CellValue::String(s) => datetime_string_to_micros(&s),
                    CellValue::Date(s) => {
                        date_string_to_days(&s).map(|d| (d as i64) * 86_400_000_000)
                    }
                    _ => None,
                })
                .collect();
            Arc::new(TimestampMicrosecondArray::from(v)) as ArrayRef
        }
        _ => {
            let v: Vec<Option<String>> = (0..n)
                .map(|r| match cell(r) {
                    CellValue::Null => None,
                    other => Some(other.to_string()),
                })
                .collect();
            Arc::new(StringArray::from(v)) as ArrayRef
        }
    }
}

/// The widest text SPSS knows.
const SPSS_TEXT_WIDTH: usize = 32_767;

fn write_sav(path: &Path, table: &DataTable) -> Result<()> {
    crate::formats::refuse_repeated_names(&table.columns, "an SPSS")?;
    let mut working = table.clone();
    working.apply_edits();

    let fields: Vec<Arrow57Field> = working
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| Arrow57Field::new(c.name.clone(), arrow57_type_for_column(&working, i), true))
        .collect();
    let schema = Arc::new(Arrow57Schema::new(fields));

    let arrays: Vec<ArrayRef> = working
        .columns
        .iter()
        .enumerate()
        .map(|(i, _)| build_array(&working, i, schema.field(i).data_type()))
        .collect();

    let batch = RecordBatch::try_new(schema.clone(), arrays)
        .with_context(|| "building SPSS RecordBatch")?;
    let mut metadata = ambers::metadata::SpssMetadata::from_arrow_schema(schema.as_ref());
    // The crate gives every text column 255 bytes and cuts what is longer.
    for (i, field) in schema.fields().iter().enumerate() {
        if field.data_type() != &Arrow57DataType::Utf8 {
            continue;
        }
        let longest = (0..working.row_count())
            .filter_map(|r| working.get(r, i))
            .map(|c| c.to_string().len())
            .max()
            .unwrap_or(0);
        let name = field.name();
        if longest > SPSS_TEXT_WIDTH {
            anyhow::bail!(
                "an SPSS file holds at most {SPSS_TEXT_WIDTH} bytes of text in a cell, column \
                 '{name}' has one of {longest}"
            );
        }
        if longest > 255 {
            metadata
                .variable_formats
                .insert(name.clone(), format!("A{longest}"));
            metadata
                .variable_storage_widths
                .insert(name.clone(), longest);
        }
    }

    let compression = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .as_deref()
    {
        Some("zsav") => ambers::Compression::Zlib,
        // Bytecode is the default SPSS compression for `.sav`; matches what
        // `read_sav` accepts and produces smaller files than `Compression::None`.
        _ => ambers::Compression::Bytecode,
    };

    crate::formats::write_atomically(path, |tmp| {
        ambers::write_sav(tmp, &batch, &metadata, compression, None)
            .with_context(|| format!("writing SPSS file {}", path.display()))?;
        Ok(())
    })
}

fn arrow57_type_string(dt: &Arrow57DataType) -> &'static str {
    match dt {
        Arrow57DataType::Boolean => "Boolean",
        Arrow57DataType::Int8 => "Int8",
        Arrow57DataType::Int16 => "Int16",
        Arrow57DataType::Int32 => "Int32",
        Arrow57DataType::Int64 => "Int64",
        Arrow57DataType::Float32 => "Float32",
        Arrow57DataType::Float64 => "Float64",
        Arrow57DataType::Utf8 | Arrow57DataType::Utf8View | Arrow57DataType::LargeUtf8 => "Utf8",
        Arrow57DataType::Date32 | Arrow57DataType::Date64 => crate::data::date_infer::DATE_TYPE,
        Arrow57DataType::Timestamp(_, _) => crate::data::date_infer::DATETIME_TYPE,
        Arrow57DataType::Duration(Arrow57TimeUnit::Microsecond) => "Duration(µs)",
        _ => "Utf8",
    }
}

fn arrow57_value_to_cell(array: &dyn Array, row: usize) -> CellValue {
    if array.is_null(row) {
        return CellValue::Null;
    }
    match array.data_type() {
        Arrow57DataType::Float64 => {
            let a = array.as_any().downcast_ref::<Float64Array>().unwrap();
            CellValue::Float(a.value(row))
        }
        Arrow57DataType::Utf8 => {
            let a = array.as_any().downcast_ref::<StringArray>().unwrap();
            CellValue::String(a.value(row).trim_end().to_string())
        }
        Arrow57DataType::Utf8View => {
            let a = array.as_any().downcast_ref::<StringViewArray>().unwrap();
            CellValue::String(a.value(row).trim_end().to_string())
        }
        Arrow57DataType::BinaryView => {
            let a = array.as_any().downcast_ref::<BinaryViewArray>().unwrap();
            CellValue::Binary(a.value(row).to_vec())
        }
        Arrow57DataType::Date32 => {
            let a = array.as_any().downcast_ref::<Date32Array>().unwrap();
            let days = a.value(row);
            chrono::NaiveDate::from_num_days_from_ce_opt(days + 719_163)
                .map(|d| CellValue::Date(d.format("%Y-%m-%d").to_string()))
                .unwrap_or(CellValue::Null)
        }
        Arrow57DataType::Timestamp(unit, _) => {
            let us = match unit {
                Arrow57TimeUnit::Microsecond => array
                    .as_any()
                    .downcast_ref::<TimestampMicrosecondArray>()
                    .unwrap()
                    .value(row),
                _ => return CellValue::String(format!("ts({:?})", unit)),
            };
            let secs = us.div_euclid(1_000_000);
            let nsecs = (us.rem_euclid(1_000_000) * 1_000) as u32;
            chrono::DateTime::from_timestamp(secs, nsecs)
                .map(|dt| CellValue::DateTime(dt.format("%Y-%m-%d %H:%M:%S%.6f").to_string()))
                .unwrap_or(CellValue::Null)
        }
        Arrow57DataType::Duration(unit) => match unit {
            Arrow57TimeUnit::Microsecond => {
                let a = array
                    .as_any()
                    .downcast_ref::<DurationMicrosecondArray>()
                    .unwrap();
                CellValue::Duration(a.value(row).saturating_mul(1_000))
            }
            _ => CellValue::String(format!("dur({:?})", unit)),
        },
        _ => CellValue::String(format!("{:?}", array.data_type())),
    }
}

#[cfg(test)]
#[path = "spss_reader_tests.rs"]
mod tests;
