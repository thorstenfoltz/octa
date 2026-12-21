//! `octa --head <FILE> [-n N]` - print the first N rows of a file.
//!
//! For streaming readers (Parquet/CSV/TSV) the file loads with the standard
//! `initial_load_rows` cap; `--head -n` then slices the head off that. So
//! `octa --head huge.parquet -n 10` is fast because the reader itself stops
//! early via the cap; the slice is just a vector truncate. A CSV/TSV whose
//! head is in another character set is transcoded whole first; so is one
//! whose first bad byte lies inside the rows read, re-read through the copy.
//!
//! With `--sort-by` the rows that were loaded (up to that same cap) are sorted
//! first and the head is taken from the sorted rows.

use std::path::PathBuf;

use octa::data::DataTable;

use super::OutputFormat;
use super::output::write_table;

pub fn run(
    path: PathBuf,
    table_name: Option<String>,
    n: usize,
    sort: super::SortArgs,
    format: OutputFormat,
) -> anyhow::Result<()> {
    // Check the flags before reading, so a typo fails fast.
    let step = sort.step()?;
    let mut table = super::read_one(&path, table_name.as_deref())?;
    if let Some(step) = step {
        step.apply(&mut table)?;
    }
    truncate_to(&mut table, n);
    write_table(&table, format)?;
    Ok(())
}

fn truncate_to(table: &mut DataTable, n: usize) {
    if table.row_count() > n {
        table.rows.truncate(n);
        // total_rows is the "what's still available beyond what's loaded"
        // marker; once we've sliced to head, the value loses meaning.
        // Drop it so downstream code doesn't show a misleading "+N more".
        table.total_rows = None;
    }
}
