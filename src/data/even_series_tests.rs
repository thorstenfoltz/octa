use super::*;
use crate::data::forecast::spacing;

fn on_grid(points: &[[f64; 2]], kind: XAxisKind, m: usize) -> Option<EvenSeries> {
    let xs: Vec<f64> = points.iter().map(|p| p[0]).collect();
    even_series(points, kind, &spacing(&xs, kind).unwrap(), m)
}

#[test]
fn a_full_series_stays_as_it_is() {
    let points: Vec<[f64; 2]> = (0..10).map(|i| [i as f64, (i * i) as f64]).collect();
    let even = on_grid(&points, XAxisKind::Numeric, 0).unwrap();
    assert_eq!(even.y, points.iter().map(|p| p[1]).collect::<Vec<_>>());
    assert_eq!(even.places, (0..10).collect::<Vec<_>>());
    assert!(even.seen.iter().all(|s| *s));
}

#[test]
fn a_missing_point_leaves_its_place_empty_and_is_filled_in_between() {
    let points: Vec<[f64; 2]> = (0..30)
        .filter(|i| *i != 11)
        .map(|i| [i as f64, 2.0 * i as f64])
        .collect();
    let even = on_grid(&points, XAxisKind::Numeric, 0).unwrap();
    assert_eq!(even.places[10..13], [10, 12, 13]);
    assert!(!even.seen[11] && even.seen[12]);
    assert_eq!(even.y[11], 22.0);
}

/// Month firsts are 28 to 31 days apart; counted in days the places drift.
#[test]
fn months_are_counted_as_months() {
    let day = |m: u32| {
        let first = chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let epoch = chrono::NaiveDate::default();
        ((first + chrono::Months::new(m)) - epoch).num_days() as f64
    };
    let points: Vec<[f64; 2]> = (0..120)
        .filter(|m| *m != 50)
        .map(|m| [day(m), f64::from(m)])
        .collect();
    let even = on_grid(&points, XAxisKind::Date, 12).unwrap();
    assert_eq!(even.places.last(), Some(&119));
    assert!((even.y[50] - 50.0).abs() < 0.01, "{}", even.y[50]);
}

/// The hour that runs twice has one place, and the hour after it the next.
#[test]
fn two_points_at_one_time_share_a_place() {
    let hour = 3600.0;
    let mut points: Vec<[f64; 2]> = (0..48).map(|i| [f64::from(i) * hour, 1.0]).collect();
    points.insert(3, [2.0 * hour, 3.0]);
    let even = on_grid(&points, XAxisKind::DateTime, 0).unwrap();
    assert_eq!(even.places[1..5], [1, 2, 2, 3]);
    assert_eq!((even.y.len(), even.y[2]), (48, 2.0));
}
