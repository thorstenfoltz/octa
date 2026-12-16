//! `--db-overview --in-db CONNECTION[/SCHEMA] ...`: every table (with
//! --overview-columns every column) of the places named, from the
//! catalogue. Progress, the summary and every place not read in full go to
//! stderr; the table goes to stdout.

use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};

use octa::data::sources::{CancelSlot, Status, Work, plan_databases, summary_lines};
use octa::db::{DbConnection, overview};
use octa::ui::settings::AppSettings;

use super::OutputFormat;
use super::output::write_table;

pub fn run(places: Vec<String>, yes: bool, columns: bool, format: OutputFormat) -> Result<()> {
    let settings = AppSettings::load();
    let picks = super::places::db_picks(&places, &settings)?;
    let connect = |c: &DbConnection| super::db::connect(c, &settings);
    let cancel = AtomicBool::new(false);
    let plan = plan_databases(Work::Overview, &picks, &connect, &cancel)?;
    if !super::places::ask_to_start(&summary_lines(&plan), yes)? {
        bail!("nothing was run");
    }
    let out = overview::run(
        &plan,
        &connect,
        &super::places::progress,
        &cancel,
        &CancelSlot::default(),
    );
    for line in out.problems() {
        eprintln!("warning: {line}");
    }
    if out.cut {
        eprintln!("warning: pass --rows all to read past the initial-load row cap");
    }
    if out
        .outcomes
        .iter()
        .all(|o| matches!(o.status, Status::Failed(_) | Status::Skipped(_)))
    {
        bail!("no place could be read");
    }
    write_table(if columns { &out.columns } else { &out.tables }, format)
}
