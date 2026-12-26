use super::*;
use crate::cloud::StaticKeys;

fn s3(endpoint: Option<&str>) -> CloudConnection {
    let mut c = CloudConnection::ephemeral_s3("lake");
    c.endpoint = endpoint.map(str::to_string);
    c.force_path_style = endpoint.is_some();
    c.region = Some("eu-central-1".into());
    c
}

fn keys(id: &str, secret: &str) -> ProviderCreds {
    ProviderCreds::S3(StaticKeys {
        access_key_id: id.into(),
        secret_access_key: secret.into(),
        token: None,
    })
}

fn one(stmts: Result<Vec<String>>) -> String {
    let v = stmts.expect("secret");
    assert_eq!(v.len(), 1);
    v[0].clone()
}

#[test]
fn an_s3_compatible_server_gets_its_endpoint_path_style_and_plain_http() {
    let sql = one(secret_sql(
        Lake::Delta,
        &s3(Some("http://127.0.0.1:9190")),
        &keys("AK", "SK"),
        None,
        "s3://lake/t",
    ));
    assert_eq!(
        sql,
        "CREATE OR REPLACE TEMPORARY SECRET octa_lake (TYPE s3, KEY_ID 'AK', SECRET 'SK', \
         REGION 'eu-central-1', ENDPOINT '127.0.0.1:9190', USE_SSL false, URL_STYLE 'path', \
         SCOPE 's3://lake/t')"
    );
}

#[test]
fn lance_on_s3_has_a_secret_of_its_own_kind() {
    let sql = one(secret_sql(
        Lake::Lance,
        &s3(Some("http://127.0.0.1:9190")),
        &keys("AK", "SK"),
        None,
        "s3://lake/",
    ));
    assert_eq!(
        sql,
        "CREATE OR REPLACE TEMPORARY SECRET octa_lake (TYPE lance, PROVIDER 'config', \
         ACCESS_KEY_ID 'AK', SECRET_ACCESS_KEY 'SK', REGION 'eu-central-1', \
         ENDPOINT 'http://127.0.0.1:9190', ALLOW_HTTP true, SCOPE 's3://lake/')"
    );
}

#[test]
fn a_profile_or_sso_goes_through_the_credential_chain() {
    let mut c = s3(None);
    c.profile = Some("prod".into());
    let sql = one(secret_sql(
        Lake::Iceberg,
        &c,
        &ProviderCreds::Ambient,
        None,
        "s3://lake",
    ));
    assert!(
        sql.contains("PROVIDER 'credential_chain', PROFILE 'prod'"),
        "{sql}"
    );
    assert!(!sql.contains("ENDPOINT"), "{sql}");
}

#[test]
fn every_value_is_quoted() {
    let sql = one(secret_sql(
        Lake::Delta,
        &s3(None),
        &keys("A'K", "S'K"),
        None,
        "s3://lake",
    ));
    assert!(sql.contains("KEY_ID 'A''K', SECRET 'S''K'"), "{sql}");
}

#[test]
fn a_secret_is_never_persistent() {
    let mut az = CloudConnection::ephemeral_azure("acct", "box");
    az.endpoint = None;
    for (kind, conn, creds) in [
        (Lake::Delta, s3(None), keys("a", "b")),
        (Lake::Lance, s3(None), ProviderCreds::Ambient),
        (
            Lake::Iceberg,
            az.clone(),
            ProviderCreds::Azure(AzureCreds::AccessKey("k".into())),
        ),
        (Lake::Delta, az, ProviderCreds::BrowserToken("tok".into())),
    ] {
        let sql = one(secret_sql(kind, &conn, &creds, None, "x://y"));
        assert!(sql.contains("TEMPORARY SECRET"), "{sql}");
        assert!(!sql.to_uppercase().contains("PERSISTENT"), "{sql}");
    }
}

#[test]
fn azure_keys_sas_tokens_and_the_cli_each_find_their_form() {
    let az = CloudConnection::ephemeral_azure("acct", "box");
    let key = one(secret_sql(
        Lake::Delta,
        &az,
        &ProviderCreds::Azure(AzureCreds::AccessKey("KEY".into())),
        None,
        "az://box",
    ));
    assert!(
        key.contains(
            "CONNECTION_STRING 'AccountName=acct;AccountKey=KEY;\
             BlobEndpoint=https://acct.blob.core.windows.net'"
        ),
        "{key}"
    );
    let sas = one(secret_sql(
        Lake::Delta,
        &az,
        &ProviderCreds::Azure(AzureCreds::Sas("?sv=1&sig=2".into())),
        None,
        "az://box",
    ));
    assert!(sas.contains("SharedAccessSignature=sv=1&sig=2'"), "{sas}");
    let token = one(secret_sql(
        Lake::Delta,
        &az,
        &ProviderCreds::BrowserToken("TOK".into()),
        None,
        "az://box",
    ));
    assert!(
        token.contains("PROVIDER 'access_token', ACCESS_TOKEN 'TOK', ACCOUNT_NAME 'acct'"),
        "{token}"
    );
    let cli = one(secret_sql(
        Lake::Delta,
        &az,
        &ProviderCreds::Ambient,
        None,
        "az://box",
    ));
    assert!(
        cli.contains("PROVIDER 'credential_chain', CHAIN 'cli', ACCOUNT_NAME 'acct'"),
        "{cli}"
    );
}

#[test]
fn google_cloud_needs_hmac_keys() {
    let gcs = CloudConnection::ephemeral_gcs("bucket");
    let err = secret_sql(
        Lake::Delta,
        &gcs,
        &ProviderCreds::Ambient,
        None,
        "gs://bucket",
    )
    .unwrap_err()
    .to_string();
    assert_eq!(err, crate::i18n::t("library.gcs_needs_hmac"));
    let hmac = ("GOOG1ID".to_string(), "hsecret".to_string());
    let sql = one(secret_sql(
        Lake::Iceberg,
        &gcs,
        &ProviderCreds::Ambient,
        Some(&hmac),
        "gs://bucket",
    ));
    assert!(
        sql.contains("TYPE gcs, KEY_ID 'GOOG1ID', SECRET 'hsecret'"),
        "{sql}"
    );
}

#[test]
fn lance_away_from_s3_and_file_servers_are_refused() {
    let az = CloudConnection::ephemeral_azure("acct", "box");
    assert!(secret_sql(Lake::Lance, &az, &ProviderCreds::Ambient, None, "az://box").is_err());
    assert!(lake_url(Lake::Lance, &az, "t.lance").is_err());
    let sftp = CloudConnection::ephemeral_sftp("host", Some("u".into()));
    assert!(lake_url(Lake::Delta, &sftp, "t").is_err());
}

#[test]
fn credentials_that_cannot_be_had_say_why() {
    let err = secret_sql(
        Lake::Delta,
        &s3(None),
        &ProviderCreds::Unavailable("install the AWS CLI".into()),
        None,
        "s3://lake",
    )
    .unwrap_err()
    .to_string();
    assert_eq!(err, "install the AWS CLI");
}

#[test]
fn addresses_are_the_bucket_and_the_key() {
    assert_eq!(
        lake_url(Lake::Delta, &s3(None), "raw/orders/").unwrap(),
        "s3://lake/raw/orders"
    );
    assert_eq!(
        lake_url(
            Lake::Iceberg,
            &CloudConnection::ephemeral_azure("acct", "box"),
            "t"
        )
        .unwrap(),
        "az://box/t"
    );
}

#[test]
fn the_add_ons_follow_the_format_and_the_storage() {
    assert_eq!(extensions(Lake::Delta, None, None), ["delta"]);
    assert_eq!(
        extensions(Lake::Delta, Some(&s3(None)), Some(&keys("a", "b"))),
        ["httpfs", "delta"]
    );
    assert_eq!(
        extensions(
            Lake::Iceberg,
            Some(&s3(None)),
            Some(&ProviderCreds::Ambient)
        ),
        ["httpfs", "aws", "iceberg"]
    );
    assert_eq!(
        extensions(
            Lake::Delta,
            Some(&CloudConnection::ephemeral_azure("a", "b")),
            None
        ),
        ["azure", "delta"]
    );
    assert_eq!(extensions(Lake::Lance, Some(&s3(None)), None), ["lance"]);
}

#[test]
fn the_private_connection_never_loads_stored_secrets() {
    let conn = private_connection().unwrap();
    let on: String = conn
        .query_row(
            "SELECT current_setting('allow_persistent_secrets')::VARCHAR",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(on, "false");
}

/// The copy of plain Parquet keeps the types a download has: DuckDB writes
/// it, not Octa's own table.
#[test]
fn a_parquet_copy_keeps_lists_structs_and_nanoseconds() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("a.parquet"), dir.path().join("b.parquet"));
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "COPY (SELECT 1 AS id, [1, 2] AS tags, {{'a': 1, 'b': 'x'}} AS s, \
         TIMESTAMP_NS '2026-01-01 00:00:00.123456789' AS seen, 1.50::DECIMAL(9,2) AS price, \
         uuid() AS u, 7 AS unused) TO {} (FORMAT parquet)",
        lit(&from.to_string_lossy())
    ))
    .unwrap();
    let source = format!("read_parquet({})", lit(&from.to_string_lossy()));
    let c = LakeConnector::open_parquet(&[], &[], |_| Ok(source.clone())).unwrap();
    assert_eq!(c.columns().unwrap().len(), 7);
    let go = AtomicBool::new(false);
    c.copy_to(
        "SELECT id, tags, s, seen, price, u FROM main.lake",
        &to,
        &go,
    )
    .unwrap();
    let types = |sql: String| -> Vec<(String, String)> {
        let mut st = conn.prepare(&sql).unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(|r| r.unwrap()).collect()
    };
    let there = types(format!("DESCRIBE SELECT * EXCLUDE (unused) FROM {source}"));
    let here = types(format!(
        "DESCRIBE SELECT * FROM read_parquet({})",
        lit(&to.to_string_lossy())
    ));
    assert_eq!(there, here);
}

#[test]
fn a_stopped_parquet_copy_ends_early() {
    let dir = tempfile::tempdir().unwrap();
    let c = LakeConnector::open_parquet(&[], &[], |_| Ok("range(100000000000)".into())).unwrap();
    let stop = AtomicBool::new(true);
    assert!(
        c.copy_to(
            "SELECT * FROM main.lake",
            &dir.path().join("x.parquet"),
            &stop
        )
        .is_err()
    );
}
