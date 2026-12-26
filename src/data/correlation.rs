//! Pairwise correlation matrix over a table's numeric columns. Backs the MCP
//! `correlation` tool. Pure (no IO), so it is unit-testable and reusable.
//!
//! Pearson measures linear association; Spearman measures monotonic
//! association by correlating the value ranks. For each column pair only the
//! rows where *both* values are present and finite are used; a pair with fewer
//! than two such rows, or with zero variance in either column, yields `None`.

use super::{CellValue, ColumnInfo, DataTable, on_every_core};

/// Correlation method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrMethod {
    Pearson,
    Spearman,
}

impl CorrMethod {
    /// Parse a case-insensitive method name. Defaults handled by the caller.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pearson" => Some(CorrMethod::Pearson),
            "spearman" => Some(CorrMethod::Spearman),
            _ => None,
        }
    }
}

/// Result of [`correlation_matrix`]: the numeric column names and a square
/// matrix of correlation coefficients (`None` where undefined).
#[derive(Debug, Clone)]
pub struct CorrMatrix {
    pub columns: Vec<String>,
    /// `matrix[i][j]` is the correlation of column `i` with column `j`.
    pub matrix: Vec<Vec<Option<f64>>>,
}

/// Number of non-null cells sampled when deciding whether a column is numeric.
const TYPE_SAMPLE: usize = 100;

fn cell_to_f64(value: &CellValue) -> Option<f64> {
    match value {
        CellValue::Null => None,
        CellValue::Int(i) => Some(*i as f64),
        CellValue::Float(f) => Some(*f),
        CellValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        other => {
            let s = other.to_string();
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                t.parse::<f64>().ok()
            }
        }
    }
}

/// True when the column reads as numeric: either a numeric Arrow type name
/// (`Int64`, `Float64`, `Decimal128(10, 2)`, ...), or a sampled run of non-null
/// cells that mostly parse as numbers.
fn is_numeric_column(table: &DataTable, col: usize) -> bool {
    let ty = table.columns[col].data_type.to_ascii_lowercase();
    if ["int", "float", "double", "decimal", "real", "uint"]
        .iter()
        .any(|k| ty.contains(k))
    {
        return true;
    }
    let mut seen = 0usize;
    let mut numeric = 0usize;
    for r in 0..table.row_count() {
        if seen >= TYPE_SAMPLE {
            break;
        }
        match table.get(r, col) {
            Some(CellValue::Null) | None => continue,
            Some(v) => {
                seen += 1;
                if cell_to_f64(v).is_some() {
                    numeric += 1;
                }
            }
        }
    }
    seen > 0 && numeric * 100 >= seen * 90
}

/// Indices of the columns a correlation covers. A text column of numeric
/// strings (a Postgres NUMERIC arrives as one) counts, as the cells decide.
pub fn numeric_columns(table: &DataTable) -> Vec<usize> {
    (0..table.col_count())
        .filter(|&c| is_numeric_column(table, c))
        .collect()
}

/// Compute the correlation matrix over every numeric column.
pub fn correlation_matrix(table: &DataTable, method: CorrMethod) -> CorrMatrix {
    let cols = numeric_columns(table);
    let names: Vec<String> = cols
        .iter()
        .map(|&c| table.columns[c].name.clone())
        .collect();

    // Extract each numeric column as a Vec<Option<f64>> once.
    let data: Vec<Vec<Option<f64>>> = cols
        .iter()
        .map(|&c| {
            (0..table.row_count())
                .map(|r| table.get(r, c).and_then(cell_to_f64))
                .collect()
        })
        .collect();

    let n = cols.len();
    let mut matrix = vec![vec![None; n]; n];
    let pairs: Vec<(usize, usize)> = (0..n).flat_map(|i| (i..n).map(move |j| (i, j))).collect();
    let found = on_every_core(&pairs, |&(i, j)| correlate(&data[i], &data[j], method));
    for ((i, j), r) in pairs.into_iter().zip(found) {
        // Exactly 1 for a column with any spread (None without): the formula
        // gives cov / (sqrt(v) * sqrt(v)), which rounds to 0.9999999999999999.
        let r = if i == j { r.map(|_| 1.0) } else { r };
        matrix[i][j] = r;
        matrix[j][i] = r;
    }

    CorrMatrix {
        columns: names,
        matrix,
    }
}

/// Correlate two aligned columns over rows where both are present.
fn correlate(a: &[Option<f64>], b: &[Option<f64>], method: CorrMethod) -> Option<f64> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for (x, y) in a.iter().zip(b.iter()) {
        if let (Some(x), Some(y)) = (x, y)
            && x.is_finite()
            && y.is_finite()
        {
            xs.push(*x);
            ys.push(*y);
        }
    }
    if xs.len() < 2 {
        return None;
    }
    match method {
        CorrMethod::Pearson => pearson(&xs, &ys),
        CorrMethod::Spearman => {
            let rx = ranks(&xs);
            let ry = ranks(&ys);
            pearson(&rx, &ry)
        }
    }
}

/// Whether every value is the same. The mean of a thousand 0.1 is not quite
/// 0.1, so a spread worked out from it is not 0, and two columns that never
/// change were a perfect -1.
pub(crate) fn all_equal(values: &[f64]) -> bool {
    values.iter().all(|v| *v == values[0])
}

fn pearson(xs: &[f64], ys: &[f64]) -> Option<f64> {
    if all_equal(xs) || all_equal(ys) {
        return None;
    }
    let n = xs.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / n;
    let mean_y = ys.iter().sum::<f64>() / n;
    let mut cov = 0.0;
    let mut var_x = 0.0;
    let mut var_y = 0.0;
    for (x, y) in xs.iter().zip(ys.iter()) {
        let dx = x - mean_x;
        let dy = y - mean_y;
        cov += dx * dy;
        var_x += dx * dx;
        var_y += dy * dy;
    }
    if var_x <= 0.0 || var_y <= 0.0 {
        return None;
    }
    let r = cov / (var_x.sqrt() * var_y.sqrt());
    Some(r.clamp(-1.0, 1.0))
}

/// Fractional ranks (1-based), averaging ties.
fn ranks(values: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..values.len()).collect();
    idx.sort_by(|&a, &b| {
        values[a]
            .partial_cmp(&values[b])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out = vec![0.0; values.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i + 1;
        while j < idx.len() && values[idx[j]] == values[idx[i]] {
            j += 1;
        }
        // Ranks i+1..=j averaged (1-based).
        let avg = ((i + 1 + j) as f64) / 2.0;
        for &k in &idx[i..j] {
            out[k] = avg;
        }
        i = j;
    }
    out
}

/// Render a [`CorrMatrix`] as a [`DataTable`]: a leading `variable` text column
/// then one Float64 column per variable. `None` coefficients become Null cells
/// so the table view renders them blank.
pub fn matrix_to_table(m: &CorrMatrix) -> DataTable {
    let mut table = DataTable::empty();
    table.columns.push(ColumnInfo {
        name: "variable".to_string(),
        data_type: "Utf8".to_string(),
    });
    for name in &m.columns {
        table.columns.push(ColumnInfo {
            name: name.clone(),
            data_type: "Float64".to_string(),
        });
    }
    for (i, name) in m.columns.iter().enumerate() {
        let mut row = Vec::with_capacity(m.columns.len() + 1);
        row.push(CellValue::String(name.clone()));
        row.extend(
            m.matrix[i]
                .iter()
                .take(m.columns.len())
                .map(|v| v.map_or(CellValue::Null, CellValue::Float)),
        );
        table.rows.push(row);
    }
    table
}

#[cfg(test)]
#[path = "correlation_tests.rs"]
mod tests;
