//! Translating Octa's on-screen formatting into what a spreadsheet can hold.
//!
//! Pure and separate from the writer so the mapping decisions are unit-tested
//! without producing a workbook. The writer in `excel_reader.rs` consumes
//! [`XlsxRule`] and does no deciding of its own.

use crate::data::MarkColor;
use crate::data::conditional_format::{CondOp, CondRule};
use crate::data::num_format::NumberFormat;
use crate::data::validation::{ValidationKind, ValidationRule};

/// What a [`CondRule`] becomes in a workbook.
///
/// `Bake` means the rule cannot be expressed as a live Excel rule and its
/// colour must instead be painted onto the cells that match it today.
#[derive(Debug, Clone, PartialEq)]
pub enum XlsxRule {
    /// A `cellIs` rule. `numeric` carries the operand when it parsed as a
    /// number; otherwise the operand is the rule's text.
    Cell {
        op: CondOp,
        numeric: Option<f64>,
        text: String,
    },
    /// A `containsText` / `notContainsText` rule.
    Text { contains: bool, needle: String },
    /// A blank / non-blank rule.
    Blank { inverted: bool },
    /// Not expressible; paint the matching cells instead.
    Bake,
}

/// What a [`ValidationRule`] becomes in a workbook.
///
/// Kinds Excel has no equivalent for map to `None` and are **skipped**, not
/// approximated: the same honesty that makes [`map_rule`] bake a rule it
/// cannot express rather than emit a wrong live one. A workbook that silently
/// enforces something other than what Octa checks is worse than one that
/// enforces nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum XlsxValidation {
    /// A number, open on a side whose bound is `None`.
    Decimal { min: Option<f64>, max: Option<f64> },
    /// Text of at most this many characters.
    MaxLength(u32),
    /// The cell must not be empty.
    NotBlank,
}

/// Decide how one validation rule crosses into Excel.
///
/// `Regex` and `Unique` have no Excel counterpart, and a `Range` with no bound
/// on either side constrains nothing, so all three return `None`.
pub fn map_validation(rule: &ValidationRule) -> Option<XlsxValidation> {
    match &rule.kind {
        ValidationKind::NotNull => Some(XlsxValidation::NotBlank),
        ValidationKind::Range { min, max } if min.is_some() || max.is_some() => {
            Some(XlsxValidation::Decimal {
                min: *min,
                max: *max,
            })
        }
        ValidationKind::Range { .. } => None,
        ValidationKind::MaxLength(n) => u32::try_from(*n).ok().map(XlsxValidation::MaxLength),
        // Excel has no check-digit validation, so ID checks stay Octa's own.
        ValidationKind::Regex(_)
        | ValidationKind::Unique
        | ValidationKind::Id(_)
        | ValidationKind::CompareColumn { .. }
        | ValidationKind::OneOf(_) => None,
    }
}

/// Decide how one rule crosses into Excel.
///
/// Ordering operators over **text** bake on purpose: Excel compares text by
/// locale collation while `conditional_format::rule_matches` compares by Rust
/// string ordering, so a native rule would colour different cells than Octa.
///
/// `Eq`/`Ne`/`Contains`/`NotContains` bake when `rule.case_sensitive` is true:
/// Octa's `rule_matches` lowercases both operands unless the rule asks for
/// case sensitivity, but Excel's native equivalents are unconditionally
/// case-insensitive (`cellIs` compiles to `=`, `containsText` to `SEARCH()`),
/// so a case-sensitive native rule would colour more cells than Octa does.
///
/// `Eq`/`Ne` export with a numeric operand when `rule.value` parses as a number,
/// as Octa compares them (`42` equals `42.0`).
///
/// Accepted divergence: a number stored as text equals the number in Octa and
/// not in Excel.
pub fn map_rule(rule: &CondRule) -> XlsxRule {
    let numeric = rule.value.trim().parse::<f64>().ok();
    match rule.op {
        CondOp::Eq | CondOp::Ne if rule.case_sensitive => XlsxRule::Bake,
        CondOp::Eq | CondOp::Ne => XlsxRule::Cell {
            op: rule.op,
            numeric,
            text: rule.value.clone(),
        },
        CondOp::Gt | CondOp::Lt | CondOp::Ge | CondOp::Le => match numeric {
            Some(_) => XlsxRule::Cell {
                op: rule.op,
                numeric,
                text: rule.value.clone(),
            },
            None => XlsxRule::Bake,
        },
        CondOp::Contains | CondOp::NotContains if rule.case_sensitive => XlsxRule::Bake,
        CondOp::Contains => XlsxRule::Text {
            contains: true,
            needle: rule.value.clone(),
        },
        CondOp::NotContains => XlsxRule::Text {
            contains: false,
            needle: rule.value.clone(),
        },
        CondOp::Empty => XlsxRule::Blank { inverted: false },
        CondOp::NotEmpty => XlsxRule::Blank { inverted: true },
    }
}

/// Opaque RGB for a mark colour.
///
/// The screen palette is translucent (alpha 90) so grid lines show through a
/// marked cell. A spreadsheet fill has no alpha, so the export uses the opaque
/// form of the same hue, which is what `ThemeColors` already paints for the
/// solid swatches.
pub fn mark_rgb(color: MarkColor) -> u32 {
    let (r, g, b) = color.rgb();
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

/// Excel number-format code for a column format.
///
/// Returns an empty string when the format expresses nothing a spreadsheet can
/// hold, in which case the writer leaves the cell unformatted.
///
/// A negative `decimals` rounds before the decimal point. Excel has no code for
/// that, so the displayed format is a plain whole number; the value itself is
/// already rounded by the existing round-on-save path when the user asks for
/// it.
pub fn num_format_code(fmt: &NumberFormat, thousands: bool) -> String {
    let group = if thousands { "#,##0" } else { "0" };
    match fmt.decimals {
        Some(d) if d > 0 => format!("{group}.{}", "0".repeat(d as usize)),
        Some(_) => group.to_string(),
        None if thousands => "#,##0.##########".to_string(),
        None => String::new(),
    }
}

/// Make a worksheet name Excel will accept, unique within one workbook.
///
/// Excel's rules: at most 31 characters, none of `[ ] : * ? / \`, no `'` at
/// either end, not empty, not `History`, and unique. `taken` accumulates the names already used, so collisions are
/// numbered in input order and the caller does not have to track them.
///
/// Length is counted in characters, not bytes: 31 CJK characters are 93 bytes,
/// and truncating by bytes would both undershoot the limit and risk splitting a
/// character.
pub fn sanitize_sheet_name(raw: &str, taken: &mut Vec<String>) -> String {
    sanitize_sheet_name_with(raw, taken, |n| format!("_{n}"))
}

/// `name` with an apostrophe at its start or end as `_`: one there is what
/// Excel quotes names with, and the writer refused the whole workbook.
fn apostrophe_safe(name: &str) -> String {
    let inner = name.trim_matches('\'');
    let before = name.len() - name.trim_start_matches('\'').len();
    let after = name.len() - before - inner.len();
    format!("{}{inner}{}", "_".repeat(before), "_".repeat(after))
}

/// As [`sanitize_sheet_name`], numbering a repeat with `suffix(n)` (n from 2):
/// the export workbook writes `Sales_2`, Split into sheets `Berlin (2)`.
///
/// Names are compared ignoring case, as Excel does: `Sales` and `SALES`
/// cannot share a workbook.
pub fn sanitize_sheet_name_with(
    raw: &str,
    taken: &mut Vec<String>,
    suffix: impl Fn(usize) -> String,
) -> String {
    const FORBIDDEN: [char; 7] = ['[', ']', ':', '*', '?', '/', '\\'];
    const LIMIT: usize = 31;

    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| if FORBIDDEN.contains(&c) { '_' } else { c })
        .collect();
    let base: String = if cleaned.trim().is_empty() {
        "Sheet".to_string()
    } else {
        // Trimmed after the cut too: a cut at a space would leave one at the
        // end, which the writer trims, renaming the sheet behind our back.
        let cut: String = cleaned.chars().take(LIMIT).collect();
        apostrophe_safe(cut.trim_end())
    };
    // Excel keeps this name for its own list of changes.
    let base = if base.eq_ignore_ascii_case("history") {
        format!("{base}_")
    } else {
        base
    };
    let is_taken = |name: &str, taken: &[String]| {
        let lower = name.to_lowercase();
        taken.iter().any(|t| t.to_lowercase() == lower)
    };
    let mut candidate = base.clone();
    let mut n = 1usize;
    while is_taken(&candidate, taken) {
        n += 1;
        let suffix = suffix(n);
        let room = LIMIT.saturating_sub(suffix.chars().count());
        let stem: String = base.chars().take(room).collect();
        candidate = format!("{stem}{suffix}");
    }
    taken.push(candidate.clone());
    candidate
}

#[cfg(test)]
#[path = "xlsx_style_tests.rs"]
mod tests;
