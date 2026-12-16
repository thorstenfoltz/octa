//! `--search TEXT [--search-mode MODE] --in-db .. --in-cloud .. --in-folder ..`:
//! every cell holding TEXT in the places named. The summary, progress and
//! every place not searched in full go to stderr; the hits go to stdout.

use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};

use octa::data::source_search;
use octa::data::sources::{CancelSlot, Find, Status, Watch, stop_on};
use octa::ui::settings::AppSettings;

use super::OutputFormat;
use super::action::PlaceArgs;
use super::output::write_table;
use super::places::{ask_to_start, db_picks, folder_picks, progress, with_reach};

pub fn run(find: Find, places: PlaceArgs, format: OutputFormat) -> Result<()> {
    let settings = AppSettings::load();
    let dbs = db_picks(&places.db, &settings)?;
    let folders = folder_picks(&places);
    let cancel = AtomicBool::new(false);
    with_reach(&settings, |reach| {
        let plan = source_search::plan(&find, &dbs, &folders, reach, &cancel)?;
        if !ask_to_start(&source_search::summary(&plan, &find), places.yes)? {
            bail!("nothing was run");
        }
        let slot = CancelSlot::default();
        let stop = stop_on(&cancel);
        let watch = Watch {
            progress: &progress,
            stop: &stop,
            slot: &slot,
        };
        let mut hits = Vec::new();
        let done = source_search::run(&plan, &find, reach, &watch, &mut |h| hits.extend(h));
        // The run's own notes say what was read in part; drop the reader's
        // records so dispatch does not repeat them.
        octa::formats::partial_reads::take();
        for line in done.problems() {
            eprintln!("warning: {line}");
        }
        if !done.outcomes.is_empty()
            && done
                .outcomes
                .iter()
                .all(|o| matches!(o.status, Status::Failed(_)))
        {
            bail!("no place could be searched");
        }
        write_table(&source_search::hits_table(&hits), format)
    })
}
