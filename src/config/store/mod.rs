//! Loading and debounced saving of `%LOCALAPPDATA%\SideGlow\config.toml`.

mod load;
mod paths;

use super::Config;
use anyhow::{Context as _, Result};
use load::{Loaded, copy_legacy, load_from};
pub use paths::{app_dir, override_config_path};
use paths::{config_path, legacy_config_path};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SAVE_DELAY: Duration = Duration::from_millis(500);
/// How long to wait before trying again after a failed save.
const RETRY_DELAY: Duration = Duration::from_secs(5);

/// A problem with the config file. Data only: the settings window words it in the language
/// of the moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    ReadFailed {
        error: String,
    },
    NewerVersion {
        version: u32,
    },
    /// The file was invalid and has been moved to `backup`.
    InvalidMoved {
        message: String,
        backup: String,
    },
    InvalidStuck {
        message: String,
        error: String,
    },
    SaveFailed {
        error: String,
    },
}

pub struct ConfigStore {
    path: Option<PathBuf>,
    saved: Config,
    dirty_since: Option<Instant>,
    /// The file on disk must not be overwritten (unreadable, or from a newer version).
    read_only: bool,
    save_failed: bool,
    /// Something the user should know about the config file.
    notice: Option<Notice>,
}

/// The config the app starts with, and the store that saves its changes.
pub struct LoadedConfig {
    pub store: ConfigStore,
    pub config: Config,
}

impl ConfigStore {
    /// Loads the config, falling back to defaults when the file is missing or broken.
    pub fn load() -> LoadedConfig {
        let path = config_path();
        if let (Some(path), Some(legacy)) = (&path, legacy_config_path()) {
            copy_legacy(path, &legacy);
        }
        let loaded = path.as_deref().map(load_from).unwrap_or_default();
        let config = loaded.config.clone();
        LoadedConfig {
            store: Self::new(path, loaded),
            config,
        }
    }

    fn new(path: Option<PathBuf>, loaded: Loaded) -> Self {
        Self {
            path,
            saved: loaded.config,
            dirty_since: None,
            read_only: loaded.read_only,
            save_failed: false,
            notice: loaded.notice,
        }
    }

    /// A problem with the config file to show in the settings window.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// Saves `config` once it has stayed unchanged for a short while, so dragging a
    /// slider doesn't hit the disk on every frame. Returns when to call again.
    pub fn tick(&mut self, config: &Config) -> Option<Duration> {
        if *config == self.saved {
            self.dirty_since = None;
            // Changed back to what is on disk, so a failed save no longer matters.
            self.clear_save_failure();
            return None;
        }
        let delay = if self.save_failed {
            RETRY_DELAY
        } else {
            SAVE_DELAY
        };
        let since = *self.dirty_since.get_or_insert_with(Instant::now);
        let left = delay.saturating_sub(since.elapsed());
        if !left.is_zero() {
            return Some(left);
        }
        self.flush(config);
        // A failed save leaves the config dirty, so the next try is scheduled.
        self.dirty_since.map(|_| RETRY_DELAY)
    }

    pub fn flush(&mut self, config: &Config) {
        if *config == self.saved {
            return;
        }
        // Read-only or without a file: keep the file as it is, and remember the state so this
        // isn't retried.
        let Some(path) = self.path.as_ref().filter(|_| !self.read_only) else {
            self.mark_saved(config);
            return;
        };
        match save_to(path, config) {
            Ok(()) => {
                self.clear_save_failure();
                self.mark_saved(config);
            }
            Err(err) => {
                if !self.save_failed {
                    log::error!("failed to save config: {err:#}");
                }
                self.save_failed = true;
                self.notice = Some(Notice::SaveFailed {
                    error: format!("{err:#}"),
                });
                // Stay dirty, so the save is tried again.
                self.dirty_since = Some(Instant::now());
            }
        }
    }

    /// `config` is what the store considers saved, and nothing is pending.
    fn mark_saved(&mut self, config: &Config) {
        self.saved = config.clone();
        self.dirty_since = None;
    }

    fn clear_save_failure(&mut self) {
        if self.save_failed {
            self.save_failed = false;
            self.notice = None;
        }
    }
}

fn save_to(path: &Path, config: &Config) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let text = toml::to_string_pretty(config)?;
    // Write-then-rename so a crash mid-write never leaves a truncated config behind. The
    // data reaches the disk before the rename: otherwise a power loss right after it can
    // leave an empty file under the real name, which the next start moves aside as invalid.
    let tmp = path.with_extension("toml.tmp");
    write_synced(&tmp, text.as_bytes()).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// An empty directory unique to the test.
#[cfg(test)]
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sideglow-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::paths::FILE_NAME;
    use super::*;

    #[test]
    fn newer_version_is_used_but_never_overwritten() {
        let dir = temp_dir("newer");
        let path = dir.join(FILE_NAME);
        let text = "version = 99\n[look]\nbrightness = 0.5\n";
        std::fs::write(&path, text).unwrap();

        let loaded = load_from(&path);
        assert!(loaded.read_only && loaded.notice.is_some());
        assert_eq!(loaded.config.look.brightness, 0.5);

        let mut config = loaded.config.clone();
        let mut store = ConfigStore::new(Some(path.clone()), loaded);
        config.look.brightness = 1.5;
        store.flush(&config);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert!(store.tick(&config).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_save_is_reported_and_retried() {
        let dir = temp_dir("save-fails");
        // Renaming the temp file onto a directory fails.
        let path = dir.join(FILE_NAME);
        std::fs::create_dir(&path).unwrap();
        let mut store = ConfigStore::new(Some(path.clone()), Loaded::default());
        let mut config = Config::default();
        config.look.brightness = 1.5;

        store.flush(&config);
        assert!(matches!(store.notice(), Some(Notice::SaveFailed { .. })));
        assert!(store.dirty_since.is_some(), "the change must stay pending");
        assert_ne!(store.saved, config);

        // Once the obstacle is gone, the save goes through and the notice clears.
        std::fs::remove_dir(&path).unwrap();
        store.flush(&config);
        assert!(store.notice().is_none());
        assert_eq!(store.saved, config);
        assert!(path.is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_replaces_the_whole_file_and_leaves_no_temp_file() {
        let dir = temp_dir("save");
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, "a longer text than the saved config ".repeat(200)).unwrap();
        let mut config = Config::default();
        config.look.brightness = 1.5;

        save_to(&path, &config).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            toml::to_string_pretty(&config).unwrap()
        );
        assert!(!path.with_extension("toml.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_save_leaves_the_old_file_as_it_was() {
        let dir = temp_dir("save-atomic");
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, "version = 3\n").unwrap();
        // A directory in place of the temp file: writing it fails before the rename.
        std::fs::create_dir(path.with_extension("toml.tmp")).unwrap();

        assert!(save_to(&path, &Config::default()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "version = 3\n");
        let _ = std::fs::remove_dir_all(dir);
    }
}
