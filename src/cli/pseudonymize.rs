//! `octa --pseudonymize COL[,COL...] FILE --key-file KEY --password-env VAR` -
//! swap the values of the named columns for codes, keep the key that turns
//! them back, and print the table. Never modifies FILE. Same engine as the GUI
//! dialog and the MCP tool; [`super::restore_values`] is the way back.

use std::path::PathBuf;

use octa::data::transform::{PSEUDO_DEFAULT_PREFIX, code_columns};

use super::OutputFormat;
use super::convert::passphrase_from_env;
use super::output::write_table;

/// The flags `--pseudonymize` and `--restore-values` share.
#[derive(Debug)]
pub struct KeyArgs {
    /// Comma-separated column names.
    pub columns: String,
    pub file: PathBuf,
    pub key_file: PathBuf,
    pub password_env: String,
}

/// The indices of a comma-separated list of column names.
pub(super) fn columns_of(table: &octa::data::DataTable, list: &str) -> anyhow::Result<Vec<usize>> {
    let names: Vec<&str> = list
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    anyhow::ensure!(!names.is_empty(), "name at least one column");
    names.into_iter().map(|n| table.column_index(n)).collect()
}

pub fn run(
    args: KeyArgs,
    prefix: Option<String>,
    extend: bool,
    format: OutputFormat,
) -> anyhow::Result<()> {
    // Before the file is read: a bad invocation must not read a large one first.
    let password = passphrase_from_env(&args.password_env)?;
    let mut table = super::read_table(&args.file)?;
    let cols = columns_of(&table, &args.columns)?;
    let coded = code_columns(
        &mut table,
        &cols,
        prefix.as_deref().unwrap_or(PSEUDO_DEFAULT_PREFIX),
        &args.key_file,
        &password,
        extend,
    )?;
    if coded.new_codes > 0 {
        eprintln!(
            "note: {} new codes, the key is in {}",
            coded.new_codes,
            args.key_file.display()
        );
    } else {
        eprintln!("note: no new values to code, no key file was written");
    }
    write_table(&table, format)
}
