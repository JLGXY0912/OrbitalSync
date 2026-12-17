use crate::version::VersionOrder;
use crate::{FileEntry, Manifest, MANIFEST_SCHEMA_VERSION};
use std::collections::{BTreeMap, BTreeSet};

pub fn merge_manifests(left: &Manifest, right: &Manifest) -> Manifest {
    let left_by_path: BTreeMap<String, &FileEntry> = left
        .files
        .iter()
        .map(|entry| (entry.path.clone(), entry))
        .collect();
    let right_by_path: BTreeMap<String, &FileEntry> = right
        .files
        .iter()
        .map(|entry| (entry.path.clone(), entry))
        .collect();

    let mut paths: BTreeSet<String> = left_by_path.keys().cloned().collect();
    paths.extend(right_by_path.keys().cloned());

    let mut used_paths: BTreeSet<String> = paths.clone();
    let mut merged: BTreeMap<String, FileEntry> = BTreeMap::new();

    for path in paths {
        let left_entry = left_by_path.get(&path).copied();
        let right_entry = right_by_path.get(&path).copied();

        let entries = match (left_entry, right_entry) {
            (Some(left_entry), None) => vec![(*left_entry).clone()],
            (None, Some(right_entry)) => vec![(*right_entry).clone()],
            (Some(left_entry), Some(right_entry)) => {
                merge_pair(left_entry, right_entry, &mut used_paths)
            }
            (None, None) => Vec::new(),
        };

        for entry in entries {
            merged.insert(entry.path.clone(), entry);
        }
    }

    Manifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        files: merged.into_values().collect(),
    }
}

fn merge_pair(
    left: &FileEntry,
    right: &FileEntry,
    used_paths: &mut BTreeSet<String>,
) -> Vec<FileEntry> {
    match left.version.compare(&right.version) {
        VersionOrder::After => vec![left.clone()],
        VersionOrder::Before => vec![right.clone()],
        VersionOrder::Equal => {
            if left.content == right.content {
                vec![left.clone()]
            } else {
                merge_concurrent(left, right, used_paths)
            }
        }
        VersionOrder::Concurrent => merge_concurrent(left, right, used_paths),
    }
}

fn merge_concurrent(
    left: &FileEntry,
    right: &FileEntry,
    used_paths: &mut BTreeSet<String>,
) -> Vec<FileEntry> {
    let mut version = left.version.clone();
    version.merge(&right.version);

    match (&left.content, &right.content) {
        (Some(left_content), Some(right_content)) => {
            if left_content.sha256 == right_content.sha256 {
                return vec![FileEntry {
                    path: left.path.clone(),
                    version,
                    content: Some(left_content.clone()),
                }];
            }

            // 并发冲突：用内容哈希做确定性主版本选择。
            // 另一份仍然保存为冲突副本，不让数据丢失。
            let left_wins = left_content.sha256.as_str() > right_content.sha256.as_str();
            let (winner, loser) = if left_wins {
                (left_content, right_content)
            } else {
                (right_content, left_content)
            };

            let loser_version = if left_wins {
                right.version.clone()
            } else {
                left.version.clone()
            };

            let conflict_path = unique_conflict_path(&left.path, &loser.sha256, used_paths);

            vec![
                FileEntry {
                    path: left.path.clone(),
                    version,
                    content: Some(winner.clone()),
                },
                FileEntry {
                    path: conflict_path,
                    version: loser_version,
                    content: Some(loser.clone()),
                },
            ]
        }
        (Some(content), None) | (None, Some(content)) => vec![FileEntry {
            path: left.path.clone(),
            version,
            content: Some(content.clone()),
        }],
        (None, None) => vec![FileEntry {
            path: left.path.clone(),
            version,
            content: None,
        }],
    }
}

fn unique_conflict_path(
    original: &str,
    hash: &str,
    used_paths: &mut BTreeSet<String>,
) -> String {
    let total_chars = hash.chars().count();
    let mut take = 12.min(total_chars);

    loop {
        let prefix: String = hash.chars().take(take).collect();
        let candidate = conflict_path(original, &prefix);

        if !used_paths.contains(&candidate) {
            used_paths.insert(candidate.clone());
            return candidate;
        }

        if take < total_chars {
            take = (take + 4).min(total_chars);
        } else {
            let mut n = 2u32;
            loop {
                let candidate = conflict_path(original, &format!("{hash}-{n}"));
                if !used_paths.contains(&candidate) {
                    used_paths.insert(candidate.clone());
                    return candidate;
                }
                n += 1;
            }
        }
    }
}

fn conflict_path(original: &str, prefix: &str) -> String {
    let (directory, file_name) = match original.rsplit_once('/') {
        Some((directory, file_name)) => (Some(directory), file_name),
        None => (None, original),
    };

    let (stem, extension) = match file_name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, Some(extension)),
        _ => (file_name, None),
    };

    let conflict_name = match extension {
        Some(extension) => format!("{stem}.conflict-{prefix}.{extension}"),
        None => format!("{stem}.conflict-{prefix}"),
    };

    match directory {
        Some(directory) => format!("{directory}/{conflict_name}"),
        None => conflict_name,
    }
}

#[cfg(test)]
mod tests {
    use super::merge_manifests;
    use crate::version::VersionVector;
    use crate::{ContentRef, FileEntry, Manifest, MANIFEST_SCHEMA_VERSION};

    const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn version(device: &str, count: u64) -> VersionVector {
        let mut version = VersionVector::new();
        for _ in 0..count {
            version.increment(device);
        }
        version
    }

    fn content(hash: &str) -> ContentRef {
        ContentRef {
            size: 1,
            sha256: hash.to_string(),
        }
    }

    fn entry(path: &str, version: VersionVector, content: Option<ContentRef>) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            version,
            content,
        }
    }

    fn manifest(mut files: Vec<FileEntry>) -> Manifest {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            files,
        }
    }

    fn find<'a>(manifest: &'a Manifest, path: &str) -> &'a FileEntry {
        manifest
            .files
            .iter()
            .find(|entry| entry.path == path)
            .unwrap()
    }

    #[test]
    fn merge_combines_disjoint_paths() {
        let left = manifest(vec![entry("a.txt", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("b.txt", version("B", 1), Some(content(HASH_B)))]);

        let merged = merge_manifests(&left, &right);

        assert_eq!(merged.files.len(), 2);
        assert!(merged.files.iter().any(|entry| entry.path == "a.txt"));
        assert!(merged.files.iter().any(|entry| entry.path == "b.txt"));
    }

    #[test]
    fn merge_keeps_causally_newer_entry() {
        let left = manifest(vec![entry("a.txt", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("a.txt", version("A", 2), Some(content(HASH_B)))]);

        let merged = merge_manifests(&left, &right);
        let a = find(&merged, "a.txt");

        assert_eq!(a.version.get("A"), 2);
        assert_eq!(a.content.as_ref().unwrap().sha256.as_str(), HASH_B);
    }

    #[test]
    fn merge_keeps_causally_newer_tombstone() {
        let left = manifest(vec![entry("a.txt", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("a.txt", version("A", 2), None)]);

        let merged = merge_manifests(&left, &right);
        let a = find(&merged, "a.txt");

        assert_eq!(a.version.get("A"), 2);
        assert!(a.content.is_none());
    }

    #[test]
    fn merge_combines_identical_concurrent_changes() {
        let left = manifest(vec![entry("a.txt", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("a.txt", version("B", 1), Some(content(HASH_A)))]);

        let merged = merge_manifests(&left, &right);
        let a = find(&merged, "a.txt");

        assert_eq!(merged.files.len(), 1);
        assert_eq!(a.version.get("A"), 1);
        assert_eq!(a.version.get("B"), 1);
    }

    #[test]
    fn merge_creates_conflict_copy_for_concurrent_content() {
        let left = manifest(vec![entry("doc.md", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("doc.md", version("B", 1), Some(content(HASH_B)))]);

        let merged = merge_manifests(&left, &right);
        let conflict_path = format!("doc.conflict-{}.md", &HASH_A[..12]);
        let main = find(&merged, "doc.md");
        let copy = find(&merged, &conflict_path);

        assert_eq!(main.content.as_ref().unwrap().sha256.as_str(), HASH_B);
        assert_eq!(main.version.get("A"), 1);
        assert_eq!(main.version.get("B"), 1);
        assert_eq!(copy.content.as_ref().unwrap().sha256.as_str(), HASH_A);
        assert_eq!(copy.version.get("A"), 1);
        assert_eq!(merge_manifests(&right, &left), merged);
    }

    #[test]
    fn merge_keeps_content_when_deleted_concurrently() {
        let left = manifest(vec![entry("a.txt", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("a.txt", version("B", 1), None)]);

        let merged = merge_manifests(&left, &right);
        let a = find(&merged, "a.txt");

        assert_eq!(merged.files.len(), 1);
        assert!(a.content.is_some());
        assert_eq!(a.version.get("A"), 1);
        assert_eq!(a.version.get("B"), 1);
    }

    #[test]
    fn merge_is_idempotent() {
        let left = manifest(vec![entry("doc.md", version("A", 1), Some(content(HASH_A)))]);
        let right = manifest(vec![entry("doc.md", version("B", 1), Some(content(HASH_B)))]);

        let merged = merge_manifests(&left, &right);

        assert_eq!(merge_manifests(&merged, &merged), merged);
    }
}