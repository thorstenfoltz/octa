use super::*;

#[test]
fn spec_parses_pairs_and_rejects_junk() {
    let s = parse_spec("kind=s3, name=Prod , bucket=my-bucket").unwrap();
    assert_eq!(s["kind"], "s3");
    assert_eq!(s["name"], "Prod");
    assert_eq!(s["bucket"], "my-bucket");
    // Keys are case-insensitive, values are not.
    assert_eq!(parse_spec("KIND=s3,name=X").unwrap()["kind"], "s3");

    assert!(parse_spec("").is_err());
    assert!(parse_spec("just-a-word").is_err());
    assert!(parse_spec("=novalue").is_err());
    assert!(parse_spec("kind=s3,kind=gcs").is_err(), "duplicate key");
}

#[test]
fn unknown_keys_are_reported_not_ignored() {
    // A typo must not produce a connection pointing nowhere.
    let s = parse_spec("kind=s3,name=x,buckett=y").unwrap();
    let err = reject_unknown(&s, CLOUD_KEYS).unwrap_err().to_string();
    assert!(err.contains("buckett"), "{err}");
    assert!(err.contains("bucket"), "the message lists the real keys");
}

#[test]
fn flags_take_the_usual_spellings() {
    let s = parse_spec("a=true,b=no,c=1,d=off").unwrap();
    assert!(flag(&s, "a", false).unwrap());
    assert!(!flag(&s, "b", true).unwrap());
    assert!(flag(&s, "c", false).unwrap());
    assert!(!flag(&s, "d", true).unwrap());
    assert!(flag(&s, "missing", true).unwrap(), "absent = default");
    let bad = parse_spec("a=maybe").unwrap();
    assert!(flag(&bad, "a", false).is_err());
}

#[test]
fn s3_secret_accepts_the_shorthand_and_the_stored_json() {
    let s = parse_cloud_secret(CloudKind::S3, "AKIA123:supersecret").unwrap();
    assert_eq!(
        s,
        CloudSecret::S3 {
            access_key_id: "AKIA123".into(),
            secret_access_key: "supersecret".into(),
            token: None,
        }
    );
    // With a session token.
    let s = parse_cloud_secret(CloudKind::S3, "AKIA123:supersecret:tok").unwrap();
    assert!(matches!(s, CloudSecret::S3 { token: Some(t), .. } if t == "tok"));
    // Missing half is an error, not a silent empty key.
    assert!(parse_cloud_secret(CloudKind::S3, "AKIA123").is_err());
    assert!(parse_cloud_secret(CloudKind::S3, "  ").is_err());

    // The JSON Octa itself stores round-trips, for anything exotic.
    let json = serde_json::to_string(&CloudSecret::AzureSas("sv=x&sig=y".into())).unwrap();
    assert_eq!(
        parse_cloud_secret(CloudKind::AzureBlob, &json).unwrap(),
        CloudSecret::AzureSas("sv=x&sig=y".into())
    );
}

#[test]
fn azure_tells_a_sas_from_an_account_key() {
    assert!(matches!(
        parse_cloud_secret(CloudKind::AzureBlob, "?sv=2021&sig=abc").unwrap(),
        CloudSecret::AzureSas(_)
    ));
    assert!(matches!(
        parse_cloud_secret(CloudKind::AzureBlob, "base64accountkey==").unwrap(),
        CloudSecret::AzureKey(_)
    ));
}

#[test]
fn sftp_and_webdav_secrets_are_the_raw_password() {
    assert_eq!(
        parse_cloud_secret(CloudKind::Sftp, " s3cret ").unwrap(),
        CloudSecret::Password("s3cret".into())
    );
    assert_eq!(
        parse_cloud_secret(CloudKind::WebDav, "app-pw").unwrap(),
        CloudSecret::Password("app-pw".into())
    );
}

#[test]
fn gcs_says_why_it_takes_no_secret() {
    let err = parse_cloud_secret(CloudKind::Gcs, "anything")
        .unwrap_err()
        .to_string();
    assert!(err.contains("application-default"), "{err}");
}

#[test]
fn ssl_keys_take_either_engines_words_and_only_where_read() {
    let tls = db_tls(
        DbEngine::Postgres,
        &parse_spec("kind=postgres,sslmode=verify-full,sslrootcert=/ca.pem,hostaddr=127.0.0.1")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(tls.mode, TlsMode::VerifyFull);
    assert_eq!(tls.ca_file.as_deref(), Some("/ca.pem"));
    assert_eq!(tls.connect_via.as_deref(), Some("127.0.0.1"));

    // MySQL's word, and the default when the key is left out.
    let spec = parse_spec("kind=mysql,sslmode=VERIFY_IDENTITY").unwrap();
    assert_eq!(
        db_tls(DbEngine::MySql, &spec).unwrap().mode,
        TlsMode::VerifyFull
    );
    let spec = parse_spec("kind=redshift").unwrap();
    assert_eq!(db_tls(DbEngine::Redshift, &spec).unwrap(), DbTls::default());

    // MySQL cannot do verify-ca; a name in hostaddr is not an IP; other
    // engines do not read these keys at all.
    let spec = parse_spec("kind=mysql,sslmode=verify-ca").unwrap();
    assert!(db_tls(DbEngine::MySql, &spec).is_err());
    let spec = parse_spec("kind=postgres,hostaddr=localhost").unwrap();
    assert!(db_tls(DbEngine::Postgres, &spec).is_err());
    let spec = parse_spec("kind=mssql,sslmode=require").unwrap();
    let err = db_tls(DbEngine::Mssql, &spec).unwrap_err();
    assert!(err.to_string().contains("only applies"), "{err}");
}

#[test]
fn mongodb_keys_are_read_for_mongodb_and_refused_elsewhere() {
    let spec = parse_spec("kind=mongodb,srv=true,authsource=users").unwrap();
    assert_eq!(
        mongo_keys(DbEngine::MongoDb, &spec).unwrap(),
        (true, Some("users".to_string()))
    );
    let spec = parse_spec("kind=mongodb").unwrap();
    assert_eq!(mongo_keys(DbEngine::MongoDb, &spec).unwrap(), (false, None));
    let spec = parse_spec("kind=postgres,srv=true").unwrap();
    let err = mongo_keys(DbEngine::Postgres, &spec).unwrap_err();
    assert!(err.to_string().contains("only applies to mongodb"), "{err}");
}

#[test]
fn also_show_is_read_for_bigquery_and_refused_elsewhere() {
    let spec =
        parse_spec("kind=bigquery,database=mine,also_show=bigquery-public-data;other").unwrap();
    assert_eq!(
        bigquery_keys(DbEngine::BigQuery, &spec).unwrap(),
        (
            "mine".to_string(),
            vec!["bigquery-public-data".to_string(), "other".to_string()]
        )
    );
    let spec = parse_spec("kind=bigquery,database=mine").unwrap();
    assert_eq!(
        bigquery_keys(DbEngine::BigQuery, &spec).unwrap(),
        ("mine".to_string(), vec![])
    );
    for key in ["also_show", "billing_project"] {
        let spec = parse_spec(&format!("kind=postgres,{key}=mine")).unwrap();
        let err = bigquery_keys(DbEngine::Postgres, &spec).unwrap_err();
        assert!(
            err.to_string().contains("only applies to bigquery"),
            "{err}"
        );
    }
}

/// The key before 0.23.2 still works: the project it named pays, and the
/// one in `database=` is shown, as a saved connection is moved over.
#[test]
fn an_old_billing_project_key_is_turned_around() {
    let spec =
        parse_spec("kind=bigquery,database=bigquery-public-data,billing_project=mine").unwrap();
    assert_eq!(
        bigquery_keys(DbEngine::BigQuery, &spec).unwrap(),
        ("mine".to_string(), vec!["bigquery-public-data".to_string()])
    );
}

#[test]
fn password_over_http_is_read_for_the_http_engines_and_refused_elsewhere() {
    let spec = parse_spec("kind=elasticsearch,password_over_http=true").unwrap();
    assert!(password_over_http_key(DbEngine::Elasticsearch, &spec).unwrap());
    assert!(password_over_http_key(DbEngine::OpenSearch, &spec).unwrap());
    let spec = parse_spec("kind=clickhouse,password_over_http=true").unwrap();
    assert!(password_over_http_key(DbEngine::ClickHouse, &spec).unwrap());
    let spec = parse_spec("kind=opensearch").unwrap();
    assert!(!password_over_http_key(DbEngine::OpenSearch, &spec).unwrap());
    let spec = parse_spec("kind=postgres,password_over_http=true").unwrap();
    let err = password_over_http_key(DbEngine::Postgres, &spec).unwrap_err();
    assert!(
        err.to_string().contains("only applies to elasticsearch"),
        "{err}"
    );
}

#[test]
fn file_database_kinds_are_recognised() {
    assert_eq!(db_engine("SQLite3"), Some(DbEngine::Sqlite));
    assert_eq!(db_engine("duckdb"), Some(DbEngine::DuckDb));
}

/// The names the "unknown kind" error lists, which between them reach every
/// engine: a new engine without a `kind=` name fails here.
#[test]
fn every_engine_has_a_kind_name() {
    let names = [
        "postgres",
        "mysql",
        "mssql",
        "oracle",
        "redshift",
        "cockroachdb",
        "yugabytedb",
        "hana",
        "mongodb",
        "cassandra",
        "elasticsearch",
        "opensearch",
        "dynamodb",
        "cosmosdb",
        "firestore",
        "clickhouse",
        "exasol",
        "trino",
        "athena",
        "snowflake",
        "databricks",
        "bigquery",
        "duckdb",
        "sqlite",
    ];
    let reached: Vec<DbEngine> = names.iter().filter_map(|n| db_engine(n)).collect();
    assert_eq!(reached.len(), names.len());
    for engine in DbEngine::ALL {
        assert!(
            reached.contains(engine),
            "{} has no kind name",
            engine.label()
        );
    }
    assert_eq!(db_engine("es"), Some(DbEngine::Elasticsearch));
    assert_eq!(db_engine("cosmos"), Some(DbEngine::CosmosDb));
    assert_eq!(db_engine("dynamo"), Some(DbEngine::DynamoDb));
}

/// `parallel=N`: the connection's own number of objects at once in a job of
/// many. A number from 1 is kept; anything else is an error, never a
/// connection that would stall or flood a server.
#[test]
fn a_cloud_connection_takes_its_own_parallel_number() {
    let mut settings = AppSettings::default();
    let spec = parse_spec("kind=s3,name=lake,bucket=b,parallel=3").unwrap();
    add_cloud(&mut settings, CloudKind::S3, "lake", &spec, None).unwrap();
    assert_eq!(settings.cloud_connections[0].parallel, Some(3));
    for bad in ["0", "many"] {
        let spec = parse_spec(&format!("kind=s3,name=lake,bucket=b,parallel={bad}")).unwrap();
        let err = add_cloud(&mut settings, CloudKind::S3, "lake", &spec, None).unwrap_err();
        assert!(err.to_string().contains("parallel"), "{bad}: {err}");
    }
}

fn db(id: &str, name: &str) -> DbConnection {
    DbConnection::file(id.into(), name, DbEngine::DuckDb, "/tmp/x.duckdb", false)
}

#[test]
fn a_name_matches_ignoring_case_and_a_shared_one_is_refused() {
    let one = [db("a", "Prod")];
    assert_eq!(
        existing_by_name(&one, "prod", "database connection").unwrap(),
        Some(0)
    );
    assert_eq!(
        existing_by_name(&one, "dev", "database connection").unwrap(),
        None
    );
    let two = [db("a", "Prod"), db("b", "prod")];
    let err = existing_by_name(&two, "PROD", "database connection")
        .unwrap_err()
        .to_string();
    assert!(err.contains("id a") && err.contains("id b"), "{err}");
}

#[test]
fn remove_refuses_a_shared_name_and_takes_one_by_id() {
    let s = AppSettings {
        db_connections: vec![db("a", "Prod"), db("b", "prod")],
        ..Default::default()
    };
    let err = removal_targets(&s, "PROD").unwrap_err().to_string();
    assert!(err.contains("id a") && err.contains("id b"), "{err}");
    assert_eq!(
        removal_targets(&s, "b").unwrap(),
        (None, Some("b".to_string()))
    );
    assert_eq!(removal_targets(&s, "none").unwrap(), (None, None));
}

/// `--add-connection name=prod` with a saved `Prod` updates that entry: one
/// entry, the same id, the name as typed. Called on an in-memory settings
/// value, so nothing is saved and no keyring is reached (no secret given).
#[test]
fn adding_a_name_saved_in_another_case_updates_that_entry() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path().to_str().unwrap();
    let mut settings = AppSettings {
        db_connections: vec![DbConnection::file(
            "db-1".into(),
            "Prod",
            DbEngine::DuckDb,
            path,
            false,
        )],
        ..Default::default()
    };
    let spec = parse_spec(&format!("kind=duckdb,name=prod,file={path}")).unwrap();
    add_db(&mut settings, DbEngine::DuckDb, "prod", &spec, None).unwrap();
    assert_eq!(settings.db_connections.len(), 1);
    assert_eq!(settings.db_connections[0].id, "db-1");
    assert_eq!(settings.db_connections[0].name, "prod");

    let spec = parse_spec("kind=s3,name=Lake,bucket=b").unwrap();
    add_cloud(&mut settings, CloudKind::S3, "Lake", &spec, None).unwrap();
    let id = settings.cloud_connections[0].id.clone();
    let spec = parse_spec("kind=s3,name=LAKE,bucket=c").unwrap();
    add_cloud(&mut settings, CloudKind::S3, "LAKE", &spec, None).unwrap();
    assert_eq!(settings.cloud_connections.len(), 1);
    assert_eq!(settings.cloud_connections[0].id, id);
    assert_eq!(settings.cloud_connections[0].name, "LAKE");
    assert_eq!(settings.cloud_connections[0].bucket, "c");
}

fn cloud(id: &str, name: &str) -> CloudConnection {
    CloudConnection {
        id: id.into(),
        name: name.into(),
        ..Default::default()
    }
}

/// One cloud and one database connection sharing a name are both removed, as
/// before; a cloud name two entries share refuses the whole removal, even
/// though the database list alone would resolve.
#[test]
fn remove_takes_both_lists_and_refuses_if_either_is_shared() {
    let s = AppSettings {
        cloud_connections: vec![cloud("c1", "Prod")],
        db_connections: vec![db("a", "prod")],
        ..Default::default()
    };
    assert_eq!(
        removal_targets(&s, "PROD").unwrap(),
        (Some("c1".to_string()), Some("a".to_string()))
    );
    let s = AppSettings {
        cloud_connections: vec![cloud("c1", "Prod"), cloud("c2", "prod")],
        db_connections: vec![db("a", "prod")],
        ..Default::default()
    };
    let err = removal_targets(&s, "prod").unwrap_err().to_string();
    assert!(err.contains("id c1") && err.contains("id c2"), "{err}");
}

#[test]
fn hmac_keys_are_an_access_id_and_a_secret() {
    assert_eq!(
        parse_hmac(" GOOG1ID : hsecret ").unwrap(),
        ("GOOG1ID".to_string(), "hsecret".to_string())
    );
    for bad in ["GOOG1ID", ":secret", "id:", ""] {
        assert!(parse_hmac(bad).is_err(), "{bad:?}");
    }
}

/// The docs say DynamoDB and Firestore take `host=` only for DynamoDB Local
/// or the emulator, so leaving it out saves; a server that needs one still
/// says so.
#[test]
fn host_is_asked_for_only_where_the_engine_needs_one() {
    let mut settings = AppSettings::default();
    let spec = parse_spec("kind=dynamodb,name=aws,database=eu-central-1").unwrap();
    add_db(&mut settings, DbEngine::DynamoDb, "aws", &spec, None).unwrap();
    assert_eq!(settings.db_connections[0].host, "");

    let spec = parse_spec("kind=clickhouse,name=ch").unwrap();
    let err = add_db(&mut settings, DbEngine::ClickHouse, "ch", &spec, None).unwrap_err();
    assert!(
        format!("{err:#}").contains("`host=` is required"),
        "{err:#}"
    );
}

/// BigQuery and Firestore take no password, so a spec saved with one could
/// never connect; they get Application Default Credentials.
#[test]
fn google_engines_sign_in_with_application_default_credentials() {
    assert_eq!(spec_auth(DbEngine::BigQuery), DbAuth::GcpAdc);
    assert_eq!(spec_auth(DbEngine::Firestore), DbAuth::GcpAdc);
    assert_eq!(spec_auth(DbEngine::Postgres), DbAuth::Password);
}
