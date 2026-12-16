//! `octa --restore-values COL[,COL...] FILE --key-file KEY --password-env VAR` -
//! turn the codes `--pseudonymize` wrote back into the real values and print
//! the table. Never modifies FILE.

use octa::data::transform::{apply_pseudonyms, read_pseudo_key, restore_pseudonyms};

use super::OutputFormat;
use super::convert::passphrase_from_env;
use super::output::write_table;
use super::pseudonymize::{KeyArgs, columns_of};

pub fn run(args: KeyArgs, format: OutputFormat) -> anyhow::Result<()> {
    let password = passphrase_from_env(&args.password_env)?;
    let key = read_pseudo_key(&args.key_file, &password)?;
    let mut table = super::read_table(&args.file)?;
    let cols = columns_of(&table, &args.columns)?;
    let restored = restore_pseudonyms(&table, &cols, &key);
    if restored.unknown > 0 {
        eprintln!(
            "note: {} cells hold no code from this key and stay as they are",
            restored.unknown
        );
    }
    apply_pseudonyms(&mut table, restored.columns);
    write_table(&table, format)
}
