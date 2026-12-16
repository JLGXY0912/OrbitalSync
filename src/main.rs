use serde::Serialize;
use sha2::{Digest, Sha256};
use std::env;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use walkdir::WalkDir;

#[derive(Serialize)]
struct FileEntry {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Serialize)]
struct Manifest {
    schema_version: u32,
    files: Vec<FileEntry>,
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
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

fn main() {
    let dir = env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: orbitalsync <directory>");
        std::process::exit(1);
    });

    let root = Path::new(&dir);
    if !root.is_dir() {
        eprintln!("not a directory: {dir}");
        std::process::exit(1);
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

    let manifest = Manifest {
        schema_version: 1,
        files,
    };

    match serde_json::to_string_pretty(&manifest) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("json error: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sha256_file;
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
}
