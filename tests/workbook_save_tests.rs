//! Saving into a real workbook: what must stay byte for byte, what must change.

use octa::data::CellValue;
use octa::data::sheet_origin::{commit, plan};
use octa::formats::FormatReader;
use octa::formats::excel_reader::ExcelReader;
use octa::formats::xlsx_patch::{self, Refusal};
use rust_xlsxwriter::{Chart, ChartType, Format, Workbook};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

/// Sheet `Data` (styled header, numbers, a formula column), sheet `Other`
/// holding a chart, and an injected calcChain like Excel writes.
fn workbook(path: &Path, vba: Option<&Path>) {
    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    let money = Format::new().set_num_format("0.00");
    let ws = wb.add_worksheet();
    ws.set_name("Data").unwrap();
    for (c, h) in ["item", "price", "double"].iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &bold).unwrap();
    }
    for r in 1..=3u32 {
        ws.write_string(r, 0, format!("i{r}")).unwrap();
        ws.write_number_with_format(r, 1, f64::from(r) * 1.5, &money)
            .unwrap();
        ws.write_formula(r, 2, format!("=B{}*2", r + 1).as_str())
            .unwrap();
    }
    let other = wb.add_worksheet();
    other.set_name("Other").unwrap();
    other.write_number(0, 0, 1.0).unwrap();
    other.write_number(1, 0, 2.0).unwrap();
    let mut chart = Chart::new(ChartType::Column);
    chart.add_series().set_values("Other!$A$1:$A$2");
    other.insert_chart(3, 3, &chart).unwrap();
    if let Some(vba) = vba {
        wb.add_vba_project(vba).unwrap();
    }
    wb.save(path).unwrap();
    inject_calc_chain(path);
}

/// Excel writes `xl/calcChain.xml`; rust_xlsxwriter does not.
fn inject_calc_chain(path: &Path) {
    let entries = entries(path);
    let mut out = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts: zip::write::FileOptions<'_, '_, ()> = zip::write::FileOptions::default();
    for (name, mut bytes) in entries {
        if name == "xl/_rels/workbook.xml.rels" {
            let s = String::from_utf8(bytes).unwrap().replace(
                "</Relationships>",
                r#"<Relationship Id="rId99" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/></Relationships>"#,
            );
            bytes = s.into_bytes();
        }
        if name == "[Content_Types].xml" {
            let s = String::from_utf8(bytes).unwrap().replace(
                "</Types>",
                r#"<Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/></Types>"#,
            );
            bytes = s.into_bytes();
        }
        out.start_file(name, opts).unwrap();
        out.write_all(&bytes).unwrap();
    }
    out.start_file("xl/calcChain.xml", opts).unwrap();
    out.write_all(br#"<calcChain xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><c r="C2" i="1"/></calcChain>"#).unwrap();
    out.finish().unwrap();
}

fn entries(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut f = zip.by_index(i).unwrap();
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes).unwrap();
            (f.name().unwrap().to_string(), bytes)
        })
        .collect()
}

fn sheet_xml(path: &Path, part: &str) -> String {
    String::from_utf8(entries(path)[part].clone()).unwrap()
}

/// Read `Data`, take the baseline like the GUI does, edit B2, add a row.
fn edit_and_save(path: &Path) {
    let mut t = ExcelReader.read_table(path, "Data").unwrap();
    t.snapshot_sheet_origin();
    t.set(0, 1, CellValue::Float(9.25));
    t.insert_row(3);
    t.set(3, 0, CellValue::String("i4".into()));
    t.set(3, 1, CellValue::Float(6.0));
    let p = plan(&t).unwrap().unwrap();
    xlsx_patch::check(path, &p).unwrap();
    xlsx_patch::apply(path, &p).unwrap();
    t.apply_edits();
    commit(&mut t, &p);
    assert!(plan(&t).unwrap().unwrap().cells.is_empty());
}

#[test]
fn a_save_into_the_workbook_keeps_everything_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    workbook(&path, None);
    let before = entries(&path);
    let data_before = sheet_xml(&path, "xl/worksheets/sheet1.xml");

    edit_and_save(&path);

    let after = entries(&path);
    for (name, bytes) in &before {
        if matches!(
            name.as_str(),
            "xl/worksheets/sheet1.xml"
                | "xl/workbook.xml"
                | "xl/_rels/workbook.xml.rels"
                | "[Content_Types].xml"
                | "xl/calcChain.xml"
        ) {
            continue;
        }
        assert_eq!(after.get(name), Some(bytes), "{name} changed");
    }
    assert!(!after.contains_key("xl/calcChain.xml"));
    assert!(!sheet_xml(&path, "xl/_rels/workbook.xml.rels").contains("calcChain"));
    assert!(!sheet_xml(&path, "[Content_Types].xml").contains("calcChain"));
    assert!(sheet_xml(&path, "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));

    // B2 changed and kept its number format; the new row 5 took row 4's styles.
    let data = sheet_xml(&path, "xl/worksheets/sheet1.xml");
    let style_of = |xml: &str, cell: &str| {
        let at = xml.find(&format!(r#"<c r="{cell}""#)).unwrap();
        let tag = &xml[at..at + xml[at..].find('>').unwrap()];
        tag.split(r#"s=""#)
            .nth(1)
            .map(|s| s[..s.find('"').unwrap()].to_string())
    };
    assert_eq!(style_of(&data, "B2"), style_of(&data_before, "B2"));
    assert_eq!(style_of(&data, "B5"), style_of(&data_before, "B4"));
    assert!(
        data.contains("<f>B3*2</f>"),
        "formulas of untouched cells stay"
    );

    let t = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(t.rows[0][1], CellValue::Float(9.25));
    assert_eq!(t.rows[3][0], CellValue::String("i4".into()));
    assert_eq!(
        ExcelReader.table_names(&path).unwrap().unwrap(),
        ["Data", "Other"]
    );
}

#[test]
fn an_xlsm_keeps_its_macros() {
    let dir = tempfile::tempdir().unwrap();
    let vba = dir.path().join("vbaProject.bin");
    {
        let mut cf = cfb::create(&vba).unwrap();
        cf.create_stream("/VBA")
            .unwrap()
            .write_all(b"Attribute VB_Name")
            .unwrap();
        cf.flush().unwrap();
    }
    let path = dir.path().join("book.xlsm");
    workbook(&path, Some(&vba));
    let macros = entries(&path)["xl/vbaProject.bin"].clone();
    edit_and_save(&path);
    assert_eq!(entries(&path)["xl/vbaProject.bin"], macros);
}

#[test]
fn a_password_protected_or_missing_sheet_is_refused_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    workbook(&path, None);
    let mut t = ExcelReader.read_table(&path, "Data").unwrap();
    t.snapshot_sheet_origin();
    t.set(0, 1, CellValue::Int(1));
    let mut p = plan(&t).unwrap().unwrap();
    p.sheet = "Gone".into();
    assert_eq!(
        xlsx_patch::check(&path, &p),
        Err(Refusal::NoSheet("Gone".into()))
    );
    let bytes = std::fs::read(&path).unwrap();
    assert!(xlsx_patch::apply(&path, &p).is_err());
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "a refused apply leaves the file as it was"
    );
    std::fs::write(&path, b"\xD0\xCF\x11\xE0 not a zip").unwrap();
    assert!(xlsx_patch::check(&path, &p).is_err());
}

/// The workbook with `f` applied to every entry's name and bytes.
fn rewrite(path: &Path, comment: Option<&str>, f: impl Fn(&str, Vec<u8>) -> (String, Vec<u8>)) {
    let entries = entries(path);
    let mut out = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    if let Some(c) = comment {
        out.set_comment(c).unwrap();
    }
    let opts: zip::write::FileOptions<'_, '_, ()> = zip::write::FileOptions::default();
    for (name, bytes) in entries {
        let (name, bytes) = f(&name, bytes);
        out.start_file(name, opts).unwrap();
        out.write_all(&bytes).unwrap();
    }
    out.finish().unwrap();
}

fn replace_in(bytes: Vec<u8>, from: &str, to: &str) -> Vec<u8> {
    String::from_utf8(bytes)
        .unwrap()
        .replace(from, to)
        .into_bytes()
}

fn save_one_edit(path: &Path, sheet: &str) -> anyhow::Result<()> {
    let mut t = ExcelReader.read_table(path, sheet).unwrap();
    t.snapshot_sheet_origin();
    t.set(0, 1, CellValue::Float(9.25));
    let p = plan(&t).unwrap().unwrap();
    xlsx_patch::check(path, &p)?;
    xlsx_patch::apply(path, &p)
}

#[test]
fn a_sheet_name_with_markup_characters_is_found() {
    for name in ["R&D", "A \"q\" <b>"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name(name).unwrap();
        ws.write_string(0, 0, "a").unwrap();
        ws.write_string(0, 1, "b").unwrap();
        ws.write_string(1, 0, "x").unwrap();
        ws.write_number(1, 1, 1.0).unwrap();
        wb.save(&path).unwrap();
        save_one_edit(&path, name).unwrap();
        let t = ExcelReader.read_table(&path, name).unwrap();
        assert_eq!(t.rows[0][1], CellValue::Float(9.25), "{name}");
    }
}

#[test]
fn a_refusal_in_the_middle_of_the_rewrite_leaves_the_file_and_the_folder_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    workbook(&path, None);
    rewrite(&path, None, |n, b| {
        let b = if n == "xl/worksheets/sheet1.xml" {
            replace_in(
                b,
                "<f>B2*2</f>",
                r#"<f t="shared" ref="C2:C4" si="0">B2*2</f>"#,
            )
        } else {
            b
        };
        (n.to_string(), b)
    });
    let before = std::fs::read(&path).unwrap();
    let mut t = ExcelReader.read_table(&path, "Data").unwrap();
    t.snapshot_sheet_origin();
    t.set(0, 2, CellValue::Int(5));
    let p = plan(&t).unwrap().unwrap();
    let e = xlsx_patch::apply(&path, &p).unwrap_err();
    assert!(
        matches!(e.downcast_ref::<Refusal>(), Some(Refusal::SharedFormula(_))),
        "{e:#}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, [std::ffi::OsString::from("book.xlsx")], "{left:?}");
}

#[test]
fn a_calc_chain_under_another_name_goes_with_its_relationship() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    workbook(&path, None);
    rewrite(&path, None, |n, b| match n {
        "xl/calcChain.xml" => ("xl/chain/calc1.xml".into(), b),
        "xl/_rels/workbook.xml.rels" => (
            n.into(),
            replace_in(
                b,
                r#"Target="calcChain.xml""#,
                r#"Target="chain/calc1.xml""#,
            ),
        ),
        "[Content_Types].xml" => (
            n.into(),
            replace_in(b, "/xl/calcChain.xml", "/xl/chain/calc1.xml"),
        ),
        _ => (n.into(), b),
    });
    save_one_edit(&path, "Data").unwrap();
    let after = entries(&path);
    assert!(!after.contains_key("xl/chain/calc1.xml"));
    assert!(!sheet_xml(&path, "xl/_rels/workbook.xml.rels").contains("calc"));
    assert!(!sheet_xml(&path, "[Content_Types].xml").contains("calc"));
}

#[test]
fn sheet_targets_may_be_absolute_or_climb_out_of_xl() {
    for target in ["/xl/worksheets/sheet1.xml", "../xl/worksheets/sheet1.xml"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.xlsx");
        workbook(&path, None);
        let mut t = ExcelReader.read_table(&path, "Data").unwrap();
        t.snapshot_sheet_origin();
        t.set(0, 1, CellValue::Float(9.25));
        let p = plan(&t).unwrap().unwrap();
        rewrite(&path, None, |n, b| {
            let b = if n == "xl/_rels/workbook.xml.rels" {
                replace_in(
                    b,
                    r#"Target="worksheets/sheet1.xml""#,
                    &format!(r#"Target="{target}""#),
                )
            } else {
                b
            };
            (n.to_string(), b)
        });
        assert!(sheet_xml(&path, "xl/_rels/workbook.xml.rels").contains(target));
        xlsx_patch::check(&path, &p).unwrap();
        xlsx_patch::apply(&path, &p).unwrap();
        assert!(
            sheet_xml(&path, "xl/worksheets/sheet1.xml").contains("9.25"),
            "{target}"
        );
    }
}

#[test]
fn the_archive_comment_is_carried_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    workbook(&path, None);
    rewrite(&path, Some("made by hand"), |n, b| (n.to_string(), b));
    save_one_edit(&path, "Data").unwrap();
    let zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(zip.comment(), b"made by hand");
}

/// A sheet with hidden rows, a hidden column and a merge down `region`: the
/// merge's repeated value is part of what was read, so saving one edit writes
/// that cell alone, and Excel's hidden rows, columns and merges stay put.
#[test]
fn saving_into_a_workbook_keeps_hidden_rows_and_merges() {
    use octa::formats::excel_layout::sheet_layout;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hidden.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Data").unwrap();
    for (c, h) in ["id", "region", "amount"].iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    for r in 1..=4u32 {
        ws.write_number(r, 0, f64::from(r)).unwrap();
        ws.write_number(r, 2, f64::from(r) * 10.0).unwrap();
    }
    ws.merge_range(1, 1, 3, 1, "North", &Format::new()).unwrap();
    ws.write_string(4, 1, "South").unwrap();
    ws.set_row_hidden(2).unwrap();
    ws.set_column_hidden(1).unwrap();
    wb.save(&path).unwrap();
    let before = sheet_layout(&path, "Data").unwrap();

    let mut t = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(t.rows[2][1], CellValue::String("North".into()));
    t.snapshot_sheet_origin();
    t.set(3, 2, CellValue::Float(99.0));
    let p = plan(&t).unwrap().unwrap();
    assert_eq!(p.cells.len(), 1, "only the edited cell is written");
    xlsx_patch::check(&path, &p).unwrap();
    xlsx_patch::apply(&path, &p).unwrap();

    assert_eq!(sheet_layout(&path, "Data").unwrap(), before);
    let again = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(again.rows[3][2], CellValue::Int(99));
    assert_eq!(again.row_count(), 4);
}

/// Sheet `Data` with the Excel table `Sales` (item, price, a calculated
/// total), and formulas on it from the same sheet, another one and a name.
fn table_workbook(path: &Path) {
    use rust_xlsxwriter::{Table, TableColumn};
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet().set_name("Data").unwrap();
    for r in 1..=3u32 {
        ws.write_string(r, 0, format!("i{r}")).unwrap();
        ws.write_number(r, 1, f64::from(r) * 1.5).unwrap();
    }
    let columns = [
        TableColumn::new().set_header("item"),
        TableColumn::new().set_header("price"),
        TableColumn::new()
            .set_header("total")
            .set_formula("=Sales[@[price]]*2"),
    ];
    let table = Table::new().set_name("Sales").set_columns(&columns);
    ws.add_table(0, 0, 3, 2, &table).unwrap();
    let other = wb.add_worksheet().set_name("Other").unwrap();
    other.write_formula(0, 0, "=SUM(Sales[price])").unwrap();
    other
        .write_formula(1, 0, r#"=COUNTIF(Sales[item],"Sales[price]")"#)
        .unwrap();
    wb.add_worksheet()
        .set_name("Plain")
        .unwrap()
        .write_formula(0, 0, "=Data!B2")
        .unwrap();
    wb.define_name("Prices", "=Sales[price]").unwrap();
    wb.save(path).unwrap();
}

/// Read `Data`, change it, save it into the workbook.
fn change_and_save(path: &Path, change: impl Fn(&mut octa::data::DataTable)) -> anyhow::Result<()> {
    let mut t = ExcelReader.read_table(path, "Data").unwrap();
    t.snapshot_sheet_origin();
    change(&mut t);
    let p = plan(&t).unwrap().unwrap();
    xlsx_patch::check(path, &p)?;
    xlsx_patch::apply(path, &p)
}

/// Excel keeps a table's column names a second time in the table's own part
/// and repairs a file where the two differ. A new name goes there too, and
/// into every formula that uses the old one, as when renaming it in Excel.
#[test]
fn renaming_a_column_of_an_excel_table_renames_it_everywhere() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    table_workbook(&path);
    let before = entries(&path);
    assert!(sheet_xml(&path, "xl/tables/table1.xml").contains(r#"name="price""#));

    change_and_save(&path, |t| t.rename_column(1, "net [EUR] & tax".into())).unwrap();

    let table = sheet_xml(&path, "xl/tables/table1.xml");
    assert!(
        table.contains(r#"name="net [EUR] &amp; tax""#) && !table.contains("price"),
        "{table}"
    );
    let formulas = |part: &str| sheet_xml(&path, part).replace("&apos;", "'");
    let used = "[net '[EUR'] &amp; tax]]";
    let data = formulas("xl/worksheets/sheet1.xml");
    assert!(
        data.contains(&format!("Sales[[#This Row],{used}*2")) && !data.contains("price"),
        "{data}"
    );
    let other = formulas("xl/worksheets/sheet2.xml");
    assert!(other.contains(&format!("SUM(Sales[{used})")), "{other}");
    assert!(
        other.contains(r#"Sales[price]"#),
        "quoted text stays: {other}"
    );
    let book = formulas("xl/workbook.xml");
    assert!(book.contains(&format!("Sales[{used}<")), "{book}");
    assert_eq!(
        before["xl/worksheets/sheet3.xml"],
        entries(&path)["xl/worksheets/sheet3.xml"]
    );
    let back = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(back.columns[1].name, "net [EUR] & tax");
}

#[test]
fn a_table_whose_names_stay_is_copied_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    table_workbook(&path);
    let before = entries(&path);
    change_and_save(&path, |t| t.set(0, 1, CellValue::Float(9.25))).unwrap();
    let after = entries(&path);
    for part in ["xl/tables/table1.xml", "xl/worksheets/sheet2.xml"] {
        assert_eq!(before[part], after[part], "{part}");
    }
}

/// Excel takes no empty and no repeated name in a table, capitals aside, so
/// the save asks instead of writing a file Excel would repair.
#[test]
fn a_name_an_excel_table_cannot_have_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    table_workbook(&path);
    let before = entries(&path);
    for name in ["ITEM", " ", ""] {
        let err = change_and_save(&path, |t| t.rename_column(1, name.into())).unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<Refusal>(),
                Some(Refusal::TableName(cell)) if cell == "B1"
            ),
            "{name:?}: {err:#}"
        );
        assert_eq!(before, entries(&path), "{name:?}");
    }
    // Two names trading places are two names.
    change_and_save(&path, |t| {
        t.rename_column(0, "price".into());
        t.rename_column(1, "item".into());
    })
    .unwrap();
    let other = sheet_xml(&path, "xl/worksheets/sheet2.xml");
    assert!(other.contains("SUM(Sales[item])"), "{other}");
}
