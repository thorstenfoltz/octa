use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use object_store::ObjectStore;
use object_store::memory::InMemory;

use super::*;
use crate::cloud::CloudProvider as _;
use crate::data::folder_compare::scan::Root;
use crate::data::sources::tests::reach_with as reach;
use crate::data::sources::{CancelSlot, Status};
use crate::db::{DbConnection, DbEngine};

fn find(text: &str, mode: SearchMode) -> Find {
    Find {
        text: text.into(),
        mode,
    }
}

fn search(plan: &RunPlan, f: &Find, reach: &Reach) -> (Vec<MultiSearchHit>, SearchDone) {
    let slot = CancelSlot::default();
    let watch = Watch {
        progress: &|_, _, _| {},
        stop: &|| None,
        slot: &slot,
    };
    let mut hits = Vec::new();
    let done = run(plan, f, reach, &watch, &mut |h| hits.extend(h));
    (hits, done)
}

fn local(dir: &std::path::Path) -> FolderPick {
    FolderPick {
        root: Root::Local(dir.to_path_buf()),
        label: "files".into(),
        subfolders: false,
    }
}

/// One search over a DuckDB file (on its server), a SQLite file (read and
/// searched here), a folder and a bucket: every hit says where it came from.
#[test]
fn finds_text_in_databases_a_folder_and_a_bucket() {
    let dir = tempfile::tempdir().unwrap();
    let duck_path = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&duck_path)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'ada'), (2, 'bob');")
        .unwrap();
    let lite_path = dir.path().join("crm.sqlite");
    rusqlite::Connection::open(&lite_path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE people (name TEXT); INSERT INTO people VALUES ('ada lovelace');",
        )
        .unwrap();
    let files = dir.path().join("files");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(files.join("a.csv"), "name\nbob\nada\n").unwrap();
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    crate::cloud::ObjectStoreProvider::new(store.clone())
        .put("data/b.csv", b"who\nada\n".to_vec())
        .unwrap();
    let reach = reach(store);
    let pick = |id: &str, engine, path: &std::path::Path| DbPick {
        conn: DbConnection::file(id.into(), id, engine, &path.to_string_lossy(), false),
        catalog: None,
        schemas: vec!["main".into()],
    };
    let dbs = [
        pick("shop", DbEngine::DuckDb, &duck_path),
        pick("crm", DbEngine::Sqlite, &lite_path),
    ];
    let folders = [
        local(&files),
        FolderPick {
            root: Root::Saved {
                conn_id: "s3".into(),
                key: "data".into(),
            },
            label: "bucket/data".into(),
            subfolders: false,
        },
    ];
    let f = find("ada", SearchMode::Plain);
    let plan = plan(&f, &dbs, &folders, &reach, &AtomicBool::new(false)).unwrap();
    let (hits, done) = search(&plan, &f, &reach);
    assert!(
        done.outcomes.iter().all(|o| o.status == Status::Done),
        "{:?}",
        done.outcomes
    );
    assert_eq!(
        (hits.len(), done.hits, done.capped),
        (4, 4, false),
        "{hits:?}"
    );
    let db_hit = |table: &str| {
        hits.iter()
            .find(|h| matches!(&h.origin, Some(HitOrigin::Db { table: t, .. }) if t == table))
            .unwrap_or_else(|| panic!("no hit in {table}: {hits:?}"))
    };
    assert_eq!(db_hit("items").source_label, "shop main.items");
    assert_eq!(db_hit("people").column_name, "name");
    let file = hits.iter().find(|h| h.source_path.is_some()).unwrap();
    assert_eq!((file.row, file.origin.as_ref()), (1, None));
    assert_eq!(
        file.source_path.as_deref(),
        Some(files.join("a.csv").as_path())
    );
    assert!(hits.iter().any(|h| h.origin
        == Some(HitOrigin::Cloud {
            conn_id: "s3".into(),
            key: "data/b.csv".into(),
            table: None,
        })));
}

#[test]
fn a_regex_is_refused_for_databases_and_runs_in_folders() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "name\nada\n").unwrap();
    let reach = reach(Arc::new(InMemory::new()));
    let f = find("^a.a$", SearchMode::Regex);
    let db = DbPick {
        conn: DbConnection::file("x".into(), "x", DbEngine::DuckDb, "/nowhere.duckdb", false),
        catalog: None,
        schemas: Vec::new(),
    };
    let err = plan(&f, &[db], &[], &reach, &AtomicBool::new(false)).unwrap_err();
    assert!(format!("{err:#}").contains("regular expression"), "{err:#}");
    let p = plan(
        &f,
        &[],
        &[local(dir.path())],
        &reach,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(search(&p, &f, &reach).0.len(), 1);
}

/// At 10,000 hits the search stops; every file not reached is skipped with
/// that reason. A table with more than 1,000 hits lists its first 1,000.
#[test]
fn the_caps_hold_and_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let rows = |n: usize| format!("v\n{}", "x\n".repeat(n));
    std::fs::write(dir.path().join("a_big.csv"), rows(1_200)).unwrap();
    for i in 0..10 {
        std::fs::write(dir.path().join(format!("f{i:02}.csv")), rows(1_000)).unwrap();
    }
    let reach = reach(Arc::new(InMemory::new()));
    let f = find("x", SearchMode::Plain);
    let p = plan(
        &f,
        &[],
        &[local(dir.path())],
        &reach,
        &AtomicBool::new(false),
    )
    .unwrap();
    let (hits, done) = search(&p, &f, &reach);
    assert_eq!((hits.len(), done.capped), (10_000, true));
    assert!(
        matches!(&done.outcomes[0].status, Status::Partly(n) if n.contains("first 1,000 hits"))
    );
    assert!(matches!(&done.outcomes[10].status, Status::Skipped(r) if r.contains("10,000 hits")));
    assert!(
        done.problems()
            .iter()
            .any(|l| l.contains("stopped at 10,000 hits"))
    );
}

/// A server search hands back only so many rows, so a table holding more
/// matches than are listed says so, exactly as a file does.
#[test]
fn a_database_table_with_more_hits_than_are_listed_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE full_list AS SELECT 'x' AS v FROM range(1000);
             CREATE TABLE more AS SELECT 'x' AS v FROM range(1001);",
        )
        .unwrap();
    let reach = reach(Arc::new(InMemory::new()));
    let dbs = [DbPick {
        conn: DbConnection::file(
            "shop".into(),
            "shop",
            DbEngine::DuckDb,
            &path.to_string_lossy(),
            false,
        ),
        catalog: None,
        schemas: vec!["main".into()],
    }];
    let f = find("x", SearchMode::Plain);
    let p = plan(&f, &dbs, &[], &reach, &AtomicBool::new(false)).unwrap();
    let (hits, done) = search(&p, &f, &reach);
    assert_eq!(hits.len(), 2_000);
    assert_eq!(
        done.outcomes[0].status,
        Status::Partly("Only the first 1,000 hits in shop main.more are listed.".into())
    );
}

#[test]
fn the_hits_table_names_source_row_column_and_value() {
    let hit = MultiSearchHit {
        source_label: "shop main.items".into(),
        source_path: None,
        tab_idx: None,
        row: 4,
        col: 1,
        column_name: "name".into(),
        snippet: "ada".into(),
        origin: None,
    };
    let t = hits_table(&[hit]);
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["source", "row", "column", "value"]);
    assert_eq!(
        t.rows[0][1],
        crate::data::CellValue::Int(5),
        "rows count from 1"
    );
}
