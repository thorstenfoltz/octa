//! Small JSON lists kept in the config folder: search history, SQL snippets,
//! chat prompts. A missing file reads as empty, and so does an unreadable one,
//! after a copy of it went to `backups/`; a
//! save is best-effort (errors ignored, like settings saves) and atomic, so a
//! crash mid-write leaves the previous file rather than a truncated one. Under
//! `cargo test` a save does nothing, so no test writes the real config folder.

use serde::Serialize;
use serde::de::DeserializeOwned;

use octa::config_paths::Item;

/// Read `file`, or the default when there is nothing usable.
pub(crate) fn load<T: DeserializeOwned + Default>(file: Item) -> T {
    file.path()
        .and_then(|path| {
            octa::config_paths::read_own(&path, |text| serde_json::from_str(text).ok())
        })
        .unwrap_or_default()
}

/// Write `value` as pretty JSON to `file`.
pub(crate) fn save<T: Serialize + ?Sized>(file: Item, value: &T) {
    // Unit tests build a real `OctaApp` and drive paths that save; none of
    // them may touch the developer's config folder.
    if cfg!(test) {
        return;
    }
    let Some(path) = file.path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(value) {
        let _ = octa::formats::write_atomically(&path, |tmp| {
            std::fs::write(tmp, text)?;
            Ok(())
        });
    }
}
