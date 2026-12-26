use crate::data::date_infer::{self, StoredDate};
use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use crate::formats::emptied;
use anyhow::Result;
use std::path::Path;

// orc-rust's own arrow, see Cargo.toml.
use arrow59 as arrow;
use arrow59::array::*;
use arrow59::datatypes::{DataType, Field, Schema, TimeUnit};

pub struct OrcReader;

impl FormatReader for OrcReader {
    fn name(&self) -> &str {
        "ORC"
    }

    fn extensions(&self) -> &[&str] {
        &["orc"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        crate::formats::guarded("ORC", || read(path))
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn types_dates(&self) -> bool {
        true
    }

    fn emptied(&self, table: &DataTable) -> Vec<emptied::Emptied> {
        emptied::before_writing(table, |col| {
            let ty = plain_type(&table.columns[col].data_type);
            if matches!(ty, DataType::Utf8 | DataType::Binary) {
                return None;
            }
            let array = build_array(table, col, &ty);
            Some(move |row| array.is_null(row))
        })
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        use orc_rust::ArrowWriterBuilder;

        let schema = build_orc_schema(table);
        let batch = build_record_batch(table, &schema)?;
        crate::formats::write_atomically(path, |tmp| {
            let file = std::fs::File::create(tmp)?;
            let mut writer = ArrowWriterBuilder::new(file, schema.clone()).try_build()?;
            writer.write(&batch)?;
            writer.close()?;
            Ok(())
        })
    }
}

/// The footer's list of columns, when it can be read without unpacking it.
fn plain_footer(file: &mut std::fs::File) -> Option<orc_rust::proto::Footer> {
    use orc_rust::proto::{CompressionKind, Footer, PostScript};
    use prost::Message;
    use std::io::{Read, Seek, SeekFrom};

    let mut last = |from_end: u64, len: u64| -> Option<Vec<u8>> {
        file.seek(SeekFrom::End(-i64::try_from(from_end).ok()?))
            .ok()?;
        let mut bytes = Vec::new();
        file.take(len).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    let script_len = u64::from(*last(1, 1)?.first()?);
    let script = PostScript::decode(&*last(1 + script_len, script_len)?).ok()?;
    if script.compression() != CompressionKind::None {
        return None;
    }
    let len = script.footer_length();
    Footer::decode(&*last(len.checked_add(1 + script_len)?, len)?).ok()
}

/// A column's parts stand after it in the footer. orc-rust follows one that
/// points back until the stack runs out, which ends the program.
///
/// ponytail: a compressed footer is not looked at. A damaged one no longer
/// unpacks, so only a file made to do harm gets that far.
fn check_column_tree(file: &mut std::fs::File) -> Result<()> {
    let types = plain_footer(file).map(|f| f.types).unwrap_or_default();
    let points_back = |(at, ty): (usize, &orc_rust::proto::Type)| {
        ty.subtypes.iter().any(|&part| part as usize <= at)
    };
    if types.iter().enumerate().any(points_back) {
        anyhow::bail!("the ORC file is damaged (a column is listed as part of itself)");
    }
    Ok(())
}

fn read(path: &Path) -> Result<DataTable> {
    use orc_rust::ArrowReaderBuilder;

    let mut file = std::fs::File::open(path)?;
    check_column_tree(&mut file)?;
    let builder = ArrowReaderBuilder::try_new(file)?;
    let schema = builder.schema();
    let stated = builder.file_metadata().number_of_rows();

    let columns: Vec<ColumnInfo> = schema
        .fields()
        .iter()
        .map(|f| ColumnInfo {
            name: f.name().clone(),
            data_type: arrow_type_to_string(f.data_type()),
        })
        .collect();

    let reader = builder.build();
    let mut rows = Vec::new();

    for batch_result in reader {
        let batch = batch_result?;
        let num_rows = batch.num_rows();
        let num_cols = batch.num_columns();
        for row_idx in 0..num_rows {
            let mut row = Vec::with_capacity(num_cols);
            for col_idx in 0..num_cols {
                let array = batch.column(col_idx);
                row.push(arrow_value_to_cell(array.as_ref(), row_idx));
            }
            rows.push(row);
        }
    }

    Ok(DataTable {
        columns,
        damage: crate::formats::damage::rows(stated, rows.len())
            .into_iter()
            .collect(),
        rows,
        source_path: Some(path.to_string_lossy().to_string()),
        format_name: Some("ORC".to_string()),
        ..DataTable::empty()
    })
}

fn arrow_type_to_string(dt: &DataType) -> String {
    match dt {
        DataType::Boolean => "Boolean".to_string(),
        DataType::Int8 => "Int8".to_string(),
        DataType::Int16 => "Int16".to_string(),
        DataType::Int32 => "Int32".to_string(),
        DataType::Int64 => "Int64".to_string(),
        DataType::UInt8 => "UInt8".to_string(),
        DataType::UInt16 => "UInt16".to_string(),
        DataType::UInt32 => "UInt32".to_string(),
        DataType::UInt64 => "UInt64".to_string(),
        DataType::Float16 => "Float16".to_string(),
        DataType::Float32 => "Float32".to_string(),
        DataType::Float64 => "Float64".to_string(),
        DataType::Utf8 | DataType::LargeUtf8 => "Utf8".to_string(),
        DataType::Binary | DataType::LargeBinary => "Binary".to_string(),
        DataType::Date32 | DataType::Date64 => "Date32".to_string(),
        DataType::Timestamp(unit, tz) => format!("Timestamp({unit:?}, {tz:?})"),
        // Named as the Parquet reader names it, so a decimal is a number
        // column (sorts, sums, saves as a decimal), not text.
        DataType::Decimal128(p, s) => format!("Decimal128({p}, {s})"),
        _ => "Utf8".to_string(),
    }
}

fn arrow_value_to_cell(array: &dyn Array, row: usize) -> CellValue {
    if array.is_null(row) {
        return CellValue::Null;
    }

    match array.data_type() {
        DataType::Boolean => {
            let a = array.as_any().downcast_ref::<BooleanArray>().unwrap();
            CellValue::Bool(a.value(row))
        }
        DataType::Int8 => {
            let a = array.as_any().downcast_ref::<Int8Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::Int16 => {
            let a = array.as_any().downcast_ref::<Int16Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::Int32 => {
            let a = array.as_any().downcast_ref::<Int32Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::Int64 => {
            let a = array.as_any().downcast_ref::<Int64Array>().unwrap();
            CellValue::Int(a.value(row))
        }
        DataType::UInt8 => {
            let a = array.as_any().downcast_ref::<UInt8Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::UInt16 => {
            let a = array.as_any().downcast_ref::<UInt16Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::UInt32 => {
            let a = array.as_any().downcast_ref::<UInt32Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::UInt64 => {
            let a = array.as_any().downcast_ref::<UInt64Array>().unwrap();
            CellValue::Int(a.value(row) as i64)
        }
        DataType::Float32 => {
            let a = array.as_any().downcast_ref::<Float32Array>().unwrap();
            CellValue::Float(crate::data::f32_number(a.value(row)))
        }
        DataType::Float64 => {
            let a = array.as_any().downcast_ref::<Float64Array>().unwrap();
            CellValue::Float(a.value(row))
        }
        DataType::Utf8 => {
            let a = array.as_any().downcast_ref::<StringArray>().unwrap();
            CellValue::String(a.value(row).to_string())
        }
        DataType::LargeUtf8 => {
            let a = array.as_any().downcast_ref::<LargeStringArray>().unwrap();
            CellValue::String(a.value(row).to_string())
        }
        DataType::Binary => {
            let a = array.as_any().downcast_ref::<BinaryArray>().unwrap();
            CellValue::Binary(a.value(row).to_vec())
        }
        DataType::LargeBinary => {
            let a = array.as_any().downcast_ref::<LargeBinaryArray>().unwrap();
            CellValue::Binary(a.value(row).to_vec())
        }
        DataType::FixedSizeBinary(_) => {
            let a = array
                .as_any()
                .downcast_ref::<FixedSizeBinaryArray>()
                .unwrap();
            CellValue::Binary(a.value(row).to_vec())
        }
        DataType::BinaryView => {
            let a = array.as_any().downcast_ref::<BinaryViewArray>().unwrap();
            CellValue::Binary(a.value(row).to_vec())
        }
        DataType::Utf8View => {
            let a = array.as_any().downcast_ref::<StringViewArray>().unwrap();
            CellValue::String(a.value(row).to_string())
        }
        DataType::Date32 => {
            let a = array.as_any().downcast_ref::<Date32Array>().unwrap();
            let days = a.value(row);
            let date = chrono::NaiveDate::from_num_days_from_ce_opt(days + 719_163);
            match date {
                Some(d) => CellValue::Date(d.format("%Y-%m-%d").to_string()),
                None => CellValue::String(format!("{days}")),
            }
        }
        DataType::Date64 => {
            let a = array.as_any().downcast_ref::<Date64Array>().unwrap();
            let ms = a.value(row);
            let (secs, nsecs) = crate::formats::parquet_reader::epoch_split(ms, 1_000);
            match chrono::DateTime::from_timestamp(secs, nsecs) {
                Some(dt) => CellValue::Date(dt.format("%Y-%m-%d").to_string()),
                None => CellValue::String(format!("{ms}")),
            }
        }
        DataType::Timestamp(unit, tz) => {
            let (secs, nsecs) = match unit {
                TimeUnit::Second => {
                    let a = array
                        .as_any()
                        .downcast_ref::<TimestampSecondArray>()
                        .unwrap();
                    (a.value(row), 0u32)
                }
                TimeUnit::Millisecond => {
                    let a = array
                        .as_any()
                        .downcast_ref::<TimestampMillisecondArray>()
                        .unwrap();
                    crate::formats::parquet_reader::epoch_split(a.value(row), 1_000)
                }
                TimeUnit::Microsecond => {
                    let a = array
                        .as_any()
                        .downcast_ref::<TimestampMicrosecondArray>()
                        .unwrap();
                    crate::formats::parquet_reader::epoch_split(a.value(row), 1_000_000)
                }
                TimeUnit::Nanosecond => {
                    let a = array
                        .as_any()
                        .downcast_ref::<TimestampNanosecondArray>()
                        .unwrap();
                    crate::formats::parquet_reader::epoch_split(a.value(row), 1_000_000_000)
                }
            };
            // Read on the clock the type names, not on UTC: the column
            // header carries the zone, so a UTC value would contradict it.
            // Shared with the Parquet reader so both cannot drift.
            match crate::formats::parquet_reader::arrow_instant_to_local(
                secs,
                nsecs,
                tz.as_deref(),
                crate::formats::parquet_reader::datetime_layout(nsecs),
            ) {
                Some(s) => CellValue::DateTime(s),
                None => CellValue::String(format!("{secs}")),
            }
        }
        // As the Parquet reader does. A hand-made `int.frac` lost the sign of
        // every value between -1 and 0: -0.01 read as 0.01.
        DataType::Decimal128(_, scale) => {
            let a = array.as_any().downcast_ref::<Decimal128Array>().unwrap();
            let raw = a.value(row);
            if *scale == 0 {
                i64::try_from(raw)
                    .map_or_else(|_| CellValue::String(raw.to_string()), CellValue::Int)
            } else {
                crate::data::decimal::decimal_cell(raw, *scale)
            }
        }
        _ => {
            let formatted = arrow::util::display::array_value_to_string(array, row);
            match formatted {
                Ok(s) => CellValue::String(s),
                Err(_) => CellValue::Null,
            }
        }
    }
}

fn build_orc_schema(table: &DataTable) -> arrow::datatypes::SchemaRef {
    let fields: Vec<Field> = table
        .columns
        .iter()
        .enumerate()
        .map(|(col_idx, col)| {
            // **Only the types `orc-rust`'s writer can encode may appear
            // here, and `build_record_batch` below must build each one.** Its
            // `create_encoder` `unimplemented!()`s the rest, so naming another
            // type panics the process (a date column once did that to
            // `octa --convert`), and an array of another type than the schema
            // is refused by `RecordBatch::try_new`. Narrow ints widen; a type
            // without an encoder becomes text, which keeps every value exact.
            // `orc-rust` cannot write a decimal. One whose every value a
            // double shows exactly (the usual prices and amounts) is a DOUBLE,
            // as it was before Octa read decimals exactly; one holding digits
            // a double would round stays exact text.
            let exact_as_double = crate::data::decimal::decimal_parts(&col.data_type).is_some()
                && (0..table.row_count()).all(|r| {
                    matches!(
                        table.get(r, col_idx),
                        None | Some(CellValue::Null | CellValue::Float(_) | CellValue::Int(_))
                    )
                });
            // orc-rust 0.9 writes dates and zone-less times (0.8 panicked).
            // Octa's times are clocks without a zone, ORC's TIMESTAMP.
            let date = crate::data::date_infer::stored_date(table, col_idx);
            let dt = match col.data_type.as_str() {
                _ if exact_as_double => DataType::Float64,
                _ if date == Some(StoredDate::Date) => DataType::Date32,
                _ if date == Some(StoredDate::DateTime { nanos: false }) => {
                    DataType::Timestamp(TimeUnit::Microsecond, None)
                }
                _ if date == Some(StoredDate::DateTime { nanos: true }) => {
                    DataType::Timestamp(TimeUnit::Nanosecond, None)
                }
                other => plain_type(other),
            };
            Field::new(&col.name, dt, true)
        })
        .collect();

    std::sync::Arc::new(Schema::new(fields))
}

/// The type of a column that is no date and no decimal, told by its name.
fn plain_type(data_type: &str) -> DataType {
    match data_type {
        "Boolean" => DataType::Boolean,
        "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" => DataType::Int32,
        "Int64" | "UInt32" => DataType::Int64,
        "Float32" => DataType::Float32,
        "Float64" => DataType::Float64,
        "Binary" => DataType::Binary,
        _ => DataType::Utf8,
    }
}

fn build_record_batch(
    table: &DataTable,
    schema: &arrow::datatypes::SchemaRef,
) -> Result<arrow::record_batch::RecordBatch> {
    let mut arrays: Vec<ArrayRef> = Vec::new();

    for (col_idx, field) in schema.fields().iter().enumerate() {
        let array = build_array(table, col_idx, field.data_type());
        if array.null_count() > 0
            && let Some(lost) = emptied::of(table, col_idx, |row| array.is_null(row))
        {
            emptied::note(lost);
        }
        arrays.push(array);
    }

    Ok(arrow::record_batch::RecordBatch::try_new(
        schema.clone(),
        arrays,
    )?)
}

/// Column `col_idx` as `ty`, one of the types [`build_orc_schema`] names. A value
/// `ty` has no place for is null.
fn build_array(table: &DataTable, col_idx: usize, ty: &DataType) -> ArrayRef {
    match ty {
        DataType::Boolean => {
            let values: Vec<Option<bool>> = (0..table.row_count())
                .map(|row| match table.get(row, col_idx) {
                    Some(CellValue::Bool(b)) => Some(*b),
                    Some(CellValue::Null) | None => None,
                    Some(v) => v.to_string().parse().ok(),
                })
                .collect();
            std::sync::Arc::new(BooleanArray::from(values))
        }
        DataType::Int32 => {
            let values: Vec<Option<i32>> = (0..table.row_count())
                .map(|row| cell_to_int(table.get(row, col_idx)).and_then(|v| i32::try_from(v).ok()))
                .collect();
            std::sync::Arc::new(Int32Array::from(values))
        }
        DataType::Int64 => {
            let values: Vec<Option<i64>> = (0..table.row_count())
                .map(|row| cell_to_int(table.get(row, col_idx)))
                .collect();
            std::sync::Arc::new(Int64Array::from(values))
        }
        DataType::Float32 => {
            let values: Vec<Option<f32>> = (0..table.row_count())
                .map(|row| cell_to_float(table.get(row, col_idx)).map(|v| v as f32))
                .collect();
            std::sync::Arc::new(Float32Array::from(values))
        }
        DataType::Float64 => {
            let values: Vec<Option<f64>> = (0..table.row_count())
                .map(|row| cell_to_float(table.get(row, col_idx)))
                .collect();
            std::sync::Arc::new(Float64Array::from(values))
        }
        DataType::Binary => {
            let values: Vec<Option<Vec<u8>>> = (0..table.row_count())
                .map(|row| match table.get(row, col_idx) {
                    Some(CellValue::Binary(b)) => Some(b.clone()),
                    Some(CellValue::Null) | None => None,
                    Some(v) => Some(v.to_string().into_bytes()),
                })
                .collect();
            let refs: Vec<Option<&[u8]>> = values.iter().map(|v| v.as_deref()).collect();
            std::sync::Arc::new(BinaryArray::from(refs))
        }
        DataType::Date32 => {
            let values: Vec<Option<i32>> = (0..table.row_count())
                .map(|row| table.get(row, col_idx).and_then(date_infer::cell_days))
                .collect();
            std::sync::Arc::new(Date32Array::from(values))
        }
        DataType::Timestamp(TimeUnit::Nanosecond, _) => {
            let values: Vec<Option<i64>> = (0..table.row_count())
                .map(|row| {
                    let clock = table.get(row, col_idx).and_then(date_infer::cell_clock)?;
                    clock.and_utc().timestamp_nanos_opt()
                })
                .collect();
            std::sync::Arc::new(TimestampNanosecondArray::from(values))
        }
        DataType::Timestamp(_, _) => {
            let values: Vec<Option<i64>> = (0..table.row_count())
                .map(|row| {
                    let clock = table.get(row, col_idx).and_then(date_infer::cell_clock)?;
                    Some(clock.and_utc().timestamp_micros())
                })
                .collect();
            std::sync::Arc::new(TimestampMicrosecondArray::from(values))
        }
        _ => {
            let values: Vec<Option<String>> = (0..table.row_count())
                .map(|row| match table.get(row, col_idx) {
                    Some(CellValue::Null) | None => None,
                    Some(v) => Some(v.to_string()),
                })
                .collect();
            let refs: Vec<Option<&str>> = values
                .iter()
                .map(|v: &Option<String>| v.as_deref())
                .collect();
            std::sync::Arc::new(StringArray::from(refs))
        }
    }
}

fn cell_to_int(cell: Option<&CellValue>) -> Option<i64> {
    match cell {
        Some(CellValue::Int(i)) => Some(*i),
        Some(CellValue::Float(f)) => emptied::whole(*f),
        Some(CellValue::Null) | None => None,
        Some(v) => v.to_string().parse().ok(),
    }
}

fn cell_to_float(cell: Option<&CellValue>) -> Option<f64> {
    match cell {
        Some(CellValue::Float(f)) => Some(*f),
        Some(CellValue::Int(i)) => Some(*i as f64),
        Some(CellValue::Null) | None => None,
        Some(v) => v.to_string().parse().ok(),
    }
}
