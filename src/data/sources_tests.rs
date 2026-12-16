use std::sync::atomic::AtomicBool;

use super::*;
use crate::db::{DbConnection, DbEngine};

fn duck(dir: &std::path::Path, name: &str, setup: &str) -> DbConnection {
    let path = dir.join(format!("{name}.duckdb"));
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(setup)
        .unwrap();
    DbConnection::file(
        name.into(),
        name,
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    )
}

fn connect(c: &DbConnection) -> anyhow::Result<Box<dyn DbConnector>> {
    if c.id == "gone" {
        anyhow::bail!("connection refused");
    }
    crate::db::connect(c, None, None)
}

fn shop(dir: &std::path::Path) -> DbConnection {
    duck(
        dir,
        "shop",
        "CREATE SCHEMA extra; CREATE TABLE extra.t (a INT);
         CREATE TABLE main.u (b INT); CREATE TABLE main.v (c INT);",
    )
}

#[test]
fn a_plan_lists_every_schema_when_none_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let pick = DbPick {
        conn: shop(dir.path()),
        catalog: None,
        schemas: vec![],
    };
    let plan = plan_databases(Work::Overview, &[pick], &connect, &AtomicBool::new(false)).unwrap();
    let db = &plan.databases[0];
    assert!(db.error.is_none(), "{:?}", db.error);
    let tables = |s: &str| {
        db.schemas
            .iter()
            .find(|p| p.schema == s)
            .map(|p| p.tables.clone())
    };
    assert_eq!(tables("main"), Some(Ok(2)));
    assert_eq!(tables("extra"), Some(Ok(1)));
    assert_eq!(plan.table_count(), 3);
}

#[test]
fn picks_of_one_connection_share_one_entry_and_no_schema_twice() {
    let dir = tempfile::tempdir().unwrap();
    let conn = shop(dir.path());
    let picks = [
        DbPick {
            conn: conn.clone(),
            catalog: None,
            schemas: vec!["main".into()],
        },
        DbPick {
            conn,
            catalog: None,
            schemas: vec!["extra".into(), "main".into()],
        },
    ];
    let plan = plan_databases(Work::Overview, &picks, &connect, &AtomicBool::new(false)).unwrap();
    assert_eq!(plan.databases.len(), 1);
    let names: Vec<&str> = plan.databases[0]
        .schemas
        .iter()
        .map(|s| s.schema.as_str())
        .collect();
    assert_eq!(names, ["main", "extra"]);
}

#[test]
fn an_unreachable_connection_is_planned_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let mut gone = shop(dir.path());
    gone.id = "gone".into();
    gone.name = "old warehouse".into();
    let pick = DbPick {
        conn: gone,
        catalog: None,
        schemas: vec![],
    };
    let plan = plan_databases(Work::Overview, &[pick], &connect, &AtomicBool::new(false)).unwrap();
    assert!(plan.databases[0].schemas.is_empty());
    assert!(
        plan.databases[0]
            .error
            .as_deref()
            .unwrap()
            .contains("connection refused")
    );
    let text = summary_lines(&plan).join("\n");
    assert!(
        text.contains("old warehouse") && text.contains("connection refused"),
        "{text}"
    );
}

fn planned(conn: DbConnection, schemas: &[(&str, usize)], billed: Option<u64>) -> PlannedDb {
    PlannedDb {
        conn,
        schemas: schemas
            .iter()
            .map(|(s, n)| PlannedSchema {
                catalog: None,
                schema: s.to_string(),
                tables: Ok(*n),
                listed: Vec::new(),
                billed_bytes: billed,
            })
            .collect(),
        error: None,
    }
}

/// The summary counts what will be touched and names every service that
/// bills, with BigQuery's dry-run figure when there is one.
#[test]
fn the_summary_counts_and_names_billing() {
    let dir = tempfile::tempdir().unwrap();
    let mut bq = shop(dir.path());
    bq.engine = DbEngine::BigQuery;
    bq.name = "analytics".into();
    let mut sf = bq.clone();
    sf.engine = DbEngine::Snowflake;
    sf.name = "finance".into();
    let plan = RunPlan {
        work: Work::Overview,
        databases: vec![
            planned(bq, &[("a", 3), ("b", 4)], Some(10_485_760)),
            planned(sf, &[("c", 5)], None),
        ],
        folders: Vec::new(),
        rows: None,
    };
    assert_eq!((plan.schema_count(), plan.table_count()), (3, 12));
    let lines = summary_lines(&plan);
    assert!(
        lines[0].contains("12") && lines[0].contains('3'),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("analytics") && l.contains("20.0 MB")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("finance") && !l.contains("MB")),
        "{lines:?}"
    );
    let json = summary_json(&plan);
    assert_eq!(json["work"], "database_overview");
    assert_eq!(json["tables"], 12);
    assert_eq!(json["connections"][0]["billing"], "bytes_scanned");
    assert_eq!(json["connections"][0]["billed_bytes"], 20_971_520);
    assert_eq!(json["connections"][1]["billing"], "compute_time");
}

#[test]
fn each_schema_visits_every_place_and_reports_each() {
    let dir = tempfile::tempdir().unwrap();
    let pick = DbPick {
        conn: shop(dir.path()),
        catalog: None,
        schemas: vec![],
    };
    let cancel = AtomicBool::new(false);
    let plan = plan_databases(Work::Overview, &[pick], &connect, &cancel).unwrap();
    let seen = std::sync::Mutex::new(Vec::new());
    let out = each_schema(
        &plan,
        &connect,
        &|done, total, _| seen.lock().unwrap().push((done, total)),
        &stop_on(&cancel),
        &CancelSlot::default(),
        &mut |_c: &mut dyn DbConnector, _db: &PlannedDb, s: &PlannedSchema| match s.schema.as_str()
        {
            "main" => Ok(Some("names only".into())),
            _ => anyhow::bail!("no rights on {}", s.schema),
        },
    );
    let by = |s: &str| {
        out.iter()
            .find(|o| o.location == s)
            .map(|o| o.status.clone())
    };
    assert_eq!(by("main"), Some(Status::Partly("names only".into())));
    assert_eq!(
        by("extra"),
        Some(Status::Failed("no rights on extra".into()))
    );
    assert_eq!(seen.lock().unwrap().last(), Some(&(2, 2)));
}

#[test]
fn a_cancel_skips_what_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let pick = DbPick {
        conn: shop(dir.path()),
        catalog: None,
        schemas: vec![],
    };
    let cancel = AtomicBool::new(false);
    let plan = plan_databases(Work::Overview, &[pick], &connect, &cancel).unwrap();
    let out = each_schema(
        &plan,
        &connect,
        &|_, _, _| {},
        &stop_on(&cancel),
        &CancelSlot::default(),
        &mut |_c: &mut dyn DbConnector, _db: &PlannedDb, _s: &PlannedSchema| {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(None)
        },
    );
    assert_eq!(out[0].status, Status::Done);
    assert!(matches!(out[1].status, Status::Skipped(_)), "{out:?}");
}

#[test]
fn a_connection_lost_before_the_run_fails_each_of_its_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let pick = DbPick {
        conn: shop(dir.path()),
        catalog: None,
        schemas: vec![],
    };
    let cancel = AtomicBool::new(false);
    let mut plan = plan_databases(Work::Overview, &[pick], &connect, &cancel).unwrap();
    plan.databases[0].conn.id = "gone".into();
    let out = each_schema(
        &plan,
        &connect,
        &|_, _, _| {},
        &stop_on(&cancel),
        &CancelSlot::default(),
        &mut |_c: &mut dyn DbConnector, _db: &PlannedDb, _s: &PlannedSchema| Ok(None),
    );
    assert_eq!(out.len(), 2);
    assert!(
        out.iter()
            .all(|o| matches!(&o.status, Status::Failed(e) if e.contains("refused")))
    );
}

use crate::data::folder_compare::scan::{FolderSource, Root, cloud_prefix};
use object_store::ObjectStore;
use object_store::memory::InMemory;

fn limits() -> FileLimits {
    FileLimits {
        list_cap: 1_000,
        max_file_bytes: 0,
        max_decompressed: u64::MAX,
    }
}

/// A reach for tests: databases through `octa::db::connect`, local folders
/// as they are, and every saved cloud folder in `store`.
pub(crate) fn reach_with(store: Arc<dyn ObjectStore>) -> Reach<'static> {
    let open = move |root: &Root| -> anyhow::Result<FolderSource> {
        Ok(match root {
            Root::Local(p) => FolderSource::Local(p.clone()),
            Root::Saved { key, .. } => FolderSource::Cloud {
                provider: Box::new(crate::cloud::ObjectStoreProvider::new(store.clone())),
                prefix: cloud_prefix(key),
                parallel: 2,
            },
            Root::Url(u) => anyhow::bail!("no url in tests: {u}"),
        })
    };
    Reach {
        connect: Box::leak(Box::new(|c: &DbConnection| {
            crate::db::connect(c, None, None)
        })),
        open: Box::leak(Box::new(open)),
        known: known_extensions(&crate::ui::settings::AppSettings::default()),
        limits: limits(),
    }
}

fn local(dir: &std::path::Path, subfolders: bool) -> FolderPick {
    FolderPick {
        root: Root::Local(dir.to_path_buf()),
        label: dir.display().to_string(),
        subfolders,
    }
}

#[test]
fn readable_looks_through_one_compression_layer() {
    let known = known_extensions(&crate::ui::settings::AppSettings::default());
    assert!(readable("a/b.csv", &known));
    assert!(readable("b.CSV.gz", &known));
    assert!(!readable("blob.qqq", &known));
}

/// The plan lists what Octa can open, counts the rest, skips hidden files,
/// and goes into subfolders only when asked.
#[test]
fn a_folder_plan_keeps_the_files_octa_can_open() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "x\n1\n").unwrap();
    std::fs::write(dir.path().join("blob.qqq"), [0u8; 4]).unwrap();
    std::fs::write(dir.path().join(".hidden.csv"), "x\n1\n").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/b.csv"), "x\n2\n").unwrap();
    let reach = reach_with(Arc::new(InMemory::new()));
    let cancel = AtomicBool::new(false);
    let flat = plan_folders(&[local(dir.path(), false)], &reach, &cancel).unwrap();
    let names: Vec<&str> = flat[0].files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(names, ["a.csv"]);
    assert_eq!(flat[0].left_out, 1, "the blob");
    let deep = plan_folders(&[local(dir.path(), true)], &reach, &cancel).unwrap();
    let names: Vec<&str> = deep[0].files.iter().map(|f| f.rel_path.as_str()).collect();
    assert_eq!(names, ["a.csv", "sub/b.csv"]);
}

#[test]
fn a_file_over_the_size_limit_is_planned_as_too_big() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("big.csv"), "x\n".repeat(100)).unwrap();
    std::fs::write(dir.path().join("small.csv"), "x\n1\n").unwrap();
    let mut reach = reach_with(Arc::new(InMemory::new()));
    reach.limits.max_file_bytes = 50;
    let plan = plan_folders(&[local(dir.path(), false)], &reach, &AtomicBool::new(false)).unwrap();
    assert_eq!(plan[0].files.len(), 1);
    assert_eq!(plan[0].too_big[0].rel_path, "big.csv");
}

fn run_plan(folders: Vec<PlannedFolder>) -> RunPlan {
    RunPlan {
        work: Work::Search,
        databases: Vec::new(),
        folders,
        rows: None,
    }
}

/// Every table of a file holding several is handed on by name; a single
/// table comes without one.
#[test]
fn each_file_reads_every_table_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = rusqlite::Connection::open(dir.path().join("two.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE people (name TEXT); INSERT INTO people VALUES ('ada');
         CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1);",
    )
    .unwrap();
    drop(db);
    std::fs::write(dir.path().join("one.csv"), "x\n1\n").unwrap();
    let reach = reach_with(Arc::new(InMemory::new()));
    let cancel = AtomicBool::new(false);
    let plan = run_plan(plan_folders(&[local(dir.path(), false)], &reach, &cancel).unwrap());
    let mut seen = Vec::new();
    let out = each_file(&plan, &reach, &|_, _, _| {}, &|| None, &mut |f, tables| {
        for (name, t) in tables {
            seen.push((f.entry.rel_path.clone(), name, t.row_count()));
        }
        Ok(None)
    });
    assert!(out.iter().all(|o| o.status == Status::Done), "{out:?}");
    assert_eq!(seen[0], ("one.csv".to_string(), None, 1));
    let two: Vec<&str> = seen[1..].iter().filter_map(|s| s.1.as_deref()).collect();
    assert_eq!(two.len(), 2, "{seen:?}");
    assert!(two.iter().any(|n| n.ends_with("people")) && two.iter().any(|n| n.ends_with("orders")));
}

/// Cloud objects are downloaded and read; a stop reason skips what is left
/// with that reason.
#[test]
fn each_file_downloads_cloud_objects_and_stops_with_a_reason() {
    use crate::cloud::CloudProvider as _;
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let bucket = crate::cloud::ObjectStoreProvider::new(store.clone());
    for k in ["data/a.csv", "data/b.csv", "data/c.csv"] {
        bucket.put(k, b"who\nada\n".to_vec()).unwrap();
    }
    let reach = reach_with(store);
    let pick = FolderPick {
        root: Root::Saved {
            conn_id: "s3".into(),
            key: "data".into(),
        },
        label: "bucket/data".into(),
        subfolders: false,
    };
    let plan = run_plan(plan_folders(&[pick], &reach, &AtomicBool::new(false)).unwrap());
    assert_eq!(plan.file_count(), 3);
    let read = std::cell::Cell::new(0);
    let out = each_file(
        &plan,
        &reach,
        &|_, _, _| {},
        &|| (read.get() >= 2).then(|| "full".to_string()),
        &mut |f, tables| {
            assert_eq!(
                f.cloud_key(),
                Some(("s3".into(), format!("data/{}", f.entry.rel_path)))
            );
            assert_eq!(tables[0].1.row_count(), 1);
            read.set(read.get() + 1);
            Ok(None)
        },
    );
    let statuses: Vec<&Status> = out.iter().map(|o| &o.status).collect();
    assert_eq!(
        statuses,
        [
            &Status::Done,
            &Status::Done,
            &Status::Skipped("full".into())
        ]
    );
}

#[test]
fn a_folder_that_cannot_be_opened_fails_its_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "x\n1\n").unwrap();
    let reach = reach_with(Arc::new(InMemory::new()));
    let plan = run_plan(
        plan_folders(&[local(dir.path(), false)], &reach, &AtomicBool::new(false)).unwrap(),
    );
    let gone = Reach {
        open: &|_: &Root| anyhow::bail!("gone"),
        ..reach
    };
    let out = each_file(&plan, &gone, &|_, _, _| {}, &|| None, &mut |_, _| Ok(None));
    assert_eq!(out[0].status, Status::Failed("gone".into()));
}

/// A search plan keeps the names its listing found: the run reads those
/// tables, and a BigQuery dry run prices them.
#[test]
fn a_search_plan_keeps_the_table_names() {
    let dir = tempfile::tempdir().unwrap();
    let conn = duck(
        dir.path(),
        "shop",
        "CREATE TABLE items (id INTEGER); CREATE TABLE tills (id INTEGER);",
    );
    let reach = reach_with(Arc::new(InMemory::new()));
    let pick = DbPick {
        conn,
        catalog: None,
        schemas: vec!["main".into()],
    };
    let plan = plan_places(
        Work::Search,
        Some(10),
        &[pick],
        &[],
        &reach,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(plan.databases[0].schemas[0].listed, ["items", "tills"]);
    assert_eq!((plan.rows, plan.place_count()), (Some(10), 1));
}

/// The summary names every folder with what it downloads, the files left
/// out, and an engine that cannot search on its server.
#[test]
fn the_summary_names_folders_and_local_engines() {
    let mut plan = run_plan(vec![PlannedFolder {
        pick: FolderPick {
            root: Root::Saved {
                conn_id: "s3".into(),
                key: "data".into(),
            },
            label: "bucket/data".into(),
            subfolders: false,
        },
        files: vec![FileEntry {
            rel_path: "a.csv".into(),
            size: 2_048,
            modified: None,
            hash: None,
        }],
        too_big: Vec::new(),
        left_out: 3,
        truncated: true,
        error: None,
    }]);
    plan.rows = Some(1_000);
    plan.databases.push(planned(
        DbConnection::file("lite".into(), "lite", DbEngine::Sqlite, "/x.sqlite", false),
        &[("main", 2)],
        None,
    ));
    let lines = summary_lines(&plan).join("\n");
    for want in [
        "bucket/data, 1 files, 2.0 KB to download",
        "holds 3 files Octa cannot open",
        "more files than the listing limit",
        "lite cannot search on its server, so Octa reads every table",
    ] {
        assert!(lines.contains(want), "{want} missing in\n{lines}");
    }
}

/// A stop reason is what every schema not started is skipped with.
#[test]
fn a_stop_reason_is_the_skip_reason() {
    let dir = tempfile::tempdir().unwrap();
    let plan = RunPlan {
        work: Work::Overview,
        databases: vec![planned(shop(dir.path()), &[("main", 1)], None)],
        folders: Vec::new(),
        rows: None,
    };
    let out = each_schema(
        &plan,
        &connect,
        &|_, _, _| {},
        &|| Some("enough".into()),
        &CancelSlot::default(),
        &mut |_, _, _| Ok(None),
    );
    assert_eq!(out[0].status, Status::Skipped("enough".into()));
}
