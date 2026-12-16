use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::{Context, Result, anyhow};
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use dbase::{
    FieldInfo, FieldName, FieldType, FieldValue, Reader, TableWriter, TableWriterBuilder,
    WritableRecord,
};
use std::convert::TryFrom;
use std::path::Path;

pub struct DbfReader;

impl FormatReader for DbfReader {
    fn name(&self) -> &str {
        "DBF"
    }

    fn extensions(&self) -> &[&str] {
        &["dbf"]
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let mut reader = open(path)?;

        let columns: Vec<ColumnInfo> = reader
            .fields()
            .iter()
            .map(|info| ColumnInfo {
                name: info.name().to_string(),
                data_type: dbf_type_string(info).to_string(),
            })
            .collect();

        let mut rows: Vec<Vec<CellValue>> = Vec::new();
        for record_result in reader.iter_records() {
            let record = record_result.with_context(|| "reading DBF record")?;
            let mut row: Vec<CellValue> = Vec::with_capacity(columns.len());
            for col in &columns {
                let value = record
                    .get(&col.name)
                    .map(field_value_to_cell)
                    .unwrap_or(CellValue::Null);
                row.push(value);
            }
            rows.push(row);
        }

        Ok(DataTable {
            columns,
            rows,
            source_path: Some(path.to_string_lossy().to_string()),
            format_name: Some("DBF".to_string()),
            ..DataTable::empty()
        })
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        write_dbf(path, table)
    }
}

/// A reader of the DBF file at `path` that decodes its text, field names
/// included, in the file's character set: a `.cpg` beside it (the shapefile
/// convention) names it, else the code page byte in its header does. A
/// header naming none (0x00, or ESRI's 0x57 "the system's ANSI page") is told
/// by its records: valid UTF-8 is UTF-8 (Octa, QGIS), anything else is
/// chardetng's guess. Shared with the shapefile reader.
pub(crate) fn open(path: &Path) -> Result<Reader<std::io::BufReader<std::fs::File>>> {
    let builder = dbase::ReaderBuilder::new();
    let builder = match unnamed_charset(path) {
        Some(enc) => builder.with_encoding(enc),
        None => builder,
    };
    builder
        .open(path)
        .with_context(|| format!("opening DBF file {}", path.display()))
}

/// The character set of a DBF file whose header names none; `None` lets the
/// header's code page decide.
fn unnamed_charset(path: &Path) -> Option<dbase::encoding::DynEncoding> {
    use std::io::{Read, Seek, SeekFrom};
    if let Some(enc) = std::fs::read_to_string(path.with_extension("cpg"))
        .ok()
        .and_then(|label| dbase::encoding::DynEncoding::from_name(&label))
    {
        return Some(enc);
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 32];
    file.read_exact(&mut head).ok()?;
    if !matches!(
        dbase::CodePageMark::from(head[29]),
        dbase::CodePageMark::Undefined | dbase::CodePageMark::Invalid
    ) {
        return None;
    }
    let records_at = u16::from_le_bytes([head[8], head[9]]);
    file.seek(SeekFrom::Start(u64::from(records_at))).ok()?;
    let mut records = Vec::new();
    let limit = crate::data::encoding::SNIFF_BYTES;
    file.take(limit as u64).read_to_end(&mut records).ok()?;
    let enc = match std::str::from_utf8(&records) {
        Ok(_) => encoding_rs::UTF_8,
        // A sequence cut at the limit, not a bad byte.
        Err(e) if e.error_len().is_none() && records.len() == limit => encoding_rs::UTF_8,
        Err(_) => crate::data::encoding::guess(&records),
    };
    Some(dbase::encoding::EncodingRs::from(enc).into())
}

pub(crate) fn dbf_type_string(info: &FieldInfo) -> &'static str {
    match info.field_type() {
        FieldType::Logical => "Boolean",
        FieldType::Integer => "Int32",
        // dBASE's Numeric stores both integer and decimal values as ASCII; we
        // treat them as Float64 since the decimal-places metadata isn't on the
        // public FieldInfo API in dbase 0.7.
        FieldType::Numeric | FieldType::Float | FieldType::Currency | FieldType::Double => {
            "Float64"
        }
        FieldType::Date => "Date",
        FieldType::DateTime => "DateTime",
        FieldType::Character | FieldType::Memo => "Utf8",
    }
}

pub(crate) fn field_value_to_cell(value: &FieldValue) -> CellValue {
    match value {
        FieldValue::Character(Some(s)) => CellValue::String(s.trim_end().to_string()),
        FieldValue::Character(None) => CellValue::Null,
        FieldValue::Numeric(Some(n)) => CellValue::Float(*n),
        FieldValue::Numeric(None) => CellValue::Null,
        FieldValue::Logical(Some(b)) => CellValue::Bool(*b),
        FieldValue::Logical(None) => CellValue::Null,
        FieldValue::Date(Some(d)) => {
            CellValue::Date(format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()))
        }
        FieldValue::Date(None) => CellValue::Null,
        FieldValue::Float(Some(f)) => CellValue::Float(f64::from(*f)),
        FieldValue::Float(None) => CellValue::Null,
        FieldValue::Integer(i) => CellValue::Int(i64::from(*i)),
        FieldValue::Currency(c) => CellValue::Float(*c),
        FieldValue::DateTime(dt) => {
            let d = dt.date();
            let t = dt.time();
            CellValue::DateTime(format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                d.year(),
                d.month(),
                d.day(),
                t.hours(),
                t.minutes(),
                t.seconds()
            ))
        }
        FieldValue::Double(d) => CellValue::Float(*d),
        FieldValue::Memo(s) => CellValue::String(s.clone()),
    }
}

/// One row pre-converted into `(name, FieldValue)` pairs in declaration order.
/// Implements `WritableRecord` so we can hand it to the dbase TableWriter.
struct WriteRow {
    fields: Vec<FieldValue>,
}

impl WritableRecord for WriteRow {
    fn write_using<W: std::io::Write>(
        &self,
        field_writer: &mut dbase::FieldWriter<'_, W>,
    ) -> Result<(), dbase::FieldError> {
        let mut idx = 0;
        while field_writer.next_field_name().is_some() {
            field_writer.write_next_field_value(&self.fields[idx])?;
            idx += 1;
        }
        Ok(())
    }
}

fn write_dbf(path: &Path, table: &DataTable) -> Result<()> {
    let writer = build_writer_for(path, &table.columns)?;
    write_rows(writer, table)
}

fn build_writer_for(
    path: &Path,
    columns: &[ColumnInfo],
) -> Result<TableWriter<std::io::BufWriter<std::fs::File>>> {
    let mut builder = TableWriterBuilder::new();
    for col in columns {
        let field_name = FieldName::try_from(col.name.as_str())
            .map_err(|e| anyhow!("invalid DBF field name '{}': {:?}", col.name, e))?;
        builder = match col.data_type.as_str() {
            "Boolean" => builder.add_logical_field(field_name),
            "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" | "UInt32" => {
                builder.add_integer_field(field_name)
            }
            // i64/u64 don't fit in DBF Integer (i32) - store as wide Numeric.
            "Int64" | "UInt64" => builder.add_numeric_field(field_name, 20, 0),
            "Float32" | "Float64" => builder.add_numeric_field(field_name, 20, 8),
            t if is_date(t) => builder.add_date_field(field_name),
            t if is_datetime(t) => builder.add_datetime_field(field_name),
            "Binary" => {
                return Err(anyhow!(
                    "DBF cannot store Binary columns (column '{}')",
                    col.name
                ));
            }
            // Utf8, Nested, anything else - write as character string.
            // 254 is the max single-field length in dBase (length is u8).
            _ => builder.add_character_field(field_name, 254),
        };
    }
    builder
        .build_with_file_dest(path)
        .with_context(|| format!("creating DBF file {}", path.display()))
}

fn write_rows(
    mut writer: TableWriter<std::io::BufWriter<std::fs::File>>,
    table: &DataTable,
) -> Result<()> {
    for (row_idx, row) in table.rows.iter().enumerate() {
        let mut fields: Vec<FieldValue> = Vec::with_capacity(table.columns.len());
        for (col_idx, col) in table.columns.iter().enumerate() {
            let cell = table
                .edits
                .get(&(row_idx, col_idx))
                .or_else(|| row.get(col_idx))
                .cloned()
                .unwrap_or(CellValue::Null);
            fields.push(cell_to_field_value(&cell, &col.data_type));
        }
        writer
            .write_record(&WriteRow { fields })
            .map_err(|e| anyhow!("writing DBF row {}: {}", row_idx, e))?;
    }
    Ok(())
}

fn cell_to_field_value(cell: &CellValue, data_type: &str) -> FieldValue {
    let is_int_field = matches!(
        data_type,
        "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" | "UInt32"
    );
    match cell {
        CellValue::Null => match data_type {
            "Boolean" => FieldValue::Logical(None),
            t if is_date(t) => FieldValue::Date(None),
            t if is_datetime(t) => FieldValue::DateTime(default_datetime()),
            t if int_field(t) => FieldValue::Integer(0),
            "Int64" | "UInt64" | "Float32" | "Float64" => FieldValue::Numeric(None),
            _ => FieldValue::Character(None),
        },
        CellValue::Bool(b) => FieldValue::Logical(Some(*b)),
        CellValue::Int(i) if is_int_field => {
            FieldValue::Integer((*i).clamp(i32::MIN as i64, i32::MAX as i64) as i32)
        }
        CellValue::Int(i) => FieldValue::Numeric(Some(*i as f64)),
        CellValue::Float(f) if is_int_field => {
            FieldValue::Integer(f.clamp(i32::MIN as f64, i32::MAX as f64) as i32)
        }
        CellValue::Float(f) => FieldValue::Numeric(Some(*f)),
        CellValue::String(s) => FieldValue::Character(Some(s.clone())),
        CellValue::Date(s) => parse_date_field(s),
        CellValue::DateTime(s) => parse_datetime_field(s),
        CellValue::Time(_) | CellValue::Duration(_) => {
            FieldValue::Character(Some(cell.to_string()))
        }
        CellValue::Binary(_) => FieldValue::Character(None),
        CellValue::Nested(s) => FieldValue::Character(Some(s.clone())),
    }
}

/// Whether `t` names a date column.
///
/// The field declared in the header and the value written into it are decided
/// in two different places, and they have to agree. They did not: the header
/// matched the literal string `"Date"` while the value came from the
/// `CellValue` variant, so a table whose dates were inferred on load - those
/// columns are spelled `Date32` - declared a Character field and then wrote a
/// Date into it, which `dbase` rejects. Routing the name through the one
/// function that knows every spelling Octa uses keeps the two ends together.
fn is_date(t: &str) -> bool {
    matches!(
        crate::formats::parquet_reader::data_type_from_string(t),
        arrow::datatypes::DataType::Date32 | arrow::datatypes::DataType::Date64
    )
}

/// Whether `t` names a timestamp column. See [`is_date`].
fn is_datetime(t: &str) -> bool {
    matches!(
        crate::formats::parquet_reader::data_type_from_string(t),
        arrow::datatypes::DataType::Timestamp(_, _)
    )
}

fn int_field(t: &str) -> bool {
    matches!(
        t,
        "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" | "UInt32"
    )
}

fn parse_date_field(s: &str) -> FieldValue {
    let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") else {
        return FieldValue::Date(None);
    };
    match make_dbase_date(&d) {
        Some(date) => FieldValue::Date(Some(date)),
        None => FieldValue::Date(None),
    }
}

fn parse_datetime_field(s: &str) -> FieldValue {
    let parsed = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"));
    let Ok(ndt) = parsed else {
        return FieldValue::DateTime(default_datetime());
    };
    let Some(date) = make_dbase_date(&ndt.date()) else {
        return FieldValue::DateTime(default_datetime());
    };
    let Some(time) = make_dbase_time(ndt.hour(), ndt.minute(), ndt.second()) else {
        return FieldValue::DateTime(default_datetime());
    };
    FieldValue::DateTime(dbase::DateTime::new(date, time))
}

/// dbase 0.8 made `Date::new` fallible instead of panicking, and its own range
/// checks are exactly the ones we used to duplicate here (year <= 9999,
/// month 1..=12, day 1..=31), so we just forward the `Result`. `try_from` guards
/// the one case dbase cannot see: a negative chrono year would wrap when cast.
fn make_dbase_date(d: &NaiveDate) -> Option<dbase::Date> {
    let year = u32::try_from(d.year()).ok()?;
    dbase::Date::new(d.day(), d.month(), year).ok()
}

fn make_dbase_time(hour: u32, minute: u32, second: u32) -> Option<dbase::Time> {
    dbase::Time::new(hour, minute, second).ok()
}

fn default_datetime() -> dbase::DateTime {
    // 1970-01-01T00:00:00 is inside every range dbase checks, so these cannot fail.
    let date = dbase::Date::new(1, 1, 1970).expect("epoch date is in range");
    let time = dbase::Time::new(0, 0, 0).expect("midnight is in range");
    dbase::DateTime::new(date, time)
}
