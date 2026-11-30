//! The four lookups on `ToolContext` ask the user (the gate of `consent.rs`)
//! before a saved connection is used, and the list tools ask nothing.

use super::*;
use consent::{ConsentAnswer, ConsentBook, ConsentGate, ConsentRequest};
use octa::sql::library::{Library, LibrarySource};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// A gate whose questions are answered with `answer` the moment they are
/// posted (the wake call), and the questions it was asked.
pub(super) fn answered_with(
    answer: ConsentAnswer,
) -> (ConsentGate, Arc<Mutex<Vec<ConsentRequest>>>) {
    let book = ConsentBook::default();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (b, a) = (book.clone(), asked.clone());
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        if let Some(q) = b.pending() {
            a.lock().unwrap().push(q);
            b.answer(answer);
        }
    });
    let gate = ConsentGate::new(book, Vec::new(), Arc::new(AtomicBool::new(false)), wake);
    (gate, asked)
}

fn shop() -> octa::db::DbConnection {
    octa::db::DbConnection::file(
        "db-shop".into(),
        "Shop",
        octa::db::DbEngine::DuckDb,
        "/nonexistent/shop.duckdb",
        false,
    )
}

fn reports() -> octa::cloud::CloudConnection {
    let mut c = octa::cloud::CloudConnection::ephemeral_s3("reports");
    c.id = "cloud-reports".into();
    c.name = "Reports".into();
    c
}

fn weather() -> octa::api::ApiConnection {
    octa::api::ApiConnection {
        id: "api-weather".into(),
        name: "Weather".into(),
        base_url: "https://api.example.com/v1".into(),
        path: "now".into(),
        ..Default::default()
    }
}

fn context(gate: Option<ConsentGate>) -> ToolContext {
    let mut ctx = ToolContext::for_mcp(None, 0, false, false, vec![shop()], false, 0);
    ctx.api_connections = vec![weather()];
    ctx.libraries = vec![Library::new(
        "shop",
        LibrarySource::Db {
            connection: "db-shop".into(),
            catalog: None,
            schema: Some("main".into()),
            table: None,
        },
    )];
    let settings = octa::ui::settings::AppSettings {
        cloud_connections: vec![reports()],
        db_connections: vec![shop()],
        ..Default::default()
    };
    ctx.cloud_settings = Some(settings);
    ctx.consent = gate;
    ctx
}

fn refused(e: anyhow::Error) {
    assert!(format!("{e:#}").contains("did not allow"), "{e:#}");
}

fn names(asked: &Arc<Mutex<Vec<ConsentRequest>>>) -> Vec<String> {
    asked
        .lock()
        .unwrap()
        .iter()
        .map(|q| q.target.name.clone())
        .collect()
}

#[test]
fn consent_door_database_lookup_asks() {
    let (gate, asked) = answered_with(ConsentAnswer::Refuse);
    refused(context(Some(gate)).find_db_connection("Shop").unwrap_err());
    assert_eq!(names(&asked), ["Shop"]);
    let (gate, asked) = answered_with(ConsentAnswer::Allow);
    assert!(context(Some(gate)).find_db_connection("Shop").is_ok());
    assert_eq!(names(&asked), ["Shop"]);
}

#[test]
fn consent_door_cloud_lookup_asks() {
    let (gate, asked) = answered_with(ConsentAnswer::Refuse);
    refused(
        context(Some(gate))
            .cloud_provider_for("s3://reports/x.csv")
            .err()
            .unwrap(),
    );
    assert_eq!(names(&asked), ["Reports"]);
    let (gate, asked) = answered_with(ConsentAnswer::Allow);
    // Asked, then building the provider may fail without credentials: only
    // the question matters here.
    let _ = context(Some(gate)).cloud_provider_for("s3://reports/x.csv");
    assert_eq!(names(&asked), ["Reports"]);
}

#[test]
fn consent_door_api_lookup_asks() {
    let (gate, asked) = answered_with(ConsentAnswer::Refuse);
    refused(
        context(Some(gate))
            .find_api_connection("Weather")
            .unwrap_err(),
    );
    assert_eq!(names(&asked), ["Weather"]);
    let (gate, asked) = answered_with(ConsentAnswer::Allow);
    assert!(context(Some(gate)).find_api_connection("Weather").is_ok());
    assert_eq!(names(&asked), ["Weather"]);
}

#[test]
fn consent_door_library_lookup_asks() {
    let (gate, asked) = answered_with(ConsentAnswer::Refuse);
    refused(
        context(Some(gate))
            .libraries_env("select * from shop.orders", &[])
            .err()
            .unwrap(),
    );
    assert_eq!(names(&asked), ["Shop"]);
    let (gate, asked) = answered_with(ConsentAnswer::Allow);
    assert!(
        context(Some(gate))
            .libraries_env("select * from shop.orders", &[])
            .unwrap()
            .is_some()
    );
    assert_eq!(names(&asked), ["Shop"]);
}

#[test]
fn consent_door_lists_ask_nothing() {
    let (gate, asked) = answered_with(ConsentAnswer::Refuse);
    let ctx = context(Some(gate));
    super::list_db_connections::run(&ctx, &super::list_db_connections::Params {}).unwrap();
    super::list_api_connections::run(&ctx, &super::list_api_connections::Params {}).unwrap();
    super::list_libraries::run(&ctx, &super::list_libraries::Params {}).unwrap();
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn consent_door_without_a_gate_is_open() {
    assert!(context(None).find_db_connection("Shop").is_ok());
}
