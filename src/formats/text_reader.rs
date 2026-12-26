use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::Result;
use std::path::Path;

/// Reader for plain text, config, and source-code files. Each line becomes a
/// row with a single "Line" column; the raw editor's syntect pass highlights
/// the recognised languages.
///
/// The source-code / markup extensions mirror `ui::syntax::HIGHLIGHT_WHITELIST`
/// so that every file Octa can syntax-highlight is also a *supported* file
/// (listed in the open dialog's "All Supported" filter) rather than something
/// that only opens via an unadvertised fallback. The
/// `highlight_whitelist_is_supported` test keeps the two lists from drifting.
pub struct TextReader;

impl FormatReader for TextReader {
    fn name(&self) -> &str {
        "Text"
    }

    fn extensions(&self) -> &[&str] {
        &[
            // Plain text / config
            "txt",
            "cfg",
            "ini",
            "conf",
            "bat",
            "ps1",
            "env",
            "gitignore",
            "dockerignore",
            "editorconfig",
            "properties",
            // Shell family
            "sh",
            "bash",
            "zsh",
            "fish",
            // Python
            "py",
            "pyw",
            "pyi",
            // Rust
            "rs",
            // C / C++ / headers
            "c",
            "cpp",
            "cc",
            "cxx",
            "h",
            "hpp",
            "hxx",
            // Go
            "go",
            // Web / JS / TS
            "js",
            "jsx",
            "mjs",
            "cjs",
            "ts",
            "tsx",
            "html",
            "htm",
            "css",
            "scss",
            "sass",
            // JVM family
            "java",
            "kt",
            "kts",
            "scala",
            "groovy",
            // Scripting
            "rb",
            "php",
            "pl",
            "lua",
            "swift",
            // Data-science neighbours
            "r",
            "jl",
            // SQL. Claimed here on purpose: a `.sql` is text until you ask
            // for the SQL dump reader by name, and without a claim it would
            // be hidden by the sidebar's extension filter and left
            // uncoloured, so you could not reach the file to ask.
            "sql",
            // Misc
            "tex",
            "dart",
            "ex",
            "exs",
            // Terraform / HCL - opened as text; the raw editor's syntect
            // pass adds proper highlighting via the bundled .sublime-syntax.
            "tf",
            "tfvars",
            "hcl",
        ]
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        self.write_file_with_options(path, table, &Default::default())
    }

    /// The lines in `opts.csv`'s character set, through a temp file, so a
    /// write refused for a character the set cannot store leaves the old file.
    fn write_file_with_options(
        &self,
        path: &Path,
        table: &DataTable,
        opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<()> {
        // One line per row. A single column (a text file reads in as one) is
        // the lines alone; several are joined by tabs under a line of their
        // names, so no column is dropped.
        // ponytail: a tab or line break inside a value is written as it is; a
        // text file has no quoting, `.tsv` does.
        let cols = table.col_count();
        let cell = |row: usize, col: usize| match table.get(row, col) {
            Some(CellValue::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        };
        let mut lines = Vec::with_capacity(table.row_count() + 1);
        if cols > 1 {
            let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
            lines.push(names.join("\t"));
        }
        for row in 0..table.row_count() {
            let values: Vec<String> = (0..cols.max(1)).map(|col| cell(row, col)).collect();
            lines.push(values.join("\t"));
        }
        let bytes = crate::formats::charset::encode_text(
            &lines.join("\n"),
            opts.csv.target()?,
            opts.csv.replace_unstorable,
        )?;
        crate::formats::write_atomically(path, |tmp| Ok(std::fs::write(tmp, &bytes)?))
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        read_file_as(path, None)
    }
}

/// Read `path` in `forced`, or in the character set it is in, so non-UTF-8
/// files (Windows-1252 / Latin-1 / UTF-16) open as readable text instead of
/// failing on invalid UTF-8.
pub fn read_file_as(
    path: &Path,
    forced: Option<&'static encoding_rs::Encoding>,
) -> Result<DataTable> {
    let bytes = std::fs::read(path)?;
    crate::data::encoding::refuse_utf32(&bytes)?;
    let (content, used) = crate::data::encoding::decode_with(&bytes, forced);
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
    table.format_name = Some("Text".to_string());
    table.source_charset = (used != encoding_rs::UTF_8).then(|| used.name());
    table
        .damage
        .extend(crate::formats::damage::bad_bytes(&bytes, used));
    Ok(table)
}

#[cfg(test)]
#[path = "text_reader_tests.rs"]
mod tests;
