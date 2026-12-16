use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

fn table() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = [
        ("name", "Utf8"),
        ("qty", "Int64"),
        ("name", "Utf8"),
        ("day", "Date32"),
    ]
    .iter()
    .map(|(n, ty)| ColumnInfo {
        name: (*n).into(),
        data_type: (*ty).into(),
    })
    .collect();
    t.rows = vec![
        vec![
            CellValue::String("O'Brien \"Bob\" <&>".into()),
            CellValue::Int(3),
            CellValue::String("x".into()),
            CellValue::Date("2026-10-31".into()),
        ],
        vec![
            CellValue::Null,
            CellValue::Float(2.5),
            CellValue::Null,
            CellValue::Null,
        ],
    ];
    t
}

fn all(t: &DataTable) -> Block<'_> {
    Block {
        table: t,
        cols: vec![0, 1, 2, 3],
        rows: vec![0, 1],
        only: None,
    }
}

#[test]
fn json_is_an_array_of_typed_objects_in_column_order() {
    let t = table();
    let v: serde_json::Value = serde_json::from_str(&to_json(&all(&t))).unwrap();
    assert_eq!(v[0]["name"], "O'Brien \"Bob\" <&>");
    assert_eq!(v[0]["qty"], 3);
    assert_eq!(v[0]["name_2"], "x");
    assert_eq!(v[0]["day"], "2026-10-31");
    assert!(v[1]["name"].is_null());
    assert_eq!(v[1]["qty"], 2.5);
    let keys: Vec<&String> = v[0].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["name", "qty", "name_2", "day"]);
}

#[test]
fn json_has_no_infinities_and_writes_durations_as_iso() {
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "f".into(),
            data_type: "Float64".into(),
        },
        ColumnInfo {
            name: "d".into(),
            data_type: "Duration(Microsecond)".into(),
        },
        ColumnInfo {
            name: "b".into(),
            data_type: "Boolean".into(),
        },
    ];
    t.rows = vec![vec![
        CellValue::Float(f64::INFINITY),
        CellValue::Duration(90 * 60 * 1_000_000_000),
        CellValue::Bool(true),
    ]];
    let b = Block {
        table: &t,
        cols: vec![0, 1, 2],
        rows: vec![0],
        only: None,
    };
    let v: serde_json::Value = serde_json::from_str(&to_json(&b)).unwrap();
    assert!(v[0]["f"].is_null());
    assert!(v[0]["d"].as_str().unwrap().starts_with("PT"));
    assert_eq!(v[0]["b"], true);
}

#[test]
fn insert_quotes_text_and_identifiers_and_writes_null() {
    let t = table();
    let sql = to_insert(&all(&t), "my \"t\"");
    let lines: Vec<&str> = sql.lines().collect();
    assert_eq!(
        lines[0],
        r#"INSERT INTO "my ""t""" ("name", "qty", "name_2", "day") VALUES ('O''Brien "Bob" <&>', 3, 'x', '2026-10-31');"#
    );
    assert_eq!(
        lines[1],
        r#"INSERT INTO "my ""t""" ("name", "qty", "name_2", "day") VALUES (NULL, 2.5, NULL, NULL);"#
    );
}

#[test]
fn insert_writes_booleans_as_keywords() {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "ok".into(),
        data_type: "Boolean".into(),
    }];
    t.rows = vec![vec![CellValue::Bool(true)], vec![CellValue::Bool(false)]];
    let b = Block {
        table: &t,
        cols: vec![0],
        rows: vec![0, 1],
        only: None,
    };
    assert!(
        to_insert(&b, "t").contains("VALUES (TRUE);\nINSERT INTO \"t\" (\"ok\") VALUES (FALSE);")
    );
}

#[test]
fn a_cell_outside_a_disjoint_selection_counts_as_empty() {
    let t = table();
    let only: std::collections::HashSet<(usize, usize)> = [(0, 1)].into_iter().collect();
    let b = Block {
        table: &t,
        cols: vec![0, 1],
        rows: vec![0],
        only: Some(&only),
    };
    let v: serde_json::Value = serde_json::from_str(&to_json(&b)).unwrap();
    assert!(v[0]["name"].is_null());
    assert_eq!(v[0]["qty"], 3);
}

#[test]
fn the_insert_table_name_comes_from_the_database_then_the_file() {
    assert_eq!(
        insert_table_name(Some("orders"), Some("/x/y.csv")),
        "orders"
    );
    assert_eq!(
        insert_table_name(None, Some("/x/2024 sales-q1.csv")),
        "t_2024_sales_q1"
    );
    assert_eq!(insert_table_name(None, Some("/x/---.csv")), "data");
    assert_eq!(insert_table_name(Some(""), None), "data");
}

#[test]
fn pasted_text_splits_on_tabs_and_line_breaks_and_reads_quoted_cells() {
    let rows = |text: &str| parse_tsv(text);
    // What a spreadsheet copies: CRLF rows, one closing line break.
    assert_eq!(rows("a\tb\r\nc\td\r\n"), [["a", "b"], ["c", "d"]]);
    assert_eq!(rows("a\n\nb"), [vec!["a"], vec![""], vec!["b"]]);
    // A quoted cell keeps its tabs and line breaks; "" is one quote.
    assert_eq!(
        rows("\"two\nlines\"\t\"say \"\"hi\"\"\"\nx\t\"a\tb\""),
        [["two\nlines", "say \"hi\""], ["x", "a\tb"]]
    );
    // Quotes that do not close right before a tab or line break are text.
    assert_eq!(rows("\"5\" pipe\tx"), [["\"5\" pipe", "x"]]);
    assert_eq!(rows("\"open\tx"), [["\"open", "x"]]);
    // One cell with no tab or line break is pasted exactly as written.
    assert_eq!(rows("\"id\""), [["\"id\""]]);
    assert!(rows("").is_empty());
}

#[test]
fn copied_text_quotes_only_the_cells_a_paste_would_misread() {
    let mut t = table();
    t.rows[0][0] = CellValue::String("two\nlines".into());
    t.rows[0][2] = CellValue::String("\"quoted\" start".into());
    let block = all(&t);
    let tsv = to_tsv(&block);
    assert_eq!(
        tsv.lines().next(),
        Some("\"two"),
        "the line break sits inside quotes"
    );
    assert!(tsv.contains("\t\"\"\"quoted\"\" start\"\t"), "{tsv}");
    assert!(tsv.contains("\t3\t"), "plain cells stay bare: {tsv}");
    let back = parse_tsv(&tsv);
    assert_eq!(back[0][0], "two\nlines");
    assert_eq!(back[0][2], "\"quoted\" start");

    // A lone cell is quoted only when it holds a tab or line break.
    let lone = |r, c| Block {
        table: &t,
        cols: vec![c],
        rows: vec![r],
        only: None,
    };
    assert_eq!(to_tsv(&lone(0, 2)), "\"quoted\" start");
    assert_eq!(to_tsv(&lone(0, 0)), "\"two\nlines\"");
}

#[test]
fn markdown_keeps_pipes_and_line_breaks_inside_their_cell() {
    let mut t = table();
    t.rows[0][0] = CellValue::String("a|b\\c".into());
    t.rows[0][2] = CellValue::String("two\r\nlines".into());
    assert_eq!(
        to_markdown(&all(&t)),
        "| name | qty | name | day |\n| --- | --- | --- | --- |\n\
         | a\\|b\\\\c | 3 | two<br>lines | 2026-10-31 |\n\
         |  | 2.5 |  |  |\n"
    );
}
