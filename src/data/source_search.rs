//! Search across sources: the multi-search over chosen databases, cloud
//! folders and folders on this computer.
//!
//! On an engine that searches on its server, the database tab's own search
//! filter finds the rows (the first [`MAX_HITS_PER_SOURCE`] of each table)
//! and Octa marks the cells in them. On the other engines, and in files,
//! Octa reads up to the Settings row limit and searches here. Hits stream
//! out through `on_hits`. At [`MAX_HITS_TOTAL`] the run stops, and every
//! place not reached is skipped with that reason.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use crate::data::multi_search::{HitOrigin, MultiSearchHit, search_table};
use crate::data::search::RowMatcher;
use crate::data::sources::{
    DbPick, FileRef, Find, FolderPick, Outcome, PlannedDb, PlannedSchema, Reach, RunPlan, Watch,
    Work, each_file, each_schema, plan_places, summary_lines,
};
use crate::data::{CellValue, ColumnInfo, DataTable, SearchMode};
use crate::db::DbConnector;
use crate::i18n::t;
use crate::ui::status_bar::format_number;

pub const SNIPPET_CHARS: usize = 80;
/// Hits listed per table or file.
pub const MAX_HITS_PER_SOURCE: usize = 1_000;
/// Hits in one search.
pub const MAX_HITS_TOTAL: usize = 10_000;

/// Plan a search. A regular expression cannot run on a database server, so
/// one is refused when databases are picked; a pattern that does not compile
/// is refused before anything is listed. Engines that cannot search on
/// their server read up to the Settings row limit.
pub fn plan(
    find: &Find,
    dbs: &[DbPick],
    folders: &[FolderPick],
    reach: &Reach,
    cancel: &AtomicBool,
) -> anyhow::Result<RunPlan> {
    if find.mode == SearchMode::Regex && !dbs.is_empty() {
        anyhow::bail!(t("source_search.regex_refused"));
    }
    if matches!(RowMatcher::new(&find.text, find.mode), RowMatcher::Invalid) {
        anyhow::bail!(t("gui.ms_bad_pattern"));
    }
    let n = crate::formats::initial_load_rows();
    plan_places(
        Work::Search,
        (n != usize::MAX).then_some(n),
        dbs,
        folders,
        reach,
        cancel,
    )
}

/// What the search looks for, then [`summary_lines`].
pub fn summary(plan: &RunPlan, find: &Find) -> Vec<String> {
    let mut lines = vec![
        t("source_search.query")
            .replace("{query}", &find.text)
            .replace("{mode}", &find.mode.label_t()),
    ];
    lines.extend(summary_lines(plan));
    lines
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchDone {
    pub hits: usize,
    /// The search stopped at [`MAX_HITS_TOTAL`].
    pub capped: bool,
    pub outcomes: Vec<Outcome>,
}

impl SearchDone {
    /// Every place not searched in full, then the cap note.
    pub fn problems(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.outcomes.iter().filter_map(Outcome::line).collect();
        if self.capped {
            lines.push(t("source_search.capped").replace("{hits}", &format_number(MAX_HITS_TOTAL)));
        }
        lines
    }
}

/// Hand one table's hits on, cut to the per-source cap and the room left
/// under the total; the note says when the table had more.
fn deliver(
    mut hits: Vec<MultiSearchHit>,
    label: &str,
    found: &Cell<usize>,
    on_hits: &mut dyn FnMut(Vec<MultiSearchHit>),
) -> Option<String> {
    let mut note = None;
    if hits.len() > MAX_HITS_PER_SOURCE {
        hits.truncate(MAX_HITS_PER_SOURCE);
        note = Some(
            t("source_search.source_cap")
                .replace("{hits}", &format_number(MAX_HITS_PER_SOURCE))
                .replace("{table}", label),
        );
    }
    hits.truncate(MAX_HITS_TOTAL.saturating_sub(found.get()));
    found.set(found.get() + hits.len());
    if !hits.is_empty() {
        on_hits(hits);
    }
    note
}

/// "Only the first N (of M) rows of X were searched."
fn part_note(rows: usize, total: Option<usize>, label: &str) -> String {
    match total {
        Some(total) => {
            t("source_search.searched_part_of").replace("{total}", &format_number(total))
        }
        None => t("source_search.searched_part"),
    }
    .replace("{rows}", &format_number(rows))
    .replace("{table}", label)
}

pub fn run(
    plan: &RunPlan,
    find: &Find,
    reach: &Reach,
    watch: &Watch,
    on_hits: &mut dyn FnMut(Vec<MultiSearchHit>),
) -> SearchDone {
    let matcher = RowMatcher::new(&find.text, find.mode);
    let all = plan.place_count();
    let schemas = plan.schema_count();
    let rows = plan.rows.unwrap_or(usize::MAX);
    let found = Cell::new(0usize);
    let stop = || {
        (watch.stop)().or_else(|| {
            (found.get() >= MAX_HITS_TOTAL).then(|| {
                t("source_search.cap_skipped").replace("{hits}", &format_number(MAX_HITS_TOTAL))
            })
        })
    };
    let mut outcomes = each_schema(
        plan,
        reach.connect,
        &|done, _, at| (watch.progress)(done, all, at),
        &stop,
        watch.slot,
        &mut |c: &mut dyn DbConnector, db: &PlannedDb, s: &PlannedSchema| {
            let engine = db.conn.engine;
            let catalog = s.catalog.as_deref();
            let on_server = engine.pushes_down() && find.mode != SearchMode::Regex;
            let mut columns: HashMap<String, Vec<String>> = HashMap::new();
            if on_server {
                for col in crate::db::relationships::scan_described(
                    c,
                    catalog,
                    std::slice::from_ref(&s.schema),
                    None,
                )? {
                    columns.entry(col.table).or_default().push(col.column);
                }
            }
            let totals: HashMap<String, u64> = if on_server {
                HashMap::new()
            } else {
                c.table_facts(catalog, &s.schema)
                    .map(|f| {
                        f.tables
                            .into_iter()
                            .filter_map(|t| t.rows.map(|r| (t.table, r)))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let mut notes = Vec::new();
            for table in &s.listed {
                if let Some(r) = stop() {
                    notes.push(r);
                    break;
                }
                let label = format!("{} {}.{table}", db.conn.name, s.location());
                let server_sql = columns.get(table).and_then(|cols| {
                    crate::db::search::search_sql(
                        engine,
                        catalog,
                        &s.schema,
                        table,
                        cols,
                        find,
                        // One more than is listed, so `deliver` can tell.
                        MAX_HITS_PER_SOURCE + 1,
                    )
                });
                let local = server_sql.is_none();
                let sql = server_sql.unwrap_or_else(|| {
                    crate::db::select_sample_sql(engine, catalog, &s.schema, table, rows)
                });
                let read = match c.query(&sql) {
                    Ok(t) => t,
                    Err(e) if stop().is_some() => return Err(e),
                    Err(e) => {
                        notes.push(
                            t("run.failed")
                                .replace("{place}", &label)
                                .replace("{error}", &format!("{e:#}")),
                        );
                        continue;
                    }
                };
                let origin = HitOrigin::Db {
                    conn_id: db.conn.id.clone(),
                    catalog: s.catalog.clone(),
                    schema: s.schema.clone(),
                    table: table.clone(),
                };
                let mut hits = search_table(&read, &matcher, &label, None, None, SNIPPET_CHARS);
                hits.iter_mut()
                    .for_each(|h| h.origin = Some(origin.clone()));
                notes.extend(deliver(hits, &label, &found, on_hits));
                if local && read.row_count() >= rows {
                    let total = totals.get(table).map(|n| *n as usize);
                    notes.push(part_note(rows, total, &label));
                }
            }
            Ok((!notes.is_empty()).then(|| notes.join(" ")))
        },
    );
    outcomes.extend(each_file(
        plan,
        reach,
        &|done, _, at| (watch.progress)(schemas + done, all, at),
        &stop,
        &mut |f: &FileRef, tables: Vec<(Option<String>, DataTable)>| {
            let mut notes = Vec::new();
            for (name, read) in tables {
                if let Some(r) = stop() {
                    notes.push(r);
                    break;
                }
                let label = match &name {
                    Some(n) => format!("{} {n}", f.label()),
                    None => f.label(),
                };
                let origin = match (f.cloud_key(), &name) {
                    (Some((conn_id, key)), table) => Some(HitOrigin::Cloud {
                        conn_id,
                        key,
                        table: table.clone(),
                    }),
                    (None, Some(n)) => Some(HitOrigin::FileTable(n.clone())),
                    (None, None) => None,
                };
                let mut hits =
                    search_table(&read, &matcher, &label, f.local_path(), None, SNIPPET_CHARS);
                hits.iter_mut().for_each(|h| h.origin = origin.clone());
                notes.extend(deliver(hits, &label, &found, on_hits));
                if read.is_partial() {
                    notes.push(part_note(read.row_count(), read.total_rows, &label));
                }
            }
            Ok((!notes.is_empty()).then(|| notes.join(" ")))
        },
    ));
    SearchDone {
        hits: found.get(),
        capped: found.get() >= MAX_HITS_TOTAL,
        outcomes,
    }
}

/// The hits as a table for the command line and MCP: where, which row
/// (counted from 1), which column, and the text around the match.
pub fn hits_table(hits: &[MultiSearchHit]) -> DataTable {
    let column = |name: &str, data_type: &str| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    };
    DataTable {
        columns: vec![
            column("source", "Utf8"),
            column("row", "Int64"),
            column("column", "Utf8"),
            column("value", "Utf8"),
        ],
        rows: hits
            .iter()
            .map(|h| {
                vec![
                    CellValue::String(h.source_label.clone()),
                    CellValue::Int(h.row as i64 + 1),
                    CellValue::String(h.column_name.clone()),
                    CellValue::String(h.snippet.clone()),
                ]
            })
            .collect(),
        ..DataTable::empty()
    }
}

#[cfg(test)]
#[path = "source_search_tests.rs"]
mod tests;
