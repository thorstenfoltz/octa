//! MCP tool: `transform_columns` - rename, cast, or drop columns of a file and
//! write the result back. This is the one column-level edit `edit_table`
//! deliberately does not do (it only changes cells/rows). Operations apply in a
//! fixed order: **drop**, then **rename**, then **cast** (so cast/rename refer
//! to the post-drop column set, and cast uses the new names).

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Map, Value};

use octa::data::CellValue;

use crate::mcp::OctaMcpServer;

use super::{ToolContext, columns_json, read_with_registry};

pub const DESCRIPTION: &str = "Rename, cast, or drop columns of a tabular file and write the \
result back (the column-level edit `edit_table` does not do). `rename` is a list of \
`{from, to}`; `cast` is a list of `{column, type}` (Arrow type name, e.g. Int64/Float64/Utf8/\
Boolean/Date32/Time64(Microsecond)/Duration(Microsecond), or the words time/duration) that re-types the column and converts its cells; `drop` is a list of column \
names. Operations apply in order: drop, then rename, then cast. Writes to `output_path` (default: \
overwrite `path`); the output format follows its extension. Database files (SQLite/DuckDB/\
GeoPackage) are not valid sources or targets. A cast to Date32 or a Timestamp reads the text the \
way Change type does: one layout per column and zones counted per column; \
the result is `Date32` or a microsecond `Timestamp` whatever unit or zone the requested type \
names: zone-less when no value has a zone, the zone every value shares (cells keep their clock, \
e.g. `Timestamp(Microsecond, Some(\"+02:00\"))`), or UTC when they differ. `zoneless_as` (Timestamp casts) and `keep_zone` settle a column that mixes zones, \
`zones` keys its counts by zone, `no zone` for values without one, and `date_casts` in the \
answer reports each such cast with the column's `zone`. A Timestamp cast of a column with zoned and zone-less values \
needs `zoneless_as` (`text`, `utc` or a zone name), or it is refused and nothing is written. \
A cast where any value does not convert is refused and nothing is written: the error names the \
column, how many values and the first of them (a typed file such as Parquet would write them \
empty). Only `zoneless_as: text` keeps values as text on purpose.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RenameSpec {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CastSpec {
    pub column: String,
    /// Arrow type name (e.g. `Int64`, `Float64`, `Utf8`, `Boolean`, `Date32`,
    /// `Time64(Microsecond)`, `Duration(Microsecond)`), or `time` / `duration`.
    pub r#type: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the source file.
    pub path: PathBuf,

    /// Reserved: editing an open GUI tab's columns is not supported. Setting
    /// this returns an error - operate on a file path instead.
    #[serde(default)]
    pub open_tab: Option<String>,

    /// Where to write the result. Defaults to `path` (overwrite in place).
    #[serde(default)]
    pub output_path: Option<PathBuf>,

    /// Columns to drop, by name (applied first).
    #[serde(default)]
    pub drop: Vec<String>,

    /// Columns to rename (`from` -> `to`), applied after drops.
    #[serde(default)]
    pub rename: Vec<RenameSpec>,

    /// Columns to re-type and convert, applied last (using post-rename names).
    #[serde(default)]
    pub cast: Vec<CastSpec>,

    /// Lift the streaming initial-load cap so every row is read and rewritten.
    #[serde(default)]
    pub unlimited: bool,

    /// For Timestamp casts: how values without a zone are
    /// read when others in the same column have one: `text` (default, they
    /// keep their text), `utc`, or an IANA zone name such as `Europe/Berlin`.
    #[serde(default)]
    pub zoneless_as: Option<String>,

    /// For casts to a date and time: add `<column>_zone` after a column that
    /// mixes zones, holding the zone each value was written in.
    #[serde(default)]
    pub keep_zone: bool,
}

/// One cell in a target Arrow type, by the rules Change type has. A value that
/// does not convert keeps its text.
fn cast_cell(cell: &CellValue, target: &str) -> CellValue {
    if matches!(cell, CellValue::Null) {
        return CellValue::Null;
    }
    let text = cell.to_string();
    // A time type reads the cell's text in any spelling Octa knows.
    if let Some(kind) = octa::data::times::TimeKind::of_type(target) {
        return octa::data::times::text_to_cell(kind, &text).unwrap_or(CellValue::String(text));
    }
    if target.ends_with("Utf8") {
        return CellValue::String(text);
    }
    // Every width of a number is one kind of cell.
    let kind = if target.starts_with("Int") || target.starts_with("UInt") {
        "Int64"
    } else if target.starts_with("Float") {
        "Float64"
    } else {
        target
    };
    if octa::data::can_convert_value(cell, kind) {
        octa::data::convert_value(cell, kind)
    } else {
        CellValue::String(text)
    }
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if p.open_tab.is_some() {
        anyhow::bail!("editing an open tab's columns is not supported; operate on a file path");
    }
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));

    ctx.ensure_readable(&p.path)?;
    let mut table = read_with_registry(&p.path, None)?;
    if table.db_meta.is_some() {
        anyhow::bail!("database files (SQLite/DuckDB/GeoPackage) are not valid sources");
    }

    // 1. Drop (highest index first so earlier indices stay valid).
    let mut drop_idx: Vec<usize> = Vec::new();
    for name in &p.drop {
        let idx = table
            .columns
            .iter()
            .position(|c| &c.name == name)
            .ok_or_else(|| anyhow::anyhow!("drop: no such column `{name}`"))?;
        drop_idx.push(idx);
    }
    drop_idx.sort_unstable();
    drop_idx.dedup();
    for idx in drop_idx.into_iter().rev() {
        table.columns.remove(idx);
        for row in &mut table.rows {
            if idx < row.len() {
                row.remove(idx);
            }
        }
    }

    // 2. Rename.
    for r in &p.rename {
        let idx = table
            .columns
            .iter()
            .position(|c| c.name == r.from)
            .ok_or_else(|| anyhow::anyhow!("rename: no such column `{}`", r.from))?;
        table.columns[idx].name = r.to.clone();
    }
    let names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
    let targets: Vec<&str> = p.rename.iter().map(|r| r.to.as_str()).collect();
    if let Some(name) = octa::data::rename_map::repeated_target(&names, &targets) {
        anyhow::bail!(
            "rename: another column is already named `{name}`; a file cannot hold two columns of one name. Nothing was written"
        );
    }

    let zones = octa::data::retype::ZoneOptions {
        zoneless: match &p.zoneless_as {
            None => octa::data::retype::ZonelessAs::Text,
            Some(word) => octa::data::retype::ZonelessAs::parse(word).ok_or_else(|| {
                anyhow::anyhow!(
                    "zoneless_as: unknown time zone `{word}`; use text, utc or a name such as Europe/Berlin"
                )
            })?,
        },
        keep_zone: p.keep_zone,
    };
    let mut date_casts: Vec<Value> = Vec::new();

    // 3. Cast.
    for c in &p.cast {
        let idx = table
            .columns
            .iter()
            .position(|col| col.name == c.column)
            .ok_or_else(|| anyhow::anyhow!("cast: no such column `{}`", c.column))?;
        let target = octa::data::times::type_from_name(&c.r#type)
            .map_or_else(|| c.r#type.clone(), String::from);
        // Dates go through Change type's engine: one layout per column,
        // zones counted, values that do not read keep their text.
        let date_target = if target.starts_with("Date") {
            Some(octa::data::retype::TargetType::Date)
        } else if target.starts_with("Timestamp") {
            Some(octa::data::retype::TargetType::DateTime)
        } else {
            None
        };
        if let Some(tt) = date_target {
            if tt == octa::data::retype::TargetType::DateTime
                && p.zoneless_as.is_none()
                && let Some(mix) =
                    octa::data::retype::zoneless_unanswered(&table, idx, zones.keep_zone)
            {
                anyhow::bail!(
                    "cast: `{}` holds zoned and zone-less values ({}): the zone-less ones would be left as text and written empty. Set zoneless_as to \"text\" (keep them as text), \"utc\" or a zone name such as Europe/Berlin. Nothing was written",
                    c.column,
                    mix.summary("no zone")
                );
            }
            // A value that does not read would keep its text, which a typed
            // file writes empty, so the cast is refused (user, 2026-12-20).
            // Zone-less values kept as text by `zoneless_as: text` were asked for.
            let preview = octa::data::retype::preview_with_zones(&table, idx, tt, zones);
            let on_purpose = if preview.zones.zoned() > 0
                && zones.zoneless == octa::data::retype::ZonelessAs::Text
            {
                preview.zones.none
            } else {
                0
            };
            let unreadable = preview.failed.saturating_sub(on_purpose);
            if unreadable > 0 {
                let first = match preview.failures.first() {
                    Some((row, value)) if on_purpose == 0 => {
                        format!(", the first is `{value}` in row {}", row + 1)
                    }
                    _ => String::new(),
                };
                anyhow::bail!(
                    "cast: `{}` cannot become {target}: {unreadable} value(s) do not read as one{first}. Nothing was written",
                    c.column
                );
            }
            let done = octa::data::retype::apply_with_zones(
                &mut table,
                idx,
                tt,
                octa::data::retype::Strictness::Mixed,
                zones,
            );
            // Nothing here undoes: drop the before/after snapshot so a call
            // over many columns does not hold one per column.
            table.undo_stack.clear();
            let mut report = Map::new();
            report.insert("column".into(), Value::String(c.column.clone()));
            report.insert("converted".into(), Value::from(done.converted));
            report.insert("kept_as_text".into(), Value::from(done.kept_as_text.len()));
            if done.zones.is_mixed() {
                let mut counts: Map<String, Value> = done
                    .zones
                    .zones
                    .iter()
                    .map(|(name, n)| (name.clone(), Value::from(*n)))
                    .collect();
                if done.zones.none > 0 {
                    counts.insert("no zone".into(), Value::from(done.zones.none));
                }
                report.insert("zones".into(), Value::Object(counts));
            }
            if let Some(name) = done.zone_column {
                report.insert("zone_column".into(), Value::String(name));
            }
            if let Some(zone) = done.zone {
                report.insert("zone".into(), Value::String(zone));
            }
            date_casts.push(Value::Object(report));
            continue;
        }
        let number = ["Int", "UInt", "Float", "Double", "Decimal"]
            .iter()
            .any(|n| target.starts_with(n));
        if number && let Some((row, value)) = octa::data::retype::leading_zero(&table, idx) {
            anyhow::bail!(
                "cast: `{}` cannot become a number: `{value}` in row {} would lose its leading zero. Nothing was written",
                c.column,
                row + 1
            );
        }
        // A value that does not convert would keep its text, which a typed
        // file writes empty, so the cast is refused (user, 2026-12-20).
        let to_text = target.ends_with("Utf8");
        let mut failed = 0usize;
        let mut first: Option<(usize, String)> = None;
        let cast: Vec<CellValue> = table
            .rows
            .iter()
            .enumerate()
            .map(|(row, cells)| {
                let cell = cells.get(idx).unwrap_or(&CellValue::Null);
                let out = cast_cell(cell, &target);
                if !to_text
                    && matches!(out, CellValue::String(_))
                    && !cell.to_string().trim().is_empty()
                {
                    failed += 1;
                    first.get_or_insert_with(|| (row, cell.to_string()));
                }
                out
            })
            .collect();
        if let Some((row, value)) = first {
            anyhow::bail!(
                "cast: `{}` cannot become {target}: {failed} value(s) do not convert, the first is `{value}` in row {}. Nothing was written",
                c.column,
                row + 1
            );
        }
        for (cells, value) in table.rows.iter_mut().zip(cast) {
            if idx < cells.len() {
                cells[idx] = value;
            }
        }
        table.columns[idx].data_type = target;
    }
    // The edits overlay no longer matches the rewritten columns; clear it.
    table.edits.clear();

    // Resolve + validate the output target.
    let requested = p.output_path.clone().unwrap_or_else(|| p.path.clone());
    table.refuse_partial_overwrite(&p.path, &requested)?;
    let target = ctx.write_transformed(&requested, &table)?;

    let mut out = Map::new();
    out.insert("rows_written".to_string(), Value::from(table.row_count()));
    out.insert("cols_written".to_string(), Value::from(table.col_count()));
    out.insert("columns".to_string(), columns_json(&table.columns));
    out.insert("output".to_string(), Value::String(target));
    if !date_casts.is_empty() {
        out.insert("date_casts".to_string(), Value::Array(date_casts));
    }
    Ok(Value::Object(out))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("transform_columns failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "transform_columns_tests.rs"]
mod tests;
