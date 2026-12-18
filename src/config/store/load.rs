//! Reading the config file, and what to do when it is missing, broken or newer.

use super::Notice;
use crate::config::{CONFIG_VERSION, Config};
use std::path::Path;

/// What `load_from` found.
#[derive(Debug, Default)]
pub(super) struct Loaded {
    pub(super) config: Config,
    pub(super) notice: Option<Notice>,
    pub(super) read_only: bool,
}

/// Copies the config of an older version to the new location, once.
pub(super) fn copy_legacy(path: &Path, legacy: &Path) {
    if path.exists() || !legacy.is_file() {
        return;
    }
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::copy(legacy, path).map(drop));
    match result {
        Ok(()) => log::info!("copied the config from {}", legacy.display()),
        Err(err) => log::error!("failed to copy the config from {}: {err}", legacy.display()),
    }
}

pub(super) fn load_from(path: &Path) -> Loaded {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Loaded::default(),
        Err(err) => {
            log::error!("failed to read {}: {err}", path.display());
            return Loaded {
                notice: Some(Notice::ReadFailed {
                    error: err.to_string(),
                }),
                read_only: true,
                ..Default::default()
            };
        }
    };
    let mut config: Config = match toml::from_str(&text) {
        Ok(config) => config,
        Err(err) => return move_aside(path, &err),
    };
    let version = config.version;
    config.upgrade();
    if version > CONFIG_VERSION {
        log::warn!("config version {version} is newer than {CONFIG_VERSION}");
        return Loaded {
            config,
            notice: Some(Notice::NewerVersion { version }),
            read_only: true,
        };
    }
    Loaded {
        config,
        ..Default::default()
    }
}

/// Moves an invalid config file out of the way, so the defaults can be saved in its place.
fn move_aside(path: &Path, err: &toml::de::Error) -> Loaded {
    let backup = path.with_extension("toml.bak");
    log::error!(
        "invalid config {}: {err}; moving it to {}",
        path.display(),
        backup.display()
    );
    let message = err.message().to_owned();
    match std::fs::rename(path, &backup) {
        Ok(()) => Loaded {
            notice: Some(Notice::InvalidMoved {
                message,
                backup: backup.display().to_string(),
            }),
            ..Default::default()
        },
        Err(err) => Loaded {
            notice: Some(Notice::InvalidStuck {
                message,
                error: err.to_string(),
            }),
            read_only: true,
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::paths::FILE_NAME;
    use super::super::temp_dir;
    use super::*;

    #[test]
    fn missing_file_loads_defaults_silently() {
        let dir = temp_dir("missing");
        let loaded = load_from(&dir.join(FILE_NAME));
        assert_eq!(loaded.config, Config::default());
        assert!(loaded.notice.is_none() && !loaded.read_only);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_file_is_moved_aside_and_reported() {
        let dir = temp_dir("invalid");
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, "mode = [oops").unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.config, Config::default());
        assert!(matches!(loaded.notice, Some(Notice::InvalidMoved { .. })));
        assert!(!loaded.read_only);
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml.bak")).unwrap(),
            "mode = [oops"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unreadable_file_is_never_overwritten() {
        let dir = temp_dir("unreadable");
        // A directory in place of the file: reading fails with something other than NotFound.
        let path = dir.join(FILE_NAME);
        std::fs::create_dir(&path).unwrap();
        let loaded = load_from(&path);
        assert!(loaded.read_only && loaded.notice.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn legacy_config_is_copied_once() {
        let dir = temp_dir("legacy");
        let legacy = dir.join("old").join(FILE_NAME);
        let path = dir.join("new").join(FILE_NAME);
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, "[look]\nbrightness = 0.5\n").unwrap();

        copy_legacy(&path, &legacy);
        assert_eq!(load_from(&path).config.look.brightness, 0.5);

        // An existing new config wins over the old one.
        std::fs::write(&legacy, "[look]\nbrightness = 1.5\n").unwrap();
        copy_legacy(&path, &legacy);
        assert_eq!(load_from(&path).config.look.brightness, 0.5);
        let _ = std::fs::remove_dir_all(dir);
    }
}
