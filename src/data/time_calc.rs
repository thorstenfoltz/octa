//! Pure date / time / duration column calculations.
//!
//! Backs the "Date/Time calculation" dialog (`src/app/dialogs/time_calc.rs`),
//! which materialises a new column by running one [`TimeCalcOp`] over each
//! row. Kept egui-free so it's integration-testable.
//!
//! Date / datetime cells are stored as canonical ISO strings
//! (`CellValue::Date` = `YYYY-MM-DD`, `CellValue::DateTime` =
//! `YYYY-MM-DD HH:MM:SS[.f]`). Parsing also accepts the non-ISO layouts
//! understood by [`crate::data::date_infer`] so string columns that haven't
//! been promoted still work.

use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc,
};
use chrono_tz::Tz;

use crate::data::CellValue;
use crate::data::date_infer::{DateLayout, DateTimeLayout};
use crate::data::decimal::Exact;
use crate::data::times::{NANOS_PER_DAY, NANOS_PER_SEC, TimeKind};

/// A unit of time. Used both for durations (differences, conversions) and for
/// the amount in an add/subtract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeUnit {
    Milliseconds,
    Seconds,
    Minutes,
    Hours,
    Days,
    Months,
    Years,
}

impl TimeUnit {
    pub fn label(self) -> &'static str {
        match self {
            TimeUnit::Milliseconds => "Milliseconds",
            TimeUnit::Seconds => "Seconds",
            TimeUnit::Minutes => "Minutes",
            TimeUnit::Hours => "Hours",
            TimeUnit::Days => "Days",
            TimeUnit::Months => "Months",
            TimeUnit::Years => "Years",
        }
    }

    /// Translated display name for the active UI language. `label()` stays as
    /// the English `&'static str` for non-UI uses.
    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            TimeUnit::Milliseconds => "time_unit.ms",
            TimeUnit::Seconds => "time_unit.sec",
            TimeUnit::Minutes => "time_unit.min",
            TimeUnit::Hours => "time_unit.hour",
            TimeUnit::Days => "time_unit.day",
            TimeUnit::Months => "time_unit.month",
            TimeUnit::Years => "time_unit.year",
        })
    }

    /// Fixed-length units convertible to a millisecond factor. Months / Years
    /// have no fixed length, so they return `None` and are excluded from
    /// duration conversion.
    fn to_millis(self) -> Option<f64> {
        Some(match self {
            TimeUnit::Milliseconds => 1.0,
            TimeUnit::Seconds => 1_000.0,
            TimeUnit::Minutes => 60_000.0,
            TimeUnit::Hours => 3_600_000.0,
            TimeUnit::Days => 86_400_000.0,
            TimeUnit::Months | TimeUnit::Years => return None,
        })
    }

    fn to_nanos(self) -> Option<i64> {
        self.to_millis().map(|ms| ms as i64 * 1_000_000)
    }
}

/// A single date / time component to pull out of a date column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateComponent {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
    /// ISO weekday, 1 = Monday .. 7 = Sunday.
    Weekday,
}

impl DateComponent {
    pub fn label(self) -> &'static str {
        match self {
            DateComponent::Year => "Year",
            DateComponent::Month => "Month",
            DateComponent::Day => "Day",
            DateComponent::Hour => "Hour",
            DateComponent::Minute => "Minute",
            DateComponent::Second => "Second",
            DateComponent::Weekday => "Weekday (1=Mon..7=Sun)",
        }
    }

    /// Translated display name for the active UI language. `label()` stays as
    /// the English `&'static str` for non-UI uses.
    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            DateComponent::Year => "date_component.year",
            DateComponent::Month => "date_component.month",
            DateComponent::Day => "date_component.day",
            DateComponent::Hour => "date_component.hour",
            DateComponent::Minute => "date_component.minute",
            DateComponent::Second => "date_component.second",
            DateComponent::Weekday => "date_component.weekday",
        })
    }
}

/// Epoch precision for Unix-timestamp conversion (`TimeCalcOp::UnixConvert`).
/// The epoch is 1970-01-01 00:00:00 UTC, interpreted without a timezone
/// (matching how the rest of this module treats naive datetimes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixUnit {
    Seconds,
    Milliseconds,
    Microseconds,
    Nanoseconds,
}

impl UnixUnit {
    pub fn label(self) -> &'static str {
        match self {
            UnixUnit::Seconds => "Seconds",
            UnixUnit::Milliseconds => "Milliseconds",
            UnixUnit::Microseconds => "Microseconds",
            UnixUnit::Nanoseconds => "Nanoseconds",
        }
    }

    /// Translated display name for the active UI language. Reuses the shared
    /// `time_unit.*` keys, adding `us` / `ns` for the sub-millisecond units.
    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            UnixUnit::Seconds => "time_unit.sec",
            UnixUnit::Milliseconds => "time_unit.ms",
            UnixUnit::Microseconds => "time_unit.us",
            UnixUnit::Nanoseconds => "time_unit.ns",
        })
    }

    /// Nanoseconds in one unit of this precision.
    fn factor_nanos(self) -> i128 {
        match self {
            UnixUnit::Seconds => 1_000_000_000,
            UnixUnit::Milliseconds => 1_000_000,
            UnixUnit::Microseconds => 1_000,
            UnixUnit::Nanoseconds => 1,
        }
    }
}

/// Direction for Unix-timestamp conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixDirection {
    /// Numeric epoch value -> date/time.
    ToDateTime,
    /// Date/time -> numeric epoch value.
    FromDateTime,
}

/// Outcome of converting one cell between timezones.
///
/// `Ambiguous` and `NotADateTime` are deliberately distinct. The column helper
/// counts only the former: "this cell is not a date" is not a daylight-saving
/// problem and must not inflate the ambiguity figure the dialog reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TzOutcome {
    Converted(NaiveDateTime),
    /// A local time that either happens twice (the autumn overlap) or never
    /// (the spring-forward gap). There is no single right answer, so refuse.
    Ambiguous,
    NotADateTime,
}

/// Read `v` as wall-clock time in `from`, and express that same instant as
/// wall-clock time in `to`.
///
/// Octa datetimes carry no zone (`Timestamp(Microsecond, None)`), which is why
/// `from` has to be supplied rather than detected.
pub fn convert_cell_timezone(v: &CellValue, from: Tz, to: Tz) -> TzOutcome {
    if let CellValue::DateTime(s) | CellValue::String(s) = v
        && let Some((utc, _)) = crate::data::date_infer::zoned_moment(s)
    {
        // It names its own offset, so nothing has to be assumed or refused.
        return TzOutcome::Converted(to.from_utc_datetime(&utc).naive_local());
    }
    let Some((naive, _had_time)) = cell_to_datetime(v) else {
        return TzOutcome::NotADateTime;
    };
    match from.from_local_datetime(&naive) {
        LocalResult::Single(dt) => TzOutcome::Converted(dt.with_timezone(&to).naive_local()),
        LocalResult::Ambiguous(_, _) | LocalResult::None => TzOutcome::Ambiguous,
    }
}

/// Convert a whole column between zones, reporting how many cells were
/// DST-ambiguous and therefore left empty.
///
/// This exists separately from `evaluate_cell` because that function's
/// `Option<CellValue>` return cannot distinguish "ambiguous instant" from "not
/// a datetime", and the dialog has to report the first honestly rather than
/// folding it into a generic skipped-rows count.
pub fn convert_timezone_column(values: &[CellValue], from: Tz, to: Tz) -> (Vec<CellValue>, usize) {
    let mut ambiguous = 0usize;
    let out = values
        .iter()
        .map(|v| match convert_cell_timezone(v, from, to) {
            TzOutcome::Converted(dt) => CellValue::DateTime(format_datetime(dt)),
            TzOutcome::Ambiguous => {
                ambiguous += 1;
                CellValue::Null
            }
            TzOutcome::NotADateTime => CellValue::Null,
        })
        .collect();
    (out, ambiguous)
}

/// Today's date on this machine as a cell, for calculations against the
/// current date such as an age.
pub fn today_cell() -> CellValue {
    CellValue::Date(
        chrono::Local::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string(),
    )
}

/// The calculation to run per row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimeCalcOp {
    /// `second - first`, expressed in `unit`. Needs two date/datetime cells.
    Difference { unit: TimeUnit },
    /// Shift a date/datetime by `amount` (may be negative) of `unit`.
    AddSubtract { unit: TimeUnit, amount: i64 },
    /// Reinterpret a numeric duration from `from` units into `to` units.
    ConvertDuration { from: TimeUnit, to: TimeUnit },
    /// Pull one component out of a date/datetime.
    Extract { component: DateComponent },
    /// Convert between a Unix epoch timestamp and a date/datetime, in either
    /// direction, at the chosen epoch precision.
    UnixConvert {
        direction: UnixDirection,
        unit: UnixUnit,
    },
    /// Reinterpret a naive datetime as wall-clock time in `from` and express it
    /// as wall-clock time in `to`. DST-ambiguous instants yield no value.
    ConvertTimezone { from: Tz, to: Tz },
    /// `second - first` as a Duration, for two times or two dates/datetimes.
    /// With `next_day`, an end time before the start time is on the next day
    /// (a night shift from 22:00 to 06:00 lasts 8 hours).
    DurationBetween { next_day: bool },
    /// Add a Duration to a time (wrapping at midnight) or a date/datetime:
    /// `amount` nanoseconds, or the second column's Duration when `None`.
    AddDuration { amount: Option<i64> },
    /// A Duration as a number of `unit`.
    DurationToNumber { unit: TimeUnit },
    /// A number of `unit` as a Duration.
    NumberToDuration { unit: TimeUnit },
}

impl TimeCalcOp {
    /// Whether this op consumes a second input column.
    pub fn needs_second_input(self) -> bool {
        matches!(
            self,
            TimeCalcOp::Difference { .. }
                | TimeCalcOp::DurationBetween { .. }
                | TimeCalcOp::AddDuration { amount: None }
        )
    }
}

/// Arrow-style column type string for the result of `op`. For `AddSubtract`
/// the type depends on the row (date vs datetime), so the caller refines it
/// from the produced values; this returns a sensible default.
pub fn result_type_name(op: TimeCalcOp) -> &'static str {
    match op {
        TimeCalcOp::Difference { .. }
        | TimeCalcOp::ConvertDuration { .. }
        | TimeCalcOp::DurationToNumber { .. } => "Float64",
        TimeCalcOp::Extract { .. } => "Int64",
        TimeCalcOp::DurationBetween { .. } | TimeCalcOp::NumberToDuration { .. } => {
            "Duration(Microsecond)"
        }
        TimeCalcOp::ConvertTimezone { .. } | TimeCalcOp::AddDuration { .. } => {
            "Timestamp(Microsecond, None)"
        }
        TimeCalcOp::AddSubtract { unit, .. } => {
            if is_time_unit(unit) {
                "Timestamp(Microsecond, None)"
            } else {
                "Date32"
            }
        }
        TimeCalcOp::UnixConvert { direction, .. } => match direction {
            UnixDirection::ToDateTime => "Timestamp(Microsecond, None)",
            UnixDirection::FromDateTime => "Int64",
        },
    }
}

/// Arrow type string matching a produced cell, so the column type can be set
/// precisely after the values are computed.
pub fn cell_arrow_type(v: &CellValue) -> &'static str {
    match v {
        CellValue::Date(_) => "Date32",
        CellValue::DateTime(_) => "Timestamp(Microsecond, None)",
        CellValue::Int(_) => "Int64",
        CellValue::Float(_) => "Float64",
        CellValue::Time(ns) => TimeKind::Time.data_type(ns % 1_000 != 0),
        CellValue::Duration(ns) => TimeKind::Duration.data_type(ns % 1_000 != 0),
        _ => "Utf8",
    }
}

/// Run `op` on one row. `a` is the primary input; `b` is the second input for
/// `Difference`. Returns `None` for any cell that can't be interpreted (e.g. a
/// non-date in a date op), so the caller can count and report skipped rows.
pub fn evaluate_cell(op: TimeCalcOp, a: &CellValue, b: Option<&CellValue>) -> Option<CellValue> {
    match op {
        // Both `Ambiguous` and `NotADateTime` collapse to `None` here, which is
        // this function's "no value for this row" contract. Callers that need
        // the ambiguity count separately use `convert_timezone_column`.
        TimeCalcOp::ConvertTimezone { from, to } => match convert_cell_timezone(a, from, to) {
            TzOutcome::Converted(dt) => Some(CellValue::DateTime(format_datetime(dt))),
            TzOutcome::Ambiguous | TzOutcome::NotADateTime => None,
        },
        TimeCalcOp::Difference { unit } => {
            if let (Some(start), Some(end)) = (cell_time(a), b.and_then(cell_time)) {
                return Some(CellValue::Float(
                    (end - start) as f64 / unit.to_nanos()? as f64,
                ));
            }
            let (start, end) = cells_to_datetimes(a, b?)?;
            Some(CellValue::Float(datetime_diff(start, end, unit)))
        }
        TimeCalcOp::DurationBetween { next_day } => {
            if let (Some(start), Some(end)) = (cell_time(a), b.and_then(cell_time)) {
                let ns = end - start;
                let ns = if next_day && ns < 0 {
                    ns + NANOS_PER_DAY
                } else {
                    ns
                };
                return Some(CellValue::Duration(ns));
            }
            let (start, end) = cells_to_datetimes(a, b?)?;
            (end - start).num_nanoseconds().map(CellValue::Duration)
        }
        TimeCalcOp::AddDuration { amount } => {
            let d = match amount {
                Some(ns) => ns,
                None => cell_duration(b?)?,
            };
            if let Some(t) = cell_time(a) {
                let wrapped = t + d.rem_euclid(NANOS_PER_DAY);
                return Some(CellValue::Time(wrapped.rem_euclid(NANOS_PER_DAY)));
            }
            let (dt, _) = cell_to_datetime(a)?;
            let moved = dt.checked_add_signed(Duration::nanoseconds(d))?;
            Some(CellValue::DateTime(format_datetime(moved)))
        }
        TimeCalcOp::DurationToNumber { unit } => Some(CellValue::Float(
            cell_duration(a)? as f64 / unit.to_nanos()? as f64,
        )),
        TimeCalcOp::NumberToDuration { unit } => {
            let per = unit.to_nanos()?;
            let ns = match a {
                CellValue::Int(i) => i.checked_mul(per)?,
                _ => {
                    let ns = (cell_to_f64(a)? * per as f64).round();
                    (ns.is_finite() && ns.abs() < i64::MAX as f64).then_some(ns as i64)?
                }
            };
            Some(CellValue::Duration(ns))
        }
        TimeCalcOp::AddSubtract { unit, amount } => {
            let (dt, had_time) = cell_to_datetime(a)?;
            let shifted = shift_datetime(dt, unit, amount)?;
            if had_time || is_time_unit(unit) {
                Some(CellValue::DateTime(format_datetime(shifted)))
            } else {
                Some(CellValue::Date(
                    shifted.date().format("%Y-%m-%d").to_string(),
                ))
            }
        }
        TimeCalcOp::ConvertDuration { from, to } => {
            let value = cell_to_f64(a)?;
            let millis = value * from.to_millis()?;
            Some(CellValue::Float(millis / to.to_millis()?))
        }
        TimeCalcOp::Extract { component } => {
            if let Some(t) = cell_time(a) {
                let secs = t / NANOS_PER_SEC;
                return match component {
                    DateComponent::Hour => Some(CellValue::Int(secs / 3_600)),
                    DateComponent::Minute => Some(CellValue::Int(secs / 60 % 60)),
                    DateComponent::Second => Some(CellValue::Int(secs % 60)),
                    _ => None,
                };
            }
            let (dt, _) = cell_to_datetime(a)?;
            Some(CellValue::Int(extract_component(dt, component)))
        }
        TimeCalcOp::UnixConvert { direction, unit } => match direction {
            UnixDirection::ToDateTime => {
                let total_nanos = cell_to_epoch(a, unit)?;
                let secs = i64::try_from(total_nanos.div_euclid(1_000_000_000)).ok()?;
                let nanos = total_nanos.rem_euclid(1_000_000_000) as u32;
                let dt = DateTime::<Utc>::from_timestamp(secs, nanos)?.naive_utc();
                Some(CellValue::DateTime(format_datetime(dt)))
            }
            UnixDirection::FromDateTime => {
                let (dt, _) = cell_to_datetime(a)?;
                let utc = dt.and_utc();
                let value = match unit {
                    UnixUnit::Seconds => utc.timestamp(),
                    UnixUnit::Milliseconds => utc.timestamp_millis(),
                    UnixUnit::Microseconds => utc.timestamp_micros(),
                    UnixUnit::Nanoseconds => utc.timestamp_nanos_opt()?,
                };
                Some(CellValue::Int(value))
            }
        },
    }
}

/// Interpret a numeric cell as a Unix epoch value in `unit`, returning the
/// total nanoseconds since the epoch. Accepts integers, floats (fractional
/// epoch values), and numeric strings. Integer inputs go through `i128` so a
/// nanosecond epoch (~1.7e18) keeps full precision an `f64` would lose.
///
/// `Date` / `DateTime` cells are accepted too: a source can carry an epoch
/// column already typed as `Timestamp(...)` while the cell still holds the
/// raw number as text, so we parse their string content rather than rejecting
/// them. A genuinely formatted date string (non-numeric) fails the parse and
/// is skipped, which is correct - it isn't an epoch number.
fn cell_to_epoch(v: &CellValue, unit: UnixUnit) -> Option<i128> {
    // By the digits the value shows: 1700000000.123 as a double times a
    // thousand million is .122999808 seconds. NaN and infinity have none.
    let value = match v {
        CellValue::Int(i) => Exact::from_raw(i128::from(*i), 0),
        CellValue::Float(f) => Exact::of_f64(*f)?,
        CellValue::String(s) | CellValue::DateTime(s) | CellValue::Date(s) => {
            Exact::parse_scientific(s.trim())?
        }
        _ => return None,
    };
    value
        .checked_mul(Exact::from_raw(unit.factor_nanos(), 0))?
        .round_to(0)
        .raw_scaled(0)
}

fn is_time_unit(unit: TimeUnit) -> bool {
    matches!(
        unit,
        TimeUnit::Milliseconds | TimeUnit::Seconds | TimeUnit::Minutes | TimeUnit::Hours
    )
}

/// `end - start` in the requested unit. Month / Year differences use calendar
/// arithmetic; all other units use the elapsed millisecond span.
fn datetime_diff(start: NaiveDateTime, end: NaiveDateTime, unit: TimeUnit) -> f64 {
    match unit {
        TimeUnit::Months => months_between(start, end) as f64,
        TimeUnit::Years => months_between(start, end) as f64 / 12.0,
        _ => {
            let span = end - start;
            let millis = span.num_milliseconds();
            // Fixed units always have a millisecond factor.
            let per = unit.to_millis().unwrap_or(1.0);
            // What is below a millisecond; 0 for nearly every value.
            match span.subsec_nanos() % 1_000_000 {
                0 => millis as f64 / per,
                rest => {
                    let nanos = i128::from(millis) * 1_000_000 + i128::from(rest);
                    nanos as f64 / (per * 1_000_000.0)
                }
            }
        }
    }
}

/// Signed count of whole calendar months from `a` to `b`, the same number
/// either way round. A month is whole once the day and the time are reached.
fn months_between(a: NaiveDateTime, b: NaiveDateTime) -> i64 {
    if b < a {
        return -months_between(b, a);
    }
    let months = (b.year() as i64 - a.year() as i64) * 12 + (b.month() as i64 - a.month() as i64);
    months - i64::from((b.day(), b.time()) < (a.day(), a.time()))
}

fn shift_datetime(dt: NaiveDateTime, unit: TimeUnit, amount: i64) -> Option<NaiveDateTime> {
    match unit {
        // `try_*`: the amount is typed, and the plain constructors panic on
        // a span too long to hold.
        TimeUnit::Milliseconds => dt.checked_add_signed(Duration::try_milliseconds(amount)?),
        TimeUnit::Seconds => dt.checked_add_signed(Duration::try_seconds(amount)?),
        TimeUnit::Minutes => dt.checked_add_signed(Duration::try_minutes(amount)?),
        TimeUnit::Hours => dt.checked_add_signed(Duration::try_hours(amount)?),
        TimeUnit::Days => dt.checked_add_signed(Duration::try_days(amount)?),
        TimeUnit::Months => add_months(dt, amount),
        TimeUnit::Years => add_months(dt, amount.checked_mul(12)?),
    }
}

/// Add a signed number of calendar months, clamping the day to the target
/// month's length (so Jan 31 + 1 month = Feb 28/29).
fn add_months(dt: NaiveDateTime, months: i64) -> Option<NaiveDateTime> {
    let d = dt.date();
    let total = (d.year() as i64 * 12 + d.month0() as i64).checked_add(months)?;
    let year = i32::try_from(total.div_euclid(12)).ok()?;
    let month = total.rem_euclid(12) as u32 + 1;
    // A year chrono holds first: `last_day_of_month` looks one year on.
    NaiveDate::from_ymd_opt(year, month, 1)?;
    let day = d.day().min(last_day_of_month(year, month));
    let new_date = NaiveDate::from_ymd_opt(year, month, day)?;
    Some(new_date.and_time(dt.time()))
}

fn last_day_of_month(year: i32, month: u32) -> u32 {
    // First day of next month, minus one day.
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(28)
}

fn extract_component(dt: NaiveDateTime, component: DateComponent) -> i64 {
    match component {
        DateComponent::Year => dt.year() as i64,
        DateComponent::Month => dt.month() as i64,
        DateComponent::Day => dt.day() as i64,
        DateComponent::Hour => dt.hour() as i64,
        DateComponent::Minute => dt.minute() as i64,
        DateComponent::Second => dt.second() as i64,
        DateComponent::Weekday => dt.weekday().number_from_monday() as i64,
    }
}

/// Canonical datetime string. `%.f` only appends a fraction when nanoseconds
/// are non-zero, so whole seconds render without a trailing dot.
fn format_datetime(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%d %H:%M:%S%.f").to_string()
}

/// Parse a cell into a `NaiveDateTime`, returning whether the source carried a
/// time-of-day (so add/subtract can keep date-only columns date-only).
pub(crate) fn cell_to_datetime(v: &CellValue) -> Option<(NaiveDateTime, bool)> {
    match v {
        CellValue::DateTime(s) | CellValue::Date(s) | CellValue::String(s) => parse_any(s),
        _ => None,
    }
}

/// Two cells held against each other: by their clocks, or by the moment when
/// both name their own offset, since the two passes of an hour a clock change
/// repeats show the same clock an hour apart.
pub(crate) fn cells_to_datetimes(
    a: &CellValue,
    b: &CellValue,
) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let own = |v: &CellValue| match v {
        CellValue::DateTime(s) | CellValue::String(s) => crate::data::date_infer::zoned_moment(s),
        _ => None,
    };
    if let (Some((a, _)), Some((b, _))) = (own(a), own(b)) {
        return Some((a, b));
    }
    Some((cell_to_datetime(a)?.0, cell_to_datetime(b)?.0))
}

fn parse_any(s: &str) -> Option<(NaiveDateTime, bool)> {
    let t = s.trim();
    const DT_FORMATS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ];
    for fmt in DT_FORMATS {
        if let Ok(dt) = NaiveDateTime::parse_from_str(t, fmt) {
            return Some((dt, true));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        return Some((d.and_hms_opt(0, 0, 0)?, false));
    }
    // Non-ISO layouts: reuse date_infer's parsers, which return canonical ISO.
    for layout in DateTimeLayout::ALL {
        if let Some(canon) = layout.parse(t) {
            for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S"] {
                if let Ok(dt) = NaiveDateTime::parse_from_str(&canon, fmt) {
                    return Some((dt, true));
                }
            }
        }
    }
    for layout in DateLayout::ALL {
        if let Some(canon) = layout.parse(t)
            && let Ok(d) = NaiveDate::parse_from_str(&canon, "%Y-%m-%d")
        {
            return Some((d.and_hms_opt(0, 0, 0)?, false));
        }
    }
    crate::data::date_infer::own_clock(t).map(|clock| (clock, true))
}

/// A clock time, typed or as text not yet typed.
fn cell_time(v: &CellValue) -> Option<i64> {
    match v {
        CellValue::Time(ns) => Some(*ns),
        CellValue::String(s) => TimeKind::Time.parse(s),
        _ => None,
    }
}

/// A duration, typed or as text not yet typed.
fn cell_duration(v: &CellValue) -> Option<i64> {
    match v {
        CellValue::Duration(ns) => Some(*ns),
        CellValue::String(s) => TimeKind::Duration.parse(s),
        _ => None,
    }
}

fn cell_to_f64(v: &CellValue) -> Option<f64> {
    match v {
        CellValue::Int(i) => Some(*i as f64),
        CellValue::Float(f) => Some(*f),
        CellValue::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// Which days count as working days: the weekdays off and the holidays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkCalendar {
    /// Days of the week nobody works, Monday first.
    off: [bool; 7],
    /// Holidays that fall on a working weekday, sorted, each once.
    holidays: Vec<NaiveDate>,
}

impl Default for WorkCalendar {
    /// Saturday and Sunday off, no holidays.
    fn default() -> Self {
        Self::new([false, false, false, false, false, true, true], &[])
    }
}

impl WorkCalendar {
    pub fn new(off: [bool; 7], holidays: &[NaiveDate]) -> Self {
        let mut holidays: Vec<NaiveDate> = holidays
            .iter()
            .copied()
            .filter(|d| !off[d.weekday().num_days_from_monday() as usize])
            .collect();
        holidays.sort();
        holidays.dedup();
        Self { off, holidays }
    }

    /// Working days from `start` to `end`. With `both_ends` the two days
    /// themselves count (Monday to Friday is 5, as in a spreadsheet's
    /// NETWORKDAYS); without, the first day does not (Monday to Friday is 4,
    /// as a plain difference in days). Negative when `end` is before `start`.
    pub fn days_between(&self, start: NaiveDate, end: NaiveDate, both_ends: bool) -> i64 {
        if end < start {
            return -self.days_between(end, start, both_ends);
        }
        let first = if both_ends {
            start
        } else {
            match start.succ_opt() {
                Some(d) => d,
                None => return 0,
            }
        };
        if first > end {
            return 0;
        }
        // Whole weeks hold the same number of working days wherever they
        // start; only the days left over are walked.
        let span = (end - first).num_days() + 1;
        let per_week = self.off.iter().filter(|o| !**o).count() as i64;
        let mut count = span / 7 * per_week;
        let mut weekday = first.weekday().num_days_from_monday() as usize;
        for _ in 0..span % 7 {
            count += i64::from(!self.off[weekday]);
            weekday = (weekday + 1) % 7;
        }
        let from = self.holidays.partition_point(|d| *d < first);
        let to = self.holidays.partition_point(|d| *d <= end);
        count - (to - from) as i64
    }

    /// The working days between two date cells, the time of day ignored.
    /// `None` when either is not a date.
    pub fn cell(&self, start: &CellValue, end: &CellValue, both_ends: bool) -> Option<CellValue> {
        let (start, _) = cell_to_datetime(start)?;
        let (end, _) = cell_to_datetime(end)?;
        Some(CellValue::Int(self.days_between(
            start.date(),
            end.date(),
            both_ends,
        )))
    }
}

/// Dates typed or pasted as a list, one per line or separated by commas or
/// semicolons, in any layout Octa reads. `Err` is the first entry that is
/// not a date.
pub fn parse_date_list(text: &str) -> Result<Vec<NaiveDate>, String> {
    text.split([',', ';', '\n', '\t'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| parse_date(entry).ok_or_else(|| entry.to_string()))
        .collect()
}

/// One date typed in any layout Octa reads, the time of day dropped.
pub fn parse_date(text: &str) -> Option<NaiveDate> {
    parse_any(text).map(|(dt, _)| dt.date())
}

#[cfg(test)]
#[path = "time_calc_tests.rs"]
mod tests;
