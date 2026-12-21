use super::*;
use crate::cloud::{CloudConnection, CloudKind, ProviderCreds, parse_cloud_url};
use crate::reference::test_server::{ok, serve, serve_with, status};

#[test]
fn a_dataset_is_read_from_its_id_its_web_address_or_an_hf_address() {
    for (typed, want) in [
        ("nyu-mll/glue", Some("nyu-mll/glue")),
        (
            " https://huggingface.co/datasets/nyu-mll/glue/ ",
            Some("nyu-mll/glue"),
        ),
        (
            "https://huggingface.co/datasets/nyu-mll/glue/tree/v1.0/cola",
            Some("nyu-mll/glue@v1.0"),
        ),
        (
            "hf://datasets/nyu-mll/glue@dev/cola/train.parquet",
            Some("nyu-mll/glue@dev"),
        ),
        ("nyu-mll/glue@main", Some("nyu-mll/glue")),
        ("glue", None),
        ("https://example.com/glue", None),
    ] {
        assert_eq!(parse_dataset(typed).as_deref(), want, "{typed}");
    }
}

#[test]
fn a_revision_with_slashes_survives_as_one_segment() {
    let bucket = with_revision("o/n", Some("refs/convert/parquet"));
    assert_eq!(bucket, "o/n@refs%2Fconvert%2Fparquet");
    assert_eq!(
        split_dataset(&bucket),
        ("o/n".to_string(), "refs/convert/parquet".to_string())
    );
    assert_eq!(split_dataset("o/n@~parquet").1, "refs/convert/parquet");
    assert_eq!(split_dataset("o/n").1, "main");
}

#[test]
fn an_hf_address_parses_and_is_written_back_the_same_way() {
    let loc = parse_cloud_url("hf://datasets/o/n@dev/data/train.csv").unwrap();
    assert_eq!(loc.kind, CloudKind::HuggingFace);
    assert_eq!(loc.bucket, "o/n@dev");
    assert_eq!(loc.key, "data/train.csv");
    assert_eq!(
        loc.url_for(&loc.key),
        "hf://datasets/o/n@dev/data/train.csv"
    );
    let main = parse_cloud_url("hf://datasets/o/n@main/x.csv").unwrap();
    assert_eq!(main.bucket, "o/n", "@main is the default and not kept");
    // Models and spaces are not read, and a dataset needs both parts.
    assert!(parse_cloud_url("hf://models/o/n/x").is_none());
    assert!(parse_cloud_url("hf://datasets/o").is_none());
}

#[test]
fn the_next_page_comes_from_the_link_header() {
    assert_eq!(
        next_page(Some(
            "<https://huggingface.co/api/datasets/o/n/tree/main?cursor=abc>; rel=\"next\""
        ))
        .as_deref(),
        Some("https://huggingface.co/api/datasets/o/n/tree/main?cursor=abc")
    );
    assert_eq!(next_page(Some("<x>; rel=\"prev\"")), None);
    assert_eq!(next_page(None), None);
}

fn provider(base: &str, bucket: &str, token: Option<&str>) -> HuggingFaceProvider {
    let conn = CloudConnection {
        kind: CloudKind::HuggingFace,
        bucket: bucket.into(),
        endpoint: Some(base.into()),
        ..Default::default()
    };
    let creds = match token {
        Some(t) => ProviderCreds::Password(t.into()),
        None => ProviderCreds::Ambient,
    };
    build_huggingface_provider(&conn, &creds).unwrap()
}

#[test]
fn a_listing_follows_every_page_and_reads_folders_and_lfs_sizes() {
    let (base, seen) = serve_with(|base| {
        let page1 = br#"[{"type":"directory","oid":"a","size":0,"path":"data/sub"},{"type":"file","oid":"b","size":12,"path":"data/a.csv"}]"#;
        let page2 = br#"[{"type":"file","oid":"c","size":135,"path":"data/big.parquet","lfs":{"oid":"d","size":4096,"pointerSize":135}}]"#;
        vec![
            ok(
                page1,
                &format!(
                    "Link: <{base}/api/datasets/o/n/tree/main/data?recursive=false&cursor=2>; rel=\"next\"\r\n"
                ),
            ),
            ok(page2, ""),
        ]
    });
    let entries = provider(&base, "o/n", None).list("data/").unwrap();
    let heads = seen.join().unwrap();
    assert!(
        heads[0].starts_with("GET /api/datasets/o/n/tree/main/data?recursive=false"),
        "{heads:?}"
    );
    assert!(heads[1].contains("cursor=2"), "{heads:?}");
    assert!(
        heads
            .iter()
            .all(|h| !h.to_lowercase().contains("authorization")),
        "no token, no header: {heads:?}"
    );
    let summary: Vec<(&str, bool, Option<u64>)> = entries
        .iter()
        .map(|e| (e.key.as_str(), e.is_prefix, e.size))
        .collect();
    assert_eq!(
        summary,
        [
            ("data/sub/", true, None),
            ("data/a.csv", false, Some(12)),
            ("data/big.parquet", false, Some(4096)),
        ]
    );
    assert_eq!(entries[2].name, "big.parquet");
}

#[test]
fn a_file_downloads_from_resolve_with_the_token_and_an_encoded_revision() {
    let (base, seen) = serve(vec![ok(b"id,x\n1,2\n", "")]);
    let p = provider(&base, "o/n@refs%2Fconvert%2Fparquet", Some("hf_secret"));
    let bytes = p.get("default/train/0000.parquet").unwrap();
    assert_eq!(bytes, b"id,x\n1,2\n");
    let head = &seen.join().unwrap()[0];
    assert!(
        head.starts_with(
            "GET /datasets/o/n/resolve/refs%2Fconvert%2Fparquet/default/train/0000.parquet "
        ),
        "{head}"
    );
    assert!(head.contains("Bearer hf_secret"), "{head}");
}

#[test]
fn a_refusal_says_what_a_token_would_change() {
    let (base, _seen) = serve(vec![status(401), status(404)]);
    let p = provider(&base, "o/private", None);
    let e = format!("{:#}", p.list("").unwrap_err());
    assert!(e.contains("token"), "{e}");
    let e = format!("{:#}", p.list("").unwrap_err());
    assert!(e.contains("no dataset o/private"), "{e}");
}

#[test]
fn every_write_is_refused_in_words() {
    let p = provider("http://127.0.0.1:9", "o/n", None);
    for e in [
        p.put("a", vec![]).unwrap_err(),
        p.delete("a").unwrap_err(),
        p.copy("a", "b").unwrap_err(),
        p.put_streaming("a").err().unwrap(),
    ] {
        assert!(format!("{e:#}").contains("does not change them"), "{e:#}");
    }
    assert!(!CloudKind::HuggingFace.writable());
}

/// Both came from a listing, which the server writes: a name that climbs out of
/// the dataset, and a next page on another host that got the token too.
#[test]
fn a_listing_cannot_send_the_token_elsewhere() {
    let p = provider("http://127.0.0.1:9", "o/n", Some("hf_secret"));
    for key in ["x/../../../../other/n/resolve/main/a.csv", "./a.csv"] {
        let e = format!("{:#}", p.get(key).unwrap_err());
        assert!(e.contains("cannot be named"), "{key}: {e}");
    }
    let (other, other_seen) = serve(vec![ok(b"[]", "")]);
    let link = format!("Link: <{other}/next>; rel=\"next\"\r\n");
    let (base, _seen) = serve(vec![ok(b"[]", &link)]);
    provider(&base, "o/n", Some("hf_secret")).list("").unwrap();
    let head = &other_seen.join().unwrap()[0];
    assert!(!head.contains("hf_secret"), "{head}");
}
