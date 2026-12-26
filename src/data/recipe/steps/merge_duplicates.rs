use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::data::DataTable;
use crate::data::merge_duplicates::{MergeRule, apply, exact_groups, plan, rules_by_name};
use crate::i18n::t;

/// Merge rows sharing `columns` (empty = whole row) into one. Columns not in
/// `rules` take the first filled value; `newest_by` is the column the
/// `newest` rule reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeDuplicates {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rules: BTreeMap<String, MergeRule>,
    #[serde(default)]
    pub newest_by: Option<String>,
}

impl MergeDuplicates {
    pub fn new(
        columns: Vec<String>,
        named: Vec<(String, MergeRule)>,
        newest_by: Option<String>,
    ) -> Self {
        Self {
            columns,
            rules: named.into_iter().collect(),
            newest_by,
        }
    }

    pub fn apply(&self, table: &mut DataTable) -> anyhow::Result<()> {
        let keys: Vec<usize> = self
            .columns
            .iter()
            .map(|c| table.column_index(c))
            .collect::<anyhow::Result<_>>()?;
        let named: Vec<(String, MergeRule)> =
            self.rules.iter().map(|(c, r)| (c.clone(), *r)).collect();
        let (rules, newest) = rules_by_name(table, &named, self.newest_by.as_deref())?;
        let groups = exact_groups(table, &keys);
        let p = plan(table, &groups, &rules, newest)?;
        apply(table, &p);
        Ok(())
    }

    pub fn describe(&self) -> String {
        if self.columns.is_empty() {
            t("merge.recipe_step_rows")
        } else {
            t("merge.recipe_step").replace("{columns}", &self.columns.join(", "))
        }
    }

    pub fn columns(&self) -> Vec<String> {
        let mut cols = self.columns.clone();
        cols.extend(self.rules.keys().cloned());
        cols.extend(self.newest_by.clone());
        cols
    }
}
