//! The personal data map: the first rows of every chosen table and file,
//! and the columns in them that look like personal data. Databases are read
//! through `select_sample_sql`, files through a per-thread row cap; both
//! answers go through [`scan_pii`]. Two tables come out: Findings (a row per
//! such column) and Checked (every table and file, read or not).

use std::sync::atomic::AtomicBool;

use crate::data::pii::{ColumnPii, scan_pii};
use crate::data::sources::{
    DbPick, FileRef, FolderPick, Outcome, PlannedDb, PlannedSchema, Reach, RunPlan, Status, Watch,
    Work, each_file, each_schema, plan_places,
};
use crate::data::{CellValue, DataTable};
use crate::db::DbConnector;
use crate::db::overview::{table_of, text_cell};
use crate::i18n::t;

pub const FINDING_COLUMNS: [(&str, &str); 9] = [
    ("source", "Utf8"),
    ("location", "Utf8"),
    ("table", "Utf8"),
    ("column", "Utf8"),
    ("kind", "Utf8"),
    ("matched", "Int64"),
    ("sampled", "Int64"),
    ("confidence", "Float64"),
    ("found_by", "Utf8"),
];

pub const CHECKED_COLUMNS: [(&str, &str); 6] = [
    ("source", "Utf8"),
    ("location", "Utf8"),
    ("table", "Utf8"),
    ("status", "Utf8"),
    ("rows_sampled", "Int64"),
    ("note", "Utf8"),
];

#[derive(Debug, Clone)]
pub struct PiiMap {
    pub findings: DataTable,
    pub checked: DataTable,
    pub outcomes: Vec<Outcome>,
}

impl PiiMap {
    /// Every place not read in full.
    pub fn problems(&self) -> Vec<String> {
        self.outcomes.iter().filter_map(Outcome::line).collect()
    }
}

/// Plan a map that reads `sample` rows of each table and file (`None`:
/// every row).
pub fn plan(
    sample: Option<usize>,
    dbs: &[DbPick],
    folders: &[FolderPick],
    reach: &Reach,
    cancel: &AtomicBool,
) -> anyhow::Result<RunPlan> {
    plan_places(Work::PiiMap, sample, dbs, folders, reach, cancel)
}

fn found_by(p: &ColumnPii) -> &'static str {
    match (p.by_name, p.matched > 0) {
        (true, true) => "name and values",
        (true, false) => "name",
        (false, _) => "values",
    }
}

/// (source, location, table): where a finding or a check row is.
type Place<'a> = (&'a str, &'a str, &'a str);

fn place_cells(p: Place) -> Vec<CellValue> {
    vec![text_cell(p.0), text_cell(p.1), text_cell(p.2)]
}

fn add_findings(out: &mut Vec<Vec<CellValue>>, p: Place, t: &DataTable) {
    for f in scan_pii(t, usize::MAX) {
        let mut row = place_cells(p);
        row.extend([
            text_cell(&t.columns[f.column].name),
            text_cell(f.kind.id()),
            CellValue::Int(f.matched as i64),
            CellValue::Int(f.sampled as i64),
            CellValue::Float((f.confidence * 100.0).round() / 100.0),
            text_cell(found_by(&f)),
        ]);
        out.push(row);
    }
}

fn check_row(p: Place, status: &str, rows: Option<usize>, note: &str) -> Vec<CellValue> {
    let mut row = place_cells(p);
    row.extend([
        text_cell(status),
        rows.map_or(CellValue::Null, |n| CellValue::Int(n as i64)),
        text_cell(note),
    ]);
    row
}

pub fn run(plan: &RunPlan, reach: &Reach, watch: &Watch) -> PiiMap {
    let all = plan.place_count();
    let schemas = plan.schema_count();
    let rows = plan.rows.unwrap_or(usize::MAX);
    let mut findings = Vec::new();
    let mut checked = Vec::new();
    let mut outcomes = each_schema(
        plan,
        reach.connect,
        &|done, _, at| (watch.progress)(done, all, at),
        watch.stop,
        watch.slot,
        &mut |c: &mut dyn DbConnector, db: &PlannedDb, s: &PlannedSchema| {
            let catalog = s.catalog.as_deref();
            let location = s.location();
            let mut notes = Vec::new();
            for table in &s.listed {
                if let Some(r) = (watch.stop)() {
                    anyhow::bail!(r);
                }
                let p = (db.conn.name.as_str(), location.as_str(), table.as_str());
                let sql =
                    crate::db::select_sample_sql(db.conn.engine, catalog, &s.schema, table, rows);
                match c.query(&sql) {
                    Ok(t) => {
                        add_findings(&mut findings, p, &t);
                        checked.push(check_row(p, "checked", Some(t.row_count()), ""));
                    }
                    Err(e) if (watch.stop)().is_some() => return Err(e),
                    Err(e) => {
                        let e = format!("{e:#}");
                        checked.push(check_row(p, "failed", None, &e));
                        notes.push(
                            t("run.failed")
                                .replace("{place}", table)
                                .replace("{error}", &e),
                        );
                    }
                }
            }
            Ok((!notes.is_empty()).then(|| notes.join(" ")))
        },
    );
    outcomes.extend(each_file(
        plan,
        reach,
        &|done, _, at| (watch.progress)(schemas + done, all, at),
        watch.stop,
        &mut |f: &FileRef, tables: Vec<(Option<String>, DataTable)>| {
            for (name, t) in tables {
                let p = (
                    f.folder.pick.label.as_str(),
                    f.entry.rel_path.as_str(),
                    name.as_deref().unwrap_or(""),
                );
                add_findings(&mut findings, p, &t);
                checked.push(check_row(p, "checked", Some(t.row_count()), ""));
            }
            Ok(None)
        },
    ));
    for o in &outcomes {
        let (status, note) = match &o.status {
            Status::Failed(e) => ("failed", e),
            Status::Skipped(r) => ("skipped", r),
            Status::Done | Status::Partly(_) => continue,
        };
        checked.push(check_row(
            (o.connection.as_str(), o.location.as_str(), ""),
            status,
            None,
            note,
        ));
    }
    PiiMap {
        findings: table_of(&FINDING_COLUMNS, findings),
        checked: table_of(&CHECKED_COLUMNS, checked),
        outcomes,
    }
}

#[cfg(test)]
#[path = "pii_map_tests.rs"]
mod tests;
