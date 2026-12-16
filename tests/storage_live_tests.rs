//! Live-server tests for the SFTP and WebDAV storage types. Each runs only
//! when its env var is set, and otherwise prints "skipped" and passes, like
//! `db_live_tests.rs`:
//!
//! ```bash
//! docker run -d -p 2222:22 -e SFTP_USERS='octa:octa_test_pw:::upload' atmoz/sftp
//! docker run -d -p 8080:80 -e AUTH_TYPE=Basic -e USERNAME=octa \
//!     -e PASSWORD=octa_test_pw bytemark/webdav
//! export OCTA_TEST_SFTP_URL='host=127.0.0.1;port=2222;user=octa;pass=octa_test_pw;dir=upload'
//! export OCTA_TEST_WEBDAV_URL='url=http://127.0.0.1:8080/;user=octa;pass=octa_test_pw'
//! ```
//!
//! Earlier versions run against S3Mock and Azurite with versioning on (the
//! Azure test reads the emulator settings object_store takes from the
//! environment, and its container must exist):
//!
//! ```bash
//! docker run -d -p 9190:9090 -e COM_ADOBE_TESTING_S3MOCK_STORE_INITIAL_BUCKETS=vers adobe/s3mock
//! curl -X PUT 'http://127.0.0.1:9190/vers?versioning' -d \
//!   '<VersioningConfiguration><Status>Enabled</Status></VersioningConfiguration>'
//! export OCTA_TEST_S3_VERSIONS_URL='endpoint=http://127.0.0.1:9190;bucket=vers'
//! # add ;key=...;secret=... for a server that checks signatures
//! docker run -d -p 10000:10000 mcr.microsoft.com/azure-storage/azurite azurite-blob \
//!   --blobHost 0.0.0.0 --accountConfigAsJson '{"isBlobVersioningEnabled":true}'
//! export AZURE_STORAGE_USE_EMULATOR=true AZURITE_BLOB_STORAGE_URL=http://127.0.0.1:10000
//! export OCTA_TEST_AZURE_VERSIONS_URL='container=octa'
//! ```
//!
//! The SFTP test accepts the container's host key on first sight, which adds
//! one line for 127.0.0.1:2222 to your ~/.ssh/known_hosts. Both leave an empty
//! `octa-live-<pid>` folder behind: deleting a folder's files is what the
//! sidebar does, folders themselves are not deleted.

use std::collections::HashMap;

use std::sync::Arc;

use object_store::memory::InMemory;
use octa::cloud::{
    AzureCreds, CloudConnection, CloudKind, CloudProvider, ObjectStoreProvider, ProviderCreds,
    StaticKeys, build_provider, copy_version, ops, test_connection, upload_file,
};

fn spec(var: &str) -> Option<HashMap<String, String>> {
    let raw = std::env::var(var).ok()?;
    Some(
        raw.split(';')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect(),
    )
}

/// Every operation the sidebar uses, in a scratch folder under `root`.
fn exercise(p: &dyn CloudProvider, root: &str) {
    let dir = format!("{root}octa-live-{}/", std::process::id());
    let a = format!("{dir}a.csv");
    p.put(&a, b"id\n1\n".to_vec()).expect("put");
    assert_eq!(p.get(&a).expect("get"), b"id\n1\n");

    // Save back over an existing file.
    p.put(&a, b"id\n2\n".to_vec()).expect("overwrite");
    assert_eq!(p.get(&a).unwrap(), b"id\n2\n");

    // Streaming upload into a folder that does not exist yet.
    let b = format!("{dir}sub/b.csv");
    let mut up = p.put_streaming(&b).expect("put_streaming");
    up.write_chunk(b"x\n".to_vec()).unwrap();
    up.write_chunk(b"y\n".to_vec()).unwrap();
    up.finish().expect("finish");
    assert_eq!(p.get(&b).unwrap(), b"x\ny\n");

    let names: Vec<String> = p
        .list(&dir)
        .expect("list")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(names.contains(&"a.csv".to_string()), "{names:?}");
    assert!(names.contains(&"sub".to_string()), "{names:?}");
    let (all, truncated) = p.list_recursive(&dir, 100).expect("list_recursive");
    assert!(!truncated);
    assert_eq!(all.len(), 2, "{all:?}");

    // Copy and move inside the store.
    let c = format!("{dir}c.csv");
    ops::copy(p, &a, p, &c, true, 4).expect("copy");
    let d = format!("{dir}moved/d.csv");
    ops::move_(p, &c, p, &d, true, 4).expect("move");
    assert_eq!(p.get(&d).unwrap(), b"id\n2\n");
    assert!(p.get(&c).is_err(), "the moved source is gone");

    // Delete everything, then delete a missing file, which is not an error.
    ops::delete(p, &dir, 4).expect("delete the folder's files");
    p.delete(&a).expect("deleting a missing file is fine");
}

/// A bucket to the server and back, the way Copy to... runs between a bucket
/// and a file server. The bucket is in memory: the same provider type S3,
/// Azure and GCS go through. Then a local file uploaded in blocks, as File >
/// Upload to cloud and `--cloud-put` do.
fn across(server: &dyn CloudProvider, root: &str) {
    let bucket = ObjectStoreProvider::new(Arc::new(InMemory::new()));
    bucket.put("in/t.csv", b"id\n1\n".to_vec()).unwrap();
    let dir = format!("{root}octa-across-{}/", std::process::id());
    ops::copy(
        &bucket,
        "in/t.csv",
        server,
        &format!("{dir}t.csv"),
        false,
        4,
    )
    .expect("bucket to server");
    ops::copy(server, &dir, &bucket, "back/", false, 4).expect("server folder to bucket");
    assert_eq!(bucket.get("back/t.csv").unwrap(), b"id\n1\n");
    ops::move_(
        &bucket,
        "back/t.csv",
        server,
        &format!("{dir}moved.csv"),
        false,
        4,
    )
    .expect("move bucket to server");
    assert!(
        bucket.get("back/t.csv").is_err(),
        "the moved source is gone"
    );

    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), b"x\n2\n").unwrap();
    let up = format!("{dir}up/u.csv");
    assert_eq!(
        upload_file(server, local.path(), &up).expect("upload_file"),
        4
    );
    assert_eq!(server.get(&up).unwrap(), b"x\n2\n");
    ops::delete(server, &dir, 4).expect("clean up");
}

#[test]
fn sftp_round_trip() {
    let Some(s) = spec("OCTA_TEST_SFTP_URL") else {
        println!("skipped: OCTA_TEST_SFTP_URL not set");
        return;
    };
    let port: u16 = s.get("port").and_then(|p| p.parse().ok()).unwrap_or(22);
    let conn = CloudConnection {
        id: "live-sftp".into(),
        name: "live sftp".into(),
        kind: CloudKind::Sftp,
        bucket: octa::cloud::sftp_authority(&s["host"], port),
        username: Some(s["user"].clone()),
        ssh_auth: Some(octa::ssh::SshAuth::Password),
        accept_new_host_key: true,
        allow_writes: true,
        ..Default::default()
    };
    let p = build_provider(&conn, &ProviderCreds::Password(s["pass"].clone())).expect("connect");
    let root = s
        .get("dir")
        .map(|d| format!("{}/", d.trim_matches('/')))
        .unwrap_or_default();
    exercise(p.as_ref(), &root);
    across(p.as_ref(), &root);
}

/// Test connection signs in afresh: with a good session already open, a
/// wrong password still fails, and the right one counts the start folder.
#[test]
fn sftp_test_connection_signs_in_afresh() {
    let Some(s) = spec("OCTA_TEST_SFTP_URL") else {
        println!("skipped: OCTA_TEST_SFTP_URL not set");
        return;
    };
    let port: u16 = s.get("port").and_then(|p| p.parse().ok()).unwrap_or(22);
    let root = s
        .get("dir")
        .map(|d| format!("{}/", d.trim_matches('/')))
        .unwrap_or_default();
    // A folder of its own: the round trip writes into `root` meanwhile.
    let start = format!("{root}octa-test-conn-{}/", std::process::id());
    let conn = CloudConnection {
        id: "live-sftp-test".into(),
        name: "live sftp test".into(),
        kind: CloudKind::Sftp,
        bucket: octa::cloud::sftp_authority(&s["host"], port),
        username: Some(s["user"].clone()),
        ssh_auth: Some(octa::ssh::SshAuth::Password),
        accept_new_host_key: true,
        allow_writes: true,
        prefix: Some(start.clone()),
        ..Default::default()
    };
    let right = ProviderCreds::Password(s["pass"].clone());
    let open = build_provider(&conn, &right).expect("connect");
    open.put(&format!("{start}a.csv"), b"id\n1\n".to_vec())
        .expect("put");
    assert!(
        test_connection(&conn, &ProviderCreds::Password("not the password".into())).is_err(),
        "a cached session answered for a wrong password"
    );
    test_connection(&conn, &right).expect("test");
    ops::delete(open.as_ref(), &start, 1).expect("clean up");
}

#[test]
fn webdav_round_trip() {
    let Some(s) = spec("OCTA_TEST_WEBDAV_URL") else {
        println!("skipped: OCTA_TEST_WEBDAV_URL not set");
        return;
    };
    let url = s["url"].clone();
    let (_, authority, prefix) = octa::cloud::split_server_url(&url, true).unwrap();
    let conn = CloudConnection {
        id: "live-dav".into(),
        name: "live dav".into(),
        kind: CloudKind::WebDav,
        bucket: authority,
        prefix: (!prefix.is_empty()).then(|| prefix.clone()),
        endpoint: Some(url),
        allow_http: true,
        username: Some(s["user"].clone()),
        allow_writes: true,
        ..Default::default()
    };
    let p = build_provider(&conn, &ProviderCreds::Password(s["pass"].clone())).expect("client");
    exercise(p.as_ref(), &prefix);
    across(p.as_ref(), &prefix);
}

/// A cloud folder library reads its subfolders in each Subfolders choice.
#[test]
fn sftp_folder_library_reads_its_subfolders() {
    use octa::sql::library::{Library, LibraryEnv, LibrarySource, Subfolders};
    let Some(s) = spec("OCTA_TEST_SFTP_URL") else {
        println!("skipped: OCTA_TEST_SFTP_URL not set");
        return;
    };
    let port: u16 = s.get("port").and_then(|p| p.parse().ok()).unwrap_or(22);
    let conn = CloudConnection {
        id: "live-sftp-lib".into(),
        name: "live sftp lib".into(),
        kind: CloudKind::Sftp,
        bucket: octa::cloud::sftp_authority(&s["host"], port),
        username: Some(s["user"].clone()),
        ssh_auth: Some(octa::ssh::SshAuth::Password),
        accept_new_host_key: true,
        allow_writes: true,
        ..Default::default()
    };
    let creds = ProviderCreds::Password(s["pass"].clone());
    let p = build_provider(&conn, &creds).expect("connect");
    let dir = s
        .get("dir")
        .map(|d| format!("{}/", d.trim_matches('/')))
        .unwrap_or_default();
    let root = format!("{dir}octa-sub-{}/", std::process::id());
    for (key, body) in [
        ("top.csv", "v\n9\n"),
        ("a/x.csv", "v\n1\n"),
        ("b/x.csv", "v\n2\n"),
        ("p/year=2026/1.csv", "v\n3\n"),
    ] {
        p.put(&format!("{root}{key}"), body.as_bytes().to_vec())
            .expect("put");
    }
    let cache = tempfile::tempdir().unwrap();
    octa::sql::library::cache::LibraryCache::global().configure(
        octa::sql::library::cache::CacheConfig {
            folder: cache.path().to_path_buf(),
            keep: false,
            limit: None,
        },
    );
    for (mode, sql, want) in [
        (Subfolders::Off, "SELECT sum(v) FROM lib.top", "9"),
        (Subfolders::Names, "SELECT sum(v) FROM lib.x", "3"),
        (
            Subfolders::Files,
            "SELECT (SELECT sum(v) FROM lib.a.x) * 10 + (SELECT sum(v) FROM lib.b.x)",
            "12",
        ),
        (
            Subfolders::Folders,
            "SELECT year || ':' || v FROM lib.p",
            "2026:3",
        ),
        (Subfolders::OneTable, "SELECT count(*) FROM lib", "4"),
    ] {
        let mut lib = Library::new(
            "lib",
            LibrarySource::Cloud {
                connection: conn.id.clone(),
                key: root.clone(),
            },
        );
        lib.subfolders = mode;
        let env = LibraryEnv {
            libraries: vec![lib],
            db: Vec::new(),
            cloud: vec![conn.clone()],
            db_secrets: Default::default(),
            cloud_creds: [(conn.id.clone(), creds.clone())].into_iter().collect(),
            cloud_hmac: Default::default(),
            row_cap: usize::MAX,
            reuse_minutes: 0,
            list_cap: usize::MAX,
            parquet: Default::default(),
            gui: false,
            connect: None,
        };
        let mut ws = octa::sql::SqlWorkspace::new().unwrap();
        let used = ws.use_libraries(env, sql).expect("libraries");
        assert!(used.notes.is_empty(), "{mode:?}: {:?}", used.notes);
        let t = ws.execute(&used.query).expect("query").table;
        assert_eq!(t.rows[0][0].to_string(), want, "{mode:?}");
    }
    ops::delete(p.as_ref(), &root, 4).expect("clean up");
}

/// Two saves keep two versions, newest first; the older one reads back, and
/// copying it onto the file restores it, which keeps a third.
fn versions_round_trip(p: &dyn CloudProvider) {
    let key = format!("octa-versions-{}.csv", std::process::id());
    p.put(&key, b"id\n1\n".to_vec()).expect("first save");
    p.put(&key, b"id\n2\n".to_vec()).expect("second save");
    let v = p.versions(&key).expect("versions");
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v[0].is_latest && !v[1].is_latest, "{v:?}");
    assert_eq!(
        p.get_version(&key, &v[1].id).expect("old version"),
        b"id\n1\n"
    );
    copy_version(p, &key, &v[1].id, p, &key).expect("restore");
    assert_eq!(p.get(&key).unwrap(), b"id\n1\n");
    assert_eq!(p.versions(&key).unwrap().len(), 3);
    p.delete(&key).unwrap();
}

#[test]
fn s3_versions_round_trip() {
    let Some(s) = spec("OCTA_TEST_S3_VERSIONS_URL") else {
        println!("skipped: OCTA_TEST_S3_VERSIONS_URL not set");
        return;
    };
    let conn = CloudConnection {
        id: "live-s3-versions".into(),
        name: "live s3 versions".into(),
        kind: CloudKind::S3,
        bucket: s["bucket"].clone(),
        endpoint: Some(s["endpoint"].clone()),
        region: Some("us-east-1".into()),
        force_path_style: true,
        allow_http: true,
        allow_writes: true,
        ..Default::default()
    };
    // S3Mock takes any key; a server that checks signatures needs its own.
    let field = |k: &str| s.get(k).cloned().unwrap_or_else(|| "octa".into());
    let keys = StaticKeys {
        access_key_id: field("key"),
        secret_access_key: field("secret"),
        token: None,
    };
    let p = build_provider(&conn, &ProviderCreds::S3(keys)).expect("connect");
    versions_round_trip(p.as_ref());
}

#[test]
fn azure_versions_round_trip() {
    let Some(s) = spec("OCTA_TEST_AZURE_VERSIONS_URL") else {
        println!("skipped: OCTA_TEST_AZURE_VERSIONS_URL not set");
        return;
    };
    assert_eq!(
        std::env::var("AZURE_STORAGE_USE_EMULATOR").as_deref(),
        Ok("true"),
        "the Azure versions test runs against Azurite only"
    );
    let conn = CloudConnection {
        id: "live-azure-versions".into(),
        name: "live azure versions".into(),
        kind: CloudKind::AzureBlob,
        account: Some("devstoreaccount1".into()),
        bucket: s["container"].clone(),
        allow_http: true,
        allow_writes: true,
        ..Default::default()
    };
    let key =
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
    let p = build_provider(
        &conn,
        &ProviderCreds::Azure(AzureCreds::AccessKey(key.into())),
    )
    .expect("connect");
    versions_round_trip(p.as_ref());
}
