use serde_json::json;

use super::*;

fn ctx() -> ToolContext {
    ToolContext {
        allow_existing_writes: true,
        ..ToolContext::for_mcp(Some(1000), 65536, true, false, vec![], false, 0)
    }
}

/// `amount -> status` beside a `status` column wrote a file with two columns
/// of one name, which no reader can tell apart.
#[test]
fn a_rename_onto_a_name_in_use_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orders.csv");
    std::fs::write(&path, "id,amount,status\n1,2.5,open\n").unwrap();
    let before = std::fs::read(&path).unwrap();
    let run = |rename: Value| {
        let p: Params = serde_json::from_value(json!({"path": path, "rename": rename})).unwrap();
        super::run(&ctx(), &p)
    };

    let err = run(json!([{"from": "amount", "to": "status"}])).unwrap_err();
    assert!(format!("{err:#}").contains("`status`"), "{err:#}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "nothing written");

    // Swapping two names through a spare one ends with every name once.
    run(json!([
        {"from": "amount", "to": "tmp"},
        {"from": "status", "to": "amount"},
        {"from": "tmp", "to": "status"}
    ]))
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("id,status,amount\n"), "{text}");
}

/// A value that does not convert kept its text, which a typed file writes
/// empty, and with no `output_path` that was the source itself. Refused now
/// (user, 2026-12-20), naming the column, the count and the first value.
#[test]
fn a_cast_with_values_that_do_not_convert_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orders.csv");
    std::fs::write(&path, "id,qty,day\n1,3,2026-01-02\n2,10.1,someday\n3,c1,\n").unwrap();
    let before = std::fs::read(&path).unwrap();
    let out = dir.path().join("orders.parquet");
    let cast = |column: &str, ty: &str| {
        let p: Params = serde_json::from_value(json!({
            "path": path, "output_path": out, "cast": [{"column": column, "type": ty}]
        }))
        .unwrap();
        super::run(&ctx(), &p)
    };

    let err = format!("{:#}", cast("qty", "Int64").unwrap_err());
    assert!(err.contains("`qty`") && err.contains("2 value(s)"), "{err}");
    assert!(err.contains("`10.1` in row 2"), "{err}");
    let err = format!("{:#}", cast("day", "Date32").unwrap_err());
    assert!(
        err.contains("`someday` in row 2"),
        "an empty cell is no failure: {err}"
    );
    assert!(!out.exists(), "nothing written");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // Text takes anything, and a column that converts whole is written.
    cast("qty", "Utf8").unwrap();
    cast("id", "Int32").unwrap();
    assert!(out.exists());
}

/// `zoneless_as: "text"` asks for the zone-less values to stay text, so they
/// do not refuse the cast; a value that is no date still does.
#[test]
fn zone_less_values_kept_as_text_on_request_do_not_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trips.csv");
    let out = dir.path().join("out.csv");
    let cast = |text: &str| {
        std::fs::write(&path, text).unwrap();
        let p: Params = serde_json::from_value(json!({
            "path": path, "output_path": out, "zoneless_as": "text",
            "cast": [{"column": "pickup", "type": "Timestamp(Microsecond, None)"}]
        }))
        .unwrap();
        super::run(&ctx(), &p)
    };
    let rows = "pickup\n2020-07-01 07:35:48 UTC\n2020-07-01 09:35:48\n";
    let answer = cast(rows).unwrap();
    assert_eq!(answer["date_casts"][0]["kept_as_text"], 1, "{answer}");

    let err = format!("{:#}", cast(&format!("{rows}abc\n")).unwrap_err());
    assert!(err.contains("1 value(s)"), "{err}");
}
