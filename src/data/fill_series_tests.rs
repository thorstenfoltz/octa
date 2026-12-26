use std::collections::HashSet;

use super::*;

fn s(v: &str) -> CellValue {
    CellValue::String(v.into())
}

#[test]
fn two_numbers_give_their_step() {
    let g = guess(&[CellValue::Int(1), CellValue::Int(3), CellValue::Null]);
    assert_eq!(
        (g.kind, g.start.as_str(), g.step.as_str()),
        (FillKind::Numbers, "1", "2")
    );
    assert_eq!(values(&g, &[], 4).unwrap(), ["1", "3", "5", "7"]);
}

#[test]
fn one_number_counts_by_one() {
    let g = guess(&[CellValue::Int(10), CellValue::Null]);
    assert_eq!(values(&g, &[], 3).unwrap(), ["10", "11", "12"]);
}

#[test]
fn decimal_and_negative_steps() {
    let spec = FillSpec {
        kind: FillKind::Numbers,
        start: "1.5".into(),
        step: "-0.25".into(),
        ..FillSpec::default()
    };
    assert_eq!(values(&spec, &[], 3).unwrap(), ["1.50", "1.25", "1.00"]);
}

#[test]
fn an_id_counts_on_and_keeps_its_zeros() {
    let g = guess(&[s("INV-0998"), CellValue::Null]);
    assert_eq!(g.kind, FillKind::Counter);
    assert_eq!(
        values(&g, &[], 3).unwrap(),
        ["INV-0998", "INV-0999", "INV-1000"]
    );
    let spec = FillSpec {
        step: "-1".into(),
        start: "A-0001".into(),
        ..g
    };
    assert_eq!(values(&spec, &[], 3), Err(FillError::BelowZero));
}

#[test]
fn month_steps_hold_the_month_end() {
    let spec = FillSpec {
        kind: FillKind::Dates,
        start: "2024-01-31".into(),
        step: "1".into(),
        unit: DateUnit::Month,
        ..FillSpec::default()
    };
    assert_eq!(
        values(&spec, &[], 3).unwrap(),
        ["2024-01-31", "2024-02-29", "2024-03-31"]
    );
}

#[test]
fn workdays_skip_the_weekend() {
    // 2024-11-01 is a Friday.
    let spec = FillSpec {
        kind: FillKind::Dates,
        start: "2024-11-01".into(),
        step: "1".into(),
        unit: DateUnit::Workday,
        ..FillSpec::default()
    };
    assert_eq!(
        values(&spec, &[], 3).unwrap(),
        ["2024-11-01", "2024-11-04", "2024-11-05"]
    );
}

#[test]
fn dates_guess_week_and_month_steps() {
    let g = guess(&[
        CellValue::Date("2024-01-01".into()),
        CellValue::Date("2024-01-15".into()),
    ]);
    assert_eq!(
        (g.kind, g.unit, g.step.as_str()),
        (FillKind::Dates, DateUnit::Week, "2")
    );
    let g = guess(&[
        CellValue::Date("2024-01-31".into()),
        CellValue::Date("2024-04-30".into()),
    ]);
    assert_eq!((g.unit, g.step.as_str()), (DateUnit::Day, "90"));
    let g = guess(&[
        CellValue::Date("2024-01-15".into()),
        CellValue::Date("2025-01-15".into()),
    ]);
    assert_eq!((g.unit, g.step.as_str()), (DateUnit::Year, "1"));
}

#[test]
fn a_timestamp_keeps_its_time() {
    let g = guess(&[CellValue::DateTime("2024-03-01 08:30:00".into())]);
    assert_eq!(
        values(&g, &[], 2).unwrap(),
        ["2024-03-01 08:30:00", "2024-03-02 08:30:00"]
    );
}

/// In the hour an autumn clock change repeats, a cell names its offset. The series
/// goes on by the clock, and the start keeps saying which of the two hours it is.
#[test]
fn a_series_starts_in_the_repeated_autumn_hour() {
    let own = [
        CellValue::DateTime("2024-10-27 02:00:00+01:00".into()),
        CellValue::Null,
    ];
    let g = guess(&own);
    assert_eq!((g.kind, g.unit), (FillKind::Dates, DateUnit::Day));
    let daily = ["2024-10-27 02:00:00+01:00", "2024-10-28 02:00:00"];
    assert_eq!(values(&g, &own, 2).unwrap(), daily);
    // As the dialog writes them: over the start, and into the empty cell below.
    let zoned = "Timestamp(Microsecond, Some(\"Europe/Berlin\"))";
    assert_eq!(CellValue::parse_like(&own[0], daily[0]), own[0]);
    assert_eq!(
        crate::data::convert_value(&s(daily[1]), zoned),
        CellValue::DateTime(daily[1].into())
    );
    // Text that names an offset is no clock reading: the next value would lose it.
    let text = [s(daily[0]), CellValue::Null];
    assert_eq!(values(&g, &text, 2), Err(FillError::BadStart));
}

/// The first value is the start cell itself, so what is left out here is lost.
#[test]
fn a_series_keeps_the_fraction_of_its_start() {
    let own = [CellValue::DateTime("2024-03-01 08:30:00.250".into())];
    assert_eq!(
        values(&guess(&own), &own, 2).unwrap(),
        ["2024-03-01 08:30:00.250", "2024-03-02 08:30:00.250"]
    );
}

#[test]
fn other_text_repeats_its_pattern() {
    let own = [
        s("a"),
        s("b"),
        s("c"),
        CellValue::Null,
        CellValue::Null,
        CellValue::Null,
        CellValue::Null,
    ];
    let g = guess(&own);
    assert_eq!((g.kind, g.pattern), (FillKind::Repeat, 3));
    assert_eq!(
        values(&g, &own, 7).unwrap(),
        ["a", "b", "c", "a", "b", "c", "a"]
    );
    let one = FillSpec { pattern: 1, ..g };
    assert_eq!(values(&one, &own, 2).unwrap(), ["a", "a"]);
}

#[test]
fn targets_follow_the_display_order_and_skip_hidden_rows() {
    let cells: HashSet<(usize, usize)> = [(5, 1), (2, 1), (9, 1), (3, 0)].into_iter().collect();
    // Row 9 is filtered out; display order is 5, 2, 3.
    let t = targets(&HashSet::new(), &cells, &[5, 2, 3]);
    assert_eq!(t, vec![(1, vec![5, 2])]);
    let cols: HashSet<usize> = [0].into_iter().collect();
    assert_eq!(targets(&cols, &cells, &[5, 2, 3]), vec![(0, vec![5, 2, 3])]);
}

fn dates(start: &str, step: &str, unit: DateUnit) -> FillSpec {
    FillSpec {
        kind: FillKind::Dates,
        start: start.into(),
        step: step.into(),
        unit,
        ..FillSpec::default()
    }
}

/// The dialog's preview computes the series on every frame, so a step that
/// runs past the last date chrono can hold used to take Octa down while it
/// was being typed.
#[test]
fn a_step_past_the_last_date_is_an_error_not_a_crash() {
    for unit in DateUnit::ALL {
        for step in ["30000000", "-30000000", "9223372036854775807"] {
            assert_eq!(
                values(&dates("2024-01-01", step, unit), &[], 5),
                Err(FillError::TooFar),
                "{unit:?} by {step}"
            );
        }
    }
}

#[test]
fn a_huge_workday_step_answers_at_once() {
    let started = std::time::Instant::now();
    assert_eq!(
        values(
            &dates("2024-01-01", "1000000000", DateUnit::Workday),
            &[],
            2
        ),
        Err(FillError::TooFar)
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

/// Workdays jump whole weeks; the result must be the day a walk one day at
/// a time reaches, from every weekday, both ways.
#[test]
fn workday_steps_land_where_a_day_by_day_walk_lands() {
    let walk = |mut d: NaiveDate, k: i64| {
        let mut left = k.abs();
        while left > 0 {
            d += Duration::days(k.signum());
            if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
                left -= 1;
            }
        }
        d
    };
    // 2024-11-04 is a Monday.
    let monday = NaiveDate::from_ymd_opt(2024, 11, 4).unwrap();
    for offset in 0..7 {
        let start = monday + Duration::days(offset);
        for step in -12..=12 {
            let spec = dates(&start.to_string(), &step.to_string(), DateUnit::Workday);
            let want: Vec<String> = (0..4)
                .map(|i| {
                    if i == 0 {
                        start
                    } else {
                        (1..=i).fold(start, |d, _| walk(d, step))
                    }
                    .to_string()
                })
                .collect();
            assert_eq!(values(&spec, &[], 4).unwrap(), want, "{start} by {step}");
        }
    }
}

#[test]
fn a_counter_past_the_signed_range_still_counts() {
    let spec = FillSpec {
        kind: FillKind::Counter,
        start: "N-9223372036854775807".into(),
        step: "1".into(),
        ..FillSpec::default()
    };
    assert_eq!(
        values(&spec, &[], 3).unwrap(),
        [
            "N-9223372036854775807",
            "N-9223372036854775808",
            "N-9223372036854775809"
        ]
    );
    let last = FillSpec {
        start: "18446744073709551615".into(),
        ..spec.clone()
    };
    assert_eq!(values(&last, &[], 2), Err(FillError::TooFar));
    let huge = FillSpec {
        start: "1".into(),
        step: "9223372036854775807".into(),
        ..spec
    };
    assert_eq!(values(&huge, &[], 4), Err(FillError::TooFar));
}

/// A 17-digit number is more than a float holds.
#[test]
fn long_numbers_keep_every_digit() {
    let run = |start: &str, step: &str| {
        let spec = FillSpec {
            kind: FillKind::Numbers,
            start: start.into(),
            step: step.into(),
            ..FillSpec::default()
        };
        values(&spec, &[], 3)
    };
    assert_eq!(
        run("9007199254740993", "1").unwrap(),
        ["9007199254740993", "9007199254740994", "9007199254740995"]
    );
    assert_eq!(
        run("12345678901234567.89", "0.01").unwrap()[1],
        "12345678901234567.90"
    );
    assert!(run("nan", "1").is_err());
    assert!(run("1", "inf").is_err());
}
