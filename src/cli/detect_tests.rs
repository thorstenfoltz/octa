use crate::cli::{Action, Cli};
use clap::Parser;

fn detect(args: &[&str]) -> Result<Option<Action>, &'static str> {
    let mut argv = vec!["octa"];
    argv.extend_from_slice(args);
    Cli::try_parse_from(argv).unwrap().detect_action()
}

#[test]
fn a_flag_that_belongs_to_another_action_is_refused_not_ignored() {
    // Each of these used to run --head and drop the flag without a word.
    for extra in [
        &["--rules", "r.toml"][..],
        &["--mcp-read-only"],
        &["--mcp-tools", "core"],
        &["--mcp-without", "write"],
        &["--deep"],
        &["--fail-on", "rows:0.1"],
        &["--report-sample", "5"],
        &["--report-sections", "stats"],
        &["--sync-table", "a.b"],
        &["--sync-on", "id"],
        &["--api-path", "/x"],
        &["--partition-layout", "hive"],
        &["--no-recursive"],
        &["--shapes-exact"],
        &["--split-rows", "5"],
        &["--split-size", "1MB"],
        &["--hmac-env", "GCS_HMAC"],
        &["--versions"],
        &["--version-id", "v1"],
    ] {
        let mut args = vec!["--head", "f.csv"];
        args.extend_from_slice(extra);
        assert!(detect(&args).is_err(), "{extra:?} beside --head must error");
    }
}

#[test]
fn a_flag_without_any_action_is_refused_too() {
    for args in [
        &["--rules", "r.toml"][..],
        &["--mcp-read-only"],
        &["--deep"],
    ] {
        assert!(detect(args).is_err(), "{args:?} alone must error");
    }
}

#[test]
fn a_flag_beside_its_own_action_still_works() {
    assert!(matches!(
        detect(&["--mcp", "--mcp-read-only"]),
        Ok(Some(Action::Mcp))
    ));
    assert!(matches!(
        detect(&["--check", "f.csv", "--rules", "r.toml"]),
        Ok(Some(Action::Check { .. }))
    ));
    assert!(matches!(
        detect(&["--describe", "f.csv", "--deep"]),
        Ok(Some(Action::Describe { .. }))
    ));
    assert!(matches!(
        detect(&["f.csv", "--split-rows", "5", "--out-dir", "o"]),
        Ok(Some(Action::Partition { .. }))
    ));
    assert!(matches!(
        detect(&[
            "f.csv",
            "--partition-by",
            "c",
            "--split-rows",
            "5",
            "--out-dir",
            "o"
        ]),
        Ok(Some(Action::Partition { .. }))
    ));
}

#[test]
fn cloud_versions_flags_go_with_their_actions() {
    match detect(&["--cloud-ls", "s3://b/a.csv", "--versions"]) {
        Ok(Some(Action::CloudLs { versions: true, .. })) => {}
        other => panic!("{other:?}"),
    }
    assert!(detect(&["--cloud-ls", "s3://b/", "--versions", "--recursive"]).is_err());
    match detect(&[
        "--cloud-get",
        "s3://b/a.csv",
        "--out",
        "a.csv",
        "--version-id",
        "v1",
    ]) {
        Ok(Some(Action::CloudGet {
            version: Some(v), ..
        })) => assert_eq!(v, "v1"),
        other => panic!("{other:?}"),
    }
    match detect(&[
        "--cloud-copy",
        "s3://b/a.csv",
        "--to",
        "s3://b/a.csv",
        "--version-id",
        "v1",
    ]) {
        Ok(Some(Action::CloudTransfer {
            version: Some(_),
            move_it: false,
            ..
        })) => {}
        other => panic!("{other:?}"),
    }
    // Moving a version would delete the file it came from.
    assert!(
        detect(&[
            "--cloud-move",
            "s3://b/a.csv",
            "--to",
            "s3://b/x.csv",
            "--version-id",
            "v1"
        ])
        .is_err()
    );
}

#[test]
fn partition_workbook_rides_on_partition_by() {
    assert!(matches!(
        detect(&[
            "f.csv",
            "--partition-by",
            "c",
            "--partition-workbook",
            "o.xlsx"
        ]),
        Ok(Some(Action::Partition {
            workbook: Some(_),
            ..
        }))
    ));
    assert!(matches!(
        detect(&[
            "f.csv",
            "--partition-by",
            "c",
            "--partition-workbook",
            "o.xlsx",
            "--split-rows",
            "10"
        ]),
        Ok(Some(Action::Partition {
            workbook: Some(_),
            max_rows: Some(10),
            ..
        }))
    ));
    // Without --partition-by it is a stray modifier.
    assert!(
        detect(&[
            "f.csv",
            "--split-rows",
            "5",
            "--partition-workbook",
            "o.xlsx"
        ])
        .is_err()
    );
    // One .xlsx file: no folder, no other format, no size per file.
    for extra in [
        &["--out-dir", "d"][..],
        &["--partition-format", "csv"],
        &["--partition-layout", "hive"],
        &["--split-size", "5MB"],
    ] {
        let mut args = vec![
            "f.csv",
            "--partition-by",
            "c",
            "--partition-workbook",
            "o.xlsx",
        ];
        args.extend_from_slice(extra);
        assert!(detect(&args).is_err(), "{extra:?} was accepted");
    }
    assert!(
        detect(&[
            "f.csv",
            "--partition-by",
            "c",
            "--partition-workbook",
            "o.csv"
        ])
        .is_err()
    );
}

/// `--encoding` sets a text file's character set: a target without one
/// refuses it instead of dropping it.
#[test]
fn encoding_is_refused_for_a_target_without_a_character_set() {
    let refused: Result<(), &str> =
        Err("--encoding works with a CSV, TSV, text or fixed-width target");
    for out in ["o.json", "o.xlsx", "o.parquet", "o.md"] {
        assert_eq!(
            detect(&["--convert", "i.csv", out, "--encoding", "windows-1252"]).map(|_| ()),
            refused,
            "{out}"
        );
    }
    for out in ["o.csv", "o.tsv", "o.txt", "o.fwf"] {
        assert!(
            detect(&["--convert", "i.csv", out, "--encoding", "windows-1252"]).is_ok(),
            "{out}"
        );
    }
    assert_eq!(
        detect(&[
            "--convert",
            "i.csv",
            "-",
            "--to",
            "json",
            "--encoding",
            "utf-16le"
        ])
        .map(|_| ()),
        refused
    );
    assert_eq!(
        detect(&[
            "--batch-convert",
            "a.csv",
            "--out-dir",
            "d",
            "--to",
            "xlsx",
            "--encoding",
            "utf-16le"
        ])
        .map(|_| ()),
        refused
    );
    assert_eq!(
        detect(&[
            "--db-export",
            "main",
            "--db",
            "c",
            "--out-dir",
            "d",
            "--encoding",
            "utf-16le"
        ])
        .map(|_| ()),
        refused,
        "Parquet is the default"
    );
    assert!(
        detect(&[
            "--db-export",
            "main",
            "--db",
            "c",
            "--out-dir",
            "d",
            "--to",
            "csv",
            "--encoding",
            "utf-16le"
        ])
        .is_ok()
    );
}

#[test]
fn db_overview_needs_a_place() {
    let cli = Cli::try_parse_from(["octa", "--db-overview"]).unwrap();
    let err = cli.detect_action().unwrap_err().to_string();
    assert!(err.contains("--in-db"), "{err}");
}

#[test]
fn db_overview_takes_every_place_and_its_switches() {
    let cli = Cli::try_parse_from([
        "octa",
        "--db-overview",
        "--in-db",
        "shop",
        "--in-db",
        "warehouse/DB/RAW",
        "--yes",
        "--overview-columns",
    ])
    .unwrap();
    match cli.detect_action().unwrap() {
        Some(Action::DbOverview {
            places,
            yes,
            columns,
        }) => {
            assert_eq!(places, ["shop", "warehouse/DB/RAW"]);
            assert!(yes && columns);
        }
        other => panic!("unexpected action: {other:?}"),
    }
}

#[test]
fn the_overview_switches_alone_are_refused() {
    for args in [
        &["octa", "--schema", "a.csv", "--yes"][..],
        &["octa", "--schema", "a.csv", "--in-db", "shop"][..],
        &["octa", "--schema", "a.csv", "--overview-columns"][..],
    ] {
        let cli = Cli::try_parse_from(args).unwrap();
        assert!(cli.detect_action().is_err(), "{args:?} was accepted");
    }
}

#[test]
fn search_and_pii_map_take_every_kind_of_place() {
    let cli = Cli::try_parse_from([
        "octa",
        "--search",
        "ada",
        "--search-mode",
        "wildcard",
        "--in-db",
        "shop",
        "--in-cloud",
        "s3://b/data/",
        "--in-folder",
        "/srv/files",
        "--recursive",
        "--yes",
    ])
    .unwrap();
    match cli.detect_action().unwrap() {
        Some(Action::SearchSources { find, places }) => {
            assert_eq!(find.text, "ada");
            assert_eq!(find.mode, octa::data::SearchMode::Wildcard);
            assert_eq!(places.db, ["shop"]);
            assert_eq!(places.cloud, ["s3://b/data/"]);
            assert_eq!(places.folders, [std::path::PathBuf::from("/srv/files")]);
            assert!(places.recursive && places.yes);
        }
        other => panic!("unexpected action: {other:?}"),
    }
    let cli = Cli::try_parse_from([
        "octa",
        "--pii-map",
        "--in-folder",
        "/srv",
        "--pii-sample",
        "50",
    ])
    .unwrap();
    match cli.detect_action().unwrap() {
        Some(Action::PiiMap { sample, places }) => {
            assert_eq!(sample, Some(50));
            assert!(!places.yes && places.db.is_empty());
        }
        other => panic!("unexpected action: {other:?}"),
    }
}

#[test]
fn search_and_pii_map_need_a_place() {
    for args in [&["octa", "--search", "ada"][..], &["octa", "--pii-map"][..]] {
        let err = Cli::try_parse_from(args)
            .unwrap()
            .detect_action()
            .unwrap_err()
            .to_string();
        assert!(err.contains("--in-folder"), "{args:?}: {err}");
    }
}

#[test]
fn the_place_switches_alone_are_refused() {
    for args in [
        &[
            "octa",
            "--db-overview",
            "--in-db",
            "shop",
            "--in-folder",
            "/srv",
        ][..],
        &[
            "octa",
            "--db-overview",
            "--in-db",
            "shop",
            "--search-mode",
            "regex",
        ][..],
        &["octa", "--schema", "a.csv", "--in-cloud", "s3://b/"][..],
    ] {
        let cli = Cli::try_parse_from(args).unwrap();
        assert!(cli.detect_action().is_err(), "{args:?} was accepted");
    }
}

/// `--table` was read by six actions and dropped by every other without a
/// word, `--head` included. The four that show a file read it now and the
/// rest refuse it; `--table-a` / `--table-b` are refused outside their three.
#[test]
fn table_names_one_table_for_the_actions_that_take_it_and_is_refused_elsewhere() {
    for flag in ["--schema", "--head", "--tail", "--sample"] {
        let table = match detect(&[flag, "f.h5", "--table", "/a/b"]) {
            Ok(Some(
                Action::Schema { table, .. }
                | Action::Head { table, .. }
                | Action::Tail { table, .. }
                | Action::Sample { table, .. },
            )) => table,
            other => panic!("{flag}: {other:?}"),
        };
        assert_eq!(table.as_deref(), Some("/a/b"), "{flag}");
    }
    assert!(detect(&["--describe", "a.db", "--table", "t"]).is_ok());
    assert!(detect(&["--compare-schemas", "a.db", "b.db", "--table-a", "t"]).is_ok());
    let err = detect(&["--convert", "a.db", "b.csv", "--table", "t"]).unwrap_err();
    assert!(err.starts_with("--table works with"), "{err}");
    assert!(detect(&["--head", "f.h5", "--table-a", "t"]).is_err());
    assert!(detect(&["--dedupe", "f.csv", "--table-b", "t"]).is_err());
}
