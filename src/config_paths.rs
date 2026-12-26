//! Where Octa keeps its own files: one folder, sorted into subfolders.
//!
//! ```text
//! octa/            OCTA_CONFIG_DIR, or the platform's config folder
//!   settings.toml  models.toml
//!   assistant/     conversations, tool log, saved prompts
//!   sql/           query history, snippets, Ask history
//!   state/         recent files, last session, search history, running instance
//!   recipes/       versions/
//!   cache/         library/  reference/  ocr/
//!   logs/          octa.log, crash details, debug reports
//!   backups/       copies of settings.toml
//! ```
//!
//! Until 0.23.0 most of these lay loose in the folder itself. [`migrate`] runs
//! at every start and moves what is still in its old place; nothing is ever
//! overwritten or deleted. An item that cannot be moved (a read-only mount, a
//! file held open) is used where it is until a later start can move it.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::ui::settings::AppSettings;

/// One file or folder that lived loose in the config folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// Its place, relative to the config folder.
    pub now: &'static str,
    /// Its name before 0.23.0, in the config folder itself.
    pub was: &'static str,
}

pub const CHAT_SESSIONS: Item = item("assistant/chat_sessions", "chat_sessions");
pub const CHAT_AUDIT: Item = item("assistant/chat_audit", "chat_audit");
pub const CHAT_PROMPTS: Item = item("assistant/chat_prompts.json", "chat_prompts.json");
pub const SQL_HISTORY: Item = item("sql/sql_history.json", "sql_history.json");
pub const SQL_SNIPPETS: Item = item("sql/sql_snippets.json", "sql_snippets.json");
pub const ASK_HISTORY: Item = item("sql/ask_history.json", "ask_history.json");
pub const RECENT: Item = item("state/recent.toml", "recent.toml");
pub const SESSION: Item = item("state/session.toml", "session.toml");
pub const SEARCH_HISTORY: Item = item("state/search_history.json", "search_history.json");
pub const INSTANCE: Item = item("state/instance", "instance");
pub const LIBRARY_CACHE: Item = item("cache/library", "library_cache");
pub const REFERENCE: Item = item("cache/reference", "reference");
pub const OCR: Item = item("cache/ocr", "ocr");
pub const NOTIFY_ICON: Item = item("cache/octa-notify.png", "octa-notify.png");
/// No Octa writes this one any more.
const THEMES: Item = item("backups/themes.toml", "themes.toml");

pub const ITEMS: &[Item] = &[
    CHAT_SESSIONS,
    CHAT_AUDIT,
    CHAT_PROMPTS,
    SQL_HISTORY,
    SQL_SNIPPETS,
    ASK_HISTORY,
    RECENT,
    SESSION,
    SEARCH_HISTORY,
    INSTANCE,
    LIBRARY_CACHE,
    REFERENCE,
    OCR,
    NOTIFY_ICON,
    THEMES,
];

/// Files with a time in their name: (prefix, suffix, folder they belong in).
const STAMPED: &[(&str, &str, &str)] = &[
    ("octa-debug-", ".txt", "logs"),
    (SETTINGS_BACKUP, "", "backups"),
    ("settings.toml.overwritten-by-", "", "backups"),
];

const SETTINGS_BACKUP: &str = "settings.toml.bak-";
/// Copies of one unreadable file that stay.
pub const BACKUPS_KEPT: usize = 5;

const fn item(now: &'static str, was: &'static str) -> Item {
    Item { now, was }
}

impl Item {
    /// Where it is, `None` without a config folder.
    pub fn path(self) -> Option<PathBuf> {
        root().map(|root| self.path_in(&root))
    }

    /// Its place under `root`, or the old one while only that exists: what
    /// could not be moved is read and written where it is, never half here
    /// and half there.
    pub fn path_in(self, root: &Path) -> PathBuf {
        let (now, was) = (root.join(self.now), root.join(self.was));
        if !now.exists() && was.exists() {
            was
        } else {
            now
        }
    }
}

/// Where a unit test finds the config folder: below the test program's own
/// file, so nothing is read there, writing fails, and no test sees what another
/// wrote. `None` outside unit tests. They open files, run queries and load the
/// settings, and wrote the developer's recent files and history.
///
/// Known by the name cargo gives them, `octa-` and 16 hex digits: the app's
/// tests link this library as everybody else does, so `cfg(test)` is false for
/// them here, and a switch they set came too late for half of them.
pub(crate) fn unit_test_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        is_unit_test(exe.file_stem()?.to_str()?).then(|| exe.join("config"))
    })
    .clone()
}

fn is_unit_test(program: &str) -> bool {
    program
        .strip_prefix("octa-")
        .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The config folder itself.
pub fn root() -> Option<PathBuf> {
    AppSettings::config_dir()
}

fn under(name: &str) -> Option<PathBuf> {
    root().map(|root| root.join(name))
}

pub fn settings_file() -> Option<PathBuf> {
    under("settings.toml")
}

pub fn models_file() -> Option<PathBuf> {
    under("models.toml")
}

/// Recipes, unless Settings names another folder.
pub fn recipes_dir() -> Option<PathBuf> {
    under("recipes")
}

/// Earlier versions, unless Settings names another folder.
pub fn versions_dir() -> Option<PathBuf> {
    under("versions")
}

pub fn logs_dir() -> Option<PathBuf> {
    under("logs")
}

/// What [`migrate_in`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// (old place, new place).
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// What stays where it was, and why.
    pub left: Vec<(PathBuf, String)>,
}

impl MigrationReport {
    /// Tell the log. Apart from [`migrate`], which runs before there is one.
    pub fn log(&self) {
        for (old, new) in &self.moved {
            tracing::info!("moved {} to {}", old.display(), new.display());
        }
        for (old, why) in &self.left {
            tracing::debug!("left {} where it is: {why}", old.display());
        }
    }
}

/// [`migrate_in`] for the config folder in use. Call once, before anything
/// reads the folder.
pub fn migrate() -> MigrationReport {
    root().map(|root| migrate_in(&root)).unwrap_or_default()
}

/// Move every item still in its old place. Safe to repeat, and safe when two
/// Octas start together: the second finds nothing left to move.
pub fn migrate_in(root: &Path) -> MigrationReport {
    let mut report = MigrationReport::default();
    let chosen_cache = chosen_library_cache(root);
    for item in ITEMS {
        let old = root.join(item.was);
        // Settings names this very folder, so it stays what the user chose.
        if chosen_cache.as_deref() == Some(old.as_path()) {
            continue;
        }
        shift(&old, &root.join(item.now), &mut report);
    }
    let log = root.join("octa.log");
    let mut new = root.join("logs/octa.log");
    if new.exists() {
        new = root.join("logs/octa.old.log");
    }
    shift(&log, &new, &mut report);

    let names = std::fs::read_dir(root).into_iter().flatten().flatten();
    for entry in names {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let place = STAMPED
            .iter()
            .find(|(start, end, _)| name.starts_with(start) && name.ends_with(end));
        if let Some((_, _, folder)) = place {
            shift(&entry.path(), &root.join(folder).join(name), &mut report);
        }
    }
    report
}

/// The library cache folder `settings.toml` names, if any.
fn chosen_library_cache(root: &Path) -> Option<PathBuf> {
    let text = crate::data::encoding::read_to_string_detected(&root.join("settings.toml")).ok()?;
    let table: toml::Table = toml::from_str(&text).ok()?;
    Some(table.get("library_cache_dir")?.as_str()?.into())
}

/// Move `old` to `new`. A folder that is there already takes in what it lacks
/// (an older Octa may have made the old one again); a file that is there
/// already is never overwritten.
fn shift(old: &Path, new: &Path, report: &mut MigrationReport) {
    let Ok(meta) = std::fs::symlink_metadata(old) else {
        return;
    };
    // A relative link would point nowhere from its new place.
    if meta.is_symlink() {
        report.left.push((old.into(), "it is a link".into()));
        return;
    }
    if new.exists() {
        if meta.is_dir() && new.is_dir() {
            for entry in std::fs::read_dir(old).into_iter().flatten().flatten() {
                shift(&entry.path(), &new.join(entry.file_name()), report);
            }
            // Goes only when empty.
            let _ = std::fs::remove_dir(old);
        } else {
            let why = format!("{} is there already", new.display());
            report.left.push((old.into(), why));
        }
        return;
    }
    let made = new.parent().map_or(Ok(()), std::fs::create_dir_all);
    match made.and_then(|()| std::fs::rename(old, new)) {
        Ok(()) => report.moved.push((old.into(), new.into())),
        // Another Octa starting at the same moment moved it.
        Err(_) if !old.exists() => {}
        Err(e) => report.left.push((old.into(), e.to_string())),
    }
}

/// What `parse` makes of `path`, one of Octa's own files. `None` when there is
/// no such file, or none that can be read: then a copy of it goes to
/// `backups/`, because the next save writes over it.
///
/// The text is read in the charset it is in: one byte from an editor that
/// saved Latin-1 once cost the whole file.
pub fn read_own<T>(path: &Path, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    read_own_in(&root()?, path, parse)
}

fn read_own_in<T>(root: &Path, path: &Path, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    if !path.exists() {
        return None;
    }
    let text = crate::data::encoding::read_to_string_detected(path).ok();
    let read = text.and_then(|t| parse(&t));
    if read.is_none() {
        let kept = match back_up(root, path, unix_now()) {
            Ok(copy) => format!("a copy is in {}", copy.display()),
            Err(e) => format!("no copy could be made ({e})"),
        };
        eprintln!("octa: cannot read {}; {kept}", path.display());
    }
    read
}

/// Seconds since 1970, for the name of a copy.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Keep a copy of an unreadable `file` in `backups/`, and the newest
/// [`BACKUPS_KEPT`] of its copies. Returns the copy, which is the last one when
/// nothing changed since: a file that stays unreadable is read at every start,
/// and would push the older copies out.
pub fn back_up(root: &Path, file: &Path, unix: u64) -> std::io::Result<PathBuf> {
    let now = std::fs::read(file)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let prefix = format!("{name}.bak-");
    let dir = root.join("backups");
    std::fs::create_dir_all(&dir)?;
    let mut kept: Vec<(u64, PathBuf)> = std::fs::read_dir(&dir)?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let at = name.to_str()?.strip_prefix(&prefix)?.parse().ok()?;
            Some((at, e.path()))
        })
        .collect();
    kept.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    if let Some((_, last)) = kept.first()
        && std::fs::read(last).is_ok_and(|text| text == now)
    {
        return Ok(last.clone());
    }
    let copy = dir.join(format!("{prefix}{unix}"));
    std::fs::copy(file, &copy)?;
    // It can hold passwords, as the file it copies can.
    crate::ui::settings::restrict_file_to_owner(&copy);
    for (_, old) in kept.into_iter().skip(BACKUPS_KEPT - 1) {
        let _ = std::fs::remove_file(old);
    }
    Ok(copy)
}

#[cfg(test)]
#[path = "config_paths_tests.rs"]
mod tests;
