use super::*;
use crate::data::ColumnInfo;

fn unit(id: &str) -> &'static Unit {
    unit_by_id(id).unwrap()
}

fn table(cols: &[&str], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: cols
            .iter()
            .map(|c| ColumnInfo {
                name: c.to_string(),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

fn s(v: &str) -> CellValue {
    CellValue::String(v.into())
}

#[test]
fn factors_are_exact_and_the_float_noise_is_cut() {
    assert_eq!(convert(1.0, unit("in"), unit("cm")), 2.54);
    assert_eq!(convert(212.0, unit("f"), unit("c")), 100.0);
    assert_eq!(convert(-40.0, unit("c"), unit("f")), -40.0);
    assert_eq!(convert(0.0, unit("k"), unit("c")), -273.15);
    assert_eq!(convert(1.0, unit("lb"), unit("kg")), 0.45359237);
    assert_eq!(convert(100.0, unit("km_h"), unit("m_s")), 27.7777777778);
    assert_eq!(convert(1.0, unit("gib"), unit("mb")), 1073.741824);
    assert_eq!(convert(1.0, unit("kwh"), unit("mj")), 3.6);
    assert_eq!(convert(1.0, unit("acre"), unit("m2")), 4046.8564224);
}

#[test]
fn ids_are_unique_and_every_unit_reads_back_from_its_symbol_and_id() {
    let mut ids: Vec<&str> = UNITS.iter().map(|u| u.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), UNITS.len());
    for u in UNITS {
        assert_eq!(read_unit(u.symbol), Some(u), "symbol {}", u.symbol);
        assert_eq!(read_unit(u.id), Some(u), "id {}", u.id);
        for a in u.aliases {
            assert_eq!(read_unit(a), Some(u), "alias {a}");
        }
    }
}

#[test]
fn a_unit_reads_in_any_case_and_by_its_name() {
    assert_eq!(read_unit("KG").map(|u| u.id), Some("kg"));
    assert_eq!(read_unit("mb").map(|u| u.id), Some("mb"));
    // The exact case first: a food Calorie is a kilocalorie.
    assert_eq!(read_unit("Cal").map(|u| u.id), Some("kcal"));
    assert_eq!(read_unit("cal").map(|u| u.id), Some("cal"));
    assert_eq!(read_unit("° C").map(|u| u.id), Some("c"));
    assert_eq!(read_unit("kilograms").map(|u| u.id), Some("kg"));
    assert_eq!(read_unit("Kilogram").map(|u| u.id), Some("kg"));
    assert_eq!(read_unit("meters").map(|u| u.id), Some("m"));
    assert_eq!(read_unit("square feet").map(|u| u.id), Some("ft2"));
    // British: a pint is an imperial pint, the American one says so.
    assert_eq!(read_unit("pints").map(|u| u.id), Some("pt_imp"));
    assert_eq!(read_unit("US pints").map(|u| u.id), Some("pt"));
    // Units CLDR has no name for are read by their English one.
    assert_eq!(read_unit("mebibytes").map(|u| u.id), Some("mib"));
    assert_eq!(read_unit("parsecs"), None);
    assert_eq!(read_unit(""), None);
}

#[test]
fn every_unit_has_a_name_and_a_label() {
    for u in UNITS {
        assert!(!name(u).is_empty(), "{}", u.id);
    }
    assert_eq!(label(unit("kg")), "kilograms (kg)");
    assert_eq!(label(unit("mib")), "mebibytes (MiB)");
}

#[test]
fn units_written_in_the_cells_convert_and_the_rest_is_counted() {
    let mut t = table(
        &["weight"],
        vec![
            vec![s("12 kg")],
            vec![s("500g")],
            vec![s("2 lbs")],
            vec![s("3 km")],
            vec![s("heavy")],
            vec![s("7")],
            vec![CellValue::Null],
            vec![s("1,5 kg")],
        ],
    );
    let spec = ConvertSpec {
        column: 0,
        from: FromUnit::InCells,
        to: unit("lb"),
    };
    let out = add_converted_column(&mut t, &spec).unwrap();
    t.apply_edits();
    assert_eq!(out.name, "weight_lb");
    assert_eq!(
        (out.converted, out.unreadable, out.other_quantity),
        (4, 2, 1)
    );
    assert_eq!(t.columns[1].name, "weight_lb");
    assert_eq!(t.columns[1].data_type, "Float64");
    let got: Vec<CellValue> = t.rows.iter().map(|r| r[1].clone()).collect();
    assert_eq!(
        got,
        [
            CellValue::Float(26.4554714622),
            CellValue::Float(1.10231131092),
            CellValue::Float(2.0),
            CellValue::Null,
            CellValue::Null,
            CellValue::Null,
            CellValue::Null,
            CellValue::Float(3.30693393277),
        ]
    );
}

#[test]
fn a_fixed_unit_reads_bare_numbers_and_a_cell_naming_its_own_unit_keeps_it() {
    let t = table(
        &["temp"],
        vec![
            vec![CellValue::Int(212)],
            vec![CellValue::Float(32.0)],
            vec![s("100 C")],
        ],
    );
    let spec = ConvertSpec {
        column: 0,
        from: FromUnit::Fixed(unit("f")),
        to: unit("c"),
    };
    let (values, out) = convert_values(&t, &spec).unwrap();
    assert_eq!(out.converted, 3);
    assert_eq!(
        values,
        [
            CellValue::Float(100.0),
            CellValue::Float(0.0),
            CellValue::Float(100.0)
        ]
    );
}

#[test]
fn a_unit_column_names_the_unit_per_row() {
    let t = table(
        &["amount", "unit"],
        vec![
            vec![CellValue::Int(1), s("km")],
            vec![CellValue::Int(1), s("mi")],
            vec![CellValue::Int(1), s("")],
            vec![CellValue::Int(1), s("kg")],
        ],
    );
    let spec = ConvertSpec {
        column: 0,
        from: FromUnit::Column(1),
        to: unit("m"),
    };
    let (values, out) = convert_values(&t, &spec).unwrap();
    assert_eq!(
        values,
        [
            CellValue::Float(1000.0),
            CellValue::Float(1609.344),
            CellValue::Null,
            CellValue::Null
        ]
    );
    assert_eq!(
        (out.converted, out.unreadable, out.other_quantity),
        (2, 1, 1)
    );
}

#[test]
fn english_and_european_decimals_are_settled_over_the_column() {
    let t = table(
        &["d"],
        vec![vec![s("1,200 km")], vec![s("2,500.5 km")], vec![s("10 km")]],
    );
    let spec = ConvertSpec {
        column: 0,
        from: FromUnit::InCells,
        to: unit("m"),
    };
    let (values, _) = convert_values(&t, &spec).unwrap();
    assert_eq!(values[0], CellValue::Float(1_200_000.0));
    assert_eq!(values[1], CellValue::Float(2_500_500.0));
}

#[test]
fn impossible_specs_are_refused() {
    let t = table(&["a", "b"], vec![vec![CellValue::Int(1), s("kg")]]);
    let refuse = |from, to: &str, column| {
        convert_values(
            &t,
            &ConvertSpec {
                column,
                from,
                to: unit(to),
            },
        )
        .unwrap_err()
    };
    assert_eq!(
        refuse(FromUnit::Fixed(unit("kg")), "m", 0),
        ConvertError::FixedOtherQuantity
    );
    assert_eq!(
        refuse(FromUnit::Column(0), "kg", 0),
        ConvertError::UnitColumnIsSource
    );
    assert_eq!(
        refuse(FromUnit::InCells, "kg", 5),
        ConvertError::NoSuchColumn
    );
}

#[test]
fn a_taken_name_is_numbered() {
    let mut t = table(&["w", "w_kg"], vec![vec![s("1 lb"), CellValue::Null]]);
    let spec = ConvertSpec {
        column: 0,
        from: FromUnit::InCells,
        to: unit("kg"),
    };
    assert_eq!(add_converted_column(&mut t, &spec).unwrap().name, "w_kg_2");
}

#[test]
fn a_recipe_step_converts_by_names_and_refuses_an_unknown_unit() {
    let recipe = |to: &str| {
        crate::data::recipe::Recipe::from_toml(&format!(
            "version = 1\n[[steps]]\nstep = \"convert_units\"\ncolumn = \"w\"\nto = \"{to}\"\n"
        ))
        .unwrap()
    };
    let mut t = table(&["w"], vec![vec![s("2 lb")]]);
    let out = crate::data::recipe::apply_recipe(&mut t, &recipe("kg"));
    assert_eq!(out[0].error, None);
    t.apply_edits();
    assert_eq!(t.rows[0][1], CellValue::Float(0.90718474));

    let mut t = table(&["w"], vec![vec![s("2 lb")]]);
    let out = crate::data::recipe::apply_recipe(&mut t, &recipe("parsec"));
    assert_eq!(out[0].error.as_deref(), Some("unknown unit `parsec`"));
    assert_eq!(t.col_count(), 1);
}
