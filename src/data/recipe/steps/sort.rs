use serde::{Deserialize, Serialize};

use crate::data::{DataTable, SortSpec, TextOrder};
use crate::i18n::t;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortKey {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
    /// The column's values in the user's own order; values not listed come
    /// after them (see `data::custom_order`). Empty = the usual order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

/// Sort rows by one or more columns, first key first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sort {
    pub by: Vec<SortKey>,
    /// Text in natural order (`file2` before `file10`). Recorded from the
    /// setting at the time; a replay follows the recipe, not the replaying
    /// machine's setting. Absent in older recipes, which sort letter by letter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub natural: bool,
}

impl Sort {
    pub fn apply(&self, table: &mut DataTable) -> anyhow::Result<()> {
        let keys: Vec<SortSpec> = self
            .by
            .iter()
            .map(|k| {
                Ok(SortSpec {
                    col: table.column_index(&k.column)?,
                    ascending: !k.descending,
                    order: k.order.clone(),
                })
            })
            .collect::<anyhow::Result<_>>()?;
        table.sort_rows_by(&keys, TextOrder::from_natural(self.natural));
        Ok(())
    }

    /// Whether only Octa can sort this way: natural text or an own order,
    /// which a database's ORDER BY or a page-by-page scan cannot do.
    pub fn needs_octa(&self) -> bool {
        self.natural || self.by.iter().any(|k| !k.order.is_empty())
    }

    pub fn describe(&self) -> String {
        let keys: Vec<String> = self
            .by
            .iter()
            .map(|k| {
                let dir = if k.descending {
                    t("recipe.descending")
                } else {
                    t("recipe.ascending")
                };
                if k.order.is_empty() {
                    format!("{} ({dir})", k.column)
                } else {
                    format!("{} ({dir}, {})", k.column, t("recipe.own_order"))
                }
            })
            .collect();
        let text = t("recipe.step_sort").replace("{keys}", &keys.join(", "));
        if self.natural {
            format!("{text}, {}", t("natsort.recipe_suffix"))
        } else {
            text
        }
    }

    pub fn columns(&self) -> Vec<String> {
        self.by.iter().map(|k| k.column.clone()).collect()
    }
}
