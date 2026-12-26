//! Column-wide date / datetime inference.
//!
//! Many readers (CSV in particular, but also JSON/JSONL/Excel/XML/etc.) hand
//! us string columns whose values are clearly dates in a non-ISO layout - the
//! common European `DD.MM.YYYY`, the US `MM/DD/YYYY`, slash-separated ISO,
//! and so on. The reader-level cell inference in `csv_reader.rs` only
//! recognizes ISO `YYYY-MM-DD`, so those columns load as plain strings and
//! never get the typed-date affordances (sort-as-date, formatting, etc.).
//!
//! This module runs a *post-load* pass over a `DataTable`: for each string
//! column, it tests whether **every** non-null value parses successfully
//! under a single layout. The constraint that the month component must be
//! `1..=12` (and day `1..=31`) eliminates wrong layouts naturally as soon as
//! any row has a first-component greater than 12 (so DD/MM/YYYY drops out
//! of consideration on a value like `13/04/2024`).
//!
//! Outcomes per column:
//! - **Single layout passes** -> promote: rewrite cells in-place to typed
//!   `CellValue::Date` / `CellValue::DateTime` in canonical ISO form.
//! - **No layout passes** -> leave as string.
//! - **Multiple layouts pass** (e.g., `02/03/2024` is consistent with both
//!   DMY and MDY) -> return an `Ambiguous` outcome and let the UI ask the user
//!   how to interpret the column.

use crate::data::{CellValue, DataTable};

/// One concrete "every component in this position" parse layout. The string
/// representation in [`DateLayout::label`] is what the UI shows the user when
/// asking to disambiguate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateLayout {
    /// `YYYY-MM-DD`
    YmdDash,
    /// `YYYY/MM/DD`
    YmdSlash,
    /// `DD.MM.YYYY` (European, dot)
    DmyDot,
    /// `DD-MM-YYYY` (European, dash)
    DmyDash,
    /// `DD/MM/YYYY` (European, slash)
    DmySlash,
    /// `MM-DD-YYYY` (US, dash)
    MdyDash,
    /// `MM/DD/YYYY` (US, slash)
    MdySlash,
}

impl DateLayout {
    /// All candidate date layouts considered by the inference pass.
    pub const ALL: &'static [DateLayout] = &[
        Self::YmdDash,
        Self::YmdSlash,
        Self::DmyDot,
        Self::DmyDash,
        Self::DmySlash,
        Self::MdyDash,
        Self::MdySlash,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::YmdDash => "YYYY-MM-DD",
            Self::YmdSlash => "YYYY/MM/DD",
            Self::DmyDot => "DD.MM.YYYY (European)",
            Self::DmyDash => "DD-MM-YYYY (European)",
            Self::DmySlash => "DD/MM/YYYY (European)",
            Self::MdyDash => "MM-DD-YYYY (US)",
            Self::MdySlash => "MM/DD/YYYY (US)",
        }
    }

    /// Whether this layout's source representation matches the canonical
    /// ISO display format (`YYYY-MM-DD`). Used to decide whether a promotion
    /// of a column under this layout is a visible format change worth
    /// surfacing to the user.
    pub fn is_canonical(self) -> bool {
        matches!(self, Self::YmdDash)
    }

    fn fmt_str(self) -> &'static str {
        match self {
            Self::YmdDash => "%Y-%m-%d",
            Self::YmdSlash => "%Y/%m/%d",
            Self::DmyDot => "%d.%m.%Y",
            Self::DmyDash => "%d-%m-%Y",
            Self::DmySlash => "%d/%m/%Y",
            Self::MdyDash => "%m-%d-%Y",
            Self::MdySlash => "%m/%d/%Y",
        }
    }

    /// Try to parse a single value under this layout. Returns the canonical
    /// ISO `YYYY-MM-DD` form on success.
    pub fn parse(self, s: &str) -> Option<String> {
        let trimmed = s.trim();
        chrono::NaiveDate::parse_from_str(trimmed, self.fmt_str())
            .ok()
            .map(|d| d.format("%Y-%m-%d").to_string())
    }
}

/// Datetime layout = a `DateLayout` plus a separator and time precision.
///
/// Timezone-aware variants (`*Tz`) accept ISO offsets (`Z`, `+02:00`, `+0200`,
/// `-05:00`, ...) and zone words (`UTC`, `GMT`). A column whose values all
/// carry one zone keeps it: its type names the zone and each cell holds the
/// clock as written. A column whose zones differ is moved to UTC and its
/// type says so, since a column names one zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateTimeLayout {
    /// `YYYY-MM-DD HH:MM[:SS]`
    YmdDashSpace,
    /// `YYYY-MM-DDTHH:MM[:SS]`
    YmdDashT,
    /// `DD.MM.YYYY HH:MM[:SS]`
    DmyDotSpace,
    /// `DD/MM/YYYY HH:MM[:SS]`
    DmySlashSpace,
    /// `MM/DD/YYYY HH:MM[:SS]`
    MdySlashSpace,
    /// `YYYY-MM-DD HH:MM[:SS]<tz>` - ISO with space separator + offset.
    YmdDashSpaceTz,
    /// `YYYY-MM-DDTHH:MM[:SS]<tz>` - ISO with `T` separator + offset.
    YmdDashTTz,
}

impl DateTimeLayout {
    pub const ALL: &'static [DateTimeLayout] = &[
        Self::YmdDashSpace,
        Self::YmdDashT,
        Self::DmyDotSpace,
        Self::DmySlashSpace,
        Self::MdySlashSpace,
        Self::YmdDashSpaceTz,
        Self::YmdDashTTz,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::YmdDashSpace => "YYYY-MM-DD HH:MM:SS",
            Self::YmdDashT => "YYYY-MM-DDTHH:MM:SS",
            Self::DmyDotSpace => "DD.MM.YYYY HH:MM:SS (European)",
            Self::DmySlashSpace => "DD/MM/YYYY HH:MM:SS (European)",
            Self::MdySlashSpace => "MM/DD/YYYY HH:MM:SS (US)",
            Self::YmdDashSpaceTz => "YYYY-MM-DD HH:MM:SS+/-HH:MM",
            Self::YmdDashTTz => "YYYY-MM-DDTHH:MM:SS+/-HH:MM",
        }
    }

    /// Whether this layout matches the canonical ISO display
    /// (`YYYY-MM-DD HH:MM:SS`). The `T` separator and any tz-aware variant
    /// count as different because the displayed cell uses a space and the
    /// original wall-clock time may have been shifted.
    pub fn is_canonical(self) -> bool {
        matches!(self, Self::YmdDashSpace)
    }

    /// Whether this layout consumes a timezone offset. Tz-aware layouts
    /// branch in [`parse`] to use `DateTime::parse_from_str`.
    fn has_timezone(self) -> bool {
        matches!(self, Self::YmdDashSpaceTz | Self::YmdDashTTz)
    }

    /// The zone a column read with this layout names: `zone` for a zoned
    /// layout (UTC when none is given), none for a plain one.
    fn column_zone(self, zone: Option<chrono::FixedOffset>) -> Option<chrono::FixedOffset> {
        use chrono::Offset;
        self.has_timezone()
            .then(|| zone.unwrap_or_else(|| chrono::Utc.fix()))
    }

    /// Try to parse the value under this layout, allowing `HH:MM`, `HH:MM:SS`,
    /// and arbitrary-precision fractional seconds (`HH:MM:SS.fffffffff`).
    /// Returns the canonical ISO form `YYYY-MM-DD HH:MM:SS` when the source
    /// had no fractional component, and `YYYY-MM-DD HH:MM:SS.<fraction>`
    /// when it did. Chrono's `%.f` formatter emits the fractional suffix
    /// only when nanoseconds > 0, so whole-second timestamps still render
    /// without a trailing dot.
    ///
    /// For timezone-aware layouts the moment is given in UTC.
    pub fn parse(self, s: &str) -> Option<String> {
        let moment = if self.has_timezone() {
            self.parse_zoned(s).map(|(m, _)| m)
        } else {
            self.parse_naive(s)
        };
        moment.map(format_moment)
    }

    /// A zone-aware layout's reading of `s`: the moment moved to UTC and the
    /// offset it was written with.
    fn parse_zoned(self, s: &str) -> Option<(chrono::NaiveDateTime, chrono::FixedOffset)> {
        let candidate = normalise_zone(s.trim());
        self.candidate_formats().iter().find_map(|fmt| {
            chrono::DateTime::parse_from_str(&candidate, fmt)
                .ok()
                .map(|dt| (dt.naive_utc(), *dt.offset()))
        })
    }

    /// A plain layout's reading of `s`, the clock as written.
    fn parse_naive(self, s: &str) -> Option<chrono::NaiveDateTime> {
        let trimmed = s.trim();
        self.candidate_formats()
            .iter()
            .find_map(|fmt| chrono::NaiveDateTime::parse_from_str(trimmed, fmt).ok())
    }

    /// The plain and zone-aware forms of one ISO layout. A column is read
    /// with both, so values with and without a zone are one column, not a
    /// majority and a minority. The other layouts have no zone form.
    fn pair(self) -> (Self, Option<Self>) {
        match self {
            Self::YmdDashSpace | Self::YmdDashSpaceTz => {
                (Self::YmdDashSpace, Some(Self::YmdDashSpaceTz))
            }
            Self::YmdDashT | Self::YmdDashTTz => (Self::YmdDashT, Some(Self::YmdDashTTz)),
            other => (other, None),
        }
    }

    /// Read `s` with this layout's pair: a zoned value gives its moment in
    /// UTC and its offset, a plain one its clock as written.
    pub fn read(self, s: &str) -> Option<Reading> {
        let (plain, zoned) = self.pair();
        let zoned = zoned.filter(|_| could_carry_zone(s.trim()));
        if let Some((moment, offset)) = zoned.and_then(|z| z.parse_zoned(s)) {
            return Some(Reading {
                moment,
                zone: Some(offset),
            });
        }
        plain
            .parse_naive(s)
            .map(|moment| Reading { moment, zone: None })
    }

    fn candidate_formats(self) -> &'static [&'static str] {
        match self {
            Self::YmdDashSpace => &[
                "%Y-%m-%d %H:%M:%S%.f",
                "%Y-%m-%d %H:%M:%S",
                "%Y-%m-%d %H:%M",
            ],
            Self::YmdDashT => &[
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%dT%H:%M:%S",
                "%Y-%m-%dT%H:%M",
            ],
            Self::DmyDotSpace => &[
                "%d.%m.%Y %H:%M:%S%.f",
                "%d.%m.%Y %H:%M:%S",
                "%d.%m.%Y %H:%M",
            ],
            Self::DmySlashSpace => &[
                "%d/%m/%Y %H:%M:%S%.f",
                "%d/%m/%Y %H:%M:%S",
                "%d/%m/%Y %H:%M",
            ],
            Self::MdySlashSpace => &[
                "%m/%d/%Y %H:%M:%S%.f",
                "%m/%d/%Y %H:%M:%S",
                "%m/%d/%Y %H:%M",
            ],
            // `%#z` reads `+02:00`, `+0200` and `+02` (Postgres prints a
            // whole-hour offset that way). A zone written as a word and a
            // space before the offset are settled by `normalise_zone`
            // before reaching these patterns.
            Self::YmdDashSpaceTz => &[
                "%Y-%m-%d %H:%M:%S%.f%#z",
                "%Y-%m-%d %H:%M:%S%#z",
                "%Y-%m-%d %H:%M%#z",
            ],
            Self::YmdDashTTz => &[
                "%Y-%m-%dT%H:%M:%S%.f%#z",
                "%Y-%m-%dT%H:%M:%S%#z",
                "%Y-%m-%dT%H:%M%#z",
            ],
        }
    }
}

/// Whether `t` (trimmed) could end in a zone: a `+` or `-` after the 10
/// characters of the date, or a trailing letter (`Z`, `UTC`, `GMT`). A plain
/// value fails this at once, so it never pays for the zone-aware attempt.
/// Bytes, not chars: `+`, `-` and ASCII letters are whole characters in
/// UTF-8, so the answer is the same, and `contains` with a list of chars took
/// ~120 ns a value (340 ms to compare two 350,000-row Parquet files).
fn could_carry_zone(t: &str) -> bool {
    t.get(10..)
        .is_some_and(|r| r.bytes().any(|b| b == b'+' || b == b'-'))
        || t.as_bytes().last().is_some_and(u8::is_ascii_alphabetic)
}

/// One date-and-time value read with its layout's pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// The moment: in UTC when the value carried a zone, else its clock as
    /// written.
    pub moment: chrono::NaiveDateTime,
    /// The offset the value was written with, `None` when it had none.
    pub zone: Option<chrono::FixedOffset>,
}

/// `s` read with whichever of the two ISO layouts fits, zone or not.
pub fn read_iso(s: &str) -> Option<Reading> {
    DateTimeLayout::YmdDashSpace
        .read(s)
        .or_else(|| DateTimeLayout::YmdDashT.read(s))
}

/// The moment in UTC and the offset of a date and time that names its own
/// zone. A CSV's cells keep the text of the file, `2020-07-01T09:35:48+02:00`,
/// so a writer that types dates asks this before reading one as a clock.
pub fn zoned_moment(s: &str) -> Option<(chrono::NaiveDateTime, chrono::FixedOffset)> {
    if !could_carry_zone(s.trim()) {
        return None;
    }
    let reading = read_iso(s)?;
    Some((reading.moment, reading.zone?))
}

/// The clock a date and time that names its own offset shows: 02:00 for
/// `2024-10-27 02:00:00+01:00`. For what reads a column by its clocks: a cell
/// in an hour a clock change repeats carries its offset ([`clock_text_in`]),
/// and was left out as no date.
pub fn own_clock(s: &str) -> Option<chrono::NaiveDateTime> {
    let (utc, offset) = zoned_moment(s)?;
    utc.checked_add_offset(offset)
}

/// How a moment is written into a `DateTime` cell: whole seconds bare,
/// fractions only when there are any.
pub fn format_moment(m: chrono::NaiveDateTime) -> String {
    m.format("%Y-%m-%d %H:%M:%S%.f").to_string()
}

/// One name per offset, so equal zones count once: `UTC` for zero,
/// otherwise `+02:00` / `-05:30`.
pub fn zone_name(offset: chrono::FixedOffset) -> String {
    let secs = offset.local_minus_utc();
    if secs == 0 {
        return "UTC".to_string();
    }
    let sign = if secs < 0 { '-' } else { '+' };
    let minutes = secs.unsigned_abs() / 60;
    format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

/// `utc` as the clock reads in `zone`: a name [`zone_name`] gives
/// (`UTC`, `+02:00`) or an IANA name (`Europe/Berlin`).
pub fn clock_in(utc: chrono::NaiveDateTime, zone: &str) -> chrono::NaiveDateTime {
    use chrono::TimeZone;
    if zone == "UTC" {
        return utc;
    }
    if let Ok(offset) = zone.parse::<chrono::FixedOffset>() {
        return offset.from_utc_datetime(&utc).naive_local();
    }
    zone.parse::<chrono_tz::Tz>()
        .map_or(utc, |tz| tz.from_utc_datetime(&utc).naive_local())
}

/// Whether `clock` shows twice in `tz`: the hour put back in autumn.
pub fn twice_in(clock: chrono::NaiveDateTime, tz: &chrono_tz::Tz) -> bool {
    use chrono::TimeZone;
    matches!(
        tz.from_local_datetime(&clock),
        chrono::LocalResult::Ambiguous(..)
    )
}

/// `utc` as a `DateTime` cell of a column in `zone` spells it: the clock, with
/// the offset written out when the zone shows that clock twice. pandas, DuckDB
/// and Postgres show the offset beside every zoned clock; Octa shows it only
/// where the clock alone names two moments, and a cell naming its own offset
/// is its own moment everywhere else in Octa. Without it the second 02:30 of
/// an autumn night came back as the first, an hour early.
pub fn clock_text_in(utc: chrono::NaiveDateTime, zone: &str) -> String {
    use chrono::{Offset, TimeZone};
    let clock = clock_in(utc, zone);
    let text = format_moment(clock);
    match zone.trim().parse::<chrono_tz::Tz>() {
        Ok(tz) if twice_in(clock, &tz) => {
            format!("{text}{}", tz.offset_from_utc_datetime(&utc).fix())
        }
        _ => text,
    }
}

/// The moment `clock` reads in `zone`, in UTC: [`clock_in`] backwards. The
/// earliest reading for an hour a clock change repeats (as Python, chrono and
/// JavaScript's Temporal take it; readers write the later one with its offset,
/// see [`clock_text_in`]); `None` for an hour it skips or a zone nobody knows.
pub fn utc_of(clock: chrono::NaiveDateTime, zone: &str) -> Option<chrono::NaiveDateTime> {
    use chrono::TimeZone;
    let zone = zone.trim();
    if zone == "UTC" {
        return Some(clock);
    }
    match zone.parse::<chrono::FixedOffset>() {
        Ok(offset) => offset
            .from_local_datetime(&clock)
            .earliest()
            .map(|m| m.naive_utc()),
        Err(_) => zone
            .parse::<chrono_tz::Tz>()
            .ok()?
            .from_local_datetime(&clock)
            .earliest()
            .map(|m| m.naive_utc()),
    }
}

/// A date and time `cell` of a column typed `data_type` as the clock in UTC,
/// for a writer that reads a bare clock as UTC (a server, a database file).
/// A zoned column's cells are clocks in its zone, so `+02:00` 09:35 goes out
/// as 07:35. A cell that names its own zone is its own moment, whatever the
/// column says. `None` when nothing changes: no zone, UTC already, or a cell
/// that is not a date and time.
pub fn utc_cell(cell: &CellValue, data_type: &str) -> Option<CellValue> {
    let CellValue::DateTime(s) = cell else {
        return None;
    };
    if let Some((utc, _)) = zoned_moment(s) {
        return Some(CellValue::DateTime(format_moment(utc)));
    }
    let zone = crate::data::timestamp_timezone(data_type).filter(|z| *z != "UTC")?;
    utc_text(s, zone).map(CellValue::DateTime)
}

/// The text of a `DateTime` cell, a clock in `zone`, as the clock in UTC.
/// `None` when the text is not a date and time Octa wrote.
pub fn utc_text(clock: &str, zone: &str) -> Option<String> {
    let t = clock.trim();
    let clock = chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S"))
        .ok()?;
    utc_of(clock, zone).map(format_moment)
}

/// Every zoned column of `table` moved to UTC, cells and type, and every cell
/// that names its own zone, for a writer that takes the clock as it stands
/// (the SQL workspace holds a zoned column's clock, so a file written from it
/// would keep the clock and lose the moment).
pub fn zones_to_utc(table: &mut DataTable) {
    for col in 0..table.columns.len() {
        column_to_utc(table, col);
    }
}

fn column_to_utc(table: &mut DataTable, col: usize) {
    let data_type = table.columns[col].data_type.clone();
    for row in &mut table.rows {
        if let Some(utc) = row.get(col).and_then(|c| utc_cell(c, &data_type)) {
            row[col] = utc;
        }
    }
    if crate::data::timestamp_timezone(&data_type).is_some_and(|z| z != "UTC") {
        table.columns[col].data_type = datetime_type(Some("UTC"));
    }
}

/// `cell` of a column typed `from` as the clock a column typed `to` shows at the same
/// moment. `None` when nothing changes: `to` names no zone, the cell is no date and
/// time, or nobody says which zone it is in (it then counts as `to`'s).
pub fn moved_to_zone(cell: &CellValue, from: &str, to: &str) -> Option<CellValue> {
    let CellValue::DateTime(s) = cell else {
        return None;
    };
    let zone = crate::data::timestamp_timezone(to)?;
    let moment = match zoned_moment(s) {
        Some((utc, _)) => utc,
        None => {
            let own = crate::data::timestamp_timezone(from).filter(|z| *z != zone)?;
            utc_of(read_iso(s)?.moment, own)?
        }
    };
    Some(CellValue::DateTime(clock_text_in(moment, zone)))
}

/// Give `table`, an answer from SQL, the column types of `columns`, the table its rows
/// go back into. A cell that SQL answered in another zone than its new column names
/// (or as text with its own offset, see `sql::by_moment`) moves to that column's clock.
pub fn take_types(table: &mut DataTable, columns: &[crate::data::ColumnInfo]) {
    for (col, to) in columns.iter().enumerate().take(table.columns.len()) {
        if crate::data::timestamp_timezone(&to.data_type).is_none() {
            continue;
        }
        let from = table.columns[col].data_type.clone();
        for cell in table.rows.iter_mut().filter_map(|row| row.get_mut(col)) {
            let moved = match &*cell {
                CellValue::String(s) if zoned_moment(s).is_some() => {
                    moved_to_zone(&CellValue::DateTime(s.clone()), &from, &to.data_type)
                }
                cell => moved_to_zone(cell, &from, &to.data_type),
            };
            if let Some(moved) = moved {
                *cell = moved;
            }
        }
    }
    table.columns = columns.to_vec();
}

/// The columns of `tables` that carry one name, as `(table, column)` pairs, for
/// [`on_one_clock`].
pub fn named_alike(tables: &[&DataTable]) -> Vec<Vec<(usize, usize)>> {
    let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (t, table) in tables.iter().enumerate() {
        for (c, column) in table.columns.iter().enumerate() {
            let group = *at.entry(column.name.as_str()).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[group].push((t, c));
        }
    }
    groups
}

/// `tables` with the columns of each group on one clock, for code about to compare
/// them: a cell holds the clock in its column's zone, so `10:00` in Berlin and `09:00`
/// in London are one moment and two texts. A group whose columns name different zones,
/// or of which one names a zone and another holds cells that bring their own (a CSV's
/// `..+02:00`), goes to UTC; a table nothing changes in is handed back as it is. A
/// column that names no zone keeps its clocks, since nobody knows where they are.
// ponytail: copies the whole table to move one column; copy the column alone if memory says so.
pub fn on_one_clock<'a>(
    tables: &[&'a DataTable],
    groups: &[Vec<(usize, usize)>],
) -> Vec<std::borrow::Cow<'a, DataTable>> {
    use std::borrow::Cow;
    let mut out: Vec<Cow<'a, DataTable>> = tables.iter().map(|t| Cow::Borrowed(*t)).collect();
    let zone =
        |t: usize, c: usize| crate::data::timestamp_timezone(&tables[t].columns[c].data_type);
    let brings_its_own = |t: usize, c: usize| {
        let table = tables[t];
        is_datetime_type(&table.columns[c].data_type)
            && any_row(
                table.row_count(),
                |r| matches!(table.get(r, c), Some(CellValue::DateTime(s)) if zoned_moment(s).is_some()),
            )
    };
    for group in groups {
        let mut zones = group.iter().filter_map(|&(t, c)| zone(t, c));
        let Some(first) = zones.next() else {
            continue;
        };
        if zones.all(|z| z == first) && !group.iter().any(|&(t, c)| brings_its_own(t, c)) {
            continue;
        }
        for &(t, c) in group {
            let table = out[t].to_mut();
            table.apply_edits();
            column_to_utc(table, c);
        }
    }
    out
}

/// Whether `test` holds for any row below `rows`, a large table's rows shared
/// out over every core: each cell is its own string on the heap, so a column
/// scan waits on memory, and two 350,000-row Parquet files took 240 ms on one.
fn any_row(rows: usize, test: impl Fn(usize) -> bool + Sync) -> bool {
    const ALONE: usize = 65_536;
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get());
    if rows < ALONE || threads == 1 {
        return (0..rows).any(test);
    }
    let chunk = rows.div_ceil(threads);
    let test = &test;
    std::thread::scope(|s| {
        let parts: Vec<_> = (0..rows)
            .step_by(chunk)
            .map(|from| s.spawn(move || (from..(from + chunk).min(rows)).any(test)))
            .collect();
        parts
            .into_iter()
            .any(|p| p.join().expect("a zone check panicked"))
    })
}

/// How many values of a column carry each zone, and how many carry none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ZoneMix {
    /// Zone name and count, most values first, ties by name.
    pub zones: Vec<(String, usize)>,
    /// Values read as a date and time without a zone.
    pub none: usize,
}

impl ZoneMix {
    /// Values that carried a zone.
    pub fn zoned(&self) -> usize {
        self.zones.iter().map(|(_, n)| n).sum()
    }

    /// More than one zone, or zoned and zone-less values side by side.
    pub fn is_mixed(&self) -> bool {
        self.zones.len() + usize::from(self.none > 0) > 1
    }

    /// `UTC 980, +02:00 15, no zone 5`, with `no_zone` in the reader's
    /// language.
    pub fn summary(&self, no_zone: &str) -> String {
        let mut parts: Vec<String> = self
            .zones
            .iter()
            .map(|(zone, n)| format!("{zone} {n}"))
            .collect();
        if self.none > 0 {
            parts.push(format!("{no_zone} {}", self.none));
        }
        parts.join(", ")
    }

    /// The zone a column converted from these values names in its type,
    /// where `zoneless` is the zone the values without one are read in
    /// (`None` when they stay text): none when no value carries a zone, the
    /// zone they all share, or UTC when they differ.
    pub fn column_zone(&self, zoneless: Option<&str>) -> Option<String> {
        let (first, _) = self.zones.first()?;
        let zoneless = zoneless.filter(|_| self.none > 0);
        let one = self.zones.len() == 1 && zoneless.is_none_or(|z| z == first);
        Some(if one {
            first.clone()
        } else {
            "UTC".to_string()
        })
    }
}

/// Count the zones of `values` read with `layout`'s pair. A value the layout
/// does not read is not counted.
pub fn zone_mix<'a>(values: impl IntoIterator<Item = &'a str>, layout: DateTimeLayout) -> ZoneMix {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut none = 0;
    for value in values {
        match layout.read(value) {
            Some(Reading { zone: Some(z), .. }) => *counts.entry(zone_name(z)).or_default() += 1,
            Some(_) => none += 1,
            None => {}
        }
    }
    let mut zones: Vec<(String, usize)> = counts.into_iter().collect();
    zones.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ZoneMix { zones, none }
}

/// Zones written as a word that mean UTC everywhere. Abbreviations such as
/// `CET` or `CST` are left out on purpose: `CST` is China, Cuba or the US
/// Midwest depending on who wrote it, and a wrong guess moves every value.
const UTC_WORDS: [&str; 3] = ["UTC", "GMT", "Z"];

/// Rewrite the end of a datetime so one numeric offset pattern reads it:
/// a trailing `UTC`, `GMT` or `Z` (any case, with or without a space before
/// it, as BigQuery writes `2020-07-01 07:35:48 UTC`) becomes `+00:00`, and a
/// space before a numeric offset (`07:35:48 +02:00`) is dropped.
fn normalise_zone(s: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    for word in UTC_WORDS {
        let Some(cut) = s.len().checked_sub(word.len()) else {
            continue;
        };
        if let (Some(rest), Some(tail)) = (s.get(..cut), s.get(cut..))
            && tail.eq_ignore_ascii_case(word)
        {
            return Cow::Owned(format!("{}+00:00", rest.trim_end()));
        }
    }
    if let Some((head, tail)) = s.rsplit_once(' ')
        && let Some(digits) = tail.strip_prefix(['+', '-'])
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit() || c == ':')
    {
        return Cow::Owned(format!("{}{tail}", head.trim_end()));
    }
    Cow::Borrowed(s)
}

/// Result of a column-wide inference pass.
#[derive(Debug, Clone)]
pub enum InferOutcome {
    /// No layout matches every non-null value.
    Skip,
    /// Exactly one date layout matches every non-null value.
    PromotedDate(DateLayout),
    /// Exactly one datetime layout matches every non-null value, with the
    /// zone every value carries (none for a plain layout).
    PromotedDateTime(DateTimeLayout, Option<chrono::FixedOffset>),
    /// Multiple date layouts match (e.g. DD/MM and MM/DD both consistent).
    /// The UI must ask the user which to use. Sample values are included so
    /// the dialog can show concrete examples.
    AmbiguousDate {
        candidates: Vec<DateLayout>,
        samples: Vec<String>,
    },
    /// Multiple datetime layouts match.
    AmbiguousDateTime {
        candidates: Vec<DateTimeLayout>,
        samples: Vec<String>,
    },
    /// No single layout matches every value, but the closest date/datetime
    /// layout matches *most* of them - the column looks date-shaped yet some
    /// values cannot be parsed, so it stays text. Carries the closest layout's
    /// label, how many of `total` non-null values parsed, and a few offending
    /// raw values so the UI can explain why promotion was skipped.
    Failed {
        label: &'static str,
        parsed: usize,
        total: usize,
        failures: Vec<String>,
    },
    /// Every value is a date and time in one ISO layout, but the zones
    /// differ, or some values have one and others none. Converting would
    /// move them all to UTC and lose which zone each was written in, so the
    /// column stays text and Change type settles it.
    MixedZones { mix: ZoneMix },
}

/// How many leading values decide which layouts are worth reading a whole
/// column for.
const PLAUSIBLE_SAMPLE: usize = 1000;

/// The layouts that parse more than half of `sample`. A layout at half or
/// below can neither take the column (that needs every value) nor make it a
/// near miss (that needs most of them), so only these read the whole column:
/// a text column is decided on its first values instead of fourteen passes
/// over every row.
// ponytail: a column whose layout only starts after the sample reports no
// near miss; widen PLAUSIBLE_SAMPLE if that ever matters.
fn plausible_layouts(sample: &[&str]) -> (Vec<DateLayout>, Vec<DateTimeLayout>) {
    let most = |parses: &dyn Fn(&str) -> bool| {
        sample.iter().filter(|v| parses(v)).count() * 2 > sample.len()
    };
    let dates = DateLayout::ALL
        .iter()
        .copied()
        .filter(|l| most(&|s| l.parse(s).is_some()))
        .collect();
    // One candidate per pair: its plain form, which `read` tests with the
    // zoned one.
    let datetimes = DateTimeLayout::ALL
        .iter()
        .copied()
        .filter(|l| l.pair().0 == *l)
        .filter(|l| most(&|s| l.read(s).is_some()))
        .collect();
    (dates, datetimes)
}

/// Whether column `col_idx` is text whose first values look like dates, read
/// without walking the column: the cheap test that picks which columns a
/// background date check copies.
pub fn column_looks_like_dates(table: &DataTable, col_idx: usize) -> bool {
    let Some(col) = table.columns.get(col_idx) else {
        return false;
    };
    if col.data_type != "Utf8" && col.data_type != "LargeUtf8" {
        return false;
    }
    let mut sample = Vec::new();
    for row in 0..table.row_count() {
        match table.get(row, col_idx) {
            Some(c) if cell_text(c).is_some_and(|s| !s.trim().is_empty()) => {
                sample.extend(cell_text(c));
            }
            Some(c) if cell_text(c).is_some() => {}
            Some(CellValue::Null) | None => {}
            Some(_) => return false,
        }
        if sample.len() == PLAUSIBLE_SAMPLE {
            break;
        }
    }
    let (dates, datetimes) = plausible_layouts(&sample);
    !(dates.is_empty() && datetimes.is_empty())
}

/// Inspect a column of strings and report what date/datetime layout - if any
/// - every non-null value matches.
pub fn infer_column(values: &[Option<&str>]) -> InferOutcome {
    let non_null: Vec<&str> = values
        .iter()
        .copied()
        .filter_map(|v| v.filter(|s| !s.trim().is_empty()))
        .collect();
    if non_null.is_empty() {
        return InferOutcome::Skip;
    }
    let (dates, datetimes) = plausible_layouts(&non_null[..non_null.len().min(PLAUSIBLE_SAMPLE)]);
    if dates.is_empty() && datetimes.is_empty() {
        return InferOutcome::Skip;
    }

    let date_passing: Vec<DateLayout> = dates
        .iter()
        .copied()
        .filter(|layout| non_null.iter().all(|v| layout.parse(v).is_some()))
        .collect();

    if !date_passing.is_empty() {
        return match date_passing.len() {
            1 => InferOutcome::PromotedDate(date_passing[0]),
            _ => InferOutcome::AmbiguousDate {
                candidates: date_passing,
                samples: sample_values(&non_null),
            },
        };
    }

    // `datetimes` holds one candidate per pair (its plain form), so each is
    // read over the column once.
    let dt_passing: Vec<DateTimeLayout> = datetimes
        .iter()
        .copied()
        .filter(|layout| non_null.iter().all(|v| layout.read(v).is_some()))
        .collect();
    // A promotion takes the zone-aware form when a value carries a zone.
    let zoned_form = |plain: DateTimeLayout, zoned: bool| match plain.pair() {
        (_, Some(z)) if zoned => z,
        _ => plain,
    };

    match dt_passing.len() {
        0 => best_near_miss(&non_null, &dates, &datetimes),
        1 => {
            let mix = zone_mix(non_null.iter().copied(), dt_passing[0]);
            if mix.is_mixed() {
                InferOutcome::MixedZones { mix }
            } else {
                // Not mixed: every value has this zone, or none has one.
                let zone = dt_passing[0].read(non_null[0]).and_then(|r| r.zone);
                InferOutcome::PromotedDateTime(zoned_form(dt_passing[0], zone.is_some()), zone)
            }
        }
        _ => InferOutcome::AmbiguousDateTime {
            candidates: dt_passing
                .iter()
                .map(|&l| {
                    let zoned = l
                        .pair()
                        .1
                        .is_some_and(|z| non_null.iter().any(|v| z.parse_zoned(v).is_some()));
                    zoned_form(l, zoned)
                })
                .collect(),
            samples: sample_values(&non_null),
        },
    }
}

/// When no layout matches every value, find the one of `dates` / `datetimes`
/// (the plausible ones) that matches the most and decide whether the column
/// is a "near miss" worth flagging. Returns
/// [`InferOutcome::Failed`] when the best layout parses a majority (> 50%) but
/// not all of the non-null values; otherwise [`InferOutcome::Skip`] (the column
/// just isn't a date). Up to five offending values are captured for the notice.
fn best_near_miss(
    non_null: &[&str],
    dates: &[DateLayout],
    datetimes: &[DateTimeLayout],
) -> InferOutcome {
    let total = non_null.len();
    if total == 0 {
        return InferOutcome::Skip;
    }
    let mut best_label = "";
    let mut best_parsed = 0usize;
    let mut best_failures: Vec<String> = Vec::new();

    {
        let mut consider = |label: &'static str, parses: &dyn Fn(&str) -> bool| {
            let mut parsed = 0usize;
            let mut failures: Vec<String> = Vec::new();
            for v in non_null {
                if parses(v) {
                    parsed += 1;
                } else if failures.len() < 5 {
                    failures.push((*v).to_string());
                }
            }
            if parsed > best_parsed {
                best_parsed = parsed;
                best_label = label;
                best_failures = failures;
            }
        };

        for layout in dates {
            consider(layout.label(), &|s| layout.parse(s).is_some());
        }
        for layout in datetimes {
            consider(layout.label(), &|s| layout.read(s).is_some());
        }
    }

    // Majority match but not unanimous: looks like dates, some values bad.
    if best_parsed * 2 > total && best_parsed < total {
        InferOutcome::Failed {
            label: best_label,
            parsed: best_parsed,
            total,
            failures: best_failures,
        }
    } else {
        InferOutcome::Skip
    }
}

fn sample_values(non_null: &[&str]) -> Vec<String> {
    non_null.iter().take(5).map(|s| s.to_string()).collect()
}

/// Apply a single date layout to every value in `col_idx`, rewriting
/// `CellValue::String` cells in-place to `CellValue::Date` and updating the
/// column's data_type. Cells that fail to parse become `CellValue::Null` -
/// callers should only invoke this with a layout produced by
/// [`infer_column`], where every non-null value is known to parse.
pub fn apply_date(table: &mut DataTable, col_idx: usize, layout: DateLayout) {
    if col_idx >= table.columns.len() {
        return;
    }
    let n = table.row_count();
    for row in 0..n {
        if let Some(v) = table.get(row, col_idx).and_then(|c| date_cell(c, layout)) {
            table.rows[row][col_idx] = v;
        }
    }
    table.columns[col_idx].data_type = DATE_TYPE.to_string();
}

/// Mirror of [`apply_date`] for datetime layouts. A zoned layout keeps
/// `zone` (UTC when none is given): the type names it and each cell holds the
/// clock in it.
pub fn apply_datetime(
    table: &mut DataTable,
    col_idx: usize,
    layout: DateTimeLayout,
    zone: Option<chrono::FixedOffset>,
) {
    if col_idx >= table.columns.len() {
        return;
    }
    let n = table.row_count();
    for row in 0..n {
        if let Some(v) = table
            .get(row, col_idx)
            .and_then(|c| datetime_cell(c, layout, zone))
        {
            table.rows[row][col_idx] = v;
        }
    }
    table.columns[col_idx].data_type = promoted_datetime_type(layout, zone);
}

/// The column type [`apply_date`] gives a promoted column.
pub const DATE_TYPE: &str = "Date32";
/// The type of a date-and-time column without a zone.
pub const DATETIME_TYPE: &str = "Timestamp(Microsecond, None)";

/// The type of a date-and-time column Octa makes: zone-less, or naming the
/// zone its cells' clocks are in (`Timestamp(Microsecond, Some("UTC"))`).
/// [`crate::data::timestamp_timezone`] reads the zone back.
pub fn datetime_type(zone: Option<&str>) -> String {
    zone.map_or_else(
        || DATETIME_TYPE.to_string(),
        |z| format!("Timestamp(Microsecond, Some({z:?}))"),
    )
}

/// The type [`apply_datetime`] gives a column read with `layout` in `zone`.
pub fn promoted_datetime_type(layout: DateTimeLayout, zone: Option<chrono::FixedOffset>) -> String {
    datetime_type(layout.column_zone(zone).map(zone_name).as_deref())
}

/// Whether a column type is a date and time, with or without a zone.
pub fn is_datetime_type(data_type: &str) -> bool {
    data_type.starts_with("Timestamp")
}

/// How a writer with date types stores a column (ODS, Avro, ORC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredDate {
    Date,
    /// `nanos` when the type counts nanoseconds.
    DateTime {
        nanos: bool,
    },
}

/// Column `col` as dates or dates and times, or `None` to keep its text: the
/// type says neither, or a cell does not read as one (a value a change of
/// type left as text), which a typed column could only drop.
pub fn stored_date(table: &DataTable, col: usize) -> Option<StoredDate> {
    let data_type = &table.columns.get(col)?.data_type;
    // `DateTime` is the name several readers give (SAS, SPSS, dBASE), so it
    // is asked before the date names it starts like.
    let kind = if is_datetime_type(data_type) || data_type == "DateTime" {
        StoredDate::DateTime {
            nanos: crate::data::counts_nanoseconds(data_type),
        }
    } else if data_type.starts_with("Date") {
        StoredDate::Date
    } else {
        return None;
    };
    let reads = |cell: &CellValue| match kind {
        StoredDate::Date => cell_days(cell).is_some(),
        StoredDate::DateTime { nanos } => {
            cell_clock(cell).is_some_and(|c| !nanos || c.and_utc().timestamp_nanos_opt().is_some())
        }
    };
    (0..table.row_count())
        .all(|r| match table.get(r, col) {
            None | Some(CellValue::Null) => true,
            Some(cell) => reads(cell),
        })
        .then_some(kind)
}

/// Days since 1970-01-01 of a `Date` cell.
pub fn cell_days(cell: &CellValue) -> Option<i32> {
    let CellValue::Date(s) = cell else {
        return None;
    };
    let day = chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()?;
    i32::try_from((day - chrono::NaiveDate::from_ymd_opt(1970, 1, 1)?).num_days()).ok()
}

/// The clock of a `DateTime` cell, a `Date` cell at midnight. A cell that
/// names its own zone gives its moment in UTC.
pub fn cell_clock(cell: &CellValue) -> Option<chrono::NaiveDateTime> {
    match cell {
        CellValue::DateTime(s) => read_iso(s).map(|r| r.moment),
        CellValue::Date(s) => chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0),
        _ => None,
    }
}

/// The text of a cell in a text column. The CSV reader types each cell alone,
/// so a column of date-and-time text holds `String` and `Date`/`DateTime`
/// cells (the latter still carry the original text); all three count as text.
fn cell_text(cell: &CellValue) -> Option<&str> {
    match cell {
        CellValue::String(s) | CellValue::Date(s) | CellValue::DateTime(s) => Some(s),
        _ => None,
    }
}

/// The cell [`apply_date`] writes in place of `cell`, or `None` to leave it.
pub fn date_cell(cell: &CellValue, layout: DateLayout) -> Option<CellValue> {
    cell_text(cell).map(|s| layout.parse(s).map_or(CellValue::Null, CellValue::Date))
}

/// The cell [`apply_datetime`] writes in place of `cell`, or `None` to leave
/// it. A zoned value becomes the clock in the column's zone.
pub fn datetime_cell(
    cell: &CellValue,
    layout: DateTimeLayout,
    zone: Option<chrono::FixedOffset>,
) -> Option<CellValue> {
    use chrono::TimeZone;
    let zone = layout.column_zone(zone);
    cell_text(cell).map(|s| {
        let clock = match zone {
            Some(z) => layout
                .parse_zoned(s)
                .map(|(utc, _)| z.from_utc_datetime(&utc).naive_local()),
            None => layout.parse_naive(s),
        };
        clock.map_or(CellValue::Null, |m| CellValue::DateTime(format_moment(m)))
    })
}

/// Whether a column is a candidate for the inference pass: must be string-
/// typed (`Utf8`) and contain `CellValue::String`-shaped data. Already-typed
/// columns are skipped - readers that produce typed dates (Parquet, Arrow,
/// SQLite, etc.) are authoritative.
pub fn column_is_candidate(table: &DataTable, col_idx: usize) -> bool {
    let Some(col) = table.columns.get(col_idx) else {
        return false;
    };
    if col.data_type != "Utf8" && col.data_type != "LargeUtf8" {
        return false;
    }
    let n = table.row_count();
    if n == 0 {
        return false;
    }
    let mut has_string = false;
    for row in 0..n {
        match table.get(row, col_idx) {
            Some(c) if cell_text(c).is_some() => has_string = true,
            Some(CellValue::Null) => {}
            _ => return false,
        }
    }
    has_string
}

/// Collect a column's values as `Option<&str>` for [`infer_column`]. Strings
/// pass through, nulls become `None`, anything else flips the column out of
/// the candidate pool by returning an empty vec.
pub fn collect_column_strings(table: &DataTable, col_idx: usize) -> Vec<Option<&str>> {
    let n = table.row_count();
    let mut out = Vec::with_capacity(n);
    for row in 0..n {
        match table.get(row, col_idx) {
            Some(c) if cell_text(c).is_some() => out.push(cell_text(c)),
            Some(CellValue::Null) => out.push(None),
            _ => return Vec::new(),
        }
    }
    out
}

#[cfg(test)]
#[path = "date_infer_tests.rs"]
mod tests;

/// A layout or number style label (`DD.MM.YYYY (European)`) with its note in
/// the user's language, for the GUI. The pattern itself is not words and
/// stays as written; `label()` stays English for the CLI and MCP.
pub fn label_in_language(label: &str) -> String {
    let t = crate::i18n::t;
    label
        .replace("(European)", &format!("({})", t("gui.note_european")))
        .replace("(US)", &format!("({})", t("gui.note_us")))
        .replace("(English)", &format!("({})", t("gui.note_english")))
}
