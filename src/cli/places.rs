//! Where a command-line run may read (`--in-db`, `--in-cloud`,
//! `--in-folder`), and the question before it starts. Every run that touches
//! places beyond one file passes through [`ask_to_start`].

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{Result, bail};

use octa::data::folder_compare::scan::{Root, open_root};
use octa::data::sources::{DbPick, FileLimits, FolderPick, Reach, known_extensions};
use octa::db::DbConnection;
use octa::ui::settings::AppSettings;

use super::action::PlaceArgs;

/// `--in-db` values as picks. A connection name holding a `/` cannot be
/// named this way; its id can.
pub(crate) fn db_picks(specs: &[String], settings: &AppSettings) -> Result<Vec<DbPick>> {
    specs
        .iter()
        .map(|spec| {
            let parts: Vec<&str> = spec.splitn(3, '/').collect();
            let name = parts[0];
            let conn = super::db::connection_named(settings, name)?;
            let (catalog, schema) = match (conn.engine.has_catalogs(), &parts[1..]) {
                (false, []) => (None, None),
                (false, [s]) => (None, Some(*s)),
                (true, [c]) => (Some(*c), None),
                (true, [c, s]) => (Some(*c), Some(*s)),
                (true, _) => bail!(
                    "--in-db {spec}: {} keeps its schemas in catalogs, name one as {name}/CATALOG",
                    conn.engine.label()
                ),
                (false, _) => bail!(
                    "--in-db {spec}: {} has no catalogs, name a schema as {name}/SCHEMA",
                    conn.engine.label()
                ),
            };
            Ok(DbPick {
                conn,
                catalog: catalog.map(str::to_string),
                schemas: schema.map(|s| vec![s.to_string()]).unwrap_or_default(),
            })
        })
        .collect()
}

/// Print what a run will touch on stderr, then ask. `--yes` answers yes;
/// with no terminal to ask on, the run is refused, so a script never starts
/// a billed scan by accident.
pub(crate) fn ask_to_start(lines: &[String], yes: bool) -> Result<bool> {
    for line in lines {
        eprintln!("{line}");
    }
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!("nothing was run: pass --yes to start without being asked");
    }
    eprint!("Start? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// `--in-cloud` URLs, then `--in-folder` paths, as picks, each with
/// `--recursive`'s subfolders.
pub(crate) fn folder_picks(p: &PlaceArgs) -> Vec<FolderPick> {
    let cloud = p.cloud.iter().map(|u| FolderPick {
        root: Root::Url(u.clone()),
        label: u.clone(),
        subfolders: p.recursive,
    });
    let local = p.folders.iter().map(|f| FolderPick {
        root: Root::Local(f.clone()),
        label: f.display().to_string(),
        subfolders: p.recursive,
    });
    cloud.chain(local).collect()
}

/// Call `f` with what a run needs to reach its places, from Settings.
pub(crate) fn with_reach<R>(settings: &AppSettings, f: impl FnOnce(&Reach) -> R) -> R {
    let connect = |c: &DbConnection| super::db::connect(c, settings);
    let open = |root: &Root| open_root(root, settings);
    f(&Reach {
        connect: &connect,
        open: &open,
        known: known_extensions(settings),
        limits: FileLimits::from_settings(settings),
    })
}

/// A run's progress on stderr, one line per place.
pub(crate) fn progress(done: usize, total: usize, at: &str) {
    if !at.is_empty() {
        eprintln!("[{}/{total}] {at}", done + 1);
    }
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
