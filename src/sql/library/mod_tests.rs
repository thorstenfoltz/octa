use super::*;

fn db(catalog: Option<&str>, schema: Option<&str>, table: Option<&str>) -> Library {
    Library::new(
        "sales",
        LibrarySource::Db {
            connection: "db-1".into(),
            catalog: catalog.map(str::to_string),
            schema: schema.map(str::to_string),
            table: table.map(str::to_string),
        },
    )
}

fn conn(engine: DbEngine, database: &str) -> DbConnection {
    let mut c = DbConnection::file("db-1".into(), "Prod", engine, database, false);
    c.engine = engine;
    c
}

#[test]
fn a_database_library_is_written_by_how_much_it_maps() {
    let pg = conn(DbEngine::Postgres, "shop");
    let pg = Some(&pg);
    assert_eq!(
        db(None, None, Some("orders")).shape(pg, None),
        Some(Shape::Bare)
    );
    assert_eq!(
        db(None, Some("sales"), None).shape(pg, None),
        Some(Shape::Two)
    );
    assert_eq!(db(None, None, None).shape(pg, None), Some(Shape::Three));
    let sqlite = conn(DbEngine::Sqlite, "/a.sqlite");
    assert_eq!(
        db(None, None, None).shape(Some(&sqlite), None),
        Some(Shape::Two)
    );
    assert_eq!(
        db(None, None, None).shape(None, None),
        None,
        "a connection that is gone"
    );
}

#[test]
fn a_mysql_connection_with_a_database_has_one_schema_and_without_one_all() {
    let one = conn(DbEngine::MySql, "shop");
    let all = conn(DbEngine::MySql, " ");
    assert_eq!(
        db(None, None, None).shape(Some(&one), None),
        Some(Shape::Two)
    );
    assert_eq!(
        db(None, None, None).shape(Some(&all), None),
        Some(Shape::Three)
    );
}

#[test]
fn a_catalog_engine_needs_a_catalog_since_duckdb_has_no_four_part_names() {
    let sf = conn(DbEngine::Snowflake, "");
    let sf = Some(&sf);
    assert_eq!(db(None, None, None).shape(sf, None), None);
    assert_eq!(
        db(Some("prod"), None, None).shape(sf, None),
        Some(Shape::Three)
    );
    assert_eq!(
        db(Some("prod"), Some("s"), None).shape(sf, None),
        Some(Shape::Two)
    );
}

#[test]
fn a_local_library_is_written_by_what_the_path_is() {
    let lib = |table: Option<&str>| {
        Library::new(
            "x",
            LibrarySource::Local {
                path: "/d".into(),
                table: table.map(str::to_string),
            },
        )
    };
    assert_eq!(
        lib(None).shape(None, Some(LocalKind::Folder)),
        Some(Shape::Two)
    );
    assert_eq!(
        lib(None).shape(None, Some(LocalKind::DuckDbFile)),
        Some(Shape::Three)
    );
    assert_eq!(
        lib(None).shape(None, Some(LocalKind::MultiTable)),
        Some(Shape::Two)
    );
    assert_eq!(
        lib(None).shape(None, Some(LocalKind::SingleTable)),
        Some(Shape::Bare)
    );
    assert_eq!(
        lib(Some("Sheet1")).shape(None, Some(LocalKind::MultiTable)),
        Some(Shape::Bare)
    );
}

#[test]
fn a_cloud_key_ending_in_a_slash_is_a_folder() {
    let lib = |key: &str| {
        Library::new(
            "lake",
            LibrarySource::Cloud {
                connection: "cloud-a".into(),
                key: key.into(),
            },
        )
    };
    assert_eq!(lib("raw/").shape(None, None), Some(Shape::Two));
    assert_eq!(lib("").shape(None, None), Some(Shape::Two));
    assert_eq!(lib("raw/a.parquet").shape(None, None), Some(Shape::Bare));
}

#[test]
fn the_example_reads_as_a_query_would_write_it() {
    let lib = db(None, None, None);
    assert_eq!(lib.example(Shape::Bare, "s", "t"), "sales");
    assert_eq!(lib.example(Shape::Two, "s", "orders"), "sales.orders");
    assert_eq!(
        lib.example(Shape::Three, "public", "orders"),
        "sales.public.orders"
    );
}

#[test]
fn local_kind_tells_a_folder_a_duckdb_file_and_a_csv_apart() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(local_kind(dir.path()), LocalKind::Folder);
    let csv = dir.path().join("a.csv");
    std::fs::write(&csv, "a,b\n1,2\n").unwrap();
    assert_eq!(local_kind(&csv), LocalKind::SingleTable);
    assert_eq!(
        local_kind(&dir.path().join("w.duckdb")),
        LocalKind::DuckDbFile
    );
    let sqlite = dir.path().join("s.sqlite");
    rusqlite::Connection::open(&sqlite)
        .unwrap()
        .execute_batch("CREATE TABLE t(a); CREATE TABLE u(b);")
        .unwrap();
    assert_eq!(local_kind(&sqlite), LocalKind::MultiTable);
}

#[test]
fn a_name_is_a_plain_sql_name() {
    assert_eq!(check_name("", "a", &[]), Err(NameProblem::Empty));
    assert_eq!(
        check_name("2024_sales", "a", &[]),
        Err(NameProblem::NotPlain)
    );
    assert_eq!(check_name("my lib", "a", &[]), Err(NameProblem::NotPlain));
    assert_eq!(check_name("sales-eu", "a", &[]), Err(NameProblem::NotPlain));
    assert_eq!(
        check_name("caf\u{e9}", "a", &[]),
        Err(NameProblem::NotPlain)
    );
    assert_eq!(check_name("_raw2", "a", &[]), Ok(()));
    assert_eq!(check_name("Sales", "a", &[]), Ok(()));
}

#[test]
fn reserved_names_are_refused_ignoring_case() {
    for name in [
        "data",
        "DATA",
        "main",
        "temp",
        "system",
        "memory",
        "__octa_lib_x",
    ] {
        assert_eq!(
            check_name(name, "a", &[]),
            Err(NameProblem::Reserved),
            "{name}"
        );
    }
    // Straight from DuckDB's own list.
    for name in ["select", "From", "where"] {
        assert_eq!(
            check_name(name, "a", &[]),
            Err(NameProblem::Reserved),
            "{name}"
        );
    }
}

#[test]
fn a_name_another_library_has_is_taken_ignoring_case_but_not_its_own() {
    let mut a = db(None, None, None);
    a.name = "sales".into();
    let all = vec![a.clone()];
    assert_eq!(check_name("SALES", "other", &all), Err(NameProblem::Taken));
    assert_eq!(check_name("sales", &a.id, &all), Ok(()));
}

#[test]
fn of_two_equal_names_in_the_file_the_first_is_used_and_the_second_refused() {
    let mut a = db(None, None, None);
    a.id = "lib-1".into();
    let mut b = a.clone();
    b.id = "lib-2".into();
    b.name = "Sales".into();
    let mut c = a.clone();
    c.id = "lib-3".into();
    c.name = "select".into();
    let all = vec![a, b, c];
    let (ok, bad) = usable(&all);
    assert_eq!(
        ok.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        ["lib-1"]
    );
    assert_eq!(
        bad.iter()
            .map(|(l, p)| (l.id.as_str(), p.clone()))
            .collect::<Vec<_>>(),
        [
            ("lib-2", NameProblem::Taken),
            ("lib-3", NameProblem::Reserved)
        ]
    );
}

#[test]
fn a_library_round_trips_through_settings_toml() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Holder {
        libraries: Vec<Library>,
    }
    let mut fetch = db(Some("prod"), Some("s"), None);
    fetch.fetch_all = true;
    let local = Library::new(
        "raw",
        LibrarySource::Local {
            path: "/data/raw".into(),
            table: None,
        },
    );
    let cloud = Library::new(
        "lake",
        LibrarySource::Cloud {
            connection: "cloud-x".into(),
            key: "raw/".into(),
        },
    );
    let held = Holder {
        libraries: vec![fetch, local, cloud],
    };
    let text = toml::to_string(&held).unwrap();
    let back: Holder = toml::from_str(&text).unwrap();
    assert_eq!(back.libraries, held.libraries);
    assert!(
        !text.contains("table ="),
        "an unset table is left out:\n{text}"
    );
}

fn cloud_lib(key: &str, mode: Subfolders) -> Library {
    let mut lib = Library::new(
        "lake",
        LibrarySource::Cloud {
            connection: "cloud-x".into(),
            key: key.into(),
        },
    );
    lib.subfolders = mode;
    lib
}

#[test]
fn a_library_saved_before_subfolders_reads_as_left_out_and_off_is_not_written() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Holder {
        libraries: Vec<Library>,
    }
    let old = "[[libraries]]\nid = \"lib-1\"\nname = \"raw\"\n\
               [libraries.source]\nkind = \"local\"\npath = \"/data/raw\"\n";
    let back: Holder = toml::from_str(old).unwrap();
    assert_eq!(back.libraries[0].subfolders, Subfolders::Off);
    let text = toml::to_string(&back).unwrap();
    assert!(!text.contains("subfolders"), "Off is left out:\n{text}");

    let mut files = back.libraries[0].clone();
    files.subfolders = Subfolders::Files;
    let text = toml::to_string(&Holder {
        libraries: vec![files.clone()],
    })
    .unwrap();
    assert!(text.contains("subfolders = \"files\""), "{text}");
    let again: Holder = toml::from_str(&text).unwrap();
    assert_eq!(again.libraries[0], files);
}

#[test]
fn subfolders_decide_how_a_folder_library_is_written() {
    for (mode, shape) in [
        (Subfolders::Off, Shape::Two),
        (Subfolders::Files, Shape::Three),
        (Subfolders::Folders, Shape::Two),
        (Subfolders::Names, Shape::Two),
        (Subfolders::OneTable, Shape::Bare),
    ] {
        assert_eq!(
            cloud_lib("raw/", mode).shape(None, None),
            Some(shape),
            "{mode:?} on a cloud folder"
        );
        let mut local = Library::new(
            "raw",
            LibrarySource::Local {
                path: "/data/raw".into(),
                table: None,
            },
        );
        local.subfolders = mode;
        assert_eq!(
            local.shape(None, Some(LocalKind::Folder)),
            Some(shape),
            "{mode:?} on a local folder"
        );
    }
}

#[test]
fn subfolders_mean_nothing_for_a_single_object_or_file() {
    for mode in Subfolders::ALL {
        assert_eq!(
            cloud_lib("raw/orders.csv", mode).shape(None, None),
            Some(Shape::Bare)
        );
        let mut csv = Library::new(
            "orders",
            LibrarySource::Local {
                path: "/data/orders.csv".into(),
                table: None,
            },
        );
        csv.subfolders = mode;
        assert_eq!(
            csv.shape(None, Some(LocalKind::SingleTable)),
            Some(Shape::Bare)
        );
    }
}

#[test]
fn every_subfolders_word_reads_back() {
    for mode in Subfolders::ALL {
        assert_eq!(Subfolders::parse(mode.id()), Some(mode));
        assert_eq!(Subfolders::parse(&mode.id().to_uppercase()), Some(mode));
    }
    assert_eq!(Subfolders::parse("deep"), None);
}
