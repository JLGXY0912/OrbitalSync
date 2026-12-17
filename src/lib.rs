use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use walkdir::WalkDir;

pub mod store;
pub mod version;

use crate::store::ObjectStore;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Manifest {
    pub schema_version: u32,
    pub files: Vec<FileEntry>,
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];

    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

pub fn scan_directory(root: &Path) -> std::io::Result<Manifest> {
    if !root.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("not a directory: {}", root.display()),
        ));
    }

    let mut files = Vec::new();

    for entry in WalkDir::new(root) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                eprintln!("walk error: {err}");
                continue;
            }
        };

        if !entry.file_type().is_file() {
            continue;
        }

        let relative = match entry.path().strip_prefix(root) {
            Ok(relative) => relative,
            Err(err) => {
                eprintln!("strip prefix error: {err}");
                continue;
            }
        };

        let size = match entry.metadata() {
            Ok(metadata) => metadata.len(),
            Err(err) => {
                eprintln!("metadata error for {}: {err}", entry.path().display());
                continue;
            }
        };

        let sha256 = match sha256_file(entry.path()) {
            Ok(hash) => hash,
            Err(err) => {
                eprintln!("hash error for {}: {err}", entry.path().display());
                continue;
            }
        };

        files.push(FileEntry {
            path: relative.to_string_lossy().replace('\\', "/"),
            size,
            sha256,
        });
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(Manifest {
        schema_version: 1,
        files,
    })
}

pub fn save_manifest(path: &Path, manifest: &Manifest) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(manifest).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

pub fn load_manifest(path: &Path) -> std::io::Result<Manifest> {
    let json = std::fs::read_to_string(path)?;
    serde_json::from_str(&json).map_err(std::io::Error::other)
}

pub fn index_directory(root: &Path, store_root: &Path) -> std::io::Result<Manifest> {
    let manifest = scan_directory(root)?;
    let store = ObjectStore::new(store_root);

    std::fs::create_dir_all(store_root)?;

    for entry in &manifest.files {
        let source = root.join(&entry.path);
        let stored_hash = store.put_file(&source)?;

        if stored_hash != entry.sha256 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("file changed while indexing: {}", entry.path),
            ));
        }
    }

    save_manifest(&store_root.join("manifest.json"), &manifest)?;

    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::{
        index_directory, load_manifest, save_manifest, sha256_file, FileEntry, Manifest,
    };
    use tempfile::tempdir;

    #[test]
    fn sha256_file_hashes_known_content() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("hello.txt");
        std::fs::write(&path, b"hello").unwrap();

        let hash = sha256_file(&path).unwrap();
        assert_eq!(
            hash,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn sha256_file_returns_error_for_missing_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("missing.txt");

        assert!(sha256_file(&path).is_err());
    }

    #[test]
    fn manifest_round_trip_through_json() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("manifest.json");
        let manifest = Manifest {
            schema_version: 1,
            files: vec![FileEntry {
                path: "notes/hello.md".to_string(),
                size: 5,
                sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
                    .to_string(),
            }],
        };

        save_manifest(&path, &manifest).unwrap();
        let loaded = load_manifest(&path).unwrap();

        assert_eq!(manifest, loaded);
    }

    #[test]
    fn load_manifest_rejects_invalid_json() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bad.json");
        std::fs::write(&path, "not json").unwrap();

        assert!(load_manifest(&path).is_err());
    }

    #[test]
    fn load_manifest_returns_error_for_missing_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("missing.json");

        assert!(load_manifest(&path).is_err());
    }

    #[test]
    fn index_directory_stores_objects_and_manifest() {
        let source_dir = tempdir().unwrap();
        let store_dir = tempdir().unwrap();

        std::fs::create_dir_all(source_dir.path().join("notes")).unwrap();
        std::fs::write(source_dir.path().join("notes/a.txt"), b"hello").unwrap();
        std::fs::write(source_dir.path().join("b.txt"), b"hello").unwrap();

        let manifest = index_directory(source_dir.path(), store_dir.path()).unwrap();
        assert_eq!(manifest.files.len(), 2);

        let loaded = load_manifest(&store_dir.path().join("manifest.json")).unwrap();
        assert_eq!(manifest, loaded);

        let object_count = std::fs::read_dir(store_dir.path().join("objects"))
            .unwrap()
            .count();
        assert_eq!(object_count, 1);
    }
}