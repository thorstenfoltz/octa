use super::*;
use crate::data::{CellValue, ColumnInfo};
use crate::db::{DbEngine, DbWriteMode, DbWriteReport};

/// A server with a few tables, handing each over in pages of two rows.
struct Fake {
    tables: Vec<(&'static str, Vec<i64>)>,
}

impl Fake {
    fn rows_of(&self, sql: &str) -> &[i64] {
        self.tables
            .iter()
            .find(|(name, _)| sql.contains(&format!("\"{name}\"")))
            .map(|(_, rows)| rows.as_slice())
            .unwrap_or(&[])
    }
}

fn table(values: &[i64]) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "price".into(),
            data_type: "Float64".into(),
        },
    ];
    t.rows = values
        .iter()
        .map(|&v| vec![CellValue::Int(v), CellValue::Float(v as f64 + 0.5)])
        .collect();
    t
}

impl DbConnector for Fake {
    fn list_schemas(&mut self, _: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(vec!["public".into()])
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(self.tables.iter().map(|(n, _)| n.to_string()).collect())
    }
    fn query(&mut self, sql: &str) -> anyhow::Result<DataTable> {
        if sql.contains("\"broken\"") {
            bail!("permission denied for table broken");
        }
        Ok(table(
            &self
                .rows_of(sql)
                .iter()
                .take(1)
                .copied()
                .collect::<Vec<_>>(),
        ))
    }
    fn engine(&self) -> DbEngine {
        DbEngine::Postgres
    }
    fn fetch_batches(
        &mut self,
        sql: &str,
        _: usize,
        sink: &mut dyn FnMut(DataTable) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        if sql.contains("\"broken\"") {
            bail!("permission denied for table broken");
        }
        for page in self.rows_of(sql).to_vec().chunks(2) {
            sink(table(page))?;
        }
        Ok(())
    }
    fn execute(&mut self, _: &str) -> anyhow::Result<u64> {
        Ok(0)
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: DbWriteMode,
        _: &DataTable,
    ) -> anyhow::Result<DbWriteReport> {
        bail!("read only")
    }
}

fn request(dir: &Path, format: ExportFormat, tables: &[&str]) -> ExportRequest {
    ExportRequest {
        catalog: None,
        schema: "public".into(),
        tables: tables.iter().map(|t| t.to_string()).collect(),
        dir: dir.to_path_buf(),
        format,
        overwrite: false,
        options: WriteOptions::default(),
    }
}

fn fake() -> Fake {
    Fake {
        tables: vec![
            ("orders", vec![1, 2, 3, 4, 5]),
            ("empty", vec![]),
            ("broken", vec![1]),
        ],
    }
}

#[test]
fn every_page_reaches_the_file_and_one_failure_does_not_stop_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let req = request(
        tmp.path(),
        ExportFormat::Csv,
        &["orders", "broken", "empty"],
    );
    let out = export_tables(&mut fake(), &req, &|_| {}, &AtomicBool::new(false)).unwrap();

    assert!(matches!(&out[0], TableOutcome::Written { rows: 5, .. }));
    assert!(
        matches!(&out[1], TableOutcome::Failed { error, .. } if error.contains("permission denied"))
    );
    assert!(
        !tmp.path().join("broken.csv").exists(),
        "nothing half-written"
    );
    assert!(matches!(&out[2], TableOutcome::Written { rows: 0, .. }));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("orders.csv")).unwrap(),
        "id,price\n1,1.5\n2,2.5\n3,3.5\n4,4.5\n5,5.5\n"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("empty.csv")).unwrap(),
        "id,price\n",
        "an empty table still gets its header"
    );
}

#[test]
fn parquet_and_json_lines_hold_every_row() {
    let tmp = tempfile::tempdir().unwrap();
    for format in [ExportFormat::Parquet, ExportFormat::Jsonl] {
        let req = request(tmp.path(), format, &["orders"]);
        export_tables(&mut fake(), &req, &|_| {}, &AtomicBool::new(false)).unwrap();
        let path = tmp.path().join(format!("orders.{}", format.extension()));
        let back = crate::formats::read_table_auto(&path, None, u64::MAX).unwrap();
        assert_eq!(back.row_count(), 5, "{format:?}");
        assert_eq!(back.get(4, 1), Some(&CellValue::Float(5.5)), "{format:?}");
    }
}

#[test]
fn an_existing_file_is_skipped_unless_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("orders.csv"), "keep me").unwrap();
    let mut req = request(tmp.path(), ExportFormat::Csv, &["orders"]);
    let out = export_tables(&mut fake(), &req, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(matches!(&out[0], TableOutcome::Skipped { .. }));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("orders.csv")).unwrap(),
        "keep me"
    );

    req.overwrite = true;
    let out = export_tables(&mut fake(), &req, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(matches!(&out[0], TableOutcome::Written { rows: 5, .. }));
}

#[test]
fn cancel_stops_before_the_next_table() {
    let tmp = tempfile::tempdir().unwrap();
    let req = request(tmp.path(), ExportFormat::Csv, &["orders", "empty"]);
    let cancel = AtomicBool::new(false);
    // Cancel as soon as the first page of the first table is written.
    let out = export_tables(
        &mut fake(),
        &req,
        &|p| {
            if p.rows > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    )
    .unwrap();
    assert_eq!(out.len(), 1);
    assert!(matches!(&out[0], TableOutcome::Failed { error, .. } if error == "cancelled"));
    assert!(!tmp.path().join("orders.csv").exists());
}

#[test]
fn file_names_are_safe_and_never_collide() {
    let mut used = HashSet::new();
    assert_eq!(
        file_name("orders", ExportFormat::Csv, &mut used),
        "orders.csv"
    );
    assert_eq!(
        file_name("Orders", ExportFormat::Csv, &mut used),
        "Orders_2.csv"
    );
    assert_eq!(
        file_name("a/b:c", ExportFormat::Csv, &mut used),
        "a_b_c.csv"
    );
    assert_eq!(file_name("..", ExportFormat::Csv, &mut used), "table.csv");
    assert_eq!(ExportFormat::parse(".NDJSON"), Some(ExportFormat::Jsonl));
    assert_eq!(ExportFormat::parse("xlsx"), None);
}

fn export_orders(
    path: &Path,
    max_rows: usize,
    cancel: bool,
) -> (anyhow::Result<SelectExported>, usize) {
    let pages = std::cell::Cell::new(0);
    let job = SelectExport {
        select: "SELECT * FROM \"public\".\"orders\"",
        path,
        format: ExportFormat::Csv,
        options: &WriteOptions::default(),
        max_rows,
    };
    let done = export_select(
        &mut fake(),
        &job,
        &AtomicBool::new(cancel),
        &|_| pages.set(pages.get() + 1),
        &mut |_| Ok(Vec::new()),
    );
    (done, pages.get())
}

#[test]
fn a_select_stops_at_the_cap_and_says_it_was_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("o.csv");
    let (done, pages) = export_orders(&path, 3, false);
    assert_eq!(done.unwrap(), SelectExported { rows: 3, cut: true });
    assert_eq!(pages, 2, "the read stops at the page that passed the cap");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "id,price\n1,1.5\n2,2.5\n3,3.5\n"
    );
}

#[test]
fn a_result_of_exactly_the_cap_is_not_called_cut_but_one_more_row_is() {
    let tmp = tempfile::tempdir().unwrap();
    let (done, _) = export_orders(&tmp.path().join("a.csv"), 5, false);
    assert_eq!(
        done.unwrap(),
        SelectExported {
            rows: 5,
            cut: false
        }
    );
    let (done, _) = export_orders(&tmp.path().join("b.csv"), 4, false);
    assert_eq!(done.unwrap(), SelectExported { rows: 4, cut: true });
}

#[test]
fn no_cap_takes_every_row() {
    let tmp = tempfile::tempdir().unwrap();
    let (done, _) = export_orders(&tmp.path().join("a.csv"), usize::MAX, false);
    assert_eq!(
        done.unwrap(),
        SelectExported {
            rows: 5,
            cut: false
        }
    );
}

#[test]
fn a_cancelled_select_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("o.csv");
    let (done, _) = export_orders(&path, usize::MAX, true);
    assert!(done.is_err());
    assert!(!path.exists());
}

/// Into a cloud folder: each file is uploaded once complete, named by its
/// address, nothing stays behind on this computer, and a file already in the
/// folder is skipped unless overwriting.
#[test]
fn tables_go_into_a_cloud_folder_and_one_already_there_is_skipped() {
    use crate::cloud::{CloudProvider, ObjectStoreProvider};
    let store =
        ObjectStoreProvider::new(std::sync::Arc::new(object_store::memory::InMemory::new()));
    let dest = CloudFolder {
        provider: &store,
        prefix: "exports/".into(),
        url: "s3://bucket/exports/".into(),
        parallel: 2,
    };
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(dir.path(), ExportFormat::Csv, &["orders"]);
    let mut c = fake();
    let out =
        export_tables_to_cloud(&mut c, &req, &dest, &|_| {}, &AtomicBool::new(false)).unwrap();
    match &out[0] {
        TableOutcome::Written { path, rows, .. } => {
            assert_eq!(path.to_string_lossy(), "s3://bucket/exports/orders.csv");
            assert_eq!(*rows, 5);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        String::from_utf8(store.get("exports/orders.csv").unwrap())
            .unwrap()
            .contains('5')
    );
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "nothing left here"
    );
    let again =
        export_tables_to_cloud(&mut c, &req, &dest, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(
        matches!(&again[0], TableOutcome::Skipped { path, .. } if path.to_string_lossy() == "s3://bucket/exports/orders.csv")
    );
    req.overwrite = true;
    let replaced =
        export_tables_to_cloud(&mut c, &req, &dest, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(matches!(&replaced[0], TableOutcome::Written { .. }));
}

/// Whether a file is there cannot be told (no permission, no network): the
/// table fails instead of writing over what may be there.
#[test]
fn a_cloud_folder_that_cannot_be_checked_is_not_written_over() {
    use crate::cloud::{CloudProvider, CloudUpload, ObjectEntry, ObjectStoreProvider};
    struct NoLook(ObjectStoreProvider);
    impl CloudProvider for NoLook {
        fn list(&self, _: &str) -> anyhow::Result<Vec<ObjectEntry>> {
            bail!("access denied")
        }
        fn get(&self, key: &str) -> anyhow::Result<Vec<u8>> {
            self.0.get(key)
        }
        fn put(&self, key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
            self.0.put(key, bytes)
        }
        fn delete(&self, key: &str) -> anyhow::Result<()> {
            self.0.delete(key)
        }
        fn copy(&self, from: &str, to: &str) -> anyhow::Result<()> {
            self.0.copy(from, to)
        }
        fn put_streaming(&self, key: &str) -> anyhow::Result<Box<dyn CloudUpload + '_>> {
            self.0.put_streaming(key)
        }
    }
    let store = NoLook(ObjectStoreProvider::new(std::sync::Arc::new(
        object_store::memory::InMemory::new(),
    )));
    store.put("exports/orders.csv", b"mine".to_vec()).unwrap();
    let dest = CloudFolder {
        provider: &store,
        prefix: "exports/".into(),
        url: "s3://bucket/exports/".into(),
        parallel: 1,
    };
    let dir = tempfile::tempdir().unwrap();
    let req = request(dir.path(), ExportFormat::Csv, &["orders"]);
    let out =
        export_tables_to_cloud(&mut fake(), &req, &dest, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(
        matches!(&out[0], TableOutcome::Failed { error, .. } if error.contains("access denied")),
        "{out:?}"
    );
    assert_eq!(store.get("exports/orders.csv").unwrap(), b"mine");
}
