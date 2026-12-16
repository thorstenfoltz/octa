use super::*;
use octa::db::{DbConnection, DbEngine};

fn settings() -> AppSettings {
    AppSettings {
        db_connections: vec![
            DbConnection::file("pg1".into(), "shop", DbEngine::Postgres, "/x", false),
            DbConnection::file("sf1".into(), "warehouse", DbEngine::Snowflake, "/x", false),
        ],
        ..Default::default()
    }
}

fn shape(p: &DbPick) -> (String, Option<String>, Vec<String>) {
    (p.conn.name.clone(), p.catalog.clone(), p.schemas.clone())
}

#[test]
fn every_spelling_of_a_place_becomes_a_pick() {
    let s = settings();
    let specs = ["shop", "SHOP/public", "warehouse/DB", "warehouse/DB/RAW"].map(String::from);
    let picks: Vec<_> = db_picks(&specs, &s).unwrap().iter().map(shape).collect();
    assert_eq!(
        picks,
        [
            ("shop".into(), None, vec![]),
            ("shop".into(), None, vec!["public".into()]),
            ("warehouse".into(), Some("DB".into()), vec![]),
            ("warehouse".into(), Some("DB".into()), vec!["RAW".into()]),
        ]
    );
}

#[test]
fn a_place_that_does_not_fit_its_engine_is_refused() {
    let s = settings();
    let err = |spec: &str| format!("{:#}", db_picks(&[spec.to_string()], &s).unwrap_err());
    assert!(
        err("warehouse").contains("warehouse/CATALOG"),
        "{}",
        err("warehouse")
    );
    assert!(
        err("shop/a/b").contains("shop/SCHEMA"),
        "{}",
        err("shop/a/b")
    );
    let missing = err("nope");
    assert!(
        missing.contains("nope") && missing.contains("shop"),
        "{missing}"
    );
}
