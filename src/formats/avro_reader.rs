use crate::data::date_infer::{self, StoredDate};
use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::Result;
use apache_avro::Reader as AvroFileReader;
use apache_avro::Writer as AvroFileWriter;
use apache_avro::types::Value as AvroValue;
use std::path::Path;

pub struct AvroReader;

impl FormatReader for AvroReader {
    fn name(&self) -> &str {
        "Avro"
    }

    fn extensions(&self) -> &[&str] {
        &["avro"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let file = std::fs::File::open(path)?;
        let reader = AvroFileReader::new(file)?;
        let schema = reader.writer_schema().clone();

        // Extract column info from schema
        let columns: Vec<ColumnInfo> = match &schema {
            apache_avro::Schema::Record(record) => record
                .fields
                .iter()
                .map(|f| ColumnInfo {
                    name: f.name.clone(),
                    data_type: avro_type_string(&f.schema),
                })
                .collect(),
            _ => vec![ColumnInfo {
                name: "value".to_string(),
                data_type: "Utf8".to_string(),
            }],
        };

        let mut rows = Vec::new();
        for value in reader {
            let value = value?;
            match &value {
                AvroValue::Record(fields) => {
                    let row: Vec<CellValue> = columns
                        .iter()
                        .map(|col| {
                            fields
                                .iter()
                                .find(|(name, _)| name == &col.name)
                                .map(|(_, v)| avro_to_cell_typed(v, &col.data_type))
                                .unwrap_or(CellValue::Null)
                        })
                        .collect();
                    rows.push(row);
                }
                _ => {
                    rows.push(vec![avro_to_cell(&value)]);
                }
            }
        }

        let mut table = DataTable {
            columns,
            rows,
            source_path: Some(path.to_string_lossy().to_string()),
            format_name: Some("Avro".to_string()),
            ..DataTable::empty()
        };
        crate::data::times::settle_interval_columns(&mut table);
        Ok(table)
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn types_dates(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        refuse_names(&table.columns)?;
        // A decimal column is a real Avro decimal: every digit, and a reader
        // gets a number. A value that does not fit is refused before the file
        // exists, never written as something else.
        let decimals: Vec<Option<(u8, i8)>> = table
            .columns
            .iter()
            .map(|c| crate::data::decimal::decimal_parts(&c.data_type))
            .collect();
        let arrow_types: Vec<arrow::datatypes::DataType> = decimals
            .iter()
            .map(|d| match d {
                Some((p, s)) => arrow::datatypes::DataType::Decimal128(*p, *s),
                None => arrow::datatypes::DataType::Null,
            })
            .collect();
        crate::formats::parquet_reader::refuse_unwritable_decimals(table, &arrow_types)?;
        let dates: Vec<Option<StoredDate>> = (0..table.col_count())
            .map(|c| date_infer::stored_date(table, c))
            .collect();
        let plain: Vec<apache_avro::Schema> = (0..table.col_count())
            .map(|c| plain_schema(table, c))
            .collect();
        let fields: Vec<apache_avro::schema::RecordField> = table
            .columns
            .iter()
            .enumerate()
            .map(|(col_idx, col)| {
                let schema = if let Some((precision, scale)) = decimals[col_idx] {
                    apache_avro::Schema::Decimal(apache_avro::schema::DecimalSchema {
                        // A Decimal128 precision is 1 to 38, never 0.
                        precision: std::num::NonZero::new(usize::from(precision))
                            .unwrap_or(std::num::NonZero::<usize>::MIN),
                        scale: scale as usize,
                        inner: apache_avro::schema::InnerDecimalSchema::Bytes,
                    })
                } else if is_time_column(table, col_idx) {
                    apache_avro::Schema::TimeMicros
                } else if let Some(kind) = dates[col_idx] {
                    // Octa's dates and times are clocks without a zone, which
                    // is Avro's `local-timestamp`; `timestamp` is an instant.
                    match kind {
                        StoredDate::Date => apache_avro::Schema::Date,
                        StoredDate::DateTime { nanos: false } => {
                            apache_avro::Schema::LocalTimestampMicros
                        }
                        StoredDate::DateTime { nanos: true } => {
                            apache_avro::Schema::LocalTimestampNanos
                        }
                    }
                } else {
                    plain[col_idx].clone()
                };
                // Wrap in Union with Null to allow nulls
                let nullable = apache_avro::Schema::Union(
                    apache_avro::schema::UnionSchema::new(vec![apache_avro::Schema::Null, schema])
                        .unwrap(),
                );
                apache_avro::schema::RecordField::builder()
                    .name(col.name.clone())
                    .default(serde_json::Value::Null)
                    .schema(nullable)
                    .build()
            })
            .collect();

        // The builder fills the field lookup itself.
        let schema = apache_avro::Schema::Record(
            apache_avro::schema::RecordSchema::builder()
                .name(apache_avro::schema::Name::new("Row")?)
                .fields(fields)
                .build(),
        );

        crate::formats::write_atomically(path, |tmp| {
            let file = std::fs::File::create(tmp)?;
            let mut writer = AvroFileWriter::new(&schema, file)?;

            for row_idx in 0..table.row_count() {
                let mut record_fields: Vec<(String, AvroValue)> = Vec::new();
                for (col_idx, col) in table.columns.iter().enumerate() {
                    let cell = table
                        .get(row_idx, col_idx)
                        .cloned()
                        .unwrap_or(CellValue::Null);
                    let avro_val = match cell {
                        CellValue::Null => AvroValue::Null,
                        _ if decimals[col_idx].is_some() => {
                            let (precision, scale) = decimals[col_idx].unwrap_or_default();
                            // Checked by `refuse_unwritable_decimals` above.
                            let raw = crate::data::decimal::cell_decimal(&cell, precision, scale)
                                .unwrap_or_default();
                            AvroValue::Decimal(apache_avro::Decimal::new(raw.to_be_bytes())?)
                        }
                        CellValue::Time(ns) if is_time_column(table, col_idx) => {
                            AvroValue::TimeMicros(ns / 1_000)
                        }
                        // Every cell reads, `stored_date` checked it.
                        _ if dates[col_idx].is_some() => match dates[col_idx] {
                            Some(StoredDate::Date) => {
                                AvroValue::Date(date_infer::cell_days(&cell).unwrap_or_default())
                            }
                            Some(StoredDate::DateTime { nanos }) => {
                                let clock =
                                    date_infer::cell_clock(&cell).unwrap_or_default().and_utc();
                                if nanos {
                                    AvroValue::LocalTimestampNanos(
                                        clock.timestamp_nanos_opt().unwrap_or_default(),
                                    )
                                } else {
                                    AvroValue::LocalTimestampMicros(clock.timestamp_micros())
                                }
                            }
                            None => AvroValue::Null,
                        },
                        // `plain_schema` checked that every cell has a value.
                        _ => plain_value(&cell, &plain[col_idx]).unwrap_or(AvroValue::Null),
                    };
                    // Wrap in Union (index 0 = Null, index 1 = value)
                    let union_val = match avro_val {
                        AvroValue::Null => AvroValue::Union(0, Box::new(AvroValue::Null)),
                        other => AvroValue::Union(1, Box::new(other)),
                    };
                    record_fields.push((col.name.clone(), union_val));
                }
                writer.append_value(AvroValue::Record(record_fields))?;
            }
            writer.flush()?;
            Ok(())
        })
    }
}

/// A Time column whose every cell is a time (or null) is written as Avro
/// `time-micros`; anything else (text left by a failed parse) stays a string.
fn is_time_column(table: &DataTable, col: usize) -> bool {
    crate::data::times::TimeKind::of_type(&table.columns[col].data_type)
        == Some(crate::data::times::TimeKind::Time)
        && table.rows.iter().all(|r| {
            matches!(
                r.get(col),
                Some(CellValue::Time(_) | CellValue::Null) | None
            )
        })
}

/// The Avro type of a plain column. A column with a cell its type has no place
/// for (text typed into a number column) is written as text, so every value is
/// kept; Avro refuses a value that does not match the schema.
fn plain_schema(table: &DataTable, col: usize) -> apache_avro::Schema {
    use apache_avro::Schema;
    let wanted = match table.columns[col].data_type.as_str() {
        "Boolean" => Schema::Boolean,
        "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" => Schema::Int,
        "Int64" | "UInt32" | "UInt64" => Schema::Long,
        "Float16" | "Float32" => Schema::Float,
        "Float64" => Schema::Double,
        "Binary" => Schema::Bytes,
        _ => return Schema::String,
    };
    let fits = |r| {
        table
            .get(r, col)
            .is_none_or(|cell| plain_value(cell, &wanted).is_some())
    };
    if (0..table.row_count()).all(fits) {
        wanted
    } else {
        Schema::String
    }
}

/// `cell` as a value of the [`plain_schema`] type, `None` when it is not one.
fn plain_value(cell: &CellValue, schema: &apache_avro::Schema) -> Option<AvroValue> {
    use apache_avro::Schema;
    Some(match (schema, cell) {
        (_, CellValue::Null) => AvroValue::Null,
        (Schema::Boolean, CellValue::Bool(b)) => AvroValue::Boolean(*b),
        (Schema::Int, CellValue::Int(n)) => AvroValue::Int(i32::try_from(*n).ok()?),
        (Schema::Long, CellValue::Int(n)) => AvroValue::Long(*n),
        // A whole number read beside fractions (`3` beside `2.5`) is a
        // Float64 column's Int cell.
        (Schema::Float, CellValue::Int(n)) => AvroValue::Float(*n as f32),
        (Schema::Float, CellValue::Float(f)) => AvroValue::Float(*f as f32),
        (Schema::Double, CellValue::Int(n)) => AvroValue::Double(*n as f64),
        (Schema::Double, CellValue::Float(f)) => AvroValue::Double(*f),
        (Schema::Bytes, CellValue::Binary(b)) => AvroValue::Bytes(b.clone()),
        (Schema::String, cell) => AvroValue::String(cell.to_string()),
        _ => return None,
    })
}

/// Avro allows few characters in a field name, and a reader (Octa's own too)
/// refuses the whole file over another one.
fn refuse_names(columns: &[ColumnInfo]) -> Result<()> {
    for ColumnInfo { name, .. } in columns {
        if name.starts_with(|c: char| c.is_ascii_digit())
            || name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            anyhow::bail!(
                "an Avro file cannot hold the column name '{name}': use letters from a to z, \
                 digits and _ only, not starting with a digit"
            );
        }
    }
    crate::formats::refuse_repeated_names(columns, "an Avro")
}

fn avro_type_string(schema: &apache_avro::Schema) -> String {
    match schema {
        apache_avro::Schema::Decimal(d) => {
            let name = format!("Decimal128({}, {})", d.precision, d.scale);
            match crate::data::decimal::decimal_parts(&name) {
                Some(_) => name,
                None => "Utf8".to_string(),
            }
        }
        apache_avro::Schema::Null => "Null".to_string(),
        apache_avro::Schema::Boolean => "Boolean".to_string(),
        apache_avro::Schema::Int => "Int32".to_string(),
        apache_avro::Schema::Long => "Int64".to_string(),
        apache_avro::Schema::Float => "Float32".to_string(),
        apache_avro::Schema::Double => "Float64".to_string(),
        apache_avro::Schema::String => "Utf8".to_string(),
        apache_avro::Schema::Bytes => "Binary".to_string(),
        apache_avro::Schema::Date => date_infer::DATE_TYPE.to_string(),
        // `timestamp` is an instant, shown on the UTC clock; `local-timestamp`
        // a clock without a zone, as Octa writes it.
        apache_avro::Schema::TimestampMillis | apache_avro::Schema::TimestampMicros => {
            date_infer::datetime_type(Some("UTC"))
        }
        apache_avro::Schema::TimestampNanos => r#"Timestamp(Nanosecond, Some("UTC"))"#.to_string(),
        apache_avro::Schema::LocalTimestampMillis | apache_avro::Schema::LocalTimestampMicros => {
            date_infer::DATETIME_TYPE.to_string()
        }
        apache_avro::Schema::LocalTimestampNanos => "Timestamp(Nanosecond, None)".to_string(),
        apache_avro::Schema::TimeMillis => "Time32(ms)".to_string(),
        apache_avro::Schema::TimeMicros => "Time64(µs)".to_string(),
        apache_avro::Schema::Duration(_) => "Duration(ms)".to_string(),
        apache_avro::Schema::Union(u) => {
            let non_null: Vec<_> = u
                .variants()
                .iter()
                .filter(|s| !matches!(s, apache_avro::Schema::Null))
                .collect();
            if non_null.len() == 1 {
                avro_type_string(non_null[0])
            } else {
                "Utf8".to_string()
            }
        }
        _ => "Utf8".to_string(),
    }
}

/// [`avro_to_cell`], with the column's type for what a value alone does not
/// say: an Avro decimal is an unscaled integer, its scale is in the schema.
fn avro_to_cell_typed(value: &AvroValue, data_type: &str) -> CellValue {
    let inner = match value {
        AvroValue::Union(_, inner) => inner.as_ref(),
        other => other,
    };
    if let AvroValue::Decimal(d) = inner
        && let Some((_, scale)) = crate::data::decimal::decimal_parts(data_type)
        && let Ok(bytes) = <Vec<u8>>::try_from(d)
        && bytes.len() <= 16
    {
        let fill = if bytes.first().is_some_and(|b| b & 0x80 != 0) {
            0xFF
        } else {
            0
        };
        let mut wide = [fill; 16];
        wide[16 - bytes.len()..].copy_from_slice(&bytes);
        return crate::data::decimal::decimal_cell(i128::from_be_bytes(wide), scale);
    }
    avro_to_cell(value)
}

fn avro_to_cell(value: &AvroValue) -> CellValue {
    match value {
        AvroValue::Null => CellValue::Null,
        AvroValue::Boolean(b) => CellValue::Bool(*b),
        AvroValue::Int(i) => CellValue::Int(*i as i64),
        AvroValue::Long(i) => CellValue::Int(*i),
        AvroValue::Float(f) => CellValue::Float(crate::data::f32_number(*f)),
        AvroValue::Double(f) => CellValue::Float(*f),
        AvroValue::String(s) => CellValue::String(s.clone()),
        AvroValue::Bytes(b) => CellValue::Binary(b.clone()),
        AvroValue::Union(_, inner) => avro_to_cell(inner),
        AvroValue::Date(days) => {
            let date = chrono::NaiveDate::from_num_days_from_ce_opt(*days + 719_163);
            match date {
                Some(d) => CellValue::Date(d.format("%Y-%m-%d").to_string()),
                None => CellValue::String(format!("date({})", days)),
            }
        }
        AvroValue::TimestampMillis(n) | AvroValue::LocalTimestampMillis(n) => epoch_cell(*n, 1_000),
        AvroValue::TimestampMicros(n) | AvroValue::LocalTimestampMicros(n) => {
            epoch_cell(*n, 1_000_000)
        }
        AvroValue::TimestampNanos(n) | AvroValue::LocalTimestampNanos(n) => {
            epoch_cell(*n, 1_000_000_000)
        }
        AvroValue::TimeMillis(ms) => CellValue::Time(i64::from(*ms) * 1_000_000),
        AvroValue::TimeMicros(us) => CellValue::Time(*us * 1_000),
        AvroValue::Duration(d) => {
            let months = u32::from(d.months());
            let days = i64::from(u32::from(d.days()));
            let ms = i64::from(u32::from(d.millis()));
            if months == 0 {
                CellValue::Duration((days * 86_400_000 + ms) * 1_000_000)
            } else {
                CellValue::String(format!("{months} months {days} days {ms} ms"))
            }
        }
        AvroValue::Record(fields) => {
            let json: serde_json::Map<String, serde_json::Value> = fields
                .iter()
                .map(|(k, v)| (k.clone(), avro_value_to_json(v)))
                .collect();
            CellValue::Nested(serde_json::to_string(&json).unwrap_or_default())
        }
        AvroValue::Array(arr) => {
            let json: Vec<serde_json::Value> = arr.iter().map(avro_value_to_json).collect();
            CellValue::Nested(serde_json::to_string(&json).unwrap_or_default())
        }
        _ => CellValue::String(format!("{:?}", value)),
    }
}

/// A count of `per_second` since 1970 as the clock it reads on in UTC, digits
/// of a fraction as the Parquet reader shows them.
fn epoch_cell(n: i64, per_second: i64) -> CellValue {
    let (secs, nsecs) = crate::formats::parquet_reader::epoch_split(n, per_second);
    crate::formats::parquet_reader::arrow_instant_to_local(
        secs,
        nsecs,
        None,
        crate::formats::parquet_reader::datetime_layout(nsecs),
    )
    .map_or_else(|| CellValue::String(n.to_string()), CellValue::DateTime)
}

fn avro_value_to_json(value: &AvroValue) -> serde_json::Value {
    match value {
        AvroValue::Null => serde_json::Value::Null,
        AvroValue::Boolean(b) => serde_json::Value::Bool(*b),
        AvroValue::Int(i) => serde_json::json!(*i),
        AvroValue::Long(i) => serde_json::json!(*i),
        AvroValue::Float(f) => serde_json::json!(*f),
        AvroValue::Double(f) => serde_json::json!(*f),
        AvroValue::String(s) => serde_json::Value::String(s.clone()),
        AvroValue::Union(_, inner) => avro_value_to_json(inner),
        _ => serde_json::Value::String(format!("{:?}", value)),
    }
}
