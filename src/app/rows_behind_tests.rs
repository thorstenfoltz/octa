use super::*;
use crate::app::db_view::tests::db_tab;
use crate::app::state::OctaApp;
use eframe::egui;
use octa::data::cohort::Show;
use octa::data::conditional_format::CondOp;
use octa::data::{CellValue, ColumnInfo, DataTable};

pub(super) fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

pub(super) fn table(cols: &[(&str, &str)], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: cols
            .iter()
            .map(|(n, d)| ColumnInfo {
                name: (*n).into(),
                data_type: (*d).into(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

fn visits() -> DataTable {
    table(
        &[("who", "Utf8"), ("when", "Date32")],
        [
            ("a", "2024-01-05"),
            ("a", "2024-02-10"),
            ("b", "2024-01-20"),
            ("c", "2024-02-02"),
        ]
        .map(|(w, d)| vec![CellValue::String(w.into()), CellValue::Date(d.into())])
        .to_vec(),
    )
}

/// A server run that lands after the user moved to another tab is labelled
/// after, and belongs to, the tab it was started on.
#[test]
fn a_late_result_belongs_to_the_tab_it_was_run_on() {
    let mut app = app();
    app.tabs[0].table = visits();
    app.tabs[0].custom_tab_label = Some("visits".into());
    let source = app.tabs[0].id;
    app.open_cohorts();
    let drill = app.drill_source(
        DrillSpec::Cohort {
            who: "who".into(),
            when: "when".into(),
            period: Period::Month,
            cohorts: Vec::new(),
        },
        None,
    );
    let rows = visits();
    let task = crate::app::pushdown::spawn_local_task(move || {
        octa::data::cohort::collect(
            &rows,
            &octa::data::cohort::CohortSpec {
                who: 0,
                when: 1,
                period: Period::Month,
                show: Show::Count,
                sum_col: None,
            },
        )
        .unwrap()
    });
    let st = app.cohort_dialog.as_mut().unwrap();
    st.heatmap = true;
    st.task = Some((task, drill));

    let mut other = TabState::new(SearchMode::Plain);
    other.table = table(&[("x", "Int64")], vec![vec![CellValue::Int(1)]]);
    other.custom_tab_label = Some("other".into());
    app.tabs.push(other);
    app.active_tab = 1;

    let ctx = egui::Context::default();
    for _ in 0..400 {
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::app::dialogs::cohort::render_cohort_dialog(&mut app, ui.ctx())
        });
        frame.textures_delta.clear();
        if app.tabs.len() > 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let result = &app.tabs[2];
    let label = result.custom_tab_label.clone().unwrap();
    assert!(label.ends_with("- visits"), "{label}");
    let heatmap = app.tabs[3].chart_tab_label.clone().unwrap();
    assert!(heatmap.ends_with("- visits"), "{heatmap}");
    let drill = result.drill.as_ref().expect("it knows its source");
    assert_eq!(drill.source, source);
    let day = |m| NaiveDate::from_ymd_opt(2024, m, 1).unwrap();
    assert!(
        matches!(&drill.spec, DrillSpec::Cohort { cohorts, .. } if *cohorts == [day(1), day(2)]),
        "{:?}",
        drill.spec
    );
}

/// Summary counts the whole table, filtered or not, so an ordinary tab's
/// filters are not part of the figure.
#[test]
fn a_file_tabs_filters_are_not_behind_its_figures() {
    let mut app = app();
    app.tabs[0].table = visits();
    app.tabs[0]
        .column_filters
        .insert(0, HashSet::from(["a".to_string()]));
    app.open_describe_tab_local();
    let drill = app.tabs[app.active_tab].drill.as_ref().unwrap();
    assert_eq!(drill.spec, DrillSpec::Summary);
    assert_eq!(drill.source, app.tabs[0].id);
    assert_eq!(drill.filters, SourceFilters::default());
}

/// A database tab holds only what its filters let through, so those are kept;
/// one the server cannot apply only narrows the screen.
#[test]
fn a_database_tabs_applied_filters_are_kept_by_name() {
    let mut tab = db_tab();
    tab.column_filters
        .insert(0, HashSet::from(["a".to_string()]));
    let predicate = |col, op, value: &str| PredicateFilter {
        col,
        op,
        value: value.into(),
        case_sensitive: false,
    };
    tab.predicate_filters = vec![predicate(1, CondOp::Gt, "0"), predicate(1, CondOp::Gt, "x")];
    tab.search_text = "a".into();
    let (view, left) = crate::app::db_view::wanted_view(&tab, true);
    assert_eq!(left.predicates, [1], "the server cannot compare n with x");
    tab.server_view = Some(view);

    let f = SourceFilters::of(&tab, true);
    assert_eq!(f.values["name"], HashSet::from(["a".to_string()]));
    assert_eq!(f.predicates.len(), 1);
    assert_eq!(f.predicates[0].0, "n");
    assert_eq!(f.predicates[0].1.value, "0");
    assert_eq!(f.search.as_ref().unwrap().text, "a");
    assert!(
        SourceFilters::of(&tab, false).search.is_none(),
        "a search that only highlights hides nothing"
    );
    tab.search_mode = SearchMode::Regex;
    assert!(SourceFilters::of(&tab, true).search.is_none());
}

/// A Pivot remembers its grouping, spelled out when DuckDB inferred it, and
/// an Unpivot nothing.
#[test]
fn a_pivot_remembers_what_it_grouped_by() {
    let cols = ["shop", "day", "kind", "amount"].map(String::from);
    let spec = DrillSpec::pivot(&cols, "kind", "amount", PivotAgg::Sum, &[]);
    assert_eq!(
        spec,
        DrillSpec::Pivot {
            group_by: vec!["shop".into(), "day".into()],
            spread: "kind".into(),
            count_of: None,
        }
    );
    let spec = DrillSpec::pivot(&cols, "kind", "amount", PivotAgg::Sum, &["day".to_string()]);
    assert!(matches!(spec, DrillSpec::Pivot { group_by, .. } if group_by == ["day"]));
}

/// Right-click a cell of the active result: the app is on the source, and
/// these are the rows it shows.
fn rows_behind(app: &mut OctaApp, row: usize, col: usize) -> Vec<usize> {
    let result = app.active_tab;
    app.status_message = None;
    app.show_rows_behind(row, col);
    assert!(app.status_message.is_none(), "{:?}", app.status_message);
    app.recompute_filter();
    let rows = app.tabs[app.active_tab].filtered_rows.clone();
    app.active_tab = result;
    rows
}

fn why(app: &OctaApp, row: usize, col: usize) -> Option<NoRows> {
    let tab = &app.tabs[app.active_tab];
    let columns = tab.drill.as_ref().and_then(|d| app.drill_columns(d));
    figure_at(tab.drill.as_ref(), columns.as_deref(), &tab.table, row, col).err()
}

fn text(s: &str) -> CellValue {
    CellValue::String(s.into())
}

fn number(v: &CellValue) -> f64 {
    v.to_string().parse().unwrap_or(0.0)
}

fn sales() -> DataTable {
    let at = |s: &str| CellValue::DateTime(s.into());
    let (f, i, null) = (CellValue::Float, CellValue::Int, CellValue::Null);
    table(
        &[
            ("shop", "Utf8"),
            ("rate", "Float64"),
            ("at", "Timestamp(Microsecond, None)"),
            ("amount", "Int64"),
        ],
        vec![
            vec![text("A"), f(2.0), at("2024-01-01 10:00:00"), i(1)],
            vec![text("A"), f(2.0), at("2024-01-01 10:00:00"), i(2)],
            vec![text("A"), f(1.5), at("2024-01-02 00:00:00"), i(4)],
            vec![text("B"), f(2.0), at("2024-01-02 00:00:00"), i(8)],
            vec![text("B"), f(0.1), at("2024-01-01 10:00:00"), null.clone()],
            vec![text("B"), f(0.1), at("2024-01-01 10:00:00"), i(16)],
            vec![text(""), f(0.1), at("2024-01-02 00:00:00"), i(32)],
            vec![text("C"), null.clone(), null.clone(), i(64)],
        ],
    )
}

/// Every figure of a pivot is the count or the sum over the rows it shows,
/// whether the spread column is text, a decimal number or a timestamp.
#[test]
fn a_pivot_figure_shows_the_rows_it_adds_up() {
    use octa::data::pivot::pivot_sql;
    for (on, group) in [
        ("shop", vec!["rate"]),
        ("rate", vec!["shop"]),
        ("at", vec!["rate", "shop"]),
        ("rate", vec![]),
    ] {
        for agg in [PivotAgg::Sum, PivotAgg::Count] {
            let mut app = app();
            app.tabs[0].table = sales();
            let cols = ["shop", "rate", "at", "amount"].map(String::from);
            let group: Vec<String> = group.iter().map(|s| (*s).to_string()).collect();
            let sql = pivot_sql(on, agg, "amount", &group, &app.tabs[0].table.columns);
            let spec = DrillSpec::pivot(&cols, on, "amount", agg, &group);
            let DrillSpec::Pivot { group_by, .. } = spec.clone() else {
                unreachable!()
            };
            app.open_reshape_tab_local(&sql, "Pivot", "dialog.pv_failed", None, Some(spec));
            let result = app.tabs[app.active_tab].table.clone();
            assert!(
                app.active_tab == 1 && result.row_count() > 0,
                "{on} {agg:?}"
            );
            for r in 0..result.row_count() {
                for (c, column) in result.columns.iter().enumerate() {
                    let rows = rows_behind(&mut app, r, c);
                    if group_by.contains(&column.name) {
                        assert!(!rows.is_empty(), "{on} {agg:?} {r} {}", column.name);
                        continue;
                    }
                    let want = number(result.get(r, c).unwrap());
                    let got = match agg {
                        PivotAgg::Count => rows.len() as f64,
                        _ => rows.iter().map(|&x| number(&sales().rows[x][3])).sum(),
                    };
                    assert_eq!(got, want, "{on} {agg:?} {r} {}", column.name);
                }
            }
        }
    }
}

/// Counts show as many rows as they say, a smallest, largest or most common
/// value the rows that hold it, and a mean nothing.
#[test]
fn a_summary_figure_shows_its_rows_or_says_there_are_none() {
    let mut app = app();
    app.settings.summary_stats = SummaryStat::all();
    app.tabs[0].table = sales();
    app.open_describe_tab_local();
    let result = app.tabs[app.active_tab].table.clone();
    let col = |s: SummaryStat| {
        let id = s.column_id();
        result.columns.iter().position(|c| c.name == id).unwrap()
    };
    use SummaryStat as S;
    for r in 0..result.row_count() {
        for stat in [S::NullCount, S::NotNullCount, S::ModeCount, S::TotalRows] {
            let want = number(result.get(r, col(stat)).unwrap());
            let got = rows_behind(&mut app, r, col(stat)).len();
            assert_eq!(got as f64, want, "{stat:?} of column {r}");
        }
    }
    let (rate, at, amount) = (1, 2, 3);
    assert_eq!(rows_behind(&mut app, rate, col(S::Max)), [0, 1, 3]);
    assert_eq!(rows_behind(&mut app, rate, col(S::Min)), [4, 5, 6]);
    assert_eq!(rows_behind(&mut app, at, col(S::Max)), [2, 3, 6]);
    assert_eq!(rows_behind(&mut app, amount, col(S::Min)), [0]);
    assert_eq!(rows_behind(&mut app, amount, col(S::ColumnName)).len(), 8);
    for stat in [S::Mean, S::Sum, S::UniqueCount, S::Std, S::TextLenMax] {
        assert_eq!(
            why(&app, amount, col(stat)),
            Some(NoRows::Calculated),
            "{stat:?}"
        );
    }
}

/// The cell of a cohort table shows the people it counts and their rows of
/// that period, also when the dates are text.
#[test]
fn a_cohort_figure_shows_its_people_in_that_period() {
    for date_type in ["Date32", "Utf8"] {
        let mut app = app();
        let mut t = visits();
        t.columns[1].data_type = date_type.into();
        if date_type == "Utf8" {
            for r in &mut t.rows {
                r[1] = text(&r[1].to_string());
            }
        }
        app.tabs[0].table = t.clone();
        let spec = CohortSpec {
            who: 0,
            when: 1,
            period: Period::Month,
            show: Show::Count,
            sum_col: None,
        };
        let cells = octa::data::cohort::collect(&t, &spec).unwrap();
        let drill = app.drill_source(
            DrillSpec::Cohort {
                who: "who".into(),
                when: "when".into(),
                period: Period::Month,
                cohorts: Vec::new(),
            },
            None,
        );
        app.open_cohort_result(crate::app::dialogs::cohort::make(cells, false), None, drill);
        let result = app.tabs[app.active_tab].table.clone();
        for r in 0..result.row_count() {
            for c in 1..result.col_count() {
                let Some(want) = result.get(r, c).filter(|v| **v != CellValue::Null) else {
                    assert_eq!(why(&app, r, c), Some(NoRows::Calculated), "not reached yet");
                    continue;
                };
                let rows = rows_behind(&mut app, r, c);
                let people: HashSet<String> =
                    rows.iter().map(|&x| t.rows[x][0].to_string()).collect();
                assert_eq!(people.len() as f64, number(want), "{date_type} {r} {c}");
            }
        }
        // January's cohort in February: a came back, with that row alone.
        assert_eq!(rows_behind(&mut app, 0, 3), [1], "{date_type}");
    }
}

#[test]
fn a_funnel_figure_shows_the_people_who_got_there_or_dropped_out() {
    let mut app = app();
    let t = table(
        &[("who", "Utf8"), ("event", "Utf8")],
        [
            ("a", "view"),
            ("a", "cart"),
            ("a", "pay"),
            ("b", "view"),
            ("b", "cart"),
            ("c", "view"),
        ]
        .map(|(w, e)| vec![text(w), text(e)])
        .to_vec(),
    );
    app.tabs[0].table = t.clone();
    let steps: Vec<String> = ["view", "cart", "pay"].map(String::from).to_vec();
    let spec = FunnelSpec {
        who: 0,
        event: 1,
        when: None,
        steps: steps.clone(),
        within_days: None,
    };
    let counts = octa::data::funnel::collect(&t, &spec).unwrap();
    let drill = app.drill_source(
        DrillSpec::Funnel {
            who: "who".into(),
            event: "event".into(),
            when: None,
            steps,
            within_days: None,
        },
        None,
    );
    app.open_funnel_result(&counts, None, drill);
    for (step, users) in counts.users.iter().enumerate() {
        let rows = rows_behind(&mut app, step, 1);
        assert_eq!(rows.len() as i64, *users, "{step}");
    }
    assert_eq!(rows_behind(&mut app, 1, 4), [5], "c looked and left");
    assert_eq!(rows_behind(&mut app, 2, 4), [4], "b left after the cart");
    assert_eq!(why(&app, 0, 4), Some(NoRows::Calculated));
}

#[test]
fn a_customers_row_shows_the_purchases_it_counts() {
    use octa::data::rfm::{self, Names, RfmSpec};
    let mut app = app();
    let buy = |who: &str, day: CellValue, amount: i64| vec![text(who), day, CellValue::Int(amount)];
    let day = |s: &str| CellValue::Date(s.into());
    let t = table(
        &[("who", "Utf8"), ("day", "Date32"), ("amount", "Int64")],
        vec![
            buy("a", day("2024-01-01"), 1),
            buy("a", day("2024-02-01"), 2),
            buy("a", day("2024-02-02"), 4),
            buy("a", CellValue::Null, 8),
            buy("b", day("2024-01-05"), 16),
        ],
    );
    app.tabs[0].table = t.clone();
    for as_of in [None, NaiveDate::from_ymd_opt(2024, 2, 1)] {
        let spec = RfmSpec {
            customer: 0,
            date: 1,
            amount: 2,
            order: None,
            as_of,
        };
        let totals = rfm::collect(&t, &spec);
        app.active_tab = 0;
        let drill = app.drill_source(
            DrillSpec::Rfm {
                customer: "who".into(),
                date: "day".into(),
                as_of,
            },
            None,
        );
        app.open_rfm_result(&totals, as_of, Names::Seven, None, drill)
            .unwrap();
        let result = app.tabs[app.active_tab].table.clone();
        for r in 0..result.row_count() {
            let rows = rows_behind(&mut app, r, 4);
            let amount: f64 = rows.iter().map(|&x| number(&t.rows[x][2])).sum();
            assert_eq!(rows.len() as f64, number(result.get(r, 3).unwrap()));
            assert_eq!(amount, number(result.get(r, 4).unwrap()), "{as_of:?}");
        }
    }
}

/// The figure's filters take the place of whatever hid rows on the source.
#[test]
fn the_sources_own_filters_give_way() {
    let mut app = app();
    app.tabs[0].table = sales();
    app.open_describe_tab_local();
    let source = &mut app.tabs[0];
    source
        .column_filters
        .insert(0, HashSet::from(["B".to_string()]));
    source.search_text = "nothing like it".into();
    source.table.hide_rows([0, 1]);
    let names = &app.tabs[1].table.columns;
    let total = names.iter().position(|c| c.name == "total_rows").unwrap();
    assert_eq!(rows_behind(&mut app, 0, total).len(), 8);
    assert!(app.tabs[0].column_filters.is_empty());
}

#[test]
fn a_greyed_entry_says_why() {
    let mut app = app();
    app.tabs[0].table = sales();
    assert_eq!(why(&app, 0, 0), Some(NoRows::NotAnAnalysis));
    app.open_describe_tab_local();
    assert_eq!(why(&app, 0, 0), None);
    app.tabs[0].table.delete_column(0);
    assert_eq!(why(&app, 0, 3), Some(NoRows::SourceChanged));
    assert_eq!(why(&app, 1, 0), None, "another column's row still works");
    app.tabs.remove(0);
    app.active_tab = 0;
    assert_eq!(why(&app, 1, 0), Some(NoRows::SourceClosed));
    app.show_rows_behind(1, 0);
    let said = app
        .status_message
        .take()
        .expect("the shortcut says why too");
    assert_eq!(said.0, t(NoRows::SourceClosed.key()));
}

/// Counted on the database, the people come from there too: the tab holds one
/// of the rows, and the filter still names everyone behind the figure.
#[test]
fn the_database_names_the_people_behind_its_figures() {
    use octa::db::{DbConnection, DbEngine};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("visits.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE visits AS SELECT * FROM (VALUES
               ('a', DATE '2024-01-05'), ('a', DATE '2024-02-10'),
               ('b', DATE '2024-01-20'), ('c', DATE '2024-02-02')) v(who, \"when\")",
        )
        .unwrap();
    let conn = DbConnection::file(
        "rows-behind-test".into(),
        "test",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    );
    let server = ServerSource {
        conn,
        catalog: None,
        schema: "main".into(),
        table: "visits".into(),
        filter: None,
        derived: Vec::new(),
    };

    let mut app = app();
    app.tabs[0].table = visits();
    app.tabs[0].table.rows.truncate(1);
    let drill = app.drill_source(
        DrillSpec::Cohort {
            who: "who".into(),
            when: "when".into(),
            period: Period::Month,
            cohorts: Vec::new(),
        },
        Some(server),
    );
    let spec = CohortSpec {
        who: 0,
        when: 1,
        period: Period::Month,
        show: Show::Count,
        sum_col: None,
    };
    let cells = octa::data::cohort::collect(&visits(), &spec).unwrap();
    app.open_cohort_result(crate::app::dialogs::cohort::make(cells, false), None, drill);

    app.show_rows_behind(0, 2);
    assert_eq!(app.active_tab, 1, "still looking them up");
    assert!(app.rows_behind_job.is_some());
    app.show_rows_behind(0, 2);
    let said = app.status_message.take().expect("one lookup at a time");
    assert_eq!(said.0, t(NoRows::Busy.key()));

    let ctx = egui::Context::default();
    for _ in 0..1000 {
        app.drain_rows_behind_job(&ctx);
        if app.rows_behind_job.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.status_message.is_none(), "{:?}", app.status_message);
    assert_eq!(app.active_tab, 0);
    let who = |names: &[&str]| names.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(app.tabs[0].column_filters[&0], who(&["a", "b"]));
    let days: Vec<&str> = app.tabs[0]
        .predicate_filters
        .iter()
        .map(|p| p.value.as_str())
        .collect();
    assert_eq!(days, ["2024-01-01", "2024-02-01"]);
}
