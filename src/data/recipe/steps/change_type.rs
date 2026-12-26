use serde::{Deserialize, Serialize};

use crate::data::DataTable;
use crate::data::retype::{
    Strictness, TargetType, ZoneOptions, ZonelessAs, apply_with_zones, zoneless_unanswered,
};
use crate::i18n::t;

/// Change a column's type. `to` is `text`, `integer`, `float`, `boolean`,
/// `date`, `datetime`, `time` or `duration`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeType {
    pub column: String,
    pub to: String,
    /// Convert only when every value converts, like the dialog's checkbox.
    #[serde(default)]
    pub strict: bool,
    /// How a value without a zone is read in a column that mixes zones:
    /// `utc` or an IANA zone name. `text` keeps its text on purpose. Absent on a column
    /// with zoned and zone-less values stops the recipe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoneless: Option<String>,
    /// Keep each value's zone in a new column after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_zone: bool,
}

impl ChangeType {
    pub fn new(column: String, target: TargetType, strict: bool) -> Self {
        let to = match target {
            TargetType::Text => "text",
            TargetType::Integer => "integer",
            TargetType::Float => "float",
            TargetType::Boolean => "boolean",
            TargetType::Date => "date",
            TargetType::DateTime => "datetime",
            TargetType::Time => "time",
            TargetType::Duration => "duration",
        };
        Self {
            column,
            to: to.to_string(),
            strict,
            zoneless: None,
            keep_zone: false,
        }
    }

    /// This step with the zone choices the dialog made for a column that mixes
    /// zones. `text` is written too: without a key a replay refuses.
    pub fn with_zones(mut self, opts: ZoneOptions) -> Self {
        self.zoneless = Some(opts.zoneless.word());
        self.keep_zone = opts.keep_zone;
        self
    }

    fn zones(&self) -> anyhow::Result<ZoneOptions> {
        let zoneless = match &self.zoneless {
            None => ZonelessAs::Text,
            Some(word) => ZonelessAs::parse(word).ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown time zone `{word}`: use utc or a name such as Europe/Berlin"
                )
            })?,
        };
        Ok(ZoneOptions {
            zoneless,
            keep_zone: self.keep_zone,
        })
    }

    fn target(&self) -> anyhow::Result<TargetType> {
        Ok(match self.to.to_ascii_lowercase().as_str() {
            "text" => TargetType::Text,
            "integer" => TargetType::Integer,
            "float" => TargetType::Float,
            "boolean" => TargetType::Boolean,
            "date" => TargetType::Date,
            "datetime" => TargetType::DateTime,
            "time" => TargetType::Time,
            "duration" => TargetType::Duration,
            other => anyhow::bail!(
                "unknown type `{other}`: use text, integer, float, boolean, date, datetime, time or duration"
            ),
        })
    }

    pub fn apply(&self, table: &mut DataTable) -> anyhow::Result<()> {
        let c = table.column_index(&self.column)?;
        let strictness = if self.strict {
            Strictness::Strict
        } else {
            Strictness::Mixed
        };
        let target = self.target()?;
        let opts = self.zones()?;
        if target == TargetType::DateTime
            && self.zoneless.is_none()
            && let Some(mix) = zoneless_unanswered(table, c, opts.keep_zone)
        {
            anyhow::bail!(
                "`{}` holds zoned and zone-less values ({}): the zone-less ones would be left as text and a typed file writes them empty. Add zoneless = \"utc\", or a zone name such as \"Europe/Berlin\", or \"text\" to keep them as text, to this step",
                self.column,
                mix.summary("no zone")
            );
        }
        let out = apply_with_zones(table, c, target, strictness, opts);
        if let Some((row, value)) = out.leading_zero {
            anyhow::bail!(
                "`{}` cannot become a number: `{value}` in row {} would lose its leading zero",
                self.column,
                row + 1
            );
        }
        if let Some(failed) = out.refused {
            anyhow::bail!("{failed} value(s) in `{}` would not convert", self.column);
        }
        Ok(())
    }

    pub fn describe(&self) -> String {
        let to = self
            .target()
            .map(|tt| t(tt.i18n_key()))
            .unwrap_or_else(|_| self.to.clone());
        t("recipe.step_change_type")
            .replace("{column}", &self.column)
            .replace("{type}", &to)
    }

    pub fn columns(&self) -> Vec<String> {
        vec![self.column.clone()]
    }
}

#[cfg(test)]
#[path = "change_type_tests.rs"]
mod tests;
