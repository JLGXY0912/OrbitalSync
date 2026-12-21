use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub schema_version: u32,
    pub device_id: String,
    pub shares: Vec<Share>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    pub share_id: String,
    #[serde(default)]
    pub access_token: String,
    pub name: String,
    pub root: PathBuf,
    pub store_root: PathBuf,
}

pub fn config_file(config_dir: &Path) -> PathBuf {
    config_dir.join("config.json")
}

pub fn generate_share_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn generate_access_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn default_config_dir() -> io::Result<PathBuf> {
    if let Some(value) = std::env::var_os("ORBITALSYNC_CONFIG_DIR") {
        let path = PathBuf::from(value);
        if !path.as_os_str().is_empty() {
            return Ok(path);
        }
    }

    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let path = PathBuf::from(appdata);
            if !path.as_os_str().is_empty() {
                return Ok(path.join("OrbitalSync"));
            }
        }

        if let Some(userprofile) = std::env::var_os("USERPROFILE") {
            let path = PathBuf::from(userprofile);
            if !path.as_os_str().is_empty() {
                return Ok(path.join(".orbitalsync"));
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            let path = PathBuf::from(xdg);
            if !path.as_os_str().is_empty() {
                return Ok(path.join("orbitalsync"));
            }
        }

        if let Some(home) = std::env::var_os("HOME") {
            let path = PathBuf::from(home);
            if !path.as_os_str().is_empty() {
                return Ok(path.join(".config").join("orbitalsync"));
            }
        }
    }

    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "cannot determine config directory",
    ))
}

pub fn load_or_create_config(config_dir: &Path) -> io::Result<Config> {
    fs::create_dir_all(config_dir)?;
    let path = config_file(config_dir);

    if path.is_file() {
        let text = fs::read_to_string(&path)?;
        let config: Config = serde_json::from_str(&text).map_err(io::Error::other)?;

        if config.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "unsupported config schema version: {}",
                    config.schema_version
                ),
            ));
        }

        if config.device_id.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "config has an empty device id",
            ));
        }

        return Ok(config);
    }

    let config = Config {
        schema_version: CONFIG_SCHEMA_VERSION,
        device_id: uuid::Uuid::new_v4().to_string(),
        shares: Vec::new(),
    };
    save_config(config_dir, &config)?;
    Ok(config)
}

pub fn save_config(config_dir: &Path, config: &Config) -> io::Result<()> {
    fs::create_dir_all(config_dir)?;
    let json = serde_json::to_string_pretty(config).map_err(io::Error::other)?;
    fs::write(config_file(config_dir), json)
}

impl Config {
    pub fn add_share(&mut self, share: Share) -> io::Result<()> {
        if share.share_id.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "share id must not be empty",
            ));
        }

        if share.access_token.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "access token must not be empty",
            ));
        }

        if share.name.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "share name must not be empty",
            ));
        }

        if !share.root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a directory: {}", share.root.display()),
            ));
        }

        if self
            .shares
            .iter()
            .any(|existing| existing.share_id == share.share_id)
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("share already exists: {}", share.share_id),
            ));
        }

        self.shares.push(share);
        Ok(())
    }

    pub fn remove_share(&mut self, share_id: &str) -> bool {
        let original_len = self.shares.len();
        self.shares.retain(|share| share.share_id != share_id);
        self.shares.len() != original_len
    }

    pub fn find_share(&self, share_id: &str) -> Option<&Share> {
        self.shares
            .iter()
            .find(|share| share.share_id == share_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{load_or_create_config, save_config, Share, CONFIG_SCHEMA_VERSION};
    use std::path::Path;
    use tempfile::tempdir;

    #[test]
    fn load_or_create_config_is_stable() {
        let config_dir = tempdir().unwrap();

        let first = load_or_create_config(config_dir.path()).unwrap();
        let second = load_or_create_config(config_dir.path()).unwrap();

        assert_eq!(first, second);
        assert!(!first.device_id.is_empty());
        assert_eq!(first.schema_version, CONFIG_SCHEMA_VERSION);
    }

    #[test]
    fn config_persists_shares() {
        let config_dir = tempdir().unwrap();
        let share_root = tempdir().unwrap();
        let share_store = tempdir().unwrap();

        let mut config = load_or_create_config(config_dir.path()).unwrap();
        config
            .add_share(Share {
                share_id: "share-1".to_string(),
                access_token: "token-1".to_string(),
                name: "Notes".to_string(),
                root: share_root.path().to_path_buf(),
                store_root: share_store.path().to_path_buf(),
            })
            .unwrap();

        save_config(config_dir.path(), &config).unwrap();

        let loaded = load_or_create_config(config_dir.path()).unwrap();
        assert_eq!(loaded, config);
        let share = loaded.find_share("share-1").unwrap();
        assert_eq!(share.name, "Notes");
        assert_eq!(share.access_token, "token-1");
    }

    #[test]
    fn config_rejects_duplicate_share_ids() {
        let config_dir = tempdir().unwrap();
        let first_root = tempdir().unwrap();
        let second_root = tempdir().unwrap();
        let first_store = tempdir().unwrap();
        let second_store = tempdir().unwrap();

        let mut config = load_or_create_config(config_dir.path()).unwrap();

        let make_share = |name: &str, root: &Path, store: &Path| Share {
            share_id: "same-id".to_string(),
            access_token: "token".to_string(),
            name: name.to_string(),
            root: root.to_path_buf(),
            store_root: store.to_path_buf(),
        };

        config
            .add_share(make_share("First", first_root.path(), first_store.path()))
            .unwrap();

        assert!(config
            .add_share(make_share("Second", second_root.path(), second_store.path()))
            .is_err());
        assert_eq!(config.shares.len(), 1);
    }
}