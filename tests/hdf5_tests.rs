//! Tests for the HDF5 reader. The compound-dataset path was previously
//! stubbed and returned the literal `(compound)` placeholder for every
//! cell — these tests are the regression for that fix.

mod common;

use common::fixture_path;
use octa::data::CellValue;
use octa::formats::FormatRegistry;

#[test]
fn hdf5_reader_resolves_via_extension() {
    let registry = FormatRegistry::new();
    let dummy = std::path::Path::new("data.h5");
    let reader = registry.reader_for_path(dummy).expect("reader for h5");
    assert_eq!(reader.name(), "HDF5");
    assert!(!reader.supports_write());
}

#[test]
fn hdf5_compound_dataset_decodes_real_values() {
    let path = fixture_path("compound.h5");
    if !path.exists() {
        // Fixture is checked in; skip silently if missing in unusual sandbox.
        return;
    }
    let registry = FormatRegistry::new();
    let reader = registry.reader_for_path(&path).unwrap();
    let table = reader.read_file(&path).expect("read compound.h5");

    // Schema: id (Int64), score (Float32), name (Utf8) — see the h5py
    // fixture generator in the test setup.
    assert_eq!(table.columns.len(), 3);
    assert_eq!(table.columns[0].name, "id");
    assert_eq!(table.columns[0].data_type, "Int64");
    assert_eq!(table.columns[1].name, "score");
    assert_eq!(table.columns[1].data_type, "Float32");
    assert_eq!(table.columns[2].name, "name");
    assert_eq!(table.columns[2].data_type, "Utf8");

    assert_eq!(table.rows.len(), 3);

    // Regression: every cell used to be `CellValue::String("(compound)")`.
    // The values below are what was actually written to the fixture.
    match &table.rows[0][0] {
        CellValue::Int(v) => assert_eq!(*v, 1),
        other => panic!("row 0 col 0 — expected Int(1), got {:?}", other),
    }
    match &table.rows[0][1] {
        CellValue::Float(v) => assert!((*v - 1.5_f64).abs() < 1e-6, "got {v}"),
        other => panic!("row 0 col 1 — expected Float(1.5), got {:?}", other),
    }
    match &table.rows[0][2] {
        CellValue::String(s) => assert_eq!(s, "alice"),
        other => panic!("row 0 col 2 — expected String(alice), got {:?}", other),
    }

    match &table.rows[2][0] {
        CellValue::Int(v) => assert_eq!(*v, 3),
        other => panic!("row 2 col 0 — expected Int(3), got {:?}", other),
    }
    match &table.rows[2][2] {
        CellValue::String(s) => assert_eq!(s, "charlie"),
        other => panic!("row 2 col 2 — expected String(charlie), got {:?}", other),
    }

    // No cell should still be the placeholder.
    for (r, row) in table.rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if let CellValue::String(s) = cell {
                assert!(
                    s != "(compound)",
                    "row {r} col {c} still shows the placeholder"
                );
            }
        }
    }
}

/// A matrix with one column, a cube, a lone number and a half float read as
/// zeros or were refused, and a true/false inside rows read as empty.
/// Files written by h5py 3 (`create_dataset`), one dataset each.
#[test]
fn every_shape_and_small_type_reads_its_values() {
    let registry = FormatRegistry::new();
    let read = |name: &str| {
        let path = fixture_path(name);
        let table = registry.reader_for_path(&path).unwrap().read_file(&path);
        let table = table.unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let rows: Vec<String> = table
            .rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(CellValue::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect();
        (table.columns[0].data_type.clone(), rows)
    };
    let expect = |name: &str, data_type: &str, rows: &[&str]| {
        assert_eq!(
            read(name),
            (
                data_type.to_string(),
                rows.iter().map(|s| s.to_string()).collect()
            ),
            "{name}"
        );
    };
    expect("h5_one_column.h5", "Float64", &["1.5", "2.5", "3.5"]);
    expect(
        "h5_cube.h5",
        "Float64",
        &["0.0,1.0,2.0,3.0", "4.0,5.0,6.0,7.0"],
    );
    expect("h5_scalar.h5", "Int64", &["5"]);
    expect("h5_half.h5", "Float64", &["1.5", "2.5"]);
    expect("h5_bool.h5", "Boolean", &["true", "false"]);
    expect("h5_rows_with_bool.h5", "Int64", &["1,true", "2,false"]);
}

/// Only the root's datasets or the first group's were reachable, one per
/// file. Every dataset is a table now, named by its path, at any depth; the
/// file also links a group back to its parent, which must not loop. Written
/// by h5py 3 (`uv run --with h5py --with numpy python`):
///
/// ```text
/// with h5py.File(path, "w") as f:
///     f.create_dataset("top", data=np.array([1, 2, 3], dtype="i8"))
///     f.create_group("sensors").create_dataset(
///         "temperature", data=np.array([[20.5, 21.0], [19.5, 22.0]]))
///     deep = f.create_group("site").create_group("north")
///     deep.create_dataset("readings", data=np.array(
///         [(1, b"a"), (2, b"b")], dtype=[("id", "i4"), ("tag", "S4")]))
///     deep["back"] = f["site"]
///     f.create_group("empty").attrs["note"] = "nothing here"
/// ```
#[test]
fn every_dataset_is_a_table_named_by_its_path() {
    let path = fixture_path("h5_nested.h5");
    let registry = FormatRegistry::new();
    let reader = registry.reader_for_path(&path).unwrap();
    let tables = reader.list_tables(&path).unwrap().expect("a listing");
    let listed: Vec<(String, usize, Option<usize>)> = tables
        .iter()
        .map(|t| (t.qualified_name(), t.columns.len(), t.row_count))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("/top".to_string(), 1, Some(3)),
            ("/sensors/temperature".to_string(), 2, Some(2)),
            ("/site/north/readings".to_string(), 2, Some(2)),
        ]
    );
    let readings = reader.read_table(&path, "/site/north/readings").unwrap();
    assert_eq!(readings.columns[1].name, "tag");
    assert_eq!(readings.rows[1][1], CellValue::String("b".into()));
    // The listing's columns are the ones a read gives.
    for t in &tables {
        let read = reader.read_table(&path, &t.name).unwrap();
        assert_eq!(read.columns, t.columns, "{}", t.name);
        assert_eq!(Some(read.rows.len()), t.row_count, "{}", t.name);
    }
    // Without a name, the first one, as before.
    assert_eq!(reader.read_file(&path).unwrap().rows.len(), 3);
    let err = reader.read_table(&path, "/nope").unwrap_err();
    assert!(format!("{err:#}").contains("/nope"), "{err:#}");
}
