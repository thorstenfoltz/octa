use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::{Context, Result};
use dta::stata::dta::byte_order::ByteOrder;
use dta::stata::dta::dta_reader::DtaReader;
use dta::stata::dta::dta_writer::DtaWriter;
use dta::stata::dta::header::Header;
use dta::stata::dta::long_string_ref::LongStringRef;
use dta::stata::dta::long_string_table::LongStringTable;
use dta::stata::dta::release::Release;
use dta::stata::dta::schema::Schema;
use dta::stata::dta::value::Value as DtaValue;
use dta::stata::dta::variable::Variable;
use dta::stata::dta::variable_type::VariableType;
use dta::stata::missing_value::MissingValue;
use dta::stata::stata_byte::StataByte;
use dta::stata::stata_double::StataDouble;
use dta::stata::stata_float::StataFloat;
use dta::stata::stata_int::StataInt;
use dta::stata::stata_long::StataLong;
use std::path::Path;

pub struct StataReader;

impl FormatReader for StataReader {
    fn name(&self) -> &str {
        "Stata"
    }

    fn extensions(&self) -> &[&str] {
        &["dta"]
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn types_dates(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        crate::formats::write_atomically(path, |tmp| write_stata(tmp, table))
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let header_reader = DtaReader::new()
            .from_path(path)
            .with_context(|| format!("opening Stata file {}", path.display()))?;
        let schema_reader = header_reader.read_header()?;
        let mut characteristic_reader = schema_reader.read_schema()?;
        characteristic_reader.skip_to_end()?;

        let variables = characteristic_reader.schema().variables();
        let times: Vec<Option<Clock>> = variables.iter().map(|v| Clock::of(v.format())).collect();
        let columns: Vec<ColumnInfo> = variables
            .iter()
            .zip(&times)
            .map(|(v, time)| ColumnInfo {
                name: v.name().to_string(),
                data_type: match time {
                    Some(Clock::Days) => crate::data::date_infer::DATE_TYPE,
                    // `%tc` counts milliseconds, so the type says so.
                    Some(Clock::Millis) => "Timestamp(Millisecond, None)",
                    None => variable_type_string(v.variable_type()),
                }
                .to_string(),
            })
            .collect();

        let mut record_reader = characteristic_reader.into_record_reader()?;

        // First pass: collect values, but for `LongStringRef` we keep the
        // ref and resolve it after we walk the strL section below.
        #[derive(Clone)]
        enum Pending {
            Resolved(CellValue),
            LongRef(LongStringRef),
        }

        let mut pending_rows: Vec<Vec<Pending>> = Vec::new();
        while let Some(record) = record_reader.read_record()? {
            let mut row: Vec<Pending> = Vec::with_capacity(record.values().len());
            for value in record.values() {
                row.push(match value {
                    DtaValue::LongStringRef(r) => Pending::LongRef(*r),
                    other => Pending::Resolved(dta_value_to_cell(other)),
                });
            }
            pending_rows.push(row);
        }

        // strL pass: only present for v117+. read_remaining_into is a no-op
        // on older releases.
        let mut long_string_reader = record_reader.into_long_string_reader()?;
        let encoding = long_string_reader.encoding();
        let mut long_strings = LongStringTable::for_reading();
        long_string_reader.read_remaining_into(&mut long_strings)?;

        let rows: Vec<Vec<CellValue>> = pending_rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .zip(&times)
                    .map(|(cell, time)| match cell {
                        Pending::Resolved(v) => match time {
                            Some(clock) => clock.cell(&v),
                            None => v,
                        },
                        Pending::LongRef(key) => match long_strings.get(&key) {
                            Some(ls) => match ls.data_str(encoding) {
                                Some(s) => CellValue::String(s.into_owned()),
                                None => CellValue::Binary(ls.data().to_vec()),
                            },
                            None => CellValue::Null,
                        },
                    })
                    .collect()
            })
            .collect();

        Ok(DataTable {
            columns,
            rows,
            source_path: Some(path.to_string_lossy().to_string()),
            format_name: Some("Stata".to_string()),
            ..DataTable::empty()
        })
    }
}

fn variable_type_string(t: VariableType) -> &'static str {
    match t {
        VariableType::Byte => "Int8",
        VariableType::Int => "Int16",
        VariableType::Long => "Int32",
        VariableType::Float => "Float32",
        VariableType::Double => "Float64",
        VariableType::FixedString(_) | VariableType::LongString => "Utf8",
    }
}

/// The widest fixed text of a `.dta`. Longer text (strL) is not written.
const TEXT_WIDTH: usize = 2045;

/// The Stata type of a column: the smallest its Octa type names that holds
/// every value. Stata keeps the top of each whole number range for its missing
/// values, and a value up there would read back as empty. A column with a value
/// no number type holds is text as wide as its longest value.
fn variable_type_for_column(table: &DataTable, col: usize) -> Result<VariableType> {
    let ColumnInfo { name, data_type } = &table.columns[col];
    let cells = || (0..table.row_count()).filter_map(|r| table.get(r, col));
    // The two number types with decimals keep their top values for missing too.
    let floats_all = |fit: fn(f64) -> bool| {
        cells().all(|c| !matches!(c, CellValue::Float(f) if f.is_finite() && !fit(*f)))
    };
    if (data_type == "Boolean" || crate::data::is_numeric_data_type(data_type))
        && super::fits_floats(table, col)
        && floats_all(|f| f < 2f64.powi(1023))
    {
        let whole = cells().all(|c| !matches!(c, CellValue::Float(_)));
        let within = |min: i64, max: i64| {
            whole && cells().all(|c| !matches!(c, CellValue::Int(i) if *i < min || *i > max))
        };
        let least = match data_type.as_str() {
            "Boolean" | "Int8" => 0,
            "Int16" | "UInt8" => 1,
            "Int32" | "UInt16" => 2,
            _ => 3,
        };
        return Ok(match least {
            0 if within(-127, 100) => VariableType::Byte,
            0..=1 if within(-32_767, 32_740) => VariableType::Int,
            0..=2 if within(-2_147_483_647, 2_147_483_620) => VariableType::Long,
            _ if matches!(data_type.as_str(), "Float16" | "Float32")
                && floats_all(|f| f.abs() < 2f64.powi(127)) =>
            {
                VariableType::Float
            }
            _ => VariableType::Double,
        });
    }
    let width = cells()
        .map(|c| cell_to_stata_string(c).len())
        .max()
        .unwrap_or(0);
    if width > TEXT_WIDTH {
        anyhow::bail!(
            "a Stata file holds at most {TEXT_WIDTH} bytes of text in a cell, column '{name}' \
             has one of {width}"
        );
    }
    Ok(VariableType::FixedString(width.max(1) as u16))
}

fn default_format_for(vt: VariableType) -> String {
    match vt {
        VariableType::Byte => "%8.0g".to_string(),
        VariableType::Int => "%8.0g".to_string(),
        VariableType::Long => "%12.0g".to_string(),
        VariableType::Float => "%9.0g".to_string(),
        VariableType::Double => "%10.0g".to_string(),
        VariableType::FixedString(n) => format!("%{n}s"),
        VariableType::LongString => "%9s".to_string(),
    }
}

/// Serialize a CellValue for a `FixedString` column. Non-string cells
/// (Int, Float, Date, etc.) are stringified via `Display` so the
/// written file at least preserves the visible text.
fn cell_to_stata_string(cell: &CellValue) -> String {
    match cell {
        CellValue::Null => String::new(),
        CellValue::String(s)
        | CellValue::Date(s)
        | CellValue::DateTime(s)
        | CellValue::Nested(s) => s.clone(),
        // Bytes are no text: a lossy decode garbled them and a NUL ended the
        // value. The hex the table shows keeps them, as CSV does.
        other => other.to_string(),
    }
}

fn cell_to_dta_value<'a>(cell: &CellValue, vt: VariableType, string_buf: &'a str) -> DtaValue<'a> {
    let to_float = |c: &CellValue| -> Option<f64> {
        match c {
            CellValue::Float(f) => Some(*f),
            CellValue::Int(i) => Some(*i as f64),
            CellValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            CellValue::String(s) => s.parse::<f64>().ok(),
            _ => None,
        }
    };
    let int_value: Option<i64> = match cell {
        CellValue::Int(i) => Some(*i),
        CellValue::Bool(b) => Some(if *b { 1 } else { 0 }),
        CellValue::Float(f) if f.is_finite() && f.fract() == 0.0 => Some(*f as i64),
        _ => None,
    };

    match vt {
        VariableType::Byte => match int_value.and_then(|v| i8::try_from(v).ok()) {
            Some(v) => DtaValue::Byte(StataByte::Present(v)),
            None => DtaValue::Byte(StataByte::Missing(MissingValue::System)),
        },
        VariableType::Int => match int_value.and_then(|v| i16::try_from(v).ok()) {
            Some(v) => DtaValue::Int(StataInt::Present(v)),
            None => DtaValue::Int(StataInt::Missing(MissingValue::System)),
        },
        VariableType::Long => match int_value.and_then(|v| i32::try_from(v).ok()) {
            Some(v) => DtaValue::Long(StataLong::Present(v)),
            None => DtaValue::Long(StataLong::Missing(MissingValue::System)),
        },
        VariableType::Float => match to_float(cell) {
            Some(v) if v.is_finite() => DtaValue::Float(StataFloat::Present(v as f32)),
            _ => DtaValue::Float(StataFloat::Missing(MissingValue::System)),
        },
        VariableType::Double => match to_float(cell) {
            Some(v) if v.is_finite() => DtaValue::Double(StataDouble::Present(v)),
            _ => DtaValue::Double(StataDouble::Missing(MissingValue::System)),
        },
        VariableType::FixedString(width) => {
            // Truncate to byte width without splitting a UTF-8 boundary.
            let max = usize::from(width);
            let mut end = string_buf.len().min(max);
            while end > 0 && !string_buf.is_char_boundary(end) {
                end -= 1;
            }
            DtaValue::string(&string_buf[..end])
        }
        VariableType::LongString => DtaValue::string(string_buf),
    }
}

fn write_stata(path: &Path, table: &DataTable) -> Result<()> {
    let mut working = table.clone();
    working.apply_edits();

    // Dates become the numbers Stata counts them in, under its date formats.
    let times: Vec<Option<Clock>> = (0..working.col_count())
        .map(|c| Clock::to_store(&working, c))
        .collect();
    for (c, time) in times.iter().enumerate() {
        let Some(clock) = time else { continue };
        for row in &mut working.rows {
            if let Some(cell) = row.get_mut(c) {
                *cell = clock.number(cell);
            }
        }
        working.columns[c].data_type = clock.number_type().to_string();
    }

    // Resolve types up front so the row loop is just allocation + writes.
    let var_types: Vec<VariableType> = (0..working.col_count())
        .map(|c| variable_type_for_column(&working, c))
        .collect::<Result<_>>()?;

    let mut schema_builder = Schema::builder();
    for ((col, vt), time) in working
        .columns
        .iter()
        .zip(var_types.iter().copied())
        .zip(&times)
    {
        let fmt = time.map_or_else(
            || default_format_for(vt),
            |clock| clock.format().to_string(),
        );
        schema_builder = schema_builder.add_variable(Variable::builder(vt, &col.name).format(fmt));
    }
    let schema = schema_builder
        .build()
        .with_context(|| "building Stata schema")?;

    let header = Header::builder(Release::V118, ByteOrder::LittleEndian).build();

    let mut record_writer = DtaWriter::new()
        .from_path(path)
        .with_context(|| format!("opening Stata file {} for write", path.display()))?
        .write_header(header)
        .with_context(|| "writing Stata header")?
        .write_schema(schema)
        .with_context(|| "writing Stata schema")?
        .into_record_writer()
        .with_context(|| "starting Stata record writer")?;

    for r in 0..working.row_count() {
        // Pre-build owned strings so `Value::string(&s)` references stay valid
        // until `write_record` returns.
        let str_buffers: Vec<String> = (0..var_types.len())
            .map(|c| match var_types[c] {
                VariableType::FixedString(_) | VariableType::LongString => {
                    let cell = working.get(r, c).cloned().unwrap_or(CellValue::Null);
                    cell_to_stata_string(&cell)
                }
                _ => String::new(),
            })
            .collect();

        let values: Vec<DtaValue> = (0..var_types.len())
            .map(|c| {
                let cell = working.get(r, c).cloned().unwrap_or(CellValue::Null);
                cell_to_dta_value(&cell, var_types[c], &str_buffers[c])
            })
            .collect();

        record_writer
            .write_record(&values)
            .with_context(|| format!("writing Stata row {}", r))?;
    }

    record_writer
        .into_long_string_writer()
        .with_context(|| "transitioning to Stata long-string writer")?
        .into_value_label_writer()
        .with_context(|| "transitioning to Stata value-label writer")?
        .finish()
        .with_context(|| "finalizing Stata file")?;

    Ok(())
}

/// How Stata counts a date (`%td`, days) or a date and time (`%tc`,
/// milliseconds), both from 1960-01-01. `%tC` counts leap seconds too, read
/// here as `%tc` (at most 27 seconds off).
/// ponytail: weeks, months, quarters, half years and years (`%tw`..`%ty`)
/// stay numbers, as pyreadstat leaves them.
#[derive(Clone, Copy)]
enum Clock {
    Days,
    Millis,
}

/// 1960-01-01, where Stata starts counting.
const STATA_EPOCH: chrono::NaiveDate = chrono::NaiveDate::from_ymd_opt(1960, 1, 1).unwrap();

impl Clock {
    /// The count a display format names (`%td`, `%tdDD/NN/CCYY`, the old
    /// `%d`; `%tc`, `%tC`).
    fn of(format: &str) -> Option<Clock> {
        let f = format.trim_start_matches('%').trim_start_matches('-');
        if f.starts_with("td") || f.starts_with('d') {
            Some(Clock::Days)
        } else if f.starts_with("tc") || f.starts_with("tC") {
            Some(Clock::Millis)
        } else {
            None
        }
    }

    /// How column `col` is stored, `None` for anything that is not dates.
    fn to_store(table: &DataTable, col: usize) -> Option<Clock> {
        use crate::data::date_infer::StoredDate;
        Some(match crate::data::date_infer::stored_date(table, col)? {
            StoredDate::Date => Clock::Days,
            StoredDate::DateTime { .. } => Clock::Millis,
        })
    }

    fn format(self) -> &'static str {
        match self {
            Clock::Days => "%td",
            Clock::Millis => "%tc",
        }
    }

    fn number_type(self) -> &'static str {
        match self {
            Clock::Days => "Int32",
            Clock::Millis => "Float64",
        }
    }

    /// The date a stored count stands for; anything else stays as read.
    fn cell(self, value: &CellValue) -> CellValue {
        let count = match value {
            CellValue::Int(n) => *n as f64,
            CellValue::Float(f) => *f,
            other => return other.clone(),
        };
        let midnight = STATA_EPOCH.and_time(chrono::NaiveTime::MIN);
        match self {
            Clock::Days => chrono::Duration::try_days(count as i64)
                .and_then(|days| STATA_EPOCH.checked_add_signed(days))
                .map_or_else(
                    || value.clone(),
                    |d| CellValue::Date(d.format("%Y-%m-%d").to_string()),
                ),
            Clock::Millis => {
                let unix =
                    (midnight - chrono::DateTime::UNIX_EPOCH.naive_utc()).num_milliseconds() as f64;
                super::sas_reader::moment_cell((count + unix) / 1000.0, 1000)
            }
        }
    }

    /// The count a date cell is stored as.
    fn number(self, cell: &CellValue) -> CellValue {
        use crate::data::date_infer::cell_clock;
        let midnight = STATA_EPOCH.and_time(chrono::NaiveTime::MIN);
        match (self, cell_clock(cell)) {
            (Clock::Days, Some(at)) => CellValue::Int((at.date() - STATA_EPOCH).num_days()),
            (Clock::Millis, Some(at)) => {
                CellValue::Float((at - midnight).num_milliseconds() as f64)
            }
            _ => CellValue::Null,
        }
    }
}

fn dta_value_to_cell(value: &DtaValue<'_>) -> CellValue {
    match value {
        DtaValue::Byte(v) => v
            .present()
            .map(|n| CellValue::Int(i64::from(n)))
            .unwrap_or(CellValue::Null),
        DtaValue::Int(v) => v
            .present()
            .map(|n| CellValue::Int(i64::from(n)))
            .unwrap_or(CellValue::Null),
        DtaValue::Long(v) => v
            .present()
            .map(|n| CellValue::Int(i64::from(n)))
            .unwrap_or(CellValue::Null),
        DtaValue::Float(v) => v
            .present()
            .map(|n| CellValue::Float(crate::data::f32_number(n)))
            .unwrap_or(CellValue::Null),
        DtaValue::Double(v) => v.present().map(CellValue::Float).unwrap_or(CellValue::Null),
        DtaValue::String(s) => CellValue::String(s.as_ref().to_string()),
        // Resolved by the caller - should never reach here.
        DtaValue::LongStringRef(_) => CellValue::Null,
    }
}
