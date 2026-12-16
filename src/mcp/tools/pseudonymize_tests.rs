use serde_json::json;

use super::super::restore_values;
use super::*;

fn params<P: serde::de::DeserializeOwned>(value: Value) -> P {
    serde_json::from_value(value).unwrap()
}

fn mcp() -> ToolContext {
    ToolContext::for_mcp(Some(1000), 65536, false, false, vec![], false, 0)
}

/// The assistant under a profile that may write: sandboxed, with an export
/// folder and the user's settings, which is where a passphrase lives when
/// there is no keyring.
fn assistant(dir: &Path, open: &Path, remembered: Option<&Path>) -> ToolContext {
    let mut settings = octa::ui::settings::AppSettings::default();
    if let Some(key) = remembered {
        settings
            .chat_api_keys
            .insert(octa::formats::decrypt::keyring_id(key), "remembered".into());
    }
    ToolContext {
        restrict_filesystem: true,
        allow_existing_writes: true,
        allowed_read_paths: vec![std::fs::canonicalize(open).unwrap()],
        export_dir: Some(dir.to_path_buf()),
        cloud_settings: Some(settings),
        ..mcp()
    }
}

fn people(dir: &Path) -> PathBuf {
    let path = dir.join("people.csv");
    std::fs::write(&path, "who,amount\nAnn,1\nBob,2\nAnn,3\n").unwrap();
    path
}

#[test]
fn the_assistant_uses_a_remembered_password_and_never_returns_it() {
    let dir = tempfile::tempdir().unwrap();
    let src = people(dir.path());
    let key = dir.path().join("people-key.csv.zip");
    let ctx = assistant(dir.path(), &src, Some(&key));
    let out = run(
        &ctx,
        &params(
            json!({"path": src, "columns": ["who"], "key_file": "people-key.csv.zip",
                       "output_path": "coded.csv"}),
        ),
    )
    .unwrap();
    assert_eq!(out["cells_coded"], 3);
    assert_eq!(out["new_codes"], 2);
    assert!(!out.to_string().contains("remembered"), "{out}");
    let coded = dir.path().join("coded.csv");
    let text = std::fs::read_to_string(&coded).unwrap();
    assert!(text.contains("TDZAFJ-") && !text.contains("Ann"), "{text}");

    let ctx = assistant(dir.path(), &coded, Some(&key));
    let out = restore_values::run(
        &ctx,
        &params(json!({"path": coded, "columns": ["who"], "key_file": key,
                       "output_path": "back.csv"})),
    )
    .unwrap();
    assert_eq!(out["cells_restored"], 3);
    assert_eq!(out["unknown_cells"], 0);
    assert!(!out.to_string().contains("Ann"), "{out}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("back.csv")).unwrap(),
        std::fs::read_to_string(&src).unwrap()
    );
}

#[test]
fn without_a_password_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let src = people(dir.path());
    let args = json!({"path": src, "columns": ["who"],
                      "key_file": dir.path().join("k.zip"),
                      "output_path": dir.path().join("out.csv")});
    // An MCP client never reads the keyring, so it is told to name a variable.
    for ctx in [mcp(), assistant(dir.path(), &src, None)] {
        let e = run(&ctx, &params(args.clone())).unwrap_err();
        assert!(format!("{e:#}").contains("password_env"), "{e:#}");
    }
    let mut named = args.clone();
    named["password_env"] = json!("OCTA_NOT_SET_ANYWHERE");
    let e = run(&mcp(), &params(named)).unwrap_err();
    assert!(format!("{e:#}").contains("OCTA_NOT_SET_ANYWHERE"), "{e:#}");
    assert!(!dir.path().join("k.zip").exists());
    assert!(!dir.path().join("out.csv").exists());
}

/// The sandbox holds for the source as it does for every other tool.
#[test]
fn the_assistant_reads_only_open_files() {
    let dir = tempfile::tempdir().unwrap();
    let src = people(dir.path());
    let other = dir.path().join("other.csv");
    std::fs::write(&other, "who\nCy\n").unwrap();
    let key = dir.path().join("k.zip");
    let ctx = assistant(dir.path(), &src, Some(&key));
    let e = run(
        &ctx,
        &params(
            json!({"path": other, "columns": ["who"], "key_file": key, "output_path": "o.csv"}),
        ),
    )
    .unwrap_err();
    assert!(format!("{e:#}").contains("open in Octa"), "{e:#}");
    assert!(!key.exists());
}
