use super::*;

fn req(columns: Option<&[&str]>, conditions: &[&str], limit: Option<u64>) -> Request {
    Request {
        columns: columns.map(|c| c.iter().map(|s| s.to_string()).collect()),
        conditions: conditions.iter().map(|s| s.to_string()).collect(),
        limit,
    }
}

fn key(member: &str) -> CopyKey {
    CopyKey {
        library_id: "lib-1".into(),
        member: member.into(),
    }
}

fn cfg(folder: &Path, keep: bool, limit: Option<u64>) -> CacheConfig {
    CacheConfig {
        folder: folder.to_path_buf(),
        keep,
        limit,
    }
}

/// Write `bytes` bytes to a fresh cache path for `member` and take it in.
fn put(cache: &LibraryCache, member: &str, request: Request, bytes: usize) -> (CachedCopy, bool) {
    let path = cache.new_path(&key(member), "parquet").unwrap();
    std::fs::write(&path, vec![b'x'; bytes]).unwrap();
    cache.insert(key(member), request, false, None, path)
}

#[test]
fn a_two_column_copy_does_not_serve_a_query_that_wants_the_whole_table() {
    let two = req(Some(&["id", "amount"]), &[], None);
    assert!(!covers(&two, false, &req(None, &[], None)));
    assert!(!covers(&two, false, &req(Some(&["id", "name"]), &[], None)));
    assert!(covers(&two, false, &req(Some(&["id"]), &[], None)));
    assert!(covers(
        &req(None, &[], None),
        false,
        &req(Some(&["id"]), &["a > 1"], Some(5))
    ));
}

#[test]
fn a_filtered_copy_serves_a_narrower_query_but_not_a_different_one() {
    let a = req(None, &["\"year\" = 2024"], None);
    assert!(covers(
        &a,
        false,
        &req(None, &["\"year\" = 2024", "\"id\" > 3"], None)
    ));
    assert!(!covers(&a, false, &req(None, &["\"id\" > 3"], None)));
    assert!(!covers(&a, false, &req(None, &[], None)));
}

#[test]
fn a_cut_or_limited_copy_serves_only_the_same_request() {
    let limited = req(None, &[], Some(10));
    assert!(covers(&limited, false, &limited.clone()));
    assert!(!covers(&limited, false, &req(None, &[], Some(5))));
    let full = req(None, &[], None);
    assert!(covers(&full, true, &full.clone()));
    assert!(!covers(&full, true, &req(Some(&["id"]), &[], None)));
}

#[test]
fn a_stamp_decides_when_the_source_has_one_and_the_minutes_when_it_has_not() {
    let now = 10_000;
    assert!(!should_refetch(Some("v1"), Some("v1"), 0, now, 0));
    assert!(should_refetch(Some("v1"), Some("v2"), now, now, 60));
    assert!(should_refetch(None, Some("v1"), now, now, 60));
    // Unknown: 0 minutes means always.
    assert!(should_refetch(None, None, now, now, 0));
    assert!(!should_refetch(None, None, now - 299, now, 5));
    assert!(should_refetch(None, None, now - 300, now, 5));
    assert!(!should_refetch(Some("v1"), None, now - 60, now, 10));
}

#[test]
fn eviction_takes_the_least_recently_used_and_never_a_held_copy() {
    let c = |size, last_used, held| Candidate {
        size,
        last_used,
        held,
    };
    let copies = [
        c(40, 3, false),
        c(40, 1, true),
        c(40, 2, false),
        c(40, 4, false),
    ];
    // 160 bytes, limit 90: the held one (oldest) stays, then 2 and 3 go.
    assert_eq!(evict(&copies, 90), [0, 2]);
    assert_eq!(evict(&copies, 160), Vec::<usize>::new());
    assert_eq!(evict(&[c(10, 1, true)], 0), Vec::<usize>::new());
}

#[test]
fn a_copy_is_found_again_and_a_newer_one_replaces_it_once_nothing_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::default();
    cache.configure(cfg(dir.path(), false, None));
    let want = req(None, &[], None);
    let (first, kept) = put(&cache, "orders", want.clone(), 10);
    assert!(kept);
    let found = cache.covering(&key("orders"), &want).unwrap();
    assert_eq!(found.file.path, first.file.path);
    drop(found);

    let (second, _) = put(&cache, "orders", want.clone(), 10);
    assert_ne!(second.file.path, first.file.path, "a new file per fetch");
    let old = first.file.path.clone();
    assert!(old.exists(), "still held by a query");
    drop(first);
    assert!(!old.exists(), "gone with its last holder");
    assert_eq!(
        cache.covering(&key("orders"), &want).unwrap().file.path,
        second.file.path
    );
}

#[test]
fn a_run_writes_into_its_own_locked_folder_and_removes_it_at_exit() {
    let dir = tempfile::tempdir().unwrap();
    let foreign = dir.path().join("my-notes.txt");
    std::fs::write(&foreign, "mine").unwrap();
    let cache = LibraryCache::default();
    cache.configure(cfg(dir.path(), false, None));
    let (copy, _) = put(&cache, "orders", req(None, &[], None), 10);
    let run = copy.file.path.parent().unwrap().to_path_buf();
    assert_ne!(run, dir.path());
    assert!(run.join(RUN_MARKER).is_file());
    drop(copy);
    cache.shutdown();
    assert!(!run.exists());
    assert!(foreign.exists(), "nothing Octa did not write is touched");
}

#[test]
fn a_run_folder_a_crash_left_is_swept_but_a_live_one_and_foreign_ones_stay() {
    let dir = tempfile::tempdir().unwrap();
    let dead = dir.path().join(format!("{RUN_PREFIX}1-1"));
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::write(dead.join(RUN_MARKER), "").unwrap();
    std::fs::write(dead.join("octa-x.parquet"), "x").unwrap();
    let lookalike = dir.path().join(format!("{RUN_PREFIX}2-2"));
    std::fs::create_dir_all(&lookalike).unwrap();
    std::fs::write(lookalike.join("data.csv"), "a").unwrap();

    let live = LibraryCache::default();
    live.configure(cfg(dir.path(), false, None));
    let (held, _) = put(&live, "a", req(None, &[], None), 1);
    let live_run = held.file.path.parent().unwrap().to_path_buf();

    let next = LibraryCache::default();
    next.configure(cfg(dir.path(), false, None));
    let _ = put(&next, "b", req(None, &[], None), 1);
    assert!(!dead.exists(), "unlocked and marked: a crashed run");
    assert!(lookalike.exists(), "no marker: not Octa's");
    assert!(live_run.exists(), "its run still holds the lock");
}

#[test]
fn kept_copies_come_back_in_the_next_run_with_their_request_and_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let want = req(Some(&["id"]), &["\"id\" > 1"], None);
    let path = {
        let cache = LibraryCache::default();
        cache.configure(cfg(dir.path(), true, None));
        let p = cache.new_path(&key("orders"), "parquet").unwrap();
        std::fs::write(&p, "x").unwrap();
        let (copy, _) = cache.insert(
            key("orders"),
            want.clone(),
            false,
            Some("v7".into()),
            p.clone(),
        );
        drop(copy);
        cache.shutdown();
        p
    };
    assert!(path.exists(), "kept between sessions");
    let next = LibraryCache::default();
    next.configure(cfg(dir.path(), true, None));
    let back = next.covering(&key("orders"), &want).unwrap();
    assert_eq!(back.stamp.as_deref(), Some("v7"));
    assert_eq!(back.file.path, path);
    assert!(
        next.covering(&key("orders"), &req(None, &[], None))
            .is_none()
    );
}

#[test]
fn the_size_limit_drops_old_copies_and_does_not_keep_one_bigger_than_itself() {
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::default();
    cache.configure(cfg(dir.path(), false, Some(25)));
    let want = req(None, &[], None);
    let (a, _) = put(&cache, "a", want.clone(), 10);
    let a_path = a.file.path.clone();
    drop(a);
    let (b, _) = put(&cache, "b", want.clone(), 10);
    drop(b);
    let (c, kept) = put(&cache, "c", want.clone(), 10);
    assert!(kept);
    assert!(!a_path.exists(), "least recently used went first");
    assert!(cache.covering(&key("b"), &want).is_some());
    let (big, kept) = put(&cache, "big", want.clone(), 30);
    assert!(!kept, "larger than the whole limit");
    let big_path = big.file.path.clone();
    assert!(big_path.exists(), "serves the query that fetched it");
    drop(big);
    assert!(!big_path.exists());
    drop(c);
}

#[test]
fn unlimited_deletes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::default();
    cache.configure(cfg(dir.path(), false, None));
    let want = req(None, &[], None);
    let paths: Vec<PathBuf> = ["a", "b", "c"]
        .iter()
        .map(|m| put(&cache, m, want.clone(), 1000).0.file.path.clone())
        .collect();
    assert!(paths.iter().all(|p| p.exists()));
}

#[test]
fn a_changed_folder_lets_go_of_the_old_copies() {
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let cache = LibraryCache::default();
    cache.configure(cfg(one.path(), false, None));
    let want = req(None, &[], None);
    let (a, _) = put(&cache, "a", want.clone(), 1);
    let old = a.file.path.clone();
    drop(a);
    cache.configure(cfg(two.path(), false, None));
    assert!(!old.exists());
    assert!(cache.covering(&key("a"), &want).is_none());
    let (b, _) = put(&cache, "a", want, 1);
    assert!(b.file.path.starts_with(two.path()));
}

#[test]
fn forgetting_a_library_drops_its_copies() {
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::default();
    cache.configure(cfg(dir.path(), false, None));
    let want = req(None, &[], None);
    let (a, _) = put(&cache, "a", want.clone(), 1);
    let path = a.file.path.clone();
    drop(a);
    cache.forget_library("lib-1");
    assert!(!path.exists());
    assert!(cache.covering(&key("a"), &want).is_none());
}
