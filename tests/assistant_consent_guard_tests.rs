//! Every tool reaches a saved connection through a `ToolContext` lookup,
//! which asks the user first (`src/mcp/tools/consent.rs`). A tool reading the
//! connection lists itself would skip the question, so this fails on one
//! until it uses the lookup or is listed here with its reason.

use std::path::Path;

/// Tools that read a list themselves, and why that asks nothing.
const ALLOWED: &[(&str, &str)] = &[
    (
        "list_db_connections.rs",
        "names from Settings, contacts nothing",
    ),
    (
        "list_api_connections.rs",
        "names from Settings, contacts nothing",
    ),
    ("list_libraries.rs", "names from Settings, contacts nothing"),
];

const LISTS: &[&str] = &[
    ".db_connections",
    ".api_connections",
    "cloud_connections",
    "ctx.libraries",
];

/// The lines of `text` that read a connection list, comments left out.
fn reads(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        // The lookup itself, not a read of the list.
        .filter(|l| !l.contains("libraries_env"))
        .filter(|l| LISTS.iter().any(|f| l.contains(f)))
        .map(str::to_string)
        .collect()
}

#[test]
fn the_scan_sees_a_read() {
    assert_eq!(
        reads("let c = ctx\n    .db_connections\n    .iter();").len(),
        1
    );
    assert!(reads("ctx.libraries_env(q, &[])?;").is_empty());
    assert!(reads("// ctx.db_connections in a comment").is_empty());
}

#[test]
fn no_tool_reads_the_connection_lists_itself() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp/tools");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "mod.rs" {
            continue;
        }
        if ALLOWED.iter().any(|(f, _)| *f == name) {
            continue;
        }
        for line in reads(&std::fs::read_to_string(&path).unwrap()) {
            found.push(format!("{name}: {line}"));
        }
    }
    assert!(
        found.is_empty(),
        "use the ToolContext lookups (they ask the user first):\n{}",
        found.join("\n")
    );
}
