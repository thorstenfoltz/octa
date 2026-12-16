use super::*;

/// A grid from rows of letters: `t` text, `n` number or date, `.` empty.
fn grid(rows: &[&str]) -> Vec<Vec<Kind>> {
    rows.iter()
        .map(|r| {
            r.chars()
                .map(|c| match c {
                    't' => Kind::Text,
                    'n' => Kind::Other,
                    _ => Kind::Empty,
                })
                .collect()
        })
        .collect()
}

fn block(top: usize, left: usize, bottom: usize, right: usize) -> Block {
    Block {
        top,
        left,
        bottom,
        right,
    }
}

#[test]
fn two_tables_one_under_the_other() {
    let g = grid(&["ttt", "nnn", "nnn", "...", "tt.", "nn."]);
    assert_eq!(find_tables(&g), [block(0, 0, 2, 2), block(4, 0, 5, 1)]);
}

#[test]
fn two_tables_side_by_side_with_a_title_over_the_sheet() {
    let g = grid(&["t......", ".......", "tt..ttt", "nn..nnn", "nn....."]);
    assert_eq!(find_tables(&g), [block(2, 0, 4, 1), block(2, 4, 3, 6)]);
}

#[test]
fn data_cut_off_by_a_blank_row_stays_in_its_table() {
    let g = grid(&["ttt", "nnn", "...", "nnn", "tnn"]);
    // One table, so the sheet stays the one table it always was.
    assert!(find_tables(&g).is_empty());
    // With a second table below, the cut-off rows still join the first.
    let g = grid(&["ttt", "nnn", "...", "nnn", "...", "tt.", "nn."]);
    assert_eq!(find_tables(&g), [block(0, 0, 3, 2), block(5, 0, 6, 1)]);
}

#[test]
fn a_note_under_a_table_is_no_table_and_one_table_is_the_sheet() {
    let g = grid(&["tt", "nn", "..", "t."]);
    assert!(find_tables(&g).is_empty());
}

#[test]
fn an_empty_or_ragged_sheet_reads_without_a_panic() {
    assert!(find_tables(&[]).is_empty());
    assert!(find_tables(&grid(&["...", ""])).is_empty());
    let g = grid(&["tt", "n", "", "ttt", "nnn"]);
    assert_eq!(find_tables(&g), [block(0, 0, 1, 1), block(3, 0, 4, 2)]);
}

#[test]
fn names_go_both_ways_and_a_sheet_name_with_a_comma_survives() {
    assert_eq!(table_name("Sales, Q1", 2), "Sales, Q1, table 2");
    assert_eq!(parse_name("Sales, Q1, table 2"), Some(("Sales, Q1", 2)));
    assert_eq!(parse_name("Sales"), None);
    assert_eq!(parse_name("Sales, table 0"), None);
    assert_eq!(parse_name("Sales, table x"), None);
}
