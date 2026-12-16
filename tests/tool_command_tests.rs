//! Every command-line tool starts through `octa::platform::tool_command`.
//! A bare `Command::new("az")` finds no `az.cmd` on Windows and flashes a
//! console window there; Linux CI shows neither.

use std::path::Path;

/// Files that start something else: the helper itself, and desktop programs
/// of one system.
const ALLOWED: [&str; 3] = [
    "src/platform.rs",
    "src/app/dialogs/settings.rs",
    "src/app/update_check/install_unix.rs",
];

fn scan(dir: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.to_string_lossy().replace('\\', "/");
        if path.is_dir() {
            scan(&path, found);
        } else if name.ends_with(".rs")
            && !name.ends_with("_tests.rs")
            && !ALLOWED.iter().any(|a| name.ends_with(a))
        {
            let text = std::fs::read_to_string(&path).unwrap();
            let lines = text.lines().enumerate();
            let bare = lines.filter(|(_, l)| l.contains("Command::new("));
            found.extend(bare.map(|(i, l)| format!("{name}:{}: {}", i + 1, l.trim())));
        }
    }
}

#[test]
fn tools_start_through_the_shared_helper() {
    let mut found = Vec::new();
    scan(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(
        found.is_empty(),
        "use octa::platform::tool_command:\n{}",
        found.join("\n")
    );
}
