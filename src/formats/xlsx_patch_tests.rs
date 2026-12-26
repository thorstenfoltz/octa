use super::*;
use crate::data::CellValue;
use crate::data::sheet_origin::{CellPatch, SheetPatch};

const SHEET: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    r#"<dimension ref="A1:B3"/><sheetData>"#,
    r#"<row r="1" spans="1:2"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>"#,
    r#"<row r="2" spans="1:2"><c r="A2" s="1"><v>1</v></c><c r="B2" s="2"><f>A2*2</f><v>2</v></c></row>"#,
    r#"<row r="3" spans="1:2"><c r="A3" s="1"><v>3</v></c><c r="B3" s="2"><f>A3*2</f><v>6</v></c></row>"#,
    r#"</sheetData></worksheet>"#
);

fn cell(row: u32, col: u32, value: CellValue) -> CellPatch {
    CellPatch {
        row,
        col,
        value,
        style_from: None,
        was_temporal: false,
        must_be_empty: false,
    }
}

fn patch(cells: Vec<CellPatch>) -> SheetPatch {
    SheetPatch {
        sheet: "S".into(),
        cells,
        appended: Vec::new(),
        added_cols: Vec::new(),
    }
}

/// Format 1 shows dates, 0 and 2 to 9 do not.
fn formats() -> CellFormats {
    let plain = r#"<xf numFmtId="0"/>"#;
    let xml = format!(
        r#"<styleSheet><cellXfs count="10">{plain}<xf numFmtId="14"/>{}</cellXfs></styleSheet>"#,
        plain.repeat(8)
    );
    CellFormats::read(xml.into_bytes()).unwrap()
}

fn run(xml: &str, p: &SheetPatch) -> anyhow::Result<String> {
    let mut out = Vec::new();
    rewrite_sheet(xml.as_bytes(), p, false, &mut formats(), &mut out)?;
    Ok(String::from_utf8(out)?)
}

#[test]
fn cell_names_count_like_excel() {
    assert_eq!(cell_name(0, 0), "A1");
    assert_eq!(cell_name(9, 25), "Z10");
    assert_eq!(cell_name(0, 26), "AA1");
    assert_eq!(cell_name(0, 16_383), "XFD1");
}

#[test]
fn an_untouched_sheet_comes_out_as_it_went_in() {
    assert_eq!(run(SHEET, &patch(vec![])).unwrap(), SHEET);
}

#[test]
fn a_changed_number_keeps_the_cells_style() {
    let out = run(SHEET, &patch(vec![cell(1, 0, CellValue::Int(5))])).unwrap();
    assert!(out.contains(r#"<c r="A2" s="1"><v>5</v></c>"#), "{out}");
    assert!(out.contains("<f>A2*2</f>"), "the formula beside it stays");
    assert!(
        out.contains(r#"<row r="2">"#),
        "spans dropped on the touched row"
    );
    assert!(
        out.contains(r#"<row r="3" spans="1:2">"#),
        "other rows untouched"
    );
}

#[test]
fn text_is_written_inline_and_escaped() {
    let out = run(
        SHEET,
        &patch(vec![cell(2, 0, CellValue::String("x & y".into()))]),
    )
    .unwrap();
    assert!(
        out.contains(
            r#"<c r="A3" s="1" t="inlineStr"><is><t xml:space="preserve">x &amp; y</t></is></c>"#
        ),
        "{out}"
    );
}

#[test]
fn an_edited_formula_cell_becomes_a_value() {
    let out = run(SHEET, &patch(vec![cell(1, 1, CellValue::Int(9))])).unwrap();
    assert!(out.contains(r#"<c r="B2" s="2"><v>9</v></c>"#), "{out}");
    assert!(!out.contains("A2*2"));
    assert!(out.contains("A3*2"));
}

#[test]
fn a_cell_that_was_not_there_is_put_in_column_order() {
    let out = run(SHEET, &patch(vec![cell(1, 2, CellValue::Bool(true))])).unwrap();
    assert!(
        out.contains(r#"<v>2</v></c><c r="C2" t="b"><v>1</v></c></row>"#),
        "{out}"
    );
    assert!(out.contains(r#"<dimension ref="A1:C3"/>"#), "{out}");
}

#[test]
fn a_new_row_goes_at_the_end_with_the_style_of_the_row_above() {
    let p = patch(vec![CellPatch {
        style_from: Some((2, 0)),
        must_be_empty: true,
        ..cell(3, 0, CellValue::Float(7.5))
    }]);
    let out = run(SHEET, &p).unwrap();
    assert!(
        out.contains(r#"</row><row r="4"><c r="A4" s="1"><v>7.5</v></c></row></sheetData>"#),
        "{out}"
    );
    assert!(out.contains(r#"<dimension ref="A1:B4"/>"#), "{out}");
}

#[test]
fn a_missing_row_between_two_rows_is_put_between_them() {
    let xml = SHEET.replace(
        r#"<row r="2" spans="1:2"><c r="A2" s="1"><v>1</v></c><c r="B2" s="2"><f>A2*2</f><v>2</v></c></row>"#,
        "",
    );
    let out = run(&xml, &patch(vec![cell(1, 0, CellValue::Int(1))])).unwrap();
    assert!(
        out.contains(r#"</row><row r="2"><c r="A2"><v>1</v></c></row><row r="3""#),
        "{out}"
    );
}

#[test]
fn an_empty_sheet_gets_its_rows() {
    let xml = concat!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        r#"<dimension ref="A1"/><sheetData/></worksheet>"#
    );
    let out = run(xml, &patch(vec![cell(0, 0, CellValue::Int(1))])).unwrap();
    assert!(
        out.contains(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#),
        "{out}"
    );
}

#[test]
fn rows_and_cells_without_a_position_count_on_from_the_last() {
    let xml = concat!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        r#"<row><c><v>1</v></c><c><v>2</v></c></row><row><c><v>3</v></c></row>"#,
        r#"</sheetData></worksheet>"#
    );
    let out = run(xml, &patch(vec![cell(1, 1, CellValue::Int(4))])).unwrap();
    assert!(
        out.contains(r#"<row><c><v>3</v></c><c r="B2"><v>4</v></c></row>"#),
        "{out}"
    );
}

#[test]
fn a_prefixed_sheet_gets_prefixed_cells() {
    let xml = concat!(
        r#"<x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        r#"<x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
    );
    let out = run(xml, &patch(vec![cell(0, 1, CellValue::Int(2))])).unwrap();
    assert!(
        out.contains(r#"<x:c r="B1"><x:v>2</x:v></x:c></x:row>"#),
        "{out}"
    );
}

#[test]
fn a_new_row_over_a_filled_cell_is_refused() {
    let p = patch(vec![CellPatch {
        style_from: Some((1, 0)),
        must_be_empty: true,
        ..cell(2, 0, CellValue::Int(1))
    }]);
    let e = run(SHEET, &p).unwrap_err();
    assert_eq!(
        e.downcast_ref::<Refusal>(),
        Some(&Refusal::Occupied("A3".into()))
    );
}

#[test]
fn editing_the_first_cell_of_a_shared_formula_is_refused() {
    let xml = SHEET.replace(
        "<f>A2*2</f>",
        r#"<f t="shared" ref="B2:B3" si="0">A2*2</f>"#,
    );
    let e = run(&xml, &patch(vec![cell(1, 1, CellValue::Int(1))])).unwrap_err();
    assert_eq!(
        e.downcast_ref::<Refusal>(),
        Some(&Refusal::SharedFormula("B2".into()))
    );
}

#[test]
fn dates_become_serial_numbers_in_either_date_system() {
    let d = CellValue::Date("2024-03-15".into());
    assert_eq!(serial(&d, false), Some(45366.0));
    assert_eq!(serial(&d, true), Some(43904.0));
    let dt = CellValue::DateTime("2024-03-15 12:00:00".into());
    assert_eq!(serial(&dt, false), Some(45366.5));
    assert_eq!(
        serial(&CellValue::Time(43_200_000_000_000), false),
        Some(0.5)
    );
    // Excel's calendar has a 29 February 1900; the days before it were a day off.
    let first = |day: &str| serial(&CellValue::Date(day.into()), false);
    assert_eq!(first("1899-12-31"), None);
    assert_eq!(first("1900-01-01"), Some(1.0));
    assert_eq!(first("1900-02-28"), Some(59.0));
    assert_eq!(first("1900-03-01"), Some(61.0));
    let p = patch(vec![CellPatch {
        was_temporal: true,
        ..cell(1, 0, d.clone())
    }]);
    assert!(
        run(SHEET, &p)
            .unwrap()
            .contains(r#"<c r="A2" s="1"><v>45366</v></c>"#)
    );
}

#[test]
fn a_date_over_a_number_or_text_gets_a_date_format() {
    let d = CellValue::DateTime("2024-03-15 12:00:00".into());
    // B2 shows no dates (format 2), B1 is text without a format. Both take a
    // format added behind the file's ten.
    let out = run(
        SHEET,
        &patch(vec![cell(1, 1, d.clone()), cell(0, 1, d.clone())]),
    )
    .unwrap();
    assert!(
        out.contains(r#"<c r="B1" s="10"><v>45366.5</v></c>"#),
        "{out}"
    );
    assert!(
        out.contains(r#"<c r="B2" s="11"><v>45366.5</v></c>"#),
        "{out}"
    );
    // Text Octa read as a date on opening stays text, like its column.
    let p = patch(vec![CellPatch {
        was_temporal: true,
        ..cell(0, 1, d)
    }]);
    let out = run(SHEET, &p).unwrap();
    assert!(
        out.contains(r#"<t xml:space="preserve">2024-03-15 12:00:00</t>"#),
        "{out}"
    );
}

#[test]
fn a_new_row_below_text_dates_is_text_too() {
    let xml = SHEET.replace(
        r#"<c r="A3" s="1"><v>3</v></c>"#,
        r#"<c r="A3" s="1" t="s"><v>3</v></c>"#,
    );
    let new = CellPatch {
        style_from: Some((2, 0)),
        was_temporal: true,
        must_be_empty: true,
        ..cell(3, 0, CellValue::Date("2024-03-15".into()))
    };
    let out = run(&xml, &patch(vec![new.clone()])).unwrap();
    assert!(
        out.contains(r#"<c r="A4" s="1" t="inlineStr"><is><t xml:space="preserve">2024-03-15"#),
        "{out}"
    );
    let out = run(SHEET, &patch(vec![new])).unwrap();
    assert!(out.contains(r#"<c r="A4" s="1"><v>45366</v></c>"#), "{out}");
}

const NS: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#;

fn one_row(cells: &str) -> String {
    format!(
        r#"{NS}<dimension ref="A1:E1"/><sheetData><row r="1" spans="1:5">{cells}</row></sheetData></worksheet>"#
    )
}

#[test]
fn replacing_cells_with_children_leaves_the_neighbours_byte_for_byte() {
    let xml = one_row(concat!(
        r#"<c r="A1" s="9" t="s"><v>0</v></c>"#,
        r#"<c r="B1" t="s"><v>4</v></c>"#,
        r#"<c r="C1" t="inlineStr"><is><t>hi</t></is></c>"#,
        r#"<c r="D1" s="3"/>"#,
        r#"<c r="E1" s="4"><v>9</v></c>"#
    ));
    let out = run(
        &xml,
        &patch(vec![
            cell(0, 1, CellValue::Int(5)),
            cell(0, 2, CellValue::Int(6)),
            cell(0, 3, CellValue::Int(7)),
        ]),
    )
    .unwrap();
    let want = format!(
        r#"{NS}<dimension ref="A1:E1"/><sheetData><row r="1">{}</row></sheetData></worksheet>"#,
        concat!(
            r#"<c r="A1" s="9" t="s"><v>0</v></c>"#,
            r#"<c r="B1"><v>5</v></c>"#,
            r#"<c r="C1"><v>6</v></c>"#,
            r#"<c r="D1" s="3"><v>7</v></c>"#,
            r#"<c r="E1" s="4"><v>9</v></c>"#
        )
    );
    assert_eq!(out, want);
}

#[test]
fn a_new_row_over_an_inline_string_is_refused_too() {
    let xml = SHEET.replace(
        r#"<c r="A3" s="1"><v>3</v></c>"#,
        r#"<c r="A3" t="inlineStr"><is><t>x</t></is></c>"#,
    );
    let p = patch(vec![CellPatch {
        must_be_empty: true,
        ..cell(2, 0, CellValue::Int(1))
    }]);
    let e = run(&xml, &p).unwrap_err();
    assert_eq!(
        e.downcast_ref::<Refusal>(),
        Some(&Refusal::Occupied("A3".into()))
    );
}

#[test]
fn a_header_only_sheet_still_refuses_a_new_row_over_a_filled_cell() {
    // No data row, so plan() has no style to copy: style_from is None.
    let xml = concat!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>h</t></is></c></row>"#,
        r#"<row r="3"><c r="A3"><v>7</v></c></row>"#,
        r#"</sheetData></worksheet>"#
    );
    let p = patch(vec![CellPatch {
        must_be_empty: true,
        ..cell(2, 0, CellValue::Int(1))
    }]);
    let e = run(xml, &p).unwrap_err();
    assert_eq!(
        e.downcast_ref::<Refusal>(),
        Some(&Refusal::Occupied("A3".into()))
    );
}

#[test]
fn cells_in_several_rows_out_of_order_land_where_they_belong() {
    let p = patch(vec![
        cell(5, 1, CellValue::Int(3)),
        cell(3, 1, CellValue::Int(2)),
        cell(1, 2, CellValue::Int(30)),
        cell(3, 0, CellValue::Int(1)),
        cell(1, 0, CellValue::Int(10)),
    ]);
    let out = run(SHEET, &p).unwrap();
    let want = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        r#"<dimension ref="A1:C6"/><sheetData>"#,
        r#"<row r="1" spans="1:2"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>"#,
        r#"<row r="2"><c r="A2" s="1"><v>10</v></c><c r="B2" s="2"><f>A2*2</f><v>2</v></c><c r="C2"><v>30</v></c></row>"#,
        r#"<row r="3" spans="1:2"><c r="A3" s="1"><v>3</v></c><c r="B3" s="2"><f>A3*2</f><v>6</v></c></row>"#,
        r#"<row r="4"><c r="A4"><v>1</v></c><c r="B4"><v>2</v></c></row>"#,
        r#"<row r="6"><c r="B6"><v>3</v></c></row>"#,
        r#"</sheetData></worksheet>"#
    );
    assert_eq!(out, want);
}

#[test]
fn text_xml_cannot_hold_is_written_the_way_excel_does() {
    let t = |s: &str| run(SHEET, &patch(vec![cell(1, 0, CellValue::String(s.into()))])).unwrap();
    assert!(t("a\u{1}b").contains(">a_x0001_b</t>"));
    assert!(t("x\r\ny").contains(">x_x000D_\ny</t>"));
    assert!(t("_x0041_").contains(">_x005F_x0041_</t>"));
    assert!(t("a_b_x").contains(">a_b_x</t>"));
    assert!(t("t\tb\u{FFFF}").contains(">t\tb_xFFFF_</t>"));
    let out = t("\u{0}\u{8}\u{B}\u{C}\u{E}\u{1F}\u{FFFE}&");
    assert!(out.contains(">_x0000__x0008__x000B__x000C__x000E__x001F__xFFFE_&amp;</t>"));
    let mut r = quick_xml::Reader::from_str(&out);
    while r.read_event().unwrap() != quick_xml::events::Event::Eof {}
}

#[test]
fn a_renamed_header_is_escaped_too() {
    let out = run(
        SHEET,
        &patch(vec![cell(0, 0, CellValue::String("a\u{2}".into()))]),
    )
    .unwrap();
    assert!(out.contains(">a_x0002_</t>"), "{out}");
}

#[test]
fn a_crafted_cell_name_is_no_cell_name() {
    assert_eq!(parse_cell_name("AAAAAAAAAAAA1"), None);
    assert_eq!(parse_cell_name("A99999999999"), None);
    assert_eq!(parse_cell_name("XFD1"), Some((0, 16_383)));
}

#[test]
fn the_dimension_grows_at_both_corners_and_is_left_alone_inside() {
    let xml = SHEET.replace(r#"ref="A1:B3""#, r#"ref="B2:C3""#);
    let out = run(&xml, &patch(vec![cell(0, 0, CellValue::Int(1))])).unwrap();
    assert!(out.contains(r#"<dimension ref="A1:C3"/>"#), "{out}");
    let out = run(SHEET, &patch(vec![cell(1, 1, CellValue::Int(1))])).unwrap();
    assert!(out.contains(r#"<dimension ref="A1:B3"/>"#), "{out}");
    let xml = SHEET.replace(r#"ref="A1:B3""#, r#"ref="A1""#);
    let out = run(&xml, &patch(vec![cell(0, 0, CellValue::Int(1))])).unwrap();
    assert!(out.contains(r#"<dimension ref="A1"/>"#), "{out}");
}

#[test]
fn a_negative_time_or_duration_has_no_serial() {
    assert_eq!(serial(&CellValue::Time(-1), false), None);
    assert_eq!(
        serial(&CellValue::Duration(-86_400_000_000_000), false),
        None
    );
}

#[test]
fn rows_to_write_into_a_sheet_without_sheet_data_are_an_error() {
    let xml = format!(r#"{NS}<dimension ref="A1"/></worksheet>"#);
    assert!(run(&xml, &patch(vec![cell(0, 0, CellValue::Int(1))])).is_err());
    assert!(run(&xml, &patch(vec![])).is_ok());
}

#[test]
fn recalculation_is_asked_for_with_or_without_a_calc_element() {
    let with = br#"<workbook><sheets/><calcPr calcId="191029"/></workbook>"#;
    let out = String::from_utf8(full_calc_on_load(with).unwrap()).unwrap();
    assert!(
        out.contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#),
        "{out}"
    );

    let without = br#"<workbook><sheets/><definedNames/><extLst/></workbook>"#;
    let out = String::from_utf8(full_calc_on_load(without).unwrap()).unwrap();
    assert!(
        out.contains(r#"<definedNames/><calcPr fullCalcOnLoad="1"/><extLst/>"#),
        "{out}"
    );

    let bare = br#"<workbook><sheets/></workbook>"#;
    let out = String::from_utf8(full_calc_on_load(bare).unwrap()).unwrap();
    assert!(
        out.contains(r#"<sheets/><calcPr fullCalcOnLoad="1"/></workbook>"#),
        "{out}"
    );
}

#[test]
fn the_calc_chain_leaves_the_rels_and_the_content_types() {
    let rels = concat!(
        r#"<Relationships><Relationship Id="rId1" Type="http://x/worksheet" Target="worksheets/sheet1.xml"/>"#,
        r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/></Relationships>"#
    );
    let out = without_calc_chain(rels.as_bytes(), "Relationship", "Type", |v| {
        v.ends_with("/calcChain")
    })
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("rId1") && !out.contains("rId9"), "{out}");

    let types = r#"<Types><Override PartName="/xl/calcChain.xml" ContentType="x"/><Override PartName="/xl/workbook.xml" ContentType="y"/></Types>"#;
    let out = without_calc_chain(types.as_bytes(), "Override", "PartName", |v| {
        v == "/xl/calcChain.xml"
    })
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(
        !out.contains("calcChain") && out.contains("workbook.xml"),
        "{out}"
    );
}

#[test]
fn attribute_values_come_back_unescaped() {
    let mut r = Reader::from_str(r#"<sheet name="R&amp;D &lt;&quot;x&quot;&gt;"/>"#);
    let Event::Empty(e) = r.read_event().unwrap() else {
        panic!("not an empty element");
    };
    assert_eq!(attr(&e, "name").as_deref(), Some(r#"R&D <"x">"#));
}

#[test]
fn relationship_targets_resolve_against_their_folder() {
    assert_eq!(
        resolve_target("xl", "worksheets/s.xml"),
        "xl/worksheets/s.xml"
    );
    assert_eq!(
        resolve_target("xl", "../xl/worksheets/s.xml"),
        "xl/worksheets/s.xml"
    );
    assert_eq!(
        resolve_target("xl", "/xl/worksheets/s.xml"),
        "xl/worksheets/s.xml"
    );
    assert_eq!(resolve_target("xl", "./a/../b.xml"), "xl/b.xml");
}
