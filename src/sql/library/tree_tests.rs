use super::*;

fn listing(rels: &[&str]) -> Vec<TreeFile> {
    rels.iter().map(|r| TreeFile::new(*r)).collect()
}

fn readable(rel: &str) -> bool {
    [".csv", ".parquet", ".xlsx", ".json", ".jsonl"]
        .iter()
        .any(|e| rel.ends_with(e))
}

fn part(rel: &str) -> bool {
    [".csv", ".parquet", ".jsonl"]
        .iter()
        .any(|e| rel.ends_with(e))
}

fn run(rels: &[&str], mode: Subfolders) -> (Vec<TreeFile>, Plan) {
    let files = listing(rels);
    let plan = plan(&files, mode, &readable, &part);
    (files, plan)
}

/// `schema.name` (or `name`) of every table, in order.
fn names(plan: &Plan) -> Vec<String> {
    plan.tables
        .iter()
        .map(|t| match &t.schema {
            Some(s) => format!("{s}.{}", t.name),
            None => t.name.clone(),
        })
        .collect()
}

fn rels_of(files: &[TreeFile], source: &Source) -> Vec<String> {
    match source {
        Source::File(i) => vec![files[*i].rel.clone()],
        Source::Union { files: idx, .. } => idx.iter().map(|&i| files[i].rel.clone()).collect(),
        Source::Lake { folder, .. } => vec![format!("<lake {folder}>")],
    }
}

const TREE: &[&str] = &[
    "customers.csv",
    "crm/contacts.csv",
    "crm/leads.csv",
    "finance/2026/invoices.xlsx",
    "notes.txt",
];

#[test]
fn left_out_takes_only_the_files_at_the_top() {
    let (_, plan) = run(TREE, Subfolders::Off);
    assert_eq!(names(&plan), ["customers"]);
}

#[test]
fn each_file_is_a_table_with_its_folder_as_the_schema() {
    let (_, plan) = run(TREE, Subfolders::Files);
    assert_eq!(
        names(&plan),
        [
            "customers",
            "crm.contacts",
            "crm.leads",
            "finance_2026.invoices"
        ]
    );
}

#[test]
fn two_folders_that_read_alike_get_their_own_schemas() {
    let (_, plan) = run(&["a-b/x.csv", "a_b/x.csv"], Subfolders::Files);
    assert_eq!(names(&plan), ["a_b.x", "a_b_2.x"]);
}

#[test]
fn each_folder_is_a_table_of_its_parts_with_folder_keys_as_columns() {
    let (files, plan) = run(
        &[
            "orders/year=2026/month=10/part-1.parquet",
            "orders/year=2026/month=11/part-1.parquet",
            "orders/_SUCCESS",
            "orders/README.md",
            "customers/part-0.parquet",
        ],
        Subfolders::Folders,
    );
    assert_eq!(names(&plan), ["customers", "orders"]);
    assert_eq!(plan.tables[1].skipped, 2, "_SUCCESS and README.md");
    assert_eq!(plan.tables[0].skipped, 0);
    let Source::Union {
        files: idx,
        columns,
    } = &plan.tables[1].source
    else {
        panic!("orders is not a union");
    };
    assert_eq!(idx.len(), 2);
    assert_eq!(
        columns[1],
        [
            ("year".to_string(), "2026".to_string()),
            ("month".to_string(), "11".to_string())
        ]
    );
    assert_eq!(
        rels_of(&files, &plan.tables[0].source),
        ["customers/part-0.parquet"]
    );
}

#[test]
fn a_folder_and_a_file_of_one_name_leave_the_folder_its_name() {
    let (_, plan) = run(&["orders.csv", "orders/p.parquet"], Subfolders::Folders);
    assert_eq!(names(&plan), ["orders", "orders_2"]);
    assert!(matches!(plan.tables[0].source, Source::Union { .. }));
    assert!(matches!(plan.tables[1].source, Source::File(_)));
}

#[test]
fn an_empty_folder_makes_no_table() {
    let (_, plan) = run(&["empty/_SUCCESS", "x.csv"], Subfolders::Folders);
    assert_eq!(names(&plan), ["x"]);
}

#[test]
fn a_delta_folder_is_one_table_not_its_parts() {
    let (_, plan) = run(
        &[
            "orders/_delta_log/00000000000000000000.json",
            "orders/part-0.parquet",
            "orders/year=2026/part-1.parquet",
            "plain/p.parquet",
        ],
        Subfolders::Folders,
    );
    assert_eq!(names(&plan), ["orders", "plain"]);
    assert_eq!(
        plan.tables[0].source,
        Source::Lake {
            kind: Lake::Delta,
            folder: "orders".into()
        }
    );
    assert_eq!(
        plan.tables[0].skipped, 0,
        "a table's own parts are not skipped files"
    );
}

#[test]
fn other_choices_leave_a_table_format_folder_out() {
    let rels = &[
        "lake/_delta_log/0.json",
        "lake/part-0.parquet",
        "x.csv",
        "sub/x.csv",
    ];
    for mode in [Subfolders::Files, Subfolders::Names, Subfolders::Off] {
        let (files, plan) = run(rels, mode);
        let read: Vec<String> = plan
            .tables
            .iter()
            .flat_map(|t| rels_of(&files, &t.source))
            .collect();
        assert!(
            !read.iter().any(|r| r.starts_with("lake/")),
            "{mode:?} read a part of the Delta table: {read:?}"
        );
        assert_eq!(plan.lakes_left_out, ["lake"], "{mode:?}");
    }
}

#[test]
fn a_folder_named_metadata_is_not_an_iceberg_table() {
    let (_, plan) = run(&["raw/metadata/info.csv"], Subfolders::Files);
    assert_eq!(names(&plan), ["raw_metadata.info"]);
    let (_, plan) = run(
        &["t/metadata/v1.metadata.json", "t/data/0.parquet"],
        Subfolders::Folders,
    );
    assert_eq!(
        plan.tables[0].source,
        Source::Lake {
            kind: Lake::Iceberg,
            folder: "t".into()
        }
    );
}

#[test]
fn files_of_one_name_are_one_table_with_their_folder() {
    let (files, plan) = run(
        &[
            "orders.csv",
            "2026-11-01/orders.csv",
            "2026-11-02/Orders.parquet",
            "2026-11-01/refunds.csv",
        ],
        Subfolders::Names,
    );
    assert_eq!(names(&plan), ["orders", "refunds"]);
    let Source::Union {
        files: idx,
        columns,
    } = &plan.tables[0].source
    else {
        panic!("orders is not a union");
    };
    let folders: Vec<&str> = columns.iter().map(|c| c[0].1.as_str()).collect();
    assert_eq!(folders, ["", "2026-11-01", "2026-11-02"]);
    assert!(columns.iter().all(|c| c[0].0 == "folder"));
    assert_eq!(idx.len(), 3);
    assert_eq!(
        rels_of(&files, &plan.tables[1].source),
        ["2026-11-01/refunds.csv"]
    );
}

#[test]
fn the_folder_is_one_table_of_all_its_parts() {
    let (_, plan) = run(
        &["year=2025/a.parquet", "year=2026/b.parquet", "_SUCCESS"],
        Subfolders::OneTable,
    );
    assert_eq!(plan.tables.len(), 1);
    assert_eq!(plan.tables[0].name, "");
    assert_eq!(plan.tables[0].skipped, 1);
    let Source::Union { columns, .. } = &plan.tables[0].source else {
        panic!("not a union");
    };
    assert_eq!(columns[0], [("year".to_string(), "2025".to_string())]);
}

#[test]
fn the_folder_is_one_table_when_it_is_a_delta_table() {
    let (_, plan) = run(
        &["_delta_log/0.json", "part-0.parquet"],
        Subfolders::OneTable,
    );
    assert_eq!(
        plan.tables,
        [Planned {
            schema: None,
            name: String::new(),
            source: Source::Lake {
                kind: Lake::Delta,
                folder: String::new()
            },
            skipped: 0,
        }]
    );
}

#[test]
fn any_other_choice_on_a_table_format_folder_is_refused() {
    for mode in [
        Subfolders::Off,
        Subfolders::Files,
        Subfolders::Folders,
        Subfolders::Names,
    ] {
        let (_, plan) = run(&["_versions/1.manifest", "data/x.lance"], mode);
        assert_eq!(plan.refused, Some(Lake::Lance), "{mode:?}");
        assert!(plan.tables.is_empty(), "{mode:?}");
    }
}

#[test]
fn a_new_commit_changes_the_stamp() {
    let mut files = vec![
        TreeFile {
            rel: "t/_delta_log/00000000000000000000.json".into(),
            stamp: Some("a".into()),
        },
        TreeFile {
            rel: "t/part-0.parquet".into(),
            stamp: Some("z".into()),
        },
    ];
    let before = lake_stamp(&files, "t", Lake::Delta).unwrap();
    files.push(TreeFile {
        rel: "t/_delta_log/00000000000000000001.json".into(),
        stamp: Some("b".into()),
    });
    let after = lake_stamp(&files, "t", Lake::Delta).unwrap();
    assert_ne!(before, after);
    assert!(lake_stamp(&listing(&["t/_delta_log/0.json"]), "t", Lake::Delta).is_none());
}

#[test]
fn members_list_the_tables_as_a_query_writes_them() {
    let (_, plan) = run(TREE, Subfolders::Files);
    let m = members(&plan);
    assert_eq!(m[0].schema, None);
    assert_eq!(m[1].schema.as_deref(), Some("crm"));
    assert_eq!(m[1].name, "contacts");
}

#[test]
fn a_lance_folder_is_named_without_its_extension() {
    let (_, plan) = run(
        &[
            "events.lance/_versions/1.manifest",
            "events.lance/data/a.lance",
        ],
        Subfolders::Folders,
    );
    assert_eq!(names(&plan), ["events"]);
}

#[test]
fn a_folder_named_main_does_not_share_the_top_files_schema() {
    let (_, plan) = run(&["x.csv", "main/x.csv"], Subfolders::Files);
    assert_eq!(names(&plan), ["x", "main_2.x"]);
}
