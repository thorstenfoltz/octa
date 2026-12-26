//! A series over time laid onto its even grid, so that its place in the
//! season comes from the time and not from the row number.
//!
//! Seasonality and the forecast took row `i` for place `i % season`. One
//! missing month moved every later December to November's place, and half the
//! December peak went into the rest. Here a missing point leaves its place
//! empty (and is filled in from trend and pattern, so the averages stay
//! right), and two points in one place, the hour a clock change repeats,
//! share it.

use crate::data::chart::XAxisKind;
use crate::data::forecast::{Spacing, moment};
use chrono::Datelike;

/// Rounds of filling the empty places from the trend and pattern found with
/// them filled. Each shrinks what is left of the first guess to about one
/// season-length-th of it.
const FILL_ROUNDS: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct EvenSeries {
    /// The value at each place, the filled ones included.
    pub y: Vec<f64>,
    /// Whether the place held a point.
    pub seen: Vec<bool>,
    /// The place of each point.
    pub places: Vec<usize>,
}

/// `points` (sorted by x) on their grid, for a season of `m` places (0 or 1:
/// none). `None` when more places would be empty than filled: that is no even
/// series any more.
pub fn even_series(
    points: &[[f64; 2]],
    kind: XAxisKind,
    sp: &Spacing,
    m: usize,
) -> Option<EvenSeries> {
    let places = by_calendar(points, kind, sp).unwrap_or_else(|| by_gaps(points, sp));
    let len = places.last()? + 1;
    if len > 2 * points.len() {
        return None;
    }
    let mut sums = vec![(0.0, 0usize); len];
    for (p, place) in points.iter().zip(&places) {
        sums[*place].0 += p[1];
        sums[*place].1 += 1;
    }
    let seen: Vec<bool> = sums.iter().map(|(_, n)| *n > 0).collect();
    let mut y: Vec<f64> = sums.iter().map(|(s, n)| s / (*n).max(1) as f64).collect();
    if seen.contains(&false) {
        straight_between(&mut y, &seen);
        if m >= 2 && len >= 2 * m {
            for _ in 0..FILL_ROUNDS {
                let trend = centred_average(&y, m);
                let pattern = pattern(&y, &trend, &seen, m);
                let trend = to_the_ends(&trend);
                for i in (0..len).filter(|i| !seen[*i]) {
                    y[i] = trend[i] + pattern[i % m];
                }
            }
        }
    }
    Some(EvenSeries { y, seen, places })
}

/// Places counted in months, for a series that steps by them: a month has 28
/// to 31 days, so counting days drifts. `None` without a calendar, and for
/// points that share a month (every four weeks).
fn by_calendar(points: &[[f64; 2]], kind: XAxisKind, sp: &Spacing) -> Option<Vec<usize>> {
    let step = sp.months?;
    let months: Vec<i64> = points
        .iter()
        .map(|p| moment(p[0], kind).map(|d| i64::from(d.year()) * 12 + i64::from(d.month0())))
        .collect::<Option<_>>()?;
    let first = *months.first()?;
    let places: Vec<usize> = months
        .iter()
        .map(|month| ((month - first) as f64 / f64::from(step)).round() as usize)
        .collect();
    places.windows(2).all(|w| w[0] < w[1]).then_some(places)
}

/// Places counted gap by gap, so small unevenness never adds up.
fn by_gaps(points: &[[f64; 2]], sp: &Spacing) -> Vec<usize> {
    let mut at = 0usize;
    std::iter::once(0)
        .chain(points.windows(2).map(|w| {
            let steps = ((w[1][0] - w[0][0]) / sp.step).round();
            at = at.saturating_add(steps as usize);
            at
        }))
        .collect()
}

/// Fill the empty places on a straight line between their neighbours. The
/// first and last place are never empty.
fn straight_between(y: &mut [f64], seen: &[bool]) {
    let mut before = 0;
    for i in 1..y.len() {
        if !seen[i] {
            continue;
        }
        let (from, to) = (y[before], y[i]);
        let steps = (i - before) as f64;
        for (k, gap) in y[before + 1..i].iter_mut().enumerate() {
            *gap = from + (to - from) * (k + 1) as f64 / steps;
        }
        before = i;
    }
}

/// Centred moving average over one season, `None` for the first and last half
/// season. An even season has no middle point, so its two end points count
/// half each.
pub fn centred_average(y: &[f64], m: usize) -> Vec<Option<f64>> {
    let (n, half) = (y.len(), m / 2);
    (0..n)
        .map(|i| {
            if i < half || i + half >= n {
                return None;
            }
            let window = &y[i - half..=i + half];
            Some(if m % 2 == 1 {
                window.iter().sum::<f64>() / m as f64
            } else {
                let ends = (window[0] + window[m]) / 2.0;
                (window[1..m].iter().sum::<f64>() + ends) / m as f64
            })
        })
        .collect()
}

/// What is left of each place of the season on average over the points really
/// there, shifted so one season sums to zero.
pub fn pattern(y: &[f64], trend: &[Option<f64>], seen: &[bool], m: usize) -> Vec<f64> {
    let mut sums = vec![(0.0, 0usize); m];
    for (i, t) in trend.iter().enumerate() {
        if let (Some(t), true) = (t, seen[i]) {
            sums[i % m].0 += y[i] - t;
            sums[i % m].1 += 1;
        }
    }
    let mut pattern: Vec<f64> = sums.iter().map(|(s, n)| s / (*n).max(1) as f64).collect();
    let mean = pattern.iter().sum::<f64>() / m as f64;
    pattern.iter_mut().for_each(|p| *p -= mean);
    pattern
}

/// `trend` carried on to both ends at its own average slope.
fn to_the_ends(trend: &[Option<f64>]) -> Vec<f64> {
    let first = trend.iter().position(Option::is_some).unwrap_or(0);
    let last = trend.iter().rposition(Option::is_some).unwrap_or(0);
    let (from, to) = (
        trend[first].unwrap_or_default(),
        trend[last].unwrap_or_default(),
    );
    let slope = (to - from) / (last - first).max(1) as f64;
    trend
        .iter()
        .enumerate()
        .map(|(i, t)| match t {
            Some(t) => *t,
            None if i < first => from - slope * (first - i) as f64,
            None => to + slope * (i - last) as f64,
        })
        .collect()
}

#[cfg(test)]
#[path = "even_series_tests.rs"]
mod tests;
