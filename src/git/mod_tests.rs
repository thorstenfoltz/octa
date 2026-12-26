use super::*;
use std::fs;
use std::process::Command;

/// Init a temp repo with one committed file, then a working-tree edit.
/// Returns None (test skips) if `git` is unavailable on the runner.
fn temp_repo() -> Option<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir().ok()?;
    let root = dir.path();
    let run = |args: &[&str]| Command::new("git").arg("-C").arg(root).args(args).output();
    run(&["init", "-q"]).ok()?.status.success().then_some(())?;
    run(&["config", "user.email", "t@example.com"]).ok()?;
    run(&["config", "user.name", "Test"]).ok()?;
    // Don't inherit the user's global commit.gpgsign: signing needs an
    // interactive pinentry that is unavailable on CI / sandboxed runners.
    run(&["config", "commit.gpgsign", "false"]).ok()?;
    let file = root.join("data.csv");
    fs::write(&file, "a,b\n1,2\n").ok()?;
    run(&["add", "data.csv"]).ok()?;
    run(&["commit", "-q", "-m", "initial commit"]).ok()?;
    // Working-tree edit (uncommitted).
    fs::write(&file, "a,b\n1,2\n3,4\n").ok()?;
    Some((dir, file))
}

/// A file reached through a symlinked folder, or named by a relative
/// path, is still found in its repository.
#[cfg(unix)]
#[test]
fn relative_path_resolves_symlinks_and_relative_paths() {
    let Some((dir, file)) = temp_repo() else {
        return;
    };
    let root = repo_root(&file).unwrap();
    let outer = tempfile::tempdir().unwrap();
    let link = outer.path().join("link");
    std::os::unix::fs::symlink(dir.path(), &link).unwrap();
    let via_link = link.join("data.csv");
    assert_eq!(
        relative_path(&via_link, &repo_root(&via_link).unwrap()).as_deref(),
        Some("data.csv")
    );
    let cwd = std::env::current_dir().unwrap();
    let relative = pathdiff(&file, &cwd);
    assert_eq!(relative_path(&relative, &root).as_deref(), Some("data.csv"));
}

/// `path` relative to `base` (both absolute), with `..` steps. For the unix
/// test above only.
#[cfg(unix)]
fn pathdiff(path: &Path, base: &Path) -> PathBuf {
    let (p, b): (Vec<_>, Vec<_>) = (path.components().collect(), base.components().collect());
    let common = p.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c);
    }
    out
}

#[test]
fn repo_root_finds_toplevel() {
    let Some((dir, file)) = temp_repo() else {
        return; // git not available; skip
    };
    let root = repo_root(&file).expect("should find repo root");
    assert_eq!(
        fs::canonicalize(&root).unwrap(),
        fs::canonicalize(dir.path()).unwrap()
    );
}

#[test]
fn recent_commits_lists_the_commit() {
    let Some((_dir, file)) = temp_repo() else {
        return;
    };
    let root = repo_root(&file).unwrap();
    let rel = relative_path(&file, &root).unwrap();
    let commits = recent_commits(&root, &rel, 20);
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].subject, "initial commit");
    assert!(!commits[0].sha.is_empty());
}

#[test]
fn show_at_head_returns_committed_bytes() {
    let Some((_dir, file)) = temp_repo() else {
        return;
    };
    let root = repo_root(&file).unwrap();
    let rel = relative_path(&file, &root).unwrap();
    let bytes = show_at(&root, "HEAD", &rel).unwrap();
    // HEAD has the original 2-row file, not the working-tree 3-row edit.
    assert_eq!(String::from_utf8_lossy(&bytes), "a,b\n1,2\n");
}

#[test]
fn a_reason_that_git_did_not_start_is_told_apart_from_no_repository() {
    // Outside any repository git runs and answers, so the reason is git's
    // own and not ours.
    let dir = tempfile::tempdir().unwrap();
    let why = repo_root_or_why(dir.path()).unwrap_err();
    let git_runs = std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok();
    if git_runs {
        assert!(!why.starts_with(COULD_NOT_RUN), "{why}");
    } else {
        // A runner without git gets the other answer, and it says what to do.
        assert!(why.starts_with(COULD_NOT_RUN), "{why}");
        assert!(why.contains("installed"), "{why}");
    }
}

/// A repository whose `data.csv` is kept in Git LFS: Git itself only holds a
/// pointer, the content is in the LFS storage beside it. Built by hand, so the
/// test needs no `git lfs`.
fn lfs_repo(stored: bool) -> Option<(tempfile::TempDir, PathBuf)> {
    let (dir, file) = temp_repo()?;
    let oid = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";
    fs::write(
        &file,
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 12\n"),
    )
    .ok()?;
    let run = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
    };
    run(&["commit", "-qam", "to lfs"]).ok()?;
    fs::write(&file, "a,b\n1,2\n5,6\n").ok()?;
    if stored {
        let store = dir.path().join(".git/lfs/objects/4d/7a");
        fs::create_dir_all(&store).ok()?;
        fs::write(store.join(oid), "a,b\n1,2\n5,6\n").ok()?;
    }
    Some((dir, file))
}

/// An old version of a file in Git LFS is its content, not the pointer Git
/// holds for it. Reading the pointer said "Corrupt footer".
#[test]
fn a_file_in_git_lfs_is_read_by_its_content() {
    let Some((dir, file)) = lfs_repo(true) else {
        return;
    };
    let bytes = show_at(dir.path(), "HEAD", "data.csv").unwrap();
    assert_eq!(String::from_utf8_lossy(&bytes), "a,b\n1,2\n5,6\n");
    assert!(
        !history::working_copy_differs(dir.path(), "data.csv", &file),
        "the file on disk is the committed one"
    );
    let old = history::read_table_at(dir.path(), "HEAD", "data.csv", u64::MAX).unwrap();
    assert_eq!(old.row_count(), 2);
}

#[test]
fn a_git_lfs_file_that_was_never_downloaded_says_so() {
    let Some((dir, _file)) = lfs_repo(false) else {
        return;
    };
    let err = format!("{:#}", show_at(dir.path(), "HEAD", "data.csv").unwrap_err());
    assert!(
        err.contains("Git LFS") && err.contains("git lfs fetch"),
        "{err}"
    );
}
