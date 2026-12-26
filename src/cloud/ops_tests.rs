use super::*;
use crate::cloud::ObjectStoreProvider;
use object_store::{ObjectStore, memory::InMemory};
use std::sync::Arc;

fn provider() -> ObjectStoreProvider {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    ObjectStoreProvider::new(store)
}

fn seeded() -> ObjectStoreProvider {
    let p = provider();
    p.put("data/a.csv", b"a".to_vec()).unwrap();
    p.put("data/nested/b.csv", b"bb".to_vec()).unwrap();
    p.put("other.txt", b"o".to_vec()).unwrap();
    p
}

fn keys(p: &ObjectStoreProvider) -> Vec<String> {
    let (mut e, _) = p.list_recursive("", 100).unwrap();
    e.sort_by(|a, b| a.key.cmp(&b.key));
    e.into_iter().map(|e| e.key).collect()
}

#[test]
fn map_key_keeps_the_folder_shape() {
    assert_eq!(map_key("data/", "backup/", "data/a.csv"), "backup/a.csv");
    assert_eq!(
        map_key("data/", "backup/", "data/nested/b.csv"),
        "backup/nested/b.csv"
    );
    // Destination without a trailing slash behaves the same.
    assert_eq!(map_key("data/", "backup", "data/a.csv"), "backup/a.csv");
    // Copying to the bucket root drops the source prefix.
    assert_eq!(map_key("data/", "", "data/nested/b.csv"), "nested/b.csv");
}

#[test]
fn dest_in_folder_keeps_each_name_side_by_side() {
    // Several picked files land next to each other under the target,
    // whatever folders they came from: this is a multi-selection, not a
    // tree copy.
    assert_eq!(dest_in_folder("backup/", "data/a.csv"), "backup/a.csv");
    assert_eq!(
        dest_in_folder("backup/", "other/deep/b.csv"),
        "backup/b.csv"
    );
    // A target without the trailing slash behaves the same.
    assert_eq!(dest_in_folder("backup", "data/a.csv"), "backup/a.csv");
    // Bucket root.
    assert_eq!(dest_in_folder("", "data/a.csv"), "a.csv");
    // Two sources with the same basename collide here; `names_in_folder`
    // gives the second one another name first.
    assert_eq!(
        dest_in_folder("backup/", "x/report.csv"),
        dest_in_folder("backup/", "y/report.csv")
    );
}

#[test]
fn copy_one_object_within_a_store() {
    let p = seeded();
    let r = copy(&p, "other.txt", &p, "copied.txt", 1).unwrap();
    assert_eq!(r.objects, 1);
    assert!(r.server_side);
    assert_eq!(p.get("copied.txt").unwrap(), b"o");
    // The original survives.
    assert_eq!(p.get("other.txt").unwrap(), b"o");
}

#[test]
fn copy_a_folder_recreates_the_tree() {
    let p = seeded();
    let r = copy(&p, "data/", &p, "backup/", 1).unwrap();
    assert_eq!(r.objects, 2);
    assert_eq!(r.bytes, 3);
    assert!(keys(&p).contains(&"backup/a.csv".to_string()));
    assert!(keys(&p).contains(&"backup/nested/b.csv".to_string()));
}

#[test]
fn move_deletes_the_source_only_after_copying() {
    let p = seeded();
    move_(&p, "data/", &p, "archive/", 1).unwrap();
    let k = keys(&p);
    assert!(k.contains(&"archive/a.csv".to_string()));
    assert!(k.contains(&"archive/nested/b.csv".to_string()));
    assert!(!k.iter().any(|k| k.starts_with("data/")));
}

#[test]
fn moving_one_object_in_one_store_goes_through_rename() {
    let p = seeded();
    let r = move_(&p, "data/a.csv", &p, "archive/a.csv", 1).unwrap();
    assert_eq!(r.objects, 1);
    assert_eq!(p.get("archive/a.csv").unwrap(), b"a");
    assert!(!keys(&p).contains(&"data/a.csv".to_string()));
}

#[test]
fn copy_across_two_stores_streams_the_bytes() {
    // Different providers: no server-side copy available, so this goes
    // through the streaming path.
    let src = seeded();
    let dst = provider();
    let r = copy(&src, "data/", &dst, "landing/", 1).unwrap();
    assert_eq!(r.objects, 2);
    assert!(!r.server_side);
    assert_eq!(dst.get("landing/a.csv").unwrap(), b"a");
    assert_eq!(dst.get("landing/nested/b.csv").unwrap(), b"bb");
    // Source untouched by a copy.
    assert_eq!(src.get("data/a.csv").unwrap(), b"a");
}

#[test]
fn a_large_object_survives_the_chunked_copy() {
    // Bigger than one COPY_CHUNK_BYTES block, so the re-blocking in
    // `copy_across` has to stitch it back together exactly.
    let src = provider();
    let dst = provider();
    let big: Vec<u8> = (0..(provider::COPY_CHUNK_BYTES * 2 + 12345))
        .map(|i| (i % 251) as u8)
        .collect();
    src.put("big.bin", big.clone()).unwrap();
    copy(&src, "big.bin", &dst, "big.bin", 1).unwrap();
    assert_eq!(dst.get("big.bin").unwrap(), big);
}

#[test]
fn delete_removes_one_object_or_a_whole_folder() {
    let p = seeded();
    assert_eq!(delete(&p, "other.txt", 1).unwrap().objects, 1);
    assert!(!keys(&p).contains(&"other.txt".to_string()));

    assert_eq!(delete(&p, "data/", 1).unwrap().objects, 2);
    assert!(keys(&p).is_empty());
}

#[test]
fn copying_a_folder_into_itself_is_refused() {
    let p = seeded();
    assert!(copy(&p, "data/", &p, "data/inner/", 1).is_err());
    assert!(copy(&p, "data/", &p, "data/", 1).is_err());
    assert!(copy(&p, "other.txt", &p, "other.txt", 1).is_err());
    // The same key on a *different* store is fine: that is a real transfer.
    let dst = provider();
    assert!(copy(&p, "other.txt", &dst, "other.txt", 1).is_ok());
}

/// A folder copy, move and delete, many objects at a time: every object
/// arrives once, and the report counts them as the one-by-one loop did.
#[test]
fn a_folder_is_copied_moved_and_deleted_in_parallel() {
    let src = provider();
    for i in 0..40 {
        src.put(&format!("data/f-{i:02}.csv"), vec![b'x'; i + 1])
            .unwrap();
    }
    let dst = provider();
    let r = copy(&src, "data/", &dst, "landing/", 8).unwrap();
    assert_eq!((r.objects, r.bytes), (40, (1..=40).sum::<usize>() as u64));
    assert_eq!(keys(&dst).len(), 40);
    assert_eq!(dst.get("landing/f-07.csv").unwrap(), vec![b'x'; 8]);

    move_(&dst, "landing/", &dst, "archive/", 8).unwrap();
    assert!(keys(&dst).iter().all(|k| k.starts_with("archive/")));
    assert_eq!(keys(&dst).len(), 40);

    assert_eq!(delete(&dst, "archive/", 8).unwrap().objects, 40);
    assert!(keys(&dst).is_empty());
}

fn objects(n: usize) -> Vec<ObjectEntry> {
    (0..n)
        .map(|i| ObjectEntry {
            name: format!("k{i:02}"),
            key: format!("k{i:02}"),
            is_prefix: false,
            size: Some(i as u64),
            modified: None,
            etag: None,
            version: None,
        })
        .collect()
}

/// The pool: never more than `parallel` objects at once, but more than one.
#[test]
fn objects_overlap_up_to_the_parallel_number() {
    use std::sync::atomic::AtomicUsize;
    let (now, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let watch = Watch::default();
    let (count, bytes, _) = each_object(&objects(24), 4, &watch, |_| {
        let n = now.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(n, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(5));
        now.fetch_sub(1, Ordering::SeqCst);
        Ok(true)
    })
    .unwrap();
    assert_eq!((count, bytes), (24, (0..24).sum()));
    assert_eq!(watch.so_far(), (count, bytes));
    let peak = peak.load(Ordering::SeqCst);
    assert!((2..=4).contains(&peak), "peak {peak}");
}

/// A failure is the first one in listing order, and with 1 at a time nothing
/// after it is started: the one-by-one loop, exactly.
#[test]
fn the_first_failure_stops_the_rest() {
    let started = std::sync::Mutex::new(Vec::new());
    let err = each_object(&objects(10), 1, &Watch::default(), |k| {
        started.lock().unwrap().push(k.to_string());
        if k == "k03" || k == "k07" {
            bail!("refused {k}");
        }
        Ok(true)
    })
    .unwrap_err();
    assert_eq!(err.to_string(), "refused k03");
    assert_eq!(started.into_inner().unwrap(), ["k00", "k01", "k02", "k03"]);

    // In parallel the earliest failure is still the one reported.
    let err = each_object(&objects(30), 6, &Watch::default(), |k| match k {
        "k05" | "k20" => bail!("refused {k}"),
        _ => Ok(true),
    })
    .unwrap_err();
    assert_eq!(err.to_string(), "refused k05");
}

/// A store whose own copy streams through Octa, like SFTP's.
struct Streams(ObjectStoreProvider);

impl CloudProvider for Streams {
    fn list(&self, prefix: &str) -> Result<Vec<crate::cloud::ObjectEntry>> {
        self.0.list(prefix)
    }
    fn list_recursive(
        &self,
        prefix: &str,
        cap: usize,
    ) -> Result<(Vec<crate::cloud::ObjectEntry>, bool)> {
        self.0.list_recursive(prefix, cap)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.0.get(key)
    }
    fn put(&self, key: &str, bytes: Vec<u8>) -> Result<()> {
        self.0.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0.delete(key)
    }
    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.0.copy(from, to)
    }
    fn copies_on_server(&self) -> bool {
        false
    }
    fn put_streaming(&self, key: &str) -> Result<Box<dyn crate::cloud::CloudUpload + '_>> {
        self.0.put_streaming(key)
    }
}

#[test]
fn a_copy_inside_a_store_without_server_copy_reports_streamed() {
    let p = Streams(seeded());
    let one = copy(&p, "other.txt", &p, "copied.txt", 1).unwrap();
    assert!(!one.server_side);
    let folder = copy(&p, "data/", &p, "backup/", 1).unwrap();
    assert_eq!(folder.objects, 2);
    assert!(!folder.server_side);
    assert_eq!(p.get("backup/nested/b.csv").unwrap(), b"bb");
}

fn azure(account: &str, container: &str) -> crate::cloud::CloudConnection {
    crate::cloud::CloudConnection {
        kind: crate::cloud::CloudKind::AzureBlob,
        account: Some(account.into()),
        bucket: container.into(),
        ..Default::default()
    }
}

/// Two storage accounts with a container of the same name are two stores.
/// The callers once compared kind and bucket only, so a copy between them
/// ran as a server-side copy inside the SOURCE account: the object never
/// reached the target.
#[test]
fn two_accounts_with_one_container_name_are_two_stores() {
    let (a, b) = (azure("acc1", "data"), azure("acc2", "data"));
    assert_eq!(a.kind, b.kind);
    assert_eq!(a.bucket, b.bucket);
    let src = seeded().with_store_name(a.store_name());
    let dst = provider().with_store_name(b.store_name());
    let r = copy(&src, "other.txt", &dst, "copied.txt", 1).unwrap();
    assert!(!r.server_side, "streamed across, not copied inside one");
    assert_eq!(keys(&dst), ["copied.txt"]);
    assert!(!keys(&src).contains(&"copied.txt".to_string()));
}

/// The same account and container named by two connections is one store:
/// the server copies, no bytes come through Octa.
#[test]
fn one_store_named_twice_copies_on_the_server() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let name = azure("acc1", "data").store_name();
    let src = ObjectStoreProvider::new(store.clone()).with_store_name(name.clone());
    let dst = ObjectStoreProvider::new(store).with_store_name(name);
    src.put("a.csv", b"a".to_vec()).unwrap();
    let r = copy(&src, "a.csv", &dst, "b.csv", 1).unwrap();
    assert!(r.server_side);
    assert_eq!(keys(&dst), ["a.csv", "b.csv"]);
}

/// Endpoint, account, user and bucket each make a store of its own; a
/// provider that cannot name its store is never taken for another one.
#[test]
fn a_store_is_named_by_everything_that_tells_two_apart() {
    use crate::cloud::{CloudConnection, CloudKind};
    let s3 = |endpoint: Option<&str>, bucket: &str| CloudConnection {
        kind: CloudKind::S3,
        endpoint: endpoint.map(str::to_string),
        bucket: bucket.into(),
        ..Default::default()
    };
    assert_eq!(s3(None, "b").store_name(), s3(None, "b").store_name());
    assert_ne!(
        s3(None, "b").store_name(),
        s3(Some("http://minio:9000"), "b").store_name()
    );
    assert_ne!(s3(None, "b").store_name(), s3(None, "c").store_name());
    let sftp = |user: &str| CloudConnection {
        kind: CloudKind::Sftp,
        bucket: "host".into(),
        username: Some(user.into()),
        ..Default::default()
    };
    assert_ne!(sftp("ann").store_name(), sftp("bob").store_name());
    assert!(!same_store(&provider(), &provider()));
}

/// A name outside ASCII is the object's name, not its percent-encoding:
/// `Übersicht.csv` was stored as `%C3%9Cbersicht.csv`, and an object listed
/// with an umlaut could not be read.
#[test]
fn a_name_with_an_umlaut_stays_that_name() {
    let p = provider();
    p.put("Berichte/Übersicht 100%.csv", b"x".to_vec()).unwrap();
    assert_eq!(keys(&p), ["Berichte/Übersicht 100%.csv"]);
    assert_eq!(p.get("Berichte/Übersicht 100%.csv").unwrap(), b"x");
    let r = copy(&p, "Berichte/", &p, "Kopie/", 1).unwrap();
    assert_eq!(r.objects, 1);
    assert!(keys(&p).contains(&"Kopie/Übersicht 100%.csv".to_string()));
}

/// A stopped folder copy, run again, copies only what is missing or changed:
/// a copy that arrived is left out, one older than its source or of another
/// size is copied again.
#[test]
fn a_folder_copy_run_again_leaves_out_what_arrived() {
    let src = seeded();
    let dst = provider();
    // The first run stopped after a.csv.
    copy(&src, "data/a.csv", &dst, "landing/a.csv", 1).unwrap();
    let r = copy(&src, "data/", &dst, "landing/", 2).unwrap();
    assert_eq!((r.objects, r.skipped), (1, 1), "{r:?}");
    assert_eq!(dst.get("landing/nested/b.csv").unwrap(), b"bb");

    // Nothing changed: nothing copied.
    let r = copy(&src, "data/", &dst, "landing/", 2).unwrap();
    assert_eq!((r.objects, r.skipped), (0, 2), "{r:?}");

    // a.csv changed size, b.csv changed after its copy arrived.
    std::thread::sleep(std::time::Duration::from_millis(5));
    src.put("data/a.csv", b"aaa".to_vec()).unwrap();
    src.put("data/nested/b.csv", b"BB".to_vec()).unwrap();
    let r = copy(&src, "data/", &dst, "landing/", 2).unwrap();
    assert_eq!((r.objects, r.skipped), (2, 0), "{r:?}");
    assert_eq!(dst.get("landing/a.csv").unwrap(), b"aaa");
    assert_eq!(dst.get("landing/nested/b.csv").unwrap(), b"BB");
}

/// One object asked for by name is always copied, even when it is there.
#[test]
fn one_object_is_copied_even_when_it_is_there() {
    let src = seeded();
    let dst = provider();
    copy(&src, "data/a.csv", &dst, "a.csv", 1).unwrap();
    let r = copy(&src, "data/a.csv", &dst, "a.csv", 1).unwrap();
    assert_eq!((r.objects, r.skipped), (1, 0));
}

/// A folder of more than the old 10,000 objects is copied whole.
#[test]
fn a_folder_has_no_object_limit() {
    let src = provider();
    for i in 0..10_050 {
        src.put(&format!("many/{i}.txt"), vec![b'x']).unwrap();
    }
    let dst = provider();
    let r = copy(&src, "many/", &dst, "copy/", 8).unwrap();
    assert_eq!(r.objects, 10_050);
}

/// A move once left out a file the target held in the same size and with a
/// newer date, and deleted it at the source all the same: its content was
/// gone from both places.
#[test]
fn a_move_never_deletes_what_it_did_not_copy() {
    let (src, dst) = (provider(), provider());
    src.put("d/a.csv", b"AAAA".to_vec()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    dst.put("t/a.csv", b"BBBB".to_vec()).unwrap();
    let r = move_(&src, "d/", &dst, "t/", 1).unwrap();
    assert_eq!((r.objects, r.skipped), (1, 0));
    assert_eq!(dst.get("t/a.csv").unwrap(), b"AAAA");
    assert!(keys(&src).is_empty());
}

/// Another program writes `d/late.csv` while the folder moves, and `d/b.csv`
/// cannot be read until `mended`.
struct Busy {
    store: ObjectStoreProvider,
    mended: AtomicBool,
}

impl CloudProvider for Busy {
    fn list(&self, prefix: &str) -> Result<Vec<ObjectEntry>> {
        self.store.list(prefix)
    }
    fn list_recursive(&self, prefix: &str, cap: usize) -> Result<(Vec<ObjectEntry>, bool)> {
        self.store.list_recursive(prefix, cap)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        if !self.mended.load(Ordering::Relaxed) {
            self.store.put("d/late.csv", b"late".to_vec())?;
            if key == "d/b.csv" {
                bail!("connection lost");
            }
        }
        self.store.get(key)
    }
    fn put(&self, key: &str, bytes: Vec<u8>) -> Result<()> {
        self.store.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.store.delete(key)
    }
    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.store.copy(from, to)
    }
    fn put_streaming(&self, key: &str) -> Result<Box<dyn crate::cloud::CloudUpload + '_>> {
        self.store.put_streaming(key)
    }
}

/// A move between two clouds that stops: what arrived is gone at the source,
/// the rest is still there, a file that came in meanwhile too, and the second
/// run moves exactly those.
#[test]
fn a_stopped_move_goes_on_with_the_rest() {
    let src = Busy {
        store: provider(),
        mended: AtomicBool::new(false),
    };
    let dst = provider();
    for k in ["a", "b", "c"] {
        src.put(&format!("d/{k}.csv"), k.into()).unwrap();
    }
    let err = move_(&src, "d/", &dst, "t/", 1).unwrap_err();
    assert!(format!("{err:#}").contains("connection lost"), "{err:#}");
    assert_eq!(keys(&dst), ["t/a.csv"]);
    assert_eq!(keys(&src.store), ["d/b.csv", "d/c.csv", "d/late.csv"]);

    src.mended.store(true, Ordering::Relaxed);
    assert_eq!(move_(&src, "d/", &dst, "t/", 4).unwrap().objects, 3);
    assert_eq!(keys(&dst), ["t/a.csv", "t/b.csv", "t/c.csv", "t/late.csv"]);
    assert!(keys(&src.store).is_empty());
}

/// `a/` to the top of its bucket: `a/a/x` would land on `a/x`.
#[test]
fn a_folder_whose_files_would_land_on_one_another_is_refused() {
    let p = provider();
    p.put("a/x", b"outer".to_vec()).unwrap();
    p.put("a/a/x", b"inner".to_vec()).unwrap();
    for r in [move_(&p, "a/", &p, "", 1), copy(&p, "a/", &p, "", 1)] {
        assert!(r.unwrap_err().to_string().contains("a/x"));
    }
    assert_eq!(keys(&p), ["a/a/x", "a/x"]);
    // Without the clash it moves.
    p.delete("a/a/x").unwrap();
    move_(&p, "a/", &p, "", 1).unwrap();
    assert_eq!(keys(&p), ["x"]);
}

/// AWS's own address typed out, or a slash at the end, is the same store: a
/// move onto itself through two such connections would delete the file.
#[test]
fn one_store_written_two_ways_has_one_name() {
    use crate::cloud::{CloudConnection, CloudKind};
    let s3 = |endpoint: &str| {
        CloudConnection {
            kind: CloudKind::S3,
            endpoint: Some(endpoint.into()),
            bucket: "b".into(),
            ..Default::default()
        }
        .store_name()
    };
    assert_eq!(s3(""), s3("https://s3.eu-central-1.amazonaws.com/"));
    assert_eq!(s3("http://minio:9000"), s3("http://MinIO:9000/"));
    assert_ne!(s3("http://minio:9000"), s3("http://minio:9001"));
}

/// One place under two names no comparison of settings can match.
fn one_place_twice() -> (ObjectStoreProvider, ObjectStoreProvider) {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let named =
        |n: &str| ObjectStoreProvider::new(store.clone()).with_store_name(format!("S3|{n}|||b"));
    (
        named("http://localhost:9000"),
        named("http://127.0.0.1:9000"),
    )
}

/// The copy lands on its own source, and the delete took the only file.
/// Streamed one by one and several at a time; the provider's own copy is
/// `storage_live_tests::a_move_onto_itself_through_two_connections`.
#[test]
fn a_move_onto_itself_through_two_connections_keeps_the_file() {
    for parallel in [1, 4] {
        let (a, b) = one_place_twice();
        for k in ["d/1.csv", "d/2.csv", "one.csv"] {
            a.put(k, k.into()).unwrap();
        }
        for key in ["d/", "one.csv"] {
            let err = move_(&a, key, &b, key, parallel).unwrap_err().to_string();
            assert!(err.contains("not deleted"), "{err}");
        }
        assert_eq!(keys(&a), ["d/1.csv", "d/2.csv", "one.csv"]);
        assert_eq!(a.get("d/2.csv").unwrap(), b"d/2.csv");
        // To another name in the same place it is an ordinary move.
        move_(&a, "one.csv", &b, "two.csv", parallel).unwrap();
        assert_eq!(keys(&a), ["d/1.csv", "d/2.csv", "two.csv"]);
    }
}

#[test]
fn files_going_into_one_folder_get_names_of_their_own() {
    let names = |k: &[&str]| names_in_folder(k.iter().copied());
    assert_eq!(names(&["a/x.csv", "b/y.csv"]), ["x.csv", "y.csv"]);
    assert_eq!(
        names(&[
            "jan/report.csv",
            "feb/report.csv",
            "mar/Report.csv",
            "report_2.csv"
        ]),
        [
            "report.csv",
            "report_2.csv",
            "Report_3.csv",
            "report_2_2.csv"
        ]
    );
    assert_eq!(
        names(&["a/.env", "b/.env", "a/raw", "b/raw"]),
        [".env", ".env_2", "raw", "raw_2"]
    );
}

/// The summary before a start counts what the copy then does, and changes
/// nothing.
#[test]
fn a_plan_says_what_the_copy_will_do() {
    let (src, dst) = (seeded(), provider());
    let fresh = plan(&src, "data/", &dst, "in/", false).unwrap();
    assert_eq!((fresh.objects, fresh.bytes, fresh.replaced), (2, 3, 0));
    assert!(fresh.streamed && !fresh.unchecked);
    assert!(keys(&dst).is_empty(), "a plan copies nothing");

    // One arrived already, the other is there with other content.
    copy(&src, "data/a.csv", &dst, "in/a.csv", 1).unwrap();
    dst.put("in/nested/b.csv", b"other".to_vec()).unwrap();
    let again = plan(&src, "data/", &dst, "in/", false).unwrap();
    assert_eq!((again.objects, again.skipped, again.replaced), (1, 1, 1));
    // A move leaves nothing out.
    let moving = plan(&src, "data/", &dst, "in/", true).unwrap();
    assert_eq!((moving.objects, moving.skipped, moving.replaced), (2, 0, 2));
    // One file picked by name is always copied.
    let one = plan(&src, "data/a.csv", &dst, "in/a.csv", false).unwrap();
    assert_eq!((one.objects, one.bytes, one.replaced), (1, 1, 1));
    // Inside one store the store copies.
    assert!(!plan(&src, "data/", &src, "x/", false).unwrap().streamed);
    assert!(plan(&src, "gone.csv", &dst, "x", false).is_err());

    let mut both = again.clone();
    both.add(&one);
    assert_eq!((both.objects, both.skipped, both.replaced), (2, 1, 2));
}

/// Somebody presses Stop while `d/b.csv` is being worked on.
struct Halts {
    store: ObjectStoreProvider,
    watch: Watch,
}

impl Halts {
    fn with_three() -> Halts {
        let store = provider();
        for k in ["a", "b", "c"] {
            store.put(&format!("d/{k}.csv"), k.into()).unwrap();
        }
        Halts {
            store,
            watch: Watch::default(),
        }
    }
    fn reached(&self, key: &str) {
        if key == "d/b.csv" {
            self.watch.stop();
        }
    }
}

impl CloudProvider for Halts {
    fn list(&self, prefix: &str) -> Result<Vec<ObjectEntry>> {
        self.store.list(prefix)
    }
    fn list_recursive(&self, prefix: &str, cap: usize) -> Result<(Vec<ObjectEntry>, bool)> {
        self.store.list_recursive(prefix, cap)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.reached(key);
        self.store.get(key)
    }
    fn put(&self, key: &str, bytes: Vec<u8>) -> Result<()> {
        self.store.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.reached(key);
        self.store.delete(key)
    }
    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.reached(from);
        self.store.copy(from, to)
    }
    fn put_streaming(&self, key: &str) -> Result<Box<dyn crate::cloud::CloudUpload + '_>> {
        self.store.put_streaming(key)
    }
}

/// Streamed: the file in the works is given up and leaves nothing behind, and
/// the next run goes on with the rest.
#[test]
fn a_stopped_streamed_copy_goes_on_with_the_rest() {
    let (src, dst) = (Halts::with_three(), provider());
    let r = copy_watched(&src, "d/", &dst, "t/", 1, &src.watch).unwrap();
    assert_eq!((r.stopped, r.objects), (true, 1), "{r:?}");
    assert_eq!(keys(&dst), ["t/a.csv"]);
    assert_eq!(src.watch.so_far().0, 1);
    let r = copy(&src, "d/", &dst, "t/", 1).unwrap();
    assert_eq!((r.stopped, r.objects, r.skipped), (false, 2, 1), "{r:?}");

    // A single file.
    let (src, dst) = (Halts::with_three(), provider());
    let r = copy_watched(&src, "d/b.csv", &dst, "b.csv", 1, &src.watch).unwrap();
    assert_eq!((r.stopped, r.objects), (true, 0), "{r:?}");
    assert!(keys(&dst).is_empty());
}

/// Copied by the store itself: the file in the works is finished first.
#[test]
fn a_stopped_copy_inside_a_store_finishes_the_file_in_the_works() {
    let src = Halts::with_three();
    let r = copy_watched(&src, "d/", &src, "t/", 1, &src.watch).unwrap();
    assert_eq!((r.stopped, r.objects), (true, 2), "{r:?}");
    assert_eq!(src.watch.so_far(), (2, 2));
    assert_eq!(keys(&src.store).len(), 5);
}

/// A stopped move deletes nothing that has not arrived; a stopped delete
/// leaves the rest.
#[test]
fn a_stopped_move_or_delete_leaves_the_rest() {
    let (src, dst) = (Halts::with_three(), provider());
    let r = move_watched(&src, "d/", &dst, "t/", 1, &src.watch).unwrap();
    assert_eq!((r.stopped, r.objects), (true, 1), "{r:?}");
    assert_eq!(keys(&dst), ["t/a.csv"]);
    assert_eq!(keys(&src.store), ["d/b.csv", "d/c.csv"]);

    let src = Halts::with_three();
    let r = delete_watched(&src, "d/", 1, &src.watch).unwrap();
    assert_eq!((r.stopped, r.objects), (true, 2), "{r:?}");
    assert_eq!(keys(&src.store), ["d/c.csv"]);
}

/// A download given up leaves no file.
#[test]
fn a_stopped_download_is_no_error() {
    let src = seeded();
    let get = |stop| {
        let stop = AtomicBool::new(stop);
        crate::cloud::download_until(&src, "data/a.csv", "a.csv", &stop).unwrap()
    };
    assert!(get(true).is_none());
    let path = get(false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a");
    std::fs::remove_file(path).unwrap();
}
