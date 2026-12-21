use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, NaiveDate, Timelike};
use dbase::{
    FieldInfo, FieldName, FieldType, FieldValue, Reader, TableWriterBuilder, WritableRecord,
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

    fn types_dates(&self) -> bool {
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
        crate::formats::write_atomically(path, |tmp| write_dbf(tmp, table))
    }
}

/// A reader of the DBF file at `path` that decodes its text, field names
/// included, in the file's character set: a `.cpg` beside it (the shapefile
/// convention) names it, else the code page byte in its header does. A
/// header naming none (0x00, or ESRI's 0x57 "the system's ANSI page") is told
/// by its records: valid UTF-8 is UTF-8 (Octa, QGIS), anything else is
/// chardetng's guess. Shared with the shapefile reader.
pub(crate) fn open(path: &Path) -> Result<Reader<FloatsAsNumeric>> {
    let builder = dbase::ReaderBuilder::new();
    let builder = match unnamed_charset(path) {
        Some(enc) => builder.with_encoding(enc),
        None => builder,
    };
    let (source, memo) = FloatsAsNumeric::open(path)
        .with_context(|| format!("opening DBF file {}", path.display()))?;
    match memo {
        Some(memo) => builder.build_with_memo(source, memo),
        None => builder.build(source),
    }
    .with_context(|| format!("opening DBF file {}", path.display()))
}

/// A DBF file read with every `F` (float) field declared `N` (numeric). Both
/// store the number as text, but `dbase` parses `F` into an `f32`, so
/// `1234567.891` read as 1234567.875; dbfread, pyshp and GDAL read a double.
/// The type byte is swapped as it is read, nothing is written.
pub(crate) struct FloatsAsNumeric {
    inner: std::io::BufReader<std::fs::File>,
    pos: u64,
    /// Where each `F` type byte stands in the file.
    marks: Vec<u64>,
}

impl FloatsAsNumeric {
    /// The file and, when it has a memo field, its `.dbt` or `.fpt` (the
    /// crate ignores one its version has no memos for).
    fn open(path: &Path) -> std::io::Result<(Self, Option<Self>)> {
        use std::io::Read;
        let mut head = Vec::new();
        std::fs::File::open(path)?
            .take(64 * 1024)
            .read_to_end(&mut head)?;
        // 32-byte field descriptors from byte 32 to the 0x0D that ends them,
        // the type in byte 11, as `dbase` reads them.
        let (descriptors, _) = head.get(32..).unwrap_or_default().as_chunks::<32>();
        let types: Vec<u8> = descriptors
            .iter()
            .take_while(|d| d[0] != 0x0D)
            .map(|d| d[11])
            .collect();
        let marks = (0..types.len())
            .filter(|&i| types[i] == b'F')
            .map(|i| (32 + 32 * i + 11) as u64)
            .collect();
        let plain = |path: &Path| -> std::io::Result<Self> {
            Ok(Self {
                inner: std::io::BufReader::new(std::fs::File::open(path)?),
                pos: 0,
                marks: Vec::new(),
            })
        };
        let memo = match types.contains(&b'M') {
            true => ["dbt", "fpt"]
                .map(|ext| path.with_extension(ext))
                .into_iter()
                .find(|p| p.is_file())
                .map(|p| plain(&p))
                .transpose()?,
            false => None,
        };
        Ok((
            Self {
                marks,
                ..plain(path)?
            },
            memo,
        ))
    }
}

impl std::io::Read for FloatsAsNumeric {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        for &at in &self.marks {
            if let Some(i) = at.checked_sub(self.pos).filter(|&i| i < n as u64) {
                buf[i as usize] = b'N';
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for FloatsAsNumeric {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.pos = self.inner.seek(to)?;
        Ok(self.pos)
    }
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
        FieldType::Date => crate::data::date_infer::DATE_TYPE,
        FieldType::DateTime => crate::data::date_infer::DATETIME_TYPE,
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
        // `open` reads `F` as `N`; this is for a reader opened some other way.
        FieldValue::Float(Some(f)) => CellValue::Float(crate::data::f32_number(*f)),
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

/// The widest number field dBASE knows, and the widest text field.
const NUMBER_WIDTH: usize = 20;
const TEXT_WIDTH: u8 = 254;

/// How a column is stored. Decided once, from the type and every cell, so the
/// field the header declares and the values written into it cannot disagree
/// (`dbase` refuses a value of another kind). A column with a value its type
/// has no place for is stored as text, which keeps all of them.
#[derive(Clone, Copy)]
enum Field {
    Logical,
    Integer,
    Number { decimals: u8 },
    Date,
    DateTime,
    Text,
}

impl Field {
    fn of(table: &DataTable, col: usize) -> Result<Self> {
        let ColumnInfo { name, data_type } = &table.columns[col];
        let cells = || (0..table.row_count()).filter_map(|r| table.get(r, col));
        if data_type == "Binary" {
            bail!("DBF cannot store Binary columns (column '{name}')");
        }
        if data_type == "Boolean"
            && cells().all(|c| matches!(c, CellValue::Bool(_) | CellValue::Null))
        {
            return Ok(Self::Logical);
        }
        // The binary integer has no empty value, the number field has.
        if int_field(data_type)
            && cells().all(|c| matches!(c, CellValue::Int(i) if i32::try_from(*i).is_ok()))
        {
            return Ok(Self::Integer);
        }
        if crate::data::is_numeric_data_type(data_type)
            && let Some(decimals) = number_decimals(cells)
        {
            return Ok(Self::Number { decimals });
        }
        if is_date(data_type)
            && cells().all(|c| matches!(c, CellValue::Null) || date_value(c).is_some())
        {
            return Ok(Self::Date);
        }
        // This field has no empty value either: an empty cell became 1970.
        if is_datetime(data_type) && cells().all(|c| datetime_value(c).is_some()) {
            return Ok(Self::DateTime);
        }
        let longest = cells().map(|c| c.to_string().len()).max().unwrap_or(0);
        if longest > usize::from(TEXT_WIDTH) {
            bail!(
                "a dBASE file holds at most {TEXT_WIDTH} bytes of text in a cell, column \
                 '{name}' has one of {longest}"
            );
        }
        Ok(Self::Text)
    }

    /// [`Self::of`] checked that every cell of the column has a value here.
    fn value(self, cell: &CellValue) -> FieldValue {
        match (self, cell) {
            (Self::Logical, CellValue::Bool(b)) => FieldValue::Logical(Some(*b)),
            (Self::Logical, _) => FieldValue::Logical(None),
            (Self::Integer, CellValue::Int(i)) => {
                FieldValue::Integer(i32::try_from(*i).unwrap_or_default())
            }
            (Self::Number { .. }, c) => FieldValue::Numeric(number_value(c)),
            (Self::Date, c) => FieldValue::Date(date_value(c)),
            (Self::DateTime, c) => match datetime_value(c) {
                Some(moment) => FieldValue::DateTime(moment),
                None => FieldValue::Character(None),
            },
            (_, CellValue::Null) => FieldValue::Character(None),
            (_, c) => FieldValue::Character(Some(c.to_string())),
        }
    }
}

/// One row, its values in the order the fields were declared.
struct WriteRow(Vec<FieldValue>);

impl WritableRecord for WriteRow {
    fn write_using<W: std::io::Write>(
        &self,
        field_writer: &mut dbase::FieldWriter<'_, W>,
    ) -> Result<(), dbase::FieldError> {
        self.0
            .iter()
            .try_for_each(|value| field_writer.write_next_field_value(value))
    }
}

fn write_dbf(path: &Path, table: &DataTable) -> Result<()> {
    crate::formats::refuse_repeated_names(&table.columns, "a dBASE")?;
    let fields: Vec<Field> = (0..table.col_count())
        .map(|c| Field::of(table, c))
        .collect::<Result<_>>()?;
    let mut builder = TableWriterBuilder::new();
    for (col, field) in table.columns.iter().zip(&fields) {
        let name = FieldName::try_from(col.name.as_str()).map_err(|_| {
            anyhow!(
                "a dBASE file cannot hold the column name '{}': use at most 10 characters",
                col.name
            )
        })?;
        builder = match field {
            Field::Logical => builder.add_logical_field(name),
            Field::Integer => builder.add_integer_field(name),
            Field::Number { decimals } => {
                builder.add_numeric_field(name, NUMBER_WIDTH as u8, *decimals)
            }
            Field::Date => builder.add_date_field(name),
            Field::DateTime => builder.add_datetime_field(name),
            Field::Text => builder.add_character_field(name, TEXT_WIDTH),
        };
    }
    let mut writer = builder
        .build_with_file_dest(path)
        .with_context(|| format!("creating DBF file {}", path.display()))?;
    for row in 0..table.row_count() {
        let values = fields
            .iter()
            .enumerate()
            .map(|(col, field)| field.value(table.get(row, col).unwrap_or(&CellValue::Null)))
            .collect();
        writer
            .write_record(&WriteRow(values))
            .map_err(|e| anyhow!("writing DBF row {row}: {e}"))?;
    }
    Ok(())
}

/// A number cell as the float a number field is written from. `None` for one a
/// float would round (a long whole number, the digits of an exact decimal
/// column): those columns are stored as text, digit for digit.
fn number_value(cell: &CellValue) -> Option<f64> {
    match cell {
        CellValue::Int(i) if crate::data::float_holds(*i) => Some(*i as f64),
        CellValue::Float(f) => Some(*f),
        _ => None,
    }
}

/// The decimals a number field needs for these cells: as many as their values
/// have, or as many as leave room for the longest one. `None` when one of them
/// is no number such a field holds.
fn number_decimals<'a, I: Iterator<Item = &'a CellValue>>(cells: impl Fn() -> I) -> Option<u8> {
    let (mut whole, mut decimals) = (0, 0);
    for cell in cells().filter(|c| !matches!(c, CellValue::Null)) {
        let text = number_value(cell)?.to_string();
        let (w, d) = text.split_once('.').unwrap_or((&text, ""));
        whole = whole.max(w.len());
        decimals = decimals.max(d.len());
    }
    if decimals > 0 {
        decimals = decimals.min(NUMBER_WIDTH.checked_sub(whole + 1)?);
    }
    // Rounding to fewer decimals can add a digit in front (9.99 is 10.0).
    let fits = |d: usize| {
        cells()
            .filter_map(number_value)
            .all(|f| format!("{f:.d$}").len() <= NUMBER_WIDTH)
    };
    let decimals = if fits(decimals) {
        decimals
    } else {
        decimals.checked_sub(1).filter(|d| fits(*d))?
    };
    u8::try_from(decimals).ok()
}

/// Whether `t` names a date column, in any spelling Octa uses.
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

fn date_value(cell: &CellValue) -> Option<dbase::Date> {
    let (CellValue::Date(s) | CellValue::DateTime(s) | CellValue::String(s)) = cell else {
        return None;
    };
    make_dbase_date(&NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()?)
}

fn datetime_value(cell: &CellValue) -> Option<dbase::DateTime> {
    let (CellValue::Date(s) | CellValue::DateTime(s) | CellValue::String(s)) = cell else {
        return None;
    };
    // A value with its own offset is its moment in UTC, as in Parquet; the
    // field holds whole seconds.
    let moment = crate::data::date_infer::read_iso(s)?.moment;
    let time = dbase::Time::new(moment.hour(), moment.minute(), moment.second()).ok()?;
    Some(dbase::DateTime::new(make_dbase_date(&moment.date())?, time))
}

/// dbase 0.8 made `Date::new` fallible instead of panicking, and its own range
/// checks are exactly the ones we used to duplicate here (year <= 9999,
/// month 1..=12, day 1..=31), so we just forward the `Result`. `try_from` guards
/// the one case dbase cannot see: a negative chrono year would wrap when cast.
fn make_dbase_date(d: &NaiveDate) -> Option<dbase::Date> {
    let year = u32::try_from(d.year()).ok()?;
    dbase::Date::new(d.day(), d.month(), year).ok()
}
