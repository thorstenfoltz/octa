//! Data-quality report card: a per-column scorecard that folds together the
//! existing analysis engines (null rate, distinct ratio, outliers, PII, type
//! consistency) into one table plus an overall score.
//!
//! Pure and testable: [`build_quality_report`] takes a `DataTable` and returns a
//! new `DataTable` (one row per source column, snake_case machine headers) plus
//! an `overall_score`. The GUI wraps this in a detached tab with per-column
//! header tooltips, mirroring the Summary tab.

use crate::data::outliers::{OutlierMethod, detect_outliers};
use crate::data::pii::scan_pii;
use crate::data::summary::infer_column_type;
use crate::data::{CellValue, ColumnInfo, DataTable, on_every_core};
use std::collections::HashSet;

const MAX_EXACT_INT_F64: f64 = 9_007_199_254_740_992.0; // 2^53
const PII_SAMPLE_ROWS: usize = 200;

/// The result of building a quality report: the report table plus the overall
/// score (mean of the per-column scores, 0-100).
pub struct QualityReport {
    pub table: DataTable,
    pub overall_score: f64,
    /// Findings that do not fit the main table's one-row-per-column shape.
    ///
    /// A per-column finding is an extra column on `table`; anything else - a
    /// pattern across several columns, a list of gaps in a series - has its own
    /// rows and its own headings, so it gets its own table. The GUI opens one
    /// tab per non-empty section beside the main one.
    pub sections: Vec<QualitySection>,
}

/// One non-per-column finding: a heading and the rows that make it.
#[derive(Debug, Clone)]
pub struct QualitySection {
    /// i18n key for the heading, e.g. `quality.section_missingness`.
    pub title_key: String,
    /// i18n key for the one-sentence answer to "what am I looking at?", shown
    /// under the heading. A section tab is opened without being asked for, so
    /// it has to introduce itself.
    pub intro_key: String,
    /// i18n key per column of `table`, in column order, for the header
    /// tooltips. Same mechanism the main report uses.
    pub hint_keys: Vec<String>,
    pub table: DataTable,
}

/// Machine-friendly snake_case column ids for the report, in output order.
/// Kept in sync with [`quality_column_hint_keys`] (same order).
pub fn quality_column_ids() -> &'static [&'static str] {
    &[
        "column_name",
        "data_type",
        "null_percentage",
        "distinct_ratio",
        "outlier_count",
        "pii_flag",
        "pii_kind",
        "type_consistency",
        "benford_verdict",
        "calendar_verdict",
        "number_verdict",
        "shape_verdict",
        "score",
    ]
}

/// i18n hint keys (under `[quality]`) for each report column, in the same order
/// as [`quality_column_ids`]. The GUI sets these as header tooltips.
pub fn quality_column_hint_keys() -> &'static [&'static str] {
    &[
        "quality.hint_column_name",
        "quality.hint_data_type",
        "quality.hint_null_percentage",
        "quality.hint_distinct_ratio",
        "quality.hint_outlier_count",
        "quality.hint_pii_flag",
        "quality.hint_pii_kind",
        "quality.hint_type_consistency",
        "quality.hint_benford_verdict",
        "quality.hint_calendar_verdict",
        "quality.hint_number_verdict",
        "quality.hint_shape_verdict",
        "quality.hint_score",
    ]
}

/// i18n hint keys for the *values* a report column can hold, in the same order
/// as [`quality_column_ids`]. The GUI hangs these on the cells as hover text.
///
/// Only the two verdict columns have any: their cells are a closed set of
/// labels standing for a judgement, and a label short enough for a cell cannot
/// also say what it means or what to do about it. Every other column holds a
/// name, a count or a percentage, which explains itself.
pub fn quality_column_value_hint_keys() -> &'static [&'static [(&'static str, &'static str)]] {
    &[
        &[], // column_name
        &[], // data_type
        &[], // null_percentage
        &[], // distinct_ratio
        &[], // outlier_count
        &[], // pii_flag
        &[], // pii_kind
        &[], // type_consistency
        crate::data::benford::VALUE_HINTS,
        crate::data::calendar_coverage::VALUE_HINTS,
        crate::data::number_gaps::VALUE_HINTS,
        crate::data::shapes::VALUE_HINTS,
        &[], // score
    ]
}

pub(crate) fn is_numeric_type(data_type: &str) -> bool {
    let t = data_type.to_ascii_lowercase();
    t.contains("int") || t.contains("float") || t.contains("double") || t.contains("decimal")
}

fn is_date_type(data_type: &str) -> bool {
    let t = data_type.to_ascii_lowercase();
    t.contains("date") || t.contains("timestamp") || t.contains("time")
}

fn is_bool_type(data_type: &str) -> bool {
    data_type.to_ascii_lowercase().contains("bool")
}

/// Whether a single cell is consistent with the declared column type family.
/// Nulls are handled by the caller (excluded from the denominator).
fn cell_matches_type(cell: &CellValue, data_type: &str) -> bool {
    // Before the name tests: `Time64` would read as a date type.
    if let Some(kind) = crate::data::times::TimeKind::of_type(data_type) {
        return match cell {
            CellValue::Time(_) => kind == crate::data::times::TimeKind::Time,
            CellValue::Duration(_) => kind == crate::data::times::TimeKind::Duration,
            CellValue::String(s) => kind.parse(s).is_some(),
            _ => false,
        };
    }
    if is_numeric_type(data_type) {
        match cell {
            CellValue::Int(_) | CellValue::Float(_) => true,
            CellValue::String(s) => s
                .trim()
                .parse::<f64>()
                .map(|f| f.is_finite())
                .unwrap_or(false),
            _ => false,
        }
    } else if is_bool_type(data_type) {
        match cell {
            CellValue::Bool(_) => true,
            CellValue::String(s) => {
                matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "false")
            }
            _ => false,
        }
    } else if is_date_type(data_type) {
        matches!(cell, CellValue::Date(_) | CellValue::DateTime(_))
    } else {
        // Text / unknown: any value is a valid string.
        true
    }
}

fn is_null(cell: &CellValue) -> bool {
    matches!(cell, CellValue::Null)
}

fn num_cell(x: f64) -> CellValue {
    if !x.is_finite() {
        return CellValue::String(String::new());
    }
    if x.fract() == 0.0 && x.abs() < MAX_EXACT_INT_F64 {
        CellValue::Int(x as i64)
    } else {
        CellValue::Float((x * 1_000_000.0).round() / 1_000_000.0)
    }
}

/// Per-column score (0-100): weighted completeness, uniqueness and type
/// consistency, minus an outlier penalty capped at 10. Shared by the
/// in-memory report and the server counts in [`apply_server_counts`].
pub fn column_score(
    null_frac: f64,
    distinct_ratio: f64,
    type_consistency: f64,
    outlier_count: usize,
    row_count: usize,
) -> f64 {
    const W_NULL: f64 = 0.4;
    const W_DUP: f64 = 0.2;
    const W_TYPE: f64 = 0.4;
    let base =
        100.0 * (W_NULL * (1.0 - null_frac) + W_DUP * distinct_ratio + W_TYPE * type_consistency);
    let outlier_penalty = if row_count == 0 {
        0.0
    } else {
        (100.0 * outlier_count as f64 / row_count as f64).min(10.0)
    };
    (base - outlier_penalty).clamp(0.0, 100.0).round()
}

/// Infer each numeric report column's type from its cells, so numeric
/// columns render through the numeric path (mirrors summary.rs).
fn refine_types(table: &mut DataTable) {
    let ids = quality_column_ids();
    for (ci, id) in ids.iter().enumerate() {
        // column_name / data_type / pii_* stay Utf8.
        if matches!(*id, "column_name" | "data_type" | "pii_flag" | "pii_kind") {
            continue;
        }
        table.columns[ci].data_type = infer_column_type(table.rows.iter().map(|r| &r[ci]));
    }
}

/// What the server counted for one column, for [`apply_server_counts`].
#[derive(Debug, Clone, Copy)]
pub struct ServerCounts {
    pub non_null: i64,
    pub distinct: i64,
    /// `None` when the engine cannot compute quartiles: the loaded-row
    /// figure stays.
    pub outliers: Option<i64>,
}

/// Overwrite a report built from loaded rows with the server's counts over
/// `total` rows: null percentage, distinct ratio, outlier count, and the
/// scores that depend on them. The pattern columns (type consistency, PII,
/// Benford's, calendar, shapes) keep their loaded-row values. A column with
/// no counts (its query failed) keeps every loaded-row value. A column whose
/// outliers stay loaded-row figures is penalised against `loaded_rows`, the
/// rows that figure was counted over, not against `total`.
pub fn apply_server_counts(
    report: &mut QualityReport,
    counts: &[Option<ServerCounts>],
    total: usize,
    loaded_rows: usize,
) {
    let ids = quality_column_ids();
    let col = |id: &str| {
        ids.iter()
            .position(|x| *x == id)
            .expect("known report column")
    };
    let (c_null, c_dist, c_out, c_type, c_score) = (
        col("null_percentage"),
        col("distinct_ratio"),
        col("outlier_count"),
        col("type_consistency"),
        col("score"),
    );
    let as_f64 = |v: &CellValue| match v {
        CellValue::Int(i) => *i as f64,
        CellValue::Float(f) => *f,
        _ => 0.0,
    };
    let mut scores = Vec::with_capacity(report.table.rows.len());
    for (row, counts) in report.table.rows.iter_mut().zip(counts) {
        if let Some(k) = counts {
            let null_frac = if total == 0 {
                0.0
            } else {
                (total as i64 - k.non_null).max(0) as f64 / total as f64
            };
            let distinct_ratio = if k.non_null == 0 {
                0.0
            } else {
                k.distinct as f64 / k.non_null as f64
            };
            row[c_null] = num_cell((null_frac * 100.0).round());
            row[c_dist] = num_cell(distinct_ratio);
            let penalty_rows = match k.outliers {
                Some(o) => {
                    row[c_out] = CellValue::Int(o);
                    total
                }
                None => loaded_rows,
            };
            let outliers = as_f64(&row[c_out]).max(0.0) as usize;
            row[c_score] = num_cell(column_score(
                null_frac,
                distinct_ratio,
                as_f64(&row[c_type]),
                outliers,
                penalty_rows,
            ));
        }
        scores.push(as_f64(&row[c_score]));
    }
    report.overall_score = if scores.is_empty() {
        0.0
    } else {
        scores.iter().sum::<f64>() / scores.len() as f64
    };
    refine_types(&mut report.table);
}

/// Build the quality report for `table`, judging text columns' shapes at
/// `shapes` detail.
pub fn build_quality_report(
    table: &DataTable,
    shapes: crate::data::shapes::ShapeDetail,
) -> anyhow::Result<QualityReport> {
    let ids = quality_column_ids();
    let row_count = table.row_count();
    let col_count = table.col_count();

    // Run PII detection once for all columns.
    let pii = scan_pii(table, PII_SAMPLE_ROWS);

    // Report rows, each a Vec<CellValue> aligned with `ids`, and their scores.
    let every: Vec<usize> = (0..col_count).collect();
    let rows = on_every_core(&every, |&col| {
        let info = &table.columns[col];

        // Gather this column's cells once.
        let cells: Vec<&CellValue> = (0..row_count).filter_map(|r| table.get(r, col)).collect();

        let null_count = cells.iter().filter(|c| is_null(c)).count();
        let non_null: Vec<&CellValue> = cells.iter().copied().filter(|c| !is_null(c)).collect();
        let non_null_count = non_null.len();

        // null_percentage (whole number).
        let null_frac = if row_count == 0 {
            0.0
        } else {
            null_count as f64 / row_count as f64
        };
        let null_pct = (null_frac * 100.0).round();

        // distinct_ratio = distinct non-null / non-null.
        let distinct = {
            let mut seen: HashSet<String> = HashSet::new();
            for c in &non_null {
                seen.insert(c.to_string());
            }
            seen.len()
        };
        let distinct_ratio = if non_null_count == 0 {
            0.0
        } else {
            distinct as f64 / non_null_count as f64
        };

        // outlier_count (numeric columns only; detect_outliers ignores non-numeric).
        let outlier_count = if is_numeric_type(&info.data_type) {
            let flagged = detect_outliers(table, &[col], OutlierMethod::Iqr, 1.5);
            flagged.iter().filter(|(_, c)| *c == col).count()
        } else {
            0
        };

        // PII.
        let col_pii = pii.iter().find(|p| p.column == col && p.confidence >= 0.5);
        let (pii_flag, pii_kind) = match col_pii {
            Some(p) => ("yes".to_string(), p.kind.id().to_string()),
            None => ("no".to_string(), String::new()),
        };

        // type_consistency = fraction of non-null cells matching the declared type.
        let type_consistency = if non_null_count == 0 {
            1.0
        } else {
            let ok = non_null
                .iter()
                .filter(|c| cell_matches_type(c, &info.data_type))
                .count();
            ok as f64 / non_null_count as f64
        };

        // Benford's law over the leading digits. Most columns answer
        // `na_<reason>` rather than a verdict, which is the point: a bounded
        // range or a row number *should* break the law, and a verdict on one
        // would teach the reader to ignore the column.
        let benford = crate::data::benford::analyse(&non_null, &info.data_type);

        // Calendar coverage over a time column. Like Benford's, most columns
        // answer `na_<reason>`; unlike it, the gaps themselves are too long for
        // a cell, so they go to a section.
        let calendar = crate::data::calendar_coverage::analyse(&non_null, &info.data_type);

        // Missing numbers in a numbering (invoice numbers). Like the calendar
        // check, the holes go to a section; most columns answer `not tested`.
        let numbers = crate::data::number_gaps::analyse(&non_null, &info.data_type);

        // Value shapes: text columns only, since `5` and `12345` are both
        // fine numbers with different shapes.
        let shape = if crate::data::shapes::is_text_type(&info.data_type) {
            crate::data::shapes::verdict(&crate::data::shapes::shape_frequency(table, col, shapes))
        } else {
            crate::data::shapes::ShapeVerdict::NotApplicable
        };

        let score = column_score(
            null_frac,
            distinct_ratio,
            type_consistency,
            outlier_count,
            row_count,
        );
        let row = vec![
            CellValue::String(info.name.clone()),
            CellValue::String(info.data_type.clone()),
            num_cell(null_pct),
            num_cell(distinct_ratio),
            CellValue::Int(outlier_count as i64),
            CellValue::String(pii_flag),
            CellValue::String(pii_kind),
            num_cell(type_consistency),
            CellValue::String(benford.id().to_string()),
            CellValue::String(calendar.id().to_string()),
            CellValue::String(numbers.id().to_string()),
            CellValue::String(shape.id().to_string()),
            num_cell(score),
        ];
        (row, score)
    });
    let (report_rows, scores): (Vec<Vec<CellValue>>, Vec<f64>) = rows.into_iter().unzip();

    // Build columns, then infer each report column's type from its cells so
    // numeric columns render through the numeric path (mirrors summary.rs).
    let columns: Vec<ColumnInfo> = ids
        .iter()
        .map(|id| ColumnInfo {
            name: (*id).to_string(),
            data_type: "Utf8".to_string(),
        })
        .collect();
    let overall_score = if scores.is_empty() {
        0.0
    } else {
        scores.iter().sum::<f64>() / scores.len() as f64
    };

    let mut out = DataTable {
        columns,
        rows: report_rows,
        ..DataTable::empty()
    };

    refine_types(&mut out);

    // Findings that are not one-per-column get their own table. A section is
    // only built when it has something to say, so a clean file opens exactly
    // the one tab it always did.
    let mut sections = Vec::new();
    if let Some(t) = crate::data::missingness::section_table(table) {
        sections.push(QualitySection {
            title_key: "quality.section_missingness".to_string(),
            intro_key: "quality.section_missingness_intro".to_string(),
            hint_keys: [
                "quality.hint_miss_columns",
                "quality.hint_miss_column_count",
                "quality.hint_miss_rows",
                "quality.hint_miss_share_percent",
            ]
            .iter()
            .map(|k| (*k).to_string())
            .collect(),
            table: t,
        });
    }
    if let Some(t) = crate::data::calendar_coverage::section_table(table) {
        sections.push(QualitySection {
            title_key: "quality.section_calendar".to_string(),
            intro_key: "quality.section_calendar_intro".to_string(),
            hint_keys: [
                "quality.hint_gap_column",
                "quality.hint_gap_after",
                "quality.hint_gap_before",
                "quality.hint_gap_missing_steps",
                "quality.hint_gap_kind",
            ]
            .iter()
            .map(|k| (*k).to_string())
            .collect(),
            table: t,
        });
    }
    if let Some(t) = crate::data::number_gaps::section_table(table) {
        sections.push(QualitySection {
            title_key: "quality.section_numbers".to_string(),
            intro_key: "quality.section_numbers_intro".to_string(),
            hint_keys: [
                "quality.hint_num_column",
                "quality.hint_num_series",
                "quality.hint_num_first",
                "quality.hint_num_last",
                "quality.hint_num_count",
            ]
            .iter()
            .map(|k| (*k).to_string())
            .collect(),
            table: t,
        });
    }
    if let Some(t) = crate::data::shapes::section_table(table, shapes) {
        sections.push(QualitySection {
            title_key: "quality.section_shapes".to_string(),
            intro_key: "quality.section_shapes_intro".to_string(),
            hint_keys: [
                "quality.hint_shape_column",
                "quality.hint_shape_shape",
                "quality.hint_shape_count",
                "quality.hint_shape_example",
            ]
            .iter()
            .map(|k| (*k).to_string())
            .collect(),
            table: t,
        });
    }

    Ok(QualityReport {
        table: out,
        overall_score,
        sections,
    })
}

#[cfg(test)]
#[path = "quality_tests.rs"]
mod tests;
