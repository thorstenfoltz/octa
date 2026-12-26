//! Validation rules as a file, so a rule set can be committed beside the data
//! and re-run by a CI step.
//!
//! Rules are stored by **column name**, not index: an index is meaningless the
//! moment a column moves, and a rules file outlives the table it was written
//! from. [`resolve`] maps names back to indices against whatever columns the
//! table actually has now, and **reports what it could not find** rather than
//! quietly dropping it. A rules file that half applies is worse than one that
//! fails loudly, because the run still goes green.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::data::ColumnInfo;
use crate::data::conditional_format::CondOp;
use crate::data::validation::{ValidationKind, ValidationRule};

/// A rules file. The array is named `rule` so the TOML reads `[[rule]]`.
///
/// A key it does not know is refused, here and in a rule: `[[rules]]` read as a
/// file without rules and `pattrn` as a rule without a pattern, and both passed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RulesFile {
    #[serde(default)]
    pub rule: Vec<NamedRule>,
}

/// One rule as written on disk. Every parameter is optional because each kind
/// uses a different subset; the kind decides which ones are read.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NamedRule {
    /// Column this rule applies to. Absent means every column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// One of `not_null`, `range`, `regex`, `unique`, `max_length`, or an ID
    /// check: `iban`, `card_number`, `gtin`, `vat_id`, `email`; or `compare`,
    /// `one_of`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<usize>,
    /// `compare`: one of `=`, `!=`, `<`, `<=`, `>`, `>=`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    /// `compare`: the column on the other side, in the same row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_column: Option<String>,
    /// `one_of`: the allowed values, exactly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<String>>,
}

/// The on-disk name of a kind. Kept next to the parser below so the two
/// cannot drift.
fn kind_id(kind: &ValidationKind) -> &'static str {
    match kind {
        ValidationKind::NotNull => "not_null",
        ValidationKind::Range { .. } => "range",
        ValidationKind::Regex(_) => "regex",
        ValidationKind::Unique => "unique",
        ValidationKind::MaxLength(_) => "max_length",
        ValidationKind::Id(k) => k.id(),
        ValidationKind::CompareColumn { .. } => "compare",
        ValidationKind::OneOf(_) => "one_of",
    }
}

/// The rules file writes a comparison as its symbol.
fn op_symbol(op: CondOp) -> &'static str {
    match op {
        CondOp::Eq => "=",
        CondOp::Ne => "!=",
        CondOp::Lt => "<",
        CondOp::Le => "<=",
        CondOp::Gt => ">",
        _ => ">=",
    }
}

fn op_from_symbol(s: &str) -> Option<CondOp> {
    CondOp::COMPARISONS
        .iter()
        .copied()
        .find(|op| op_symbol(*op) == s.trim())
}

/// Turn live rules into their file form, naming the columns they point at.
pub fn to_named(rules: &[ValidationRule], columns: &[ColumnInfo]) -> RulesFile {
    let rule = rules
        .iter()
        .map(|r| {
            let mut out = NamedRule {
                column: r
                    .column
                    .and_then(|i| columns.get(i))
                    .map(|c| c.name.clone()),
                kind: kind_id(&r.kind).to_string(),
                ..Default::default()
            };
            match &r.kind {
                ValidationKind::Range { min, max } => {
                    out.min = *min;
                    out.max = *max;
                }
                ValidationKind::Regex(p) => out.pattern = Some(p.clone()),
                ValidationKind::MaxLength(n) => out.max_length = Some(*n),
                ValidationKind::CompareColumn { op, other } => {
                    out.op = Some(op_symbol(*op).to_string());
                    out.other_column = columns.get(*other).map(|c| c.name.clone());
                }
                ValidationKind::OneOf(values) => out.values = Some(values.clone()),
                ValidationKind::NotNull | ValidationKind::Unique | ValidationKind::Id(_) => {}
            }
            out
        })
        .collect();
    RulesFile { rule }
}

/// Map a file's rules onto a table's columns.
///
/// Returns the rules that resolved plus one problem per rule that did not: an
/// unknown column or kind, or a parameter that is missing, unreadable or not
/// one of this kind's. A caller that treats a non-empty problem list as a
/// failure gets a rules file that cannot rot silently.
pub fn resolve(file: &RulesFile, columns: &[ColumnInfo]) -> (Vec<ValidationRule>, Vec<String>) {
    let mut rules = Vec::new();
    let mut problems = Vec::new();
    for r in &file.rule {
        match resolve_rule(r, columns) {
            Ok(rule) => rules.push(rule),
            Err(problem) => problems.push(problem),
        }
    }
    (rules, problems)
}

fn resolve_rule(r: &NamedRule, columns: &[ColumnInfo]) -> Result<ValidationRule, String> {
    let index = |name: &str| {
        columns
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| format!("no column '{name}'"))
    };
    let column = r.column.as_deref().map(index).transpose()?;
    let rule = match &r.column {
        Some(c) => format!("the {} rule on '{c}'", r.kind),
        None => format!("the {} rule", r.kind),
    };
    let (kind, uses): (ValidationKind, &[&str]) = match r.kind.as_str() {
        "not_null" => (ValidationKind::NotNull, &[]),
        "unique" => (ValidationKind::Unique, &[]),
        "range" => {
            let (min, max) = (r.min, r.max);
            (ValidationKind::Range { min, max }, &["min", "max"])
        }
        "regex" => {
            let pattern = r.pattern.clone();
            let pattern = pattern.ok_or_else(|| format!("{rule} needs a pattern"))?;
            super::whole_cell(&pattern)
                .map_err(|e| format!("{rule} has a pattern that cannot be read: {e}"))?;
            (ValidationKind::Regex(pattern), &["pattern"])
        }
        "max_length" => {
            let max = r.max_length;
            let max = max.ok_or_else(|| format!("{rule} needs max_length"))?;
            (ValidationKind::MaxLength(max), &["max_length"])
        }
        "compare" => {
            if column.is_none() {
                return Err(format!("{rule} needs a column"));
            }
            let op = r.op.as_deref().and_then(op_from_symbol);
            let op = op.ok_or_else(|| format!("{rule} needs op =, !=, <, <=, > or >="))?;
            let other = r.other_column.as_deref();
            let other = index(other.ok_or_else(|| format!("{rule} needs other_column"))?)?;
            let kind = ValidationKind::CompareColumn { op, other };
            (kind, &["op", "other_column"])
        }
        "one_of" => {
            let values = r.values.clone().filter(|v| !v.is_empty());
            let values = values.ok_or_else(|| format!("{rule} lists no values"))?;
            (ValidationKind::OneOf(values), &["values"])
        }
        other => {
            let id = crate::data::id_checks::IdKind::from_id(other);
            let id = id.ok_or_else(|| format!("unknown rule kind '{other}'"))?;
            (ValidationKind::Id(id), &[])
        }
    };
    let given = [
        ("min", r.min.is_some()),
        ("max", r.max.is_some()),
        ("pattern", r.pattern.is_some()),
        ("max_length", r.max_length.is_some()),
        ("op", r.op.is_some()),
        ("other_column", r.other_column.is_some()),
        ("values", r.values.is_some()),
    ];
    // Set for nothing, so the rule does not check what its author meant.
    match given
        .iter()
        .find(|(name, set)| *set && !uses.contains(name))
    {
        Some((name, _)) => Err(format!("{rule} does not use {name}")),
        None => Ok(ValidationRule { column, kind }),
    }
}

pub fn load(path: &Path) -> anyhow::Result<RulesFile> {
    let text = crate::data::encoding::read_to_string_detected(path)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
    let file: RulesFile =
        toml::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    if file.rule.is_empty() {
        anyhow::bail!(
            "{} holds no rules, each starts with [[rule]]",
            path.display()
        );
    }
    Ok(file)
}

pub fn save(path: &Path, file: &RulesFile) -> anyhow::Result<()> {
    let text = toml::to_string_pretty(file)?;
    std::fs::write(path, text)
        .map_err(|e| anyhow::anyhow!("cannot write {}: {e}", path.display()))?;
    Ok(())
}

#[cfg(test)]
#[path = "rules_file_tests.rs"]
mod tests;
