use crate::store::{is_valid_sha256, ObjectStore};
use crate::{Manifest, MANIFEST_SCHEMA_VERSION};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use tempfile::NamedTempFile;

pub fn apply_manifest(root: &Path, manifest: &Manifest, store: &ObjectStore) -> io::Result<()> {
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unsupported manifest schema version: {}",
                manifest.schema_version
            ),
        ));
    }

    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a directory: {}", root.display()),
        ));
    }

    let mut seen_paths: BTreeSet<&str> = BTreeSet::new();

    // 先做完整预检，避免写了一半才发现路径或对象有问题。
    for entry in &manifest.files {
        validate_manifest_path(&entry.path)?;

        if !seen_paths.insert(entry.path.as_str()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("duplicate manifest path: {}", entry.path),
            ));
        }

        if let Some(content) = &entry.content {
            if !is_valid_sha256(&content.sha256) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid object hash in manifest: {}", content.sha256),
                ));
            }

            if !store.contains(&content.sha256) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("missing object: {}", content.sha256),
                ));
            }
        }
    }

    for entry in &manifest.files {
        let destination = root.join(&entry.path);

        match &entry.content {
            Some(content) => write_object(&destination, &content.sha256, store)?,
            None => remove_file_if_exists(&destination)?,
        }
    }

    Ok(())
}

fn validate_manifest_path(path: &str) -> io::Result<()> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.contains('\0')
    {
        return Err(invalid_manifest_path(path));
    }

    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(invalid_manifest_path(path));
        }
    }

    Ok(())
}

fn invalid_manifest_path(path: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid manifest path: {path}"),
    )
}

fn write_object(destination: &Path, hash: &str, store: &ObjectStore) -> io::Result<()> {
    let parent = destination.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path has no parent: {}", destination.display()),
        )
    })?;

    fs::create_dir_all(parent)?;

    let mut source = File::open(store.object_path(hash))?;
    let mut temp = NamedTempFile::new_in(parent)?;
    io::copy(&mut source, temp.as_file_mut())?;
    temp.as_file_mut().sync_all()?;
    temp.persist(destination).map_err(|err| err.error)?;

    Ok(())
}

fn remove_file_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::apply_manifest;
    use crate::store::ObjectStore;
    use crate::version::VersionVector;
    use crate::{ContentRef, FileEntry, Manifest, MANIFEST_SCHEMA_VERSION};
    use std::fs;
    use tempfile::tempdir;

    fn entry(path: &str, hash: Option<&str>) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            version: VersionVector::new(),
            content: hash.map(|hash| ContentRef {
                size: 5,
                sha256: hash.to_string(),
            }),
        }
    }

    fn manifest(files: Vec<FileEntry>) -> Manifest {
        Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            files,
        }
    }

    #[test]
    fn apply_manifest_writes_content_and_removes_tombstone() {
        let store_dir = tempdir().unwrap();
        let source_dir = tempdir().unwrap();
        let work_dir = tempdir().unwrap();

        let hello = source_dir.path().join("hello.txt");
        let world = source_dir.path().join("world.txt");
        fs::write(&hello, b"hello").unwrap();
        fs::write(&world, b"world").unwrap();

        let store = ObjectStore::new(store_dir.path());
        let hello_hash = store.put_file(&hello).unwrap();
        let world_hash = store.put_file(&world).unwrap();

        fs::write(work_dir.path().join("gone.txt"), b"delete me").unwrap();

        let manifest = manifest(vec![
            entry("a.txt", Some(&hello_hash)),
            entry("notes/b.txt", Some(&world_hash)),
            entry("gone.txt", None),
        ]);

        apply_manifest(work_dir.path(), &manifest, &store).unwrap();

        assert_eq!(fs::read(work_dir.path().join("a.txt")).unwrap(), b"hello");
        assert_eq!(
            fs::read(work_dir.path().join("notes/b.txt")).unwrap(),
            b"world"
        );
        assert!(!work_dir.path().join("gone.txt").exists());

        apply_manifest(work_dir.path(), &manifest, &store).unwrap();
    }

    #[test]
    fn apply_manifest_rejects_path_traversal() {
        let store_dir = tempdir().unwrap();
        let source_dir = tempdir().unwrap();
        let base = tempdir().unwrap();
        let work_dir = base.path().join("work");
        fs::create_dir_all(&work_dir).unwrap();

        let hello = source_dir.path().join("hello.txt");
        fs::write(&hello, b"hello").unwrap();

        let store = ObjectStore::new(store_dir.path());
        let hello_hash = store.put_file(&hello).unwrap();

        let manifest = manifest(vec![entry("../escape.txt", Some(&hello_hash))]);

        assert!(apply_manifest(&work_dir, &manifest, &store).is_err());
        assert!(!base.path().join("escape.txt").exists());
    }

    #[test]
    fn apply_manifest_checks_all_objects_before_changing_files() {
        let store_dir = tempdir().unwrap();
        let source_dir = tempdir().unwrap();
        let work_dir = tempdir().unwrap();

        let hello = source_dir.path().join("hello.txt");
        fs::write(&hello, b"hello").unwrap();

        let store = ObjectStore::new(store_dir.path());
        let hello_hash = store.put_file(&hello).unwrap();
        let missing_hash = "a".repeat(64);

        fs::write(work_dir.path().join("keep.txt"), b"old").unwrap();

        let manifest = manifest(vec![
            entry("keep.txt", Some(&hello_hash)),
            entry("missing.txt", Some(&missing_hash)),
        ]);

        assert!(apply_manifest(work_dir.path(), &manifest, &store).is_err());
        assert_eq!(
            fs::read(work_dir.path().join("keep.txt")).unwrap(),
            b"old"
        );
        assert!(!work_dir.path().join("missing.txt").exists());
    }

    #[test]
    fn apply_manifest_rejects_duplicate_paths() {
        let store_dir = tempdir().unwrap();
        let work_dir = tempdir().unwrap();
        let store = ObjectStore::new(store_dir.path());

        let manifest = manifest(vec![entry("a.txt", None), entry("a.txt", None)]);

        assert!(apply_manifest(work_dir.path(), &manifest, &store).is_err());
    }
}