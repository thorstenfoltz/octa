//! Integration tests for `octa --dedupe FILE [--dedupe-on ...] [--dedupe-keep ...]`.

use std::io::Write;
use std::process::Command;

/// The binary on a config folder of its own, so no run touches the real one.
fn octa(dir: &std::path::Path) -> Command {
    let mut octa = Command::new(env!("CARGO_BIN_EXE_octa"));
    octa.env("OCTA_CONFIG_DIR", dir.join("config"));
    octa
}

fn write_csv(dir: &std::path::Path) -> std::path::PathBuf {
    let csv_path = dir.join("rows.csv");
    let mut f = std::fs::File::create(&csv_path).unwrap();
    writeln!(f, "id,city").unwrap();
    writeln!(f, "1,Berlin").unwrap();
    writeln!(f, "1,Berlin").unwrap(); // exact duplicate of row 1
    writeln!(f, "2,Berlin").unwrap(); // same city, different id
    drop(f);
    csv_path
}

#[test]
fn dedupe_whole_row_removes_exact_duplicate() {
    let dir = tempfile::tempdir().unwrap();
    let csv_path = write_csv(dir.path());

    let out = octa(dir.path())
        .arg("--dedupe")
        .arg(&csv_path)
        .args(["-f", "csv"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    // Header + the two distinct rows (one exact duplicate dropped).
    assert_eq!(lines[0], "id,city");
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1], "1,Berlin");
    assert_eq!(lines[2], "2,Berlin");
    // Summary on stderr.
    assert!(String::from_utf8_lossy(&out.stderr).contains("1 duplicate"));
}

#[test]
fn dedupe_on_column_keeps_first() {
    let dir = tempfile::tempdir().unwrap();
    let csv_path = write_csv(dir.path());

    // Keying only on `city` collapses all three rows (all Berlin) to one.
    let out = octa(dir.path())
        .arg("--dedupe")
        .arg(&csv_path)
        .args(["--dedupe-on", "city", "--dedupe-keep", "first", "-f", "csv"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2); // header + first Berlin row
    assert_eq!(lines[1], "1,Berlin");
}

#[test]
fn dedupe_on_column_keeps_last() {
    let dir = tempfile::tempdir().unwrap();
    let csv_path = write_csv(dir.path());

    let out = octa(dir.path())
        .arg("--dedupe")
        .arg(&csv_path)
        .args(["--dedupe-on", "city", "--dedupe-keep", "last", "-f", "csv"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1], "2,Berlin"); // last Berlin row survives
}

#[test]
fn dedupe_unknown_column_errors() {
    let dir = tempfile::tempdir().unwrap();
    let csv_path = write_csv(dir.path());
    let out = octa(dir.path())
        .arg("--dedupe")
        .arg(&csv_path)
        .args(["--dedupe-on", "nope"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("nope"));
}

/// `octa --dedupe FILE ARGS..` with the config dir in `dir`: (exit ok, stdout, stderr).
fn run_in(dir: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let out = octa(dir).args(args).output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn dedupe_merge_fills_and_sums() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.csv");
    std::fs::write(&a, "id,city,amount\n1,Tokyo,10\n2,Helsinki,20\n3,Tokyo,\n").unwrap();
    let a = a.to_string_lossy().into_owned();

    let (ok, stdout, stderr) = run_in(
        dir.path(),
        &[
            "--dedupe",
            &a,
            "--dedupe-on",
            "city",
            "--dedupe-merge",
            "--dedupe-rule",
            "amount=sum",
            "--dedupe-rule",
            "id=all",
            "-f",
            "csv",
        ],
    );
    assert!(ok, "{stderr}");
    assert!(stdout.contains("\"1, 3\",Tokyo,10"), "{stdout}");
    assert!(stdout.contains("2,Helsinki,20"), "{stdout}");
    assert!(stderr.contains("merged"), "{stderr}");

    let (ok, _, stderr) = run_in(
        dir.path(),
        &[
            "--dedupe",
            &a,
            "--dedupe-merge",
            "--dedupe-rule",
            "amount=avg",
        ],
    );
    assert!(!ok);
    assert!(stderr.contains("unknown merge rule"), "{stderr}");

    // A merge keeps values from every row, so "keep one" makes no sense.
    let (ok, _, stderr) = run_in(
        dir.path(),
        &["--dedupe", &a, "--dedupe-merge", "--dedupe-keep", "last"],
    );
    assert!(!ok);
    assert!(stderr.contains("--dedupe-keep"), "{stderr}");

    let (ok, _, stderr) = run_in(dir.path(), &["--dedupe", &a, "--dedupe-rule", "amount=sum"]);
    assert!(!ok);
    assert!(stderr.contains("--dedupe-merge"), "{stderr}");

    // A modifier without its action is refused, never dropped.
    let (ok, _, stderr) = run_in(dir.path(), &["--head", &a, "--dedupe-merge"]);
    assert!(!ok);
    assert!(
        stderr.contains("--dedupe-merge works with --dedupe"),
        "{stderr}"
    );
}

/// `--dedupe-newest-by` names the date the `newest` rule reads; without
/// `--dedupe-merge` it is refused like the rules.
#[test]
fn dedupe_merge_takes_the_newest_rows_value() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.csv");
    std::fs::write(
        &a,
        "city,seen,phone\nTokyo,2025-06-01,222\nTokyo,2024-01-01,111\nOslo,2023-03-03,333\n",
    )
    .unwrap();
    let a = a.to_string_lossy().into_owned();

    let (ok, stdout, stderr) = run_in(
        dir.path(),
        &[
            "--dedupe",
            &a,
            "--dedupe-on",
            "city",
            "--dedupe-merge",
            "--dedupe-rule",
            "phone=newest",
            "--dedupe-newest-by",
            "seen",
            "-f",
            "csv",
        ],
    );
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Tokyo,2025-06-01,222"), "{stdout}");

    let (ok, _, stderr) = run_in(dir.path(), &["--dedupe", &a, "--dedupe-newest-by", "seen"]);
    assert!(!ok);
    assert!(stderr.contains("--dedupe-merge"), "{stderr}");
}
