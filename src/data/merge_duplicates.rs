//! Merge duplicate rows into one, column by column. Pure: the caller decides
//! which rows form a group (exact keys from `dedupe`, near-duplicate clusters
//! from `fuzzy_duplicates`); `plan` says what changes and `apply` does it
//! through the table's undoable edits.

use crate::data::decimal::{Sum, cmp_decimal};
use crate::data::{
    CellValue, DataTable, cmp_cell_values, is_numeric_data_type, is_right_aligned_type,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// How one column's value is chosen from a group's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeRule {
    /// The first filled value, top to bottom.
    #[default]
    First,
    /// The last filled value.
    Last,
    /// The value of the newest row (by the "newest by" column) whose own cell
    /// is filled. A row without a date counts as the oldest; ties take the first.
    Newest,
    /// The value seen most often; ties take the first seen.
    Common,
    Largest,
    Smallest,
    /// Numbers added exactly.
    Sum,
    /// The longest text; ties take the first.
    Longest,
    /// Every different value, in order of first appearance, joined with ", ".
    All,
}

impl MergeRule {
    pub const ALL: [MergeRule; 9] = [
        MergeRule::First,
        MergeRule::Last,
        MergeRule::Newest,
        MergeRule::Common,
        MergeRule::Largest,
        MergeRule::Smallest,
        MergeRule::Sum,
        MergeRule::Longest,
        MergeRule::All,
    ];

    pub fn word(self) -> &'static str {
        match self {
            MergeRule::First => "first",
            MergeRule::Last => "last",
            MergeRule::Newest => "newest",
            MergeRule::Common => "common",
            MergeRule::Largest => "largest",
            MergeRule::Smallest => "smallest",
            MergeRule::Sum => "sum",
            MergeRule::Longest => "longest",
            MergeRule::All => "all",
        }
    }

    pub fn from_word(word: &str) -> anyhow::Result<MergeRule> {
        let w = word.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|r| r.word() == w).ok_or_else(|| {
            anyhow::anyhow!(
                "unknown merge rule \"{word}\": use one of first, last, newest, common, largest, smallest, sum, longest, all"
            )
        })
    }

    pub fn label_key(self) -> &'static str {
        match self {
            MergeRule::First => "merge.rule_first",
            MergeRule::Last => "merge.rule_last",
            MergeRule::Newest => "merge.rule_newest",
            MergeRule::Common => "merge.rule_common",
            MergeRule::Largest => "merge.rule_largest",
            MergeRule::Smallest => "merge.rule_smallest",
            MergeRule::Sum => "merge.rule_sum",
            MergeRule::Longest => "merge.rule_longest",
            MergeRule::All => "merge.rule_all",
        }
    }

    pub fn hint_key(self) -> &'static str {
        match self {
            MergeRule::First => "merge.rule_first_hint",
            MergeRule::Last => "merge.rule_last_hint",
            MergeRule::Newest => "merge.rule_newest_hint",
            MergeRule::Common => "merge.rule_common_hint",
            MergeRule::Largest => "merge.rule_largest_hint",
            MergeRule::Smallest => "merge.rule_smallest_hint",
            MergeRule::Sum => "merge.rule_sum_hint",
            MergeRule::Longest => "merge.rule_longest_hint",
            MergeRule::All => "merge.rule_all_hint",
        }
    }
}

fn is_text(data_type: &str) -> bool {
    matches!(data_type, "Utf8" | "LargeUtf8" | "String")
}

/// Numbers, decimals, dates, date-times, clock times and durations.
fn is_ordered(data_type: &str) -> bool {
    is_right_aligned_type(data_type)
        || data_type.starts_with("Date")
        || data_type.starts_with("Timestamp")
}

/// The reason (an i18n key) `rule` does not fit a column of `data_type`.
pub fn why_not(rule: MergeRule, data_type: &str, has_newest_by: bool) -> Option<&'static str> {
    match rule {
        MergeRule::Newest if !has_newest_by => Some("merge.needs_newest_by"),
        MergeRule::Largest | MergeRule::Smallest if !is_ordered(data_type) => {
            Some("merge.needs_order")
        }
        MergeRule::Sum if !is_numeric_data_type(data_type) => Some("merge.needs_number"),
        _ => None,
    }
}

fn filled(v: &CellValue) -> bool {
    match v {
        CellValue::Null => false,
        CellValue::String(s) => !s.trim().is_empty(),
        _ => true,
    }
}

/// Decimals by their digits, everything else as the table sorts it.
fn cmp(a: &CellValue, b: &CellValue) -> Ordering {
    cmp_decimal(a, b).unwrap_or_else(|| cmp_cell_values(a, b))
}

/// Rows sharing a key, two or more per group, rows ascending, groups in the
/// order of their first row. Empty `key_cols` = the whole row. A row whose
/// key cells are all empty is never grouped: it says nothing about which
/// record it is.
pub fn exact_groups(table: &DataTable, key_cols: &[usize]) -> Vec<Vec<usize>> {
    let cols: Vec<usize> = if key_cols.is_empty() {
        (0..table.col_count()).collect()
    } else {
        key_cols.to_vec()
    };
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for row in 0..table.row_count() {
        if !cols.iter().any(|&c| table.get(row, c).is_some_and(filled)) {
            continue;
        }
        let key = crate::data::dedupe::row_key(table, row, key_cols);
        match index.get(&key) {
            Some(&g) => groups[g].push(row),
            None => {
                index.insert(key, groups.len());
                groups.push(vec![row]);
            }
        }
    }
    groups.retain(|g| g.len() > 1);
    groups
}

/// What a merge changes.
#[derive(Debug, Clone, PartialEq)]
pub struct MergePlan {
    /// New values for the kept rows (each group's first row).
    pub cells: Vec<(usize, usize, CellValue)>,
    /// Rows to delete, highest first, so earlier indices stay valid.
    pub remove: Vec<usize>,
    /// Columns that become text first (All on a column that is not text).
    pub to_text: Vec<usize>,
    /// Groups merged and the rows they held, for the status line.
    pub groups: usize,
    pub rows: usize,
}

/// Work out a merge. `rules` has one rule per column; `newest_by` is the
/// column `Newest` reads. Fails, naming the column, when a rule does not fit.
pub fn plan(
    table: &DataTable,
    groups: &[Vec<usize>],
    rules: &[MergeRule],
    newest_by: Option<usize>,
) -> anyhow::Result<MergePlan> {
    anyhow::ensure!(
        rules.len() == table.col_count(),
        "one merge rule per column is needed"
    );
    for (c, &rule) in rules.iter().enumerate() {
        if let Some(why) = why_not(rule, &table.columns[c].data_type, newest_by.is_some()) {
            anyhow::bail!(
                "column \"{}\": {}",
                table.columns[c].name,
                crate::i18n::t_english(why)
            );
        }
    }
    let to_text: Vec<usize> = rules
        .iter()
        .enumerate()
        .filter(|&(c, r)| *r == MergeRule::All && !is_text(&table.columns[c].data_type))
        .map(|(c, _)| c)
        .collect();
    let null = CellValue::Null;
    let mut cells = Vec::new();
    let mut remove = Vec::new();
    for group in groups {
        let kept = group[0];
        for (c, &rule) in rules.iter().enumerate() {
            let values: Vec<(usize, &CellValue)> = group
                .iter()
                .map(|&r| (r, table.get(r, c).unwrap_or(&null)))
                .filter(|(_, v)| filled(v))
                .collect();
            let value = pick(table, rule, c, &values, newest_by);
            let current = table.get(kept, c).unwrap_or(&null);
            let as_text = to_text.contains(&c);
            let changed = if as_text {
                value.to_string() != current.to_string()
            } else {
                &value != current
            };
            if changed {
                cells.push((kept, c, value));
            }
        }
        remove.extend(group[1..].iter().copied());
    }
    remove.sort_unstable_by(|a, b| b.cmp(a));
    Ok(MergePlan {
        cells,
        remove,
        to_text,
        groups: groups.len(),
        rows: groups.iter().map(Vec::len).sum(),
    })
}

fn pick(
    table: &DataTable,
    rule: MergeRule,
    col: usize,
    values: &[(usize, &CellValue)],
    newest_by: Option<usize>,
) -> CellValue {
    let first_best = |better: &dyn Fn(&CellValue, &CellValue) -> bool| {
        values
            .iter()
            .fold(None::<&CellValue>, |best, (_, v)| match best {
                Some(b) if !better(v, b) => Some(b),
                _ => Some(*v),
            })
            .cloned()
            .unwrap_or(CellValue::Null)
    };
    match rule {
        MergeRule::First => values
            .first()
            .map_or(CellValue::Null, |(_, v)| (*v).clone()),
        MergeRule::Last => values.last().map_or(CellValue::Null, |(_, v)| (*v).clone()),
        MergeRule::Largest => first_best(&|v, b| cmp(v, b) == Ordering::Greater),
        MergeRule::Smallest => first_best(&|v, b| cmp(v, b) == Ordering::Less),
        MergeRule::Longest => {
            first_best(&|v, b| v.to_string().chars().count() > b.to_string().chars().count())
        }
        MergeRule::Newest => {
            let by = newest_by.expect("checked in plan");
            let date = |r: usize| table.get(r, by).filter(|d| filled(d));
            let mut best: Option<(usize, &CellValue)> = None;
            for &(r, v) in values {
                let newer = match (best, date(r)) {
                    (None, _) => true,
                    (Some((b, _)), Some(d)) => {
                        date(b).is_none_or(|bd| cmp(d, bd) == Ordering::Greater)
                    }
                    (Some(_), None) => false,
                };
                if newer {
                    best = Some((r, v));
                }
            }
            best.map_or(CellValue::Null, |(_, v)| v.clone())
        }
        MergeRule::Common => {
            let dt = &table.columns[col].data_type;
            let mut counts: Vec<(String, usize, &CellValue)> = Vec::new();
            for (_, v) in values {
                let key = crate::data::duplicates::cell_key(dt, v);
                match counts.iter_mut().find(|(k, _, _)| *k == key) {
                    Some(entry) => entry.1 += 1,
                    None => counts.push((key, 1, v)),
                }
            }
            counts
                .iter()
                .fold(None::<&(String, usize, &CellValue)>, |best, e| match best {
                    Some(b) if e.1 <= b.1 => Some(b),
                    _ => Some(e),
                })
                .map_or(CellValue::Null, |(_, _, v)| (*v).clone())
        }
        MergeRule::Sum => {
            let mut sum = Sum::default();
            for (_, v) in values {
                sum.add_cell(v);
            }
            match sum.cell() {
                None => CellValue::Null,
                Some(_) if table.columns[col].data_type.starts_with("Float") => {
                    CellValue::Float(sum.value())
                }
                Some(cell) => cell,
            }
        }
        MergeRule::All => {
            let mut seen: Vec<String> = Vec::new();
            for (_, v) in values {
                let t = v.to_string();
                if !seen.contains(&t) {
                    seen.push(t);
                }
            }
            if seen.is_empty() {
                CellValue::Null
            } else {
                CellValue::String(seen.join(", "))
            }
        }
    }
}

/// Carry a plan out through undoable edits: the caller wraps it in
/// `coalesce_undo_since` for one undo step.
pub fn apply(table: &mut DataTable, plan: &MergePlan) {
    for &c in &plan.to_text {
        table.convert_column(c, "Utf8");
    }
    for (r, c, v) in &plan.cells {
        table.set(*r, *c, v.clone());
    }
    for &r in &plan.remove {
        table.delete_row(r);
    }
    table.structural_changes = true;
}

/// Every column's rule from `named` (column name, rule), `First` for the rest,
/// and the newest-by column's index.
pub fn rules_by_name(
    table: &DataTable,
    named: &[(String, MergeRule)],
    newest_by: Option<&str>,
) -> anyhow::Result<(Vec<MergeRule>, Option<usize>)> {
    let mut rules = vec![MergeRule::First; table.col_count()];
    for (name, rule) in named {
        rules[table.column_index(name)?] = *rule;
    }
    let newest = newest_by.map(|n| table.column_index(n)).transpose()?;
    Ok((rules, newest))
}

/// `COL=RULE`, split at the last `=` so a column name may hold one.
pub fn parse_rule_pair(text: &str) -> anyhow::Result<(String, MergeRule)> {
    let (col, rule) = text.rsplit_once('=').ok_or_else(|| {
        anyhow::anyhow!("\"{text}\": write a merge rule as COLUMN=RULE, e.g. amount=sum")
    })?;
    Ok((col.trim().to_string(), MergeRule::from_word(rule)?))
}

#[cfg(test)]
#[path = "merge_duplicates_tests.rs"]
mod tests;
