use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::Result;
use arrow::ipc::reader::FileReader;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

pub struct ArrowIpcReader;

impl FormatReader for ArrowIpcReader {
    fn name(&self) -> &str {
        "Arrow IPC"
    }

    fn extensions(&self) -> &[&str] {
        &["arrow", "ipc", "feather"]
    }

    fn keeps_time_zones(&self) -> bool {
        true
    }

    fn emptied(&self, table: &DataTable) -> Vec<crate::formats::emptied::Emptied> {
        super::parquet_reader::emptied_cells(table)
    }

    fn supports_write(&self) -> bool {
        true
    }

    /// Header only: the IPC file's schema message, no record batch decoded.
    fn read_schema(&self, path: &Path) -> Result<Vec<ColumnInfo>> {
        guarded(|| schema_of(path))
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        guarded(|| read_whole(path))
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        use arrow::datatypes::{Field, Schema};
        use arrow::ipc::writer::FileWriter;

        let fields: Vec<Field> = table
            .columns
            .iter()
            .map(|col| {
                Field::new(
                    &col.name,
                    super::parquet_reader::data_type_from_string(&col.data_type),
                    true,
                )
            })
            .collect();
        let schema = Arc::new(Schema::new(fields));
        let types: Vec<arrow::datatypes::DataType> = schema
            .fields()
            .iter()
            .map(|f| f.data_type().clone())
            .collect();
        super::parquet_reader::refuse_unwritable_decimals(table, &types)?;

        let num_rows = table.row_count();
        let mut arrays: Vec<Arc<dyn arrow::array::Array>> = Vec::with_capacity(table.col_count());

        for col_idx in 0..table.col_count() {
            let arrow_type =
                super::parquet_reader::data_type_from_string(&table.columns[col_idx].data_type);
            let array = super::parquet_reader::build_noted(&arrow_type, table, col_idx, num_rows);
            arrays.push(array);
        }

        let batch = arrow::record_batch::RecordBatch::try_new(schema.clone(), arrays)?;
        super::write_atomically(path, |tmp| {
            let mut writer = FileWriter::try_new(File::create(tmp)?, &schema)?;
            writer.write(&batch)?;
            writer.finish()?;
            Ok(())
        })
    }
}

/// arrow-ipc slices buffers at the offsets the file states and panics on a
/// damaged one (seen in `tests/malformed_files_tests.rs`); that must be an
/// error, not a closed window.
fn guarded<T>(read: impl FnOnce() -> Result<T>) -> Result<T> {
    crate::diagnostics::crash::caught(read)
        .unwrap_or_else(|e| Err(anyhow::anyhow!("the Arrow IPC file is damaged ({e})")))
}

fn schema_of(path: &Path) -> Result<Vec<ColumnInfo>> {
    let file = File::open(path)?;
    let reader = FileReader::try_new(file, None)?;
    Ok(reader
        .schema()
        .fields()
        .iter()
        .map(|f| ColumnInfo {
            name: f.name().clone(),
            data_type: crate::formats::parquet_reader::arrow_type_name(f.data_type()),
        })
        .collect())
}

fn read_whole(path: &Path) -> Result<DataTable> {
    let file = File::open(path)?;
    let reader = FileReader::try_new(file, None)?;
    let schema = reader.schema();

    let columns: Vec<ColumnInfo> = schema
        .fields()
        .iter()
        .map(|f| ColumnInfo {
            name: f.name().clone(),
            data_type: crate::formats::parquet_reader::arrow_type_name(f.data_type()),
        })
        .collect();

    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    for batch_result in reader {
        let batch = batch_result?;
        for row_idx in 0..batch.num_rows() {
            let mut row = Vec::with_capacity(batch.num_columns());
            for col_idx in 0..batch.num_columns() {
                let array = batch.column(col_idx);
                let value = super::parquet_reader::arrow_value_to_cell(array, row_idx);
                row.push(value);
            }
            rows.push(row);
        }
    }

    let mut table = DataTable {
        columns,
        rows,
        source_path: Some(path.to_string_lossy().to_string()),
        format_name: Some("Arrow IPC".to_string()),
        ..DataTable::empty()
    };
    crate::data::times::settle_interval_columns(&mut table);
    Ok(table)
}
