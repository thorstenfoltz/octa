use super::*;

fn sales(renamed: &[(usize, &str)]) -> Renames {
    Renames {
        tables: vec![Table {
            part: "xl/tables/table1.xml".into(),
            name: "Sales".into(),
            columns: ["item", "price", "it's #1", "total"]
                .map(String::from)
                .into(),
            renamed: renamed.iter().map(|(i, n)| (*i, n.to_string())).collect(),
            ..Table::default()
        }],
        ..Renames::default()
    }
}

#[test]
fn every_form_of_reference_gets_the_new_name() {
    let names = sales(&[(1, "cost"), (2, "first")]);
    for (formula, want) in [
        ("SUM(Sales[price])", "SUM(Sales[cost])"),
        ("sum(SALES[Price])/2", "sum(SALES[cost])/2"),
        (
            "Sales[[#This Row],[price]]*2",
            "Sales[[#This Row],[cost]]*2",
        ),
        (
            "SUM(Sales[[#Totals],[price]:[total]])",
            "SUM(Sales[[#Totals],[cost]:[total]])",
        ),
        ("Sales[it''s '#1]+Sales[price]", "Sales[first]+Sales[cost]"),
        ("'a[b'!A1+Sales[[price]]", "'a[b'!A1+Sales[[cost]]"),
        ("[1]Sheet1!A1+Sales[price]", "[1]Sheet1!A1+Sales[cost]"),
    ] {
        assert_eq!(names.renamed(formula).as_deref(), Some(want), "{formula}");
    }
}

#[test]
fn what_is_not_the_column_of_this_table_stays() {
    let names = sales(&[(1, "cost")]);
    for formula in [
        r#"IF(A1="Sales[price]",1,0)"#,
        "'Sales[price]'!A1",
        "Sales[total]+Sales[#All]+Sales[]",
        "MySales[price]+Sales2[price]+Old.Sales[price]",
        "[1]!Sales[price]",
        "'[2]x'!Sales[price]",
        "price+Sales",
        "Sales[price",
    ] {
        assert_eq!(names.renamed(formula), None, "{formula}");
    }
}

#[test]
fn a_new_name_is_spelled_as_a_formula_needs_it() {
    let names = sales(&[(1, "net [EUR] #1")]);
    assert_eq!(
        names.renamed("Sales[price]").as_deref(),
        Some("Sales[[net '[EUR'] '#1]]")
    );
    assert_eq!(
        names.renamed("Sales[[item]:[price]]").as_deref(),
        Some("Sales[[item]:[net '[EUR'] '#1]]")
    );
    assert_eq!(
        sales(&[(1, "Nettopreis je Stück")])
            .renamed("Sales[price]")
            .as_deref(),
        Some("Sales[Nettopreis je Stück]")
    );
}

#[test]
fn two_names_trading_places_are_both_followed() {
    let names = sales(&[(0, "price"), (1, "item")]);
    assert_eq!(
        names.renamed("Sales[price]&Sales[item]").as_deref(),
        Some("Sales[item]&Sales[price]")
    );
}

/// Only the part that holds the name changes, and entities in a formula
/// survive whether or not it does.
#[test]
fn the_rest_of_a_part_is_written_as_it_was() {
    let names = sales(&[(1, "cost")]);
    let rewrite = |xml: &str| {
        let mut out = Vec::new();
        let changed = names
            .rewrite("xl/worksheets/sheet1.xml", xml.as_bytes(), &mut out)
            .unwrap();
        (changed, String::from_utf8(out).unwrap())
    };
    let same = r#"<c r="A1" t="str"><f>A2&amp;"x&lt;"</f><v>Sales[price]</v></c>"#;
    assert_eq!(rewrite(same), (false, same.to_string()));
    let (changed, out) = rewrite(r#"<x:f t="shared">Sales[price]&amp;"&lt;"</x:f><x:f/>"#);
    assert!(changed);
    assert_eq!(
        out,
        r#"<x:f t="shared">Sales[cost]&amp;&quot;&lt;&quot;</x:f><x:f/>"#
    );
}

/// Excel stores a line break in a column's name as `_x000a_`.
#[test]
fn a_line_break_in_a_name_goes_both_ways() {
    let xml = r#"<table displayName="Sales" ref="B3:C9"><tableColumns count="2"><tableColumn id="1" name="net_x000a_price"/><tableColumn id="2" name="a_x1"/></tableColumns></table>"#;
    let table = Table::read(xml.as_bytes(), "t".into()).unwrap();
    assert_eq!(table.first, (2, 1));
    assert_eq!(table.columns, ["net\nprice", "a_x1"]);
    let e = BytesStart::from_content(r#"tableColumn id="1" name="x""#, 11);
    let new = with_name(&e, "a\n\"b\"");
    assert_eq!(attr(&new, "id").as_deref(), Some("1"));
    assert_eq!(attr(&new, "name").as_deref(), Some("a_x000a_\"b\""));
    let headless = xml.replace("ref=", r#"headerRowCount="0" ref="#);
    assert!(Table::read(headless.as_bytes(), "t".into()).is_none());
}
