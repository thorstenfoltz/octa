use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use object_store::memory::InMemory;

use super::*;
use crate::data::folder_compare::scan::Root;
use crate::data::sources::CancelSlot;
use crate::data::sources::tests::reach_with;
use crate::db::{DbConnection, DbEngine};

fn text(t: &DataTable, row: usize, col: &str) -> String {
    let c = t.columns.iter().position(|c| c.name == col).unwrap();
    t.rows[row][c].to_string()
}

/// Two rows of every table and file: the email columns are found with their
/// counts, and every table and file is listed as checked.
#[test]
fn a_map_of_a_database_and_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("crm.duckdb");
    duckdb::Connection::open(&db_path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE customers (email VARCHAR, note VARCHAR);
             INSERT INTO customers VALUES ('a@b.de', 'x'), ('c@d.fr', 'y'), ('e@f.it', 'z');
             CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1);",
        )
        .unwrap();
    let files = dir.path().join("files");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(
        files.join("people.csv"),
        "email,city\na@b.de,Paris\nc@d.fr,Rome\ne@f.it,Oslo\n",
    )
    .unwrap();
    let reach = reach_with(Arc::new(InMemory::new()));
    let db = DbPick {
        conn: DbConnection::file(
            "crm".into(),
            "crm",
            DbEngine::DuckDb,
            &db_path.to_string_lossy(),
            false,
        ),
        catalog: None,
        schemas: vec!["main".into()],
    };
    let folder = FolderPick {
        root: Root::Local(files.clone()),
        label: "files".into(),
        subfolders: false,
    };
    let p = plan(Some(2), &[db], &[folder], &reach, &AtomicBool::new(false)).unwrap();
    let slot = CancelSlot::default();
    let map = run(
        &p,
        &reach,
        &Watch {
            progress: &|_, _, _| {},
            stop: &|| None,
            slot: &slot,
        },
    );
    assert!(map.problems().is_empty(), "{:?}", map.problems());
    let f = &map.findings;
    assert_eq!(f.row_count(), 2, "{:?}", f.rows);
    assert_eq!(
        (
            text(f, 0, "table"),
            text(f, 0, "column"),
            text(f, 0, "kind")
        ),
        (
            "customers".into(),
            "email".into(),
            crate::data::pii::PiiKind::Email.id().to_string()
        )
    );
    assert_eq!(
        (text(f, 0, "matched"), text(f, 0, "sampled")),
        ("2".into(), "2".into())
    );
    assert_eq!(
        (text(f, 1, "location"), text(f, 1, "sampled")),
        ("people.csv".into(), "2".into())
    );
    let c = &map.checked;
    let listed: Vec<(String, String, String)> = (0..c.row_count())
        .map(|r| {
            (
                text(c, r, "table"),
                text(c, r, "status"),
                text(c, r, "rows_sampled"),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("customers".into(), "checked".into(), "2".into()),
            ("orders".into(), "checked".into(), "1".into()),
            ("".into(), "checked".into(), "2".into()),
        ]
    );
}
