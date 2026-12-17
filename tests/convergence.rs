use orbitalsync::merge::merge_manifests;
use orbitalsync::version::VersionVector;
use orbitalsync::{ContentRef, FileEntry, Manifest, MANIFEST_SCHEMA_VERSION};
use std::collections::BTreeMap;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

struct Replica {
    id: String,
    entries: BTreeMap<String, FileEntry>,
}

impl Replica {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            entries: BTreeMap::new(),
        }
    }

    fn manifest(&self) -> Manifest {
        Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            files: self.entries.values().cloned().collect(),
        }
    }

    fn load(&mut self, manifest: &Manifest) {
        self.entries = manifest
            .files
            .iter()
            .map(|entry| (entry.path.clone(), entry.clone()))
            .collect();
    }

    fn set(&mut self, path: &str, content: ContentRef) {
        if self.entries.get(path).and_then(|entry| entry.content.as_ref()) == Some(&content) {
            return;
        }

        let mut version = self
            .entries
            .get(path)
            .map(|entry| entry.version.clone())
            .unwrap_or_default();
        version.increment(&self.id);

        self.entries.insert(
            path.to_string(),
            FileEntry {
                path: path.to_string(),
                version,
                content: Some(content),
            },
        );
    }

    fn delete(&mut self, path: &str) {
        let version = match self.entries.get(path) {
            Some(entry) if entry.content.is_some() => {
                let mut version = entry.version.clone();
                version.increment(&self.id);
                version
            }
            _ => return,
        };

        self.entries.insert(
            path.to_string(),
            FileEntry {
                path: path.to_string(),
                version,
                content: None,
            },
        );
    }
}

fn make_content(id: u64) -> ContentRef {
    ContentRef {
        size: id,
        sha256: format!("{id:02x}{}", "ab".repeat(31)),
    }
}

#[test]
fn random_mutations_and_syncs_converge() {
    let paths = ["a.txt", "b.txt", "notes/c.md", "d.bin"];

    for seed in 1..=20u64 {
        let mut rng = Rng::new(seed);
        let mut replicas = vec![
            Replica::new("A"),
            Replica::new("B"),
            Replica::new("C"),
        ];

        for _ in 0..300 {
            if rng.below(10) < 6 {
                let replica = rng.below(replicas.len());
                let path = paths[rng.below(paths.len())];

                if rng.below(4) == 0 {
                    replicas[replica].delete(path);
                } else {
                    let content = make_content(rng.below(8) as u64);
                    replicas[replica].set(path, content);
                }
            } else {
                let i = rng.below(replicas.len());
                let mut j = rng.below(replicas.len());
                while i == j {
                    j = rng.below(replicas.len());
                }

                let merged = merge_manifests(&replicas[i].manifest(), &replicas[j].manifest());
                replicas[i].load(&merged);
                replicas[j].load(&merged);
            }
        }

        let mut converged = false;

        for _ in 0..20 {
            for i in 0..replicas.len() {
                for j in (i + 1)..replicas.len() {
                    let merged =
                        merge_manifests(&replicas[i].manifest(), &replicas[j].manifest());
                    replicas[i].load(&merged);
                    replicas[j].load(&merged);
                }
            }

            let first = replicas[0].manifest();
            if replicas.iter().all(|replica| replica.manifest() == first) {
                converged = true;
                break;
            }
        }

        assert!(converged, "replicas did not converge for seed {seed}");
    }
}