use super::*;
use crate::db::DbAuth;

#[test]
fn cells_come_out_of_varcharvalue() {
    assert_eq!(athena_cell(&json!({}), "Int64"), CellValue::Null);
    assert_eq!(
        athena_cell(&json!({"VarCharValue": "42"}), "Int64"),
        CellValue::Int(42)
    );
    assert_eq!(
        athena_cell(&json!({"VarCharValue": "1.5"}), "Float64"),
        CellValue::Float(1.5)
    );
    assert_eq!(
        athena_cell(&json!({"VarCharValue": "true"}), "Boolean"),
        CellValue::Bool(true)
    );
}

/// Athena repeats the column names as the first row of a SELECT result,
/// and counting that as data would put a header row in every table.
#[test]
fn the_repeated_header_row_is_recognised() {
    let columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "name".into(),
            data_type: "Utf8".into(),
        },
    ];
    let header = json!({"Data": [{"VarCharValue": "id"}, {"VarCharValue": "name"}]});
    let data = json!({"Data": [{"VarCharValue": "1"}, {"VarCharValue": "ada"}]});
    assert!(is_header_row(&header, &columns));
    assert!(!is_header_row(&data, &columns));
}

#[test]
fn region_comes_from_auth_then_host() {
    let mut c = DbConnection {
        id: "x".into(),
        name: "a".into(),
        engine: DbEngine::Athena,
        host: "athena.eu-central-1.amazonaws.com".into(),
        port: 443,
        database: "default".into(),
        username: String::new(),
        auth: DbAuth::Password,
        allow_writes: false,
        oauth_client_id: None,
        oauth_tenant: None,
        athena_workgroup: None,
        athena_output_location: None,
        datetimeoffset_as_timestamp: false,
        also_show: Vec::new(),
        srv: false,
        auth_database: None,
        ssh: None,
        query_timeout_secs: super::super::DEFAULT_QUERY_TIMEOUT_SECS,
        tls: Default::default(),
        tunnel_port: None,
    };
    assert_eq!(region_of(&c).as_deref(), Some("eu-central-1"));
    c.auth = DbAuth::AwsIam {
        region: Some("us-east-1".into()),
        sso_start_url: None,
        sso_region: None,
        sso_account_id: None,
        sso_role: None,
    };
    assert_eq!(region_of(&c).as_deref(), Some("us-east-1"));
}

#[test]
fn time_cells_read_typed() {
    let v = serde_json::json!({"VarCharValue": "14:30:00.250"});
    assert_eq!(
        athena_cell(&v, "Time64(µs)"),
        CellValue::Time(52_200_250_000_000)
    );
}

/// A Glue listing answer gives its items and the next page's token; the
/// last page gives none.
#[test]
fn a_listing_page_gives_its_items_and_the_next_token() {
    let page = json!({"TableMetadataList": [{"Name": "a"}, {"Name": "b"}], "NextToken": "t2"});
    let (items, next) = page_of(&page, "TableMetadataList");
    assert_eq!(names(&items, "Name"), ["a", "b"]);
    assert_eq!(next.as_deref(), Some("t2"));
    let (items, next) = page_of(&json!({"TableMetadataList": []}), "TableMetadataList");
    assert!(items.is_empty() && next.is_none());
}

#[test]
fn a_script_is_sent_and_a_lone_begin_is_not() {
    let (address, seen) = crate::db::test_server::refusing();
    let mut c = AthenaConnector {
        client: RestClient::new(address),
        creds: Credentials {
            access_key_id: "k".into(),
            secret_access_key: "s".into(),
            session_token: String::new(),
        },
        region: "eu-west-1".into(),
        host: "athena.test".into(),
        database: "d".into(),
        workgroup: "primary".into(),
        output_location: None,
        conn_label: "ath".into(),
        timeout_secs: 5,
        cancel: CancelFlag::new(),
        in_flight: InFlight::default(),
    };
    crate::db::test_server::only_scripts_are_sent(&mut c, &seen);
}
