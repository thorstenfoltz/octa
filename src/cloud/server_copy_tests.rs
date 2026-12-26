use super::*;

#[test]
fn a_rewrite_address_encodes_every_name_and_carries_the_token() {
    assert_eq!(
        gcs_rewrite_url("from", "a/b c.csv", "to", "x/ä.csv", None),
        "https://storage.googleapis.com/storage/v1/b/from/o/a%2Fb%20c.csv/rewriteTo/b/to/o/x%2F%C3%A4.csv"
    );
    assert!(gcs_rewrite_url("f", "a", "t", "b", Some("t+1")).ends_with("?rewriteToken=t%2B1"));
}

/// Microsoft's SharedKey layout: verb, eleven empty lines (no body, so no
/// Content-Length either), the x-ms- headers in order, the resource.
#[test]
fn a_shared_key_text_has_the_verb_the_headers_and_the_resource() {
    let text = shared_key_text(
        "PUT",
        "acc",
        "/data/a.csv",
        &[
            (
                "x-ms-copy-source",
                "https://acc.blob.core.windows.net/other/a.csv",
            ),
            ("x-ms-date", "Mon, 21 Dec 2026 10:00:00 GMT"),
            ("x-ms-version", "2021-08-06"),
        ],
    );
    assert_eq!(
        text,
        "PUT\n\n\n\n\n\n\n\n\n\n\n\n\
         x-ms-copy-source:https://acc.blob.core.windows.net/other/a.csv\n\
         x-ms-date:Mon, 21 Dec 2026 10:00:00 GMT\n\
         x-ms-version:2021-08-06\n\
         /acc/data/a.csv"
    );
}

#[test]
fn a_service_is_the_kind_and_endpoint_and_for_azure_the_account() {
    assert_eq!(service("S3||||a", 2), service("S3||||b", 2));
    assert_ne!(
        service("S3||||a", 2),
        service("S3|http://minio:9000|||a", 2)
    );
    assert_ne!(
        service("Azure||acc1||data", 3),
        service("Azure||acc2||data", 3)
    );
}

/// Two in-memory stores have no provider behind them: nothing to ask.
#[test]
fn stores_without_a_provider_copy_nothing_here() {
    let a = crate::cloud::ObjectStoreProvider::new(std::sync::Arc::new(
        object_store::memory::InMemory::new(),
    ));
    let b = crate::cloud::ObjectStoreProvider::new(std::sync::Arc::new(
        object_store::memory::InMemory::new(),
    ));
    assert!(copy_on_provider(&a, "x", &b, "y", 1).is_none());
}
