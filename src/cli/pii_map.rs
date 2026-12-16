//! `--pii-map --in-db .. --in-cloud .. --in-folder .. [--pii-sample N]`:
//! the columns that look like personal data in the places named. The
//! Findings table goes to stdout; the summary, progress, the note on what
//! is found by name only, and every place not read in full go to stderr.

use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};

use octa::data::pii_map;
use octa::data::sources::{CancelSlot, Status, Watch, stop_on, summary_lines};
use octa::i18n::t;
use octa::ui::settings::AppSettings;

use super::OutputFormat;
use super::action::PlaceArgs;
use super::output::write_table;
use super::places::{ask_to_start, db_picks, folder_picks, progress, with_reach};

pub fn run(sample: Option<usize>, places: PlaceArgs, format: OutputFormat) -> Result<()> {
    let settings = AppSettings::load();
    let sample = match sample {
        Some(n) => Some(n.max(1)),
        None => settings.pii_map_sample(),
    };
    let dbs = db_picks(&places.db, &settings)?;
    let folders = folder_picks(&places);
    let cancel = AtomicBool::new(false);
    with_reach(&settings, |reach| {
        let plan = pii_map::plan(sample, &dbs, &folders, reach, &cancel)?;
        if !ask_to_start(&summary_lines(&plan), places.yes)? {
            bail!("nothing was run");
        }
        let slot = CancelSlot::default();
        let stop = stop_on(&cancel);
        let watch = Watch {
            progress: &progress,
            stop: &stop,
            slot: &slot,
        };
        let map = pii_map::run(&plan, reach, &watch);
        // A sample is not a file read in part; the Checked rows say what was read.
        octa::formats::partial_reads::take();
        eprintln!("note: {}", t("pii_map.name_only"));
        for line in map.problems() {
            eprintln!("warning: {line}");
        }
        if !map.outcomes.is_empty()
            && map
                .outcomes
                .iter()
                .all(|o| matches!(o.status, Status::Failed(_)))
        {
            bail!("no place could be read");
        }
        write_table(&map.findings, format)
    })
}
