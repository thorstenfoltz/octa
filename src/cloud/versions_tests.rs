use super::*;

#[test]
fn canonical_query_sorts_and_encodes() {
    let q = canonical_query(&[
        ("prefix", "dir/a b+c.csv".into()),
        ("versions", String::new()),
        ("key-marker", "k~1".into()),
    ]);
    assert_eq!(q, "key-marker=k~1&prefix=dir%2Fa%20b%2Bc.csv&versions=");
}

#[test]
fn s3_base_follows_object_store() {
    assert_eq!(
        s3_base(None, false, "b", "eu-west-1"),
        "https://s3.eu-west-1.amazonaws.com/b"
    );
    assert_eq!(
        s3_base(None, true, "b", "eu-west-1"),
        "https://b.s3.eu-west-1.amazonaws.com"
    );
    assert_eq!(
        s3_base(Some("http://127.0.0.1:9090/"), false, "b", "us-east-1"),
        "http://127.0.0.1:9090/b"
    );
    assert_eq!(
        s3_base(Some("https://b.s3.example.com"), true, "b", "x"),
        "https://b.s3.example.com"
    );
}

#[test]
fn s3_target_reads_the_builder() {
    let b = AmazonS3Builder::new()
        .with_bucket_name("bk")
        .with_region("eu-central-1")
        .with_endpoint("http://localhost:9090")
        .with_virtual_hosted_style_request(false);
    assert_eq!(
        s3_target(&b),
        ("http://localhost:9090/bk".into(), "eu-central-1".into())
    );
}

#[test]
fn azure_target_reads_the_builder() {
    let b = MicrosoftAzureBuilder::new()
        .with_account("acct")
        .with_container_name("c")
        .with_access_key("a2V5");
    assert_eq!(
        azure_target(&b),
        (
            "https://acct.blob.core.windows.net/c".into(),
            "acct".into(),
            Some("a2V5".into())
        )
    );
    // The emulator: path-style address, its own key when none was given.
    let b = MicrosoftAzureBuilder::new()
        .with_container_name("c")
        .with_use_emulator(true);
    let (base, account, key) = azure_target(&b);
    assert!(base.ends_with("/devstoreaccount1/c"), "{base}");
    assert_eq!(account, "devstoreaccount1");
    assert_eq!(key.as_deref(), Some(EMULATOR_KEY));
}

/// The string to sign is built from Microsoft's documented layout (verb,
/// eleven empty standard headers, `x-ms-` headers, `/account/path` and the
/// sorted parameters with their raw values); the expected value was worked
/// out by a separate HMAC over that layout, so a drift in the layout fails.
#[test]
fn azure_shared_key_signs_the_documented_layout() {
    let sig = azure_shared_key(
        EMULATOR_KEY,
        "devstoreaccount1",
        "/devstoreaccount1/octa",
        &[
            ("restype", "container".into()),
            ("comp", "list".into()),
            ("include", "versions".into()),
            ("prefix", "dir/a b.csv".into()),
        ],
        "Tue, 01 Dec 2026 10:00:00 GMT",
    )
    .unwrap();
    assert_eq!(sig, "t6Dld1iEjCge3YFNqKuqgwHsmvpK4/L3/QZ5nw/AnjU=");
}

const S3_PAGE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListVersionsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>bk</Name><Prefix>a.csv</Prefix>
  <IsTruncated>true</IsTruncated>
  <NextKeyMarker>a.csv</NextKeyMarker>
  <NextVersionIdMarker>v1</NextVersionIdMarker>
  <Version><Key>a.csv</Key><VersionId>v3</VersionId><IsLatest>true</IsLatest>
    <LastModified>2026-11-30T10:00:00.000Z</LastModified><Size>12</Size></Version>
  <DeleteMarker><Key>a.csv</Key><VersionId>dm</VersionId><IsLatest>false</IsLatest>
    <LastModified>2026-11-29T10:00:00.000Z</LastModified></DeleteMarker>
  <Version><Key>a.csv</Key><VersionId>v1</VersionId><IsLatest>false</IsLatest>
    <LastModified>2026-11-28T10:00:00.000Z</LastModified><Size>9</Size></Version>
  <Version><Key>a.csv.bak</Key><VersionId>x</VersionId><IsLatest>true</IsLatest>
    <LastModified>2026-11-28T10:00:00.000Z</LastModified><Size>1</Size></Version>
</ListVersionsResult>"#;

#[test]
fn s3_listing_keeps_only_the_key_and_skips_delete_markers() {
    let (v, next) = parse_s3_versions(S3_PAGE, "a.csv").unwrap();
    let ids: Vec<&str> = v.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["v3", "v1"]);
    assert!(v[0].is_latest && !v[1].is_latest);
    assert_eq!(v[0].size, Some(12));
    assert_eq!(
        v[1].modified.unwrap().to_rfc3339(),
        "2026-11-28T10:00:00+00:00"
    );
    assert_eq!(next, Some(("a.csv".into(), "v1".into())));
}

#[test]
fn s3_listing_stops_once_the_next_page_is_another_key() {
    let other = S3_PAGE.replace(
        "<NextKeyMarker>a.csv</NextKeyMarker>",
        "<NextKeyMarker>a.csv.bak</NextKeyMarker>",
    );
    assert_eq!(parse_s3_versions(&other, "a.csv").unwrap().1, None);
    assert!(parse_s3_versions("<Error/>", "a.csv").is_err());
    // S3Mock's root name.
    let mock = S3_PAGE.replace("ListVersionsResult", "ListBucketResult");
    assert_eq!(parse_s3_versions(&mock, "a.csv").unwrap().0.len(), 2);
}

const AZURE_PAGE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<EnumerationResults ServiceEndpoint="http://127.0.0.1:10000/devstoreaccount1" ContainerName="c">
  <Prefix>a.csv</Prefix>
  <Blobs>
    <Blob><Name>a.csv</Name><VersionId>2026-11-28T10:00:00.0000000Z</VersionId>
      <Properties><Last-Modified>Sat, 28 Nov 2026 10:00:00 GMT</Last-Modified>
      <Content-Length>9</Content-Length></Properties></Blob>
    <Blob><Name>a.csv</Name><VersionId>2026-11-30T10:00:00.0000000Z</VersionId>
      <IsCurrentVersion>true</IsCurrentVersion>
      <Properties><Last-Modified>Mon, 30 Nov 2026 10:00:00 GMT</Last-Modified>
      <Content-Length>12</Content-Length></Properties></Blob>
    <Blob><Name>a.csv.bak</Name><VersionId>x</VersionId><Properties/></Blob>
  </Blobs>
  <NextMarker>m2</NextMarker>
</EnumerationResults>"#;

#[test]
fn azure_listing_keeps_only_the_key() {
    let (v, next) = parse_azure_versions(AZURE_PAGE, "a.csv").unwrap();
    assert_eq!(v.len(), 2);
    assert!(!v[0].is_latest && v[1].is_latest);
    assert_eq!(v[1].size, Some(12));
    assert_eq!(
        v[0].modified.unwrap().to_rfc3339(),
        "2026-11-28T10:00:00+00:00"
    );
    assert_eq!(next.as_deref(), Some("m2"));
    let last = AZURE_PAGE.replace("<NextMarker>m2</NextMarker>", "<NextMarker />");
    assert_eq!(parse_azure_versions(&last, "a.csv").unwrap().1, None);
}

#[test]
fn gcs_listing_marks_the_live_generation() {
    let json = r#"{"items":[
        {"name":"a.csv","generation":"1700","size":"9","updated":"2026-11-28T10:00:00Z","timeDeleted":"2026-11-30T10:00:00Z"},
        {"name":"a.csv","generation":"1800","size":"12","updated":"2026-11-30T10:00:00Z"},
        {"name":"a.csv.bak","generation":"1","size":"1","updated":"2026-11-30T10:00:00Z"}
    ],"nextPageToken":"t2"}"#;
    let (v, next) = parse_gcs_versions(json, "a.csv").unwrap();
    assert_eq!(v.len(), 2);
    assert!(!v[0].is_latest && v[1].is_latest);
    assert_eq!(v[1].id, "1800");
    assert_eq!(v[0].size, Some(9));
    assert_eq!(next.as_deref(), Some("t2"));
    assert_eq!(parse_gcs_versions("{}", "a.csv").unwrap(), (vec![], None));
}

#[test]
fn newest_first_puts_today_on_top() {
    let at = |d: &str| Some(format!("2026-11-{d}T10:00:00Z").parse().unwrap());
    let v = |id: &str, m, latest| ObjectVersion {
        id: id.into(),
        modified: m,
        size: None,
        is_latest: latest,
    };
    let sorted = newest_first(vec![
        v("old", at("01"), false),
        v("now", at("30"), true),
        v("mid", at("15"), false),
    ]);
    let ids: Vec<&str> = sorted.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["now", "mid", "old"]);
}

#[test]
fn stores_without_versions_say_so() {
    let p = crate::cloud::ObjectStoreProvider::new(std::sync::Arc::new(
        object_store::memory::InMemory::new(),
    ));
    use crate::cloud::CloudProvider;
    assert_eq!(p.versions("a").unwrap_err().to_string(), NO_VERSIONS);
    assert_eq!(
        p.get_version("a", "1").unwrap_err().to_string(),
        NO_VERSIONS
    );
}

#[test]
fn copy_version_refuses_a_folder_and_a_store_without_versions() {
    let p = crate::cloud::ObjectStoreProvider::new(std::sync::Arc::new(
        object_store::memory::InMemory::new(),
    ));
    let err = copy_version(&p, "dir/", "1", &p, "x")
        .unwrap_err()
        .to_string();
    assert!(err.contains("folder"), "{err}");
    let err = copy_version(&p, "a.csv", "1", &p, "a.csv")
        .unwrap_err()
        .to_string();
    assert_eq!(err, NO_VERSIONS);
}
