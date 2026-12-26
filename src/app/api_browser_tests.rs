use super::*;
use octa::api::{ApiAuth, ApiPaging};
use octa::data::{CellValue, ColumnInfo};
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc;

fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

/// An endpoint that answers one request with `[{"id": 2}]`, once it is told to.
fn slow_endpoint() -> (ApiConnection, mpsc::Sender<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let (go, wait) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
        let _ = wait.recv();
        let body = r#"[{"id": 2}]"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    let conn = ApiConnection {
        id: "orders".into(),
        name: "Orders".into(),
        base_url,
        auth: ApiAuth::None,
        paging: ApiPaging::None,
        ..Default::default()
    };
    (conn, go)
}

/// An app with the endpoint open in tab 0, holding one row with id 1, and a
/// refresh of it on its way.
fn refreshing() -> (OctaApp, mpsc::Sender<()>) {
    let mut app = app();
    let tab = &mut app.tabs[0];
    tab.table.columns = vec![ColumnInfo {
        name: "id".into(),
        data_type: "Int64".into(),
    }];
    tab.table.rows = vec![vec![CellValue::Int(1)]];
    tab.api_origin = Some(ApiOrigin {
        conn_id: "orders".into(),
        path: None,
    });
    let (conn, go) = slow_endpoint();
    app.settings.api_connections = vec![conn];
    app.refresh_tab(0, true, &egui::Context::default());
    (app, go)
}

fn wait_for_the_worker(app: &OctaApp) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.long_tasks.running().is_some() {
        assert!(std::time::Instant::now() < until, "the read never ended");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_running_read_is_named_in_the_status_bar_until_it_lands() {
    let (mut app, go) = refreshing();
    let hint = t("api.fetching").replace("{name}", "Orders");
    assert_eq!(app.status_busy_hint(), Some(hint));
    go.send(()).unwrap();
    wait_for_the_worker(&app);
    app.drain_api_pending_open();
    assert_eq!(app.status_busy_hint(), None);
    assert_eq!(app.tabs[0].table.get(0, 0), Some(&CellValue::Int(2)));
}

/// The tab keeps the rows it had: half an answer must not replace them.
#[test]
fn a_cancelled_refresh_leaves_the_tab_as_it_was() {
    let (mut app, go) = refreshing();
    app.cancel_busy_job();
    assert_eq!(app.status_busy_hint(), None, "at once, not when it answers");
    assert!(app.reload_target.is_none(), "the next refresh can start");
    go.send(()).unwrap();
    wait_for_the_worker(&app);
    app.drain_api_pending_open();
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.tabs[0].table.get(0, 0), Some(&CellValue::Int(1)));
}
