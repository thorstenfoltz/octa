//! Split a series over time into its trend, its repeating pattern and the
//! rest, so a spike can be told from "every December".
//!
//! The classical additive decomposition: the trend is a moving average one
//! season long (centred, so the first and last half season have none), the
//! pattern is the average of what is left at each position of the season,
//! and the rest is what neither explains. The season length is read from the
//! spacing of the x values exactly as the forecast reads it (24 for hourly,
//! 7 for daily, 52 for weekly, 12 for monthly, 4 for quarterly), and a
//! point's place in it from its time ([`crate::data::even_series`]).
//! Pure; the chart, `--seasonality` and the `seasonality` MCP tool share it.

use crate::data::chart::XAxisKind;
use crate::data::even_series::{centred_average, even_series, pattern};
use crate::data::forecast::{ForecastError, spacing, x_column};
use crate::data::{CellValue, ColumnInfo, DataTable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeasonalityError {
    /// Fewer than four points.
    TooShort,
    /// The points are not evenly spaced; bucket them first.
    Uneven,
    /// The spacing names no season (yearly or plain numbers) and none was given.
    NoSeason,
    /// Fewer than two full seasons of this many points.
    TooFewSeasons(usize),
}

impl SeasonalityError {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::TooShort => "seasonality.err_too_short",
            Self::Uneven => "seasonality.err_uneven",
            Self::NoSeason => "seasonality.err_no_season",
            Self::TooFewSeasons(_) => "seasonality.err_too_few",
        }
    }

    /// The message in the active language.
    pub fn message(self) -> String {
        let text = crate::i18n::t(self.i18n_key());
        match self {
            Self::TooFewSeasons(m) => text.replace("{season}", &m.to_string()),
            _ => text,
        }
    }
}

impl From<ForecastError> for SeasonalityError {
    fn from(e: ForecastError) -> Self {
        match e {
            ForecastError::TooShort => Self::TooShort,
            ForecastError::Uneven => Self::Uneven,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decomposition {
    /// The points in time order: `[x, value]`.
    pub points: Vec<[f64; 2]>,
    /// `None` for the first and last half season, where the average has no
    /// full season around the point.
    pub trend: Vec<Option<f64>>,
    /// The repeating pattern at each point; sums to zero over one season.
    pub seasonal: Vec<f64>,
    /// Value minus trend minus pattern; `None` where the trend is.
    pub rest: Vec<Option<f64>>,
    /// Season length in points.
    pub season: usize,
    /// How much of the movement around the trend the pattern explains,
    /// 0 (none) to 1 (all of it). `None` with fewer than three seasons, too
    /// little to tell a pattern from chance.
    pub strength: Option<f64>,
}

pub fn decompose(
    points: &[[f64; 2]],
    kind: XAxisKind,
    season_override: Option<usize>,
) -> Result<Decomposition, SeasonalityError> {
    let mut points = points.to_vec();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let xs: Vec<f64> = points.iter().map(|p| p[0]).collect();
    let sp = spacing(&xs, kind)?;
    let m = season_override.unwrap_or(sp.season);
    if m < 2 {
        return Err(SeasonalityError::NoSeason);
    }
    let even = even_series(&points, kind, &sp, m).ok_or(SeasonalityError::Uneven)?;
    if even.y.len() < 2 * m {
        return Err(SeasonalityError::TooFewSeasons(m));
    }
    let on_grid = centred_average(&even.y, m);
    let pattern = pattern(&even.y, &on_grid, &even.seen, m);

    // Back from the grid to the points there are.
    let trend: Vec<Option<f64>> = even.places.iter().map(|&at| on_grid[at]).collect();
    let seasonal: Vec<f64> = even.places.iter().map(|&at| pattern[at % m]).collect();
    let rest: Vec<Option<f64>> = (0..points.len())
        .map(|i| trend[i].map(|t| points[i][1] - t - seasonal[i]))
        .collect();
    let strength = strength(&rest, &seasonal, m);

    Ok(Decomposition {
        points,
        trend,
        seasonal,
        rest,
        season: m,
        strength,
    })
}

/// The share of the movement around the trend that the pattern explains, each
/// side counted per free value: the pattern spends one value per place of the
/// season, and without that pure noise got 0.5 to 0.8 from two and a half
/// seasons, and 1.0 from two. `None` until every place was seen twice, which
/// takes three seasons.
fn strength(rest: &[Option<f64>], seasonal: &[f64], m: usize) -> Option<f64> {
    let left: Vec<f64> = rest.iter().flatten().copied().collect();
    let n = left.len();
    if n < 2 * m {
        return None;
    }
    let around: Vec<f64> = rest
        .iter()
        .zip(seasonal)
        .filter_map(|(r, s)| r.map(|r| r + s))
        .collect();
    let mean = around.iter().sum::<f64>() / n as f64;
    let all = around.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
    let unexplained = left.iter().map(|v| v * v).sum::<f64>() / (n - m) as f64;
    Some(if all > 0.0 {
        (1.0 - unexplained / all).clamp(0.0, 1.0)
    } else {
        0.0
    })
}

/// One row per point: `x, value, trend, seasonal, rest`.
pub fn decomposition_table(d: &Decomposition, kind: XAxisKind) -> DataTable {
    let (x_type, x_cell) = x_column(kind);
    let mut t = DataTable::empty();
    t.columns = std::iter::once(("x", x_type))
        .chain(["value", "trend", "seasonal", "rest"].map(|n| (n, "Float64")))
        .map(|(n, ty)| ColumnInfo {
            name: n.into(),
            data_type: ty.into(),
        })
        .collect();
    let r = |v: f64| CellValue::Float((v * 1000.0).round() / 1000.0);
    let opt = |v: Option<f64>| v.map_or(CellValue::Null, r);
    t.rows = (0..d.points.len())
        .map(|i| {
            vec![
                x_cell(d.points[i][0]),
                CellValue::Float(d.points[i][1]),
                opt(d.trend[i]),
                r(d.seasonal[i]),
                opt(d.rest[i]),
            ]
        })
        .collect();
    t
}

#[cfg(test)]
#[path = "seasonality_tests.rs"]
mod tests;
