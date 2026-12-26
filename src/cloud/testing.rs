//! A bucket for tests that says how it was listed, so a test can pin that
//! a check asks one short question instead of walking a folder.

/// A bucket that records how a test lists it.
pub(crate) struct Watched {
    store: super::ObjectStoreProvider,
    /// One-level listings asked for.
    pub(crate) levels: std::sync::Mutex<usize>,
    /// The cap of each recursive listing asked for.
    pub(crate) caps: std::sync::Mutex<Vec<usize>>,
}

impl Watched {
    /// An in-memory bucket holding `keys`.
    pub(crate) fn with(keys: &[&str]) -> Self {
        use super::CloudProvider as _;
        let store = super::ObjectStoreProvider::new(std::sync::Arc::new(
            object_store::memory::InMemory::new(),
        ));
        for k in keys {
            store.put(k, b"a\n1\n".to_vec()).unwrap();
        }
        Watched {
            store,
            levels: Default::default(),
            caps: Default::default(),
        }
    }
}

impl super::CloudProvider for Watched {
    fn list(&self, prefix: &str) -> anyhow::Result<Vec<super::ObjectEntry>> {
        *self.levels.lock().unwrap() += 1;
        self.store.list(prefix)
    }
    fn list_recursive_until(
        &self,
        prefix: &str,
        cap: usize,
        stop: &std::sync::atomic::AtomicBool,
    ) -> anyhow::Result<(Vec<super::ObjectEntry>, bool)> {
        self.caps.lock().unwrap().push(cap);
        self.store.list_recursive_until(prefix, cap, stop)
    }
    fn find(&self, key: &str) -> anyhow::Result<Option<super::ObjectEntry>> {
        self.store.find(key)
    }
    fn get(&self, key: &str) -> anyhow::Result<Vec<u8>> {
        self.store.get(key)
    }
    fn put(&self, key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        self.store.put(key, bytes)
    }
    fn delete(&self, key: &str) -> anyhow::Result<()> {
        self.store.delete(key)
    }
    fn copy(&self, from: &str, to: &str) -> anyhow::Result<()> {
        self.store.copy(from, to)
    }
    fn put_streaming(&self, key: &str) -> anyhow::Result<Box<dyn super::CloudUpload + '_>> {
        self.store.put_streaming(key)
    }
}
