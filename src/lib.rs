use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use walkdir::WalkDir;

pub mod merge;
pub mod store;
pub mod version;
pub mod frame;
pub mod protocol;
pub mod net;
pub mod apply;
pub mod sync;
pub mod node;
pub mod config;


use crate::store::ObjectStore;
use crate::version::VersionVector;

pub const MANIFEST_SCHEMA_VERSION: u32 = 2;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ContentRef {
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub version: VersionVector,
    pub content: Option<ContentRef>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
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
            version: VersionVector::new(),
            content: Some(ContentRef { size, sha256 }),
        });
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(Manifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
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

pub fn load_or_create_device_id(store_root: &Path) -> std::io::Result<String> {
    let path = store_root.join("device_id");

    if path.is_file() {
        let id = std::fs::read_to_string(&path)?;
        let id = id.trim().to_string();
        if !id.is_empty() {
            return Ok(id);
        }
    }

    std::fs::create_dir_all(store_root)?;
    let id = uuid::Uuid::new_v4().to_string();
    std::fs::write(&path, &id)?;
    Ok(id)
}

fn update_manifest(
    previous: Option<&Manifest>,
    current: Manifest,
    device_id: &str,
) -> Manifest {
    let previous_by_path: BTreeMap<String, &FileEntry> = previous
        .map(|manifest| {
            manifest
                .files
                .iter()
                .map(|entry| (entry.path.clone(), entry))
                .collect()
        })
        .unwrap_or_default();

    let current_paths: BTreeSet<String> = current
        .files
        .iter()
        .map(|entry| entry.path.clone())
        .collect();

    let mut entries: BTreeMap<String, FileEntry> = BTreeMap::new();

    for mut entry in current.files {
        if let Some(prev) = previous_by_path.get(&entry.path) {
            if prev.content.as_ref() == entry.content.as_ref() {
                entry.version = prev.version.clone();
            } else {
                let mut version = prev.version.clone();
                version.increment(device_id);
                entry.version = version;
            }
        } else {
            let mut version = VersionVector::new();
            version.increment(device_id);
            entry.version = version;
        }

        entries.insert(entry.path.clone(), entry);
    }

    if let Some(previous) = previous {
        for prev in &previous.files {
            if current_paths.contains(&prev.path) {
                continue;
            }

            if prev.content.is_none() {
                entries.insert(prev.path.clone(), prev.clone());
            } else {
                let mut version = prev.version.clone();
                version.increment(device_id);
                entries.insert(
                    prev.path.clone(),
                    FileEntry {
                        path: prev.path.clone(),
                        version,
                        content: None,
                    },
                );
            }
        }
    }

    Manifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        files: entries.into_values().collect(),
    }
}

pub fn index_directory(root: &Path, store_root: &Path) -> std::io::Result<Manifest> {
    let current = scan_directory(root)?;
    let device_id = load_or_create_device_id(store_root)?;
    let manifest_path = store_root.join("manifest.json");

    let previous = if manifest_path.is_file() {
        let manifest = load_manifest(&manifest_path)?;
        if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "unsupported manifest schema version: {}",
                    manifest.schema_version
                ),
            ));
        }
        Some(manifest)
    } else {
        None
    };

    let manifest = update_manifest(previous.as_ref(), current, &device_id);
    let store = ObjectStore::new(store_root);

    for entry in &manifest.files {
        let Some(content) = &entry.content else {
            continue;
        };

        let source = root.join(&entry.path);
        let stored_hash = store.put_file(&source)?;

        if stored_hash != content.sha256 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("file changed while indexing: {}", entry.path),
            ));
        }
    }

    save_manifest(&manifest_path, &manifest)?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::{
        index_directory, load_manifest, load_or_create_device_id, save_manifest, sha256_file,
        ContentRef, FileEntry, Manifest, MANIFEST_SCHEMA_VERSION,
    };
    use crate::version::VersionVector;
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

        let mut version = VersionVector::new();
        version.increment("device-a");

        let manifest = Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            files: vec![FileEntry {
                path: "notes/hello.md".to_string(),
                version,
                content: Some(ContentRef {
                    size: 5,
                    sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
                        .to_string(),
                }),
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
        assert_eq!(manifest.schema_version, MANIFEST_SCHEMA_VERSION);
        assert_eq!(manifest.files.len(), 2);

        let loaded = load_manifest(&store_dir.path().join("manifest.json")).unwrap();
        assert_eq!(manifest, loaded);

        let object_count = std::fs::read_dir(store_dir.path().join("objects"))
            .unwrap()
            .count();
        assert_eq!(object_count, 1);
    }

    #[test]
    fn index_directory_tracks_versions_and_deletions() {
        let source_dir = tempdir().unwrap();
        let store_dir = tempdir().unwrap();
        let file = source_dir.path().join("a.txt");

        std::fs::write(&file, b"one").unwrap();
        let first = index_directory(source_dir.path(), store_dir.path()).unwrap();
        let device_id = load_or_create_device_id(store_dir.path()).unwrap();

        let entry = first.files.iter().find(|e| e.path == "a.txt").unwrap();
        assert_eq!(entry.version.get(&device_id), 1);
        assert!(entry.content.is_some());

        let second = index_directory(source_dir.path(), store_dir.path()).unwrap();
        let entry = second.files.iter().find(|e| e.path == "a.txt").unwrap();
        assert_eq!(entry.version.get(&device_id), 1);

        std::fs::write(&file, b"two").unwrap();
        let third = index_directory(source_dir.path(), store_dir.path()).unwrap();
        let entry = third.files.iter().find(|e| e.path == "a.txt").unwrap();
        assert_eq!(entry.version.get(&device_id), 2);
        assert_eq!(
            entry.content.as_ref().unwrap().sha256,
            sha256_file(&file).unwrap()
        );

        std::fs::remove_file(&file).unwrap();
        let fourth = index_directory(source_dir.path(), store_dir.path()).unwrap();
        let entry = fourth.files.iter().find(|e| e.path == "a.txt").unwrap();
        assert_eq!(entry.version.get(&device_id), 3);
        assert!(entry.content.is_none());

        std::fs::write(&file, b"three").unwrap();
        let fifth = index_directory(source_dir.path(), store_dir.path()).unwrap();
        let entry = fifth.files.iter().find(|e| e.path == "a.txt").unwrap();
        assert_eq!(entry.version.get(&device_id), 4);
        assert!(entry.content.is_some());
    }

    #[test]
    fn load_or_create_device_id_is_stable() {
        let store_dir = tempdir().unwrap();

        let first = load_or_create_device_id(store_dir.path()).unwrap();
        let second = load_or_create_device_id(store_dir.path()).unwrap();

        assert!(!first.is_empty());
        assert_eq!(first, second);
    }
}