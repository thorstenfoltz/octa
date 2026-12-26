//! End-to-end tests for the `octa` CLI: they spawn the real binary and
//! assert on its stdout / stderr / exit code. Everything else in `tests/`
//! calls the library functions directly, so this file is what catches
//! regressions in the layer above them - flag parsing, `detect_action`'s
//! companion-flag checks, the shared `-f / --format` writer, and the exit
//! codes CI pipelines depend on.
//!
//! Deliberately shallow: one assertion per action, on the first stdout
//! line. The engines are covered in depth by their own test files; the
//! point here is that every action is still reachable through the binary
//! and still prints the table it promises.
//!
//! Actions not covered: `--db-*` (need a live server, see
//! `db_live_tests.rs`), the cloud actions (need credentials), `--mcp`
//! (see `mcp_smoke_tests.rs`), and `--dedupe` / `--anonymize`, which have
//! their own dedicated files.

use std::io::Write;
use std::process::Command;

/// A temp directory holding the shared CSV fixtures. Kept alive for the
/// duration of a test; dropping it removes the directory.
struct Fx {
    dir: tempfile::TempDir,
}

struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Out {
    fn ok(&self, what: &str) {
        assert_eq!(
            self.code,
            Some(0),
            "`{what}` exited {:?}\nstdout:\n{}\nstderr:\n{}",
            self.code,
            self.stdout,
            self.stderr
        );
    }

    fn first_line(&self) -> &str {
        self.stdout.lines().next().unwrap_or("")
    }
}

impl Fx {
    /// `a.csv` and `b.csv` share a schema and overlap on `id`, so the
    /// diff / join / union actions all have something to report. `c.csv`
    /// drifts (drops `amount`, adds `extra`) for the schema-validation
    /// failure case.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "a.csv",
            "id,city,amount\n1,Tokyo,10\n2,Helsinki,20\n3,Tokyo,\n",
        );
        write(
            dir.path(),
            "b.csv",
            "id,city,amount\n1,Tokyo,10\n2,Helsinki,99\n4,Cologne,40\n",
        );
        write(dir.path(), "c.csv", "id,city,extra\n1,Tokyo,9\n");
        Self { dir }
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }

    /// `OCTA_CONFIG_DIR` points at the temp dir so a run never reads (or
    /// writes) the developer's real `settings.toml`. It is honoured on
    /// every platform, unlike `XDG_CONFIG_HOME`.
    fn run(&self, args: &[&str]) -> Out {
        self.run_with(args, &[])
    }

    /// [`Self::run`] with extra environment variables.
    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Out {
        let out = Command::new(env!("CARGO_BIN_EXE_octa"))
            .args(args)
            .env("OCTA_CONFIG_DIR", self.dir.path().join("config"))
            // A developer who switched Classify with Jev on in their shell
            // must not have a test run send data to TypeSafe.
            .env_remove("OCTA_JEV_ENABLED")
            .env_remove("OCTA_JEV_SERVER")
            .envs(env.iter().copied())
            .current_dir(self.dir.path())
            .output()
            .unwrap_or_else(|e| panic!("failed to run octa {args:?}: {e}"));
        Out {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    /// Render `a.csv`'s schema as JSON Schema via the CLI itself, so the
    /// `--validate-schema` cases below double as a round-trip check:
    /// what `--export-schema` emits, `--validate-schema` must accept.
    fn json_schema_of_a(&self) -> String {
        let out = self.run(&["--export-schema", &self.path("a.csv"), "-t", "json-schema"]);
        out.ok("--export-schema -t json-schema");
        let path = self.path("a.schema.json");
        std::fs::write(&path, out.stdout.as_bytes()).unwrap();
        path
    }
}

fn write(dir: &std::path::Path, name: &str, body: &str) {
    let mut f = std::fs::File::create(dir.join(name)).unwrap();
    f.write_all(body.as_bytes()).unwrap();
}

/// Every file-based action runs through the binary and prints the table
/// header it documents. This is the breadth pass: if a new action lands
/// without an arm in `dispatch`, or a flag is renamed, it fails here.
#[test]
fn every_file_action_runs_and_prints_its_header() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let b = fx.path("b.csv");
    let schema = fx.json_schema_of_a();

    let cases: Vec<(Vec<&str>, &str)> = vec![
        (vec!["--schema", &a], "name\ttype"),
        (vec!["--head", &a, "-n", "2"], "id\tcity\tamount"),
        (vec!["--tail", &a, "-n", "2"], "id\tcity\tamount"),
        (
            vec!["--sample", &a, "-n", "2", "--seed", "1"],
            "id\tcity\tamount",
        ),
        (vec!["--describe", &a], "field\tvalue"),
        (
            vec!["--unique-columns", &a],
            "scope\tcolumns\tdistinct_count\tnull_count\tis_unique",
        ),
        (
            vec!["--detect-pii", &a],
            "column\tkind\tconfidence\tby_name\tvalue_match",
        ),
        (
            vec![
                "--sql",
                &a,
                "-q",
                "SELECT city, sum(amount) AS total FROM data GROUP BY city",
            ],
            "city\ttotal",
        ),
        (
            vec!["--export-schema", &a, "-t", "postgres"],
            "-- Generated by octa - Postgres dialect",
        ),
        (
            vec!["--compare-schemas", &a, &b],
            "status\tcolumn\ttype_a\ttype_b",
        ),
        (
            vec![
                "--compare-distributions",
                &a,
                "--dist-column",
                "amount",
                "--dist-column-b",
                "amount",
            ],
            "field\tvalue",
        ),
        (
            // A self-reference that holds: every id matches itself, so this
            // stays in the exit-0 set. The failing direction is its own test.
            vec![
                "--check-references",
                &a,
                "--parent-column",
                "id",
                "--child-column",
                "id",
            ],
            "child\tkey_value\trows",
        ),
        (vec!["--diff", &a, &b], "status\tid\tcity\tamount"),
        (
            vec!["--diff", &a, &b, "--diff-mode", "ordered"],
            "status\tchanged_columns\tid\tcity\tamount",
        ),
        (
            vec!["--diff", &a, &b, "--diff-mode", "join", "--diff-on", "id"],
            "status\tchanged_columns\tid\tcity\tamount",
        ),
        (vec!["--union", &a, "--union-file", &b], "id\tcity\tamount"),
        (
            vec!["--join", &a, "--join-file", &b, "--join-on", "id"],
            "id\tcity\tamount\tcity_2\tamount_2",
        ),
        // Anti: a's rows with no partner in b, a's columns only; id 3 is the one.
        (
            vec![
                "--join",
                &a,
                "--join-file",
                &b,
                "--join-on",
                "id",
                "--join-type",
                "anti",
            ],
            "id\tcity\tamount",
        ),
        (vec!["--outliers", &a], "row\tcolumn\tvalue"),
        (vec!["--impute", "amount=mean", &a], "id\tcity\tamount"),
        (
            vec!["--hash-columns", "id,city", "--hash-algo", "sha256", &a],
            "id\tcity\tamount\thash_id_city",
        ),
        (
            vec!["--calculate", "rank", "--calc-column", "amount", &a],
            "id\tcity\tamount\tamount_rank",
        ),
        (
            vec!["--validate-schema", &a, "--expect-schema", &schema],
            "status\tcolumn\tactual_type\texpected_type",
        ),
    ];

    for (args, expect_first_line) in cases {
        let label = args.join(" ");
        let out = fx.run(&args);
        out.ok(&label);
        assert_eq!(
            out.first_line(),
            expect_first_line,
            "`octa {label}` printed an unexpected first line\nfull stdout:\n{}",
            out.stdout
        );
    }
}

/// The files a user writes or redirects by hand (schema, rules, recipe,
/// anonymise spec) are read in any character set: Windows PowerShell 5's
/// `octa --export-schema .. > schema.json` writes UTF-16 with a byte order
/// mark, Notepad may add a UTF-8 one, and both were refused ("not valid
/// JSON", "stream did not contain valid UTF-8").
#[test]
fn hand_written_input_files_read_with_a_bom_or_as_utf16() {
    let fx = Fx::new();
    let schema = std::fs::read_to_string(fx.json_schema_of_a()).unwrap();
    std::fs::write(fx.path("d.csv"), "Stra\u{df}e\nHauptstra\u{df}e\n").unwrap();
    let rules = "[[rule]]\ncolumn = \"Stra\u{df}e\"\nkind = \"not_null\"\n";
    let recipe = "version = 1\n\n[[steps]]\nstep = \"rename\"\nrenames = [{ from = \"Stra\u{df}e\", to = \"Weg\" }]\n";
    let spec = r#"{"salt": "s", "rules": [{"columns": ["Stra\u00dfe"], "strategy": {"type": "hash", "algo": "sha256", "length": 8}}]}"#;
    let utf16 = |text: &str| -> Vec<u8> {
        let mut out = vec![0xFF, 0xFE];
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        out
    };
    let bom = |text: &str| -> Vec<u8> { [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat() };
    for (how, enc) in [("bom", &bom as &dyn Fn(&str) -> Vec<u8>), ("utf16", &utf16)] {
        std::fs::write(fx.path(&format!("s_{how}.json")), enc(&schema)).unwrap();
        std::fs::write(fx.path(&format!("r_{how}.toml")), enc(rules)).unwrap();
        std::fs::write(fx.path(&format!("c_{how}.ocp")), enc(recipe)).unwrap();
        std::fs::write(fx.path(&format!("a_{how}.json")), enc(spec)).unwrap();

        let run = fx.run(&[
            "--validate-schema",
            &fx.path("a.csv"),
            "--expect-schema",
            &fx.path(&format!("s_{how}.json")),
        ]);
        assert_eq!(run.code, Some(0), "schema {how}: {}", run.stderr);
        let run = fx.run(&[
            "--check",
            &fx.path("d.csv"),
            "--rules",
            &fx.path(&format!("r_{how}.toml")),
        ]);
        assert_eq!(run.code, Some(0), "rules {how}: {}", run.stderr);
        let run = fx.run(&[
            "--recipe",
            &fx.path(&format!("c_{how}.ocp")),
            &fx.path("d.csv"),
            "-f",
            "tsv",
        ]);
        assert_eq!(run.code, Some(0), "recipe {how}: {}", run.stderr);
        assert!(
            run.stdout.starts_with("Weg"),
            "recipe {how}: {}",
            run.stdout
        );
        let run = fx.run(&[
            "--anonymize",
            &fx.path(&format!("a_{how}.json")),
            &fx.path("d.csv"),
            "-f",
            "csv",
        ]);
        assert_eq!(run.code, Some(0), "spec {how}: {}", run.stderr);
        assert!(
            !run.stdout.contains("Hauptstra"),
            "spec {how}: {}",
            run.stdout
        );
    }
}

/// The CI contract: exit 0 when the schemas match, exit 1 when they
/// drift, with the findings on stdout. Documented in `--help` and in
/// CLAUDE.md as the reason `validate_schema::run` returns its own
/// `ExitCode` instead of going through the normal Result mapping.
#[test]
fn validate_schema_exit_code_signals_drift() {
    let fx = Fx::new();
    let schema = fx.json_schema_of_a();

    let matching = fx.run(&[
        "--validate-schema",
        &fx.path("a.csv"),
        "--expect-schema",
        &schema,
    ]);
    assert_eq!(
        matching.code,
        Some(0),
        "a file matching its own exported schema must exit 0\nstdout:\n{}\nstderr:\n{}",
        matching.stdout,
        matching.stderr
    );
    // Only the header: a clean match reports no findings.
    assert_eq!(matching.stdout.lines().count(), 1, "{}", matching.stdout);

    let drifted = fx.run(&[
        "--validate-schema",
        &fx.path("c.csv"),
        "--expect-schema",
        &schema,
    ]);
    assert_eq!(
        drifted.code,
        Some(1),
        "schema drift must exit 1 so CI can gate on it\nstdout:\n{}\nstderr:\n{}",
        drifted.stdout,
        drifted.stderr
    );
    // `c.csv` adds `extra` and drops `amount`; both must be reported.
    assert!(
        drifted.stdout.contains("unexpected\textra"),
        "missing the added-column finding:\n{}",
        drifted.stdout
    );
    assert!(
        drifted.stdout.contains("missing\tamount"),
        "missing the dropped-column finding:\n{}",
        drifted.stdout
    );
}

/// `-f / --format` is global and routes through `cli::output`. Pinning
/// all three here means a change to the writer cannot pass unnoticed
/// just because every other test reads the default TSV.
#[test]
fn format_flag_switches_the_output_writer() {
    let fx = Fx::new();
    let a = fx.path("a.csv");

    let tsv = fx.run(&["--head", &a, "-n", "1"]);
    tsv.ok("--head (default format)");
    assert_eq!(tsv.stdout, "id\tcity\tamount\n1\tTokyo\t10\n");

    let csv = fx.run(&["-f", "csv", "--head", &a, "-n", "1"]);
    csv.ok("--head -f csv");
    assert_eq!(csv.stdout, "id,city,amount\n1,Tokyo,10\n");

    let json = fx.run(&["-f", "json", "--head", &a, "-n", "1"]);
    json.ok("--head -f json");
    let rows: Vec<serde_json::Value> = serde_json::from_str(&json.stdout).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], serde_json::json!(1));
    assert_eq!(rows[0]["city"], serde_json::json!("Tokyo"));
}

#[test]
fn convert_to_xls_is_refused_and_names_xlsx() {
    let fx = Fx::new();
    let out_path = fx.path("out.xls");
    let o = fx.run(&["--convert", &fx.path("a.csv"), &out_path]);
    assert_ne!(o.code, Some(0), "{}", o.stderr);
    assert!(o.stderr.contains("out.xlsx"), "{}", o.stderr);
    assert!(!std::path::Path::new(&out_path).exists());
}

/// `--encoding` writes the chosen character set; a character it cannot
/// store stops the write before any file appears, and `--replace-unstorable`
/// writes the closest plain letter instead.
#[test]
fn convert_writes_the_chosen_charset_and_refuses_what_does_not_fit() {
    let fx = Fx::new();
    write(fx.dir.path(), "de.csv", "name\nM\u{fc}ller\n");
    let out = fx.run(&[
        "--convert",
        &fx.path("de.csv"),
        &fx.path("w.csv"),
        "--encoding",
        "windows-1252",
    ]);
    out.ok("--convert --encoding windows-1252");
    let bytes = std::fs::read(fx.path("w.csv")).unwrap();
    assert!(bytes.contains(&0xFC) && !bytes.contains(&0xC3), "{bytes:?}");

    write(fx.dir.path(), "hu.csv", "name\n\u{150}rs\n");
    let out = fx.run(&[
        "--convert",
        &fx.path("hu.csv"),
        &fx.path("x.csv"),
        "--encoding",
        "windows-1252",
    ]);
    assert_ne!(out.code, Some(0));
    assert!(out.stderr.contains("cannot be stored"), "{}", out.stderr);
    assert!(!fx.dir.path().join("x.csv").exists());

    let out = fx.run(&[
        "--convert",
        &fx.path("hu.csv"),
        &fx.path("x.csv"),
        "--encoding",
        "windows-1252",
        "--replace-unstorable",
    ]);
    out.ok("--replace-unstorable");
    let text = std::fs::read(fx.path("x.csv")).unwrap();
    assert!(text.windows(3).any(|w| w == b"Ors"), "{text:?}");
}

/// `--convert` to `.fwf` pads to automatic widths, or to the widths given
/// (aligned by type), and refuses a wrong count or a value too long.
#[test]
fn convert_writes_fixed_width_with_and_without_widths() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "t.csv",
        "id,city,amount\n1,Tokyo,10\n2,Ulm,7\n",
    );
    let out = fx.run(&["--convert", &fx.path("t.csv"), &fx.path("a.fwf")]);
    out.ok("--convert to .fwf");
    let text = std::fs::read_to_string(fx.path("a.fwf")).unwrap();
    assert_eq!(text, "id city  amount\n 1 Tokyo     10\n 2 Ulm        7\n");

    let out = fx.run(&[
        "--convert",
        &fx.path("t.csv"),
        &fx.path("b.fwf"),
        "--fwf-widths",
        "3,10,6",
        "--fwf-no-header",
        "--fwf-no-gap",
    ]);
    out.ok("--fwf-widths");
    let text = std::fs::read_to_string(fx.path("b.fwf")).unwrap();
    assert_eq!(text.lines().next(), Some("  1Tokyo         10"), "{text}");

    let out = fx.run(&[
        "--convert",
        &fx.path("t.csv"),
        &fx.path("c.fwf"),
        "--fwf-widths",
        "3,10",
    ]);
    assert_ne!(out.code, Some(0));
    assert!(
        out.stderr.contains("2 widths") && out.stderr.contains("3 columns"),
        "{}",
        out.stderr
    );

    let out = fx.run(&[
        "--convert",
        &fx.path("t.csv"),
        &fx.path("d.fwf"),
        "--fwf-widths",
        "1,2,2",
    ]);
    assert_ne!(out.code, Some(0));
    assert!(
        out.stderr.contains("longer than their column"),
        "{}",
        out.stderr
    );
    assert!(!fx.dir.path().join("d.fwf").exists());

    let out = fx.run(&[
        "--convert",
        &fx.path("t.csv"),
        &fx.path("d.fwf"),
        "--fwf-widths",
        "1,2,2",
        "--fwf-cut",
    ]);
    out.ok("--fwf-cut");
    let text = std::fs::read_to_string(fx.path("d.fwf")).unwrap();
    assert_eq!(text.lines().nth(1), Some("1 To 10"), "{text}");
}

/// `--convert` and `--partition-by` write files instead of printing a
/// table, so they need their own assertions.
#[test]
fn file_writing_actions_produce_their_output_files() {
    let fx = Fx::new();
    let a = fx.path("a.csv");

    let converted = fx.path("out.json");
    let out = fx.run(&["--convert", &a, &converted]);
    out.ok("--convert");
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&converted).unwrap()).unwrap();
    assert_eq!(rows.len(), 3, "converted file should hold every source row");
    // The summary goes to stderr so stdout stays pipeable.
    assert!(
        out.stdout.is_empty(),
        "stdout should stay clean: {}",
        out.stdout
    );
    assert!(out.stderr.contains("out.json"), "{}", out.stderr);

    let parts = fx.path("parts");
    let out = fx.run(&["--partition-by", "city", "--out-dir", &parts, &a]);
    out.ok("--partition-by");
    // Two distinct cities in `a.csv`, so two files.
    let mut written: Vec<String> = std::fs::read_dir(&parts)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, vec!["helsinki.csv", "tokyo.csv"]);
}

/// `--rows` is parsed before any action runs, so a bad value must fail
/// fast rather than surface halfway through a read.
#[test]
fn rows_flag_is_validated_before_the_action_runs() {
    let fx = Fx::new();
    let a = fx.path("a.csv");

    let bad = fx.run(&["--rows", "nope", "--head", &a]);
    assert_eq!(bad.code, Some(1), "stdout:\n{}", bad.stdout);
    assert!(bad.stderr.contains("--rows"), "{}", bad.stderr);
    assert!(
        bad.stdout.is_empty(),
        "no rows should be printed: {}",
        bad.stdout
    );

    // `all` and separator-laden numbers are both accepted.
    for value in ["all", "10,000"] {
        let out = fx.run(&["--rows", value, "--head", &a, "-n", "1"]);
        out.ok(&format!("--rows {value}"));
        assert_eq!(out.first_line(), "id\tcity\tamount");
    }
}

/// `--max-decompressed` sets the unpack limit for the run: `0` refuses a
/// `.gz` input, `unlimited` reads it, and a bad value fails before any read.
#[test]
fn max_decompressed_flag_limits_how_far_a_gz_unpacks() {
    let fx = Fx::new();
    let gz = fx.path("a.csv.gz");
    let mut enc =
        flate2::write::GzEncoder::new(std::fs::File::create(&gz).unwrap(), Default::default());
    enc.write_all(b"id,city\n1,Tokyo\n").unwrap();
    enc.finish().unwrap();

    let refused = fx.run(&["--max-decompressed", "0", "--head", &gz]);
    assert_eq!(refused.code, Some(1), "stdout:\n{}", refused.stdout);
    assert!(refused.stdout.is_empty(), "{}", refused.stdout);

    let out = fx.run(&["--max-decompressed", "unlimited", "--head", &gz]);
    out.ok("--max-decompressed unlimited");
    assert_eq!(out.first_line(), "id\tcity");

    let bad = fx.run(&["--max-decompressed", "8GB", "--head", &gz]);
    assert_eq!(bad.code, Some(1));
    assert!(bad.stderr.contains("--max-decompressed"), "{}", bad.stderr);
}

/// `detect_action` rejects an action whose required companion flag is
/// missing, and clap rejects two action flags at once. Both paths only
/// exist in the binary, so nothing else can cover them.
#[test]
fn missing_companions_and_conflicting_actions_are_rejected() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let b = fx.path("b.csv");

    // Missing companion -> our own error, exit 1.
    for (args, needle) in [
        (vec!["--sql", a.as_str()], "--query"),
        (
            vec!["--join", a.as_str(), "--join-file", b.as_str()],
            "--join-on",
        ),
        (vec!["--validate-schema", a.as_str()], "--expect-schema"),
        (vec!["--partition-by", "city", a.as_str()], "--out-dir"),
    ] {
        let out = fx.run(&args);
        assert_eq!(
            out.code,
            Some(1),
            "`octa {}` should fail with exit 1\nstderr:\n{}",
            args.join(" "),
            out.stderr
        );
        assert!(
            out.stderr.contains(needle),
            "`octa {}` should mention `{needle}`, got:\n{}",
            args.join(" "),
            out.stderr
        );
    }

    // Two action flags -> clap's mutually-exclusive group rejects it
    // during parsing, before `detect_action` is ever reached.
    let clash = fx.run(&["--schema", &a, "--head", &b]);
    assert_ne!(clash.code, Some(0), "stdout:\n{}", clash.stdout);
    assert!(
        clash.stderr.contains("cannot be used with"),
        "expected a clap conflict error, got:\n{}",
        clash.stderr
    );
}

/// `--resample` and `--rolling` build DuckDB SQL from flags and print a table.
#[test]
fn timeseries_actions_bucket_and_roll() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "ts.csv",
        "day,amount\n2024-01-05,10\n2024-01-20,5\n2024-02-02,7\n",
    );
    let ts = fx.path("ts.csv");

    let out = fx.run(&[
        "--resample",
        "day",
        "--interval",
        "month",
        "--agg",
        "sum",
        "--value-cols",
        "amount",
        &ts,
    ]);
    out.ok("--resample");
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines[0].contains("bucket"), "header: {}", lines[0]);
    assert_eq!(lines.len(), 3, "header plus two months: {}", out.stdout);
    // The positional FILE is this action's input, not a stray argument.
    assert!(
        !out.stderr.contains("ignoring trailing files"),
        "stderr: {}",
        out.stderr
    );

    let out = fx.run(&[
        "--rolling",
        "amount",
        "--window",
        "2",
        "--order-by",
        "day",
        "--agg",
        "mean",
        &ts,
    ]);
    out.ok("--rolling");
    assert!(
        out.first_line().contains("amount_rolling_2"),
        "header: {}",
        out.stdout
    );

    // A missing companion flag is an error, not a silent default.
    let out = fx.run(&["--rolling", "amount", &ts]);
    assert_eq!(out.code, Some(1), "--rolling without --order-by must fail");
    assert!(out.stderr.contains("--order-by"), "{}", out.stderr);
}

/// `--batch-convert` converts N positional files into --out-dir and exits 1
/// when any single item failed, so a script can gate on it.
#[test]
fn batch_convert_writes_every_input_and_reports_failures() {
    let fx = Fx::new();
    let out = fx.path("batch_out");

    let out_run = fx.run(&[
        "--batch-convert",
        "--to",
        "json",
        "--out-dir",
        &out,
        &fx.path("a.csv"),
        &fx.path("b.csv"),
    ]);
    out_run.ok("--batch-convert");
    assert!(std::path::Path::new(&out).join("a.json").exists());
    assert!(std::path::Path::new(&out).join("b.json").exists());
    // Bare listing: input TAB output TAB status, headerless.
    let lines: Vec<&str> = out_run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "one line per input: {}", out_run.stdout);
    assert!(lines[0].ends_with("\tdone"), "{}", lines[0]);

    // A missing input fails that item and the run, without stopping the good one.
    let out2 = fx.path("batch_out2");
    let bad = fx.run(&[
        "--batch-convert",
        "--to",
        "json",
        "--out-dir",
        &out2,
        &fx.path("nope.csv"),
        &fx.path("a.csv"),
    ]);
    assert_eq!(
        bad.code,
        Some(1),
        "a failed item must exit 1: {}",
        bad.stdout
    );
    assert!(
        std::path::Path::new(&out2).join("a.json").exists(),
        "the good input must still convert"
    );

    // --out-dir is required.
    let missing = fx.run(&["--batch-convert", "--to", "json", &fx.path("a.csv")]);
    assert_eq!(missing.code, Some(1));
    assert!(missing.stderr.contains("--out-dir"), "{}", missing.stderr);
}

/// `--describe --deep` adds the file's physical layout: the facts as
/// `key<tab>value` lines, then the per-column-per-row-group table. The
/// fixture is produced by the binary itself, so this also pins that a
/// converted Parquet file is inspectable.
#[test]
fn describe_deep_reports_the_physical_layout() {
    let fx = Fx::new();
    let src = fx.path("a.csv");
    let parquet = fx.path("a.parquet");
    fx.run(&["--convert", &src, &parquet]).ok("--convert");

    // `--deep` follows the file, like every other companion flag: clap would
    // otherwise read it as the value of `--describe`.
    let out = fx.run(&["--describe", &parquet, "--deep"]);
    out.ok("--describe --deep");
    assert!(
        out.stdout.contains("row_groups"),
        "missing row_groups in:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("created_by"),
        "missing created_by in:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("row_group\tcolumn"),
        "missing the chunk table header in:\n{}",
        out.stdout
    );
}

/// Without `--deep` the output is unchanged, so existing scripts that
/// parse `--describe` keep working.
#[test]
fn describe_without_deep_has_no_internals() {
    let fx = Fx::new();
    let out = fx.run(&["--describe", &fx.path("a.csv")]);
    out.ok("--describe");
    assert!(!out.stdout.contains("row_group"), "{}", out.stdout);
}

/// Write options reach the file: `--compression zstd` must actually
/// produce a zstd-compressed Parquet, verified by reading the codec back
/// out of the file's own metadata.
#[test]
fn convert_honours_the_compression_flag() {
    let fx = Fx::new();
    let out = fx.path("compressed.parquet");
    let res = fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &out,
        "--compression",
        "zstd",
    ]);
    res.ok("--convert --compression zstd");

    let internals = octa::data::file_internals::inspect(std::path::Path::new(&out)).unwrap();
    let codec = internals
        .chunks
        .get(0, 3)
        .map(|c| c.to_string())
        .unwrap_or_default();
    assert!(codec.contains("ZSTD"), "got {codec}");
}

/// An unknown codec is refused at parse time, naming the valid set,
/// rather than silently falling back mid-write.
#[test]
fn convert_rejects_an_unknown_codec() {
    let fx = Fx::new();
    let res = fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &fx.path("out.parquet"),
        "--compression",
        "banana",
    ]);
    assert_ne!(res.code, Some(0), "stdout: {}", res.stdout);
    assert!(
        res.stderr.contains("snappy"),
        "the error should list the valid codecs: {}",
        res.stderr
    );
}

/// `--row-group-size` splits the output into the requested groups.
#[test]
fn convert_honours_the_row_group_size_flag() {
    let fx = Fx::new();
    let out = fx.path("grouped.parquet");
    fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &out,
        "--row-group-size",
        "2",
    ])
    .ok("--convert --row-group-size 2");

    let internals = octa::data::file_internals::inspect(std::path::Path::new(&out)).unwrap();
    let facts: std::collections::HashMap<String, String> =
        internals.facts.iter().cloned().collect();
    // Three rows, two per group: two groups.
    assert_eq!(facts.get("row_groups").map(String::as_str), Some("2"));
}

/// `--diff` can take a live database table as its B side. Without a
/// server the interesting assertion is the failure mode: the error must
/// name the connection that could not be found, not complain about a
/// missing second file.
#[test]
fn diff_db_reports_an_unknown_connection() {
    let fx = Fx::new();
    let res = fx.run(&[
        "--diff",
        &fx.path("a.csv"),
        "--diff-db",
        "no_such_connection",
        "--diff-db-table",
        "public.orders",
        "--diff-mode",
        "join",
        "--diff-on",
        "id",
    ]);
    assert_ne!(res.code, Some(0), "stdout: {}", res.stdout);
    assert!(
        res.stderr.contains("no_such_connection"),
        "the error should name the connection: {}",
        res.stderr
    );
}

/// `--diff-tolerance` counts near numbers as the same, says how many, and
/// set mode refuses it.
#[test]
fn diff_tolerance_treats_near_numbers_as_the_same() {
    let fx = Fx::new();
    write(fx.dir.path(), "l.csv", "id,amount\n1,10.5\n2,20.5\n");
    write(fx.dir.path(), "r.csv", "id,amount\n1,10.504\n2,20.5\n");
    let (l, r) = (fx.path("l.csv"), fx.path("r.csv"));
    let join = ["--diff-mode", "join", "--diff-on", "id"];

    let exact = fx.run(&[&["--diff", &l, &r][..], &join[..]].concat());
    exact.ok("exact join diff");
    assert!(exact.stderr.contains("- changed: 1"), "{}", exact.stderr);

    let tol = fx.run(
        &[
            &["--diff", &l, &r, "--diff-tolerance", "0.01"][..],
            &join[..],
        ]
        .concat(),
    );
    tol.ok("tolerant join diff");
    assert!(tol.stderr.contains("- changed: 0"), "{}", tol.stderr);
    assert!(tol.stderr.contains("within tolerance: 1"), "{}", tol.stderr);

    let set = fx.run(&["--diff", &l, &r, "--diff-tolerance", "0.01"]);
    assert_ne!(set.code, Some(0), "set mode must refuse a tolerance");
}

/// A keyed `--diff` matches columns by name, so B's values must also print
/// under the heading of that name when B keeps its columns in another order.
#[test]
fn keyed_diff_prints_b_under_the_matching_headings() {
    let fx = Fx::new();
    write(fx.dir.path(), "l.csv", "id,name,qty\n1,apple,5\n2,pear,3\n");
    write(fx.dir.path(), "r.csv", "id,qty,name\n1,6,apple\n3,9,plum\n");
    let res = fx.run(&[
        "--diff",
        &fx.path("l.csv"),
        &fx.path("r.csv"),
        "--diff-mode",
        "join",
        "--diff-on",
        "id",
    ]);
    res.ok("keyed diff");
    let lines: Vec<&str> = res.stdout.lines().collect();
    assert_eq!(lines[0], "status\tchanged_columns\tid\tname\tqty");
    assert!(lines.contains(&"only_in_b\t\t3\tplum\t9"), "{}", res.stdout);
    assert!(
        lines.contains(&"changed_b\tqty\t1\tapple\t6"),
        "{}",
        res.stdout
    );
}

/// `--diff-db` without its table companion is refused up front.
#[test]
fn diff_db_requires_a_table() {
    let fx = Fx::new();
    let res = fx.run(&["--diff", &fx.path("a.csv"), "--diff-db", "conn"]);
    assert_ne!(res.code, Some(0));
    assert!(
        res.stderr.contains("--diff-db-table"),
        "the error should name the missing flag: {}",
        res.stderr
    );
}

/// `--db-export` names the missing pieces before it connects to anything, and
/// an unknown connection is named in the error.
#[test]
fn db_export_checks_its_flags_and_names_an_unknown_connection() {
    let fx = Fx::new();
    let out_dir = fx.path("dump");

    let res = fx.run(&["--db", "conn", "--db-export", "public"]);
    assert_ne!(res.code, Some(0));
    assert!(res.stderr.contains("--out-dir"), "{}", res.stderr);

    let res = fx.run(&[
        "--db",
        "conn",
        "--db-export",
        "public",
        "--out-dir",
        &out_dir,
        "--to",
        "xlsx",
    ]);
    assert_ne!(res.code, Some(0));
    assert!(
        res.stderr.contains("parquet, csv, tsv or jsonl"),
        "{}",
        res.stderr
    );

    let res = fx.run(&[
        "--db",
        "no_such_connection",
        "--db-export",
        "public",
        "--out-dir",
        &out_dir,
    ]);
    assert_ne!(res.code, Some(0), "stdout: {}", res.stdout);
    assert!(res.stderr.contains("no_such_connection"), "{}", res.stderr);
}

/// A folder whose files agree exits 0; one odd file exits 1. This is the
/// contract a CI step depends on, so it is pinned rather than assumed.
#[test]
fn schema_drift_exit_codes() {
    let fx = Fx::new();
    // Own subfolder: Fx's own c.csv drifts on purpose, so scanning the
    // fixture root could never produce the exit-0 case.
    let scan = fx.dir.path().join("drift_clean");
    std::fs::create_dir(&scan).unwrap();
    write(&scan, "a.csv", "id,amount\n1,2.5\n");
    write(&scan, "b.csv", "id,amount\n2,3.5\n");
    let dir = scan.to_str().unwrap();

    let clean = fx.run(&["--schema-drift", dir]);
    assert_eq!(
        clean.code,
        Some(0),
        "matching schemas must exit 0\nstdout:\n{}\nstderr:\n{}",
        clean.stdout,
        clean.stderr
    );
    assert!(
        clean.stdout.contains("status"),
        "expected a report table, got:\n{}",
        clean.stdout
    );

    write(&scan, "c.csv", "id,other\n3,x\n");
    let drifted = fx.run(&["--schema-drift", dir]);
    assert_eq!(
        drifted.code,
        Some(1),
        "drift must exit 1 for CI gating\nstdout:\n{}\nstderr:\n{}",
        drifted.stdout,
        drifted.stderr
    );
}

/// Case folding is a flag, not the default.
/// `--harmonise-schema` writes harmonised copies and leaves the originals be.
#[test]
fn harmonise_schema_writes_copies_and_keeps_originals() {
    let fx = Fx::new();
    let scan = fx.dir.path().join("harm_in");
    let out = fx.dir.path().join("harm_out");
    std::fs::create_dir(&scan).unwrap();
    write(&scan, "a.csv", "id,name\n1,alice\n");
    write(&scan, "b.csv", "id,name\n2,bob\n");
    // Missing `name`, so it needs harmonising.
    write(&scan, "c.csv", "id\n3\n");
    let before = std::fs::read_to_string(scan.join("c.csv")).unwrap();

    let r = fx.run(&[
        "--harmonise-schema",
        scan.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
    ]);
    assert_eq!(
        r.code,
        Some(0),
        "nothing should be refused\nstdout:\n{}\nstderr:\n{}",
        r.stdout,
        r.stderr
    );
    assert!(
        r.stdout
            .lines()
            .next()
            .unwrap_or_default()
            .contains("input"),
        "expected a report table, got:\n{}",
        r.stdout
    );
    let fixed = std::fs::read_to_string(out.join("c.csv")).unwrap();
    assert!(
        fixed.starts_with("id,name"),
        "the missing column should have been added: {fixed:?}"
    );
    assert_eq!(
        std::fs::read_to_string(scan.join("c.csv")).unwrap(),
        before,
        "the original must be byte-identical"
    );
}

/// A file whose values will not survive the cast is refused, and that is an
/// exit-1 outcome so CI can gate on it.
#[test]
fn harmonise_schema_exits_one_when_a_file_is_refused() {
    let fx = Fx::new();
    let scan = fx.dir.path().join("harm_bad");
    let out = fx.dir.path().join("harm_bad_out");
    std::fs::create_dir(&scan).unwrap();
    write(&scan, "good.csv", "id\n1\n");
    write(&scan, "bad.csv", "id\nnot-a-number\n");

    let r = fx.run(&[
        "--harmonise-schema",
        scan.to_str().unwrap(),
        "--out-dir",
        out.to_str().unwrap(),
        "--target-file",
        scan.join("good.csv").to_str().unwrap(),
    ]);
    assert_eq!(
        r.code,
        Some(1),
        "a refused file must exit 1\nstdout:\n{}\nstderr:\n{}",
        r.stdout,
        r.stderr
    );
    assert!(
        !out.join("bad.csv").exists(),
        "a refused file must leave nothing behind"
    );
}

/// --out-dir is what makes this non-destructive, so its absence is an error
/// rather than a silent default.
#[test]
fn harmonise_schema_requires_an_out_dir() {
    let fx = Fx::new();
    let r = fx.run(&["--harmonise-schema", fx.dir.path().to_str().unwrap()]);
    assert_ne!(r.code, Some(0), "stdout:\n{}", r.stdout);
    assert!(
        r.stderr.contains("--out-dir"),
        "the error should name the missing flag: {}",
        r.stderr
    );
}

#[test]
fn schema_drift_ignore_case_flag() {
    let fx = Fx::new();
    let scan = fx.dir.path().join("drift_case");
    std::fs::create_dir(&scan).unwrap();
    write(&scan, "a.csv", "Amount\n1\n");
    write(&scan, "b.csv", "amount\n2\n");
    let dir = scan.to_str().unwrap();

    let strict = fx.run(&["--schema-drift", dir]);
    assert_eq!(
        strict.code,
        Some(1),
        "differing case is drift by default\nstderr:\n{}",
        strict.stderr
    );

    let folded = fx.run(&["--schema-drift", dir, "--ignore-case"]);
    assert_eq!(
        folded.code,
        Some(0),
        "--ignore-case must collapse them\nstderr:\n{}",
        folded.stderr
    );
}

#[test]
fn compare_folders_exits_zero_when_alike_and_one_when_not() {
    let fx = Fx::new();
    let a = fx.path("fa");
    let b = fx.path("fb");
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(std::path::Path::new(d).join("x.csv"), "id\n1\n").unwrap();
    }
    let same = fx.run(&["--compare-folders", &a, &b]);
    same.ok("--compare-folders on equal folders");
    assert!(same.first_line().starts_with("path"), "{}", same.stdout);

    std::fs::write(std::path::Path::new(&b).join("x.csv"), "id\n2\n").unwrap();
    let differ = fx.run(&["--compare-folders", &a, &b]);
    assert_eq!(
        differ.code,
        Some(1),
        "a difference must exit 1\n{}",
        differ.stdout
    );
    assert!(differ.stdout.contains("different"), "{}", differ.stdout);
}

#[test]
fn compare_folders_needs_two_folders() {
    let fx = Fx::new();
    let run = fx.run(&["--compare-folders", &fx.path("a.csv")]);
    assert_ne!(run.code, Some(0));
    assert!(run.stderr.contains("two"), "{}", run.stderr);
}

/// A file where a folder belongs is refused by name, and `--no-recursive`
/// leaves a difference one level down out of the comparison.
#[test]
fn compare_folders_refuses_a_file_and_honours_no_recursive() {
    let fx = Fx::new();
    let not_dirs = fx.run(&["--compare-folders", &fx.path("a.csv"), &fx.path("b.csv")]);
    assert_eq!(not_dirs.code, Some(1), "{}", not_dirs.stderr);
    assert!(
        not_dirs.stderr.contains("is not a folder"),
        "{}",
        not_dirs.stderr
    );

    let a = fx.dir.path().join("ra");
    let b = fx.dir.path().join("rb");
    for (d, body) in [(&a, "id\n1\n"), (&b, "id\n2\n")] {
        std::fs::create_dir_all(d.join("sub")).unwrap();
        write(d, "top.csv", "id\n1\n");
        write(&d.join("sub"), "deep.csv", body);
    }
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    let deep = fx.run(&["--compare-folders", a, b]);
    assert_eq!(deep.code, Some(1), "{}", deep.stdout);
    assert!(deep.stdout.contains("sub/deep.csv"), "{}", deep.stdout);

    let top = fx.run(&["--compare-folders", a, b, "--no-recursive"]);
    top.ok("--compare-folders --no-recursive");
    assert!(!top.stdout.contains("deep.csv"), "{}", top.stdout);
    // The FOLDER arguments are the input, not stray files to warn about.
    assert!(!top.stderr.contains("ignoring"), "{}", top.stderr);

    let stray = fx.run(&["--head", &fx.path("a.csv"), "--no-recursive"]);
    assert_eq!(stray.code, Some(1), "{}", stray.stderr);
    assert!(
        stray.stderr.contains("--compare-folders"),
        "{}",
        stray.stderr
    );
}

#[test]
fn report_writes_a_self_contained_html_file() {
    let fx = Fx::new();
    let out = fx.dir.path().join("report.html");
    let out_arg = out.to_str().unwrap().to_string();

    let result = fx.run(&["--report", &out_arg, &fx.path("a.csv")]);
    assert_eq!(
        result.code,
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        result.stdout,
        result.stderr
    );

    let html = std::fs::read_to_string(&out).expect("report was not written");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("amount"));
    // Nothing may be fetched. An inline SVG's xmlns is a namespace, not a
    // fetch, so assert on remote references rather than the bare substring.
    for attr in ["src=\"http", "href=\"http", "url(http", "@import"] {
        assert!(!html.contains(attr), "found a remote reference ({attr})");
    }
}

/// The input is positional, so it must be in main.rs's allowlist or the binary
/// warns about ignoring its own argument.
#[test]
fn report_does_not_warn_about_its_own_input() {
    let fx = Fx::new();
    let out = fx.dir.path().join("r.html");
    let out_arg = out.to_str().unwrap().to_string();

    let result = fx.run(&["--report", &out_arg, &fx.path("a.csv")]);
    assert!(
        !result.stderr.contains("ignoring trailing files"),
        "the positional input was treated as a stray file:\n{}",
        result.stderr
    );
}

/// An unknown section name is a typo, not a silent no-op.
#[test]
fn report_rejects_an_unknown_section() {
    let fx = Fx::new();
    let out = fx.dir.path().join("r.html");
    let out_arg = out.to_str().unwrap().to_string();

    let result = fx.run(&[
        "--report",
        &out_arg,
        &fx.path("a.csv"),
        "--report-sections",
        "stats,nonsense",
    ]);
    assert_eq!(result.code, Some(1), "stderr:\n{}", result.stderr);
    assert!(
        result.stderr.contains("nonsense"),
        "the bad name must be quoted back:\n{}",
        result.stderr
    );
}

#[test]
fn fuzzy_join_matches_spelling_variants() {
    let fx = Fx::new();
    write(fx.dir.path(), "crm.csv", "customer\nMueller GmbH\n");
    write(fx.dir.path(), "sales.csv", "account\nMueller Gmbh.\n");

    let out = fx.run(&[
        "--fuzzy-join",
        "--fuzzy-join-file",
        &fx.path("sales.csv"),
        "--fuzzy-on",
        "customer=account",
        &fx.path("crm.csv"),
    ]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stdout.contains("match_score_1"),
        "expected the score column:\n{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("Mueller Gmbh."),
        "expected the matched partner:\n{}",
        out.stdout
    );
}

/// A column name that does not exist is named back, not silently ignored.
#[test]
fn fuzzy_join_rejects_an_unknown_column() {
    let fx = Fx::new();
    write(fx.dir.path(), "crm.csv", "customer\nMueller GmbH\n");
    write(fx.dir.path(), "sales.csv", "account\nMueller Gmbh.\n");

    let out = fx.run(&[
        "--fuzzy-join",
        "--fuzzy-join-file",
        &fx.path("sales.csv"),
        "--fuzzy-on",
        "customer=nope",
        &fx.path("crm.csv"),
    ]);
    assert_eq!(out.code, Some(1));
    assert!(
        out.stderr.contains("nope"),
        "the missing column must be named:\n{}",
        out.stderr
    );
}

/// The CLI reads the saved write options, so a `--convert` and a GUI Save on
/// the same machine produce the same file. A flag still beats the settings
/// file. Without this the two surfaces silently disagree about compression.
#[test]
fn convert_honours_write_options_from_settings() {
    let fx = Fx::new();
    let config = fx.dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    // `#[serde(default)]` on AppSettings fills everything else in.
    write(
        &config,
        "settings.toml",
        "[write_options.parquet]\ncompression = \"snappy\"\n",
    );

    fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &fx.path("from_settings.parquet"),
    ])
    .ok("--convert with settings");
    let deep = fx.run(&["--describe", &fx.path("from_settings.parquet"), "--deep"]);
    deep.ok("--describe --deep");
    assert!(
        deep.stdout.contains("SNAPPY"),
        "the settings codec must reach the writer:\n{}",
        deep.stdout
    );

    fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &fx.path("from_flag.parquet"),
        "--compression",
        "uncompressed",
    ])
    .ok("--convert with flag");
    let deep = fx.run(&["--describe", &fx.path("from_flag.parquet"), "--deep"]);
    deep.ok("--describe --deep");
    assert!(
        deep.stdout.contains("UNCOMPRESSED") && !deep.stdout.contains("SNAPPY"),
        "the flag must override the settings file:\n{}",
        deep.stdout
    );
}

#[test]
fn sync_sql_needs_its_companion_flags() {
    let fx = Fx::new();

    // Missing --sync-on: the plan cannot address rows without key columns,
    // so this must fail loudly rather than diff positionally.
    let out = fx.run(&[
        "--sync-sql",
        &fx.path("a.csv"),
        "--db",
        "nope",
        "--sync-table",
        "public.orders",
    ]);
    assert_ne!(out.code, Some(0), "stdout:\n{}", out.stdout);
    assert!(
        out.stderr.contains("--sync-on"),
        "stderr should name the missing flag, got:\n{}",
        out.stderr
    );

    // Missing --sync-table: nothing says which server table to compare with.
    let out = fx.run(&[
        "--sync-sql",
        &fx.path("a.csv"),
        "--db",
        "nope",
        "--sync-on",
        "id",
    ]);
    assert_ne!(out.code, Some(0));
    assert!(
        out.stderr.contains("--sync-table"),
        "stderr should name the missing flag, got:\n{}",
        out.stderr
    );
}

#[test]
fn to_workbook_writes_one_sheet_per_input() {
    let fx = Fx::new();
    let out = fx.path("book.xlsx");

    let run = fx.run(&["--to-workbook", &out, &fx.path("a.csv"), &fx.path("b.csv")]);
    run.ok("--to-workbook");
    assert!(
        std::path::Path::new(&out).exists(),
        "workbook was not written\nstdout:\n{}\nstderr:\n{}",
        run.stdout,
        run.stderr
    );
    // The listing names each sheet so a script can check what it produced.
    assert!(run.stdout.contains('a'), "stdout was: {}", run.stdout);
}

#[test]
fn to_workbook_needs_more_than_one_input() {
    let fx = Fx::new();
    let out = fx.path("single.xlsx");
    let run = fx.run(&["--to-workbook", &out, &fx.path("a.csv")]);
    assert_ne!(run.code, Some(0));
    assert!(
        run.stderr.contains("--convert"),
        "a single input should point at --convert, got:\n{}",
        run.stderr
    );
}

#[test]
fn to_workbook_with_a_pivot_takes_one_input_and_adds_the_pivot_sheet() {
    let fx = Fx::new();
    let out = fx.path("pivot.xlsx");
    let run = fx.run(&[
        "--to-workbook",
        &out,
        &fx.path("a.csv"),
        "--pivot-on",
        "city",
        "--pivot-value",
        "amount",
        "--pivot-agg",
        "avg",
        "--pivot-group",
        "id",
    ]);
    run.ok("--to-workbook --pivot-on");
    assert!(
        run.stdout.contains("pivot\tPivot"),
        "stdout was: {}",
        run.stdout
    );

    use std::io::Read;
    let bytes = std::fs::read(&out).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("xl/pivotTables/pivotTable1.xml")
        .expect("the workbook holds a pivot table")
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("subtotal=\"average\""), "{xml}");
}

#[test]
fn a_pivot_flag_alone_or_away_from_to_workbook_is_refused() {
    let fx = Fx::new();
    let out = fx.path("half.xlsx");
    let half = fx.run(&[
        "--to-workbook",
        &out,
        &fx.path("a.csv"),
        "--pivot-on",
        "city",
    ]);
    assert_ne!(half.code, Some(0));
    assert!(half.stderr.contains("--pivot-value"), "{}", half.stderr);

    let stray = fx.run(&["--schema", &fx.path("a.csv"), "--pivot-on", "city"]);
    assert_ne!(stray.code, Some(0));
    assert!(stray.stderr.contains("--to-workbook"), "{}", stray.stderr);
}

#[test]
fn reads_a_table_from_stdin() {
    use std::io::Write;
    use std::process::Stdio;

    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_octa"))
        .args(["--schema", "-"])
        .env("OCTA_CONFIG_DIR", dir.path().join("config"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn octa");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"name,age\nada,36\ngrace,45\n")
        .unwrap();
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "exited {:?}\nstdout:\n{stdout}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    // Sniffed as CSV even though a pipe has no file name to go by.
    assert!(stdout.contains("name"), "stdout was: {stdout}");
    assert!(stdout.contains("age"), "stdout was: {stdout}");
}

#[test]
fn empty_stdin_is_an_error_not_an_empty_table() {
    use std::process::Stdio;

    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_octa"))
        .args(["--schema", "-"])
        .env("OCTA_CONFIG_DIR", dir.path().join("config"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn octa")
        .wait_with_output()
        .expect("wait");
    assert_ne!(child.status.code(), Some(0));
    let err = String::from_utf8_lossy(&child.stderr);
    assert!(err.contains("stdin"), "stderr was: {err}");
}

#[test]
fn convert_to_stdout_needs_an_explicit_format() {
    let fx = Fx::new();
    // Nothing in `-` says what format to write, so --to is required.
    let run = fx.run(&["--convert", &fx.path("a.csv"), "-"]);
    assert_ne!(run.code, Some(0));
    assert!(
        run.stderr.contains("--to"),
        "stderr should name --to, got:\n{}",
        run.stderr
    );
}

#[test]
fn convert_writes_to_stdout() {
    let fx = Fx::new();
    let run = fx.run(&["--convert", &fx.path("a.csv"), "-", "--to", "json"]);
    run.ok("--convert to stdout");
    assert!(
        run.stdout.trim_start().starts_with('['),
        "expected JSON on stdout, got:\n{}",
        run.stdout
    );
}

#[test]
fn partition_workbook_writes_one_xlsx_with_a_sheet_per_value() {
    use octa::formats::FormatReader;
    let fx = Fx::new();
    let out = fx.path("by_city.xlsx");
    let run = fx.run(&[
        "--partition-by",
        "city",
        "--partition-workbook",
        &out,
        &fx.path("a.csv"),
    ]);
    run.ok("--partition-by --partition-workbook");
    // stdout lists `sheet<TAB>rows`, one line per sheet.
    assert!(
        run.stdout.contains("Tokyo\t2"),
        "stdout was: {}",
        run.stdout
    );
    let names = octa::formats::excel_reader::ExcelReader
        .table_names(std::path::Path::new(&out))
        .unwrap()
        .unwrap();
    assert_eq!(names, ["Helsinki", "Tokyo"]);
}

#[test]
fn partition_hive_layout_writes_key_equals_value_directories() {
    let fx = Fx::new();
    let out = fx.path("hive_out");

    let run = fx.run(&[
        "--partition-by",
        "city",
        "--out-dir",
        &out,
        "--partition-layout",
        "hive",
        &fx.path("a.csv"),
    ]);
    run.ok("--partition-by --partition-layout hive");

    let root = std::path::Path::new(&out);
    assert!(
        root.join("city=Tokyo").join("data.csv").exists(),
        "missing Tokyo"
    );
    assert!(
        root.join("city=Helsinki").join("data.csv").exists(),
        "missing Helsinki"
    );
    // The listing still names every file it wrote.
    assert!(
        run.stdout.contains("city=Tokyo"),
        "stdout was: {}",
        run.stdout
    );

    // Case is preserved, unlike the flat layout's sanitised stems: the value
    // has to be recoverable from the directory name for a reader to use it as
    // a partition column.
    // Compared by the names the directory holds, not by looking `city=tokyo`
    // up: macOS's default file system ignores case, so that lookup finds
    // `city=Tokyo`.
    let names: Vec<String> = std::fs::read_dir(root)
        .expect("list the output folder")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().any(|n| n == "city=Tokyo") && !names.iter().any(|n| n == "city=tokyo"),
        "hive values must keep their case: {names:?}"
    );

    // The point of the layout: Octa reads the folder back as one table with
    // `city` restored as a column from the directory names. Without this the
    // feature is just a different filing scheme.
    use octa::formats::lakehouse_reader::{LakehouseKind, PartsFamily, read_dir_report};
    let (back, skipped) =
        read_dir_report(root, LakehouseKind::Parts(PartsFamily::Delimited)).expect("read back");
    assert!(skipped.is_empty(), "skipped: {skipped:?}");
    assert_eq!(back.row_count(), 3, "all rows should come back");
    assert!(
        back.columns.iter().any(|c| c.name == "city"),
        "partition column not restored: {:?}",
        back.columns.iter().map(|c| &c.name).collect::<Vec<_>>()
    );
}

#[test]
fn partition_defaults_to_flat_files() {
    let fx = Fx::new();
    let out = fx.path("flat_out");
    let run = fx.run(&[
        "--partition-by",
        "city",
        "--out-dir",
        &out,
        &fx.path("a.csv"),
    ]);
    run.ok("--partition-by");
    let root = std::path::Path::new(&out);
    // Flat stems go through `sanitize_sql_name`, which lowercases.
    assert!(root.join("tokyo.csv").exists(), "default layout changed");
    assert!(!root.join("city=Tokyo").is_dir(), "should not be Hive");
}

#[test]
fn partition_rejects_an_unknown_layout() {
    let fx = Fx::new();
    let run = fx.run(&[
        "--partition-by",
        "city",
        "--out-dir",
        &fx.path("x"),
        "--partition-layout",
        "nested",
        &fx.path("a.csv"),
    ]);
    assert_ne!(run.code, Some(0));
    assert!(
        run.stderr.contains("flat") && run.stderr.contains("hive"),
        "the error should name both valid words, got:\n{}",
        run.stderr
    );
}

#[test]
fn drift_report_exits_one_when_a_threshold_is_breached() {
    let fx = Fx::new();
    // `a.csv` has one missing amount of three, `b.csv` has none, so the null
    // rate moves far enough to breach a five percent gate.
    let run = fx.run(&[
        "--drift-report",
        &fx.path("a.csv"),
        &fx.path("b.csv"),
        "--fail-on",
        "null_rate:0.05",
    ]);
    assert_eq!(
        run.code,
        Some(1),
        "stdout:\n{}\nstderr:\n{}",
        run.stdout,
        run.stderr
    );
    assert!(
        run.stdout.contains("null_rate"),
        "the report should name the metric, got:\n{}",
        run.stdout
    );
}

#[test]
fn drift_report_exits_zero_without_thresholds() {
    let fx = Fx::new();
    let run = fx.run(&["--drift-report", &fx.path("a.csv"), &fx.path("b.csv")]);
    run.ok("--drift-report without --fail-on is informational only");
}

/// `--check` is a CI gate, so its exit code is the contract: 1 when a rule
/// fails, 1 when a rule cannot even run, 0 only when everything passed.
#[test]
fn check_exits_one_on_a_violation() {
    let fx = Fx::new();
    std::fs::write(fx.path("d.csv"), "order_id\n1\n1\n").unwrap();
    std::fs::write(
        fx.path("q.toml"),
        "[[rule]]\ncolumn = \"order_id\"\nkind = \"unique\"\n",
    )
    .unwrap();

    let run = fx.run(&["--check", &fx.path("d.csv"), "--rules", &fx.path("q.toml")]);
    assert_eq!(run.code, Some(1), "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("order_id"),
        "stdout was:\n{}",
        run.stdout
    );
}

/// A compare rule fails `--check` and the report names both values.
#[test]
fn check_reports_a_two_column_rule_with_both_values() {
    let fx = Fx::new();
    std::fs::write(
        fx.path("dates.csv"),
        "start,end\n2024-01-01,2024-01-05\n2024-02-01,2024-01-01\n",
    )
    .unwrap();
    std::fs::write(
        fx.path("rules.toml"),
        "[[rule]]\ncolumn = \"end\"\nkind = \"compare\"\nop = \">=\"\nother_column = \"start\"\n",
    )
    .unwrap();
    let run = fx.run(&[
        "--check",
        &fx.path("dates.csv"),
        "--rules",
        &fx.path("rules.toml"),
    ]);
    assert_eq!(run.code, Some(1), "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("end=2024-01-01, start=2024-02-01"),
        "stdout was:\n{}",
        run.stdout
    );
}

#[test]
fn check_exits_zero_when_clean() {
    let fx = Fx::new();
    std::fs::write(fx.path("d.csv"), "order_id\n1\n2\n").unwrap();
    std::fs::write(
        fx.path("q.toml"),
        "[[rule]]\ncolumn = \"order_id\"\nkind = \"unique\"\n",
    )
    .unwrap();

    let run = fx.run(&["--check", &fx.path("d.csv"), "--rules", &fx.path("q.toml")]);
    run.ok("--check on clean data");
}

/// Rules nothing can fail passed: a broken pattern, a misspelt key, no rules.
#[test]
fn check_exits_one_on_a_rule_that_cannot_run() {
    let fx = Fx::new();
    std::fs::write(fx.path("d.csv"), "id\n1\n").unwrap();
    for rules in [
        "[[rule]]\ncolumn = \"id\"\nkind = \"regex\"\npattern = \"[0-9\"\n",
        "[[rule]]\ncolumn = \"id\"\nkind = \"regex\"\npattrn = \"[a-z]\"\n",
        "[[rules]]\ncolumn = \"id\"\nkind = \"unique\"\n",
        "",
    ] {
        std::fs::write(fx.path("q.toml"), rules).unwrap();
        let run = fx.run(&["--check", &fx.path("d.csv"), "--rules", &fx.path("q.toml")]);
        assert_eq!(run.code, Some(1), "{rules}\nstdout:\n{}", run.stdout);
    }
}

#[test]
fn check_exits_one_on_an_unknown_column() {
    let fx = Fx::new();
    std::fs::write(fx.path("d.csv"), "order_id\n1\n").unwrap();
    std::fs::write(
        fx.path("q.toml"),
        "[[rule]]\ncolumn = \"missing\"\nkind = \"unique\"\n",
    )
    .unwrap();

    let run = fx.run(&["--check", &fx.path("d.csv"), "--rules", &fx.path("q.toml")]);
    assert_eq!(
        run.code,
        Some(1),
        "a rule that cannot run must fail the gate; stderr:\n{}",
        run.stderr
    );
}

#[test]
fn relationships_names_a_shared_key() {
    let fx = Fx::new();
    let sub = fx.dir.path().join("rel");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("orders.csv"), "customer_id\n1\n2\n").unwrap();
    std::fs::write(sub.join("customers.csv"), "id\n1\n2\n").unwrap();

    let run = fx.run(&["--relationships", &sub.to_string_lossy()]);
    run.ok("--relationships");
    assert!(
        run.stdout.contains("customer_id"),
        "stdout was:\n{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("orphans"),
        "stdout was:\n{}",
        run.stdout
    );
}

#[test]
fn stream_mode_reads_schema_without_the_row_cap() {
    let fx = Fx::new();
    let mut s = String::from("id,name\n");
    for i in 0..50_000 {
        s.push_str(&format!("{i},row{i}\n"));
    }
    std::fs::write(fx.path("big.csv"), s).unwrap();

    let run = fx.run(&[
        "--sql",
        &fx.path("big.csv"),
        "--query",
        "SELECT count(*) AS n FROM data",
        "--stream",
        "--rows",
        "10",
    ]);
    run.ok("--sql --stream");
    assert!(
        run.stdout.contains("50000"),
        "the whole file must be counted even with a tiny row cap; stdout was:\n{}",
        run.stdout
    );
}

#[test]
fn a_save_the_row_cap_cut_warns_on_stderr() {
    let fx = Fx::new();
    let save = |name: &str, query: &str| {
        let target = fx.path(name);
        let run = fx.run(&[
            "--sql",
            &fx.path("a.csv"),
            "--query",
            query,
            "--rows",
            "3",
            "--sql-write-to",
            &target,
            "--sql-write-table",
            "t",
        ]);
        run.ok("--sql --sql-write-to");
        run.stderr
    };

    let cut = save("cut.sqlite", "SELECT i FROM range(5) t(i)");
    assert!(
        cut.contains("warning") && cut.contains("--rows all"),
        "a short file must say so; stderr was:\n{cut}"
    );
    for (name, query) in [
        ("exact.sqlite", "SELECT i FROM range(3) t(i)"),
        ("whole.duckdb", "SELECT i FROM range(5) t(i)"),
    ] {
        let quiet = save(name, query);
        assert!(!quiet.contains("warning"), "{name}: stderr was:\n{quiet}");
    }

    // Every row of `data` is written here, but `data` stopped at the cap: a.csv has
    // three rows, and this reads two.
    let target = fx.path("part.duckdb");
    let run = fx.run(&[
        "--sql",
        &fx.path("a.csv"),
        "--query",
        "SELECT * FROM data",
        "--rows",
        "2",
        "--sql-write-to",
        &target,
        "--sql-write-table",
        "t",
    ]);
    run.ok("--sql --sql-write-to from a partly read file");
    assert!(
        run.stderr.contains("warning"),
        "a partly read input must say so too; stderr was:\n{}",
        run.stderr
    );
}

/// `--rows` caps the read, and a capped read must not be written over the file it
/// came from: `--merge --merge-out %A` is how a git merge driver runs.
#[test]
fn a_capped_read_is_not_written_over_its_own_file() {
    let fx = Fx::new();
    let recipe = fx.path("r.ocp");
    std::fs::write(
        &recipe,
        "version = 1\n\n[[steps]]\nstep = \"rename\"\n\n[[steps.renames]]\nfrom = \"city\"\nto = \"town\"\n",
    )
    .unwrap();
    let file = fx.path("a.csv");
    let other = fx.path("b.csv");
    let before = std::fs::read(&file).unwrap();
    for args in [
        vec!["--convert", &file, &file],
        vec!["--recipe", &recipe, &file, "--recipe-out", &file],
        vec![
            "--merge",
            &file,
            &other,
            "--merge-key",
            "id",
            "--merge-prefer",
            "1",
            "--merge-out",
            &file,
        ],
    ] {
        let mut args = args.clone();
        args.extend(["--rows", "2"]);
        let run = fx.run(&args);
        assert_ne!(run.code, Some(0), "{args:?}: {}", run.stderr);
        assert!(
            run.stderr.contains("--rows all"),
            "{args:?}: {}",
            run.stderr
        );
        assert_eq!(std::fs::read(&file).unwrap(), before, "{args:?}");
    }
}

/// One warning, from one place, wherever the row cap can change the answer, and
/// none where it cannot: the first rows are the first rows however many were read.
#[test]
fn a_capped_read_warns_where_the_rows_matter() {
    let fx = Fx::new();
    let rules = fx.path("rules.toml");
    std::fs::write(&rules, "[[rule]]\ncolumn = \"id\"\nkind = \"unique\"\n").unwrap();
    let (a, b, out) = (fx.path("a.csv"), fx.path("b.csv"), fx.path("out.csv"));
    let warns: Vec<Vec<&str>> = vec![
        vec!["--outliers", &a],
        vec!["--tail", &a],
        vec!["--sample", &a],
        vec!["--dedupe", &a],
        vec!["--shapes", &a, "--shapes-column", "city"],
        vec!["--lookups", &a],
        vec!["--check", &a, "--rules", &rules],
        vec!["--diff", &a, &b],
        vec!["--head", &a, "--sort-by", "amount"],
        vec!["--convert", &a, &out],
    ];
    for args in warns {
        let mut with_cap = args.clone();
        with_cap.extend(["--rows", "2"]);
        let run = fx.run(&with_cap);
        assert!(
            run.stderr.contains("warning: only the first 2 rows of")
                && run.stderr.contains("--rows all"),
            "{args:?}: {}",
            run.stderr
        );
        assert_eq!(
            run.stderr.matches(&format!("rows of {a}")).count(),
            1,
            "{args:?}: {}",
            run.stderr
        );
    }
    let quiet: Vec<Vec<&str>> = vec![
        vec!["--head", &a],
        vec!["--schema", &a],
        vec!["--describe", &a],
        vec!["--compare-schemas", &a, &b],
    ];
    for args in quiet {
        let mut with_cap = args.clone();
        with_cap.extend(["--rows", "2"]);
        let run = fx.run(&with_cap);
        assert!(!run.stderr.contains("warning"), "{args:?}: {}", run.stderr);
    }
    let run = fx.run(&["--outliers", &a]);
    assert!(
        !run.stderr.contains("warning"),
        "a whole read: {}",
        run.stderr
    );
}

/// The row that decides it lies past the real default cap. A check that stops short
/// of it says all clear, and a conversion that stops short of it loses it.
#[test]
fn checks_and_conversions_read_past_the_default_row_cap() {
    let fx = Fx::new();
    let write = |name: &str, last: u32| {
        let path = fx.path(name);
        let mut f = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        f.write_all(b"v\n").unwrap();
        for _ in 0..2_000_000 {
            f.write_all(b"1\n").unwrap();
        }
        writeln!(f, "{last}").unwrap();
        path
    };
    let (big, other) = (write("big.csv", 777), write("other.csv", 888));
    let rules = fx.path("max.toml");
    std::fs::write(
        &rules,
        "[[rule]]\ncolumn = \"v\"\nkind = \"range\"\nmax = 10\n",
    )
    .unwrap();

    let run = fx.run(&["--check", &big, "--rules", &rules]);
    assert_eq!(
        run.code,
        Some(1),
        "--check missed the break: {}",
        run.stderr
    );
    let run = fx.run(&["--diff", &big, &other]);
    assert!(
        run.stderr.contains("only in A: 1"),
        "--diff missed the difference: {}",
        run.stderr
    );
    let run = fx.run(&["--tail", &big, "-n", "1"]);
    run.ok("--tail");
    assert!(
        run.stdout.contains("777"),
        "--tail printed rows that are not the last: {}",
        run.stdout
    );
    let out = fx.path("converted.csv");
    fx.run(&["--convert", &big, &out]).ok("--convert");
    let lines = std::fs::read_to_string(&out).unwrap().lines().count();
    assert_eq!(lines, 2_000_002, "a header and every row");
}

/// `--classify` sends cell data to a third party, so a stock install must
/// refuse it and say how to allow it. The mistakes in the flags come first:
/// they are reported whether or not the feature is on.
#[test]
fn classify_is_refused_until_it_is_switched_on() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let off = fx.run(&[
        "--classify",
        "Is this city in Asia?",
        "--classify-columns",
        "city",
        &a,
    ]);
    assert_ne!(off.code, Some(0), "{}", off.stdout);
    assert!(off.stdout.is_empty(), "nothing is printed: {}", off.stdout);
    assert!(off.stderr.contains("switched off"), "{}", off.stderr);
    assert!(off.stderr.contains("OCTA_JEV_ENABLED"), "{}", off.stderr);

    let both = fx.run(&[
        "--classify",
        "Which?",
        "--classify-columns",
        "city",
        "--classify-category",
        "asia",
        "--classify-levels",
        "low,high",
        &a,
    ]);
    assert_ne!(both.code, Some(0));
    assert!(both.stderr.contains("not both"), "{}", both.stderr);

    let stray = fx.run(&["--head", &a, "--classify-columns", "city"]);
    assert_ne!(stray.code, Some(0));
    assert!(
        stray
            .stderr
            .contains("--classify-columns works with --classify"),
        "{}",
        stray.stderr
    );
}

#[test]
fn a_calculated_column_name_you_chose_must_be_free() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let taken = fx.run(&[
        "--calculate",
        "rank",
        &a,
        "--calc-column",
        "amount",
        "--calc-name",
        "city",
    ]);
    assert_ne!(taken.code, Some(0), "{}", taken.stdout);
    assert!(taken.stderr.contains("already exists"), "{}", taken.stderr);
    let free = fx.run(&[
        "--calculate",
        "rank",
        &a,
        "--calc-column",
        "amount",
        "--calc-name",
        "place",
    ]);
    free.ok("--calculate --calc-name");
    assert!(free.first_line().contains("place"), "{}", free.first_line());
}

/// The calculated-column kinds added in 0.22.0 and their own options:
/// the value some rows before, and ABC classes with their two limits.
#[test]
fn calculate_takes_an_offset_and_abc_limits() {
    let fx = Fx::new();
    write(fx.dir.path(), "t.csv", "id,amount\n1,10\n2,70\n3,20\n");
    let t = fx.path("t.csv");
    let previous = fx.run(&[
        "--calculate",
        "previous",
        &t,
        "--calc-column",
        "amount",
        "--order-by",
        "id",
        "--calc-offset",
        "2",
    ]);
    previous.ok("--calculate previous");
    assert_eq!(previous.stdout.lines().nth(3), Some("3\t20\t10"));
    let abc = fx.run(&[
        "--calculate",
        "abc",
        &t,
        "--calc-column",
        "amount",
        "--abc-a",
        "60",
        "--abc-b",
        "90",
    ]);
    abc.ok("--calculate abc");
    let classes: Vec<&str> = abc.stdout.lines().skip(1).collect();
    assert_eq!(classes, ["1\t10\tC", "2\t70\tA", "3\t20\tB"]);
    let bad = fx.run(&[
        "--calculate",
        "abc",
        &t,
        "--calc-column",
        "amount",
        "--abc-a",
        "95",
        "--abc-b",
        "90",
    ]);
    assert_ne!(bad.code, Some(0), "{}", bad.stdout);
}

/// `--outlier-method neighbours`: a spike stands out against the values
/// around it, and the method refuses to run without its order column.
#[test]
fn outliers_by_neighbours_needs_an_order_and_finds_a_spike() {
    let fx = Fx::new();
    let mut csv = String::from("day,visits\n");
    for i in 0..30 {
        let v = if i == 15 { 900 } else { 100 + i % 3 };
        csv.push_str(&format!("2024-01-{:02},{v}\n", i + 1));
    }
    write(fx.dir.path(), "daily.csv", &csv);
    let f = fx.path("daily.csv");
    let found = fx.run(&[
        "--outliers",
        &f,
        "--outlier-method",
        "neighbours",
        "--order-by",
        "day",
        "--outlier-cols",
        "visits",
        "--outlier-window",
        "5",
    ]);
    found.ok("--outliers neighbours");
    let rows: Vec<&str> = found.stdout.lines().skip(1).collect();
    assert_eq!(rows, ["15\tvisits\t900"]);
    let no_order = fx.run(&["--outliers", &f, "--outlier-method", "neighbours"]);
    assert_ne!(no_order.code, Some(0), "{}", no_order.stdout);
    assert!(
        no_order.stderr.contains("order column"),
        "{}",
        no_order.stderr
    );
}

#[test]
fn stream_warns_when_the_action_cannot_use_it() {
    let fx = Fx::new();
    let run = fx.run(&["--schema", &fx.path("a.csv"), "--stream"]);
    run.ok("--schema --stream");
    assert!(
        run.stderr.contains("--stream"),
        "an ignored flag must say so; stderr was:\n{}",
        run.stderr
    );
}

/// Every shell `--completions` advertises produces a script and exits 0.
///
/// The scripts come from clap's derive, so this does not test clap; it tests
/// that the flag is still wired to a handler and that each shell clap knows
/// about actually renders. The per-shell marker keeps it honest: an empty
/// stdout with a zero exit would otherwise pass.
#[test]
fn completions_render_for_every_shell() {
    let fx = Fx::new();
    let cases = [
        ("bash", "_octa()"),
        ("zsh", "#compdef octa"),
        ("fish", "complete -c octa"),
        ("powershell", "Register-ArgumentCompleter"),
        ("elvish", "edit:completion:arg-completer"),
    ];
    for (shell, marker) in cases {
        let run = fx.run(&["--completions", shell]);
        run.ok(&format!("--completions {shell}"));
        assert!(
            run.stdout.contains(marker),
            "--completions {shell} did not look like a {shell} script:\n{}",
            run.stdout
        );
        // The script has to know about the flags, or it completes nothing.
        assert!(
            run.stdout.contains("--schema"),
            "--completions {shell} did not mention --schema"
        );
    }
}

/// An unknown shell is a parse error naming the ones that exist, not a
/// silently empty script.
#[test]
fn completions_reject_an_unknown_shell() {
    let fx = Fx::new();
    let run = fx.run(&["--completions", "tcsh"]);
    assert_eq!(run.code, Some(2), "stderr:\n{}", run.stderr);
    assert!(run.stderr.contains("zsh"), "stderr:\n{}", run.stderr);
}

/// `--harmonise-schema --combine` folds a drifted folder into ONE file with
/// a provenance column, instead of writing a harmonised copy of each input.
#[test]
fn harmonise_combine_writes_one_file_with_provenance() {
    let dir = tempfile::tempdir().expect("tempdir");
    // A config dir of its own: octa writes settings.toml on first run, and
    // pointing it at the folder being scanned would put that file INTO the
    // combine. The scan reads every format it knows, TOML included.
    let cfg = tempfile::tempdir().expect("config tempdir");
    std::fs::write(dir.path().join("jan.csv"), "id,amount\n1,10\n").expect("written");
    std::fs::write(dir.path().join("feb.csv"), "id,amount,note\n2,20,late\n").expect("written");
    let out = dir.path().join("combined.csv");

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_octa"))
        .arg("--harmonise-schema")
        .arg(dir.path())
        .arg("--combine")
        .arg("--out")
        .arg(&out)
        .env("OCTA_CONFIG_DIR", cfg.path())
        .output()
        .expect("octa runs");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let written = std::fs::read_to_string(&out).expect("output exists");
    let header = written.lines().next().expect("header");
    assert!(header.contains("source_file"), "header: {header}");
    assert!(
        header.contains("note"),
        "union schema keeps the extra column"
    );
    assert_eq!(written.lines().count(), 3, "header plus two rows");
}

/// Combining produces one file, so pointing it at a folder is a refusal
/// rather than a surprise.
#[test]
fn harmonise_combine_without_an_out_file_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = tempfile::tempdir().expect("config tempdir");
    std::fs::write(dir.path().join("a.csv"), "id\n1\n").expect("written");

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_octa"))
        .arg("--harmonise-schema")
        .arg(dir.path())
        .arg("--combine")
        .env("OCTA_CONFIG_DIR", cfg.path())
        .output()
        .expect("octa runs");

    assert!(!output.status.success(), "a missing --out must not succeed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--out"),
        "the message names the flag: {stderr}"
    );
}

// --- `--api`: a saved REST endpoint ---------------------------------------
//
// The only action whose source is a socket rather than a path, so it needs a
// server. A std-only stub keeps it in this file instead of behind an env gate
// like the live-database tests.

/// Serve `pages` in order on a loopback port, then stop.
fn stub_api(pages: Vec<String>) -> (u16, std::thread::JoinHandle<()>) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        for body in pages {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut l = String::new();
                if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                    break;
                }
            }
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    (port, handle)
}

/// Write a settings file holding one saved endpoint pointing at `port`.
fn config_with_api(fx: &Fx, port: u16) {
    let cfg = fx.dir.path().join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("settings.toml"),
        format!(
            r#"
[[api_connections]]
id = "api-smoke"
name = "Smoke"
base_url = "http://127.0.0.1:{port}"
path = "rows"
records_pointer = ""
timeout_secs = 5

[api_connections.auth]
kind = "None"

[api_connections.paging]
kind = "None"
"#
        ),
    )
    .unwrap();
}

#[test]
fn api_reads_a_saved_endpoint() {
    let fx = Fx::new();
    let (port, server) = stub_api(vec![
        r#"[{"id":1,"city":"Tokyo"},{"id":2,"city":"Helsinki"}]"#.to_string(),
    ]);
    config_with_api(&fx, port);

    let out = fx.run(&["--api", "Smoke"]);
    out.ok("--api");
    assert!(
        out.first_line().contains("id") && out.first_line().contains("city"),
        "expected the endpoint's columns, got: {}",
        out.stdout
    );
    assert!(out.stdout.contains("Tokyo"), "{}", out.stdout);
    let _ = server.join();
}

#[test]
fn api_honours_the_output_format() {
    let fx = Fx::new();
    let (port, server) = stub_api(vec![r#"[{"id":1,"city":"Tokyo"}]"#.to_string()]);
    config_with_api(&fx, port);

    let out = fx.run(&["--api", "Smoke", "-f", "csv"]);
    out.ok("--api -f csv");
    assert_eq!(out.first_line(), "id,city");
    let _ = server.join();
}

/// A name that is not saved must fail with a list of what is, not a panic and
/// not a silent empty table.
#[test]
fn api_names_the_connections_it_knows() {
    let fx = Fx::new();
    let (port, server) = stub_api(Vec::new());
    config_with_api(&fx, port);

    let out = fx.run(&["--api", "Nope"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout:{}\nstderr:{}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stderr.contains("Smoke"),
        "the error should list what exists: {}",
        out.stderr
    );
    drop(server);
}

/// `--api-path` is joined under the saved base URL. An absolute URL passed
/// there must not become the address: the host is the user's decision.
#[test]
fn api_path_cannot_redirect_to_another_host() {
    let fx = Fx::new();
    let (port, server) = stub_api(vec![r#"[{"id":1}]"#.to_string()]);
    config_with_api(&fx, port);

    let out = fx.run(&["--api", "Smoke", "--api-path", "http://127.0.0.1:1/evil"]);
    // It reached the stub (which serves any path), not port 1.
    out.ok("--api with an absolute --api-path");
    assert!(out.stdout.contains("id"), "{}", out.stdout);
    let _ = server.join();
}

/// `--merge` with an original takes each version's own change and exits 0;
/// a real clash exits 1 and writes nothing (the git merge-driver contract);
/// `--merge-prefer` settles it. Without an original any difference clashes,
/// and more than two versions work. `--merge-format` reads files without an
/// extension, as git hands them to a driver.
#[test]
fn merge_takes_n_versions_gates_on_conflicts_and_reads_extensionless_files() {
    let fx = Fx::new();
    write(fx.dir.path(), "base", "id,v,w\n1,x,p\n2,y,q\n");
    write(fx.dir.path(), "v1", "id,v,w\n1,X,p\n2,y,q\n");
    write(fx.dir.path(), "v2", "id,v,w\n1,x,p\n2,Y,q\n");
    write(fx.dir.path(), "v3", "id,v,w\n1,x,P\n2,y,q\n");
    write(fx.dir.path(), "clash", "id,v,w\n1,other,p\n2,y,q\n");
    let p = |n: &str| fx.path(n);
    let fmt = ["--merge-key", "id", "--merge-format", "csv"];

    let clean = fx.run(
        &[
            &[
                "--merge",
                &p("v1"),
                &p("v2"),
                &p("v3"),
                "--merge-original",
                &p("base"),
            ][..],
            &fmt,
        ]
        .concat(),
    );
    clean.ok("--merge with an original");
    assert_eq!(clean.first_line(), "id\tv\tw");
    assert!(
        clean.stdout.contains("1\tX\tP") && clean.stdout.contains("2\tY\tq"),
        "{}",
        clean.stdout
    );

    let out = p("merged.csv");
    let conflict = fx.run(
        &[
            &[
                "--merge",
                &p("v1"),
                &p("clash"),
                "--merge-original",
                &p("base"),
                "--merge-out",
                &out,
            ][..],
            &fmt,
        ]
        .concat(),
    );
    assert_eq!(
        conflict.code,
        Some(1),
        "a conflict must exit 1\n{}",
        conflict.stderr
    );
    assert_eq!(
        conflict.first_line(),
        "row\tcolumn\toriginal\tversion_1\tversion_2"
    );
    assert!(
        !std::path::Path::new(&out).exists(),
        "nothing may be written on a conflict"
    );

    let prefer = fx.run(
        &[
            &[
                "--merge",
                &p("v1"),
                &p("clash"),
                "--merge-original",
                &p("base"),
                "--merge-out",
                &out,
                "--merge-prefer",
                "2",
            ][..],
            &fmt,
        ]
        .concat(),
    );
    prefer.ok("--merge --merge-prefer 2");
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "id,v,w\n1,other,p\n2,y,q\n"
    );

    // No original: v1 and v2 differ in two cells, so both ask.
    let no_base = fx.run(&[&["--merge", &p("v1"), &p("v2")][..], &fmt].concat());
    assert_eq!(no_base.code, Some(1));
    assert_eq!(no_base.stdout.lines().count(), 3, "{}", no_base.stdout);
}

/// `--recipe` replays a saved recipe by column name; a step whose column is
/// gone means nothing is written and exit 1, so a pipeline never picks up a
/// half-applied table.
#[test]
fn recipe_replays_by_name_and_refuses_a_partial_run() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "clean.ocp",
        "version = 1\n\n[[steps]]\nstep = \"rename\"\nrenames = [{ from = \"city\", to = \"town\" }]\n\n\
         [[steps]]\nstep = \"sort\"\nby = [{ column = \"id\", descending = true }]\n",
    );
    let recipe = fx.path("clean.ocp");
    let out = fx.run(&["--recipe", &recipe, &fx.path("a.csv")]);
    out.ok("--recipe");
    assert_eq!(out.first_line(), "id\ttown\tamount");
    assert!(
        out.stdout.lines().nth(1).unwrap().starts_with("3\t"),
        "{}",
        out.stdout
    );

    // No `city` column, so the rename cannot run.
    write(fx.dir.path(), "nocity.csv", "id,other\n1,x\n");
    let dest = fx.path("never.csv");
    let failed = fx.run(&[
        "--recipe",
        &recipe,
        &fx.path("nocity.csv"),
        "--recipe-out",
        &dest,
    ]);
    assert_eq!(
        failed.code,
        Some(1),
        "a skipped step must exit 1\n{}",
        failed.stderr
    );
    assert!(
        failed.stderr.contains("`city` not found"),
        "{}",
        failed.stderr
    );
    assert!(!std::path::Path::new(&dest).exists());
}

/// `--merge-out %A` (a git merge driver) and `--recipe-out` over the input write
/// the file back as it was: separator, decimal comma, byte order mark.
#[test]
fn merge_and_recipe_write_a_file_back_as_it_was() {
    let fx = Fx::new();
    let rows = |two: &str, three: &str| {
        format!("\u{feff}id;preis;name\n1;1,5;a\n2;{two};b\n3;3,75;{three}\n")
    };
    write(fx.dir.path(), "base", &rows("2,25", "c"));
    write(fx.dir.path(), "ours", &rows("9,99", "c"));
    write(fx.dir.path(), "theirs", &rows("2,25", "C"));
    let p = |n: &str| fx.path(n);
    fx.run(&[
        "--merge",
        &p("ours"),
        &p("theirs"),
        "--merge-original",
        &p("base"),
        "--merge-key",
        "id",
        "--merge-format",
        "x.csv",
        "--merge-out",
        &p("ours"),
    ])
    .ok("--merge over a version");
    assert_eq!(
        std::fs::read_to_string(p("ours")).unwrap(),
        rows("9,99", "C")
    );

    write(
        fx.dir.path(),
        "r.ocp",
        "version = 1\n\n[[steps]]\nstep = \"rename\"\nrenames = [{ from = \"name\", to = \"n\" }]\n",
    );
    write(fx.dir.path(), "de.csv", &rows("2,25", "c"));
    fx.run(&[
        "--recipe",
        &p("r.ocp"),
        &p("de.csv"),
        "--recipe-out",
        &p("de.csv"),
    ])
    .ok("--recipe over its input");
    assert_eq!(
        std::fs::read_to_string(p("de.csv")).unwrap(),
        rows("2,25", "c").replace(";name", ";n")
    );
}

/// `--test-data`: the asked number of rows, the same header, repeatable with
/// `--seed`; several inputs write one file each into a folder.
#[test]
fn test_data_generates_repeatable_rows_and_writes_several_into_a_folder() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let run = |seed: &str| {
        let out = fx.run(&["--test-data", &a, "--test-data-rows", "5", "--seed", seed]);
        out.ok("--test-data");
        out.stdout
    };
    let first = run("1");
    assert_eq!(first.lines().next(), Some("id\tcity\tamount"));
    assert_eq!(first.lines().count(), 6);
    assert_eq!(first, run("1"), "the same seed must give the same rows");

    let dir = fx.dir.path().join("td");
    std::fs::create_dir(&dir).unwrap();
    let b = fx.path("b.csv");
    fx.run(&[
        "--test-data",
        &a,
        &b,
        "--test-data-out",
        &dir.to_string_lossy(),
    ])
    .ok("--test-data with two inputs");
    assert!(dir.join("a_test.csv").exists() && dir.join("b_test.csv").exists());

    let refused = fx.run(&["--test-data", &a, &b]);
    assert_eq!(refused.code, Some(1), "two inputs need a folder");
}

/// `--overlaps`: pairs on stdout, exit 1 when any; exit 0 when the lanes
/// keep them apart.
#[test]
fn overlaps_gates_on_overlapping_spans_per_lane() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "book.csv",
        "room,start,end\nA,2026-01-01 09:00,2026-01-01 10:30\nA,2026-01-01 10:00,2026-01-01 11:00\n\
         B,2026-01-01 10:15,2026-01-01 10:45\n",
    );
    let f = fx.path("book.csv");
    let hit = fx.run(&["--overlaps", &f, "--overlaps-lane", "room"]);
    assert_eq!(hit.code, Some(1), "an overlap must exit 1\n{}", hit.stderr);
    assert_eq!(
        hit.first_line(),
        "room\trow_a\tlabel_a\tstart_a\tend_a\trow_b\tlabel_b\tstart_b\tend_b"
    );
    assert_eq!(hit.stdout.lines().count(), 2, "{}", hit.stdout);

    // Without lanes all three share time: three pairs.
    let all = fx.run(&["--overlaps", &f]);
    assert_eq!(all.stdout.lines().count(), 4, "{}", all.stdout);

    write(
        fx.dir.path(),
        "apart.csv",
        "start,end\n2026-01-01 09:00,2026-01-01 10:00\n2026-01-01 10:00,2026-01-01 11:00\n",
    );
    fx.run(&["--overlaps", &fx.path("apart.csv")])
        .ok("touching spans do not overlap");

    // A row that could not be checked is not a clean run.
    write(
        fx.dir.path(),
        "tbd.csv",
        "start,end\n2026-01-01 09:00,2026-01-01 10:00\n2026-01-02 09:00,tbd\n",
    );
    let tbd = fx.run(&[
        "--overlaps",
        &fx.path("tbd.csv"),
        "--overlaps-start",
        "start",
        "--overlaps-end",
        "end",
    ]);
    assert_eq!(tbd.code, Some(1), "{}", tbd.stderr);
    assert!(tbd.stderr.contains("no date"), "{}", tbd.stderr);
}

/// `--shapes`: one row per shape, most common first, header first.
#[test]
fn shapes_lists_the_column_shapes_most_common_first() {
    let fx = Fx::new();
    write(fx.dir.path(), "pc.csv", "pc\nD-10115\nD-80331\n12345\n");
    let out = fx.run(&["--shapes", &fx.path("pc.csv"), "--shapes-column", "pc"]);
    out.ok("--shapes");
    assert_eq!(out.first_line(), "shape\tcount\texample");
    assert_eq!(out.stdout.lines().nth(1), Some("A-99999\t2\tD-10115"));
}

/// `--shapes` writes a run of letters once; `--shapes-exact` letter by letter.
#[test]
fn shapes_go_by_word_unless_asked_for_every_letter() {
    let fx = Fx::new();
    write(fx.dir.path(), "n.csv", "name\nAnna Schmidt\nBob Li\n");
    let words = fx.run(&["--shapes", &fx.path("n.csv"), "--shapes-column", "name"]);
    words.ok("--shapes");
    assert_eq!(words.stdout.lines().nth(1), Some("Aa Aa\t2\tAnna Schmidt"));
    let exact = fx.run(&[
        "--shapes",
        &fx.path("n.csv"),
        "--shapes-column",
        "name",
        "--shapes-exact",
    ]);
    exact.ok("--shapes --shapes-exact");
    assert_eq!(exact.stdout.lines().count(), 3, "{}", exact.stdout);
}

/// `--lookups`: one row per key and following column, header first.
#[test]
fn lookups_reports_the_columns_a_key_decides() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "flat.csv",
        "order,customer,city\n1,c1,Berlin\n2,c1,Berlin\n3,c2,Munich\n4,c2,Munich\n",
    );
    let out = fx.run(&["--lookups", &fx.path("flat.csv")]);
    out.ok("--lookups");
    assert_eq!(
        out.first_line(),
        "key\tfollows\tconsistency_percent\tconflicting_keys\tbreaking_rows"
    );
    assert!(out.stdout.contains("customer\tcity\t100"), "{}", out.stdout);
}

#[path = "common/git_repo.rs"]
mod git_repo;

/// `--cell-history`: the commit that raised the price is listed, the rename
/// is not (the value did not change there).
#[test]
fn cell_history_lists_the_commit_that_changed_the_price() {
    let Some((_d, file)) = git_repo::git_repo_with_price_change() else {
        return;
    };
    let f = file.to_string_lossy().into_owned();
    let fx = Fx::new();
    let out = fx.run(&[
        "--cell-history",
        &f,
        "--history-column",
        "price",
        "--history-key",
        "id",
        "--history-value",
        "2",
    ]);
    out.ok("--cell-history");
    assert_eq!(
        out.first_line(),
        "commit\tdate\tauthor\tsubject\tvalue\tchange"
    );
    assert!(
        out.stdout.contains("raise price\t25\tchanged"),
        "{}",
        out.stdout
    );
}

/// A log file opens as a table through every file action; `--head` shows
/// the log columns.
#[test]
fn head_reads_an_nginx_log_as_a_table() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "access.log",
        "1.2.3.4 - - [10/Oct/2026:13:55:36 +0000] \"GET / HTTP/1.1\" 200 12 \"-\" \"curl\"\n",
    );
    let out = fx.run(&["--head", &fx.path("access.log")]);
    out.ok("--head on a log");
    assert_eq!(
        out.first_line(),
        "timestamp\tutc_offset\tclient\tuser\tmethod\tpath\tprotocol\tstatus\tbytes\treferer\tuser_agent"
    );
}

/// `--spatial-join`: a point inside the square gets its name, one outside
/// stays empty.
#[test]
fn spatial_join_gives_each_point_its_polygon() {
    let fx = Fx::new();
    write(fx.dir.path(), "pts.csv", "id,lat,lon\na,1,1\nb,5,5\n");
    write(
        fx.dir.path(),
        "square.geojson",
        "{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Feature\",\"properties\":{\"name\":\"sq\"},\"geometry\":{\"type\":\"Polygon\",\"coordinates\":[[[0,0],[2,0],[2,2],[0,2],[0,0]]]}}]}",
    );
    let out = fx.run(&[
        "--spatial-join",
        &fx.path("pts.csv"),
        "--spatial-layer",
        &fx.path("square.geojson"),
    ]);
    out.ok("--spatial-join");
    assert_eq!(out.first_line(), "id\tlat\tlon\tsquare_name");
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines[1].ends_with("\tsq"), "{}", out.stdout);
    assert!(lines[2].ends_with('\t'), "{}", out.stdout);
}

/// `--seasonality`: one row per point, and too little history says why.
#[test]
fn seasonality_prints_one_row_per_point() {
    let fx = Fx::new();
    let csv = "month,sales\n2024-01-01,100\n2024-02-01,101\n2024-03-01,102\n2024-04-01,103\n2024-05-01,104\n2024-06-01,115\n2024-07-01,116\n2024-08-01,107\n2024-09-01,108\n2024-10-01,109\n2024-11-01,110\n2024-12-01,111\n2025-01-01,112\n2025-02-01,113\n2025-03-01,114\n2025-04-01,115\n2025-05-01,116\n2025-06-01,127\n2025-07-01,128\n2025-08-01,119\n2025-09-01,120\n2025-10-01,121\n2025-11-01,122\n2025-12-01,123\n";
    write(fx.dir.path(), "sales.csv", csv);
    let args = |file: &str| -> Vec<String> {
        [
            "--seasonality",
            file,
            "--seasonality-x",
            "month",
            "--seasonality-y",
            "sales",
        ]
        .map(String::from)
        .to_vec()
    };
    let file = fx.path("sales.csv");
    let argv = args(&file);
    let out = fx.run(&argv.iter().map(String::as_str).collect::<Vec<_>>());
    out.ok("--seasonality");
    assert_eq!(out.first_line(), "x\tvalue\ttrend\tseasonal\trest");
    assert_eq!(out.stdout.lines().count(), 25, "{}", out.stdout);
    // June and July stand 10 above the line in both years: that is pattern.
    let june: Vec<&str> = out.stdout.lines().nth(6).unwrap().split('\t').collect();
    assert_eq!(june[0], "2024-06-01");
    assert!(june[3].parse::<f64>().unwrap() > 5.0, "{}", out.stdout);
    assert!(out.stderr.contains("season length: 12"), "{}", out.stderr);
    // Two seasons always match their own average, so no percentage.
    assert!(
        out.stderr.contains("fewer than three seasons"),
        "{}",
        out.stderr
    );

    // Eleven months are not two seasons.
    let short: String = csv.lines().take(12).collect::<Vec<_>>().join("\n");
    write(fx.dir.path(), "short.csv", &short);
    let file = fx.path("short.csv");
    let argv = args(&file);
    let out = fx.run(&argv.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(out.stderr.contains("two full seasons"), "{}", out.stderr);
}

/// `--forecast`: the forecast table's header, then one row per period.
#[test]
fn forecast_prints_one_row_per_period() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "sales.csv",
        "month,sales\n2024-01-01,100\n2024-02-01,101\n2024-03-01,102\n2024-04-01,103\n2024-05-01,104\n2024-06-01,115\n2024-07-01,116\n2024-08-01,107\n2024-09-01,108\n2024-10-01,109\n2024-11-01,110\n2024-12-01,111\n2025-01-01,112\n2025-02-01,113\n2025-03-01,114\n2025-04-01,115\n2025-05-01,116\n2025-06-01,127\n2025-07-01,128\n2025-08-01,119\n2025-09-01,120\n2025-10-01,121\n2025-11-01,122\n2025-12-01,123\n",
    );
    let out = fx.run(&[
        "--forecast",
        &fx.path("sales.csv"),
        "--forecast-x",
        "month",
        "--forecast-y",
        "sales",
        "--forecast-periods",
        "3",
    ]);
    out.ok("--forecast");
    assert_eq!(out.first_line(), "x\tforecast\tlo80\thi80\tlo95\thi95");
    assert_eq!(out.stdout.lines().count(), 4, "{}", out.stdout);
}

/// An `sftp://` path goes through the cloud read path like `s3://`: with
/// nothing listening it fails as our own error, naming the SSH host, rather
/// than being read as a local file name.
#[test]
fn an_sftp_url_is_a_cloud_path_not_a_file_name() {
    let fx = Fx::new();
    let out = fx.run(&["--schema", "sftp://nobody@127.0.0.1:1/x.csv"]);
    assert_eq!(out.code, Some(1), "stderr:\n{}", out.stderr);
    assert!(
        out.stderr
            .contains("connecting to the SSH host 127.0.0.1:1"),
        "expected the SSH connect error, got:\n{}",
        out.stderr
    );
}

/// `--explain` prints the plan instead of running the query.
#[test]
fn sql_explain_prints_the_plan() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let out = fx.run(&[
        "--sql",
        &a,
        "--query",
        "SELECT * FROM data WHERE amount > 10",
        "--explain",
    ]);
    out.ok("--sql --explain");
    assert!(
        out.stdout.contains("Read whole table: data"),
        "{}",
        out.stdout
    );

    let json = fx.run(&[
        "-f",
        "json",
        "--sql",
        &a,
        "--query",
        "SELECT * FROM data",
        "--explain",
    ]);
    json.ok("--sql --explain -f json");
    let rows: Vec<serde_json::Value> = serde_json::from_str(&json.stdout).unwrap();
    assert!(rows.iter().any(|r| r["table"] == "data"), "{}", json.stdout);

    let refused = fx.run(&["--explain", "--head", &a]);
    assert_ne!(refused.code, Some(0), "--explain needs --sql or --db-query");
}

/// `--sort-by` / `--sort-desc` / `--natural` on `--head`, and the refusals.
#[test]
fn head_sorts_by_columns_and_naturally() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let top = fx.run(&[
        "--head",
        &a,
        "-n",
        "1",
        "--sort-by",
        "amount",
        "--sort-desc",
        "amount",
    ]);
    top.ok("--head --sort-by --sort-desc");
    assert_eq!(top.stdout, "id\tcity\tamount\n2\tHelsinki\t20\n");

    write(fx.dir.path(), "files.csv", "name\nfile10\nfile2\nfile1\n");
    let f = fx.path("files.csv");
    let letters = fx.run(&["--head", &f, "--sort-by", "name"]);
    assert_eq!(letters.stdout, "name\nfile1\nfile10\nfile2\n");
    let natural = fx.run(&["--head", &f, "--sort-by", "name", "--natural"]);
    assert_eq!(natural.stdout, "name\nfile1\nfile2\nfile10\n");

    let stray = fx.run(&["--head", &a, "--sort-by", "id", "--sort-desc", "city"]);
    assert_ne!(stray.code, Some(0));
    assert!(stray.stderr.contains("city"), "{}", stray.stderr);
    let unknown = fx.run(&["--head", &a, "--sort-by", "nope"]);
    assert_ne!(unknown.code, Some(0));
    assert!(unknown.stderr.contains("nope"), "{}", unknown.stderr);
    let wrong_action = fx.run(&["--tail", &a, "--sort-by", "id"]);
    assert_ne!(wrong_action.code, Some(0));
}

/// `--convert` sorts the rows it writes.
#[test]
fn convert_sorts_rows() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let out = fx.path("sorted.csv");
    fx.run(&[
        "--convert",
        &a,
        &out,
        "--sort-by",
        "amount",
        "--sort-desc",
        "amount",
    ])
    .ok("--convert --sort-by");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.lines().nth(1).unwrap().contains("Helsinki"), "{text}");
}

/// `--split-rows` alone splits the whole table into numbered parts.
#[test]
fn split_rows_alone_writes_numbered_parts() {
    let fx = Fx::new();
    let out = fx.path("split_out");
    let run = fx.run(&["--split-rows", "2", "--out-dir", &out, &fx.path("a.csv")]);
    run.ok("--split-rows");
    let mut written: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, ["a_part_0001.csv", "a_part_0002.csv"]);
}

/// `--split-size` alone keeps every file under the limit.
#[test]
fn split_size_alone_keeps_files_under_the_limit() {
    let fx = Fx::new();
    let out = fx.path("size_out");
    let run = fx.run(&["--split-size", "40B", "--out-dir", &out, &fx.path("a.csv")]);
    run.ok("--split-size");
    for entry in std::fs::read_dir(&out).unwrap() {
        let len = entry.unwrap().metadata().unwrap().len();
        assert!(len <= 40, "a part is {len} bytes");
    }
}

/// Both combine with `--partition-by`: parts are counted per folder.
#[test]
fn split_rows_combines_with_partition_by() {
    let fx = Fx::new();
    let out = fx.path("combo_out");
    let run = fx.run(&[
        "--partition-by",
        "city",
        "--partition-layout",
        "hive-parts",
        "--split-rows",
        "1",
        "--out-dir",
        &out,
        &fx.path("a.csv"),
    ]);
    run.ok("--partition-by --split-rows");
    let tokyo = std::path::Path::new(&out).join("city=Tokyo");
    assert!(tokyo.join("part-0001.csv").exists());
    assert!(tokyo.join("part-0002.csv").exists(), "Tokyo has two rows");
}

#[test]
fn split_size_rejects_a_word() {
    let fx = Fx::new();
    let run = fx.run(&[
        "--split-size",
        "huge",
        "--out-dir",
        &fx.path("x"),
        &fx.path("a.csv"),
    ]);
    assert_ne!(run.code, Some(0));
    assert!(run.stderr.contains("--split-size"), "{}", run.stderr);
}

/// A split reads every row unless `--rows` caps it on purpose. (The default
/// 2M load cap itself is too big to exceed in a smoke test and the CLI does
/// not read it from settings, so this pins the `--rows` override only.)
#[test]
fn split_reads_all_rows_unless_rows_caps_it() {
    let fx = Fx::new();
    let count = |out: &str| -> usize { std::fs::read_dir(out).unwrap().count() };
    let all = fx.path("all_out");
    fx.run(&["--split-rows", "1", "--out-dir", &all, &fx.path("a.csv")])
        .ok("--split-rows");
    assert_eq!(count(&all), 3);
    let capped = fx.path("capped_out");
    fx.run(&[
        "--rows",
        "2",
        "--split-rows",
        "1",
        "--out-dir",
        &capped,
        &fx.path("a.csv"),
    ])
    .ok("--rows --split-rows");
    assert_eq!(count(&capped), 2);
}

/// `--password-env` writes `<output>.zip`, readable only with the
/// passphrase, and the passphrase comes from the environment, never argv.
#[test]
fn convert_with_password_env_writes_an_encrypted_zip() {
    let fx = Fx::new();
    let out = fx.path("secret.csv");
    let run = Command::new(env!("CARGO_BIN_EXE_octa"))
        .args([
            "--convert",
            &fx.path("a.csv"),
            &out,
            "--password-env",
            "OCTA_TEST_PW",
        ])
        .env("OCTA_CONFIG_DIR", fx.dir.path().join("config"))
        .env("OCTA_TEST_PW", "s3cret")
        .output()
        .unwrap();
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let zip = std::path::Path::new(&out).with_extension("csv.zip");
    assert!(zip.exists(), "expected {}", zip.display());
    assert!(
        !std::path::Path::new(&out).exists(),
        "no plain copy next to the zip"
    );
    assert!(!String::from_utf8_lossy(&run.stderr).contains("s3cret"));
}

/// `--pseudonymize` writes the key and prints codes, `--restore-values` brings
/// the values back, and neither shows the passphrase.
#[test]
fn pseudonymize_and_restore_values_round_trip() {
    let fx = Fx::new();
    let people = fx.path("people.csv");
    std::fs::write(
        &people,
        "sender,receiver,zip\nAnn,Bob,01234\nBob,Ann,01234\nCy,,9\n",
    )
    .unwrap();
    let key = fx.path("people-key.csv.zip");
    let octa = |args: &[&str]| {
        let run = Command::new(env!("CARGO_BIN_EXE_octa"))
            .args(args)
            .args(["--key-file", &key, "--password-env", "OCTA_TEST_PW"])
            .env("OCTA_CONFIG_DIR", fx.dir.path().join("config"))
            .env("OCTA_TEST_PW", "s3cret")
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let (out, err) = (text(&run.stdout), text(&run.stderr));
        assert!(!out.contains("s3cret") && !err.contains("s3cret"), "{err}");
        (run.status.code(), out, err)
    };

    let (code, coded, err) = octa(&[
        "--pseudonymize",
        "sender,receiver,zip",
        &people,
        "-f",
        "csv",
    ]);
    assert_eq!(code, Some(0), "{err}");
    assert!(std::path::Path::new(&key).exists());
    assert_eq!(coded.matches("TDZAFJ-").count(), 8, "{coded}");
    assert!(
        !coded.contains("Ann") && !coded.contains("01234"),
        "{coded}"
    );
    let rows: Vec<Vec<&str>> = coded.lines().map(|l| l.split(',').collect()).collect();
    assert_eq!(rows[1][0], rows[2][1], "Ann has one code in both columns");

    // A key is never written over, and the refusal says how to go on.
    let (code, _, err) = octa(&["--pseudonymize", "sender", &people]);
    assert_eq!(code, Some(1));
    assert!(err.contains("already there"), "{err}");

    // Next month: known people keep their code.
    let next = fx.path("next.csv");
    std::fs::write(&next, "sender\nAnn\nDee\n").unwrap();
    let (code, more, err) = octa(&[
        "--pseudonymize",
        "sender",
        &next,
        "--extend-key",
        "-f",
        "csv",
    ]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(more.lines().nth(1), Some(rows[1][0]));

    let sent = fx.path("sent.csv");
    std::fs::write(&sent, &coded).unwrap();
    let (code, back, err) = octa(&[
        "--restore-values",
        "sender,receiver,zip",
        &sent,
        "-f",
        "csv",
    ]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(back, std::fs::read_to_string(&people).unwrap());

    let (code, _, err) = octa(&["--restore-values", "sender", &people]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("note: 3 cells"), "{err}");
}

#[test]
fn pseudonymize_says_what_is_missing() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    for (args, want) in [
        (vec!["--pseudonymize", "id", &a], "--key-file"),
        (
            vec!["--pseudonymize", "id", &a, "--key-file", "k.zip"],
            "--password-env",
        ),
        (
            vec![
                "--restore-values",
                "id",
                &a,
                "--key-file",
                "k.zip",
                "--extend-key",
            ],
            "--extend-key works with --pseudonymize",
        ),
        (
            vec!["--head", &a, "--key-file", "k.zip"],
            "--key-file works with",
        ),
        (
            vec!["--head", &a, "--password-env", "X"],
            "--password-env works with",
        ),
        (
            vec![
                "--pseudonymize",
                "id",
                &a,
                "--key-file",
                "k.zip",
                "--password-env",
                "OCTA_NOT_SET_ANYWHERE",
            ],
            "OCTA_NOT_SET_ANYWHERE",
        ),
    ] {
        let run = fx.run(&args);
        assert_ne!(run.code, Some(0), "{args:?}");
        assert!(run.stderr.contains(want), "{args:?}: {}", run.stderr);
    }
}

#[test]
fn password_env_names_a_missing_variable() {
    let fx = Fx::new();
    let run = fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &fx.path("x.csv"),
        "--password-env",
        "OCTA_NOT_SET_ANYWHERE",
    ]);
    assert_ne!(run.code, Some(0));
    assert!(
        run.stderr.contains("OCTA_NOT_SET_ANYWHERE"),
        "{}",
        run.stderr
    );
}

#[test]
fn batch_convert_with_password_env_writes_one_zip_per_input() {
    let fx = Fx::new();
    let out = fx.path("zips");
    let run = Command::new(env!("CARGO_BIN_EXE_octa"))
        .args([
            "--batch-convert",
            "--to",
            "csv",
            "--out-dir",
            &out,
            &fx.path("a.csv"),
            "--password-env",
            "OCTA_TEST_PW",
        ])
        .env("OCTA_CONFIG_DIR", fx.dir.path().join("config"))
        .env("OCTA_TEST_PW", "s3cret")
        .output()
        .unwrap();
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let zip = std::path::Path::new(&out).join("a.csv.zip");
    assert!(zip.exists());
    assert!(!std::path::Path::new(&out).join("a.csv").exists());
    let back = octa::formats::decrypt::open_zip_entry(
        &zip,
        "a.csv",
        &octa::formats::decrypt::OpenSecret::Passphrase("s3cret".into()),
    )
    .unwrap();
    assert!(String::from_utf8(back).unwrap().contains("Tokyo"));
}

#[test]
fn an_empty_password_env_variable_errors_and_creates_nothing() {
    let fx = Fx::new();
    let out = fx.path("zips");
    let run = Command::new(env!("CARGO_BIN_EXE_octa"))
        .args([
            "--batch-convert",
            "--to",
            "csv",
            "--out-dir",
            &out,
            &fx.path("a.csv"),
            "--password-env",
            "OCTA_TEST_EMPTY",
        ])
        .env("OCTA_CONFIG_DIR", fx.dir.path().join("config"))
        .env("OCTA_TEST_EMPTY", "")
        .output()
        .unwrap();
    assert_ne!(run.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&run.stderr).contains("OCTA_TEST_EMPTY"));
    assert!(!std::path::Path::new(&out).exists(), "nothing created");
}

/// A DuckDB file saved as a connection answers `--db NAME --db-query`, the
/// way a server connection does.
#[test]
fn a_saved_duckdb_file_connection_answers_db_query() {
    let fx = Fx::new();
    let db = fx.dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name VARCHAR);
             INSERT INTO items VALUES (1, 'pen'), (2, 'ink');
             CREATE VIEW first AS SELECT * FROM items WHERE id = 1;",
        )
        .unwrap();
    let spec = format!("kind=duckdb,name=shop,file={}", db.display());
    fx.run(&["--add-connection", &spec]).ok("--add-connection");
    let out = fx.run(&[
        "--db",
        "shop",
        "--db-query",
        "SELECT name FROM items ORDER BY id",
    ]);
    out.ok("--db-query on a DuckDB file");
    assert_eq!(out.first_line(), "name");
    assert!(out.stdout.contains("ink"), "{}", out.stdout);

    let listed = fx.run(&["--db", "shop", "--db-tables"]);
    listed.ok("--db-tables on a DuckDB file");
    assert_eq!(
        listed.stdout.lines().collect::<Vec<_>>(),
        [
            "schema\ttable\tkind",
            "main\tfirst\tview",
            "main\titems\ttable"
        ]
    );
}

#[test]
fn a_file_connection_refuses_server_keys_and_a_missing_file() {
    let fx = Fx::new();
    let db = fx.dir.path().join("x.sqlite");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE t (a INT);")
        .unwrap();
    let with_host = format!("kind=sqlite,name=x,file={},host=db.internal", db.display());
    let out = fx.run(&["--add-connection", &with_host]);
    assert_ne!(
        out.code,
        Some(0),
        "a host on a file connection was accepted"
    );
    assert!(out.stderr.contains("host"), "{}", out.stderr);

    let missing = format!(
        "kind=sqlite,name=y,file={}",
        fx.dir.path().join("nope.sqlite").display()
    );
    let out = fx.run(&["--add-connection", &missing]);
    assert_ne!(out.code, Some(0), "a missing file was saved");
    assert!(out.stderr.contains("does not exist"), "{}", out.stderr);
}

#[test]
fn schema_of_a_times_csv_names_time_and_duration() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "t.csv",
        "clock_in,worked,note\n06:00:00,8:30,a\n22:15:00,30:15:00,b\n",
    );
    let out = fx.run(&["--schema", &fx.path("t.csv")]);
    out.ok("--schema t.csv");
    assert!(
        out.stdout.contains("clock_in\tTime64(Microsecond)"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("worked\tDuration(Microsecond)"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("note\tUtf8"), "{}", out.stdout);
}

#[test]
fn detection_off_in_settings_keeps_times_as_text_headless() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.dir.path().join("config")).unwrap();
    write(
        &fx.dir.path().join("config"),
        "settings.toml",
        "detect_times_on_open = false\n",
    );
    write(fx.dir.path(), "t.csv", "clock_in\n06:00:00\n");
    let out = fx.run(&["--schema", &fx.path("t.csv")]);
    out.ok("--schema t.csv");
    assert!(out.stdout.contains("clock_in\tUtf8"), "{}", out.stdout);
}

#[test]
fn the_duration_style_reaches_a_headless_convert() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.dir.path().join("config")).unwrap();
    write(
        &fx.dir.path().join("config"),
        "settings.toml",
        "duration_style = \"Iso\"\n",
    );
    write(fx.dir.path(), "t.csv", "worked\n30:15:00\n");
    let out = fx.run(&["-f", "csv", "--head", &fx.path("t.csv")]);
    out.ok("--head t.csv");
    assert!(out.stdout.contains("PT30H15M"), "{}", out.stdout);
}

/// `--cohort`: one row per cohort, a column per later period.
#[test]
fn cohort_prints_one_row_per_cohort() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "visits.csv",
        "who,when\na,2024-01-05\na,2024-02-10\nb,2024-01-20\n",
    );
    let out = fx.run(&[
        "--cohort",
        &fx.path("visits.csv"),
        "--cohort-who",
        "who",
        "--cohort-when",
        "when",
    ]);
    out.ok("--cohort");
    assert_eq!(out.first_line(), "cohort\tsize\tmonth_0\tmonth_1");
    assert_eq!(out.stdout.lines().count(), 2, "{}", out.stdout);
}

/// `--cohort` by day over ten years with one made-up date: hundreds of GB, so
/// it is refused with both dates before anything is made.
#[test]
fn cohort_refuses_a_table_no_memory_holds() {
    let fx = Fx::new();
    let first = chrono::NaiveDate::from_ymd_opt(2015, 1, 1).unwrap();
    let rows: String = (0..3650)
        .map(|i| format!("p{i},{}\n", first + chrono::Duration::days(i)))
        .collect();
    write(
        fx.dir.path(),
        "visits.csv",
        &format!("who,when\n{rows}p0,9999-12-31\n"),
    );
    let file = fx.path("visits.csv");
    let args = [
        "--cohort",
        &file,
        "--cohort-who",
        "who",
        "--cohort-when",
        "when",
    ];
    let out = fx.run(&[&args[..], &["--cohort-period", "day"]].concat());
    assert_eq!(out.code, Some(1));
    for part in ["2015-01-01", "9999-12-31", "2,916,"] {
        assert!(out.stderr.contains(part), "{part} in {}", out.stderr);
    }
}

/// `--funnel`: one row per step, in the order asked for.
#[test]
fn funnel_prints_one_row_per_step() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "events.csv",
        "who,event,at\na,view,2024-01-01\na,pay,2024-01-02\nb,view,2024-01-03\n",
    );
    let out = fx.run(&[
        "--funnel",
        &fx.path("events.csv"),
        "--funnel-who",
        "who",
        "--funnel-event",
        "event",
        "--funnel-when",
        "at",
        "--funnel-steps",
        "view,pay",
    ]);
    out.ok("--funnel");
    assert_eq!(
        out.first_line(),
        "step\tusers\tshare_of_first\tshare_of_previous\tdropped"
    );
    assert_eq!(out.stdout.lines().nth(2), Some("pay\t1\t50.0\t50.0\t1"));
}

/// `--rfm`: one row per customer, largest amount first, and a stray
/// modifier is refused.
#[test]
fn rfm_prints_one_row_per_customer() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "shop.csv",
        "customer,date,amount\nann,2024-03-20,15.3\nbob,2024-01-05,100\ncy,2024-03-30,\n",
    );
    let file = fx.path("shop.csv");
    let out = fx.run(&[
        "--rfm",
        &file,
        "--rfm-customer",
        "customer",
        "--rfm-date",
        "date",
        "--rfm-amount",
        "amount",
    ]);
    out.ok("--rfm");
    assert_eq!(
        out.first_line(),
        "customer\tlast_date\tdays_since\torders\tamount\trecency\tfrequency\tmonetary\tsegment"
    );
    assert!(
        out.stdout
            .lines()
            .nth(1)
            .unwrap()
            .starts_with("bob\t2024-01-05\t85\t"),
        "{}",
        out.stdout
    );
    assert!(out.stderr.contains("2024-03-30"), "{}", out.stderr);

    let out = fx.run(&["--head", &file, "--rfm-names", "seven"]);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(
        out.stderr.contains("--rfm-names works with --rfm"),
        "{}",
        out.stderr
    );
}

/// `--bands`: the band column right after its source, and bands read back.
#[test]
fn bands_add_a_column_both_ways() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "people.csv",
        "name,age,group\nAnn,5,unter 18\nBob,18,18 bis 24\nEve,70,65 und älter\n",
    );
    let file = fx.path("people.csv");
    let out = fx.run(&[
        "--bands",
        &file,
        "--bands-column",
        "age",
        "--bands-edges",
        "18,65",
    ]);
    out.ok("--bands");
    assert_eq!(out.first_line(), "name\tage\tage_band\tgroup");
    assert_eq!(
        out.stdout.lines().nth(3),
        Some("Eve\t70\t65+\t65 und älter")
    );

    let out = fx.run(&[
        "--bands",
        &file,
        "--bands-column",
        "group",
        "--bands-back",
        "lower",
    ]);
    out.ok("--bands-back");
    assert_eq!(out.first_line(), "name\tage\tgroup\tgroup_lower");
    assert_eq!(out.stdout.lines().nth(2), Some("Bob\t18\t18 bis 24\t18"));

    let out = fx.run(&[
        "--bands",
        &file,
        "--bands-column",
        "age",
        "--bands-back",
        "x",
    ]);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
}

/// `--convert-units`: units read from the cells, from one fixed unit and
/// from a unit column; an unknown unit is an error.
#[test]
fn convert_units_adds_the_converted_column() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "w.csv",
        "item,weight,temp,unit\nbox,12 kg,212,km\nbag,500g,32,mi\nrock,heavy,100,kg\n",
    );
    let file = fx.path("w.csv");
    let out = fx.run(&[
        "--convert-units",
        &file,
        "--convert-column",
        "weight",
        "--to-unit",
        "pounds",
    ]);
    out.ok("--convert-units");
    assert_eq!(out.first_line(), "item\tweight\tweight_lb\ttemp\tunit");
    assert_eq!(
        out.stdout.lines().nth(1),
        Some("box\t12 kg\t26.4554714622\t212\tkm")
    );
    assert_eq!(out.stdout.lines().nth(3), Some("rock\theavy\t\t100\tkg"));

    let out = fx.run(&[
        "--convert-units",
        &file,
        "--convert-column",
        "temp",
        "--from-unit",
        "F",
        "--to-unit",
        "C",
    ]);
    out.ok("--from-unit");
    assert_eq!(
        out.stdout.lines().nth(1),
        Some("box\t12 kg\t212\t100.0\tkm")
    );

    let out = fx.run(&[
        "--convert-units",
        &file,
        "--convert-column",
        "temp",
        "--from-unit-column",
        "unit",
        "--to-unit",
        "m",
    ]);
    out.ok("--from-unit-column");
    assert_eq!(
        out.stdout.lines().nth(2),
        Some("bag\t500g\t32\t51499.008\tmi")
    );

    let out = fx.run(&[
        "--convert-units",
        &file,
        "--convert-column",
        "temp",
        "--to-unit",
        "parsec",
    ]);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(out.stderr.contains("parsec"), "{}", out.stderr);
}

/// A mail file reads like any table: `--head` prints its Mail table.
#[test]
fn head_reads_a_mail_file() {
    let fx = Fx::new();
    let eml = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/mail/sample.eml");
    let out = fx.run(&["--head", &eml.to_string_lossy()]);
    out.ok("--head sample.eml");
    assert!(
        out.first_line()
            .starts_with("mail_id\tsent\treceived\tfrom"),
        "{}",
        out.stdout
    );
}

/// A CSV saved in Windows-1252 (German Excel) reads through the CLI.
#[test]
fn head_reads_a_windows_1252_csv() {
    let fx = Fx::new();
    std::fs::write(
        fx.dir.path().join("w.csv"),
        b"Name;Ort\nM\xfcller;K\xf6ln\n",
    )
    .unwrap();
    let out = fx.run(&["--head", &fx.path("w.csv")]);
    out.ok("--head w.csv");
    assert!(out.stdout.contains("Müller"), "{}", out.stdout);
}

/// `--sql --stream` scans the file in place, which DuckDB does in UTF-8
/// only: a Windows-1252 file is read through a UTF-8 copy, every row.
#[test]
fn sql_stream_reads_a_windows_1252_csv() {
    let fx = Fx::new();
    std::fs::write(
        fx.dir.path().join("w.csv"),
        b"Name;Ort\nM\xfcller;K\xf6ln\nGr\xfc\xdfe;Z\xfcrich\n",
    )
    .unwrap();
    let out = fx.run(&[
        "--sql",
        &fx.path("w.csv"),
        "--query",
        "SELECT string_agg(Ort, '/' ORDER BY Ort) AS o FROM data",
        "--stream",
    ]);
    out.ok("--sql --stream w.csv");
    assert!(out.stdout.contains("Köln/Zürich"), "{}", out.stdout);
}

/// `--reference` refuses while its download is switched off, naming the key.
#[test]
fn reference_refuses_while_switched_off() {
    let fx = Fx::new();
    let out = fx.run(&[
        "--reference",
        &fx.path("a.csv"),
        "--ref-mode",
        "inflation",
        "--ref-amount",
        "amount",
        "--ref-date",
        "city",
        "--ref-country",
        "DE",
    ]);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(
        out.stderr.contains("[reference.inflation]"),
        "{}",
        out.stderr
    );
}

/// `--reference --ref-mode inflation` end to end: switched on in
/// settings.toml, downloaded from a stand-in server, stored, applied.
#[test]
fn reference_inflation_downloads_and_adjusts() {
    use std::io::{BufRead, BufReader};
    let fx = Fx::new();
    write(fx.dir.path(), "p.csv", "amount,date\n100,2015-01-15\n");
    let cfg = fx.dir.path().join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("settings.toml"),
        "[reference.inflation]\nenabled = true\n",
    )
    .unwrap();
    let csv = "FREQ,Frequency,REF_AREA,Reference area,UNIT_MEASURE,Unit of measure,TIME_FORMAT,Time Format,BREAKS,COVERAGE,DECIMALS,Decimals,TITLE_TS,Series,2015-01,2026-01\n\
M,Monthly,DE,Germany,628,Index,P1M,Monthly,,,2,Two,t,M:DE,100.0,132.0\n";
    let mut zip = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut zip);
        w.start_file("c.csv", zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(csv.as_bytes()).unwrap();
        w.finish().unwrap();
    }
    let body = zip.into_inner();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut head = String::new();
        loop {
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            if l == "\r\n" || l.is_empty() {
                break;
            }
            head.push_str(&l);
        }
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .unwrap();
        s.write_all(&body).unwrap();
        head
    });
    let run = Command::new(env!("CARGO_BIN_EXE_octa"))
        .args([
            "--reference",
            &fx.path("p.csv"),
            "--ref-mode",
            "inflation",
            "--ref-amount",
            "amount",
            "--ref-date",
            "date",
            "--ref-country",
            "DE",
            "--ref-target",
            "2026-01",
        ])
        .env("OCTA_CONFIG_DIR", &cfg)
        .env("OCTA_REFERENCE_BASE_URL", &base)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        stdout.lines().next(),
        Some("amount\tamount_in_2026-01\tamount_index_month\tdate")
    );
    assert_eq!(
        stdout.lines().nth(1),
        Some("100\t132\t2015-01 to 2026-01\t2015-01-15")
    );
    assert!(
        server
            .join()
            .unwrap()
            .starts_with("GET /static/bulk/WS_LONG_CPI_csv_col.zip")
    );
    assert!(cfg.join("cache/reference/inflation.parquet").exists());
}

/// Libraries: add a folder and a DuckDB file connection as libraries, list
/// them, test them, query them together with no FILE at all, and remove one.
#[test]
fn libraries_are_added_listed_tested_queried_and_removed() {
    let fx = Fx::new();
    let raw = fx.dir.path().join("raw");
    std::fs::create_dir_all(&raw).unwrap();
    std::fs::write(raw.join("orders.csv"), "id,amount\n1,10\n2,20\n").unwrap();
    let db = fx.dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen'), (2, 'ink');")
        .unwrap();
    fx.run(&[
        "--add-connection",
        &format!("kind=duckdb,name=shop,file={}", db.display()),
    ])
    .ok("--add-connection");
    fx.run(&["--add-library", &format!("name=raw,path={}", raw.display())])
        .ok("--add-library folder");
    fx.run(&["--add-library", "name=shop,connection=shop"])
        .ok("--add-library connection");

    let bad = fx.run(&[
        "--add-library",
        &format!("name=select,path={}", raw.display()),
    ]);
    assert_ne!(bad.code, Some(0), "a reserved name was saved");
    let dup = fx.run(&[
        "--add-library",
        &format!("name=RAW2,path={},bogus=1", raw.display()),
    ]);
    assert_ne!(dup.code, Some(0), "an unknown key was accepted");

    let listed = fx.run(&["--list-libraries"]);
    listed.ok("--list-libraries");
    assert_eq!(
        listed.first_line(),
        "name\tkind\tsource\twrite_as\tfetch_all\tsubfolders\tproblem"
    );
    assert!(listed.stdout.contains("raw.<table>"), "{}", listed.stdout);

    let tested = fx.run(&["--test-library", "raw"]);
    tested.ok("--test-library");
    assert_eq!(
        tested.first_line(),
        "Reached raw, 1 table.",
        "{}",
        tested.stdout
    );
    let shop = fx.run(&["--test-library", "shop"]);
    shop.ok("--test-library on a DuckDB file connection");
    // A database is only logged in to, nothing is listed or counted.
    assert_eq!(shop.first_line(), "Connection OK", "{}", shop.stdout);
    let gone_dir = fx.dir.path().join("gone");
    fx.run(&[
        "--add-library",
        &format!("name=gone,path={}", gone_dir.display()),
    ])
    .ok("--add-library on a folder not there yet");
    let missing = fx.run(&["--test-library", "gone"]);
    assert_eq!(missing.code, Some(1), "a missing folder tested fine");

    let out = fx.run(&[
        "--sql",
        "-q",
        "SELECT i.name, o.amount FROM raw.orders o JOIN shop.main.items i USING (id) ORDER BY 1",
    ]);
    out.ok("--sql over two libraries and no file");
    assert_eq!(out.first_line(), "name\tamount");
    assert!(out.stdout.contains("ink\t20"), "{}", out.stdout);

    fx.run(&["--remove-library", "raw"]).ok("--remove-library");
    let gone = fx.run(&["--test-library", "raw"]);
    assert_ne!(gone.code, Some(0), "a removed library still answered");

    // Subfolders: every file at any depth, its folder as the schema.
    let deep = fx.dir.path().join("deep");
    std::fs::create_dir_all(deep.join("crm")).unwrap();
    std::fs::write(deep.join("crm/contacts.csv"), "id\n1\n2\n").unwrap();
    fx.run(&[
        "--add-library",
        &format!("name=deep,path={},subfolders=files", deep.display()),
    ])
    .ok("--add-library subfolders=files");
    let listed = fx.run(&["--list-libraries"]);
    assert!(listed.stdout.contains("\tfiles\t"), "{}", listed.stdout);
    let out = fx.run(&["--sql", "-q", "SELECT count(*) AS n FROM deep.crm.contacts"]);
    out.ok("--sql over a subfolder");
    assert!(out.stdout.lines().nth(1) == Some("2"), "{}", out.stdout);
    let bad = fx.run(&[
        "--add-library",
        &format!("name=deep2,path={},subfolders=deeper", deep.display()),
    ]);
    assert_ne!(bad.code, Some(0), "an unknown subfolders word was accepted");
}

#[test]
fn sepa_writes_a_transfer_file_or_lists_every_problem() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "pay.csv",
        "payee,iban,amount,memo\nMüller & Co,NL91ABNA0417164300,12.5,R 17\n,,,\nAnn,AT611904300234573201,7,\n",
    );
    let file = fx.path("pay.csv");
    let xml = fx.path("pay.xml");
    let args = |iban: &'static str, version: &'static str| {
        vec![
            "--sepa".to_string(),
            file.clone(),
            "--sepa-out".into(),
            xml.clone(),
            "--sepa-name".into(),
            "payee".into(),
            "--sepa-iban".into(),
            "iban".into(),
            "--sepa-amount".into(),
            "amount".into(),
            "--sepa-reference".into(),
            "memo".into(),
            "--debtor-name".into(),
            "Octa e.V.".into(),
            "--debtor-iban".into(),
            iban.into(),
            "--sepa-version".into(),
            version.into(),
        ]
    };
    let run = |a: Vec<String>| fx.run(&a.iter().map(String::as_str).collect::<Vec<_>>());

    let out = run(args("DE89 3704 0044 0532 0130 00", "03"));
    out.ok("--sepa");
    assert_eq!(
        out.first_line(),
        "Transfer file written. Payments 2, total 19.50 EUR."
    );
    let written = std::fs::read_to_string(&xml).unwrap();
    assert!(written.contains("pain.001.001.03"), "{written}");
    assert!(written.contains("<Nm>Mueller + Co</Nm>"), "{written}");
    assert!(written.contains("<Ustrd>R 17</Ustrd>"), "{written}");

    std::fs::remove_file(&xml).unwrap();
    let out = run(args("DE00", "09"));
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(
        out.stderr.contains("The paying IBAN DE00"),
        "{}",
        out.stderr
    );
    assert!(!std::path::Path::new(&xml).exists(), "nothing is written");

    let mut missing = args("DE89370400440532013000", "09");
    missing.truncate(4);
    let out = run(missing);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(out.stderr.contains("--sepa needs"), "{}", out.stderr);
}

/// A folder of data files reads as one table, in file name order; a file of
/// another format is named on stderr, and a folder with no table says so.
#[test]
fn a_folder_of_parts_reads_as_one_table() {
    let fx = Fx::new();
    let parts = fx.dir.path().join("parts");
    std::fs::create_dir(&parts).unwrap();
    write(&parts, "part-01.csv", "id,city\n3,Rome\n");
    write(&parts, "part-00.csv", "id,city\n1,Oslo\n2,Bern\n");
    write(&parts, "stray.jsonl", "{\"x\": 1}\n");
    let run = fx.run(&["--head", &fx.path("parts"), "-f", "csv"]);
    run.ok("--head on a folder");
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines, ["id,city", "1,Oslo", "2,Bern", "3,Rome"]);
    assert!(run.stderr.contains("stray.jsonl"), "{}", run.stderr);

    std::fs::create_dir(fx.dir.path().join("empty")).unwrap();
    let run = fx.run(&["--schema", &fx.path("empty")]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains("no table in it"), "{}", run.stderr);
}

/// The overview prints what it will touch and runs nothing without a
/// terminal to ask on, unless --yes; then it prints the tables table, or
/// with --overview-columns the columns table.
#[test]
fn db_overview_asks_first_and_then_lists_tables_and_columns() {
    let fx = Fx::new();
    let db = fx.dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER NOT NULL, name VARCHAR);")
        .unwrap();
    let spec = format!("kind=duckdb,name=shop,file={}", db.display());
    fx.run(&["--add-connection", &spec]).ok("--add-connection");

    let refused = fx.run(&["--db-overview", "--in-db", "shop"]);
    assert_ne!(refused.code, Some(0), "it ran without asking");
    assert!(refused.stderr.contains("--yes"), "{}", refused.stderr);
    assert!(
        refused.stderr.contains("shop"),
        "no summary: {}",
        refused.stderr
    );
    assert!(refused.stdout.is_empty(), "{}", refused.stdout);

    let tables = fx.run(&["--db-overview", "--in-db", "shop", "--yes"]);
    tables.ok("--db-overview --yes");
    assert!(
        tables
            .first_line()
            .starts_with("connection\tcatalog\tschema\ttable\tkind"),
        "{}",
        tables.stdout
    );
    assert!(tables.stdout.contains("items"), "{}", tables.stdout);

    let columns = fx.run(&[
        "--db-overview",
        "--in-db",
        "shop/main",
        "--yes",
        "--overview-columns",
    ]);
    columns.ok("--db-overview --overview-columns");
    assert!(
        columns.first_line().contains("nullable"),
        "{}",
        columns.stdout
    );
    assert!(columns.stdout.contains("\tid\t1\t"), "{}", columns.stdout);
}

/// The search and the map ask first, then read a database and a folder.
#[test]
fn search_and_pii_map_read_a_database_and_a_folder() {
    let fx = Fx::new();
    let db = fx.dir.path().join("crm.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE customers (email VARCHAR); INSERT INTO customers VALUES ('ada@b.de'), ('c@d.fr');")
        .unwrap();
    let files = fx.dir.path().join("files");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(files.join("people.csv"), "email,city\nada@b.de,Paris\n").unwrap();
    let spec = format!("kind=duckdb,name=crm,file={}", db.display());
    fx.run(&["--add-connection", &spec]).ok("--add-connection");
    let folder = files.to_string_lossy().to_string();

    let refused = fx.run(&["--search", "ada", "--in-folder", &folder]);
    assert_ne!(refused.code, Some(0), "it ran without asking");
    assert!(refused.stderr.contains("--yes"), "{}", refused.stderr);
    assert!(refused.stdout.is_empty(), "{}", refused.stdout);

    let found = fx.run(&[
        "--search",
        "ada",
        "--in-db",
        "crm",
        "--in-folder",
        &folder,
        "--yes",
    ]);
    found.ok("--search");
    assert_eq!(found.first_line(), "source\trow\tcolumn\tvalue");
    assert_eq!(found.stdout.lines().count(), 3, "{}", found.stdout);

    let regex = fx.run(&[
        "--search",
        "^ada",
        "--search-mode",
        "regex",
        "--in-db",
        "crm",
        "--yes",
    ]);
    assert_ne!(regex.code, Some(0));
    assert!(
        regex.stderr.contains("regular expression"),
        "{}",
        regex.stderr
    );

    let map = fx.run(&[
        "--pii-map",
        "--in-db",
        "crm",
        "--in-folder",
        &folder,
        "--yes",
        "--pii-sample",
        "1",
    ]);
    map.ok("--pii-map");
    assert!(
        map.first_line()
            .starts_with("source\tlocation\ttable\tcolumn\tkind"),
        "{}",
        map.stdout
    );
    assert_eq!(map.stdout.lines().count(), 3, "{}", map.stdout);
    assert!(map.stderr.contains("column name only"), "{}", map.stderr);
}

/// Port 9 (discard) refuses at once; the run must say which address failed
/// and leave no part of a model behind.
#[test]
fn download_ocr_models_names_the_address_it_could_not_reach() {
    let fx = Fx::new();
    let out = fx.run_with(
        &["--download-ocr-models"],
        &[("OCTA_OCR_BASE_URL", "http://127.0.0.1:9")],
    );
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(out.stderr.contains("127.0.0.1:9"), "{}", out.stderr);
    let left = std::fs::read_dir(fx.dir.path().join("config/cache/ocr"))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(left, 0);
}

#[test]
fn a_picture_without_the_models_says_how_to_get_them() {
    let fx = Fx::new();
    let blank = image::GrayImage::from_pixel(32, 16, image::Luma([255]));
    std::fs::write(fx.path("p.png"), octa::formats::ocr::testing::png(&blank)).unwrap();
    let out = fx.run(&["--head", &fx.path("p.png")]);
    assert_eq!(out.code, Some(1), "{}", out.stdout);
    assert!(
        out.stderr.contains("--download-ocr-models"),
        "{}",
        out.stderr
    );
}

/// The `--sql` workspace flags as a script uses them: a second table joined in,
/// a database file attached, and a result appended to a saved table.
#[test]
fn sql_joins_a_second_table_attaches_a_file_and_appends() {
    let fx = Fx::new();
    let a = fx.path("a.csv");
    let db = fx.path("out.sqlite");
    let sql = |extra: &[&str]| {
        let mut args = vec!["--sql", a.as_str()];
        args.extend_from_slice(extra);
        fx.run(&args)
    };

    let join = sql(&[
        "--sql-table",
        &format!("b={}", fx.path("b.csv")),
        "-q",
        "SELECT data.id, b.amount FROM data JOIN b USING (id) ORDER BY data.id",
    ]);
    join.ok("--sql --sql-table");
    assert_eq!(join.stdout, "id\tamount\n1\t10\n2\t99\n");

    for mode in ["create", "append"] {
        sql(&[
            "-q",
            "SELECT id, city FROM data",
            "--sql-write-to",
            &db,
            "--sql-write-table",
            "cities",
            "--sql-write-mode",
            mode,
        ])
        .ok(mode);
    }
    let count = sql(&[
        "--sql-attach",
        &format!("saved={db}"),
        "-q",
        "SELECT count(*) AS n FROM saved.cities",
    ]);
    count.ok("--sql --sql-attach");
    assert_eq!(
        count.stdout, "n\n6\n",
        "create then append writes the rows twice"
    );
}

/// A file validates against the JSON Schema exported from it, whatever its
/// types: a decimal column was refused as `Float64` vs `Decimal128`.
#[test]
fn every_file_validates_against_its_own_exported_json_schema() {
    let fx = Fx::new();
    write(
        fx.dir.path(),
        "typed.csv",
        "price,day,at\n120.50,2026-01-03,2026-01-03 10:00:00\n80.25,2026-01-05,2026-01-05 11:30:00\n",
    );
    let file = fx.path("typed.csv");
    let schema = fx.run(&["--export-schema", &file, "-t", "json-schema"]);
    schema.ok("--export-schema");
    let schema_path = fx.path("typed.schema.json");
    std::fs::write(&schema_path, &schema.stdout).unwrap();

    let check = fx.run(&["--validate-schema", &file, "--expect-schema", &schema_path]);
    check.ok("--validate-schema on its own schema");
    assert_eq!(
        check.stdout.lines().count(),
        1,
        "only the header:\n{}",
        check.stdout
    );
}

/// `--table-a` / `--table-b` pick the tables of multi-table files.
#[test]
fn compare_schemas_reads_the_named_tables() {
    let fx = Fx::new();
    let db = fx.path("two.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE old (id INTEGER, name TEXT);
         CREATE TABLE new (id INTEGER, name TEXT, email TEXT);",
    )
    .unwrap();
    drop(conn);

    let run = fx.run(&[
        "--compare-schemas",
        &db,
        &db,
        "--table-a",
        "old",
        "--table-b",
        "new",
    ]);
    run.ok("--compare-schemas --table-a --table-b");
    assert!(
        run.stdout
            .lines()
            .any(|l| l.starts_with("only_in_b\temail")),
        "{}",
        run.stdout
    );
}

/// A mistyped name says it is missing, by name, and creates nothing: a DuckDB
/// read used to make an empty database there.
#[test]
fn a_missing_file_is_named_and_not_created() {
    let fx = Fx::new();
    for name in ["typo.csv", "typo.parquet", "typo.duckdb"] {
        let run = fx.run(&["--schema", &fx.path(name)]);
        assert_eq!(run.code, Some(1), "{name}: {}", run.stderr);
        assert!(
            run.stderr.contains("does not exist") && run.stderr.contains(name),
            "{name}: {}",
            run.stderr
        );
        assert!(!fx.dir.path().join(name).exists(), "{name} was created");
    }
}

/// `octa .. | head` closes the pipe early. That ends the run quietly: no
/// `error: Broken pipe`, and no panic (exit 101) when stderr is the same
/// closed pipe, as with `2>&1 | head`.
#[cfg(unix)]
#[test]
fn a_reader_that_stops_early_ends_the_run_quietly() {
    use std::process::Stdio;
    let fx = Fx::new();
    let mut body = String::from("n\n");
    for i in 0..200_000 {
        body.push_str(&format!("{i}\n"));
    }
    write(fx.dir.path(), "many.csv", &body);

    for both in [false, true] {
        let (reader, writer) = std::io::pipe().unwrap();
        let err = if both {
            Stdio::from(writer.try_clone().unwrap())
        } else {
            Stdio::piped()
        };
        let child = Command::new(env!("CARGO_BIN_EXE_octa"))
            .args(["--head", &fx.path("many.csv"), "-n", "200000"])
            .env("OCTA_CONFIG_DIR", fx.dir.path().join("config"))
            .stdout(writer)
            .stderr(err)
            .spawn()
            .unwrap();
        drop(reader);
        let out = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_ne!(
            out.status.code(),
            Some(101),
            "panicked (both={both}): {stderr}"
        );
        assert!(!stderr.contains("Broken pipe"), "both={both}: {stderr}");
    }
}

/// Update matching rows through the real binary: the counts on stderr, an
/// unchanged row left alone, the key from the table or from `--db-key`, and a
/// refusal that writes nothing. Same through `--db-copy`.
#[test]
fn db_write_mode_update_changes_adds_and_counts() {
    let fx = Fx::new();
    let db = fx.dir.path().join("shop.sqlite");
    let sql = |s: &str| {
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(s)
            .unwrap()
    };
    sql(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, note TEXT);
         INSERT INTO items VALUES (1, 'pen', 'a'), (2, 'ink', 'b');
         CREATE TABLE loose (id INTEGER, name TEXT);
         INSERT INTO loose VALUES (2, 'old');",
    );
    let spec = format!(
        "kind=sqlite,name=shop,file={},allow_writes=true",
        db.display()
    );
    fx.run(&["--add-connection", &spec]).ok("--add-connection");
    let file = |name: &str, text: &str| {
        std::fs::write(fx.dir.path().join(name), text).unwrap();
        fx.path(name)
    };
    let items = file("items.csv", "id,name\n1,pen\n2,quill\n3,cap\n");
    let write = |table: &str, file: &str, more: &[&str]| {
        let mut args = vec!["--db", "shop", "--db-write-table", table];
        args.extend(["--db-write-mode", "update"]);
        args.extend(more);
        args.push(file);
        fx.run(&args)
    };
    let names = || {
        let sql = "SELECT group_concat(name || coalesce(note, '-'), ' ') FROM items";
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(sql, [], |r| r.get::<_, String>(0))
            .unwrap()
    };

    let out = write("main.items", &items, &[]);
    out.ok("--db-write-mode update");
    let counts = "updated 1, added 1, unchanged 1 in main.items";
    assert!(out.stderr.contains(counts), "{}", out.stderr);
    assert_eq!(names(), "pena quillb cap-");

    let twice = file("twice.csv", "id,name\n4,tape\n1,x\n1,y\n");
    let refused = write("main.items", &twice, &["--db-key", "id"]);
    assert_ne!(refused.code, Some(0));
    assert_eq!(names(), "pena quillb cap-", "a refusal writes nothing");

    // No primary key: `--db-key` is needed, and then works.
    let refused = write("main.loose", &items, &[]);
    assert_ne!(refused.code, Some(0), "{}", refused.stderr);
    let out = write("main.loose", &items, &["--db-key", "id"]);
    out.ok("--db-key");
    let counts = "updated 1, added 2, unchanged 0";
    assert!(out.stderr.contains(counts), "{}", out.stderr);

    sql("UPDATE loose SET name = 'nib' WHERE id = 3");
    let target = fx.dir.path().join("copy.duckdb");
    duckdb::Connection::open(&target)
        .unwrap()
        .execute_batch("CREATE TABLE items (id BIGINT PRIMARY KEY, name VARCHAR); INSERT INTO items VALUES (3, 'cap');")
        .unwrap();
    let spec = format!(
        "kind=duckdb,name=tgt,file={},allow_writes=true",
        target.display()
    );
    fx.run(&["--add-connection", &spec]).ok("--add-connection");
    let out = fx.run(&[
        "--db",
        "shop",
        "--db-copy",
        "main.loose",
        "--db-copy-to",
        "tgt",
        "--db-copy-target",
        "main.items",
        "--db-write-mode",
        "update",
    ]);
    out.ok("--db-copy with update");
    let counts = "updated 1, added 2, unchanged 0 in main.items, from main.loose";
    assert!(out.stderr.contains(counts), "{}", out.stderr);
}

/// Files an Octa before 0.23.0 left loose in the config folder are moved by
/// the first start, and an unreadable `settings.toml` is kept in `backups/`.
#[test]
fn a_start_sorts_the_config_folder() {
    let fx = Fx::new();
    let config = fx.dir.path().join("config");
    std::fs::create_dir_all(config.join("chat_sessions")).unwrap();
    std::fs::write(config.join("chat_sessions/a.json"), "{}").unwrap();
    std::fs::write(config.join("recent.toml"), "files = []").unwrap();
    std::fs::write(config.join("settings.toml.bak-1781252358"), "x").unwrap();
    std::fs::write(config.join("settings.toml"), "theme = ").unwrap();
    let out = fx.run(&["--head", &fx.path("a.csv")]);
    out.ok("--head");
    assert!(out.stderr.contains("backups"), "{}", out.stderr);
    for moved in [
        "assistant/chat_sessions/a.json",
        "state/recent.toml",
        "backups/settings.toml.bak-1781252358",
    ] {
        assert!(config.join(moved).exists(), "{moved}");
    }
    assert!(!config.join("recent.toml").exists());
    let copies = std::fs::read_dir(config.join("backups")).unwrap().count();
    assert_eq!(copies, 2, "the old copy and the one of this start");
}

/// A CSV whose times carry an offset. One shared by the whole column is kept
/// as the column's zone; where they differ the column stays the text it was.
/// CSV to CSV changes nothing.
#[test]
fn converting_a_csv_keeps_the_offsets_of_its_times() {
    use octa::data::{CellValue, timestamp_timezone};

    let fx = Fx::new();
    let source = "id,same,mixed\n\
                  1,2020-07-01T09:35:48+02:00,2020-07-01T09:35:48+02:00\n\
                  2,,2020-07-01T02:35:48-05:00\n\
                  3,2020-12-31T23:59:59.250+02:00,2020-07-01T07:35:48\n";
    let csv = fx.path("offsets.csv");
    std::fs::write(&csv, source).unwrap();
    let registry = octa::formats::FormatRegistry::new();
    let convert = |name: &str, args: &[&str]| {
        let path = fx.path(name);
        let out = fx.run(&[&["--convert", &csv, &path], args].concat());
        out.ok(name);
        (path, out.stderr)
    };
    let read = |path: &str| {
        let path = std::path::Path::new(path);
        registry
            .reader_for_path(path)
            .unwrap()
            .read_file(path)
            .unwrap()
    };
    let mixed = [
        "2020-07-01T09:35:48+02:00",
        "2020-07-01T02:35:48-05:00",
        "2020-07-01T07:35:48",
    ];

    let (path, said) = convert("same.csv", &[]);
    assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    assert!(!said.contains("time zone"), "{said}");

    for name in ["o.parquet", "o.arrow"] {
        let (path, said) = convert(name, &[]);
        let back = read(&path);
        assert_eq!(
            timestamp_timezone(&back.columns[1].data_type),
            Some("+02:00"),
            "{name}: {}",
            back.columns[1].data_type
        );
        assert_eq!(
            back.get(0, 1).unwrap().to_string(),
            "2020-07-01 09:35:48.000"
        );
        assert_eq!(back.get(1, 1), Some(&CellValue::Null));
        for (r, want) in mixed.iter().enumerate() {
            assert_eq!(back.get(r, 2), Some(&CellValue::String((*want).into())));
        }
        assert!(!said.contains("does not hold"), "{said}");
    }

    // Excel takes real dates and has no zone, so the zone is named as lost.
    let (path, said) = convert("o.xlsx", &[]);
    let back = read(&path);
    assert_eq!(
        back.get(0, 1),
        Some(&CellValue::DateTime("2020-07-01 09:35:48".into()))
    );
    for (r, want) in mixed.iter().enumerate() {
        assert_eq!(back.get(r, 2), Some(&CellValue::String((*want).into())));
    }
    assert!(said.contains("time zone of same;"), "{said}");
    let (path, said) = convert("t.xlsx", &["--time-zones", "text"]);
    assert_eq!(
        read(&path).get(0, 1).unwrap().to_string(),
        "2020-07-01 09:35:48+02:00"
    );
    assert!(!said.contains("does not hold"), "{said}");
}

/// A time zone the format cannot hold is named on stderr, and `--time-zones`
/// keeps it as text or in a column of its own.
#[test]
fn conversions_say_which_time_zones_they_lose() {
    use octa::formats::FormatReader;

    let fx = Fx::new();
    let table = octa::data::DataTable {
        columns: vec![octa::data::ColumnInfo {
            name: "pickup".into(),
            data_type: octa::data::date_infer::datetime_type(Some("UTC")),
        }],
        rows: vec![vec![octa::data::CellValue::DateTime(
            "2020-07-01 07:35:48".into(),
        )]],
        ..octa::data::DataTable::empty()
    };
    let zoned = fx.path("z.parquet");
    octa::formats::parquet_reader::ParquetReader
        .write_file(std::path::Path::new(&zoned), &table)
        .unwrap();
    let csv = fx.path("z.csv");
    // Parquet is read with its milliseconds.
    let read = || std::fs::read_to_string(&csv).unwrap().replace(".000", "");

    let out = fx.run(&["--convert", &zoned, &csv]);
    out.ok("--convert a zoned column");
    assert_eq!(read(), "pickup\n2020-07-01 07:35:48\n");
    assert!(
        out.stderr.contains("time zone of pickup") && out.stderr.contains("--time-zones"),
        "{}",
        out.stderr
    );

    for (way, want) in [
        ("lose", "pickup\n2020-07-01 07:35:48\n"),
        ("text", "pickup\n2020-07-01 07:35:48 UTC\n"),
        ("column", "pickup,pickup_zone\n2020-07-01 07:35:48,UTC\n"),
    ] {
        let out = fx.run(&["--convert", &zoned, &csv, "--time-zones", way]);
        out.ok(way);
        assert_eq!(read(), want, "{way}");
        assert!(!out.stderr.contains("does not hold"), "{}", out.stderr);
    }

    let dir = fx.path("out");
    let out = fx.run(&[
        "--batch-convert",
        &zoned,
        "--to",
        "csv",
        "--out-dir",
        &dir,
        "--time-zones",
        "text",
    ]);
    out.ok("--batch-convert --time-zones");
    assert!(
        std::fs::read_to_string(fx.path("out/z.csv"))
            .unwrap()
            .contains("07:35:48.000 UTC")
    );

    // Parquet keeps zones, so there is nothing to say.
    let out = fx.run(&["--convert", &zoned, &fx.path("y.parquet")]);
    out.ok("--convert to parquet");
    assert!(!out.stderr.contains("time zone"), "{}", out.stderr);

    let wrong = fx.run(&["--convert", &zoned, &csv, "--time-zones", "drop"]);
    assert!(
        wrong.stderr.contains("lose, text or column"),
        "{}",
        wrong.stderr
    );
    let stray = fx.run(&["--head", &zoned, "--time-zones", "text"]);
    assert_eq!(stray.code, Some(1), "{}", stray.stderr);
}

/// SQLite lets text stand in a whole-number column, Parquet does not: the
/// value is empty in the file, and every way to write it says so.
#[test]
fn a_value_parquet_has_no_place_for_is_named_on_stderr() {
    let fx = Fx::new();
    let db = fx.path("shop.sqlite");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t (id INTEGER, price INTEGER);
             INSERT INTO t VALUES (1, 5), (2, 'n/a');",
        )
        .unwrap();
    let parquet = fx.path("shop.parquet");
    let out = fx.run(&["--convert", &db, &parquet]);
    out.ok("--convert");
    let want = "shop.parquet: 1 value(s) in column price do not fit its type Int64";
    assert!(out.stderr.contains(want), "{}", out.stderr);

    let dir = fx.path("out");
    let out = fx.run(&["--batch-convert", "--to", "parquet", "--out-dir", &dir, &db]);
    out.ok("--batch-convert");
    assert_eq!(out.stderr.matches(want).count(), 1, "{}", out.stderr);

    let out = fx.run(&["--convert", &db, &fx.path("shop.csv")]);
    out.ok("--convert");
    assert!(!out.stderr.contains("warning"), "{}", out.stderr);
}

/// Settings > SQL decides whether SQL and joins compare two time zones by the moment
/// or by the clock. By default SQL compares clocks and joins compare moments.
#[test]
fn the_settings_say_how_two_time_zones_compare() {
    use octa::data::{CellValue, ColumnInfo, DataTable};
    let fx = Fx::new();
    let file = |name: &str, zone: &str, clocks: &[&str]| {
        let column = |name: &str, data_type: String| ColumnInfo {
            name: name.into(),
            data_type,
        };
        let table = DataTable {
            columns: vec![
                column("at", format!("Timestamp(Microsecond, Some(\"{zone}\"))")),
                column("n", "Int64".into()),
            ],
            rows: (1..)
                .zip(clocks)
                .map(|(n, c)| vec![CellValue::DateTime((*c).into()), CellValue::Int(n)])
                .collect(),
            ..DataTable::empty()
        };
        let path = fx.path(name);
        octa::formats::FormatRegistry::new()
            .reader_for_path(std::path::Path::new(&path))
            .unwrap()
            .write_file(std::path::Path::new(&path), &table)
            .unwrap();
        path
    };
    let utc = file(
        "utc.parquet",
        "UTC",
        &["2024-07-01 07:00:00", "2024-07-01 09:00:00"],
    );
    let berlin = file("berlin.parquet", "Europe/Berlin", &["2024-07-01 09:00:00"]);
    let other = format!("o={berlin}");
    let matched = || {
        let sql = fx.run(&[
            "--sql",
            &utc,
            "--sql-table",
            &other,
            "-q",
            "SELECT d.n FROM data d JOIN o ON d.at = o.at",
        ]);
        sql.ok("--sql over two zones");
        let join = fx.run(&[
            "--join",
            &utc,
            "--join-file",
            &berlin,
            "--join-on",
            "at",
            "--join-type",
            "inner",
        ]);
        join.ok("--join over two zones");
        let row = join.stdout.lines().nth(1).unwrap_or_default().to_string();
        (
            sql.stdout.lines().nth(1).unwrap_or_default().to_string(),
            row,
        )
    };
    let (sql, join) = matched();
    assert_eq!(sql, "2", "SQL compares the clocks");
    assert_eq!(
        join, "2024-07-01 07:00:00\t1\t1",
        "joins compare the moments"
    );

    let config = fx.dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    write(
        &config,
        "settings.toml",
        "sql_by_moment = true\njoin_by_moment = false\n",
    );
    let (sql, join) = matched();
    assert_eq!(sql, "1", "SQL compares the moments");
    assert_eq!(
        join, "2024-07-01 09:00:00\t2\t1",
        "joins compare the clocks"
    );
}

/// `--table` reached only six actions; `--head` and the rest of the file
/// viewers printed the first table whatever it named.
#[test]
fn the_file_viewers_read_the_table_named_by_table() {
    let fx = Fx::new();
    let h5 = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/h5_nested.h5");
    for flag in ["--head", "--tail", "--sample"] {
        let out = fx.run(&[flag, h5, "--table", "/sensors/temperature"]);
        out.ok(flag);
        assert_eq!(out.first_line(), "col_0\tcol_1", "{flag}");
    }
    let out = fx.run(&["--schema", h5, "--table", "/site/north/readings"]);
    out.ok("--schema");
    assert!(out.stdout.contains("tag\tUtf8"), "{}", out.stdout);
    let out = fx.run(&["--head", h5, "--table", "/nope"]);
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert!(out.stderr.contains("/nope"), "{}", out.stderr);
    let out = fx.run(&[
        "--convert",
        &fx.path("a.csv"),
        &fx.path("x.parquet"),
        "--table",
        "t",
    ]);
    assert_ne!(out.code, Some(0));
    assert!(out.stderr.contains("--table works with"), "{}", out.stderr);
}
