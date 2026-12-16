use super::*;
use crate::mcp::tools::ToolContext;

fn ctx() -> ToolContext {
    ToolContext::for_mcp(Some(1000), 65536, false, true, Vec::new(), false, 0)
}

fn params(dir: &std::path::Path, pivot: Option<PivotSpec>) -> Params {
    let csv = dir.join("sales.csv");
    std::fs::write(
        &csv,
        "region,month,sales\nNorth,Jan,10\nSouth,Jan,7\nNorth,Feb,12\n",
    )
    .unwrap();
    Params {
        out_path: dir.join("book.xlsx").display().to_string(),
        sheets: vec![SheetSpec {
            path: csv,
            open_tab: None,
            table: None,
            name: None,
        }],
        pivot,
    }
}

#[test]
fn a_pivot_adds_its_sheet_after_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let p = params(
        dir.path(),
        Some(PivotSpec {
            on: "month".into(),
            value: "sales".into(),
            agg: Some("max".into()),
            group: vec![],
        }),
    );
    let out = run(&ctx(), &p).unwrap();
    assert_eq!(out["sheets"], json!(["sales", "Pivot"]));
    use std::io::Read;
    let bytes = std::fs::read(dir.path().join("book.xlsx")).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("xl/pivotTables/pivotTable1.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("subtotal=\"max\""), "{xml}");
}

#[test]
fn an_unknown_aggregate_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let p = params(
        dir.path(),
        Some(PivotSpec {
            on: "month".into(),
            value: "sales".into(),
            agg: Some("median".into()),
            group: vec![],
        }),
    );
    let e = run(&ctx(), &p).unwrap_err();
    assert!(format!("{e:#}").contains("pivot.agg"), "{e:#}");
}

#[test]
fn without_a_pivot_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let out = run(&ctx(), &params(dir.path(), None)).unwrap();
    assert_eq!(out["sheets"], json!(["sales"]));
}
