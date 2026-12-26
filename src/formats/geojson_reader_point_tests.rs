use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

#[test]
fn points_from_lat_lon_columns() {
    let mut t = DataTable::empty();
    for n in ["lat", "lon"] {
        t.columns.push(ColumnInfo {
            name: n.to_string(),
            data_type: "Float64".to_string(),
        });
    }
    t.rows = vec![
        vec![CellValue::Float(51.5), CellValue::Float(-0.12)],
        vec![CellValue::Null, CellValue::Float(2.0)], // missing lat -> None
    ];
    let feats = points_to_features(&t, 0, 1);
    assert_eq!(feats.len(), 2);
    match &feats[0].geometry {
        Some(GeoGeometry::Point(p)) => {
            assert!((p.x() - (-0.12)).abs() < 1e-9); // x = lon
            assert!((p.y() - 51.5).abs() < 1e-9); // y = lat
        }
        other => panic!("expected point, got {other:?}"),
    }
    assert!(feats[1].geometry.is_none());
}

/// GDAL writes an empty point as `[]`; a broken export can cut a position short.
/// Neither may cost the other features, or end the program.
#[test]
fn a_feature_without_a_whole_position_has_no_geometry() {
    let feature = |n: u8, geometry: &str| {
        format!(r#"{{"type":"Feature","properties":{{"n":{n}}},"geometry":{{"type":{geometry}}}}}"#)
    };
    let read = |features: &[String]| {
        let all = features.join(",");
        let text = format!(r#"{{"type":"FeatureCollection","features":[{all}]}}"#);
        read_str_with_features(&text, "test").unwrap()
    };
    let whole = feature(1, r#""Point","coordinates":[13.4,52.5]"#);
    for broken in [
        r#""Point","coordinates":[]"#,
        r#""LineString","coordinates":[[1,2],[3]]"#,
        r#""Polygon","coordinates":[[[1,2],[3],[1,2]]]"#,
        r#""MultiPolygon","coordinates":[[[[1,2],[3],[1,2]]]]"#,
    ] {
        let (table, extras) = read(&[whole.clone(), feature(2, broken)]);
        assert_eq!(table.row_count(), 2, "{broken}");
        let shown = |row| table.get(row, 0).unwrap().to_string();
        assert_eq!(
            (shown(0).as_str(), shown(1).as_str()),
            ("POINT(13.4 52.5)", "")
        );
        assert!(extras.features[0].geometry.is_some());
        assert!(extras.features[1].geometry.is_none(), "{broken}");
    }
}
