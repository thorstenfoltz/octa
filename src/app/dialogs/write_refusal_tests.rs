use super::*;
use octa::formats::charset::Misfit;

#[test]
fn the_lines_name_character_row_and_column() {
    let u = Unstorable {
        charset: "Western European (Windows-1252)".into(),
        total: 4,
        shown: vec![
            Misfit {
                ch: 'ő',
                row: Some(12),
                column: Some("Name".into()),
            },
            Misfit {
                ch: 'Ő',
                row: None,
                column: Some("Őr".into()),
            },
            Misfit {
                ch: '中',
                row: Some(4),
                column: None,
            },
            Misfit {
                ch: '€',
                row: None,
                column: None,
            },
        ],
    };
    let lines = unstorable_lines(&u);
    assert_eq!(lines[0], "ő in row 12, column Name");
    assert_eq!(lines[1], "Ő in the column name Őr");
    assert_eq!(lines[2], "中 on line 4");
    assert_eq!(lines[3], "€");
}

#[test]
fn too_long_lines_name_row_column_and_lengths() {
    use octa::formats::fwf_writer::{LongValue, TooLong};
    let t = TooLong {
        total: 2,
        shown: vec![
            LongValue {
                row: Some(4),
                column: "city".into(),
                value: "M\u{f6}nchengladbach".into(),
                width: 8,
            },
            LongValue {
                row: None,
                column: "postcode".into(),
                value: "postcode".into(),
                width: 5,
            },
        ],
    };
    let lines = too_long_lines(&t);
    assert_eq!(
        lines[0],
        "M\u{f6}nchengladbach in row 4, column city (15 characters, room for 8)"
    );
    assert_eq!(
        lines[1],
        "The column name postcode (8 characters, room for 5)"
    );
}
