use super::*;
use crate::data::{CellValue, ColumnInfo};
use crate::formats::FormatReader;
use crate::formats::excel_reader::{ExcelReader, write_workbook_with_pivot};
use crate::formats::write_options::XlsxOptions;

fn col(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    }
}

/// Region x month sales: the shape a pivot is for.
fn sales() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![
        col("region", "Utf8"),
        col("month", "Utf8"),
        col("product", "Utf8"),
        col("sales", "Int64"),
    ];
    for (r, m, p, s) in [
        ("North", "Jan", "Tea", 10),
        ("North", "Feb", "Tea", 12),
        ("South", "Jan", "Cake", 7),
        ("South", "Feb", "Tea", 9),
    ] {
        t.rows.push(vec![
            CellValue::String(r.into()),
            CellValue::String(m.into()),
            CellValue::String(p.into()),
            CellValue::Int(s),
        ]);
    }
    t
}

fn pivot(agg: PivotAgg, group: &[&str]) -> ExcelPivot {
    ExcelPivot {
        on: "month".into(),
        value: "sales".into(),
        agg,
        group: group.iter().map(|g| g.to_string()).collect(),
    }
}

/// Write `table` as sheet `name` with the pivot, return the file's bytes.
fn write(table: &DataTable, name: &str, p: &ExcelPivot) -> (tempfile::TempDir, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.xlsx");
    write_workbook_with_pivot(
        &path,
        &[(name.to_string(), table, None)],
        &XlsxOptions::default(),
        p,
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    (dir, bytes)
}

fn entry(bytes: &[u8], name: &str) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut file = zip.by_name(name).unwrap_or_else(|_| panic!("no {name}"));
    let mut out = String::new();
    file.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn no_grouping_columns_means_every_other_column_is_a_row_field() {
    let names: Vec<String> = sales().columns.iter().map(|c| c.name.clone()).collect();
    assert_eq!(
        pivot(PivotAgg::Sum, &[]).row_fields(&names),
        ["region", "product"]
    );
    assert_eq!(
        pivot(PivotAgg::Sum, &["region"]).row_fields(&names),
        ["region"]
    );
}

#[test]
fn every_aggregate_has_an_excel_function() {
    let expected = [
        (PivotAgg::Sum, "sum"),
        (PivotAgg::Count, "count"),
        (PivotAgg::Avg, "average"),
        (PivotAgg::Min, "min"),
        (PivotAgg::Max, "max"),
    ];
    for (agg, excel) in expected {
        let (_dir, bytes) = write(&sales(), "Data", &pivot(agg, &["region"]));
        let xml = entry(&bytes, "xl/pivotTables/pivotTable1.xml");
        // Excel writes no subtotal attribute for its default, Sum.
        if agg == PivotAgg::Sum {
            assert!(!xml.contains("subtotal="), "{xml}");
        } else {
            assert!(
                xml.contains(&format!("subtotal=\"{excel}\"")),
                "{agg:?}: {xml}"
            );
        }
    }
}

#[test]
fn the_pivot_names_the_fields_the_dialog_chose() {
    let (_dir, bytes) = write(&sales(), "Data", &pivot(PivotAgg::Sum, &["region"]));
    let cache = entry(&bytes, "xl/pivotCache/pivotCacheDefinition1.xml");
    for name in ["region", "month", "product", "sales"] {
        assert!(cache.contains(&format!("name=\"{name}\"")), "{cache}");
    }
    assert!(cache.contains("sheet=\"Data\""), "{cache}");
    assert!(cache.contains("ref=\"A1:D5\""), "{cache}");
    let table = entry(&bytes, "xl/pivotTables/pivotTable1.xml");
    // region (index 0) is the row field, month (index 1) the column field,
    // sales (index 3) the value.
    assert!(
        table.contains("<rowFields count=\"1\"><field x=\"0\"/>"),
        "{table}"
    );
    assert!(
        table.contains("<colFields count=\"1\"><field x=\"1\"/>"),
        "{table}"
    );
    assert!(table.contains("fld=\"3\""), "{table}");
}

#[test]
fn the_data_sheet_comes_first_so_a_plain_read_gets_the_rows() {
    let t = sales();
    let (dir, bytes) = write(&t, "Data", &pivot(PivotAgg::Sum, &[]));
    let workbook = entry(&bytes, "xl/workbook.xml");
    let data = workbook.find("name=\"Data\"").unwrap();
    let pivot_sheet = workbook.find("name=\"Pivot\"").unwrap();
    assert!(data < pivot_sheet, "{workbook}");

    let back = ExcelReader.read_file(&dir.path().join("out.xlsx")).unwrap();
    assert_eq!(back.row_count(), t.row_count());
    assert_eq!(back.columns.len(), t.columns.len());
}

#[test]
fn a_data_sheet_called_pivot_does_not_collide_with_the_pivot_sheet() {
    let (_dir, bytes) = write(&sales(), "Pivot", &pivot(PivotAgg::Sum, &[]));
    let workbook = entry(&bytes, "xl/workbook.xml");
    assert!(workbook.contains("name=\"Pivot\""), "{workbook}");
    assert!(workbook.contains("name=\"Pivot_2\""), "{workbook}");
}

#[test]
fn what_excel_would_refuse_is_refused_in_words_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.xlsx");
    let refused = |t: &DataTable, p: &ExcelPivot| {
        let e = write_workbook_with_pivot(
            &path,
            &[("Data".to_string(), t, None)],
            &XlsxOptions::default(),
            p,
        )
        .unwrap_err();
        assert!(!path.exists(), "a refusal must not leave a file");
        format!("{e:#}")
    };

    let mut missing = pivot(PivotAgg::Sum, &[]);
    missing.value = "price".into();
    assert!(refused(&sales(), &missing).contains("price"));

    let mut same = pivot(PivotAgg::Sum, &[]);
    same.value = "month".into();
    assert!(refused(&sales(), &same).contains("differ"));

    let mut cased = sales();
    cased.columns[2].name = "REGION".into();
    let msg = refused(&cased, &pivot(PivotAgg::Sum, &[]));
    assert!(
        msg.contains("'region'") && msg.contains("'REGION'"),
        "{msg}"
    );

    let mut empty = sales();
    empty.rows.clear();
    assert!(refused(&empty, &pivot(PivotAgg::Sum, &[])).contains("no rows"));
}

/// The dialog greys its button with the reason in the user's language; the
/// CLI and MCP get the same sentence in English.
#[test]
fn a_grouping_column_reused_as_the_value_is_refused_in_both_languages() {
    let p = pivot(PivotAgg::Sum, &["sales"]);
    let english = crate::i18n::t_english("dialog.pv_excel_group_reused");
    assert_eq!(
        p.problem(&sales(), crate::i18n::t_english),
        Some(english.clone())
    );
    assert_eq!(format!("{:#}", p.check(&sales()).unwrap_err()), english);
    assert_eq!(
        pivot(PivotAgg::Sum, &["region"]).problem(&sales(), crate::i18n::t),
        None
    );
}
