use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::{FormatReader, TableInfo};
use anyhow::{Context, Result};
use std::path::Path;

pub struct Hdf5Reader;

impl FormatReader for Hdf5Reader {
    fn name(&self) -> &str {
        "HDF5"
    }

    fn extensions(&self) -> &[&str] {
        &["h5", "hdf5", "hdf"]
    }

    /// The first dataset that reads, in the order [`Self::list_tables`]
    /// lists them; the first one's error when none does.
    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let mut first_error = None;
        for (_, dataset) in datasets(&open(path)?)? {
            match read_dataset(path, &dataset) {
                Ok(table) => return Ok(table),
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        Err(first_error
            .unwrap_or_else(|| anyhow::anyhow!("No readable datasets found in HDF5 file")))
    }

    /// Every dataset, however deep, named by its path (`/sensors/temperature`).
    /// One the reader cannot read is listed too, so the picker shows it and
    /// opening it says why.
    fn list_tables(&self, path: &Path) -> Result<Option<Vec<TableInfo>>> {
        let tables = datasets(&open(path)?)?
            .into_iter()
            .map(|(name, dataset)| TableInfo {
                name,
                schema: None,
                columns: columns_of(&dataset),
                row_count: Some(dataset.shape().first().map_or(1, |n| *n as usize)),
            })
            .collect();
        Ok(Some(tables))
    }

    fn read_table(&self, path: &Path, table: &str) -> Result<DataTable> {
        let dataset = open(path)?
            .dataset(table)
            .with_context(|| format!("no dataset {table} in {}", path.display()))?;
        read_dataset(path, &dataset)
    }
}

fn open(path: &Path) -> Result<hdf5_reader::Hdf5File> {
    // hdf5-reader 0.10 refuses chunks over 256 MiB by default; 0.9 had no
    // such cap, so allow what the format allows rather than a hidden limit.
    let options =
        hdf5_reader::OpenOptions::default().with_max_chunk_bytes(hdf5_reader::HDF5_MAX_CHUNK_BYTES);
    Ok(hdf5_reader::Hdf5File::open_with_options(path, options)?)
}

/// Every dataset with its path: a group's own datasets first, then each of
/// its groups in turn. A group linked twice (HDF5 allows loops) is walked once.
fn datasets(file: &hdf5_reader::Hdf5File) -> Result<Vec<(String, hdf5_reader::Dataset)>> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![(String::new(), file.root_group()?)];
    while let Some((prefix, group)) = stack.pop() {
        if !seen.insert(group.address()) {
            continue;
        }
        let (groups, sets) = group.members()?;
        found.extend(
            sets.into_iter()
                .map(|d| (format!("{prefix}/{}", d.name()), d)),
        );
        // Reversed, so the stack hands them back in the file's order.
        for g in groups.into_iter().rev() {
            stack.push((format!("{prefix}/{}", g.name()), g));
        }
    }
    Ok(found)
}

/// The columns [`read_dataset`] gives `dataset`, worked out from its type
/// and shape without reading it; none for a type it cannot read.
fn columns_of(dataset: &hdf5_reader::Dataset) -> Vec<ColumnInfo> {
    use hdf5_reader::messages::datatype::Datatype;
    let dtype = dataset.dtype();
    match dtype {
        Datatype::Compound { fields, .. } => compound_columns(fields),
        Datatype::String { .. } | Datatype::VarLen { .. } => value_columns(dataset.shape(), "Utf8"),
        _ if scalar_size(dtype).is_some() => {
            value_columns(dataset.shape(), &hdf5_type_to_string(dtype))
        }
        _ => Vec::new(),
    }
}

fn read_dataset(path: &Path, dataset: &hdf5_reader::Dataset) -> Result<DataTable> {
    use hdf5_reader::messages::datatype::Datatype;

    let dtype = dataset.dtype();
    let shape = dataset.shape();

    match dtype {
        // Compound dataset (like a pandas DataFrame stored in HDF5)
        Datatype::Compound { fields, .. } => read_compound_dataset(path, dataset, fields),
        // String dataset
        Datatype::String { .. } | Datatype::VarLen { .. } => {
            read_string_dataset(path, dataset, shape)
        }
        // Numbers of any width, and h5py's true/false, which is an enumeration.
        _ if scalar_size(dtype).is_some() => read_scalar_dataset(path, dataset, shape),
        _ => anyhow::bail!("Unsupported HDF5 dataset type: {:?}", dtype),
    }
}

fn read_compound_dataset(
    path: &Path,
    dataset: &hdf5_reader::Dataset,
    fields: &[hdf5_reader::messages::datatype::CompoundField],
) -> Result<DataTable> {
    use hdf5_reader::dtype_element_size;
    let columns = compound_columns(fields);

    // Read every record into a flat Vec<u8> via a one-off H5Type wrapper,
    // then slice each field from its byte offset using the declared layout.
    let array = dataset.read_array::<CompoundRow>()?;
    let record_size = dtype_element_size(dataset.dtype())?;

    let mut rows = Vec::with_capacity(array.len());
    for row_bytes in array.iter() {
        let bytes = &row_bytes.0;
        let mut row: Vec<CellValue> = Vec::with_capacity(fields.len());
        for field in fields {
            let offset = field.byte_offset as usize;
            let size = dtype_element_size(&field.datatype)?;
            let slice = if offset + size <= bytes.len() {
                &bytes[offset..offset + size]
            } else {
                // Truncated record (shouldn't happen for well-formed files).
                &[]
            };
            row.push(decode_compound_field(slice, &field.datatype));
        }
        debug_assert_eq!(record_size, bytes.len());
        rows.push(row);
    }

    Ok(DataTable {
        columns,
        rows,
        source_path: Some(path.to_string_lossy().to_string()),
        format_name: Some("HDF5".to_string()),
        ..DataTable::empty()
    })
}

fn compound_columns(fields: &[hdf5_reader::messages::datatype::CompoundField]) -> Vec<ColumnInfo> {
    fields
        .iter()
        .map(|f| ColumnInfo {
            name: f.name.clone(),
            data_type: hdf5_type_to_string(&f.datatype),
        })
        .collect()
}

/// Wraps a single compound record as an opaque byte buffer so we can use
/// `Dataset::read_array::<CompoundRow>()` to traverse the layout once and
/// then slice each declared field out of the bytes ourselves.
#[derive(Clone)]
struct CompoundRow(Vec<u8>);

impl hdf5_reader::H5Type for CompoundRow {
    fn hdf5_type() -> hdf5_reader::Datatype {
        // Placeholder - `read_array` never compares this against the
        // dataset's datatype; it only uses our `from_bytes`/`element_size`.
        hdf5_reader::Datatype::Opaque {
            size: 0,
            tag: String::new(),
        }
    }

    fn from_bytes(bytes: &[u8], dtype: &hdf5_reader::Datatype) -> hdf5_reader::error::Result<Self> {
        let n = hdf5_reader::dtype_element_size(dtype)?;
        let mut buf = vec![0u8; n];
        let take = bytes.len().min(n);
        buf[..take].copy_from_slice(&bytes[..take]);
        Ok(CompoundRow(buf))
    }

    fn element_size(dtype: &hdf5_reader::Datatype) -> usize {
        // 0.6 made this fallible; the H5Type trait still wants a plain usize,
        // so fall back to 0 on the (unexpected) error path.
        hdf5_reader::dtype_element_size(dtype).unwrap_or(0)
    }
}

fn decode_compound_field(bytes: &[u8], dtype: &hdf5_reader::Datatype) -> CellValue {
    use hdf5_reader::ByteOrder;
    use hdf5_reader::Datatype;
    use hdf5_reader::messages::datatype::StringSize;

    let little_endian = |bo: ByteOrder| matches!(bo, ByteOrder::LittleEndian);

    match dtype {
        Datatype::FixedPoint {
            size,
            signed,
            byte_order,
        } => {
            if bytes.len() < *size as usize {
                return CellValue::Null;
            }
            let buf = &bytes[..*size as usize];
            macro_rules! read_int {
                ($t:ty) => {{
                    let mut arr = [0u8; std::mem::size_of::<$t>()];
                    arr.copy_from_slice(buf);
                    if little_endian(*byte_order) {
                        <$t>::from_le_bytes(arr) as i64
                    } else {
                        <$t>::from_be_bytes(arr) as i64
                    }
                }};
            }
            let v = match (size, signed) {
                (1, true) => read_int!(i8),
                (1, false) => read_int!(u8),
                (2, true) => read_int!(i16),
                (2, false) => read_int!(u16),
                (4, true) => read_int!(i32),
                (4, false) => read_int!(u32),
                (8, true) => read_int!(i64),
                (8, false) => {
                    // u64 truncates above i64::MAX into negative i64; keep as f64 in that case.
                    let mut arr = [0u8; 8];
                    arr.copy_from_slice(buf);
                    let raw = if little_endian(*byte_order) {
                        u64::from_le_bytes(arr)
                    } else {
                        u64::from_be_bytes(arr)
                    };
                    if raw <= i64::MAX as u64 {
                        return CellValue::Int(raw as i64);
                    } else {
                        return CellValue::Float(raw as f64);
                    }
                }
                _ => return CellValue::Null,
            };
            CellValue::Int(v)
        }
        Datatype::FloatingPoint { size, byte_order } => {
            if bytes.len() < *size as usize {
                return CellValue::Null;
            }
            match size {
                2 => {
                    type Half = <arrow::datatypes::Float16Type as arrow::datatypes::ArrowPrimitiveType>::Native;
                    let arr = [bytes[0], bytes[1]];
                    let v = if little_endian(*byte_order) {
                        Half::from_le_bytes(arr)
                    } else {
                        Half::from_be_bytes(arr)
                    };
                    CellValue::Float(v.to_f64())
                }
                4 => {
                    let mut arr = [0u8; 4];
                    arr.copy_from_slice(&bytes[..4]);
                    let v = if little_endian(*byte_order) {
                        f32::from_le_bytes(arr)
                    } else {
                        f32::from_be_bytes(arr)
                    };
                    CellValue::Float(crate::data::f32_number(v))
                }
                8 => {
                    let mut arr = [0u8; 8];
                    arr.copy_from_slice(&bytes[..8]);
                    let v = if little_endian(*byte_order) {
                        f64::from_le_bytes(arr)
                    } else {
                        f64::from_be_bytes(arr)
                    };
                    CellValue::Float(v)
                }
                _ => CellValue::Null,
            }
        }
        // h5py's true/false is an enumeration of FALSE and TRUE; a value of any
        // other one is shown by its name.
        Datatype::Enum { base, members } => {
            let size = scalar_size(base).unwrap_or(bytes.len()).min(bytes.len());
            match members.iter().find(|m| m.value == bytes[..size]) {
                Some(m) if is_bool(members) => CellValue::Bool(m.name == "TRUE"),
                Some(m) => CellValue::String(m.name.clone()),
                None => decode_compound_field(bytes, base),
            }
        }
        Datatype::String {
            size: StringSize::Fixed(n),
            ..
        } => {
            let take = bytes.len().min(*n as usize);
            let raw = &bytes[..take];
            // Trim trailing null and space padding.
            let trimmed_end = raw
                .iter()
                .rposition(|b| *b != 0 && *b != b' ')
                .map(|i| i + 1)
                .unwrap_or(0);
            let s = String::from_utf8_lossy(&raw[..trimmed_end]).into_owned();
            CellValue::String(s)
        }
        // Variable-length strings inside a compound record contain a heap
        // pointer that requires global-heap traversal - out of scope for
        // the embedded compound decoder. Fall back to a placeholder so the
        // user knows the cell exists but isn't decoded.
        Datatype::String {
            size: StringSize::Variable,
            ..
        }
        | Datatype::VarLen { .. } => CellValue::String("(varlen)".to_string()),
        _ => CellValue::Null,
    }
}

fn read_string_dataset(
    path: &Path,
    dataset: &hdf5_reader::Dataset,
    shape: &[u64],
) -> Result<DataTable> {
    let cells = dataset.read_strings()?.into_iter().map(CellValue::String);
    Ok(table_of(path, shape, "Utf8".to_string(), cells))
}

/// A dataset as a table: one row per index of its first dimension and one
/// column per position in the others, in the order they are stored (as for a
/// NumPy array). A single value is one row.
fn table_of(
    path: &Path,
    shape: &[u64],
    data_type: String,
    cells: impl Iterator<Item = CellValue>,
) -> DataTable {
    let columns = value_columns(shape, &data_type);
    let ncols = columns.len();
    let mut cells = cells.fuse();
    let rows = std::iter::from_fn(|| {
        let row: Vec<CellValue> = cells.by_ref().take(ncols).collect();
        (ncols > 0 && row.len() == ncols).then_some(row)
    })
    .collect();
    DataTable {
        columns,
        rows,
        source_path: Some(path.to_string_lossy().to_string()),
        format_name: Some("HDF5".to_string()),
        ..DataTable::empty()
    }
}

/// One column per position past the first dimension: `value` when there is
/// one, else `col_0`, `col_1`...
fn value_columns(shape: &[u64], data_type: &str) -> Vec<ColumnInfo> {
    let ncols = shape.iter().skip(1).product::<u64>() as usize;
    (0..ncols)
        .map(|i| ColumnInfo {
            name: if ncols == 1 {
                "value".to_string()
            } else {
                format!("col_{i}")
            },
            data_type: data_type.to_string(),
        })
        .collect()
}

/// The bytes of one number, or of one enumeration value, that
/// [`decode_compound_field`] knows how to read.
fn scalar_size(dtype: &hdf5_reader::Datatype) -> Option<usize> {
    use hdf5_reader::Datatype;
    match dtype {
        Datatype::FixedPoint { size, .. } if matches!(size, 1 | 2 | 4 | 8) => Some(*size as usize),
        Datatype::FloatingPoint { size, .. } if matches!(size, 2 | 4 | 8) => Some(*size as usize),
        Datatype::Enum { base, .. } => scalar_size(base),
        _ => None,
    }
}

fn is_bool(members: &[hdf5_reader::EnumMember]) -> bool {
    members.len() == 2
        && members
            .iter()
            .all(|m| m.name == "TRUE" || m.name == "FALSE")
}

/// The raw bytes of one number, at most eight of them, as [`CompoundRow`] is
/// for a whole record.
#[derive(Clone)]
struct RawScalar([u8; 8]);

impl hdf5_reader::H5Type for RawScalar {
    fn hdf5_type() -> hdf5_reader::Datatype {
        CompoundRow::hdf5_type()
    }

    fn from_bytes(bytes: &[u8], _: &hdf5_reader::Datatype) -> hdf5_reader::error::Result<Self> {
        let mut raw = [0u8; 8];
        let take = bytes.len().min(8);
        raw[..take].copy_from_slice(&bytes[..take]);
        Ok(Self(raw))
    }

    fn element_size(dtype: &hdf5_reader::Datatype) -> usize {
        CompoundRow::element_size(dtype)
    }
}

fn read_scalar_dataset(
    path: &Path,
    dataset: &hdf5_reader::Dataset,
    shape: &[u64],
) -> Result<DataTable> {
    let dtype = dataset.dtype();
    let array = dataset.read_array::<RawScalar>()?;
    // `iter` walks the last dimension first, whatever the shape.
    let cells = array.iter().map(|v| decode_compound_field(&v.0, dtype));
    Ok(table_of(path, shape, hdf5_type_to_string(dtype), cells))
}

fn hdf5_type_to_string(dt: &hdf5_reader::messages::datatype::Datatype) -> String {
    use hdf5_reader::messages::datatype::Datatype;
    match dt {
        Datatype::FixedPoint {
            size, signed: true, ..
        } => match size {
            1 => "Int8".to_string(),
            2 => "Int16".to_string(),
            4 => "Int32".to_string(),
            8 => "Int64".to_string(),
            _ => "Int64".to_string(),
        },
        Datatype::FixedPoint {
            size,
            signed: false,
            ..
        } => match size {
            1 => "UInt8".to_string(),
            2 => "UInt16".to_string(),
            4 => "UInt32".to_string(),
            8 => "UInt64".to_string(),
            _ => "UInt64".to_string(),
        },
        Datatype::Enum { members, .. } if is_bool(members) => "Boolean".to_string(),
        Datatype::FloatingPoint { size, .. } => match size {
            4 => "Float32".to_string(),
            8 => "Float64".to_string(),
            _ => "Float64".to_string(),
        },
        Datatype::String { .. } | Datatype::VarLen { .. } => "Utf8".to_string(),
        _ => "Utf8".to_string(),
    }
}
