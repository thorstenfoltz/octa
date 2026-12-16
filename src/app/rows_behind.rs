//! "Show rows behind this number": a result tab (Pivot, Summary, Cohorts,
//! Funnel, Customer segments) remembers the tab it was counted from and the
//! settings it was counted with, so a figure can be turned back into filters
//! on that tab.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use eframe::egui;

use octa::data::SearchMode;
use octa::data::cohort::{CohortSpec, Period, Show};
use octa::data::conditional_format::CondOp;
use octa::data::funnel::FunnelSpec;
use octa::data::pivot::PivotAgg;
use octa::data::predicate_filter::PredicateFilter;
use octa::data::summary::SummaryStat;
use octa::data::{CellValue, DataTable, ViewMode};
use octa::db::pushdown::view::ViewFilter;
use octa::db::pushdown::{self, ServerSource};
use octa::i18n::t;

use super::db_view::ViewUiSnapshot;
use super::pushdown::{ServerTask, TaskPoll};
use super::state::{OctaApp, TabState};
use super::tabs::TabId;

/// Where a result tab came from, captured when Run is clicked: a server run
/// may finish after the user has moved to another tab.
#[derive(Debug, Clone)]
pub(crate) struct DrillSource {
    pub(crate) source: TabId,
    /// The source's name, for the result's label.
    pub(crate) label: String,
    /// What already narrowed the counted rows.
    pub(crate) filters: SourceFilters,
    /// The table, or the filtered result, the database counted. `None`: the
    /// loaded rows were counted.
    pub(crate) server: Option<ServerSource>,
    pub(crate) spec: DrillSpec,
}

/// The settings of the analysis, columns by name: the source's columns may
/// move while the result is open.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DrillSpec {
    Summary,
    Pivot {
        group_by: Vec<String>,
        spread: String,
        /// The value column of a Count, which leaves its empty cells out.
        count_of: Option<String>,
    },
    Cohort {
        who: String,
        when: String,
        period: Period,
        /// The first day of each cohort, for reading a row's label back.
        cohorts: Vec<NaiveDate>,
    },
    Funnel {
        who: String,
        event: String,
        when: Option<String>,
        steps: Vec<String>,
        within_days: Option<u32>,
    },
    Rfm {
        customer: String,
        date: String,
        as_of: Option<NaiveDate>,
    },
}

impl DrillSpec {
    /// Without a grouping column the pivot groups by every column left over,
    /// as DuckDB infers them.
    pub(crate) fn pivot(
        columns: &[String],
        on: &str,
        value: &str,
        agg: PivotAgg,
        group: &[String],
    ) -> Self {
        let left_over = || {
            let rest = columns.iter().filter(|c| *c != on && *c != value);
            rest.cloned().collect()
        };
        Self::Pivot {
            group_by: if group.is_empty() {
                left_over()
            } else {
                group.to_vec()
            },
            spread: on.to_string(),
            count_of: (agg == PivotAgg::Count).then(|| value.to_string()),
        }
    }
}

/// Filters of a tab, columns by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SourceFilters {
    pub(crate) values: HashMap<String, HashSet<String>>,
    pub(crate) predicates: Vec<(String, PredicateFilter)>,
    pub(crate) search: Option<SourceSearch>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourceSearch {
    pub(crate) text: String,
    pub(crate) mode: SearchMode,
    pub(crate) case_sensitive: bool,
    pub(crate) whole_word: bool,
    pub(crate) scope: Option<String>,
}

impl SourceFilters {
    /// The filters an analysis of `tab` counts through: those the database or
    /// a large file applied, since then the tab holds nothing else. On any
    /// other tab filters only hide rows on screen and every analysis counts
    /// the whole table, so putting them back would show fewer rows than the
    /// figure. `search_hides`: the search box filters rather than highlights.
    pub(crate) fn of(tab: &TabState, search_hides: bool) -> Self {
        let on_server = tab.server_view.is_some();
        if !on_server && tab.large.is_none() {
            return Self::default();
        }
        // The settings behind what is loaded, not those still on their way.
        let ui = match &tab.view_ui {
            Some(ui) if on_server => ui.clone(),
            _ => ViewUiSnapshot::of(tab),
        };
        let name = |c: usize| tab.table.columns.get(c).map(|ci| ci.name.clone());
        // What the server cannot compare narrows the loaded rows alone.
        let applied = |p: &PredicateFilter| {
            !on_server
                || tab.table.columns.get(p.col).is_some_and(|ci| {
                    ViewFilter::compare(&ci.name, &ci.data_type, p.op, &p.value, p.case_sensitive)
                        .is_some()
                })
        };
        // A large file always searches as a query; a server only plain text
        // and wildcards, and only when the box filters.
        let searched = !ui.search_text.is_empty()
            && (!on_server
                || (search_hides && ui.search_mode != SearchMode::Regex && !ui.search_whole_word));
        Self {
            values: ui
                .column_filters
                .iter()
                .filter_map(|(&c, v)| Some((name(c)?, v.clone())))
                .collect(),
            predicates: ui
                .predicate_filters
                .iter()
                .filter(|p| applied(p))
                .filter_map(|p| Some((name(p.col)?, p.clone())))
                .collect(),
            search: searched.then(|| SourceSearch {
                text: ui.search_text.clone(),
                mode: ui.search_mode,
                case_sensitive: ui.search_case_sensitive,
                whole_word: ui.search_whole_word,
                scope: ui.search_scope_col.and_then(name),
            }),
        }
    }
}

impl OctaApp {
    /// The active tab as the source of an analysis about to run. `server`:
    /// the database counts it.
    pub(crate) fn drill_source(
        &self,
        spec: DrillSpec,
        server: Option<ServerSource>,
    ) -> DrillSource {
        let tab = &self.tabs[self.active_tab];
        let hides = super::db_view::search_hides_rows(tab, self.search_result_mode);
        DrillSource {
            source: tab.id,
            label: tab.result_source_label(),
            filters: SourceFilters::of(tab, hides),
            server,
            spec,
        }
    }
}

/// Why a cell has no rows to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoRows {
    NotAnAnalysis,
    SourceClosed,
    SourceChanged,
    /// A mean, a spread, a count of different values: no row is behind it.
    Calculated,
    /// A lookup on the database is still running.
    Busy,
}

impl NoRows {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::NotAnAnalysis => "greyed.not_an_analysis",
            Self::SourceClosed => "greyed.source_tab_closed",
            Self::SourceChanged => "greyed.source_columns_gone",
            Self::Calculated => "greyed.no_rows_behind",
            Self::Busy => "greyed.rows_behind_busy",
        }
    }
}

/// What one cell of a result selects in its source. Cheap to work out, so
/// the cell menu can ask about the cell under it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Figure {
    /// The column holds this value.
    equal: Vec<(String, CellValue)>,
    /// The column is empty, or is not.
    filled: Vec<(String, bool)>,
    /// The column is a day from the first to before the second.
    days: Option<(String, Option<NaiveDate>, NaiveDate)>,
    /// The column is one of these people, still to be looked up.
    people: Option<(String, People)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum People {
    Cohort { cohort: NaiveDate, at: NaiveDate },
    Funnel { step: usize, dropped: bool },
}

/// What the cell (`row`, `col`) of `result` selects. `columns`: the source
/// tab's column names now, `None` once it is closed.
pub(crate) fn figure_at(
    drill: Option<&DrillSource>,
    columns: Option<&[String]>,
    result: &DataTable,
    row: usize,
    col: usize,
) -> Result<Figure, NoRows> {
    let drill = drill.ok_or(NoRows::NotAnAnalysis)?;
    let columns = columns.ok_or(NoRows::SourceClosed)?;
    let header = result
        .columns
        .get(col)
        .map(|c| c.name.as_str())
        .ok_or(NoRows::Calculated)?;
    // Result columns are found by name: the user may have moved them.
    let named = |name: &str| {
        let c = result.columns.iter().position(|c| c.name == name)?;
        result.get(row, c).cloned()
    };
    let mut f = Figure::default();
    match &drill.spec {
        DrillSpec::Summary => summary_figure(&mut f, header, named)?,
        DrillSpec::Pivot {
            group_by,
            spread,
            count_of,
        } => {
            for g in group_by {
                f.equal.extend(named(g).map(|v| (g.clone(), v)));
            }
            if !group_by.iter().any(|g| g == header) {
                f.equal
                    .push((spread.clone(), CellValue::String(header.to_string())));
                f.filled.extend(count_of.iter().map(|c| (c.clone(), true)));
            }
        }
        DrillSpec::Cohort {
            who,
            when,
            period,
            cohorts,
        } => {
            let label = named("cohort").ok_or(NoRows::Calculated)?.to_string();
            let cohort = *cohorts
                .iter()
                .find(|d| period.label(**d) == label)
                .ok_or(NoRows::Calculated)?;
            let mut at = cohort;
            if let Some(k) = header.strip_prefix(&format!("{}_", period.id())) {
                // A period the data does not reach yet is an empty cell.
                let counted = !matches!(result.get(row, col), None | Some(CellValue::Null));
                let k: i64 = k
                    .parse()
                    .ok()
                    .filter(|_| counted)
                    .ok_or(NoRows::Calculated)?;
                at = period.offset(cohort, k);
                f.days = Some((when.clone(), Some(at), period.offset(at, 1)));
            } else if !matches!(header, "cohort" | "size") {
                return Err(NoRows::Calculated);
            }
            f.people = Some((who.clone(), People::Cohort { cohort, at }));
        }
        DrillSpec::Funnel {
            who, event, steps, ..
        } => {
            let name = named("step").ok_or(NoRows::Calculated)?.to_string();
            let step = steps
                .iter()
                .position(|s| *s == name)
                .ok_or(NoRows::Calculated)?;
            let dropped = match header {
                "dropped" => true,
                "step" | "users" | "share_of_first" | "share_of_previous" => false,
                _ => return Err(NoRows::Calculated),
            };
            // Those who dropped out have no row of this step; the last they
            // got to is the one before.
            let shown = match dropped {
                true => step.checked_sub(1).ok_or(NoRows::Calculated)?,
                false => step,
            };
            f.equal
                .push((event.clone(), CellValue::String(steps[shown].clone())));
            f.people = Some((who.clone(), People::Funnel { step, dropped }));
        }
        DrillSpec::Rfm {
            customer,
            date,
            as_of,
        } => {
            let who = named("customer").ok_or(NoRows::Calculated)?;
            f.equal.push((customer.clone(), who));
            // A purchase without a date is not counted.
            match as_of.and_then(|d| d.succ_opt()) {
                Some(next) => f.days = Some((date.clone(), None, next)),
                None => f.filled.push((date.clone(), true)),
            }
        }
    }
    let wanted = f.equal.iter().map(|(c, _)| c);
    let wanted = wanted
        .chain(f.filled.iter().map(|(c, _)| c))
        .chain(f.days.iter().map(|(c, ..)| c))
        .chain(f.people.iter().map(|(c, _)| c))
        .chain(drill.filters.values.keys())
        .chain(drill.filters.predicates.iter().map(|(c, _)| c));
    match wanted.into_iter().all(|c| columns.contains(c)) {
        true => Ok(f),
        false => Err(NoRows::SourceChanged),
    }
}

/// One row of a Summary is one column of the source.
fn summary_figure(
    f: &mut Figure,
    header: &str,
    named: impl Fn(&str) -> Option<CellValue>,
) -> Result<(), NoRows> {
    use SummaryStat as S;
    let stat = S::all()
        .into_iter()
        .find(|s| s.column_id() == header)
        .ok_or(NoRows::Calculated)?;
    let column = named(S::ColumnName.column_id())
        .ok_or(NoRows::Calculated)?
        .to_string();
    match stat {
        S::Min | S::Max | S::Mode | S::ModeCount => {
            let value = match stat {
                S::Min | S::Max => stat,
                _ => S::Mode,
            };
            let value = named(value.column_id())
                .filter(|v| !v.to_string().is_empty())
                .ok_or(NoRows::Calculated)?;
            f.equal.push((column, value));
        }
        S::NotNullCount => f.filled.push((column, true)),
        S::NullCount | S::NullPercent => f.filled.push((column, false)),
        S::ColumnName | S::Type | S::TotalRows => {}
        S::Sum
        | S::Mean
        | S::Median
        | S::Std
        | S::Range
        | S::Iqr
        | S::Q25
        | S::Q75
        | S::UniqueCount
        | S::DistinctRatio
        | S::TextLenMin
        | S::TextLenMax => return Err(NoRows::Calculated),
    }
    Ok(())
}

/// The filters that leave exactly the rows behind `figure` on `source`, with
/// those the analysis already counted through. `people`: what
/// [`Figure::people`] looked up.
pub(crate) fn filters_for(
    drill: &DrillSource,
    figure: &Figure,
    people: HashSet<String>,
    source: &DataTable,
) -> SourceFilters {
    let mut out = drill.filters.clone();
    let predicate = |op, value: String| PredicateFilter {
        col: 0, // Set when the filter is put on the tab, by name.
        op,
        value,
        case_sensitive: false,
    };
    for (name, value) in &figure.equal {
        // A figure counts rows the earlier filter let through, so its own
        // value is always the narrower one.
        out.values
            .insert(name.clone(), cell_texts(source, name, value));
    }
    for (name, filled) in &figure.filled {
        let op = if *filled {
            CondOp::NotEmpty
        } else {
            CondOp::Empty
        };
        out.predicates
            .push((name.clone(), predicate(op, String::new())));
    }
    if let Some((name, from, before)) = &figure.days {
        let col = source.columns.iter().position(|c| c.name == *name);
        if col.is_some_and(|c| is_date_type(&source.columns[c].data_type)) {
            // An empty date is less than any other as text.
            let first = match from {
                Some(d) => predicate(CondOp::Ge, d.to_string()),
                None => predicate(CondOp::NotEmpty, String::new()),
            };
            out.predicates.push((name.clone(), first));
            out.predicates
                .push((name.clone(), predicate(CondOp::Lt, before.to_string())));
        } else {
            // Dates kept as text come in any layout, so the cells that read
            // as a day in range are listed.
            let texts = col.map(|c| {
                (0..source.row_count())
                    .filter_map(|r| source.get(r, c))
                    .filter(|v| {
                        octa::data::cohort::date_of(v)
                            .or_else(|| octa::data::rfm::day_of(v))
                            .is_some_and(|d| d < *before && from.is_none_or(|f| d >= f))
                    })
                    .map(ToString::to_string)
                    .collect()
            });
            out.values.insert(name.clone(), texts.unwrap_or_default());
        }
    }
    if let Some((name, _)) = &figure.people {
        out.values.insert(name.clone(), people);
    }
    out
}

/// Whether a column's declared type is a date or a timestamp.
fn is_date_type(data_type: &str) -> bool {
    let t = data_type.to_ascii_lowercase();
    t.contains("date") || t.contains("timestamp")
}

/// The texts under which `value` stands in column `name`. A result spells
/// numbers and times as DuckDB does (`2.0`, `1.50`), the source as it shows
/// them, so a typed column is compared by value. Text is only ever itself.
fn cell_texts(source: &DataTable, name: &str, value: &CellValue) -> HashSet<String> {
    let text = value.to_string();
    let Some(col) = source.columns.iter().position(|c| c.name == name) else {
        return HashSet::from([text]);
    };
    let data_type = &source.columns[col].data_type;
    let key: fn(&CellValue) -> Option<String> = if octa::data::is_numeric_data_type(data_type) {
        octa::data::decimal::value_key
    } else if is_date_type(data_type) {
        moment
    } else {
        |_| None
    };
    let wanted = key(value);
    let found: HashSet<String> = (0..source.row_count())
        .filter_map(|r| source.get(r, col))
        .filter(|v| v.to_string() == text || (wanted.is_some() && key(v) == wanted))
        .map(ToString::to_string)
        .collect();
    match text.as_str() {
        _ if !found.is_empty() => found,
        // How DuckDB heads a pivot's column of empty text and of no value.
        "''" | "NULL" => HashSet::from([String::new()]),
        // A database tab may not have loaded a row of it yet.
        _ => HashSet::from([text]),
    }
}

/// A date or a time of day on a date, however it is written.
fn moment(v: &CellValue) -> Option<String> {
    let text = v.to_string();
    let seconds = octa::data::chart::cell_to_f64(&CellValue::DateTime(text.clone()))
        .or_else(|| Some(octa::data::chart::cell_to_f64(&CellValue::Date(text))? * 86_400.0))?;
    Some(format!("{seconds:.6}"))
}

/// A lookup of people on the database, and the figure it is for.
pub(crate) struct RowsBehindJob {
    pub(crate) task: ServerTask<HashSet<String>>,
    drill: DrillSource,
    figure: Figure,
}

impl OctaApp {
    /// The source tab's column names, `None` once it is closed.
    pub(crate) fn drill_columns(&self, drill: &DrillSource) -> Option<Vec<String>> {
        let tab = self.tabs.iter().find(|t| t.id == drill.source)?;
        Some(tab.table.columns.iter().map(|c| c.name.clone()).collect())
    }

    /// **Show rows behind this number** on a cell of the active result tab.
    pub(crate) fn show_rows_behind(&mut self, row: usize, col: usize) {
        let tab = &self.tabs[self.active_tab];
        let columns = tab.drill.as_ref().and_then(|d| self.drill_columns(d));
        let figure = match self.rows_behind_job {
            Some(_) => Err(NoRows::Busy),
            None => figure_at(tab.drill.as_ref(), columns.as_deref(), &tab.table, row, col),
        };
        let (figure, drill) = match (figure, tab.drill.clone()) {
            (Ok(f), Some(d)) => (f, d),
            (Err(why), _) => return self.rows_behind_says(t(why.key())),
            (Ok(_), None) => return,
        };
        let Some((_, people)) = figure.people else {
            return self.apply_rows_behind(&drill, &figure, HashSet::new());
        };
        // Who it was is asked where it was counted.
        if let Some(src) = drill.server.clone() {
            let spec = drill.spec.clone();
            let task = self.spawn_server_task(
                src.conn.clone(),
                t("context_menu.rows_behind"),
                move |conn, _| {
                    let rows = match people_sql(&spec, people, &src) {
                        Some(sql) => conn.query(&sql)?.rows,
                        None => Vec::new(),
                    };
                    let who = rows.iter().filter_map(|r| r.first());
                    Ok(who.map(ToString::to_string).collect())
                },
            );
            self.rows_behind_job = Some(RowsBehindJob {
                task,
                drill,
                figure,
            });
            return;
        }
        let source = self.tabs.iter().find(|t| t.id == drill.source);
        let who = source.and_then(|s| people_in(&drill.spec, people, &s.table));
        self.apply_rows_behind(&drill, &figure, who.unwrap_or_default());
    }

    /// Take the people the database found. Called once per frame.
    pub(crate) fn drain_rows_behind_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.rows_behind_job else {
            return;
        };
        let polled = job.task.poll();
        if matches!(polled, TaskPoll::Pending) {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let Some(job) = self.rows_behind_job.take() else {
            return;
        };
        match polled {
            TaskPoll::Ready(who) => self.apply_rows_behind(&job.drill, &job.figure, who),
            TaskPoll::Failed(e) => {
                self.rows_behind_says(t("rows_behind.failed").replace("{error}", &e))
            }
            TaskPoll::Cancelled => self.rows_behind_says(t("pushdown.cancelled")),
            TaskPoll::Pending => {}
        }
    }

    fn rows_behind_says(&mut self, text: String) {
        self.status_message = Some((text, std::time::Instant::now()));
    }

    /// Go to the source tab and put the figure's filters in place of its own.
    fn apply_rows_behind(&mut self, drill: &DrillSource, figure: &Figure, people: HashSet<String>) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == drill.source) else {
            return self.rows_behind_says(t(NoRows::SourceClosed.key()));
        };
        self.active_tab = idx;
        if self.tabs[idx].mark_filter_active {
            self.toggle_filter_to_marked();
        }
        let mode = self.search_result_mode;
        let tab = &mut self.tabs[idx];
        let found = filters_for(drill, figure, people, &tab.table);
        let at = |name: &str| tab.table.columns.iter().position(|c| c.name == name);
        let values = found.values.into_iter();
        let values = values.filter_map(|(n, v)| Some((at(&n)?, v))).collect();
        let predicates = found.predicates.into_iter();
        let predicates = predicates
            .filter_map(|(n, p)| Some(PredicateFilter { col: at(&n)?, ..p }))
            .collect();
        let scope = found.search.as_ref().and_then(|s| s.scope.as_deref());
        let scope = scope.and_then(at);
        tab.column_filters = values;
        tab.predicate_filters = predicates;
        tab.duplicate_filter = None;
        tab.duplicate_filter_cache = None;
        tab.table.show_hidden_rows();
        if let Some(s) = found.search {
            tab.search_text = s.text;
            tab.search_mode = s.mode;
            tab.search_case_sensitive = s.case_sensitive;
            tab.search_whole_word = s.whole_word;
            tab.search_scope_col = scope;
        } else if tab.large.is_some() || super::db_view::search_hides_rows(tab, mode) {
            tab.search_text.clear();
        }
        // The rows are shown in the table, whatever view the tab was left in.
        if tab.available_view_modes().contains(&ViewMode::Table) {
            tab.view_mode = ViewMode::Table;
        }
        tab.table_state.set_scroll_y(0.0);
        tab.filter_dirty = true;
    }
}

/// The statement that finds `people` on the database; `None` for a result
/// that counts none.
fn people_sql(spec: &DrillSpec, people: People, src: &ServerSource) -> Option<String> {
    let (engine, from) = (src.engine(), src.from_sql());
    match (spec, people) {
        (
            DrillSpec::Cohort {
                who, when, period, ..
            },
            People::Cohort { cohort, at },
        ) => {
            let spec = pushdown::cohort::ServerCohort {
                who,
                when,
                sum: None,
                sum_type: "",
                period: *period,
                show: Show::Count,
            };
            Some(pushdown::cohort::people_sql(
                engine, &from, &spec, cohort, at,
            ))
        }
        (
            DrillSpec::Funnel {
                who,
                event,
                when: Some(when),
                steps,
                within_days,
            },
            People::Funnel { step, dropped },
        ) => {
            let spec = pushdown::funnel::ServerFunnel {
                who,
                event,
                when,
                steps,
                within_days: *within_days,
            };
            Some(pushdown::funnel::people_sql(
                engine, &from, &spec, step, dropped,
            ))
        }
        _ => None,
    }
}

/// `people` among the rows the source tab holds; `None` when a column of the
/// analysis is gone.
fn people_in(spec: &DrillSpec, people: People, source: &DataTable) -> Option<HashSet<String>> {
    let at = |name: &str| source.columns.iter().position(|c| c.name == name);
    match (spec, people) {
        (
            DrillSpec::Cohort {
                who, when, period, ..
            },
            People::Cohort { cohort, at: day },
        ) => {
            let spec = CohortSpec {
                who: at(who)?,
                when: at(when)?,
                period: *period,
                show: Show::Count,
                sum_col: None,
            };
            Some(octa::data::cohort::people(source, &spec, cohort, day))
        }
        (
            DrillSpec::Funnel {
                who,
                event,
                when,
                steps,
                within_days,
            },
            People::Funnel { step, dropped },
        ) => {
            let spec = FunnelSpec {
                who: at(who)?,
                event: at(event)?,
                when: match when {
                    Some(w) => Some(at(w)?),
                    None => None,
                },
                steps: steps.clone(),
                within_days: *within_days,
            };
            octa::data::funnel::people(source, &spec, step, dropped).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "rows_behind_tests.rs"]
mod tests;
