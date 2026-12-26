use super::*;

#[test]
fn the_parts_cover_every_byte_once() {
    assert_eq!(part_ranges(10, 4), [(0, 3), (4, 7), (8, 9)]);
    assert_eq!(part_ranges(8, 4), [(0, 3), (4, 7)]);
    let size = 12 * 1024 * 1024 * 1024 + 7;
    let ranges = part_ranges(size, part_size(size));
    assert_eq!(ranges.first().unwrap().0, 0);
    assert_eq!(ranges.last().unwrap().1, size - 1);
    assert!(ranges.windows(2).all(|w| w[1].0 == w[0].1 + 1));
}

/// S3 takes at most 10,000 parts of at most 5 GiB each.
#[test]
fn a_huge_object_stays_within_the_part_limits() {
    let size = 48 * 1024u64.pow(4); // 48 TiB, beyond any real object
    let part = part_size(size);
    assert!(part_ranges(size, part).len() as u64 <= MAX_PARTS);
    assert!(part <= SINGLE_COPY_MAX);
    assert_eq!(part_size(6 * 1024 * 1024 * 1024), PART);
}

#[test]
fn answers_are_read_as_written() {
    let init = r#"<?xml version="1.0"?><InitiateMultipartUploadResult><Bucket>b</Bucket><Key>k</Key><UploadId>abc.123</UploadId></InitiateMultipartUploadResult>"#;
    assert_eq!(tag(init, "UploadId"), Some("abc.123"));
    let part = r#"<CopyPartResult><LastModified>x</LastModified><ETag>&quot;9b2c&quot;</ETag></CopyPartResult>"#;
    assert_eq!(tag(part, "ETag"), Some("&quot;9b2c&quot;"));
    assert_eq!(tag("<Error><Code>X</Code></Error>", "ETag"), None);
}

#[test]
fn a_key_keeps_its_slashes_and_encodes_the_rest() {
    assert_eq!(encode_key("data/a b+c.csv"), "data/a%20b%2Bc.csv");
    assert_eq!(encode_key("ä/x"), "%C3%A4/x");
}

/// Against a real S3 server (any that copies parts; MinIO checks the
/// signatures too): a 12 MiB object copied in 5 MiB parts, two at a time,
/// arrives byte for byte. Skipped without `OCTA_TEST_S3_VERSIONS_URL`, the
/// spec `tests/storage_live_tests.rs` describes.
#[test]
fn a_big_object_is_copied_in_parts_on_a_real_server() {
    use crate::cloud::{CloudConnection, CloudKind, CloudProvider, StaticKeys};
    let Ok(spec) = std::env::var("OCTA_TEST_S3_VERSIONS_URL") else {
        println!("skipped: OCTA_TEST_S3_VERSIONS_URL not set");
        return;
    };
    let s: std::collections::HashMap<&str, &str> = spec
        .split(';')
        .filter_map(|kv| kv.split_once('='))
        .collect();
    let conn = CloudConnection {
        kind: CloudKind::S3,
        bucket: s["bucket"].into(),
        endpoint: Some(s["endpoint"].into()),
        region: Some("us-east-1".into()),
        force_path_style: true,
        allow_http: true,
        ..Default::default()
    };
    let field = |k: &str| s.get(k).copied().unwrap_or("octa").to_string();
    let keys = StaticKeys {
        access_key_id: field("key"),
        secret_access_key: field("secret"),
        token: None,
    };
    let p = crate::cloud::s3::build_s3_provider(&conn, Some(&keys)).expect("connect");
    let bytes: Vec<u8> = (0..12 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let (from, to) = ("octa-part-copy/src.bin", "octa-part-copy/dst ä.bin");
    p.put(from, bytes.clone()).unwrap();
    let target = p.s3_target().expect("a signed S3 bucket");
    copy(
        &target,
        target.bucket,
        from,
        to,
        bytes.len() as u64,
        5 * 1024 * 1024,
        2,
    )
    .expect("part copy");
    assert!(
        p.get(to).unwrap() == bytes,
        "the copy differs from its source"
    );
    p.delete(from).unwrap();
    p.delete(to).unwrap();
}
