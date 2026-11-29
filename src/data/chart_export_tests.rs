//! Unit tests for [`chart_export`](chart_export). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use crate::data::chart::{BoxSummary, ChartPrep, ChartSeries, XAxisKind};

fn prep_lines() -> ChartPrep {
    ChartPrep {
        data: ChartData::Lines {
            categories: None,
            series: vec![ChartSeries {
                name: "y".into(),
                points: vec![[0.0, 1.0], [1.0, 2.0], [2.0, 1.5]],
            }],
        },
        total_rows: 3,
        used_rows: 3,
        x_label: "x".into(),
        y_label: "y".into(),
        x_axis_kind: XAxisKind::Numeric,
        y_axis_kind: XAxisKind::Numeric,
    }
}

#[test]
fn svg_emits_well_formed_root() {
    let svg = to_svg(
        &prep_lines(),
        &ExportOptions {
            title: "T".into(),
            x_label: "X".into(),
            y_label: "Y".into(),
            legend: LegendPosition::Off,
            series: vec![ResolvedSeries {
                display_name: "y".into(),
                color: None,
            }],
            pareto: false,
        },
    );
    assert!(svg.starts_with("<svg"));
    assert!(svg.contains("</svg>"));
    assert!(svg.contains(">T<"));
}

#[test]
fn svg_includes_legend_when_position_set() {
    let svg = to_svg(
        &prep_lines(),
        &ExportOptions {
            title: String::new(),
            x_label: "X".into(),
            y_label: "Y".into(),
            legend: LegendPosition::TopRight,
            series: vec![ResolvedSeries {
                display_name: "my-legend".into(),
                color: None,
            }],
            pareto: false,
        },
    );
    assert!(svg.contains(">my-legend<"), "{svg}");
}

#[test]
fn svg_escapes_special_chars() {
    let svg = to_svg(
        &prep_lines(),
        &ExportOptions {
            title: "a & b < c".into(),
            x_label: "X".into(),
            y_label: "Y".into(),
            legend: LegendPosition::Off,
            series: Vec::new(),
            pareto: false,
        },
    );
    assert!(svg.contains("a &amp; b &lt; c"));
}

#[test]
fn png_decodes_to_non_empty_buffer() {
    let svg = to_svg(
        &prep_lines(),
        &ExportOptions {
            title: "T".into(),
            x_label: "X".into(),
            y_label: "Y".into(),
            legend: LegendPosition::Off,
            series: Vec::new(),
            pareto: false,
        },
    );
    let png = to_png(&svg, 1.0).unwrap();
    // PNG signature: 89 50 4E 47 0D 0A 1A 0A
    assert_eq!(&png[..4], b"\x89PNG");
}

#[test]
fn pdf_starts_with_magic() {
    let svg = to_svg(
        &prep_lines(),
        &ExportOptions {
            title: "T".into(),
            x_label: "X".into(),
            y_label: "Y".into(),
            legend: LegendPosition::Off,
            series: Vec::new(),
            pareto: false,
        },
    );
    let pdf = to_pdf(&svg).unwrap();
    assert_eq!(&pdf[..4], b"%PDF");
}

#[test]
fn box_summary_serialises() {
    let prep = ChartPrep {
        data: ChartData::Boxes(vec![BoxSummary {
            name: "v".into(),
            lower_whisker: 1.0,
            q1: 2.0,
            median: 3.0,
            q3: 4.0,
            upper_whisker: 5.0,
        }]),
        total_rows: 5,
        used_rows: 5,
        x_label: "Series".into(),
        y_label: "Value".into(),
        x_axis_kind: XAxisKind::Numeric,
        y_axis_kind: XAxisKind::Numeric,
    };
    let svg = to_svg(
        &prep,
        &ExportOptions {
            title: String::new(),
            x_label: "Series".into(),
            y_label: "Value".into(),
            legend: LegendPosition::Off,
            series: vec![ResolvedSeries {
                display_name: "v".into(),
                color: None,
            }],
            pareto: false,
        },
    );
    assert!(svg.contains("<rect"));
    assert!(svg.contains(">v<"));
}

fn blank_opts() -> ExportOptions {
    ExportOptions {
        title: String::new(),
        x_label: String::new(),
        y_label: String::new(),
        legend: LegendPosition::Off,
        series: Vec::new(),
        pareto: false,
    }
}

#[test]
fn a_heatmap_exports_one_rect_per_filled_cell_and_renders() {
    use crate::data::CellValue;
    let prep = crate::data::chart::heatmap_prep(
        vec![
            crate::data::chart::HeatGroup {
                x: CellValue::String("a".into()),
                y: CellValue::String("p".into()),
                value: Some(1.0),
                rows: 1,
            },
            crate::data::chart::HeatGroup {
                x: CellValue::String("b".into()),
                y: CellValue::String("p".into()),
                value: Some(3.0),
                rows: 2,
            },
            crate::data::chart::HeatGroup {
                x: CellValue::String("b".into()),
                y: CellValue::String("q".into()),
                value: Some(-2.0),
                rows: 1,
            },
        ],
        "x",
        "y",
        4,
        200,
    )
    .unwrap();
    let svg = to_svg(&prep, &blank_opts());
    assert_eq!(svg.matches(r#"class="cell""#).count(), 3);
    assert!(to_png(&svg, 1.0).is_ok());
}

#[test]
fn a_calendar_exports_one_rect_per_day_across_years() {
    let prep = crate::data::chart::calendar_prep(
        vec![(19_722, 1.0), (19_723, 2.0), (20_088, 5.0)],
        "d",
        "v",
        3,
    )
    .unwrap();
    let svg = to_svg(&prep, &blank_opts());
    assert_eq!(svg.matches(r#"class="cell""#).count(), 3);
    assert!(svg.contains(">2023<") && svg.contains(">2024<"));
    assert!(to_png(&svg, 1.0).is_ok());
}

#[test]
fn a_pareto_export_draws_the_share_line_and_its_percent_scale() {
    let prep = ChartPrep {
        data: ChartData::Bars {
            categories: vec!["a".into(), "b".into()],
            series: vec![ChartSeries {
                name: "revenue".into(),
                points: vec![[0.0, 75.0], [1.0, 25.0]],
            }],
        },
        ..prep_lines()
    };
    let plain = to_svg(&prep, &blank_opts());
    assert!(!plain.contains("<polyline"), "a bar chart has no line");
    let svg = to_svg(&prep, &blank_opts().with_pareto(true));
    assert!(svg.contains("<polyline") && svg.contains(">100%<"), "{svg}");
}

/// The number in `attr="..."` right after `at`.
fn number_after(svg: &str, at: usize, attr: &str) -> f64 {
    let rest = &svg[at..];
    let start = rest.find(&format!("{attr}=\"")).unwrap() + attr.len() + 2;
    rest[start..].split('"').next().unwrap().parse().unwrap()
}

fn point_xs(svg: &str) -> Vec<f64> {
    svg.match_indices("<circle ")
        .map(|(at, _)| number_after(svg, at, "cx"))
        .collect()
}

fn label_x(svg: &str, label: &str) -> f64 {
    let end = svg.find(&format!(">{label}</text>")).unwrap();
    number_after(svg, svg[..end].rfind("<text ").unwrap(), "x")
}

fn categorical(scatter: bool, points: Vec<[f64; 2]>) -> ChartPrep {
    let categories = Some(vec!["Jan".into(), "Feb".into(), "Mar".into()]);
    let series = vec![ChartSeries {
        name: "y".into(),
        points,
    }];
    ChartPrep {
        data: if scatter {
            ChartData::Scatter { categories, series }
        } else {
            ChartData::Lines { categories, series }
        },
        ..prep_lines()
    }
}

#[test]
fn each_category_label_sits_under_its_point_in_a_line_or_scatter_export() {
    for scatter in [false, true] {
        let full = to_svg(
            &categorical(scatter, vec![[0.0, 1.0], [1.0, 2.0], [2.0, 3.0]]),
            &blank_opts(),
        );
        let xs = point_xs(&full);
        for (x, label) in xs.iter().zip(["Jan", "Feb", "Mar"]) {
            assert!((x - label_x(&full, label)).abs() < 0.1, "{label}: {full}");
        }
        // Jan has no value: Feb and Mar keep their places all the same.
        let gap = to_svg(
            &categorical(scatter, vec![[1.0, 2.0], [2.0, 3.0]]),
            &blank_opts(),
        );
        assert_eq!(point_xs(&gap), xs[1..], "scatter: {scatter}");
    }
}
