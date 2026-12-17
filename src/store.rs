use crate::sha256_file;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

#[derive(Debug, Clone)]
pub struct ObjectStore {
    objects_dir: PathBuf,
}

impl ObjectStore {
    pub fn new(root: &Path) -> Self {
        Self {
            objects_dir: root.join("objects"),
        }
    }

    pub fn objects_dir(&self) -> &Path {
        &self.objects_dir
    }

    pub fn object_path(&self, hash: &str) -> PathBuf {
        self.objects_dir.join(hash)
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.object_path(hash).is_file()
    }

    pub fn put_file(&self, source: &Path) -> io::Result<String> {
        let hash = sha256_file(source)?;
        let target = self.object_path(&hash);

        if target.is_file() {
            return Ok(hash);
        }

        fs::create_dir_all(&self.objects_dir)?;

        let mut temp = NamedTempFile::new_in(&self.objects_dir)?;
        let mut source_file = File::open(source)?;
        io::copy(&mut source_file, temp.as_file_mut())?;
        temp.as_file_mut().sync_all()?;

        let copied_hash = sha256_file(temp.path())?;
        if copied_hash != hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source file changed while it was being stored",
            ));
        }

        match temp.persist(&target) {
            Ok(_) => Ok(hash),
            Err(err) => {
                if target.is_file() {
                    Ok(hash)
                } else {
                    Err(err.error)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ObjectStore;
    use std::fs;
    use tempfile::tempdir;

    const HELLO_SHA256: &str =
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn put_file_stores_content_by_hash() {
        let source_dir = tempdir().unwrap();
        let store_dir = tempdir().unwrap();
        let source = source_dir.path().join("hello.txt");
        fs::write(&source, b"hello").unwrap();

        let store = ObjectStore::new(store_dir.path());
        assert!(!store.contains(HELLO_SHA256));

        let hash = store.put_file(&source).unwrap();

        assert_eq!(hash, HELLO_SHA256);
        assert!(store.contains(&hash));
        assert_eq!(fs::read(store.object_path(&hash)).unwrap(), b"hello");
    }

    #[test]
    fn put_file_deduplicates_identical_content() {
        let source_dir = tempdir().unwrap();
        let store_dir = tempdir().unwrap();
        let first = source_dir.path().join("a.txt");
        let second = source_dir.path().join("b.txt");
        fs::write(&first, b"same content").unwrap();
        fs::write(&second, b"same content").unwrap();

        let store = ObjectStore::new(store_dir.path());
        let first_hash = store.put_file(&first).unwrap();
        let second_hash = store.put_file(&second).unwrap();

        assert_eq!(first_hash, second_hash);
        assert_eq!(fs::read_dir(store.objects_dir()).unwrap().count(), 1);
    }

    #[test]
    fn put_file_returns_error_for_missing_source() {
        let store_dir = tempdir().unwrap();
        let store = ObjectStore::new(store_dir.path());
        let source = store_dir.path().join("missing.txt");

        assert!(store.put_file(&source).is_err());
    }
}