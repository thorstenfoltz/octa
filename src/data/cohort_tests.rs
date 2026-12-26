use super::*;

fn t(rows: &[(&str, &str, f64)]) -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "who".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "when".into(),
                data_type: "Date32".into(),
            },
            ColumnInfo {
                name: "amount".into(),
                data_type: "Float64".into(),
            },
        ],
        rows: rows
            .iter()
            .map(|(w, d, a)| {
                vec![
                    CellValue::String((*w).into()),
                    CellValue::Date((*d).into()),
                    CellValue::Float(*a),
                ]
            })
            .collect(),
        ..DataTable::empty()
    }
}

fn sample() -> DataTable {
    t(&[
        ("a", "2024-01-05", 10.0),
        ("a", "2024-02-10", 20.0),
        ("b", "2024-01-20", 30.0),
        ("b", "2024-03-01", 40.0),
        ("c", "2024-02-02", 50.0),
    ])
}

fn spec(show: Show) -> CohortSpec {
    CohortSpec {
        who: 0,
        when: 1,
        period: Period::Month,
        show,
        sum_col: Some(2),
    }
}

fn row(w: &DataTable, r: usize) -> Vec<CellValue> {
    (0..w.col_count())
        .map(|c| w.get(r, c).cloned().unwrap())
        .collect()
}

#[test]
fn share_count_and_sum() {
    let w = wide(&collect(&sample(), &spec(Show::Share)).unwrap());
    let names: Vec<&str> = w.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["cohort", "size", "month_0", "month_1", "month_2"]);
    use CellValue::*;
    assert_eq!(
        row(&w, 0),
        [
            String("2024-01".into()),
            Int(2),
            Float(100.0),
            Float(50.0),
            Float(50.0)
        ]
    );
    assert_eq!(
        row(&w, 1),
        [
            String("2024-02".into()),
            Int(1),
            Float(100.0),
            Float(0.0),
            Null
        ]
    );
    let w = wide(&collect(&sample(), &spec(Show::Count)).unwrap());
    assert_eq!(row(&w, 0)[2..], [Int(2), Int(1), Int(1)]);
    assert_eq!(row(&w, 1)[2..], [Int(1), Int(0), Null]);
    let w = wide(&collect(&sample(), &spec(Show::Sum)).unwrap());
    assert_eq!(row(&w, 0)[2..], [Float(40.0), Float(20.0), Float(40.0)]);
    assert_eq!(row(&w, 1)[2..], [Float(50.0), Float(0.0), Null]);
}

#[test]
fn weeks_start_on_monday_across_the_year_end() {
    let d = |s| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
    assert_eq!(Period::Week.start(d("2025-01-01")), d("2024-12-30"));
    assert_eq!(Period::Week.label(d("2024-12-30")), "2025-W01");
    assert_eq!(Period::Week.between(d("2024-12-30"), d("2025-01-06")), 1);
}

#[test]
fn quarters_and_years() {
    let d = |s| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
    assert_eq!(Period::Quarter.start(d("2024-05-17")), d("2024-04-01"));
    assert_eq!(Period::Quarter.label(d("2024-04-01")), "2024-Q2");
    assert_eq!(Period::Quarter.between(d("2024-04-01"), d("2025-01-01")), 3);
    assert_eq!(Period::Year.offset(d("2023-01-01"), 2), d("2025-01-01"));
}

#[test]
fn rows_without_who_or_date_are_skipped_and_counted() {
    let mut tb = sample();
    tb.rows.push(vec![
        CellValue::String("".into()),
        CellValue::Date("2024-01-01".into()),
        CellValue::Float(1.0),
    ]);
    tb.rows.push(vec![
        CellValue::String("d".into()),
        CellValue::String("soon".into()),
        CellValue::Float(1.0),
    ]);
    assert_eq!(collect(&tb, &spec(Show::Count)).unwrap().skipped, 2);
}

#[test]
fn the_long_form_has_one_row_per_filled_cell() {
    let w = wide(&collect(&sample(), &spec(Show::Count)).unwrap());
    let l = long_from_wide(&w);
    assert_eq!(l.row_count(), 5);
    assert_eq!(
        l.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["cohort", "period", "value"]
    );
}

#[test]
fn no_usable_rows_is_an_error() {
    assert_eq!(
        collect(&t(&[]), &spec(Show::Count)).err(),
        Some(CohortError::NoRows)
    );
    let s = CohortSpec {
        sum_col: None,
        ..spec(Show::Sum)
    };
    assert_eq!(collect(&sample(), &s).err(), Some(CohortError::NoSumColumn));
}

/// Every count in the table is the number of people `people` names for it.
#[test]
fn the_people_behind_a_cell_are_as_many_as_it_counts() {
    let table = sample();
    for period in Period::ALL {
        let spec = CohortSpec {
            period,
            ..spec(Show::Count)
        };
        let cells = collect(&table, &spec).unwrap();
        for (&cohort, &size) in &cells.sizes {
            assert_eq!(
                people(&table, &spec, cohort, cohort).len() as i64,
                size,
                "{period:?} {cohort} size"
            );
            for k in 0..=period.between(cohort, cells.last) {
                let at = period.offset(cohort, k);
                let count = cells.values.get(&(cohort, at)).copied().unwrap_or(0.0);
                let who = people(&table, &spec, cohort, at);
                assert_eq!(who.len() as f64, count, "{period:?} {cohort} {at}");
            }
        }
    }
    let jan = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let mar = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    assert_eq!(
        people(&table, &spec(Show::Count), jan, mar),
        HashSet::from(["b".to_string()])
    );
}

/// A made-up date among real ones asks for millions of columns: said before
/// the table is made, and refused only when the memory does not hold it.
#[test]
fn a_large_table_is_named_and_refused_only_without_room() {
    let mut table = sample();
    table.rows[0][1] = CellValue::Date("9999-12-31".into());
    let by = |period| {
        let spec = CohortSpec {
            period,
            ..spec(Show::Count)
        };
        collect(&table, &spec).unwrap()
    };
    let day = by(Period::Day);
    let said = day.size_note_with(ONCE, None).unwrap().unwrap();
    for part in ["2024-01-20", "9999-12-31", "2,913,155", "GB"] {
        assert!(said.contains(part), "{part} in {said}");
    }
    // 1.1 GB: with 5 GB free the table fits, and its MCP answer does not.
    let free = Some(5_000_000_000);
    assert_eq!(day.size_note_with(ONCE, free), Ok(Some(said)));
    let refused = day.size_note_with(AS_ANSWER, free).unwrap_err();
    for part in ["9999-12-31", "6.4 GB", "does not have that much"] {
        assert!(refused.contains(part), "{part} in {refused}");
    }
    // Many columns alone are no reason to ask.
    let month = by(Period::Month);
    assert_eq!(month.size_note_with(ONCE, None), Ok(None));
    assert_eq!(wide(&month).col_count(), 95_714);
}

/// Every cell is what its own period says, the ones without a value included.
#[test]
fn each_cell_holds_its_own_period() {
    for period in Period::ALL {
        for show in Show::ALL {
            let cells = collect(
                &sample(),
                &CohortSpec {
                    period,
                    ..spec(show)
                },
            )
            .unwrap();
            let table = wide(&cells);
            for (r, (cohort, size)) in cells.sizes.iter().enumerate() {
                for k in 0..cells.periods() {
                    let at = period.offset(*cohort, k);
                    let v = cells.values.get(&(*cohort, at)).copied().unwrap_or(0.0);
                    let want = match show {
                        _ if at > cells.last => CellValue::Null,
                        Show::Share => CellValue::Float((v / *size as f64 * 1000.0).round() / 10.0),
                        Show::Count => CellValue::Int(v as i64),
                        Show::Sum => CellValue::Float(v),
                    };
                    assert_eq!(
                        table.get(r, 2 + k as usize),
                        Some(&want),
                        "{period:?} {show:?}"
                    );
                }
            }
        }
    }
}
