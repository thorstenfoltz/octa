use super::*;
use std::fs;

fn put(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Every path under `root` with its content, sorted.
fn tree(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy();
                let name = name.replace('\\', "/");
                out.push((name, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

fn holds(root: &Path, file: &str, text: &str) -> bool {
    fs::read_to_string(root.join(file)).is_ok_and(|t| t == text)
}

#[test]
fn every_loose_item_moves_once_with_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root.join("settings.toml"), "language = \"de\"\n");
    put(root.join("models.toml"), "");
    put(root.join("recipes/a.yaml"), "r");
    put(root.join("versions/x/source.txt"), "v");
    let folder = |i: &Item| !i.was.contains('.') && i.was != "instance";
    for i in ITEMS {
        let file = if folder(i) { "/inside.txt" } else { "" };
        put(root.join(format!("{}{file}", i.was)), i.was);
    }
    for name in [
        "octa.log",
        "octa-debug-20260621-134700.txt",
        "settings.toml.bak-1781252358",
        "settings.toml.overwritten-by-0.1.3",
    ] {
        put(root.join(name), name);
    }

    let report = migrate_in(root);
    assert!(report.left.is_empty(), "{:?}", report.left);
    assert_eq!(report.moved.len(), ITEMS.len() + 4);
    for i in ITEMS {
        let file = if folder(i) { "/inside.txt" } else { "" };
        assert!(holds(root, &format!("{}{file}", i.now), i.was), "{}", i.now);
        assert_eq!(i.path_in(root), root.join(i.now));
    }
    for (file, text) in [
        ("logs/octa.log", "octa.log"),
        (
            "logs/octa-debug-20260621-134700.txt",
            "octa-debug-20260621-134700.txt",
        ),
        (
            "backups/settings.toml.bak-1781252358",
            "settings.toml.bak-1781252358",
        ),
        (
            "backups/settings.toml.overwritten-by-0.1.3",
            "settings.toml.overwritten-by-0.1.3",
        ),
        ("recipes/a.yaml", "r"),
        ("versions/x/source.txt", "v"),
    ] {
        assert!(holds(root, file, text), "{file}");
    }
    let mut top: Vec<String> = fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    assert_eq!(
        top,
        [
            "assistant",
            "backups",
            "cache",
            "logs",
            "models.toml",
            "recipes",
            "settings.toml",
            "sql",
            "state",
            "versions"
        ]
    );

    let before = tree(root);
    assert_eq!(migrate_in(root), MigrationReport::default());
    assert_eq!(tree(root), before, "a second start changes nothing");
}

#[test]
fn nothing_is_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root.join("recent.toml"), "old");
    put(root.join("state/recent.toml"), "new");
    put(root.join("octa.log"), "old log");
    put(root.join("logs/octa.log"), "new log");
    // An older Octa, started in between, made its folder again.
    put(root.join("chat_sessions/a.json"), "old a");
    put(root.join("chat_sessions/b.json"), "old b");
    put(root.join("assistant/chat_sessions/a.json"), "new a");

    let report = migrate_in(root);
    assert!(holds(root, "state/recent.toml", "new"));
    assert!(holds(root, "recent.toml", "old"));
    assert!(holds(root, "logs/octa.log", "new log"));
    assert!(holds(root, "logs/octa.old.log", "old log"));
    assert!(holds(root, "assistant/chat_sessions/a.json", "new a"));
    assert!(holds(root, "assistant/chat_sessions/b.json", "old b"));
    assert!(holds(root, "chat_sessions/a.json", "old a"));
    let left: Vec<_> = report.left.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(
        left,
        [root.join("chat_sessions/a.json"), root.join("recent.toml")]
    );
    assert_eq!(RECENT.path_in(root), root.join("state/recent.toml"));
}

#[test]
fn a_cache_folder_chosen_in_settings_stays() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("library_cache");
    put(cache.join("t.parquet"), "rows");
    let mut settings = toml::Table::new();
    let chosen = cache.to_string_lossy().into_owned();
    settings.insert("library_cache_dir".into(), chosen.into());
    put(
        root.join("settings.toml"),
        &toml::to_string(&settings).unwrap(),
    );
    assert_eq!(migrate_in(root), MigrationReport::default());
    assert!(cache.join("t.parquet").exists());
}

/// A read-only mount, as in a container.
#[cfg(unix)]
#[test]
fn what_cannot_be_moved_is_used_where_it_is() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root.join("recent.toml"), "old");
    put(root.join("elsewhere.json"), "[]");
    symlink("elsewhere.json", root.join("search_history.json")).unwrap();
    let mode = |m| fs::set_permissions(root, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    // Root may write anywhere, so this shows nothing there.
    let bound = fs::write(root.join("probe"), "").is_err();
    let report = migrate_in(root);
    mode(0o700);
    assert_eq!(
        SEARCH_HISTORY.path_in(root),
        root.join("search_history.json"),
        "a link stays"
    );
    if bound {
        assert_eq!(report.left.len(), 2, "{report:?}");
        assert_eq!(RECENT.path_in(root), root.join("recent.toml"));
        assert_eq!(migrate_in(root).moved.len(), 1, "a later start moves it");
        assert_eq!(RECENT.path_in(root), root.join("state/recent.toml"));
    }
}

#[test]
fn the_newest_five_settings_backups_stay() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root.join("settings.toml"), "broken =");
    for at in [5, 40, 300, 2000, 10000] {
        put(root.join(format!("backups/settings.toml.bak-{at}")), "");
    }
    put(root.join("backups/settings.toml.overwritten-by-0.1.3"), "");
    let copy = back_up(root, &root.join("settings.toml"), 20000).unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "broken =");
    let names: Vec<String> = tree(&root.join("backups"))
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(
        names,
        [
            "settings.toml.bak-10000",
            "settings.toml.bak-2000",
            "settings.toml.bak-20000",
            "settings.toml.bak-300",
            "settings.toml.bak-40",
            "settings.toml.overwritten-by-0.1.3",
        ]
    );
    // Started again with the same broken file: no second copy of it.
    assert_eq!(
        back_up(root, &root.join("settings.toml"), 30000).unwrap(),
        copy
    );
    assert_eq!(fs::read_dir(root.join("backups")).unwrap().count(), 6);
}

#[test]
fn unit_tests_never_reach_the_real_folder() {
    for real in ["octa", "octa-0.23.0", "octa-x86_64", "octa-debug"] {
        assert!(!is_unit_test(real), "{real}");
    }
    assert!(is_unit_test("octa-b1233ce268fbb895"));
    // Fails when cargo names its test programs another way.
    let dir = unit_test_dir().expect("this is a unit test");
    assert!(fs::create_dir_all(dir).is_err(), "nothing can be put there");
}

/// One Latin-1 byte, or a file cut short, read as nothing, and the next save
/// wrote over what was there.
#[test]
fn an_own_file_that_cannot_be_read_leaves_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("prompts.json");
    let parse = |text: &str| serde_json::from_str::<Vec<String>>(text).ok();
    let read = || read_own_in(root, &file, parse);

    assert_eq!(read(), None);
    assert!(!root.join("backups").exists(), "no file is no problem");

    fs::write(&file, b"[\"K\xf6ln\"]").unwrap();
    assert_eq!(read(), Some(vec!["K\u{f6}ln".to_string()]));
    assert!(!root.join("backups").exists());

    fs::write(&file, "[\"half").unwrap();
    assert_eq!(read(), None);
    let copies = tree(&root.join("backups"));
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(copies[0].0.starts_with("prompts.json.bak-"), "{copies:?}");
}
