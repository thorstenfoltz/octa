use super::*;

/// The footer states where each block of rows stands and how long it is, and
/// the library reserves that much before it reads. Linux refuses 256 GB; macOS
/// hands it out, and filling it ended the program (CI, 2026-12-25).
#[test]
fn a_block_longer_than_the_file_is_an_error_before_it_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.arrow");
    let table = DataTable {
        columns: vec![ColumnInfo {
            name: "n".into(),
            data_type: "Int64".into(),
        }],
        rows: (0..3).map(|n| vec![CellValue::Int(n)]).collect(),
        ..DataTable::empty()
    };
    ArrowIpcReader.write_file(&path, &table).unwrap();
    let good = std::fs::read(&path).unwrap();
    assert_eq!(ArrowIpcReader.read_file(&path).unwrap().row_count(), 3);

    let end = good.len() - 10;
    let length = i32::from_le_bytes(good[end..end + 4].try_into().unwrap()) as usize;
    let footer = arrow::ipc::root_as_footer(&good[end - length..end]).unwrap();
    let block = *footer.recordBatches().unwrap().get(0);
    let at = good.windows(24).rposition(|w| w == block.0).unwrap();
    // The block: where it starts, how long its header is (and four unused
    // bytes), how long its rows are.
    for (field, value) in [
        (0, 1_i64 << 38),
        (0, -8),
        (8, 1 << 30),
        (16, 1 << 38),
        (16, -8),
    ] {
        let mut bad = good.clone();
        let width = if field == 8 { 4 } else { 8 };
        bad[at + field..at + field + width].copy_from_slice(&value.to_le_bytes()[..width]);
        std::fs::write(&path, bad).unwrap();
        for error in [
            ArrowIpcReader.read_file(&path).map(|_| ()).unwrap_err(),
            ArrowIpcReader.read_schema(&path).map(|_| ()).unwrap_err(),
        ] {
            let error = format!("{error:#}");
            assert!(
                error.contains("than the file holds"),
                "{field} {value}: {error}"
            );
        }
    }

    // The footer's own length.
    let mut bad = good.clone();
    bad[end..end + 4].copy_from_slice(&i32::MAX.to_le_bytes());
    std::fs::write(&path, bad).unwrap();
    let error = format!("{:#}", ArrowIpcReader.read_file(&path).unwrap_err());
    assert!(error.contains("than the file holds"), "{error}");
}
