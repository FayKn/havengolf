use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

const LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const BUDGET: u64 = 256 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Cache {
    root: PathBuf,
    key: String,
}

impl Cache {
    pub fn new(root: &Path, scope: &str, kind: &str, id: &str) -> Self {
        Self {
            root: root.join("portflow-cache"),
            key: format!("{:x}", Sha256::digest(format!("{scope}/{kind}/{id}"))),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(format!("{}-{name}", self.key))
    }

    pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let path = self.path(name);
        let age = path.metadata().ok()?.modified().ok()?.elapsed().ok()?;
        if age > LIFETIME {
            return None;
        }
        crate::model::read_limited(&path, max).ok()
    }

    pub fn read_json<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&self.read(name, 4 * 1024 * 1024)?).ok()
    }

    pub fn write_json(&self, name: &str, value: &impl Serialize) {
        if let Ok(bytes) = serde_json::to_vec(value) {
            self.write(name, &bytes);
        }
    }

    pub fn write(&self, name: &str, bytes: &[u8]) {
        if crate::model::write_atomic(&self.path(name), bytes).is_err() {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                metadata.is_file().then_some((
                    metadata.modified().ok()?,
                    metadata.len(),
                    entry.path(),
                ))
            })
            .collect();
        files.sort_unstable_by_key(|(modified, _, _)| *modified);
        let mut total: u64 = files.iter().map(|(_, size, _)| *size).sum();
        for (modified, size, path) in files {
            if total <= BUDGET && modified.elapsed().is_ok_and(|age| age <= LIFETIME) {
                continue;
            }
            if fs::remove_file(path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}
