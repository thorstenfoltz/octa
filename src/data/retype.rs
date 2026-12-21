//! Change one column's type after the file is open: preview what will
//! convert, then convert it.
//!
//! This exists because load-time problems are fixed after opening, never
//! behind a gate before it. It differs from [`DataTable::convert_column`] in
//! the one way that matters: that path is all or nothing, refusing the whole
//! column when a single value will not parse, and it reads dates only as
//! `YYYY-MM-DD`. Here a value that will not parse **keeps its original text**
//! and is reported as a problem cell, and dates go through the same
//! `date_infer` layouts the loader itself uses, so a European column
//! converts instead of being refused.
//!
//! No parser lives here. Numbers, booleans and every already-typed value go
//! through [`can_convert_value`] / [`convert_value`], the pair the rest of
//! Octa casts with; dates go through [`DateLayout`] / [`DateTimeLayout`].
//! A date-and-time column is read with the plain and zoned form of its layout
//! together, its zones are counted, and a value without a zone in a column
//! that has zoned ones follows [`ZoneOptions`]. The column keeps the zone its
//! values share (its type names it, its cells hold the clock in it), or
//! becomes UTC when they differ.
//! The only judgement this module adds is picking ONE date layout for the
//! whole column, which the loader's `infer_column` will not do for a column
//! where some values fail.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::data::date_infer::{
    DateLayout, DateTimeLayout, Reading, ZoneMix, clock_text_in, datetime_type, format_moment,
    utc_of, zone_mix, zone_name,
};
use crate::data::{CellValue, DataTable, UndoAction, can_convert_value, convert_value};

/// How many failing values a preview carries as examples. The count of
/// failures is exact; this caps only the sample, so a column with a million
/// unparseable rows still reports honestly without building a million
/// strings for a dialog that shows a handful.
pub const FAILURE_SAMPLE: usize = 50;

/// Default for [`layout_sample`]: how many values the date-layout vote reads.
pub const DEFAULT_LAYOUT_SAMPLE: usize = 10_000;

/// How many values the DATE LAYOUT vote reads, as a process-wide setting.
///
/// # What the vote is
///
/// Converting a text column to Date or Date and time has to decide which of
/// the seven layouts the column is written in (`18.09.2026` is September 18th
/// under `DD.MM.YYYY` and nothing at all under `MM/DD/YYYY`). The decision is
/// made ONCE for the whole column, by parsing candidate values under every
/// layout and taking the one that reads the most of them. Every value is then
/// classified under that winner, so this sample never changes a reported
/// count: `convertible` and `failed` always describe every loaded row.
///
/// # Why it is capped
///
/// The vote costs `7 x sample` date parses on the UI thread, in one go, on a
/// single menu click. Uncapped on a five-million-row text column that is
/// ~35 million parses, which freezes the window for seconds. 10,000 values is
/// far more than a vote needs to be decided.
///
/// # When raising it actually helps
///
/// Only when a column's first values are not representative of the rest, for
/// instance a file sorted so that every ISO-formatted row comes first and the
/// European ones follow. Then a small sample can elect the minority layout
/// and the majority of the column keeps its text. Raising the sample (or
/// lifting it entirely) fixes that at the cost of the freeze above.
///
/// Mutable at runtime via [`set_layout_sample`] so `AppSettings` can override
/// the default without the engine knowing about the settings type, exactly as
/// `formats::INITIAL_LOAD_ROWS` does. `usize::MAX` reads the whole column.
static LAYOUT_SAMPLE: AtomicUsize = AtomicUsize::new(DEFAULT_LAYOUT_SAMPLE);

/// How many values the date-layout vote currently reads.
pub fn layout_sample() -> usize {
    LAYOUT_SAMPLE.load(Ordering::Relaxed)
}

/// Update the date-layout vote's sample size. Called from `OctaApp` after
/// `AppSettings` loads and whenever the user applies a new value. Lower-bounded
/// at 1, so a corrupt setting cannot leave the vote with nothing to read (which
/// would make every date conversion fail).
pub fn set_layout_sample(n: usize) {
    LAYOUT_SAMPLE.store(n.max(1), Ordering::Relaxed);
}

/// How to treat values that will not convert.
///
/// The default is [`Mixed`](Strictness::Mixed), which converts what parses
/// and leaves the rest as text. That is what makes the feature useful on a
/// real column: one `n/a` should not cost you the other 999 numbers.
///
/// But a column of "mostly numbers" is sometimes exactly what you need to
/// NOT have, because a typed column with three stragglers still sorts and
/// sums as a typed column while quietly excluding them.
/// [`Strict`](Strictness::Strict) refuses the whole conversion instead, so
/// you find out before the column is half-changed rather than after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strictness {
    /// Convert what parses; anything else keeps its original text.
    #[default]
    Mixed,
    /// Convert only if EVERY value converts, otherwise change nothing.
    Strict,
}

/// How a value without a zone is read when others in its column have one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZonelessAs {
    /// Keeps its text and counts as not converted: nothing is guessed.
    #[default]
    Text,
    /// Its clock is UTC.
    Utc,
    /// Its clock in this zone. A time inside a clock change (the hour that
    /// happens twice, or never) keeps its text.
    Zone(chrono_tz::Tz),
}

impl ZonelessAs {
    /// The word a recipe or an MCP call spells it with: `text`, `utc` or an
    /// IANA zone name such as `Europe/Berlin`.
    pub fn parse(word: &str) -> Option<Self> {
        let word = word.trim();
        match word.to_ascii_lowercase().as_str() {
            "text" => Some(Self::Text),
            "utc" => Some(Self::Utc),
            _ => word.parse().ok().map(Self::Zone),
        }
    }

    /// The word [`Self::parse`] reads back.
    pub fn word(self) -> String {
        match self {
            Self::Text => "text".to_string(),
            Self::Utc => "utc".to_string(),
            Self::Zone(tz) => tz.name().to_string(),
        }
    }

    /// The zone the values it reads end up carrying, spelled as a column
    /// type names it; `None` for values kept as text.
    fn zone(self) -> Option<&'static str> {
        match self {
            Self::Text => None,
            Self::Utc => Some("UTC"),
            Self::Zone(tz) => Some(tz.name()),
        }
    }
}

/// The two choices for a column that mixes zones. The default is what
/// Change type did before zones were counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ZoneOptions {
    pub zoneless: ZonelessAs,
    /// Insert `<column>_zone` after a column that mixes zones.
    pub keep_zone: bool,
}

/// What the user asked the column to become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetType {
    Date,
    DateTime,
    Time,
    Duration,
    Integer,
    Float,
    Text,
    Boolean,
}

impl TargetType {
    /// Every target, in the order a chooser should list them.
    pub const ALL: &'static [TargetType] = &[
        TargetType::Text,
        TargetType::Integer,
        TargetType::Float,
        TargetType::Boolean,
        TargetType::Date,
        TargetType::DateTime,
        TargetType::Time,
        TargetType::Duration,
    ];

    /// The locale key for this target's user-facing name. Lives on the type
    /// (like `SummaryStat::i18n_key`) because both the column header's
    /// submenu in `ui` and the dialog in `app` label the same six targets and
    /// must not spell them differently.
    pub fn i18n_key(self) -> &'static str {
        match self {
            TargetType::Text => "retype.type_text",
            TargetType::Integer => "retype.type_integer",
            TargetType::Float => "retype.type_float",
            TargetType::Boolean => "retype.type_boolean",
            TargetType::Date => "retype.type_date",
            TargetType::DateTime => "retype.type_datetime",
            TargetType::Time => "retype.type_time",
            TargetType::Duration => "retype.type_duration",
        }
    }

    /// The `ColumnInfo.data_type` string this target writes: the same Arrow
    /// spelling the readers produce, so a re-typed column is
    /// indistinguishable from one that loaded that way.
    pub fn data_type(self) -> &'static str {
        match self {
            TargetType::Date => "Date32",
            TargetType::DateTime => "Timestamp(Microsecond, None)",
            TargetType::Integer => "Int64",
            TargetType::Float => "Float64",
            TargetType::Text => "Utf8",
            TargetType::Boolean => "Boolean",
            TargetType::Time => "Time64(Microsecond)",
            TargetType::Duration => "Duration(Microsecond)",
        }
    }

    fn is_number(self) -> bool {
        matches!(self, TargetType::Integer | TargetType::Float)
    }

    /// Whether a column typed `data_type` already is this target. A date
    /// and time is one with or without a zone.
    pub fn is_type_of(self, data_type: &str) -> bool {
        match self {
            TargetType::DateTime => crate::data::date_infer::is_datetime_type(data_type),
            other => data_type == other.data_type(),
        }
    }

    /// The type the column gets after converting to `values`: the time
    /// types switch to nanoseconds when a value needs them.
    pub fn column_type(self, values: &[CellValue]) -> String {
        use crate::data::times::{TimeKind, needs_nanos};
        match self {
            TargetType::Time => TimeKind::Time.data_type(needs_nanos(values)).to_string(),
            TargetType::Duration => TimeKind::Duration
                .data_type(needs_nanos(values))
                .to_string(),
            other => other.data_type().to_string(),
        }
    }
}

/// What a preview found, over the rows currently loaded. On a capped table
/// that is the loaded window, not the file: the caller pairs this with
/// `DataTable::partial_note()` to say so.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RetypePreview {
    /// Rows examined.
    pub total: usize,
    /// Values that will convert. Nulls and blanks are neither converted nor
    /// failed, so `convertible + failed` is `total` minus those.
    pub convertible: usize,
    /// Values that will not convert and will keep their text. Exact.
    pub failed: usize,
    /// Up to [`FAILURE_SAMPLE`] of those failures, in row order, as
    /// `(row index, the value as shown)`.
    pub failures: Vec<(usize, String)>,
    /// For a number: the first value that would lose a leading zero, as
    /// `(row index, text)`. Such a column is never converted.
    pub leading_zero: Option<(usize, String)>,
    /// The zones of a date-and-time column, over every value. Empty for
    /// other targets.
    pub zones: ZoneMix,
    /// The zone a date-and-time column will name in its type, `None` for a
    /// zone-less one and for other targets.
    pub zone: Option<String>,
}

/// What an apply did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RetypeOutcome {
    pub converted: usize,
    /// Coordinates of every value that kept its text, ready to hand to
    /// `problem_nav` so the existing next-problem jump walks them.
    pub kept_as_text: Vec<(usize, usize)>,
    /// Set under [`Strictness::Strict`] when the conversion was refused:
    /// how many values would not have converted. The column is untouched.
    pub refused: Option<usize>,
    /// Set when the column was left untouched because a value would have
    /// lost a leading zero, as [`RetypePreview::leading_zero`] names it.
    pub leading_zero: Option<(usize, String)>,
    /// The column's zones, as the preview counts them.
    pub zones: ZoneMix,
    /// The zone the column's type names, as the preview gives it.
    pub zone: Option<String>,
    /// The zone column `keep_zone` added, by name.
    pub zone_column: Option<String>,
}

/// The date layout chosen for a whole column, if the target needs one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Date(DateLayout),
    DateTime(DateTimeLayout),
    /// Not a date target, or no layout read a single value.
    None,
}

/// What becomes of one cell.
enum Outcome {
    /// Absent: a null, or a string that is blank. Neither converted nor
    /// failed; it becomes (or stays) null on a typed target.
    Blank,
    Converted(CellValue),
    /// Will not parse. Keeps its original value.
    Failed,
}

/// The candidate that reads the most values, or `None` when none reads any.
///
/// Strictly-greater, so a TIE keeps the earlier candidate: `ALL` is ordered
/// ISO, then European, then US, and an ambiguous column like `01/02/2020`
/// should read the way the loader lists first rather than the way it lists
/// last. (`Iterator::max_by_key` would hand ties to the last candidate,
/// which is the US reading.)
fn best_layout<T: Copy>(all: &[T], values: &[&str], parse: impl Fn(T, &str) -> bool) -> Option<T> {
    let mut best: Option<(usize, T)> = None;
    for &candidate in all {
        let hits = values.iter().filter(|v| parse(candidate, v)).count();
        if hits > 0 && best.is_none_or(|(most, _)| hits > most) {
            best = Some((hits, candidate));
        }
    }
    best.map(|(_, l)| l)
}

/// The column's non-blank text values, in row order.
fn column_strings(table: &DataTable, col: usize) -> impl Iterator<Item = &str> {
    (0..table.row_count()).filter_map(move |row| match table.get(row, col) {
        // A reader types cells one by one, so a text column can hold a
        // date next to the text around it; its text votes like any other.
        Some(CellValue::String(s) | CellValue::Date(s) | CellValue::DateTime(s))
            if !s.trim().is_empty() =>
        {
            Some(s.as_str())
        }
        _ => None,
    })
}

/// Pick the one layout that reads the most of this column's values.
///
/// Choosing per column rather than per cell is what stops a single stray
/// `2026-09-18` in a `DD.MM.YYYY` column from dragging its neighbours onto a
/// different calendar convention.
fn choose_layout(table: &DataTable, col: usize, target: TargetType) -> Layout {
    let values: Vec<&str> = column_strings(table, col).take(layout_sample()).collect();
    if values.is_empty() {
        return Layout::None;
    }
    match target {
        TargetType::Date => best_layout(DateLayout::ALL, &values, |l, v| l.parse(v).is_some())
            .map_or(Layout::None, Layout::Date),
        // Read with the pair, so a value with a zone and one without vote
        // for the same layout. A tie keeps the plain form, listed first.
        TargetType::DateTime => {
            best_layout(DateTimeLayout::ALL, &values, |l, v| l.read(v).is_some())
                .map_or(Layout::None, Layout::DateTime)
        }
        _ => Layout::None,
    }
}

/// How one column is read: its layout, its zones and what to do about them.
struct Plan {
    layout: Layout,
    zones: ZoneMix,
    opts: ZoneOptions,
    /// The zone the column's type will name; its cells hold the clock in it.
    zone: Option<String>,
    /// The zone the column's type names now, when it has values with a
    /// zone beside clocks without one: those clocks are in it.
    existing: Option<String>,
}

fn plan(table: &DataTable, col: usize, target: TargetType, opts: ZoneOptions) -> Plan {
    let layout = choose_layout(table, col, target);
    let mut zones = match layout {
        Layout::DateTime(l) => zone_mix(column_strings(table, col), l),
        _ => ZoneMix::default(),
    };
    // A column that already names a zone (a Parquet or DuckDB timestamp, an
    // earlier convert) holds clocks in it. When a value with a zone was put
    // in beside them, its zone-less values count as that zone, or the type
    // would change under clocks that stay as they are.
    let existing = crate::data::timestamp_timezone(&table.columns[col].data_type)
        .filter(|_| matches!(layout, Layout::DateTime(_)) && zones.zoned() > 0 && zones.none > 0)
        .map(String::from);
    if let Some(z) = &existing {
        match zones.zones.iter_mut().find(|(name, _)| name == z) {
            Some((_, count)) => *count += zones.none,
            None => zones.zones.push((z.clone(), zones.none)),
        }
        zones.none = 0;
        zones
            .zones
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }
    // Without a zone in the values, a column that already names one (a
    // Parquet or DuckDB timestamp) keeps it: its cells are clocks in it.
    let zone = match layout {
        Layout::DateTime(_) => zones.column_zone(opts.zoneless.zone()).or_else(|| {
            crate::data::timestamp_timezone(&table.columns[col].data_type).map(String::from)
        }),
        _ => None,
    };
    Plan {
        layout,
        zones,
        opts,
        zone,
        existing,
    }
}

/// The clock a reading converts to, or `None` to keep the text. A value
/// without a zone follows the options only when others in its column have
/// one; in a column without zones it is read as written, as always. A moment
/// with a zone is given as the clock in the column's zone.
fn read_moment(reading: Reading, plan: &Plan) -> Option<String> {
    if reading.zone.is_none() && plan.zones.zoned() == 0 {
        return Some(format_moment(reading.moment));
    }
    let utc = match (reading.zone, plan.existing.as_deref(), plan.opts.zoneless) {
        (Some(_), _, _) | (None, None, ZonelessAs::Utc) => reading.moment,
        (None, Some(zone), _) => utc_of(reading.moment, zone)?,
        (None, None, ZonelessAs::Text) => return None,
        (None, None, ZonelessAs::Zone(tz)) => {
            use chrono::TimeZone;
            match tz.from_local_datetime(&reading.moment) {
                chrono::LocalResult::Single(dt) => dt.naive_utc(),
                // The same rule as Convert time zone: never guess.
                _ => return None,
            }
        }
    };
    Some(
        plan.zone
            .as_deref()
            .map_or_else(|| format_moment(utc), |z| clock_text_in(utc, z)),
    )
}

/// What one cell becomes. The single place the decision is made, so a
/// preview and the apply that follows it cannot disagree.
fn classify(value: &CellValue, target: TargetType, plan: &Plan) -> Outcome {
    // Text is the escape hatch: every value has a text form, so nothing can
    // fail. Strings pass through untouched rather than going through
    // `convert_value`, which turns a blank into a null.
    if target == TargetType::Text {
        return match value {
            CellValue::Null => Outcome::Blank,
            CellValue::String(_) => Outcome::Converted(value.clone()),
            other => Outcome::Converted(CellValue::String(other.to_string())),
        };
    }
    // A typed date whose text the column's layout reads goes the way text
    // does; otherwise it converts as a typed value, as it always did.
    let text = match (value, plan.layout) {
        (CellValue::String(s), _) => Some(s),
        (CellValue::Date(s), Layout::Date(l)) if l.parse(s).is_some() => Some(s),
        (CellValue::DateTime(s), Layout::DateTime(l)) if l.read(s).is_some() => Some(s),
        _ => None,
    };
    match (value, text) {
        (CellValue::Null, _) => Outcome::Blank,
        (_, Some(s)) if s.trim().is_empty() => Outcome::Blank,
        (_, Some(s)) => match (target, plan.layout) {
            (TargetType::Date, Layout::Date(l)) => l
                .parse(s)
                .map_or(Outcome::Failed, |d| Outcome::Converted(CellValue::Date(d))),
            (TargetType::DateTime, Layout::DateTime(l)) => l
                .read(s)
                .and_then(|reading| read_moment(reading, plan))
                .map_or(Outcome::Failed, |m| {
                    Outcome::Converted(CellValue::DateTime(m))
                }),
            // A date target with no usable layout: nothing in the column
            // parsed, so every value keeps its text.
            (TargetType::Date | TargetType::DateTime, _) => Outcome::Failed,
            _ => direct(value, target),
        },
        (other, None) => direct(other, target),
    }
}

/// The already-typed paths and the numeric/boolean string paths, through the
/// pair every other cast in Octa uses. Gated by `can_convert_value`, so
/// `convert_value` never has to guess.
fn direct(value: &CellValue, target: TargetType) -> Outcome {
    let ty = target.data_type();
    if can_convert_value(value, ty) {
        Outcome::Converted(convert_value(value, ty))
    } else {
        Outcome::Failed
    }
}

/// The first value of `col` that would lose a leading zero as a number, as
/// `(row index, text)`: `01067` is a postcode, not 1067. That is an error
/// (user, 2026-12-17), and the whole column stays text: half a postcode
/// column as numbers helps nobody.
pub fn leading_zero(table: &DataTable, col: usize) -> Option<(usize, String)> {
    (0..table.row_count()).find_map(|row| match table.get(row, col) {
        Some(CellValue::String(s)) if crate::data::num_parse::loses_leading_zero(s) => {
            Some((row, s.clone()))
        }
        _ => None,
    })
}

/// Count what `target` would do to `col`, changing nothing.
pub fn preview_retype(table: &DataTable, col: usize, target: TargetType) -> RetypePreview {
    preview_with_zones(table, col, target, ZoneOptions::default())
}

/// [`preview_retype`] with the choices for a column that mixes zones.
pub fn preview_with_zones(
    table: &DataTable,
    col: usize,
    target: TargetType,
    opts: ZoneOptions,
) -> RetypePreview {
    if col >= table.columns.len() {
        return RetypePreview::default();
    }
    let plan = plan(table, col, target, opts);
    let mut preview = RetypePreview {
        total: table.row_count(),
        leading_zero: target
            .is_number()
            .then(|| leading_zero(table, col))
            .flatten(),
        ..Default::default()
    };
    for row in 0..table.row_count() {
        let Some(value) = table.get(row, col) else {
            continue;
        };
        match classify(value, target, &plan) {
            Outcome::Blank => {}
            Outcome::Converted(_) => preview.convertible += 1,
            Outcome::Failed => {
                preview.failed += 1;
                if preview.failures.len() < FAILURE_SAMPLE {
                    preview.failures.push((row, value.to_string()));
                }
            }
        }
    }
    preview.zones = plan.zones;
    preview.zone = plan.zone;
    preview
}

/// The zone counts of a date-and-time column that holds zoned values next to
/// zone-less ones, when the caller has not said what to do with the latter.
/// Converting such a column silently keeps the zone-less values as text, which
/// a typed file then writes empty, so recipes and MCP calls refuse instead.
pub fn zoneless_unanswered(table: &DataTable, col: usize, keep_zone: bool) -> Option<ZoneMix> {
    let opts = ZoneOptions {
        zoneless: ZonelessAs::Text,
        keep_zone,
    };
    let zones = preview_with_zones(table, col, TargetType::DateTime, opts).zones;
    (zones.zoned() > 0 && zones.none > 0).then_some(zones)
}

/// Convert `col` to `target`. Under [`Strictness::Mixed`] values that will not
/// parse keep exactly what they had and come back in
/// [`RetypeOutcome::kept_as_text`].
///
/// The whole column is one entry on the undo stack, mirroring
/// [`DataTable::convert_column`]: the entry carries a verbatim before/after
/// snapshot, which is what lets a half-converted column undo cleanly. A
/// conversion that changes nothing pushes no entry at all.
///
/// A value that would lose a leading zero as a number leaves the column
/// untouched whatever the strictness, see [`leading_zero`].
///
/// Under [`Strictness::Strict`] a column with even one unconvertible value
/// is left completely untouched and comes back with `refused` set, so the
/// caller can say why nothing happened. Checking first and converting
/// second is what makes that an all-or-nothing promise rather than a
/// half-applied change that has to be undone.
pub fn apply_retype_with(
    table: &mut DataTable,
    col: usize,
    target: TargetType,
    strictness: Strictness,
) -> RetypeOutcome {
    apply_with_zones(table, col, target, strictness, ZoneOptions::default())
}

/// [`apply_retype_with`] with the choices for a column that mixes zones.
pub fn apply_with_zones(
    table: &mut DataTable,
    col: usize,
    target: TargetType,
    strictness: Strictness,
    opts: ZoneOptions,
) -> RetypeOutcome {
    let mut outcome = RetypeOutcome::default();
    if col >= table.columns.len() {
        return outcome;
    }
    if target.is_number() {
        outcome.leading_zero = leading_zero(table, col);
        if outcome.leading_zero.is_some() {
            return outcome;
        }
    }
    if strictness == Strictness::Strict {
        let preview = preview_with_zones(table, col, target, opts);
        if preview.failed > 0 {
            outcome.refused = Some(preview.failed);
            return outcome;
        }
    }
    let plan = plan(table, col, target, opts);
    outcome.zones = plan.zones.clone();
    outcome.zone = plan.zone.clone();
    let n = table.row_count();

    // Classify the EFFECTIVE value (the pending edit where there is one),
    // because that is what the user saw in the preview and what the counts
    // have to describe.
    let old_values: Vec<CellValue> = (0..n)
        .map(|row| table.get(row, col).cloned().unwrap_or(CellValue::Null))
        .collect();
    for (row, value) in old_values.iter().enumerate() {
        match classify(value, target, &plan) {
            Outcome::Blank => {}
            Outcome::Converted(_) => outcome.converted += 1,
            Outcome::Failed => outcome.kept_as_text.push((row, col)),
        }
    }

    let start = table.undo_stack.len();
    // Rewrite the rows, and any pending edits over them, each from its own
    // source: dropping an edit later must not reveal an unconverted string.
    for row in table.rows.iter_mut().take(n) {
        if let Some(cell) = row.get(col)
            && let Some(new) = converted_or_kept(cell, target, &plan)
        {
            row[col] = new;
        }
    }
    let edit_keys: Vec<(usize, usize)> = table
        .edits
        .keys()
        .filter(|(_, c)| *c == col)
        .copied()
        .collect();
    for key in edit_keys {
        if let Some(cell) = table.edits.get(&key)
            && let Some(new) = converted_or_kept(cell, target, &plan)
        {
            table.edits.insert(key, new);
        }
    }

    let new_values: Vec<CellValue> = (0..n)
        .map(|row| table.get(row, col).cloned().unwrap_or(CellValue::Null))
        .collect();
    let old_type = table.columns[col].data_type.clone();
    let new_type = match target {
        TargetType::DateTime => datetime_type(plan.zone.as_deref()),
        _ => target.column_type(&new_values),
    };
    if old_values == new_values && old_type == new_type {
        return outcome;
    }
    table.columns[col].data_type = new_type.clone();
    table.structural_changes = true;
    // Read the zones before `old_values` moves into the undo entry.
    let zones = match plan.layout {
        Layout::DateTime(l) if plan.opts.keep_zone && plan.zones.is_mixed() => {
            Some(zone_values(&old_values, l))
        }
        _ => None,
    };
    table.undo_stack.push(UndoAction::ConvertColumn {
        col_idx: col,
        old_type,
        new_type,
        old_values,
        new_values,
    });
    table.redo_stack.clear();
    if let Some(zones) = zones {
        outcome.zone_column = Some(add_zone_column(table, col, zones));
        table.coalesce_undo_since(start);
    }
    outcome
}

/// The zone each of `values` was written with, as text; null where it had none.
fn zone_values(values: &[CellValue], layout: DateTimeLayout) -> Vec<CellValue> {
    values
        .iter()
        .map(|value| match value {
            CellValue::String(s) | CellValue::DateTime(s) => layout
                .read(s)
                .and_then(|r| r.zone)
                .map_or(CellValue::Null, |z| CellValue::String(zone_name(z))),
            _ => CellValue::Null,
        })
        .collect()
}

/// Insert `<column>_zone` (numbered when taken) right after `col`, holding
/// `zones`. The caller folds it into the conversion's undo step.
fn add_zone_column(table: &mut DataTable, col: usize, zones: Vec<CellValue>) -> String {
    let base = format!("{}_zone", table.columns[col].name);
    let name = crate::data::unique_name(&base, |n| table.columns.iter().any(|c| c.name == n));
    table.insert_text_column(col + 1, name.clone(), zones);
    name
}

/// The value to write, or `None` to leave the cell exactly as it is (which
/// is how a failure keeps its text).
fn converted_or_kept(value: &CellValue, target: TargetType, plan: &Plan) -> Option<CellValue> {
    match classify(value, target, plan) {
        Outcome::Converted(v) => Some(v),
        // A blank string on a typed target becomes the null it already means.
        Outcome::Blank => (!matches!(value, CellValue::Null)).then_some(CellValue::Null),
        Outcome::Failed => None,
    }
}

#[cfg(test)]
#[path = "retype_tests.rs"]
mod tests;
