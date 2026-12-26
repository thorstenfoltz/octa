use std::path::{Path, PathBuf};

use super::*;

fn inputs(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

#[test]
fn plans_one_output_per_input() {
    let plan = plan_batch(
        &inputs(&["/in/a.csv", "/in/b.csv"]),
        Path::new("/out"),
        "parquet",
        false,
        false,
    );
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].output, PathBuf::from("/out/a.parquet"));
    assert_eq!(plan[1].output, PathBuf::from("/out/b.parquet"));
    assert!(plan.iter().all(|i| i.status == BatchStatus::Pending));
}

#[test]
fn de_collides_two_inputs_with_the_same_stem() {
    // /in/a.csv and /other/a.json both want /out/a.parquet.
    let plan = plan_batch(
        &inputs(&["/in/a.csv", "/other/a.json"]),
        Path::new("/out"),
        "parquet",
        false,
        false,
    );
    assert_eq!(plan[0].output, PathBuf::from("/out/a.parquet"));
    assert_eq!(
        plan[1].output,
        PathBuf::from("/out/a_2.parquet"),
        "the second must not silently overwrite the first"
    );
}

#[test]
fn skips_existing_files_unless_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("a.csv"), "x").unwrap();

    let plan = plan_batch(&inputs(&["/in/a.json"]), &out, "csv", false, false);
    assert!(
        matches!(
            plan[0].status,
            BatchStatus::Skipped(SkipReason::ExistingFile)
        ),
        "{:?}",
        plan[0].status
    );

    let plan = plan_batch(&inputs(&["/in/a.json"]), &out, "csv", true, false);
    assert_eq!(
        plan[0].status,
        BatchStatus::Pending,
        "overwrite was asked for"
    );
}

#[test]
fn rejects_a_read_only_target_format() {
    // SAS is read-only in the registry, so a whole batch aimed at it is
    // pointless work; every item is marked before anything runs.
    let plan = plan_batch(
        &inputs(&["/in/a.csv"]),
        Path::new("/out"),
        "sas7bdat",
        false,
        false,
    );
    assert!(
        matches!(
            plan[0].status,
            BatchStatus::Skipped(SkipReason::ReadOnlyTarget)
        ),
        "{:?}",
        plan[0].status
    );
}

#[test]
fn rejects_an_unknown_target_extension() {
    let plan = plan_batch(
        &inputs(&["/in/a.csv"]),
        Path::new("/out"),
        "zzz",
        false,
        false,
    );
    assert!(
        matches!(
            plan[0].status,
            BatchStatus::Skipped(SkipReason::ReadOnlyTarget)
        ),
        "an extension with no writer is not a usable target: {:?}",
        plan[0].status
    );
}

#[test]
fn an_empty_input_list_plans_nothing() {
    assert!(plan_batch(&[], Path::new("/out"), "csv", false, false).is_empty());
}

#[test]
fn runs_a_real_conversion_and_reports_each_item() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "id,city\n1,Tokyo\n2,Bonn\n").unwrap();
    std::fs::write(dir.path().join("b.csv"), "id,city\n3,Oslo\n").unwrap();
    let out = dir.path().join("out");

    let plan = plan_batch(
        &[dir.path().join("a.csv"), dir.path().join("b.csv")],
        &out,
        "json",
        false,
        false,
    );
    let report = run_batch(
        plan,
        &|_, _| {},
        &std::sync::atomic::AtomicBool::new(false),
        &Default::default(),
        None,
    );

    assert_eq!(report.converted, 2, "{report:?}");
    assert_eq!(report.failed, 0, "{report:?}");
    assert!(out.join("a.json").exists());
    assert!(out.join("b.json").exists());
    assert_eq!(
        report.items[0].status,
        BatchStatus::Done { rows: 2 },
        "row count comes from the table actually written"
    );
}

#[test]
fn one_bad_input_does_not_abort_the_run() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("good.csv"), "id\n1\n").unwrap();
    let missing = dir.path().join("missing.csv");
    let out = dir.path().join("out");

    let plan = plan_batch(
        &[missing, dir.path().join("good.csv")],
        &out,
        "json",
        false,
        false,
    );
    let report = run_batch(
        plan,
        &|_, _| {},
        &std::sync::atomic::AtomicBool::new(false),
        &Default::default(),
        None,
    );

    assert_eq!(report.failed, 1, "{report:?}");
    assert_eq!(
        report.converted, 1,
        "the good file still converted: {report:?}"
    );
}

#[test]
fn a_cancelled_run_stops_early() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "id\n1\n").unwrap();
    let plan = plan_batch(
        &[dir.path().join("a.csv")],
        &dir.path().join("out"),
        "json",
        false,
        false,
    );
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let report = run_batch(plan, &|_, _| {}, &cancel, &Default::default(), None);
    assert_eq!(
        report.converted, 0,
        "a pre-cancelled run must convert nothing"
    );
}

#[test]
fn the_report_renders_as_a_table() {
    let report = BatchReport {
        items: vec![BatchItem {
            damage: None,
            input: PathBuf::from("/in/a.csv"),
            output: PathBuf::from("/out/a.json"),
            status: BatchStatus::Done { rows: 3 },
            partial: false,
            zones_lost: Vec::new(),
            emptied: Vec::new(),
        }],
        converted: 1,
        failed: 0,
        skipped: 0,
    };
    let t = report_table(&report);
    assert_eq!(t.row_count(), 1);
    assert_eq!(
        t.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["input", "output", "status", "rows", "error"]
    );
}

#[test]
fn progress_fires_once_per_converted_item() {
    // The GUI drives its progress bar from this, so a skipped item must not
    // silently advance the count past the total.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "id\n1\n").unwrap();
    std::fs::write(dir.path().join("b.csv"), "id\n2\n").unwrap();
    let plan = plan_batch(
        &[dir.path().join("a.csv"), dir.path().join("b.csv")],
        &dir.path().join("out"),
        "json",
        false,
        false,
    );

    let seen = std::sync::Mutex::new(Vec::new());
    let report = run_batch(
        plan,
        &|done, total| seen.lock().unwrap().push((done, total)),
        &std::sync::atomic::AtomicBool::new(false),
        &Default::default(),
        None,
    );

    assert_eq!(report.converted, 2);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "one callback per item: {seen:?}");
    assert!(
        seen.iter().all(|&(done, total)| done <= total),
        "progress must never exceed the total: {seen:?}"
    );
}

#[test]
fn a_protected_batch_writes_one_zip_per_input() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.csv");
    std::fs::write(&input, "id\n1\n").unwrap();
    let out = dir.path().join("out");
    let plan = plan_batch(&[input], &out, "csv", false, true);
    assert_eq!(plan[0].output, out.join("a.csv.zip"));
    let report = run_batch(
        plan,
        &|_, _| {},
        &std::sync::atomic::AtomicBool::new(false),
        &Default::default(),
        Some("pw"),
    );
    assert_eq!(report.converted, 1, "{:?}", report.items);
    let zip = out.join("a.csv.zip");
    assert!(crate::formats::decrypt::zip_needs_passphrase(&zip).unwrap());
    let back = crate::formats::decrypt::open_zip_entry(
        &zip,
        "a.csv",
        &crate::formats::decrypt::OpenSecret::Passphrase("pw".into()),
    )
    .unwrap();
    assert!(String::from_utf8(back).unwrap().contains('1'));
}

/// Same folder, same extension and overwrite on: the input is its own output, and a
/// capped read must not cut it short. Every other input of the batch still runs.
#[test]
fn a_file_read_in_part_is_not_converted_over_itself() {
    let dir = tempfile::tempdir().unwrap();
    let long = dir.path().join("long.csv");
    std::fs::write(&long, "id\n1\n2\n3\n4\n5\n").unwrap();
    let short = dir.path().join("short.csv");
    std::fs::write(&short, "id\n1\n").unwrap();
    let before = std::fs::read(&long).unwrap();
    let plan = plan_batch(
        &[long.clone(), short.clone()],
        dir.path(),
        "csv",
        true,
        false,
    );

    let _cap = crate::formats::ThreadRowCap::new(3);
    let report = run_batch(
        plan,
        &|_, _| {},
        &AtomicBool::new(false),
        &Default::default(),
        None,
    );
    assert_eq!(std::fs::read(&long).unwrap(), before);
    assert!(
        matches!(&report.items[0].status, BatchStatus::Failed(why) if why.contains("part of")),
        "{:?}",
        report.items[0].status
    );
    assert_eq!(report.items[1].status, BatchStatus::Done { rows: 1 });
}

/// A copy that holds only the first rows looks like a whole one, so the report says
/// which ones, while a file that fits stays plain `done`.
#[test]
fn a_copy_of_part_of_a_file_is_marked_in_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let long = dir.path().join("long.csv");
    std::fs::write(&long, "id\n1\n2\n3\n4\n5\n").unwrap();
    let fits = dir.path().join("fits.csv");
    std::fs::write(&fits, "id\n1\n2\n").unwrap();
    let out = dir.path().join("out");
    let plan = plan_batch(&[long, fits], &out, "tsv", false, false);

    let _cap = crate::formats::ThreadRowCap::new(3);
    let report = run_batch(
        plan,
        &|_, _| {},
        &AtomicBool::new(false),
        &Default::default(),
        None,
    );
    assert!(report.items[0].partial);
    assert_eq!(report.items[0].status, BatchStatus::Done { rows: 3 });
    assert!(!report.items[1].partial);
    assert_eq!(
        report.converted, 2,
        "a short copy still counts as converted"
    );

    let table = report_table(&report);
    assert_eq!(table.rows[0][2], CellValue::String("partial".to_string()));
    assert_eq!(table.rows[1][2], CellValue::String("done".to_string()));
}

/// A batch asks nobody: it writes what the option says and its report names
/// the columns whose time zone a file lost.
#[test]
fn a_lost_time_zone_is_named_in_the_report() {
    use crate::data::zone_save::ZoneSave;
    use crate::formats::FormatReader;

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("trips.parquet");
    let table = DataTable {
        columns: vec![ColumnInfo {
            name: "pickup".into(),
            data_type: crate::data::date_infer::datetime_type(Some("UTC")),
        }],
        rows: vec![vec![CellValue::DateTime("2020-07-01 07:35:48".into())]],
        ..DataTable::empty()
    };
    crate::formats::parquet_reader::ParquetReader
        .write_file(&input, &table)
        .unwrap();
    for (save, ext, note, want) in [
        (
            ZoneSave::Ask,
            "csv",
            "time zone not kept: pickup",
            "pickup\n2020-07-01 07:35:48\n",
        ),
        (
            ZoneSave::Text,
            "tsv",
            "",
            "pickup\n2020-07-01 07:35:48 UTC\n",
        ),
        (ZoneSave::Ask, "parquet", "", ""),
    ] {
        let mut opts = crate::formats::write_options::WriteOptions::default();
        opts.zones.save = save;
        let out = dir.path().join(ext);
        let report = run_batch(
            plan_batch(std::slice::from_ref(&input), &out, ext, false, false),
            &|_, _| {},
            &AtomicBool::new(false),
            &opts,
            None,
        );
        assert_eq!(report.converted, 1, "{report:?}");
        let shown = report_table(&report);
        assert_eq!(shown.rows[0][4], CellValue::String(note.into()), "{ext}");
        if !want.is_empty() {
            let file = out.join(format!("trips.{ext}"));
            // Parquet is read back with its milliseconds.
            let text = std::fs::read_to_string(file).unwrap().replace(".000", "");
            assert_eq!(text, want);
        }
    }
}

/// The item that left a value empty says so, the one beside it does not.
#[test]
fn a_value_left_empty_is_told_per_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = |name: &str, price: &str| {
        let path = dir.path().join(name);
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE t (price INTEGER); INSERT INTO t VALUES ({price});"
            ))
            .unwrap();
        path
    };
    let inputs = [db("bad.sqlite", "'n/a'"), db("good.sqlite", "5")];
    let report = run_batch(
        plan_batch(&inputs, &dir.path().join("out"), "parquet", false, false),
        &|_, _| {},
        &std::sync::atomic::AtomicBool::new(false),
        &Default::default(),
        None,
    );
    let counts: Vec<usize> = report.items.iter().map(|i| i.emptied.len()).collect();
    assert_eq!(counts, [1, 0], "{:?}", report.items);
    let table = report_table(&report);
    assert_eq!(
        table.get(0, 4).unwrap().to_string(),
        "values left empty: price"
    );
}

/// The number given to the second `x` was the name of a real `x_2`.
#[test]
fn a_numbered_name_never_lands_on_a_real_one() {
    let plan = plan_batch(
        &inputs(&["/a/x.csv", "/b/x.csv", "/a/x_2.csv", "/c/X.csv"]),
        Path::new("/out"),
        "json",
        true,
        false,
    );
    let names: std::collections::HashSet<String> = plan
        .iter()
        .map(|i| i.output.to_string_lossy().to_lowercase())
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
}

/// A damaged input is converted as far as it goes, and the report says so.
#[test]
fn a_damaged_input_is_named_in_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = [("whole", "a,b\n1,2\n3,4\n"), ("short", "a,b\n1,2\n3")].map(|(name, text)| {
        let path = dir.path().join(format!("{name}.csv"));
        std::fs::write(&path, text).unwrap();
        path
    });
    let plan = plan_batch(&inputs, &dir.path().join("out"), "json", false, false);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let report = run_batch(plan, &|_, _| {}, &cancel, &Default::default(), None);
    let damage: Vec<bool> = report.items.iter().map(|i| i.damage.is_some()).collect();
    assert_eq!(damage, [false, true]);
    let table = report_table(&report);
    let said = crate::i18n::t("damage.short_last_row");
    assert_eq!(table.get(1, 4), Some(&CellValue::String(said)));
    assert_eq!(
        crate::formats::partial_reads::take_damage(),
        Vec::<String>::new()
    );
}
