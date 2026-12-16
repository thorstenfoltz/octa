//! `octa --convert-units FILE --convert-column COL --to-unit UNIT
//! [--from-unit UNIT | --from-unit-column COL]`: add the column converted
//! into another unit right after it and print the table. Without a source
//! unit, each cell names its own (`12 kg`). Never modifies FILE. Same engine
//! as the GUI's Convert units and the MCP tool `convert_units`.

use std::path::PathBuf;

use octa::data::unit_convert::{add_converted_column, resolve, summary};

use super::OutputFormat;
use super::output::write_table;

#[derive(Debug)]
pub struct Args {
    pub path: PathBuf,
    pub column: String,
    pub to: String,
    pub from: Option<String>,
    pub unit_column: Option<String>,
}

pub fn run(args: Args, format: OutputFormat) -> anyhow::Result<()> {
    let mut table = super::read_table(&args.path)?;
    let spec = resolve(
        &table,
        &args.column,
        &args.to,
        args.from.as_deref(),
        args.unit_column.as_deref(),
    )?;
    let out = add_converted_column(&mut table, &spec)
        .map_err(|e| anyhow::anyhow!("--convert-units: {}", octa::i18n::t(e.key())))?;
    table.apply_edits();
    write_table(&table, format)?;
    eprintln!("{}", summary(&out));
    Ok(())
}
