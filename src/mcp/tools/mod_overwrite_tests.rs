//! A tool that writes back over the file it read must have read all of it. Written
//! back, a capped read shortens the file and still reports success.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::*;

fn ctx() -> ToolContext {
    ToolContext {
        allow_existing_writes: true,
        ..ToolContext::for_mcp(Some(1000), 65536, true, false, vec![], false, 0)
    }
}

/// Five rows, against a cap of three that the caller holds.
fn long_csv(dir: &Path) -> PathBuf {
    let path = dir.join("long.csv");
    std::fs::write(&path, "id,name\n1,a\n2,b\n3,c\n4,d\n5,e\n").unwrap();
    path
}

fn params<P: serde::de::DeserializeOwned>(value: Value) -> P {
    serde_json::from_value(value).unwrap()
}

type Overwrite = fn(&ToolContext, &Path) -> anyhow::Result<Value>;

/// Every tool that can write over its own input.
fn overwriting_tools() -> Vec<(&'static str, Overwrite)> {
    vec![
        ("edit_table", |ctx, f| {
            edit_table::run(
                ctx,
                &params(json!({"path": f, "set": [{"row": 0, "col": "name", "value": "z"}]})),
            )
        }),
        ("transform_columns", |ctx, f| {
            transform_columns::run(
                ctx,
                &params(json!({"path": f, "rename": [{"from": "name", "to": "n"}]})),
            )
        }),
        ("anonymize", |ctx, f| {
            anonymize::run(
                ctx,
                &params(json!({"path": f, "rules": [
                    {"columns": "name", "strategy": {"type": "hash", "algo": "sha256"}}
                ]})),
            )
        }),
        ("pseudonymize", |ctx, f| {
            // PATH is set everywhere, and it is only ever a password here.
            pseudonymize::run(
                ctx,
                &params(json!({"path": f, "columns": ["name"], "output_path": f,
                               "key_file": f.with_extension("zip"), "password_env": "PATH"})),
            )
        }),
        ("convert", |ctx, f| {
            convert::run(ctx, &params(json!({"input": f, "output": f})))
        }),
        ("write_table append", |ctx, f| {
            write_table::run(
                ctx,
                &params(json!({
                    "path": f,
                    "columns": [{"name": "id"}, {"name": "name"}],
                    "rows": [[6, "f"]],
                    "mode": "append",
                })),
            )
        }),
    ]
}

#[test]
fn no_tool_shortens_the_file_it_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = long_csv(dir.path());
    let before = std::fs::read(&path).unwrap();
    let _cap = octa::formats::ThreadRowCap::new(3);
    for (name, tool) in overwriting_tools() {
        let result = tool(&ctx(), &path);
        let err = format!(
            "{:#}",
            result.err().unwrap_or_else(|| panic!("{name} wrote"))
        );
        assert!(err.contains("unlimited"), "{name}: {err}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{name}");
    }
}

/// The same path by another spelling is the same file.
#[test]
fn a_relative_path_to_the_same_file_is_refused_too() {
    let dir = tempfile::tempdir_in("target").unwrap();
    let path = long_csv(dir.path());
    let relative = path
        .strip_prefix(std::env::current_dir().unwrap())
        .unwrap()
        .to_path_buf();
    let before = std::fs::read(&path).unwrap();
    let _cap = octa::formats::ThreadRowCap::new(3);
    let p = params(json!({"input": path, "output": relative}));
    assert!(convert::run(&ctx(), &p).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// Refusing is about the input. A file read whole is edited as before, and writing
/// part of it somewhere else leaves the input alone.
#[test]
fn a_whole_file_and_another_target_are_still_written() {
    let dir = tempfile::tempdir().unwrap();
    for (name, tool) in overwriting_tools() {
        let path = long_csv(dir.path());
        tool(&ctx(), &path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
    }

    let path = long_csv(dir.path());
    let before = std::fs::read(&path).unwrap();
    let out = dir.path().join("elsewhere.csv");
    let _cap = octa::formats::ThreadRowCap::new(3);
    let answer = transform_columns::run(
        &ctx(),
        &params(json!({"path": path, "output_path": out, "drop": ["name"]})),
    )
    .unwrap();
    assert_eq!(answer["rows_written"], 3);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// A file a tool writes back keeps its separator, decimal mark, character set
/// and byte order mark. Every tool wrote commas, points and UTF-8 before.
#[test]
fn a_file_written_back_stays_written_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let text = "id;name;preis\n1;M\u{fc}ller;1,5\n2;Bj\u{f6}rk;20,25\n";
    let (latin, _, _) = encoding_rs::WINDOWS_1252.encode(text);
    let marked = [b"\xEF\xBB\xBF", text.as_bytes()].concat();
    for (name, tool) in overwriting_tools() {
        // Converting is the one that asks for a new layout. Appending needs the
        // file's columns, and has its own test.
        if name == "convert" || name == "write_table append" {
            continue;
        }
        for (bytes, is_latin) in [(latin.to_vec(), true), (marked.clone(), false)] {
            let path = dir.path().join("de.csv");
            std::fs::write(&path, &bytes).unwrap();
            let _ = std::fs::remove_file(path.with_extension("zip"));
            tool(&ctx(), &path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let after = std::fs::read(&path).unwrap();
            let shown = String::from_utf8_lossy(&after);
            assert!(shown.contains(";1,5\n"), "{name}: {shown}");
            assert!(shown.contains(";20,25\n"), "{name}: {shown}");
            assert_eq!(after.starts_with(b"\xEF\xBB\xBF"), !is_latin, "{name}");
            if matches!(name, "transform_columns") {
                assert_eq!(after.contains(&0xfc), is_latin, "{name}");
            }
        }
    }
}

#[test]
fn appended_rows_are_written_like_the_rest_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("de.csv");
    let append = |extra: Value| {
        let mut call = json!({
            "path": path, "mode": "append", "rows": [[3, "x", 2.5]],
            "columns": [{"name": "id"}, {"name": "name"}, {"name": "preis"}],
        });
        call.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        write_table::run(&ctx(), &params(call)).unwrap();
        std::fs::read(&path).unwrap()
    };
    let before = b"id;name;preis\n1;M\xfcller;1,5\n".to_vec();
    std::fs::write(&path, &before).unwrap();
    assert_eq!(append(json!({})), [&before[..], b"3;x;2,5\n"].concat());
    // A character set the caller names wins over the file's own.
    std::fs::write(&path, &before).unwrap();
    assert_eq!(
        append(json!({"encoding": "utf-8"})),
        "id;name;preis\n1;M\u{fc}ller;1,5\n3;x;2,5\n".as_bytes()
    );
}

/// The file keeps its character set, so text outside it is refused with the
/// way out, and the file is left alone.
#[test]
fn text_the_file_cannot_hold_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("de.csv");
    let before = b"id;name\n1;M\xfcller\n2;J\xe4ger\n".to_vec();
    std::fs::write(&path, &before).unwrap();
    let edit = json!({"path": path, "set": [{"row": 0, "col": "name", "value": "\u{65e5}"}]});
    let err = format!("{:#}", edit_table::run(&ctx(), &params(edit)).unwrap_err());
    assert!(err.contains("UTF-8 first"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// A cast went through JSON and back, which turned 1 into the text `1.0` and
/// left a 1 cast to true/false a number.
#[test]
fn a_cast_follows_change_type() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.csv");
    let out = dir.path().join("out.csv");
    std::fs::write(&path, "id,flag,price,code\n1,1,2.50,7\n3,0,4,9\n").unwrap();
    let call = json!({"path": path, "output_path": out, "cast": [
        {"column": "id", "type": "Utf8"},
        {"column": "flag", "type": "Boolean"},
        {"column": "price", "type": "Float64"},
        {"column": "code", "type": "Int32"},
    ]});
    transform_columns::run(&ctx(), &params(call)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "id,flag,price,code\n1,true,2.5,7\n3,false,4.0,9\n"
    );
}
