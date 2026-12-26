use serde::{Deserialize, Serialize};

use crate::data::DataTable;
use crate::data::unit_convert::{add_converted_column, label, resolve};
use crate::i18n::t;

/// Columns > Convert units..., by column name. Units are stored by id
/// (`kg`); neither `from` nor `unit_column` means the cells name theirs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConvertUnits {
    pub column: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_column: Option<String>,
}

impl ConvertUnits {
    pub fn apply(&self, table: &mut DataTable) -> anyhow::Result<()> {
        let spec = resolve(
            table,
            &self.column,
            &self.to,
            self.from.as_deref(),
            self.unit_column.as_deref(),
        )?;
        add_converted_column(table, &spec).map_err(|e| anyhow::anyhow!("{}", t(e.key())))?;
        Ok(())
    }

    pub fn describe(&self) -> String {
        let to =
            crate::data::unit_convert::read_unit(&self.to).map_or_else(|| self.to.clone(), label);
        t("recipe.step_convert_units")
            .replace("{column}", &self.column)
            .replace("{unit}", &to)
    }

    pub fn columns(&self) -> Vec<String> {
        std::iter::once(self.column.clone())
            .chain(self.unit_column.clone())
            .collect()
    }
}
