//! Find *near*-duplicate rows: rows that are almost the same on the chosen
//! columns (typos, spacing, reordered words). Sibling to [`duplicates`] (which
//! only catches exact matches).
//!
//! Pure and testable (no UI). The GUI dialog and the MCP `fuzzy_duplicates`
//! tool both call [`find_fuzzy_duplicates`]. Three hand-rolled similarity
//! methods (no `strsim` dependency), per-column averaging, optional exact-match
//! blocking, a row cap, transitive (union-find) clustering, and cooperative
//! cancellation.
//!
//! [`duplicates`]: crate::data::duplicates

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::data::{DataTable, on_every_core};

/// How two cell strings are scored for similarity (0.0..=1.0).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum SimilarityMethod {
    /// Normalised Levenshtein: `1 - edits / max_len`. Good for typos.
    #[default]
    EditRatio,
    /// Jaro-Winkler: prefix-weighted; strong on names.
    JaroWinkler,
    /// Jaccard over whitespace-split word sets; word order / punctuation
    /// matter less.
    TokenSet,
}

/// Pre-comparison normalisation toggles (all on by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct NormalizeOpts {
    /// Lowercase.
    pub lower: bool,
    /// Trim and collapse internal whitespace runs to a single space.
    pub collapse_ws: bool,
    /// Remove punctuation.
    pub strip_punct: bool,
}

impl Default for NormalizeOpts {
    fn default() -> Self {
        Self {
            lower: true,
            collapse_ws: true,
            strip_punct: true,
        }
    }
}

/// Configuration for one fuzzy-duplicate scan.
#[derive(Debug, Clone)]
pub struct FuzzyDupConfig {
    /// Columns whose values are compared (averaged). Out-of-range skipped.
    pub key_cols: Vec<usize>,
    pub method: SimilarityMethod,
    /// Match threshold, 0.0..=1.0. A pair matches when its average similarity
    /// across `key_cols` is `>= threshold`.
    pub threshold: f64,
    pub normalize: NormalizeOpts,
    /// Optional exact-match blocking key: only rows sharing this column's
    /// un-normalised value are compared, which makes large tables feasible.
    pub block_col: Option<usize>,
    /// Only the first `max_rows` rows are considered.
    pub max_rows: usize,
}

impl Default for FuzzyDupConfig {
    fn default() -> Self {
        Self {
            key_cols: Vec::new(),
            method: SimilarityMethod::EditRatio,
            threshold: 0.85,
            normalize: NormalizeOpts::default(),
            block_col: None,
            max_rows: 20_000,
        }
    }
}

/// One cluster of mutually-near rows. `score` is the **lowest** linking
/// similarity within the cluster (honest worst case).
#[derive(Debug, Clone, PartialEq)]
pub struct FuzzyCluster {
    pub rows: Vec<usize>,
    pub score: f64,
}

/// Result of a scan.
#[derive(Debug, Clone, PartialEq)]
pub struct FuzzyResult {
    pub clusters: Vec<FuzzyCluster>,
    /// How many rows were actually examined (after the cap).
    pub compared_rows: usize,
    /// True when the table held more than `max_rows` rows.
    pub capped: bool,
}

/// Normalise one cell string per `opts`.
pub fn normalize(s: &str, opts: &NormalizeOpts) -> String {
    let mut out = s.to_string();
    if opts.lower {
        out = out.to_lowercase();
    }
    if opts.strip_punct {
        out = out
            .chars()
            .map(|c| if c.is_ascii_punctuation() { ' ' } else { c })
            .collect();
    }
    if opts.collapse_ws {
        out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    out
}

/// Levenshtein edit distance over chars.
pub(crate) fn levenshtein(a: &[char], b: &[char]) -> usize {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.is_empty() {
        return long.len();
    }
    if short.len() > 64 {
        return levenshtein_long(short, long);
    }
    // Myers' bit-parallel form: one column of the table at a time, a bit for
    // each char of `short`, which is what makes a scan of millions of pairs
    // possible.
    let mut ascii = [0u64; 128];
    for (i, &c) in short.iter().enumerate() {
        if c.is_ascii() {
            ascii[c as usize] |= 1 << i;
        }
    }
    let places = |c: char| {
        if c.is_ascii() {
            return ascii[c as usize];
        }
        (short.iter().enumerate())
            .filter(|(_, s)| **s == c)
            .fold(0, |bits, (i, _)| bits | 1 << i)
    };
    let last = 1u64 << (short.len() - 1);
    let (mut up, mut down) = (!0u64, 0u64);
    let mut distance = short.len();
    for &c in long {
        let same = places(c);
        let vertical = same | down;
        let across = ((same & up).wrapping_add(up) ^ up) | same;
        let more = down | !(across | up);
        let less = up & across;
        if more & last != 0 {
            distance += 1;
        }
        if less & last != 0 {
            distance -= 1;
        }
        let more = more << 1 | 1;
        up = less << 1 | !(vertical | more);
        down = more & vertical;
    }
    distance
}

/// [`levenshtein`] of any length, by the two-row table.
fn levenshtein_long(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// `1 - lev / max_len`. Two empty strings count as identical (1.0).
fn edit_ratio(a: &[char], b: &[char]) -> f64 {
    let max_len = a.len().max(b.len());
    if max_len == 0 {
        return 1.0;
    }
    1.0 - (levenshtein(a, b) as f64 / max_len as f64)
}

/// Jaro-Winkler similarity.
fn jaro_winkler(a: &[char], b: &[char]) -> f64 {
    // Winkler boost for a common prefix (up to 4 chars), p = 0.1.
    let prefix = (a.iter().zip(b).take(4))
        .take_while(|(x, y)| x == y)
        .count();
    winkler(jaro(a, b), prefix)
}

fn winkler(jaro: f64, prefix: usize) -> f64 {
    jaro + (prefix as f64) * 0.1 * (1.0 - jaro)
}

fn jaro(a: &[char], b: &[char]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let match_dist = (a.len().max(b.len()) / 2).saturating_sub(1);
    let mut a_matched = vec![false; a.len()];
    let mut b_matched = vec![false; b.len()];
    let mut matches = 0usize;
    for (i, &ca) in a.iter().enumerate() {
        let start = i.saturating_sub(match_dist);
        let end = (i + match_dist + 1).min(b.len());
        for j in start..end {
            if !b_matched[j] && b[j] == ca {
                a_matched[i] = true;
                b_matched[j] = true;
                matches += 1;
                break;
            }
        }
    }
    if matches == 0 {
        return 0.0;
    }
    // Count transpositions.
    let mut transpositions = 0usize;
    let mut k = 0usize;
    for (i, &m) in a_matched.iter().enumerate() {
        if !m {
            continue;
        }
        while !b_matched[k] {
            k += 1;
        }
        if a[i] != b[k] {
            transpositions += 1;
        }
        k += 1;
    }
    let m = matches as f64;
    let t = (transpositions / 2) as f64;
    (m / a.len() as f64 + m / b.len() as f64 + (m - t) / m) / 3.0
}

/// Jaccard similarity of two word sets, each sorted and without repeats.
fn token_set(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let (mut i, mut j, mut inter) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => (i, j, inter) = (i + 1, j + 1, inter + 1),
        }
    }
    inter as f64 / (a.len() + b.len() - inter) as f64
}

/// A normalised value taken apart the way a method compares it, once for all
/// the comparisons it takes part in.
pub(crate) enum Prepared {
    Chars(Vec<char>),
    /// Sorted, without repeats.
    Words(Vec<String>),
}

pub(crate) fn prepare(method: SimilarityMethod, text: &str) -> Prepared {
    match method {
        SimilarityMethod::EditRatio | SimilarityMethod::JaroWinkler => {
            Prepared::Chars(text.chars().collect())
        }
        SimilarityMethod::TokenSet => {
            let mut words: Vec<String> = text.split_whitespace().map(String::from).collect();
            words.sort_unstable();
            words.dedup();
            Prepared::Words(words)
        }
    }
}

fn similarity_of(method: SimilarityMethod, a: &Prepared, b: &Prepared) -> f64 {
    match (a, b) {
        (Prepared::Chars(a), Prepared::Chars(b)) if method == SimilarityMethod::JaroWinkler => {
            jaro_winkler(a, b)
        }
        (Prepared::Chars(a), Prepared::Chars(b)) => edit_ratio(a, b),
        (Prepared::Words(a), Prepared::Words(b)) => token_set(a, b),
        _ => 0.0,
    }
}

/// The most [`similarity_of`] can say, from the lengths alone.
fn similarity_at_most(method: SimilarityMethod, a: &Prepared, b: &Prepared) -> f64 {
    let (a, b) = match (a, b) {
        (Prepared::Chars(a), Prepared::Chars(b)) => (a.len(), b.len()),
        (Prepared::Words(a), Prepared::Words(b)) => (a.len(), b.len()),
        _ => return 1.0,
    };
    if a == b {
        return 1.0;
    }
    let share = a.min(b) as f64 / a.max(b) as f64;
    match method {
        SimilarityMethod::EditRatio | SimilarityMethod::TokenSet => share,
        SimilarityMethod::JaroWinkler => winkler((share + 2.0) / 3.0, 4),
    }
}

/// The average similarity of two rows over their columns, `None` when it is
/// below `threshold`.
pub(crate) fn row_similarity(
    method: SimilarityMethod,
    a: &[Prepared],
    b: &[Prepared],
    threshold: f64,
) -> Option<f64> {
    let average = |measure: fn(SimilarityMethod, &Prepared, &Prepared) -> f64| {
        let sum: f64 = a.iter().zip(b).map(|(a, b)| measure(method, a, b)).sum();
        sum / a.len().max(1) as f64
    };
    // Most pairs are of too different a length to reach it. The margin is for
    // the last digit of the two averages.
    if average(similarity_at_most) < threshold - 1e-9 {
        return None;
    }
    let score = average(similarity_of);
    (score >= threshold).then_some(score)
}

/// Score two strings in `0.0..=1.0` under `method`.
///
/// The fuzzy **join** compares across two tables using exactly the measures
/// the fuzzy **duplicate** scan uses within one. Two implementations of "how
/// similar are these" would eventually disagree, and a user would have no way
/// to tell which one they were looking at.
pub fn similarity(method: SimilarityMethod, a: &str, b: &str) -> f64 {
    similarity_of(method, &prepare(method, a), &prepare(method, b))
}

/// Disjoint-set (union-find) over row indices `0..n`.
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, x: usize) -> usize {
        let mut root = x;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        // Path compression.
        let mut cur = x;
        while self.parent[cur] != root {
            let next = self.parent[cur];
            self.parent[cur] = root;
            cur = next;
        }
        root
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[ra] = rb;
        }
    }
}

/// Find near-duplicate clusters. See the module docs. `cancel` is polled
/// between rows; on cancellation the clusters found so far are returned.
pub fn find_fuzzy_duplicates(
    table: &DataTable,
    cfg: &FuzzyDupConfig,
    cancel: &AtomicBool,
) -> FuzzyResult {
    let total = table.row_count();
    let col_count = table.col_count();
    let key_cols: Vec<usize> = cfg
        .key_cols
        .iter()
        .copied()
        .filter(|&c| c < col_count)
        .collect();

    let capped = total > cfg.max_rows;
    let compared_rows = total.min(cfg.max_rows);
    if key_cols.is_empty() || compared_rows < 2 {
        return FuzzyResult {
            clusters: Vec::new(),
            compared_rows,
            capped,
        };
    }

    // Pre-normalise every key cell once.
    let norm: Vec<Vec<Prepared>> = (0..compared_rows)
        .map(|r| {
            key_cols
                .iter()
                .map(|&c| {
                    let raw = table.get(r, c).map(|v| v.to_string()).unwrap_or_default();
                    prepare(cfg.method, &normalize(&raw, &cfg.normalize))
                })
                .collect()
        })
        .collect();

    // Partition rows into blocks (exact un-normalised block-col value, or one
    // block holding everything).
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    match cfg.block_col.filter(|&c| c < col_count) {
        Some(bc) => {
            let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
            for r in 0..compared_rows {
                let key = table.get(r, bc).map(|v| v.to_string()).unwrap_or_default();
                by_key.entry(key).or_default().push(r);
            }
            blocks.extend(by_key.into_values());
        }
        None => blocks.push((0..compared_rows).collect()),
    }

    let mut uf = UnionFind::new(compared_rows);
    // Lowest linking similarity seen for each matched (smaller<-larger) edge,
    // used to compute each cluster's worst-case score.
    let mut edge_scores: Vec<f64> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();

    // Each row against the rows after it in its block.
    let jobs: Vec<(usize, &[usize])> = (blocks.iter())
        .flat_map(|block| (block.iter().enumerate()).map(|(i, &row)| (row, &block[i + 1..])))
        .collect();
    let found = on_every_core(&jobs, |&(ra, others)| {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        (others.iter())
            .filter_map(|&rb| {
                let score = row_similarity(cfg.method, &norm[ra], &norm[rb], cfg.threshold)?;
                Some((ra, rb, score))
            })
            .collect()
    });
    for (ra, rb, score) in found.into_iter().flatten() {
        uf.union(ra, rb);
        edges.push((ra, rb));
        edge_scores.push(score);
    }

    // Derive cluster membership from every row that participated in an edge,
    // grouped by its union-find root.
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    {
        let mut seen = vec![false; compared_rows];
        for &(ra, rb) in &edges {
            for r in [ra, rb] {
                if !seen[r] {
                    seen[r] = true;
                    let root = uf.find(r);
                    members.entry(root).or_default().push(r);
                }
            }
        }
    }

    // Per-cluster worst-case score = min over its edges.
    let mut cluster_min: HashMap<usize, f64> = HashMap::new();
    for (&(ra, _), &s) in edges.iter().zip(edge_scores.iter()) {
        let root = uf.find(ra);
        let e = cluster_min.entry(root).or_insert(f64::INFINITY);
        if s < *e {
            *e = s;
        }
    }

    let mut clusters: Vec<FuzzyCluster> = members
        .into_iter()
        .map(|(root, mut rows)| {
            rows.sort_unstable();
            FuzzyCluster {
                rows,
                score: cluster_min.get(&root).copied().unwrap_or(0.0),
            }
        })
        .collect();
    // Stable, deterministic order: by first row index.
    clusters.sort_by_key(|c| c.rows.first().copied().unwrap_or(0));

    FuzzyResult {
        clusters,
        compared_rows,
        capped,
    }
}

#[cfg(test)]
#[path = "fuzzy_duplicates_tests.rs"]
mod tests;
