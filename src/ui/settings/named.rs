//! Finding a saved connection or endpoint by what a user or the assistant
//! calls it. An id matches first; a name matches ignoring ASCII case, and a
//! name two entries share is refused rather than resolved to the first one,
//! because the user can reorder the lists and the order must never decide
//! which connection's permissions apply.

/// A saved entry with an id and a name.
pub trait SavedEntry {
    fn entry_id(&self) -> &str;
    fn entry_name(&self) -> &str;
}

impl SavedEntry for crate::db::DbConnection {
    fn entry_id(&self) -> &str {
        &self.id
    }
    fn entry_name(&self) -> &str {
        &self.name
    }
}

impl SavedEntry for crate::cloud::CloudConnection {
    fn entry_id(&self) -> &str {
        &self.id
    }
    fn entry_name(&self) -> &str {
        &self.name
    }
}

impl SavedEntry for crate::api::ApiConnection {
    fn entry_id(&self) -> &str {
        &self.id
    }
    fn entry_name(&self) -> &str {
        &self.name
    }
}

/// What a lookup by id or name found.
pub enum Named<'a, T> {
    Found(&'a T),
    Missing,
    /// Two or more entries carry the name (an older settings file).
    Ambiguous(Vec<&'a T>),
}

/// The entry `key` names: the one with that id, else the one with that name
/// (ignoring ASCII case and surrounding spaces).
pub fn find_named<'a, T: SavedEntry>(items: &'a [T], key: &str) -> Named<'a, T> {
    let key = key.trim();
    if let Some(found) = items.iter().find(|e| e.entry_id() == key) {
        return Named::Found(found);
    }
    let mut found: Vec<&T> = items
        .iter()
        .filter(|e| e.entry_name().trim().eq_ignore_ascii_case(key))
        .collect();
    match found.len() {
        0 => Named::Missing,
        1 => Named::Found(found.remove(0)),
        _ => Named::Ambiguous(found),
    }
}

/// Whether an entry other than `own_id` already uses `name` (ignoring ASCII
/// case and surrounding spaces). `own_id` is empty for a new entry.
pub fn name_taken<T: SavedEntry>(items: &[T], name: &str, own_id: &str) -> bool {
    let name = name.trim();
    items
        .iter()
        .any(|e| e.entry_id() != own_id && e.entry_name().trim().eq_ignore_ascii_case(name))
}

/// The error for a name several entries share, naming each with its id so
/// the caller can name one by id instead.
pub fn describe_ambiguous<T: SavedEntry>(what: &str, key: &str, found: &[&T]) -> String {
    let each: Vec<String> = found
        .iter()
        .map(|e| format!("'{}' (id {})", e.entry_name(), e.entry_id()))
        .collect();
    format!(
        "{} saved {what}s are named '{key}': {}. Name one by its id, or rename one in Settings",
        found.len(),
        each.join(", ")
    )
}

#[cfg(test)]
#[path = "named_tests.rs"]
mod tests;
