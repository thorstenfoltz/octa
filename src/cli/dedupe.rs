//! `octa --dedupe FILE [--dedupe-on COL[,...]] [--dedupe-keep first|last]
//! [--dedupe-merge [--dedupe-rule COL=RULE]... [--dedupe-newest-by COL]]`
//!
//! Removes duplicate rows from a tabular file. Without `--dedupe-on` the
//! whole row is the key; with it, only the named columns form the key.
//! `--dedupe-keep` (default `first`) chooses which occurrence survives;
//! `--dedupe-merge` merges each group into one row instead.
//!
//! The result is written to stdout in whatever `--format` was requested.
//! A one-line summary (original rows, duplicates removed, output rows) goes
//! to stderr.

use std::path::PathBuf;

use octa::data::dedupe::{KeepWhich, dedupe_rows};

use super::OutputFormat;
use super::output::write_table;

/// `--dedupe-merge` and the two flags that only work with it.
pub struct Merging {
    pub on: bool,
    pub rules: Vec<String>,
    pub newest_by: Option<String>,
}

pub fn run(
    path: PathBuf,
    dedupe_on: Option<String>,
    dedupe_keep: Option<String>,
    merging: Merging,
    format: OutputFormat,
) -> anyhow::Result<()> {
    let table = super::read_table(&path)?;

    // Resolve column names to indices.
    let key_cols: Vec<usize> = match dedupe_on.as_deref() {
        Some(spec) if !spec.trim().is_empty() => {
            let names: Vec<&str> = spec.split(',').map(str::trim).collect();
            let mut indices = Vec::with_capacity(names.len());
            for name in names {
                let idx = table
                    .columns
                    .iter()
                    .position(|c| c.name == name)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "--dedupe-on: no column named \"{name}\" in {}",
                            path.display()
                        )
                    })?;
                indices.push(idx);
            }
            indices
        }
        // Absent or empty -> whole-row key.
        _ => vec![],
    };

    if merging.on {
        use octa::data::merge_duplicates as m;
        anyhow::ensure!(
            dedupe_keep.is_none(),
            "--dedupe-merge and --dedupe-keep do not go together: a merge keeps the values its rules pick from every row"
        );
        let named = merging
            .rules
            .iter()
            .map(|r| m::parse_rule_pair(r))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let (rules, newest) = m::rules_by_name(&table, &named, merging.newest_by.as_deref())?;
        let groups = m::exact_groups(&table, &key_cols);
        let p = m::plan(&table, &groups, &rules, newest)?;
        let mut out = table;
        m::apply(&mut out, &p);
        out.apply_edits();
        eprintln!(
            "dedupe: {} row(s) merged into {}, {} output row(s)",
            p.rows,
            p.groups,
            out.row_count()
        );
        return write_table(&out, format);
    }
    anyhow::ensure!(
        merging.rules.is_empty() && merging.newest_by.is_none(),
        "--dedupe-rule and --dedupe-newest-by need --dedupe-merge"
    );

    let keep = match dedupe_keep
        .as_deref()
        .unwrap_or("first")
        .to_ascii_lowercase()
        .as_str()
    {
        "first" => KeepWhich::First,
        "last" => KeepWhich::Last,
        other => anyhow::bail!("--dedupe-keep must be `first` or `last` (got \"{other}\")"),
    };

    let original_rows = table.row_count();
    let out = dedupe_rows(&table, &key_cols, keep);
    let removed = original_rows.saturating_sub(out.row_count());

    eprintln!(
        "dedupe: {} input row(s), {} duplicate(s) removed, {} output row(s)",
        original_rows,
        removed,
        out.row_count()
    );

    write_table(&out, format)
}
