use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

fn table(cols: &[&str], rows: &[&[&str]]) -> DataTable {
    let mut t = DataTable::empty();
    for c in cols {
        t.columns.push(ColumnInfo {
            name: c.to_string(),
            data_type: "Utf8".to_string(),
        });
    }
    t.rows = rows
        .iter()
        .map(|r| r.iter().map(|v| CellValue::String(v.to_string())).collect())
        .collect();
    t
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn edit_ratio_scores() {
    let edit_ratio = |a, b| similarity(SimilarityMethod::EditRatio, a, b);
    assert_eq!(edit_ratio("abc", "abc"), 1.0);
    assert!(edit_ratio("John Smith", "Jon Smith") > 0.85);
    assert!(edit_ratio("apple", "zzzzz") < 0.3);
}

#[test]
fn jaro_winkler_scores() {
    let jaro_winkler = |a, b| similarity(SimilarityMethod::JaroWinkler, a, b);
    assert_eq!(jaro_winkler("abc", "abc"), 1.0);
    assert!(jaro_winkler("Martha", "Marhta") > 0.9);
    assert!(jaro_winkler("abcd", "wxyz") < 0.3);
}

#[test]
fn token_set_ignores_order() {
    let token_set = |a, b| similarity(SimilarityMethod::TokenSet, a, b);
    assert!((token_set("john smith", "smith john") - 1.0).abs() < 1e-9);
    assert!(token_set("acme inc", "acme llc") > 0.0);
    assert!(token_set("acme inc", "acme inc") == 1.0);
}

#[test]
fn normalisation_aligns_punctuation_and_case() {
    let opts = NormalizeOpts::default();
    assert_eq!(normalize("ACME, Inc.", &opts), "acme inc");
    assert_eq!(normalize("  a   b ", &opts), "a b");
}

#[test]
fn threshold_gates_matches() {
    let t = table(&["name"], &[&["John Smith"], &["Jon Smith"], &["Zorbax"]]);
    let cfg = FuzzyDupConfig {
        key_cols: vec![0],
        threshold: 0.8,
        ..Default::default()
    };
    let res = find_fuzzy_duplicates(&t, &cfg, &never());
    assert_eq!(res.clusters.len(), 1);
    assert_eq!(res.clusters[0].rows, vec![0, 1]);

    // A very high threshold finds nothing.
    let cfg_hi = FuzzyDupConfig {
        key_cols: vec![0],
        threshold: 0.99,
        ..Default::default()
    };
    assert!(
        find_fuzzy_duplicates(&t, &cfg_hi, &never())
            .clusters
            .is_empty()
    );
}

#[test]
fn averages_across_columns() {
    // First column identical, second column differs a lot -> average
    // drops below a high threshold so the pair does NOT match.
    let t = table(&["a", "b"], &[&["same", "apple"], &["same", "zzzzz"]]);
    let cfg = FuzzyDupConfig {
        key_cols: vec![0, 1],
        threshold: 0.8,
        ..Default::default()
    };
    assert!(
        find_fuzzy_duplicates(&t, &cfg, &never())
            .clusters
            .is_empty()
    );
}

#[test]
fn transitive_clustering() {
    // A~B and B~C (chain of single-char typos) -> one cluster of three.
    let t = table(&["n"], &[&["aaaa"], &["aaab"], &["aabb"]]);
    let cfg = FuzzyDupConfig {
        key_cols: vec![0],
        threshold: 0.7,
        ..Default::default()
    };
    let res = find_fuzzy_duplicates(&t, &cfg, &never());
    assert_eq!(res.clusters.len(), 1);
    assert_eq!(res.clusters[0].rows, vec![0, 1, 2]);
    // Worst-case score is the lowest linking edge (aaaa~aabb = 0.5 < thr,
    // but the chain links via 0.75 edges), so score is the min edge used.
    assert!(res.clusters[0].score >= 0.7);
}

#[test]
fn blocking_partitions_comparisons() {
    // Same name in two different blocks must NOT cluster together.
    let t = table(&["name", "region"], &[&["Acme", "US"], &["Acme", "EU"]]);
    let cfg = FuzzyDupConfig {
        key_cols: vec![0],
        threshold: 0.9,
        block_col: Some(1),
        ..Default::default()
    };
    assert!(
        find_fuzzy_duplicates(&t, &cfg, &never())
            .clusters
            .is_empty()
    );
    // Without blocking they cluster.
    let cfg2 = FuzzyDupConfig {
        block_col: None,
        ..cfg
    };
    assert_eq!(find_fuzzy_duplicates(&t, &cfg2, &never()).clusters.len(), 1);
}

#[test]
fn cap_sets_capped_flag() {
    let rows: Vec<[&str; 1]> = vec![["x"]; 5];
    let row_refs: Vec<&[&str]> = rows.iter().map(|r| r.as_slice()).collect();
    let t = table(&["n"], &row_refs);
    let cfg = FuzzyDupConfig {
        key_cols: vec![0],
        max_rows: 3,
        ..Default::default()
    };
    let res = find_fuzzy_duplicates(&t, &cfg, &never());
    assert!(res.capped);
    assert_eq!(res.compared_rows, 3);
}

#[test]
fn cancel_short_circuits() {
    let t = table(&["n"], &[&["aaaa"], &["aaab"]]);
    let cfg = FuzzyDupConfig {
        key_cols: vec![0],
        threshold: 0.5,
        ..Default::default()
    };
    let cancelled = AtomicBool::new(true);
    let res = find_fuzzy_duplicates(&t, &cfg, &cancelled);
    // Cancelled before any comparison -> no clusters.
    assert!(res.clusters.is_empty());
}

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

/// A made-up value: a few letters, so that near-repeats happen, with an umlaut
/// and a sign outside the first 65,536 among them.
fn made_up(rng: &mut StdRng, longest: usize) -> String {
    const LETTERS: [char; 8] = ['a', 'b', 'c', 'd', ' ', 'e', '\u{fc}', '\u{1F600}'];
    let len = rng.random_range(0..=longest);
    (0..len)
        .map(|_| LETTERS[rng.random_range(0..LETTERS.len())])
        .collect()
}

/// The table by the book, which the bit-parallel form has to agree with, at
/// the lengths around its 64 bits too.
#[test]
fn the_edit_distance_is_the_textbook_one() {
    let mut rng = StdRng::seed_from_u64(1);
    for n in 0..4000 {
        let longest = [6, 20, 66, 140][n % 4];
        let a: Vec<char> = made_up(&mut rng, longest).chars().collect();
        let b: Vec<char> = made_up(&mut rng, longest).chars().collect();
        assert_eq!(levenshtein(&a, &b), levenshtein_long(&a, &b), "{a:?} {b:?}");
    }
    for len in [63, 64, 65] {
        let a = vec!['a'; len];
        let mut b = a.clone();
        b[len - 1] = 'b';
        assert_eq!(levenshtein(&a, &b), 1);
        assert_eq!(levenshtein(&a, &a), 0);
        assert_eq!(levenshtein(&a, &[]), len);
    }
}

/// Pairs left out by their length alone, and rows spread over the cores,
/// change no answer: every method finds what comparing each pair finds.
#[test]
fn a_scan_finds_what_comparing_every_pair_finds() {
    let mut rng = StdRng::seed_from_u64(2);
    for round in 0..120 {
        let rows: Vec<Vec<String>> = (0..30)
            .map(|_| {
                let block = rng.random_range(0..3).to_string();
                vec![made_up(&mut rng, 9), made_up(&mut rng, 4), block]
            })
            .collect();
        let cells: Vec<Vec<&str>> = rows
            .iter()
            .map(|r| r.iter().map(String::as_str).collect())
            .collect();
        let refs: Vec<&[&str]> = cells.iter().map(Vec::as_slice).collect();
        let t = table(&["a", "b", "block"], &refs);
        let cfg = FuzzyDupConfig {
            key_cols: if round % 2 == 0 { vec![0] } else { vec![0, 1] },
            method: [
                SimilarityMethod::EditRatio,
                SimilarityMethod::JaroWinkler,
                SimilarityMethod::TokenSet,
            ][round % 3],
            threshold: [0.5, 0.75, 0.8, 1.0][round % 4],
            block_col: (round % 5 == 0).then_some(2),
            ..Default::default()
        };
        // Row pairs that match, and the rows each one is linked with.
        let mut group: Vec<usize> = (0..rows.len()).collect();
        let mut lowest: Vec<(usize, f64)> = Vec::new();
        for i in 0..rows.len() {
            for j in i + 1..rows.len() {
                if cfg.block_col.is_some() && rows[i][2] != rows[j][2] {
                    continue;
                }
                let sum: f64 = (cfg.key_cols.iter())
                    .map(|&c| {
                        let norm = |r: usize| normalize(&rows[r][c], &cfg.normalize);
                        similarity(cfg.method, &norm(i), &norm(j))
                    })
                    .sum();
                let score = sum / cfg.key_cols.len() as f64;
                if score >= cfg.threshold {
                    lowest.push((i, score));
                    let (from, to) = (group[j], group[i]);
                    group
                        .iter_mut()
                        .filter(|g| **g == from)
                        .for_each(|g| *g = to);
                }
            }
        }
        let mut expected: Vec<FuzzyCluster> = Vec::new();
        for first in 0..rows.len() {
            let members: Vec<usize> = (0..rows.len())
                .filter(|&r| group[r] == group[first])
                .collect();
            if members.len() > 1 && members[0] == first {
                let score = (lowest.iter())
                    .filter(|(r, _)| members.contains(r))
                    .fold(f64::INFINITY, |low, (_, s)| low.min(*s));
                expected.push(FuzzyCluster {
                    rows: members,
                    score,
                });
            }
        }
        let found = find_fuzzy_duplicates(&t, &cfg, &never());
        assert_eq!(found.clusters, expected, "round {round}: {cfg:?}");
    }
}
