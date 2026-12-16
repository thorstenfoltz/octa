//! Pseudonymise with a key you keep: values become codes like `TDZAFJ-04817`,
//! one shared key across all chosen columns, and the key is saved as a
//! password-protected zip so the codes can be put back later.
//!
//! Pure engine plus the key file read/write. No GUI state. The password is
//! only ever handed to the zip layer, never formatted into an error.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Context;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

use crate::data::{CellValue, DataTable};
use crate::formats::decrypt::{OpenSecret, open_zip_entry};
use crate::formats::encrypt::write_table_encrypted;
use crate::formats::write_options::WriteOptions;

pub const DEFAULT_PREFIX: &str = "TDZAFJ";
pub const KEY_ENTRY: &str = "key.csv";
const MIN_DIGITS: usize = 5;

/// code -> original value, plus the reverse; codes are `<prefix>-<digits>`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PseudoKey {
    pub prefix: String,
    /// `(code, value)` in code order.
    pub pairs: Vec<(String, String)>,
}

impl PseudoKey {
    // ponytail: linear scan, fine for the callers' one-off lookups; the engine builds maps itself.
    pub fn code_of(&self, value: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(_, v)| v == value)
            .map(|(c, _)| c.as_str())
    }

    pub fn value_of(&self, code: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(c, _)| c == code)
            .map(|(_, v)| v.as_str())
    }
}

pub struct Pseudonymised {
    pub columns: Vec<(usize, Vec<CellValue>)>,
    pub key: PseudoKey,
    pub new_codes: usize,
}

fn is_empty(v: &CellValue) -> bool {
    matches!(v, CellValue::Null) || v.to_string().is_empty()
}

fn number_of(code: &str, prefix: &str) -> Option<u64> {
    code.strip_prefix(prefix)?.strip_prefix('-')?.parse().ok()
}

/// A key must be sane before it is trusted: one prefix, every code
/// `<prefix>-<digits>`, no code and no value twice. Errors name a code or a
/// line, never a value (values are personal data).
fn validate(prefix: &str, pairs: &[(String, String)]) -> anyhow::Result<()> {
    let mut codes = HashSet::new();
    let mut values = HashSet::new();
    for (code, value) in pairs {
        let ok = code
            .strip_prefix(prefix)
            .and_then(|r| r.strip_prefix('-'))
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
        anyhow::ensure!(
            ok,
            "the key is corrupt: code {code:?} is not {prefix}-<digits>"
        );
        anyhow::ensure!(
            codes.insert(code),
            "the key is corrupt: code {code} appears twice"
        );
        anyhow::ensure!(
            values.insert(value),
            "the key is corrupt: code {code} repeats a value already coded"
        );
    }
    Ok(())
}

/// Replace every non-empty cell of `cols` by a code. One key across all
/// `cols`. With `existing`, its codes are kept, new values get numbers never
/// used before, and **its prefix wins over `prefix`** (one key, one prefix).
/// Numbers are drawn in random order (not row order); width is
/// max(5, digits of the largest number). `rng_seed` is `None` in production
/// (OS randomness), `Some` in tests. A cell that already holds a code of
/// `existing` stays as it is, so coding a column twice changes nothing.
pub fn pseudonymise(
    table: &DataTable,
    cols: &[usize],
    prefix: &str,
    existing: Option<&PseudoKey>,
    rng_seed: Option<u64>,
) -> anyhow::Result<Pseudonymised> {
    let prefix = existing
        .map(|k| k.prefix.as_str())
        .filter(|p| !p.is_empty())
        .unwrap_or(prefix)
        .trim();
    anyhow::ensure!(!prefix.is_empty(), "the code prefix is empty");
    if let Some(k) = existing {
        validate(prefix, &k.pairs)?;
    }
    let mut seen_cols = HashSet::new();
    let cols: Vec<usize> = cols
        .iter()
        .copied()
        .filter(|c| seen_cols.insert(*c))
        .collect();
    let cols = cols.as_slice();
    for &c in cols {
        anyhow::ensure!(c < table.columns.len(), "column {c} does not exist");
    }
    let mut rng = match rng_seed {
        Some(s) => StdRng::seed_from_u64(s),
        None => StdRng::from_rng(&mut rand::rng()),
    };

    let mut pairs: Vec<(String, String)> = existing.map(|k| k.pairs.clone()).unwrap_or_default();
    let mut code_of: HashMap<String, String> =
        pairs.iter().map(|(c, v)| (v.clone(), c.clone())).collect();
    let mut used: HashSet<u64> = pairs
        .iter()
        .filter_map(|(c, _)| number_of(c, prefix))
        .collect();

    // A known code stands for itself.
    for (code, _) in existing.iter().flat_map(|k| &k.pairs) {
        code_of.entry(code.clone()).or_insert_with(|| code.clone());
    }

    // Distinct new values in first-seen order; numbers are assigned after, at random.
    let mut fresh: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for &c in cols {
        for r in 0..table.row_count() {
            let Some(v) = table.get(r, c).filter(|v| !is_empty(v)) else {
                continue;
            };
            let s = v.to_string();
            if !code_of.contains_key(&s) && seen.insert(s.clone()) {
                fresh.push(s);
            }
        }
    }

    // The range stays ten times wider than the count, so a redraw is rare.
    let top = (((used.len() + fresh.len()) as u64) * 10).max(99_999);
    let mut numbers: Vec<(u64, String)> = Vec::with_capacity(fresh.len());
    for value in fresh {
        let n = loop {
            let n = rng.random_range(1..=top);
            if used.insert(n) {
                break n;
            }
        };
        numbers.push((n, value));
    }
    let new_codes = numbers.len();
    let width = used
        .iter()
        .max()
        .map_or(MIN_DIGITS, |m| m.to_string().len().max(MIN_DIGITS));
    for (n, value) in numbers {
        let code = format!("{prefix}-{n:0width$}");
        code_of.insert(value.clone(), code.clone());
        pairs.push((code, value));
    }
    pairs.sort();

    let columns = cols
        .iter()
        .map(|&c| {
            let cells = (0..table.row_count())
                .map(|r| match table.get(r, c) {
                    Some(v) if !is_empty(v) => CellValue::String(code_of[&v.to_string()].clone()),
                    Some(v) => v.clone(),
                    None => CellValue::Null,
                })
                .collect();
            (c, cells)
        })
        .collect();
    Ok(Pseudonymised {
        columns,
        key: PseudoKey {
            prefix: prefix.to_string(),
            pairs,
        },
        new_codes,
    })
}

pub struct Restored {
    pub columns: Vec<(usize, Vec<CellValue>)>,
    pub unknown: usize,
}

/// Replace codes by their original values (as `CellValue::String`); non-empty
/// cells that are not a known code stay and are counted.
pub fn restore(table: &DataTable, cols: &[usize], key: &PseudoKey) -> Restored {
    let map: HashMap<&str, &str> = key
        .pairs
        .iter()
        .map(|(c, v)| (c.as_str(), v.as_str()))
        .collect();
    let mut unknown = 0;
    let columns = cols
        .iter()
        .map(|&c| {
            let cells = (0..table.row_count())
                .map(|r| match table.get(r, c) {
                    Some(v) if !is_empty(v) => match map.get(v.to_string().as_str()) {
                        Some(orig) => CellValue::String((*orig).to_string()),
                        None => {
                            unknown += 1;
                            v.clone()
                        }
                    },
                    Some(v) => v.clone(),
                    None => CellValue::Null,
                })
                .collect();
            (c, cells)
        })
        .collect();
    Restored { columns, unknown }
}

/// Put replacement columns (from [`pseudonymise`] or [`restore`]) into the
/// table as one undo step, and answer how many cells changed. A column that
/// held numbers or dates becomes a text column: codes are text, and text
/// under a number type would be lost by the formats that store types.
pub fn apply_columns(table: &mut DataTable, columns: Vec<(usize, Vec<CellValue>)>) -> usize {
    let start = table.undo_stack.len();
    let mut changed = 0;
    for (c, cells) in columns {
        let before = changed;
        for (r, v) in cells.into_iter().enumerate() {
            if table.get(r, c) != Some(&v) {
                table.set(r, c, v);
                changed += 1;
            }
        }
        if changed > before {
            table.convert_column(c, "Utf8");
        }
    }
    table.coalesce_undo_since(start);
    changed
}

/// The columns in which at least one cell is a code of `key`.
pub fn columns_holding_codes(table: &DataTable, key: &PseudoKey) -> Vec<usize> {
    let codes: HashSet<&str> = key.pairs.iter().map(|(c, _)| c.as_str()).collect();
    (0..table.col_count())
        .filter(|&c| {
            (0..table.row_count()).any(
                |r| matches!(table.get(r, c), Some(CellValue::String(s)) if codes.contains(s.as_str())),
            )
        })
        .collect()
}

/// What [`code_columns`] did.
#[derive(Debug, PartialEq)]
pub struct Coded {
    /// Cells now holding a code they did not hold before.
    pub cells: usize,
    /// Codes added to the key.
    pub new_codes: usize,
}

/// Pseudonymise `cols` of `table` with the key file at `key_path`: the one
/// order every surface uses. The key is written before the table is touched,
/// so a failure never leaves codes without a key. Without `extend` a file
/// already at `key_path` is refused, since overwriting a key would strand
/// every table it coded. Nothing is written when there is nothing new.
pub fn code_columns(
    table: &mut DataTable,
    cols: &[usize],
    prefix: &str,
    key_path: &Path,
    password: &str,
    extend: bool,
) -> anyhow::Result<Coded> {
    anyhow::ensure!(!password.is_empty(), "the key file needs a password");
    let shown = key_path.display();
    let existing = if extend {
        anyhow::ensure!(key_path.exists(), "there is no key file {shown}");
        Some(read_key(key_path, password)?)
    } else {
        anyhow::ensure!(
            !key_path.exists(),
            "{shown} is already there. Extend that key or name a new file, a key is never overwritten"
        );
        None
    };
    let coded = pseudonymise(table, cols, prefix, existing.as_ref(), None)?;
    if coded.new_codes > 0 {
        write_key(&coded.key, key_path, password)?;
    }
    Ok(Coded {
        cells: apply_columns(table, coded.columns),
        new_codes: coded.new_codes,
    })
}

/// Write the key as a password-protected zip holding `key.csv` (columns
/// `code`, `value`, all text). An empty password is refused.
pub fn write_key(key: &PseudoKey, zip_path: &Path, password: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!password.is_empty(), "the key file needs a password");
    let mut t = DataTable::empty();
    t.columns = ["code", "value"]
        .iter()
        .map(|n| crate::data::ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    t.rows = key
        .pairs
        .iter()
        .map(|(c, v)| vec![CellValue::String(c.clone()), CellValue::String(v.clone())])
        .collect();
    write_table_encrypted(&t, zip_path, KEY_ENTRY, password, &WriteOptions::default())
}

/// Read a key zip. Every cell stays text (`01234` stays `01234`): the CSV is
/// parsed directly, not through the type-detecting readers.
pub fn read_key(zip_path: &Path, password: &str) -> anyhow::Result<PseudoKey> {
    let bytes = open_zip_entry(
        zip_path,
        KEY_ENTRY,
        &OpenSecret::Passphrase(password.to_string()),
    )
    .context("opening the key file (is the password right?)")?;
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(bytes.as_slice());
    let header_ok = rdr
        .headers()
        .is_ok_and(|h| h.len() == 2 && &h[0] == "code" && &h[1] == "value");
    anyhow::ensure!(
        header_ok,
        "this file is not an Octa key (header must be code,value)"
    );
    let mut pairs = Vec::new();
    for rec in rdr.records() {
        let rec = rec.context("reading key.csv")?;
        let line = rec.position().map_or(0, |p| p.line());
        anyhow::ensure!(
            rec.len() == 2,
            "key.csv line {line} does not have exactly 2 fields"
        );
        pairs.push((rec[0].to_string(), rec[1].to_string()));
    }
    let prefix = pairs
        .first()
        .and_then(|(c, _)| c.rsplit_once('-'))
        .map_or(DEFAULT_PREFIX, |(p, _)| p)
        .to_string();
    validate(&prefix, &pairs)?;
    Ok(PseudoKey { prefix, pairs })
}

#[cfg(test)]
#[path = "pseudonymise_tests.rs"]
mod tests;
