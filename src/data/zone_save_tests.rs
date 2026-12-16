use super::*;

const UTC: &str = r#"Timestamp(Microsecond, Some("UTC"))"#;
const PLAIN: &str = "Timestamp(Microsecond, None)";

fn col(name: &str, data_type: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    }
}

fn clock(s: &str) -> CellValue {
    CellValue::DateTime(s.into())
}

fn text(s: &str) -> CellValue {
    CellValue::String(s.into())
}

/// `pickup` in UTC with an empty cell and one kept as text, then a number.
fn trips() -> DataTable {
    DataTable {
        columns: vec![col("pickup", UTC), col("fare", "Float64")],
        rows: vec![
            vec![clock("2020-07-01 07:35:48"), CellValue::Float(5.6)],
            vec![CellValue::Null, CellValue::Float(0.0)],
            vec![text("no idea"), CellValue::Float(1.0)],
        ],
        ..DataTable::empty()
    }
}

fn fix(way: ZoneSave, t: &DataTable) -> ZoneFix {
    ZoneFix::new(way, zoned_columns(&t.columns), &t.columns, ZONE_ENDING)
}

#[test]
fn only_columns_that_name_a_zone_count() {
    let columns = [
        col("a", UTC),
        col("b", PLAIN),
        col("c", "Utf8"),
        col("d", r#"Timestamp(µs, "Europe/Berlin")"#),
    ];
    assert_eq!(zoned_columns(&columns), vec![0, 3]);
}

#[test]
fn the_text_names_the_zone_and_reads_back_to_the_same_moment() {
    let of = |s: &str, zone: &str| {
        let t = format!("Timestamp(Microsecond, Some({zone:?}))");
        match zoned_text(&clock(s), &t) {
            Some(CellValue::String(s)) => s,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(of("2020-07-01 07:35:48", "UTC"), "2020-07-01 07:35:48 UTC");
    assert_eq!(of("2020-07-01 07:35:48", "GMT"), "2020-07-01 07:35:48 UTC");
    assert_eq!(
        of("2020-07-01 09:35:48.25", "+02:00"),
        "2020-07-01 09:35:48.25+02:00"
    );
    // Summer and winter time of one named zone.
    assert_eq!(
        of("2020-07-01 09:35:48", "Europe/Berlin"),
        "2020-07-01 09:35:48+02:00"
    );
    assert_eq!(
        of("2020-01-01 09:35:48", "Europe/Berlin"),
        "2020-01-01 09:35:48+01:00"
    );
    assert_eq!(
        of("2020-07-01 07:35:48", "Mars"),
        "2020-07-01 07:35:48 Mars"
    );
    for (s, zone) in [
        ("2020-07-01 07:35:48", "UTC"),
        ("2020-07-01 09:35:48", "+02:00"),
        ("2020-01-01 09:35:48", "Europe/Berlin"),
    ] {
        let read = date_infer::DateTimeLayout::YmdDashSpace
            .read(&of(s, zone))
            .unwrap();
        let local = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(Some(read.moment), date_infer::utc_of(local, zone));
    }
    assert_eq!(zoned_text(&clock("2020-07-01 07:35:48"), PLAIN), None);
    assert_eq!(zoned_text(&text("no idea"), UTC), None);
    assert_eq!(zoned_text(&CellValue::Null, UTC), None);
}

#[test]
fn losing_the_zone_keeps_the_clock() {
    let mut t = trips();
    fix(ZoneSave::Lose, &t).apply(&mut t);
    assert_eq!(t.columns[0].data_type, PLAIN);
    assert_eq!(t.rows, trips().rows);
}

#[test]
fn as_text_every_date_and_time_says_its_zone() {
    let mut t = trips();
    fix(ZoneSave::Text, &t).apply(&mut t);
    assert_eq!(t.columns[0].data_type, "Utf8");
    assert_eq!(t.rows[0][0], text("2020-07-01 07:35:48 UTC"));
    assert_eq!(t.rows[1][0], CellValue::Null);
    assert_eq!(t.rows[2][0], text("no idea"));
}

#[test]
fn a_zone_column_goes_last_and_is_empty_where_there_is_no_time() {
    let mut t = trips();
    let f = fix(ZoneSave::Column, &t);
    assert_eq!(f.names, vec!["pickup_zone"]);
    let columns = f.columns(&t.columns);
    f.apply(&mut t);
    assert_eq!(t.columns, columns);
    assert_eq!(
        t.columns,
        vec![
            col("pickup", PLAIN),
            col("fare", "Float64"),
            col("pickup_zone", "Utf8")
        ]
    );
    let zones: Vec<_> = t.rows.iter().map(|r| r[2].clone()).collect();
    assert_eq!(zones, vec![text("UTC"), CellValue::Null, CellValue::Null]);
}

#[test]
fn on_the_tab_it_is_one_step_to_undo_and_redo() {
    for way in [ZoneSave::Lose, ZoneSave::Column] {
        let mut t = trips();
        // An edit not merged yet counts as the cell's value.
        t.set(1, 0, clock("2020-07-02 00:00:00"));
        let before = (t.columns.clone(), t.undo_stack.len());
        let mut copy = t.clone();
        copy.apply_edits();
        let f = fix(way, &t);
        f.apply(&mut copy);
        f.apply_undoable(&mut t);
        assert_eq!(t.undo_stack.len(), before.1 + 1, "{way:?}");
        let cells = |t: &DataTable| -> Vec<Vec<CellValue>> {
            (0..t.row_count())
                .map(|r| {
                    (0..t.col_count())
                        .map(|c| t.get(r, c).cloned().unwrap())
                        .collect()
                })
                .collect()
        };
        // The tab shows what the file holds.
        assert_eq!(t.columns, copy.columns, "{way:?}");
        assert_eq!(cells(&t), copy.rows, "{way:?}");
        t.undo();
        assert_eq!(t.columns, before.0, "{way:?}");
        t.redo();
        assert_eq!(t.columns, copy.columns, "{way:?}");
        assert_eq!(cells(&t), copy.rows, "{way:?}");
    }
}

#[test]
fn as_text_leaves_the_tab_alone() {
    let mut t = trips();
    fix(ZoneSave::Text, &t).apply_undoable(&mut t);
    assert_eq!(t.columns, trips().columns);
    assert!(t.undo_stack.is_empty() && !t.structural_changes);
}

#[test]
fn suggested_names_dodge_every_column_and_each_other() {
    let columns = [col("a", UTC), col("A_Zone", "Utf8"), col("a", UTC)];
    assert_eq!(
        suggested_names(&columns, &[0, 2], ZONE_ENDING),
        vec!["a_zone_2", "a_zone_3"]
    );
    // No ending at all still gives a name of its own.
    assert_eq!(suggested_names(&columns, &[0], ""), vec!["a_2"]);
}

#[test]
fn a_name_must_be_there_and_free() {
    let columns = [col("a", UTC), col("b", UTC)];
    let problem = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        names_problem(&names, &columns)
    };
    assert_eq!(problem(&["zone", "other"]), None);
    assert_eq!(problem(&["zone", " "]), Some("zonesave.name_empty"));
    assert_eq!(problem(&["B"]), Some("zonesave.name_taken"));
    assert_eq!(problem(&["zone", "Zone"]), Some("zonesave.name_taken"));
}

/// The standing answer on a copy something writes without asking.
#[test]
fn settle_does_what_settings_says_and_names_what_is_lost() {
    let opts = |save| ZoneOptions {
        save,
        column_ending: "_tz".into(),
    };
    for save in [ZoneSave::Ask, ZoneSave::Lose] {
        let mut t = trips();
        assert_eq!(settle(&mut t, false, &opts(save)), ["pickup"]);
        assert_eq!(t.columns, trips().columns, "{save:?}");
    }
    let mut t = trips();
    assert!(settle(&mut t, false, &opts(ZoneSave::Text)).is_empty());
    assert_eq!(t.rows[0][0], text("2020-07-01 07:35:48 UTC"));
    let mut t = trips();
    assert!(settle(&mut t, false, &opts(ZoneSave::Column)).is_empty());
    assert_eq!(t.columns[2].name, "pickup_tz");
    // A format that keeps zones is left alone, whatever Settings says.
    let mut t = trips();
    assert!(settle(&mut t, true, &opts(ZoneSave::Text)).is_empty());
    assert_eq!(t.columns, trips().columns);
}

#[test]
fn the_words_of_the_command_line_are_read_in_any_case() {
    assert_eq!(ZoneSave::parse(" Text "), Some(ZoneSave::Text));
    assert_eq!(ZoneSave::parse("ask"), None, "nobody is asked there");
}
