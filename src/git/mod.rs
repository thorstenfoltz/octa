//! Thin wrappers over the `git` CLI. We shell out rather than depend on a git
//! crate: it is binary-safe (`show` returns raw bytes), needs no new
//! dependency, and every function degrades to `None`/`Err` when `git` is
//! missing or the file is untracked. No panics.

use std::path::{Path, PathBuf};

use crate::platform::tool_command;

pub mod history;
pub mod marks;

/// One commit touching a file, for the revision picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub rel_time: String,
}

/// Repository root containing `path`, or `None` if not in a git work tree.
pub fn repo_root(path: &Path) -> Option<PathBuf> {
    repo_root_or_why(path).ok()
}

/// How [`repo_root_or_why`]'s reason starts when `git` itself could not be
/// started, so a caller can tell a missing program from a missing repository.
pub const COULD_NOT_RUN: &str = "could not run git";

/// [`repo_root`], with git's own reason when there is none (not a
/// repository, `git` missing, a repository git refuses as unsafe), for a
/// greyed-out control to show.
pub fn repo_root_or_why(path: &Path) -> Result<PathBuf, String> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent()
            .ok_or_else(|| format!("{} has no folder", path.display()))?
    };
    let out = tool_command("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| format!("{COULD_NOT_RUN}: {e}. Is Git installed and on your PATH?"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if root.is_empty() {
        Err("git named no repository root".into())
    } else {
        Ok(PathBuf::from(root))
    }
}

/// `path` relative to `root`, forward-slashed (git wants POSIX separators).
///
/// `git rev-parse --show-toplevel` answers with the *real* path, so a file
/// opened through a symlinked folder, or by a relative path (`octa data.csv`
/// from a terminal), never starts with it. Both sides are resolved before
/// giving up; without that every Git feature said "not in a repository" for
/// such a file.
pub fn relative_path(path: &Path, root: &Path) -> Option<String> {
    let resolved;
    let rel = match path.strip_prefix(root) {
        Ok(rel) => rel,
        Err(_) => {
            let real_root = std::fs::canonicalize(root).ok()?;
            resolved = std::fs::canonicalize(path).ok()?;
            resolved.strip_prefix(&real_root).ok()?
        }
    };
    let s = rel.to_string_lossy().replace('\\', "/");
    if s.is_empty() { None } else { Some(s) }
}

/// Up to `n` commits that touched `relpath`, newest first.
pub fn recent_commits(root: &Path, relpath: &str, n: usize) -> Vec<Commit> {
    // %h short-sha, %s subject, %cr committer relative date, unit-separated.
    let out = tool_command("git")
        .arg("-C")
        .arg(root)
        .args([
            "log",
            &format!("-n{n}"),
            "--format=%h%x1f%s%x1f%cr",
            "--",
            relpath,
        ])
        .output();
    let Ok(out) = out else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\u{1f}');
            let sha = parts.next()?.to_string();
            let subject = parts.next().unwrap_or("").to_string();
            let rel_time = parts.next().unwrap_or("").to_string();
            if sha.is_empty() {
                None
            } else {
                Some(Commit {
                    sha,
                    subject,
                    rel_time,
                })
            }
        })
        .collect()
}

/// Raw bytes of `relpath` at revision `rev` (e.g. "HEAD", a short SHA).
/// Bytes, not String, so binary formats (Parquet, etc.) round-trip. A file
/// kept in Git LFS comes back as its content, not as the pointer Git holds.
pub fn show_at(root: &Path, rev: &str, relpath: &str) -> anyhow::Result<Vec<u8>> {
    let out = tool_command("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{rev}:{relpath}")])
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("git show {rev}:{relpath} failed: {}", err.trim());
    }
    match lfs_oid(&out.stdout) {
        Some(oid) => lfs_object(root, oid).ok_or_else(|| {
            anyhow::anyhow!(
                "{relpath} is kept in Git LFS, and its content at {rev} is not on this computer. \
                 Run git lfs fetch --all in {} to get every version.",
                root.display()
            )
        }),
        None => Ok(out.stdout),
    }
}

/// The content id in a Git LFS pointer file, `None` for any other file.
fn lfs_oid(bytes: &[u8]) -> Option<&str> {
    // A pointer is always smaller than this, by its specification.
    let text = std::str::from_utf8(bytes.get(..bytes.len().min(1024))?).ok()?;
    text.strip_prefix("version https://git-lfs.github.com/spec/v1\n")?
        .lines()
        .find_map(|l| l.strip_prefix("oid sha256:"))
        .filter(|oid| oid.len() == 64 && oid.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A Git LFS object from the repository's own storage. Read here instead of
/// through `git lfs`, which would download what is missing: fifty versions of
/// a large file, only to look at one cell.
/// ponytail: the default storage folder only, `lfs.storage` when someone asks.
fn lfs_object(root: &Path, oid: &str) -> Option<Vec<u8>> {
    let out = tool_command("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        .ok()?;
    // Relative to `root` in a plain checkout, absolute in a worktree.
    let git_dir = root.join(String::from_utf8_lossy(&out.stdout).trim());
    std::fs::read(
        git_dir
            .join("lfs/objects")
            .join(&oid[..2])
            .join(&oid[2..4])
            .join(oid),
    )
    .ok()
}

/// The commit HEAD points at, or `None` outside a repository.
pub fn head_sha(root: &Path) -> Option<String> {
    let out = tool_command("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
