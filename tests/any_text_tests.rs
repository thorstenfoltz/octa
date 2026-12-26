//! Cells hold anything: `€5`, NaN, the year 9999. An engine may find nothing in
//! them, it may not panic. A panic in a worker reads as "nothing found", and one
//! on the drawing thread closes the app with everything unsaved.
//!
//! Two guards. The first runs what reads cells over values that broke something
//! once. The second keeps the cause out of the source: a text cut at a byte that
//! can be in the middle of a letter. `text.get(..n)` answers `None` there,
//! `&text[..n]` panics.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use octa::data::*;

const TEXTS: &[&str] = &[
    "",
    " ",
    "\t\n",
    "€5",
    "5€",
    "12,5 €",
    "£1,200",
    "Ömer",
    "José",
    "über",
    "Москва",
    "日本",
    "🙂",
    "e\u{301}",
    "İ",
    "ß",
    "½",
    "%",
    "%a€",
    "-",
    "NaN",
    "inf",
    "-Infinity",
    "1e308",
    "1e999",
    "99999999999999999999999999",
    "0001-01-01",
    "9999-12-31 23:59:59.999999",
    "-262143-01-01",
    "2024-10-27T02:30:00+02:00",
    "2024-02-30",
    "25:61:61",
    "00:00:00.000000001",
    "٣٤٥",
    "=A1",
    "\u{0}",
    "\u{feff}a",
    "https://exämple.org/ü?q=€",
];

/// One column per kind of value, eight rows and more of everything difficult.
fn difficult_table() -> DataTable {
    let floats = [
        1.5,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::MIN,
        5e-324,
        -0.0,
        1e15,
    ];
    let ints = [0, 1, -1, 42, i64::MAX, i64::MIN, i64::MAX - 1, 100];
    let days = ["2024-02-29", "0001-01-01", "9999-12-31", "1970-01-01"];
    let clocks = [
        "2024-10-27 02:30:00",
        "0001-01-01 00:00:00",
        "9999-12-31 23:59:59.999999999",
        "1677-09-21 00:12:43.145224193",
    ];
    let times = [0, 1, 86_399_999_999_999, i64::MAX, i64::MIN];
    let mut t = DataTable::empty();
    t.columns = [
        ("text", "Utf8"),
        ("float €", "Float64"),
        ("größe", "Int64"),
        ("datum", "Date32"),
        ("zeit", "Timestamp(Microsecond, None)"),
        ("dauer", "Duration"),
        ("ok", "Boolean"),
        ("bytes", "Binary"),
    ]
    .map(|(name, ty)| ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    })
    .to_vec();
    t.rows = TEXTS
        .iter()
        .enumerate()
        .map(|(i, text)| {
            // Every eleventh row is empty but for its text.
            let or_null = |v: CellValue| if i % 11 == 10 { CellValue::Null } else { v };
            vec![
                CellValue::String((*text).into()),
                or_null(CellValue::Float(floats[i % floats.len()])),
                or_null(CellValue::Int(ints[i % ints.len()])),
                or_null(CellValue::Date(days[i % days.len()].into())),
                or_null(CellValue::DateTime(clocks[i % clocks.len()].into())),
                or_null(CellValue::Duration(times[i % times.len()])),
                or_null(CellValue::Bool(i % 2 == 0)),
                or_null(CellValue::Binary(text.as_bytes().to_vec())),
            ]
        })
        .collect();
    t
}

/// What panicked, by name, so one run lists them all.
#[derive(Default)]
struct Panics(Vec<String>);

impl Panics {
    fn check<T>(&mut self, name: impl FnOnce() -> String, run: impl FnOnce() -> T) {
        if catch_unwind(AssertUnwindSafe(|| drop(run()))).is_err() {
            self.0.push(name());
        }
    }

    fn none(self) {
        assert!(self.0.is_empty(), "panicked:\n{}", self.0.join("\n"));
    }
}

#[test]
fn reading_one_value_never_panics() {
    let t = difficult_table();
    let mut p = Panics::default();
    let mut cells: Vec<&CellValue> = t.rows.iter().flatten().collect();
    // Once per value: the rows repeat them.
    cells.sort_by_key(|c| format!("{c:?}"));
    cells.dedup_by_key(|c| format!("{c:?}"));
    for cell in &cells {
        let x = cell.to_string();
        let mut check = |what: &str, run: &dyn Fn()| p.check(|| format!("{what} {cell:?}"), run);
        check("units", &|| {
            units::parse_value(&x);
            units::detect_column(&[Some(x.as_str()); 12]);
        });
        check("formula", &|| {
            for formula in [x.clone(), format!("=A1{x}"), format!("{x}*2")] {
                evaluate_formula(&formula, &t);
            }
        });
        check("dates", &|| {
            timeline::to_secs(cell).map(timeline::format_secs);
            date_infer::read_iso(&x);
            date_infer::cell_days(cell);
            date_infer::label_in_language(&x);
            for zone in ["Europe/Berlin", "+05:30", "America/New_York"] {
                date_infer::utc_text(&x, zone);
                date_infer::moved_to_zone(cell, zone, "Asia/Tokyo");
            }
            times::parse_time(&x);
            times::parse_duration(&x);
        });
        check("chart", &|| {
            if let Some(v) = chart::cell_to_f64(cell) {
                chart::format_days_as_date(v);
                chart::format_seconds_as_datetime(v);
                benford::first_digit(v);
            }
        });
        check("text", &|| {
            mojibake::repair(&x);
            number_gaps::split_counter(&x);
            custom_order::fold(&x);
            links::detect_url(&x);
            links::resolve_file_path(&x, None);
            country_match::normalise(&x);
            copy_formats::parse_tsv(&x);
            geo_detect::cell_as_coord(cell);
            rename_map::parse_mapping(&x);
        });
        check("numbers", &|| {
            num_parse::classify_value(&x);
            for style in [
                num_parse::NumberStyle::English,
                num_parse::NumberStyle::European,
            ] {
                num_parse::parse_number(&x, style);
                num_parse::number_cell(&x, style);
            }
            num_parse::parse_number_relaxed(&x);
            num_parse::loses_leading_zero(&x);
            decimal::parse_decimal(&x, 38, 10);
            decimal::cell_decimal(cell, 18, 2);
            decimal::number_cell(&x);
            decimal::value_key(cell);
            decimal::wider_to_hold("Decimal128(5, 2)", cell);
            unit_convert::read_unit(&x);
            let _ = (bands::parse_edges(&x), partition::parse_size(&x));
        });
        check("codes", &|| {
            // A country and what follows it, of any length.
            for code in [
                "", "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "GB",
                "HR", "HU", "IE", "IT", "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI",
                "SK",
            ] {
                for id in [format!("{code}{x}"), format!("{code}123B{x}")] {
                    id_checks::iban_ok(&id);
                    id_checks::vat_ok(&id);
                }
            }
            id_checks::card_ok(&x);
            id_checks::gtin_ok(&x);
            id_checks::email_ok(&x);
            sepa::latin(&x);
            sepa::bic_ok(&x);
            reference::country_code(&x);
            reference::names::currency_code(&x);
            reference::inflation::area_of(&x);
        });
        check("types", &|| {
            for ty in [
                "Int64",
                "Float64",
                "Boolean",
                "Date32",
                "Timestamp(Microsecond, None)",
                "Timestamp(Microsecond, Some(\"Europe/Berlin\"))",
                "Time",
                "Duration",
                "Binary",
                "Decimal128(18, 2)",
                "Utf8",
            ] {
                can_convert_value(cell, ty);
                convert_value(cell, ty);
                times::typed_cell(ty, &x);
                date_infer::utc_cell(cell, ty);
                zone_save::zoned_text(cell, ty);
            }
            // The text as the name of a type, as a file may have it.
            type_label(&x);
            timestamp_timezone(&x);
            decimal::decimal_parts(&x);
            times::type_from_name(&x);
        });
        check("names", &|| {
            shapes::shape_of(&x, shapes::ShapeDetail::Exact);
            value_frequency::words(&x);
            partition::hive_dir_name(&x, &x);
            partition::sheet_name(&x, &mut Vec::new());
            spatial_join::prefix_for(&x);
            json_util::parse_json_edit(&x);
            json_util::parent_and_key(&x);
            hex_decode(&x);
            wildcard_to_regex(&x);
        });
        check("natural sort", &|| {
            for other in TEXTS {
                natural_sort::cmp_natural(&x, other);
            }
        });
    }
    p.none();
}

#[test]
fn reading_a_whole_column_never_panics() {
    let t = difficult_table();
    let mut p = Panics::default();
    let rows: Vec<usize> = (0..t.row_count()).collect();
    for (c, info) in t.columns.iter().enumerate() {
        let own: Vec<CellValue> = t.rows.iter().map(|r| r[c].clone()).collect();
        let cells: Vec<&CellValue> = own.iter().collect();
        let ty = &info.data_type;
        let mut check = |what: &str, run: &dyn Fn()| {
            p.check(|| format!("{what} on {}", info.name), run);
        };
        check("benford", &|| {
            let _ = benford::analyse(&cells, ty);
        });
        check("coverage", &|| drop(calendar_coverage::analyse(&cells, ty)));
        check("gaps", &|| drop(number_gaps::analyse(&cells, ty)));
        check("mojibake", &|| drop(mojibake::scan_column(&own)));
        check("fill series", &|| {
            let guess = fill_series::guess(&own);
            drop(fill_series::values(&guess, &own, 50));
        });
        check("timeline", &|| {
            for end in 0..t.col_count() {
                let line = timeline::build(&t, &rows, c, Some(end), None, None);
                let pairs = timeline::overlaps(&line);
                drop(timeline::overlaps_table(&line, &pairs));
            }
        });
    }
    let mut check = |what: &str, run: &dyn Fn()| p.check(|| what.to_string(), run);
    check("clean-up", &|| {
        drop(cleanup::suggest_cleanups(
            &t,
            &Default::default(),
            &AtomicBool::new(false),
        ));
    });
    check("missing", &|| drop(missingness::section_table(&t)));
    check("header rows", &|| {
        let _ = header_rows::suggest(&t);
    });
    check("transpose", &|| drop(transpose::transpose_table(&t)));
    check("coverage table", &|| {
        drop(calendar_coverage::section_table(&t));
    });
    check("gap table", &|| drop(number_gaps::section_table(&t)));
    check("places", &|| {
        country_match::detect_country_column(&t);
        geo_detect::detect_lat_lon(&t);
        timeline::detect(&t);
    });
    check("trim", &|| {
        let mut t = t.clone();
        trim::trim_string_columns(&mut t);
        trim::clean_headers(&mut t);
    });
    p.none();
}

/// Cuts of something that is not text, or at a place known to be the start of a
/// letter. `(file, part of the line)`, grouped by why.
const ALLOWED: &[(&str, &str)] = &[
    // Bytes, or a list of rows, columns or names.
    ("src/app/dialogs/fill_series.rs", "&rows[..rows.len()"),
    ("src/cloud/webdav.rs", "&segments[..segments.len()"),
    ("src/data/binary_kind.rs", "bytes[.."),
    ("src/data/date_infer.rs", "&non_null[..non_null.len()"),
    ("src/data/encoding.rs", "head[..head.len()"),
    ("src/data/encoding.rs", "&bytes[..bytes.len()"),
    ("src/data/id_checks.rs", "!b[..2]"),
    ("src/data/id_checks.rs", "d[..7]"),
    ("src/data/id_checks.rs", "d[..8].iter()"),
    ("src/data/id_checks.rs", "&d[..9]"),
    ("src/data/id_checks.rs", "&d[1..8]"),
    ("src/data/distribution_compare.rs", "&v[..half]"),
    ("src/data/id_checks.rs", "d?[..10]"),
    ("src/data/sepa.rs", "b[..6]"),
    ("src/db/fetch_table.rs", "parts[..parts.len() - 2]"),
    ("src/formats/fwf_reader.rs", "rows.len().min(SAMPLE_LINES)"),
    ("src/formats/hdf5_reader.rs", "&bytes[.."),
    ("src/formats/mail/pst_reader.rs", "b[..4]"),
    ("src/formats/xpt_writer.rs", "e[..2]"),
    ("src/formats/xpt_writer.rs", "name.as_bytes()[.."),
    ("src/reference/mod.rs", "b[..4]"),
    ("src/view_modes/compare/hash.rs", "digest[..8]"),
    // Digits, hex or letters without accents, checked or made just before.
    ("src/data/id_checks.rs", "&s[..2]"),
    ("src/data/id_checks.rs", "&s[..4]"),
    ("src/data/id_checks.rs", "body[..2]"),
    ("src/data/id_checks.rs", "&body[..8]"),
    ("src/data/id_checks.rs", "body[..9]"),
    ("src/data/id_checks.rs", "&body[1..8]"),
    ("src/data/reference/places.rs", "m[..5]"),
    ("src/data/test_data.rs", "&h[..8]"),
    ("src/data/transform/anonymize.rs", "&hex[..32]"),
    ("src/data/zone_save.rs", "&clock[..10]"),
    ("src/db/sigv4.rs", "&amz_date[..8]"),
    ("src/formats/einvoice.rs", "&s[..4]"),
    ("src/git/mod.rs", "&oid[..2]"),
    // The length of a piece that was just found at this end of the text.
    ("src/db/elastic.rs", "text[..text.len() - trimmed.len()]"),
    (
        "src/formats/compression.rs",
        "name[..name.len() - suf.len()]",
    ),
    ("src/formats/log/logfmt.rs", "v[1..v.len() - 1]"),
    (
        "src/formats/xml_reader.rs",
        "&text[..text.len() - text.trim_start()",
    ),
    ("src/sql/explain/mod.rs", "e[1..e.len() - 1]"),
    ("src/sql/format.rs", "&line[..line.len() - body.len()]"),
    ("src/sql/format.rs", "trimmed[..trimmed.len() - 1]"),
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs")
            && !path.to_string_lossy().ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
}

/// `text[..5]`, `text[..other.len()]`, `text[..text.len().min(9)]` and
/// `text[text.len() - n..]`: a length that has nothing to do with this text.
fn risky_cut() -> regex::Regex {
    regex::Regex::new(
        r"\[\.\.=?\s*[\w.?]+\.len\(\)|\[[\w.()]+\.len\(\)\s*-[^\]]*\.\.|\[1?\.\.=?\s*([2-9]|\d\d+)\]|\[1\.\.[\w.]+\.len\(\)",
    )
    .unwrap()
}

#[test]
fn no_text_is_cut_at_a_length_of_something_else() {
    let cut = risky_cut();
    for risky in [
        "head[..head.len().min(9)]",
        "s[..pat.len()].eq(pat)",
        "s[s.len() - pat.len()..]",
        "&preview[..57]",
        "sql[..5]",
    ] {
        assert!(cut.is_match(risky), "the guard has to see {risky}");
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    assert!(files.len() > 500, "only {} files", files.len());
    let mut used = vec![false; ALLOWED.len()];
    let mut found = Vec::new();
    for path in files {
        let name = path.strip_prefix(root).unwrap().to_string_lossy();
        let name = name.replace('\\', "/");
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.starts_with("//") || !cut.is_match(line) {
                continue;
            }
            match ALLOWED
                .iter()
                .position(|(file, part)| *file == name && line.contains(part))
            {
                Some(i) => used[i] = true,
                None => found.push(format!("{name}:{}: {line}", n + 1)),
            }
        }
    }
    assert!(
        found.is_empty(),
        "these panic when a letter of several bytes is at the cut. Use `text.get(..n)`, \
         `split_at_checked` or `strip_prefix`, or say in ALLOWED why it cannot happen:\n{}",
        found.join("\n")
    );
    let stale: Vec<_> = ALLOWED.iter().zip(&used).filter(|(_, u)| !**u).collect();
    assert!(stale.is_empty(), "no longer in the source: {stale:?}");
}
