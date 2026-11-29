use super::*;
use crate::db::{DbConnection, DbEngine};

fn conn(id: &str, name: &str) -> DbConnection {
    DbConnection::file(id.into(), name, DbEngine::DuckDb, "/tmp/x.duckdb", false)
}

#[test]
fn an_id_matches_before_any_name() {
    let list = [conn("prod", "staging"), conn("db-2", "prod")];
    assert!(matches!(find_named(&list, "prod"), Named::Found(c) if c.id == "prod"));
}

#[test]
fn a_name_matches_ignoring_case() {
    let list = [conn("db-1", "Warehouse")];
    assert!(matches!(find_named(&list, "warehouse"), Named::Found(c) if c.id == "db-1"));
    assert!(matches!(find_named(&list, "nothing"), Named::Missing));
}

#[test]
fn a_shared_name_is_ambiguous_whatever_the_order() {
    let list = [conn("db-1", "Prod"), conn("db-2", "prod")];
    let reversed = [conn("db-2", "prod"), conn("db-1", "Prod")];
    for l in [&list[..], &reversed[..]] {
        match find_named(l, "PROD") {
            Named::Ambiguous(found) => {
                let mut ids: Vec<&str> = found.iter().map(|c| c.id.as_str()).collect();
                ids.sort_unstable();
                assert_eq!(ids, ["db-1", "db-2"]);
                let msg = describe_ambiguous("database connection", "PROD", &found);
                assert!(msg.contains("db-1") && msg.contains("db-2"), "{msg}");
            }
            _ => panic!("expected ambiguous"),
        }
    }
}

#[test]
fn a_name_is_taken_by_another_entry_only() {
    let list = [conn("db-1", "Prod")];
    assert!(name_taken(&list, " prod ", ""));
    assert!(name_taken(&list, "PROD", "db-9"));
    assert!(
        !name_taken(&list, "Prod", "db-1"),
        "its own name is not taken"
    );
    assert!(!name_taken(&list, "Other", ""));
}
