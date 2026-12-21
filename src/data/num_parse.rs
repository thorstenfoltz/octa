//! Detection and parsing of numbers written in the English (`1,234.56`) and
//! European (`1.234,56`) conventions.
//!
//! Rust's `str::parse::<f64>()` accepts only the bare English form, so a German
//! or French export arrives as text and stays text: no sums, no sorting by
//! size, no arithmetic. This module decides per **column**, never per cell,
//! because a single `1,234` is genuinely ambiguous and only its neighbours can
//! resolve it.
//!
//! Shaped deliberately like `date_infer`: classify, infer for a column, apply.

use crate::data::{CellValue, DataTable};

/// Which convention a value or column is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberStyle {
    /// `1,234.56` - comma groups, dot decimal.
    English,
    /// `1.234,56` - dot (or space) groups, comma decimal.
    European,
}

impl NumberStyle {
    /// Label for the ambiguity dialog and the banner. ASCII only (egui font).
    pub fn label(self) -> &'static str {
        match self {
            NumberStyle::English => "1,234.56 (English)",
            NumberStyle::European => "1.234,56 (European)",
        }
    }
}

/// What a single value tells us on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueStyle {
    /// The value can only be read one way.
    Certain(NumberStyle),
    /// Numeric, but readable either way (`1,234`, `1.234`, `1234`).
    Ambiguous,
    /// Not a number under either convention.
    NotNumeric,
}

/// What to do with a whole column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberOutcome {
    /// Leave the column alone.
    Skip,
    /// Convert it, reading values in this style.
    Promote(NumberStyle),
    /// Numeric but undecidable: the GUI asks, headless callers leave it as text.
    Ambiguous,
}

/// Group separators that are not `.` or `,`: ordinary space, non-breaking
/// space (U+00A0) and thin space (U+2009), all three of which turn up in
/// French and Scandinavian exports.
const SPACE_SEPARATORS: [char; 3] = [' ', '\u{00a0}', '\u{2009}'];

/// Is `integer_part` a valid integer with `group` as its thousands separator?
///
/// Groups after the first must be exactly three digits and the first one to
/// three. This is the guard that keeps `31.12.2024` out of the number pass:
/// its groups are 2 and 4 digits, valid under no convention.
fn grouping_ok(integer_part: &str, group: char) -> bool {
    if integer_part.is_empty() {
        return false;
    }
    if !integer_part.contains(group) {
        return integer_part.chars().all(|c| c.is_ascii_digit());
    }
    let parts: Vec<&str> = integer_part.split(group).collect();
    if parts[0].is_empty() || parts[0].len() > 3 {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        && parts[1..].iter().all(|p| p.len() == 3)
}

/// Does the whole value parse as a number under `style`?
fn value_valid_for(cleaned: &str, style: NumberStyle) -> bool {
    let (group, decimal) = match style {
        NumberStyle::English => (',', '.'),
        NumberStyle::European => ('.', ','),
    };
    let mut parts = cleaned.splitn(2, decimal);
    let integer_part = parts.next().unwrap_or("");
    if let Some(fraction) = parts.next()
        && (fraction.is_empty() || !fraction.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    grouping_ok(integer_part, group)
}

/// Classify one value. The rules, in order:
///
/// - Both separators present: the **last** one is the decimal mark.
/// - One separator repeated (`1.234.567`) is grouping, so the other
///   convention's decimal mark is implied.
/// - One separator followed by exactly three digits is ambiguous.
/// - One separator followed by anything else is that convention's decimal mark.
/// - Space grouping only ever pairs with a comma decimal.
pub fn classify_value(s: &str) -> ValueStyle {
    let t = s.trim();
    if t.is_empty() {
        return ValueStyle::NotNumeric;
    }
    let body = t.strip_prefix(['-', '+']).unwrap_or(t);
    let has_space = body.chars().any(|c| SPACE_SEPARATORS.contains(&c));
    let cleaned: String = body
        .chars()
        .filter(|c| !SPACE_SEPARATORS.contains(c))
        .collect();
    if cleaned.is_empty()
        || !cleaned
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return ValueStyle::NotNumeric;
    }

    let dots = cleaned.matches('.').count();
    let commas = cleaned.matches(',').count();

    let candidate = match (dots, commas) {
        // A bare number carries no evidence either way.
        (0, 0) => return ValueStyle::Ambiguous,
        (d, c) if d > 0 && c > 0 => {
            if cleaned.rfind(',') > cleaned.rfind('.') {
                NumberStyle::European
            } else {
                NumberStyle::English
            }
        }
        (d, 0) if d > 1 => NumberStyle::European,
        (0, c) if c > 1 => NumberStyle::English,
        (1, 0) => {
            let tail = cleaned.rsplit('.').next().unwrap_or("");
            if tail.len() == 3 {
                // 1.234 reads as European grouping or English decimal.
                return if value_valid_for(&cleaned, NumberStyle::European) {
                    ValueStyle::Ambiguous
                } else {
                    ValueStyle::NotNumeric
                };
            }
            NumberStyle::English
        }
        (0, 1) => {
            let tail = cleaned.rsplit(',').next().unwrap_or("");
            if tail.len() == 3 {
                return if value_valid_for(&cleaned, NumberStyle::English) {
                    ValueStyle::Ambiguous
                } else {
                    ValueStyle::NotNumeric
                };
            }
            NumberStyle::European
        }
        _ => return ValueStyle::NotNumeric,
    };

    if has_space && candidate == NumberStyle::English {
        return ValueStyle::NotNumeric;
    }
    if value_valid_for(&cleaned, candidate) {
        ValueStyle::Certain(candidate)
    } else {
        ValueStyle::NotNumeric
    }
}

/// Parse `s` reading it in `style`. Returns `None` when it is not a number.
pub fn parse_number(s: &str, style: NumberStyle) -> Option<f64> {
    plain_text(s, style)?.parse::<f64>().ok()
}

/// `s` read in `style` and written the plain English way (`1.234,56` becomes
/// `1234.56`), digits untouched; `None` for an empty value. Not checked to be
/// a number: the caller parses it.
pub fn plain_text(s: &str, style: NumberStyle) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let (group, decimal) = match style {
        NumberStyle::English => (',', '.'),
        NumberStyle::European => ('.', ','),
    };
    let mut normalised = String::with_capacity(t.len());
    for c in t.chars() {
        if SPACE_SEPARATORS.contains(&c) || c == group {
            continue;
        }
        if c == decimal {
            normalised.push('.');
        } else {
            normalised.push(c);
        }
    }
    Some(normalised)
}

/// The cell for `s` read in `style`: an Int when whole and in range, else the
/// exact number (`decimal::number_cell`), else a float for what only a float
/// reads (an exponent). `None` when it is no number.
pub fn number_cell(s: &str, style: NumberStyle) -> Option<CellValue> {
    let plain = plain_text(s, style)?;
    if let Ok(n) = plain.parse::<i64>() {
        return Some(CellValue::Int(n));
    }
    crate::data::decimal::number_cell(&plain)
        .or_else(|| plain.parse::<f64>().ok().map(CellValue::Float))
}

/// Parse without knowing the style: the plain English form first so existing
/// behaviour is untouched, then the European reading. Used by the manual
/// "convert this column to a number" paths, where the user has already said
/// they want a number.
pub fn parse_number_relaxed(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(v) = t.parse::<f64>() {
        return Some(v);
    }
    match classify_value(t) {
        ValueStyle::Certain(style) => parse_number(t, style),
        ValueStyle::Ambiguous => parse_number(t, NumberStyle::European),
        ValueStyle::NotNumeric => None,
    }
}

/// Whole digits led by a zero (`01067`, `0007`): a postcode, part number or
/// other code, never a number, since reading it as one loses the zeros.
/// Spaces round it are ignored. Every place that guesses a type from text
/// asks this first: the CSV cell guess, the column type, the number pass and
/// the log readers.
pub fn is_zero_padded(text: &str) -> bool {
    let t = text.trim();
    t.len() > 1 && t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `text` reads as a number that would lose the zero it starts with:
/// another digit follows that zero, a sign and spaces aside (`01067`,
/// `0171 123 456`, `-007`). `0`, `0.5` and `0,5` lose nothing. Every cast
/// asks this; the guesses a reader makes ask the narrower
/// [`is_zero_padded`].
pub fn loses_leading_zero(text: &str) -> bool {
    let t = text.trim();
    let mut digits = t
        .strip_prefix(['-', '+'])
        .unwrap_or(t)
        .chars()
        .filter(|c| !c.is_whitespace());
    digits.next() == Some('0')
        && digits.next().is_some_and(|c| c.is_ascii_digit())
        && parse_number_relaxed(t).is_some()
}

/// A column worth scanning: a text column. Typed columns (`Float64`, `Date32`,
/// ...) are already numbers or dates and must not be touched.
pub fn column_is_candidate(table: &DataTable, col: usize) -> bool {
    table
        .columns
        .get(col)
        .is_some_and(|c| c.data_type == "Utf8" || c.data_type == "String")
}

/// Convert every parseable cell of `col` to a number, reading values in
/// `style`, and set the column's type. Values that do not parse become
/// `CellValue::Null`, matching what the readers do with unparseable numerics.
///
/// A column whose values are all whole numbers becomes `Int64` rather than
/// `Float64`, so `1.234` (European) reads as the integer 1234 and displays
/// without a spurious `.0`.
pub fn apply_style(table: &mut DataTable, col: usize, style: NumberStyle) {
    for row in &mut table.rows {
        let Some(cell) = row.get_mut(col) else {
            continue;
        };
        // Leave non-string cells (nulls, already-typed values) alone.
        let CellValue::String(s) = cell else {
            continue;
        };
        *cell = if s.trim().is_empty() {
            CellValue::Null
        } else {
            number_cell(s, style).unwrap_or(CellValue::Null)
        };
    }
    // Every digit kept: whole numbers are Int64, anything with a fraction an
    // exact decimal (see `column_type_from_cells`).
    let data_type =
        crate::data::column_type_from_cells(table.rows.iter().filter_map(|r| r.get(col)));
    if let Some(c) = table.columns.get_mut(col) {
        c.data_type = data_type;
    }
}

/// Promote every column whose style is certain. Ambiguous columns are left as
/// text, which is the only safe answer when there is no user to ask.
/// Returns the indices that were promoted.
pub fn promote_certain_columns(table: &mut DataTable) -> Vec<usize> {
    let mut promoted = Vec::new();
    if crate::data::times::states_its_types(table) {
        return promoted;
    }
    for col in 0..table.columns.len() {
        if !column_is_candidate(table, col) {
            continue;
        }
        // Scoped so the immutable borrow ends before `apply_style` takes a
        // mutable one. `collect_column_strings` returns an empty vec for any
        // column holding a non-string cell, which `infer_column` skips.
        let outcome = {
            let collected = crate::data::date_infer::collect_column_strings(table, col);
            infer_column(&collected)
        };
        if let NumberOutcome::Promote(style) = outcome {
            apply_style(table, col, style);
            promoted.push(col);
            // A file written the European way is written back the same way.
            if let Some(layout) = &mut table.source_layout {
                layout.decimal_comma |= style == NumberStyle::European;
            }
        }
    }
    promoted
}

/// One promoted column: its index, the style it was read in, and the strings
/// it held beforehand so a Dismiss can put them back.
pub type NumberPromotion = (usize, NumberStyle, Vec<Option<String>>);

/// GUI variant of [`promote_certain_columns`]: converts the certain columns and
/// hands back the original strings for the banner's Dismiss, plus the indices
/// of the columns that need a question asked.
pub fn promote_columns_with_snapshot(table: &mut DataTable) -> (Vec<NumberPromotion>, Vec<usize>) {
    let mut promoted = Vec::new();
    let mut ambiguous = Vec::new();
    if crate::data::times::states_its_types(table) {
        return (promoted, ambiguous);
    }
    for col in 0..table.columns.len() {
        if !column_is_candidate(table, col) {
            continue;
        }
        let outcome = {
            let collected = crate::data::date_infer::collect_column_strings(table, col);
            infer_column(&collected)
        };
        match outcome {
            NumberOutcome::Promote(style) => {
                let snapshot: Vec<Option<String>> = table
                    .rows
                    .iter()
                    .map(|r| match r.get(col) {
                        Some(CellValue::String(s)) => Some(s.clone()),
                        _ => None,
                    })
                    .collect();
                apply_style(table, col, style);
                promoted.push((col, style, snapshot));
            }
            NumberOutcome::Ambiguous => ambiguous.push(col),
            NumberOutcome::Skip => {}
        }
    }
    (promoted, ambiguous)
}

/// Decide what to do with a whole column. `values` is one entry per row,
/// `None` for null or non-string cells.
///
/// A column is promoted when at least one value is certain, no value carries
/// the opposite certainty, and every non-null value is numeric under some
/// reading. A column whose values are all ambiguous is `Ambiguous`. Anything
/// else is `Skip`, including columns of plain integers, which the readers
/// already type correctly on their own.
pub fn infer_column(values: &[Option<&str>]) -> NumberOutcome {
    let mut seen_european = false;
    let mut seen_english = false;
    let mut seen_ambiguous = false;
    let mut seen_any = false;

    for v in values.iter().flatten() {
        if v.trim().is_empty() {
            continue;
        }
        if is_zero_padded(v) {
            // A code: a decimal comma elsewhere must not turn it into 7.
            return NumberOutcome::Skip;
        }
        seen_any = true;
        match classify_value(v) {
            ValueStyle::Certain(NumberStyle::European) => seen_european = true,
            ValueStyle::Certain(NumberStyle::English) => seen_english = true,
            ValueStyle::Ambiguous => seen_ambiguous = true,
            ValueStyle::NotNumeric => return NumberOutcome::Skip,
        }
    }

    if !seen_any {
        return NumberOutcome::Skip;
    }
    match (seen_european, seen_english) {
        (true, true) => NumberOutcome::Skip,
        (true, false) => NumberOutcome::Promote(NumberStyle::European),
        (false, true) => NumberOutcome::Promote(NumberStyle::English),
        (false, false) if seen_ambiguous => {
            // All values ambiguous. A column of bare integers (`1234`) is not
            // worth a prompt: the readers already type those. Only separator
            // ambiguity (`1,234`) is worth asking about.
            if values.iter().flatten().any(|v| v.contains(['.', ','])) {
                NumberOutcome::Ambiguous
            } else {
                NumberOutcome::Skip
            }
        }
        _ => NumberOutcome::Skip,
    }
}

#[cfg(test)]
#[path = "num_parse_tests.rs"]
mod tests;
