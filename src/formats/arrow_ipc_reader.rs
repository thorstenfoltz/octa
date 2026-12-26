use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::{Result, bail};
use arrow::ipc::reader::{FileReader, read_footer_length};
use arrow::ipc::{Block, root_as_footer};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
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
        super::guarded("Arrow IPC", || schema_of(path))
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        super::guarded("Arrow IPC", || read_whole(path))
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

/// The library reserves as much memory as the footer states, before it reads.
/// One damaged byte asked for 256 GB: Linux refuses that, macOS hands it out,
/// and filling it ended the program. So the footer is held against the file.
fn open(path: &Path) -> Result<FileReader<File>> {
    let mut file = File::open(path)?;
    if !footer_fits(&mut file)? {
        bail!("the Arrow IPC file is damaged (it states more than the file holds)");
    }
    Ok(FileReader::try_new(file, None)?)
}

/// Whether the footer and every block it lists lie inside the file. A footer
/// that cannot be read passes: the library says what is wrong with it.
fn footer_fits(file: &mut File) -> Result<bool> {
    const TAIL: u64 = 10;
    let size = file.metadata()?.len();
    if size < TAIL {
        return Ok(true);
    }
    let mut tail = [0; TAIL as usize];
    file.seek(SeekFrom::Start(size - TAIL))?;
    file.read_exact(&mut tail)?;
    let length = read_footer_length(tail)?;
    let Some(start) = (size - TAIL).checked_sub(length as u64) else {
        return Ok(false);
    };
    let mut footer = vec![0; length];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut footer)?;
    let Ok(footer) = root_as_footer(&footer) else {
        return Ok(true);
    };
    let fits = |block: &Block| {
        [
            block.offset(),
            block.metaDataLength().into(),
            block.bodyLength(),
        ]
        .into_iter()
        .try_fold(0_u64, |sum, part| sum.checked_add(part.try_into().ok()?))
        .is_some_and(|end| end <= size)
    };
    let blocks = [footer.dictionaries(), footer.recordBatches()];
    Ok(blocks.into_iter().flatten().flatten().all(fits))
}

fn schema_of(path: &Path) -> Result<Vec<ColumnInfo>> {
    let reader = open(path)?;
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
    let reader = open(path)?;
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

#[cfg(test)]
#[path = "arrow_ipc_reader_tests.rs"]
mod tests;
