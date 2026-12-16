//! `octa --sepa FILE --sepa-out OUT --sepa-name COL --sepa-iban COL
//! --sepa-amount COL --debtor-name TEXT --debtor-iban IBAN [...]`: the rows
//! as a SEPA credit transfer file (pain.001) for online banking. Checks every
//! row first and writes nothing while any problem is left; each problem is
//! listed with its row number. Same engine as the GUI's File > SEPA transfer
//! file... and the MCP tool `sepa_transfer`.

use std::path::PathBuf;

use chrono::{Local, NaiveDate};
use octa::data::reference::Pick;
use octa::data::sepa::{Debtor, SepaSpec, Version, build, problem_lines, summary};

#[derive(Debug)]
pub struct Args {
    pub path: PathBuf,
    pub out: PathBuf,
    pub name: String,
    pub iban: String,
    pub amount: String,
    pub bic: Option<String>,
    pub reference: Option<String>,
    pub reference_text: Option<String>,
    pub end_to_end: Option<String>,
    pub debtor: Debtor,
    pub date: Option<NaiveDate>,
    pub version: Version,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let table = super::read_table(&args.path)?;
    let col = |name: &str| table.column_index(name).map(Pick::Column);
    let reference = match (&args.reference, &args.reference_text) {
        (Some(c), _) => Some(col(c)?),
        (None, Some(text)) => Some(Pick::Fixed(text.clone())),
        (None, None) => None,
    };
    let now = Local::now().naive_local();
    let spec = SepaSpec {
        debtor: args.debtor,
        execution: args.date.unwrap_or(now.date()),
        version: args.version,
        name: col(&args.name)?,
        iban: col(&args.iban)?,
        amount: col(&args.amount)?,
        bic: args.bic.as_deref().map(col).transpose()?,
        reference,
        end_to_end: args
            .end_to_end
            .as_deref()
            .map(|c| table.column_index(c))
            .transpose()?,
    };
    let rows: Vec<usize> = (0..table.row_count()).collect();
    let built = build(&table, &rows, &spec, now).map_err(|problems| {
        anyhow::anyhow!(
            "--sepa: nothing written, {} problem(s):\n{}",
            problems.len(),
            problem_lines(&problems)
        )
    })?;
    std::fs::write(&args.out, &built.xml)?;
    println!("{}", summary(&built));
    eprintln!("wrote {}", args.out.display());
    Ok(())
}
