//! Merge versions: two or more edited copies of one table, merged per row
//! and per cell, optionally against the original they were all edited from.
//!
//! **With an original** Octa knows who changed what, the way git does: a cell
//! only one version changed takes that change, several versions making the
//! same change is fine, and only genuinely different changes ask for a
//! decision. A row deleted by some versions and left alone by the rest is
//! deleted; deleted by some and edited by others, it asks.
//!
//! **Without an original** there is nothing to tell "changed" from
//! "unchanged", so every cell where the versions disagree asks, and a row any
//! version has is kept (an added row and a deleted one look the same).
//!
//! Rows are matched by the key column(s), by name; with no key, row position
//! is the key. A repeated key pairs in input order (the 2nd `id=7` with the
//! 2nd `id=7`). Columns are unioned by name; with an original, a column it
//! had and any version dropped is dropped. Cell equality is
//! `CellValue::to_string()`, like every other compare in the crate.
//!
//! Versions are addressed by index into the `versions` slice. Pure: the GUI
//! dialog, the CLI `--merge` and the MCP `merge_tables` tool share it.

use std::collections::{HashMap, HashSet};

use crate::data::date_infer::{named_alike, on_one_clock};
use crate::data::{CellValue, ColumnInfo, DataTable, all_numbers, compare_text, same_value};

/// Where a merged row stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    /// Every version agrees with the original (or, without one, each other).
    Unchanged,
    /// At least one version changed it, without contradicting another.
    Changed,
    /// New since the original; without an original, missing from some version.
    Added,
    /// Needs a decision.
    Conflict,
}

impl RowStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Changed => "changed",
            Self::Added => "added",
            Self::Conflict => "conflict",
        }
    }
}

/// One value a conflicting cell could take, and which versions hold it.
#[derive(Debug, Clone, PartialEq)]
pub struct CellOption {
    pub value: CellValue,
    pub from: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConflictKind {
    /// Versions changed one cell to different values. `values[v]` is what
    /// version `v` holds (`None`: it lacks the row or the column); `options`
    /// are the distinct values, the choice indexes into them.
    Cell {
        col: usize,
        original: Option<CellValue>,
        values: Vec<Option<CellValue>>,
        options: Vec<CellOption>,
    },
    /// Some versions deleted the row, others edited it. Choice 0 deletes it,
    /// 1 keeps the edited row.
    DeleteVsEdit {
        deleted_by: Vec<usize>,
        edited_by: Vec<usize>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// Row index in [`MergeResult::table`].
    pub row: usize,
    pub kind: ConflictKind,
    pub choice: Option<usize>,
}

impl Conflict {
    /// Settle in favour of version `v`: its value, or its keep/delete. A
    /// version with no value for this cell leaves the conflict open.
    pub fn prefer(&mut self, v: usize) {
        match &self.kind {
            ConflictKind::Cell { options, .. } => {
                if let Some(i) = options.iter().position(|o| o.from.contains(&v)) {
                    self.choice = Some(i);
                }
            }
            ConflictKind::DeleteVsEdit { deleted_by, .. } => {
                self.choice = Some(if deleted_by.contains(&v) { 0 } else { 1 });
            }
        }
    }
}

/// The merge before conflicts are settled. Conflicting cells hold their
/// first option until a choice is made.
#[derive(Debug, Clone)]
pub struct MergeResult {
    pub table: DataTable,
    pub status: Vec<RowStatus>,
    pub conflicts: Vec<Conflict>,
    /// How many versions were merged (the original not counted).
    pub versions: usize,
}

impl MergeResult {
    /// Conflicts that still need a decision. One about a cell of a row that
    /// is being deleted does not: there is no cell left to fill.
    pub fn unresolved(&self) -> usize {
        let deleted: HashSet<usize> = self
            .conflicts
            .iter()
            .filter(|c| matches!(c.kind, ConflictKind::DeleteVsEdit { .. }) && c.choice == Some(0))
            .map(|c| c.row)
            .collect();
        self.conflicts
            .iter()
            .filter(|c| c.choice.is_none() && !deleted.contains(&c.row))
            .count()
    }

    /// Settle every open conflict in favour of version `v`.
    pub fn prefer_all(&mut self, v: usize) {
        for c in self.conflicts.iter_mut().filter(|c| c.choice.is_none()) {
            c.prefer(v);
        }
    }

    /// Apply the choices. Errors while any conflict is still open.
    pub fn finish(&self) -> anyhow::Result<DataTable> {
        Ok(self.finish_with_status()?.0)
    }

    /// [`Self::finish`] plus each surviving row's status.
    pub fn finish_with_status(&self) -> anyhow::Result<(DataTable, Vec<RowStatus>)> {
        let open = self.unresolved();
        if open > 0 {
            anyhow::bail!("{open} conflict(s) still need a decision");
        }
        let mut table = self.table.clone();
        let mut drop = vec![false; table.row_count()];
        for c in &self.conflicts {
            // Open only where the row is deleted, see `unresolved`.
            let Some(choice) = c.choice else { continue };
            match &c.kind {
                ConflictKind::Cell { col, options, .. } => {
                    table.rows[c.row][*col] = options[choice].value.clone();
                }
                ConflictKind::DeleteVsEdit { .. } => drop[c.row] = choice == 0,
            }
        }
        let status = (0..table.row_count())
            .filter(|&i| !drop[i])
            .map(|i| self.status[i])
            .collect();
        let mut i = 0;
        table.rows.retain(|_| {
            i += 1;
            !drop[i - 1]
        });
        Ok((table, status))
    }
}

/// Merge `versions`, against `original` when there is one. Needs two
/// versions, or one plus an original. Errors if a key column is missing.
pub fn merge_versions(
    original: Option<&DataTable>,
    versions: &[&DataTable],
    keys: &[String],
) -> anyhow::Result<MergeResult> {
    if versions.len() + usize::from(original.is_some()) < 2 {
        anyhow::bail!("merging needs at least two versions");
    }
    // Versions on different clocks are compared, and merged, in UTC.
    let all: Vec<&DataTable> = original
        .into_iter()
        .chain(versions.iter().copied())
        .collect();
    let on_one = on_one_clock(&all, &named_alike(&all));
    let mut tables = on_one.iter().map(|t| &**t);
    let original = original.and_then(|_| tables.next());
    let versions: Vec<&DataTable> = tables.collect();
    let versions = versions.as_slice();
    let columns = merged_columns(original, versions);
    // Whether a column holds numbers in every table that has it.
    let tables = || original.into_iter().chain(versions.iter().copied());
    let numbers =
        |name: &str| all_numbers(tables().flat_map(|t| t.columns.iter().find(|c| c.name == name)));
    let keys: Vec<(&String, bool)> = keys.iter().map(|k| (k, numbers(k))).collect();
    let base_rows = original
        .map(|t| keyed_rows(t, &keys, "the original"))
        .transpose()?;
    let ver_rows: Vec<KeyedRows> = versions
        .iter()
        .enumerate()
        .map(|(i, t)| keyed_rows(t, &keys, &format!("version {}", i + 1)))
        .collect::<anyhow::Result<_>>()?;

    // Output order: the original's rows, then new keys in version order.
    let mut order: Vec<&str> = Vec::new();
    let mut seen = HashSet::new();
    for kr in base_rows.iter().chain(ver_rows.iter()) {
        for k in &kr.order {
            if seen.insert(k.as_str()) {
                order.push(k.as_str());
            }
        }
    }

    let mut out = DataTable::empty();
    out.columns = columns.clone();
    // A text file merged from text files stays written the way the first is.
    if let Some(first) = versions.first() {
        out.source_layout = first.source_layout;
        out.source_charset = first.source_charset;
    }
    let mut status = Vec::new();
    let mut conflicts = Vec::new();
    let by_value: Vec<bool> = columns.iter().map(|c| numbers(&c.name)).collect();
    // Where each merged column stands in a table.
    let places = |t: &DataTable| -> Vec<Option<usize>> {
        let at = |name: &str| t.columns.iter().position(|c| c.name == name);
        columns.iter().map(|c| at(&c.name)).collect()
    };
    let base_places = original.map(places);
    let ver_places: Vec<_> = versions.iter().map(|t| places(t)).collect();
    let mut values: Vec<Option<&CellValue>> = vec![None; versions.len()];

    for key in order {
        let b = base_rows.as_ref().and_then(|kr| kr.get(key));
        let present: Vec<(usize, usize)> = ver_rows
            .iter()
            .enumerate()
            .filter_map(|(v, kr)| kr.get(key).map(|r| (v, r)))
            .collect();
        if present.is_empty() {
            continue; // every version deleted it
        }
        let missing: Vec<usize> = (0..versions.len())
            .filter(|v| !present.iter().any(|(p, _)| p == v))
            .collect();
        let row_idx = out.rows.len();

        let mut row = Vec::with_capacity(columns.len());
        let mut changed = false;
        let mut cell_conflicts = Vec::new();
        for col in 0..columns.len() {
            let base_v = b.map(|r| {
                let at = base_places.as_ref().and_then(|p| p[col]);
                original.zip(at).and_then(|(t, c)| t.get(r, c))
            });
            values.fill(None);
            for &(v, r) in &present {
                values[v] = ver_places[v][col].and_then(|c| versions[v].get(r, c));
            }
            match decide(base_v, &values, by_value[col]) {
                Decision::Keep(v) => row.push(v),
                Decision::Take(v) => {
                    changed = true;
                    row.push(v);
                }
                Decision::Ask(options) => {
                    row.push(options[0].value.clone());
                    cell_conflicts.push(Conflict {
                        row: row_idx,
                        kind: ConflictKind::Cell {
                            col,
                            original: base_v.flatten().cloned(),
                            values: values.iter().map(|v| v.cloned()).collect(),
                            options,
                        },
                        choice: None,
                    });
                }
            }
        }
        let edited = changed || !cell_conflicts.is_empty();

        // Deleted by some versions: stands if nobody edited, asks otherwise.
        if b.is_some() && !missing.is_empty() {
            if !edited {
                continue;
            }
            let edited_by: Vec<usize> = present.iter().map(|(v, _)| *v).collect();
            conflicts.push(Conflict {
                row: row_idx,
                kind: ConflictKind::DeleteVsEdit {
                    deleted_by: missing.clone(),
                    edited_by,
                },
                choice: None,
            });
        }
        let has_conflict = !cell_conflicts.is_empty() || (b.is_some() && !missing.is_empty());
        conflicts.extend(cell_conflicts);
        out.rows.push(row);
        status.push(if has_conflict {
            RowStatus::Conflict
        } else if (original.is_some() && b.is_none()) || (original.is_none() && !missing.is_empty())
        {
            RowStatus::Added
        } else if edited {
            RowStatus::Changed
        } else {
            RowStatus::Unchanged
        });
    }

    Ok(MergeResult {
        table: out,
        status,
        conflicts,
        versions: versions.len(),
    })
}

enum Decision {
    /// Nobody changed it.
    Keep(CellValue),
    /// One change (possibly made by several versions alike).
    Take(CellValue),
    Ask(Vec<CellOption>),
}

/// One cell. `base`: `None` when the merge has no original row for it,
/// `Some(None)` when the original row lacks the column. `values[v]`: `None`
/// when version `v` has no say (no row, or no such column). `numbers`: the
/// column holds numbers everywhere, so `10` turned into `10.0` is no change.
fn decide(
    base: Option<Option<&CellValue>>,
    values: &[Option<&CellValue>],
    numbers: bool,
) -> Decision {
    let same = |a: &CellValue, b: &CellValue| same_value(a, b, numbers);
    // Nearly every cell: the versions agree.
    let mut said = values.iter().flatten();
    if let Some(&first) = said.next()
        && said.all(|v| same(first, v))
    {
        return match base {
            Some(Some(was)) if same(was, first) => Decision::Keep(was.clone()),
            Some(_) => Decision::Take(first.clone()),
            None => Decision::Keep(first.clone()),
        };
    }
    // Distinct values among the versions that have one, first-seen order.
    let mut options: Vec<CellOption> = Vec::new();
    for (v, val) in values.iter().enumerate() {
        let Some(val) = val else { continue };
        match options.iter_mut().find(|o| same(&o.value, val)) {
            Some(o) => o.from.push(v),
            None => options.push(CellOption {
                value: (*val).clone(),
                from: vec![v],
            }),
        }
    }
    match base {
        Some(bv) => {
            let kept = |o: &CellOption| bv.is_some_and(|b| same(b, &o.value));
            let mut changes = (0..options.len()).filter(|&i| !kept(&options[i]));
            match (changes.next(), changes.next()) {
                (None, _) => Decision::Keep(bv.cloned().unwrap_or(CellValue::Null)),
                (Some(i), None) => Decision::Take(options.swap_remove(i).value),
                _ => Decision::Ask(options),
            }
        }
        None => match options.len() {
            0 => Decision::Keep(CellValue::Null),
            1 => Decision::Keep(options.remove(0).value),
            _ => Decision::Ask(options),
        },
    }
}

/// Union of the column lists by name, original first. With an original, a
/// column it had and any version dropped is left out (deletion wins). Each
/// column takes the type that holds what every table wrote in it, as Union
/// tables types its columns: a version's 2.5 in a column the original kept
/// whole was merged into `Int64`, and a typed save left it empty.
fn merged_columns(original: Option<&DataTable>, versions: &[&DataTable]) -> Vec<ColumnInfo> {
    let has = |t: &DataTable, name: &str| t.columns.iter().any(|c| c.name == name);
    let mut out: Vec<ColumnInfo> = Vec::new();
    for t in original.into_iter().chain(versions.iter().copied()) {
        for c in &t.columns {
            let dropped = original.is_some_and(|o| has(o, &c.name))
                && !versions.iter().all(|v| has(v, &c.name));
            match out.iter_mut().find(|o| o.name == c.name) {
                Some(o) => o.data_type = crate::data::union::widen(&o.data_type, &c.data_type),
                None if !dropped => out.push(c.clone()),
                None => {}
            }
        }
    }
    out
}

/// The column most likely to identify a row: the best
/// [`join_keys::suggest_keys`](crate::data::join_keys::suggest_keys) pairing
/// of a column with itself across the first two tables, present in all.
pub fn suggest_key(tables: &[&DataTable]) -> Option<String> {
    use crate::data::join_keys::{DEFAULT_SAMPLE_ROWS, suggest_keys};
    let (a, b) = (tables.first()?, tables.get(1)?);
    suggest_keys(&[a, b], DEFAULT_SAMPLE_ROWS)
        .into_iter()
        .filter(|k| k.left.0 == 0 && k.right.0 == 1)
        .map(|k| (&a.columns[k.left.1].name, &b.columns[k.right.1].name))
        .find(|(x, y)| {
            x == y
                && tables
                    .iter()
                    .all(|t| t.columns.iter().any(|c| &c.name == *x))
        })
        .map(|(x, _)| x.clone())
}

/// The open decisions as a table for the headless surfaces: `row` (1-based),
/// `column`, `original`, then one column per version with what it holds
/// (`(deleted)` for a row it removed).
pub fn conflict_table(result: &MergeResult) -> DataTable {
    let s = |v: String| CellValue::String(v);
    let shown = |v: &Option<CellValue>| v.as_ref().map(|v| v.to_string()).unwrap_or_default();
    let mut out = DataTable::empty();
    let mut names = vec!["row".to_string(), "column".into(), "original".into()];
    names.extend((1..=result.versions).map(|i| format!("version_{i}")));
    out.columns = names
        .into_iter()
        .map(|name| ColumnInfo {
            name,
            data_type: "Utf8".to_string(),
        })
        .collect();
    for c in result.conflicts.iter().filter(|c| c.choice.is_none()) {
        let mut row = vec![s((c.row + 1).to_string())];
        match &c.kind {
            ConflictKind::Cell {
                col,
                original,
                values,
                ..
            } => {
                row.push(s(result.table.columns[*col].name.clone()));
                row.push(s(shown(original)));
                row.extend(values.iter().map(|v| s(shown(v))));
            }
            ConflictKind::DeleteVsEdit {
                deleted_by,
                edited_by,
            } => {
                row.push(s(String::new()));
                row.push(s(String::new()));
                row.extend((0..result.versions).map(|v| {
                    s(if deleted_by.contains(&v) {
                        "(deleted)".into()
                    } else if edited_by.contains(&v) {
                        "(edited)".into()
                    } else {
                        String::new()
                    })
                }));
            }
        }
        out.rows.push(row);
    }
    out
}

/// A table's rows by key, remembering first-seen order.
struct KeyedRows {
    order: Vec<String>,
    index: HashMap<String, usize>,
}

impl KeyedRows {
    fn get(&self, key: &str) -> Option<usize> {
        self.index.get(key).copied()
    }
}

/// `keys`: each key column, and whether it holds numbers in every table.
fn keyed_rows(
    table: &DataTable,
    keys: &[(&String, bool)],
    label: &str,
) -> anyhow::Result<KeyedRows> {
    let key_cols: Vec<(usize, bool)> = keys
        .iter()
        .map(|&(name, numbers)| {
            table
                .columns
                .iter()
                .position(|c| &c.name == name)
                .map(|c| (c, numbers))
                .ok_or_else(|| anyhow::anyhow!("key column `{name}` not found in {label}"))
        })
        .collect::<anyhow::Result<_>>()?;
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut order = Vec::with_capacity(table.row_count());
    let mut index = HashMap::with_capacity(table.row_count());
    for r in 0..table.row_count() {
        let mut key = if key_cols.is_empty() {
            r.to_string()
        } else {
            let mut k = String::new();
            for &(c, numbers) in &key_cols {
                let cell = table.get(r, c).map(|v| compare_text(v, numbers));
                k.push_str(&cell.unwrap_or_default());
                k.push('\x1F');
            }
            k
        };
        let nth = seen.entry(key.clone()).or_insert(0);
        key.push_str(&format!("\x1E{nth}"));
        *nth += 1;
        index.insert(key.clone(), r);
        order.push(key);
    }
    Ok(KeyedRows { order, index })
}

#[cfg(test)]
#[path = "merge_versions_tests.rs"]
mod tests;
