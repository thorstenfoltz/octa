use super::*;

#[test]
fn builds_s3_compatible_via_factory() {
    let mut conn = CloudConnection::ephemeral_s3("bucket");
    conn.endpoint = Some("http://localhost:9000".into());
    conn.force_path_style = true;
    conn.allow_http = true;
    let creds = ProviderCreds::S3(StaticKeys {
        access_key_id: "AKIA".into(),
        secret_access_key: "secret".into(),
        token: None,
    });
    assert!(build_provider(&conn, &creds).is_ok());
}

#[test]
fn builds_azure_via_factory_with_cli() {
    let conn = CloudConnection::ephemeral_azure("acct", "cont");
    assert!(build_provider(&conn, &ProviderCreds::Azure(AzureCreds::Cli)).is_ok());
}

#[test]
fn ambient_s3_compatible_resolves_and_builds() {
    // No profile and (in CI) no AWS_* env -> Ambient, and build still works.
    let mut conn = CloudConnection::ephemeral_s3("bucket");
    conn.endpoint = Some("http://localhost:9000".into());
    conn.allow_http = true;
    let creds = resolve_ambient_creds(&conn);
    // Either Ambient (no env) or S3 (env present); both build.
    assert!(build_provider(&conn, &creds).is_ok());
}

#[test]
fn credentials_that_cannot_be_had_fail_with_their_reason() {
    let conn = CloudConnection::ephemeral_s3("bucket");
    let err = match build_provider(
        &conn,
        &ProviderCreds::Unavailable("install the AWS CLI".into()),
    ) {
        Ok(_) => panic!("a provider was built without credentials"),
        Err(e) => format!("{e:#}"),
    };
    assert!(err.contains("install the AWS CLI"), "{err}");
}

#[test]
fn a_test_without_credentials_says_why_for_every_kind() {
    let why = ProviderCreds::Unavailable("install the AWS CLI".into());
    for conn in [
        CloudConnection::ephemeral_s3("bucket"),
        CloudConnection::ephemeral_sftp("127.0.0.1:1", Some("u".into())),
    ] {
        let err = format!("{:#}", test_connection(&conn, &why).unwrap_err());
        assert!(
            err.contains("install the AWS CLI"),
            "{:?}: {err}",
            conn.kind
        );
    }
}

#[test]
fn a_test_of_a_server_that_is_not_there_fails() {
    // A port that was free a moment ago: nothing listens, so the sign-in
    // is refused at once instead of waiting for a timeout.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut conn = CloudConnection::ephemeral_sftp(format!("127.0.0.1:{port}"), Some("u".into()));
    conn.ssh_auth = Some(crate::ssh::SshAuth::Password);
    assert!(test_connection(&conn, &ProviderCreds::Password("pw".into())).is_err());
}

#[test]
fn an_object_store_is_asked_once_and_a_file_server_lists_one_folder() {
    // NOAA's bucket: listing a folder level read every page of it.
    let bucket = crate::cloud::testing::Watched::with(&["raw/a.csv", "raw/b/c.csv"]);
    probe(&bucket, CloudKind::S3, "raw/").unwrap();
    assert_eq!(*bucket.caps.lock().unwrap(), [1]);
    assert_eq!(*bucket.levels.lock().unwrap(), 0);
    probe(&bucket, CloudKind::WebDav, "raw/").unwrap();
    assert_eq!(*bucket.levels.lock().unwrap(), 1);
    assert_eq!(bucket.caps.lock().unwrap().len(), 1);
}
