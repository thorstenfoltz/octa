use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::Result;
use std::path::Path;

/// Reader for Markdown files (.md, .markdown).
/// Each line becomes a row with a single "Line" column (for table view).
/// The primary view is the rendered Markdown view.
pub struct MarkdownReader;

impl FormatReader for MarkdownReader {
    fn name(&self) -> &str {
        "Markdown"
    }

    fn extensions(&self) -> &[&str] {
        &["md", "markdown", "mdown", "mkd"]
    }

    fn supports_write(&self) -> bool {
        true
    }

    /// A document's lines (a Markdown or text file reads in as one column of
    /// them, named `Line`) are written back as those lines; any other table
    /// is a Markdown table, so no column and no column name is dropped.
    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        let lines = table.col_count() == 1
            && (table.columns[0].name == "Line"
                || matches!(table.format_name.as_deref(), Some("Markdown" | "Text")));
        if !lines {
            let block = crate::data::copy_formats::Block {
                table,
                cols: (0..table.col_count()).collect(),
                rows: (0..table.row_count()).collect(),
                only: None,
            };
            let text = crate::data::copy_formats::to_markdown(&block);
            return crate::formats::write_atomically(path, |tmp| Ok(std::fs::write(tmp, text)?));
        }
        let mut lines = Vec::with_capacity(table.row_count());
        for row in 0..table.row_count() {
            match table.get(row, 0) {
                Some(CellValue::String(s)) => lines.push(s.clone()),
                Some(v) => lines.push(v.to_string()),
                None => lines.push(String::new()),
            }
        }
        crate::formats::write_atomically(path, |tmp| Ok(std::fs::write(tmp, lines.join("\n"))?))
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        // Auto-detect the encoding (see TextReader) so non-UTF-8 markdown opens.
        let content = crate::data::encoding::read_to_string_detected(path)?;
        let lines: Vec<&str> = content.lines().collect();

        let columns = vec![ColumnInfo {
            name: "Line".to_string(),
            data_type: "Utf8".to_string(),
        }];

        let rows: Vec<Vec<CellValue>> = lines
            .iter()
            .map(|line| vec![CellValue::String(line.to_string())])
            .collect();

        let mut table = DataTable::empty();
        table.columns = columns;
        table.rows = rows;
        table.source_path = Some(path.to_string_lossy().to_string());
        table.format_name = Some("Markdown".to_string());
        Ok(table)
    }
}

#[cfg(test)]
#[path = "markdown_reader_tests.rs"]
mod tests;
