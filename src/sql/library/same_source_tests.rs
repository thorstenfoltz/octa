use std::path::Path;

use super::*;
use crate::db::{DbConnection, DbEngine};

fn conn(id: &str, name: &str) -> DbConnection {
    let mut c = DbConnection::file(id.into(), name, DbEngine::Postgres, "", false);
    c.engine = DbEngine::Postgres;
    c.host = "db.example".into();
    c
}

fn env(libraries: Vec<Library>) -> LibraryEnv {
    LibraryEnv {
        libraries,
        db: vec![conn("db-1", "Warehouse"), conn("db-2", "Shop")],
        cloud: Vec::new(),
        db_secrets: Default::default(),
        cloud_creds: Default::default(),
        cloud_hmac: Default::default(),
        row_cap: usize::MAX,
        reuse_minutes: 0,
        list_cap: usize::MAX,
        direct_from: u64::MAX,
        parquet: Default::default(),
        gui: false,
        connect: None,
    }
}

fn db(name: &str, connection: &str, schema: &str) -> Library {
    Library::new(
        name,
        LibrarySource::Db {
            connection: connection.into(),
            catalog: None,
            schema: Some(schema.into()),
            table: None,
        },
    )
}

fn folder(name: &str, path: &Path) -> Library {
    Library::new(
        name,
        LibrarySource::Local {
            path: path.to_path_buf(),
            table: None,
        },
    )
}

fn groups(env: &LibraryEnv, query: &str) -> Vec<SameSource> {
    same_source_groups(env, &env.refs(query))
}

#[test]
fn two_libraries_on_one_connection_share_it() {
    let e = env(vec![db("sales", "db-1", "s1"), db("finance", "db-1", "s2")]);
    let g = groups(
        &e,
        "SELECT * FROM sales.orders JOIN finance.accounts USING (id)",
    );
    assert_eq!(g.len(), 1, "{g:?}");
    assert_eq!(g[0].source, "Warehouse");
    let mut libs = g[0].libraries.clone();
    libs.sort();
    assert_eq!(libs, ["finance", "sales"]);
}

#[test]
fn libraries_on_different_connections_share_nothing() {
    let e = env(vec![db("sales", "db-1", "s1"), db("shop", "db-2", "s1")]);
    assert!(groups(&e, "SELECT * FROM sales.orders JOIN shop.items USING (id)").is_empty());
}

#[test]
fn one_library_named_twice_is_not_two() {
    let e = env(vec![db("sales", "db-1", "s1")]);
    assert!(groups(&e, "SELECT * FROM sales.orders JOIN sales.items USING (id)").is_empty());
}

#[test]
fn a_folder_inside_another_shares_it_and_names_the_outer_one() {
    let dir = tempfile::tempdir().unwrap();
    let inner = dir.path().join("sub");
    std::fs::create_dir(&inner).unwrap();
    let e = env(vec![folder("raw", dir.path()), folder("sub", &inner)]);
    let g = groups(&e, "SELECT * FROM sub.t JOIN raw.u USING (id)");
    assert_eq!(g.len(), 1, "{g:?}");
    let outer = dir.path().canonicalize().unwrap();
    assert_eq!(g[0].source, outer.display().to_string());
}
