//! Where the config file and the log live.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(super) const FILE_NAME: &str = "config.toml";
pub(super) const DIR_NAME: &str = "SideGlow";

/// A config file given on the command line; its folder also holds the log.
static CONFIG_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Uses `path` instead of the config in the app folder (benchmarks, tests). Call before
/// anything reads the config.
pub fn override_config_path(path: PathBuf) {
    let _ = CONFIG_OVERRIDE.set(path);
}

/// Where the config and the log live. The config holds device paths of this machine, so it
/// stays out of the roaming profile.
pub fn app_dir() -> Option<PathBuf> {
    if let Some(path) = CONFIG_OVERRIDE.get() {
        return Some(
            path.parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
        );
    }
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join(DIR_NAME))
}

pub(super) fn config_path() -> Option<PathBuf> {
    CONFIG_OVERRIDE
        .get()
        .cloned()
        .or_else(|| app_dir().map(|dir| dir.join(FILE_NAME)))
}

/// Versions up to 0.1.1 kept the config in the roaming profile.
/// Not looked at while a config is given on the command line.
pub(super) fn legacy_config_path() -> Option<PathBuf> {
    if CONFIG_OVERRIDE.get().is_some() {
        return None;
    }
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(DIR_NAME).join(FILE_NAME))
}
